use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

use nsh_scene::display::Pixels;
use rustc_hash::FxHashMap;
use skia_safe::{
    AlphaType, ColorType, Image, ImageInfo, PixelGeometry, Surface, SurfaceProps, SurfacePropsFlags,
    gpu::{self, BackendTexture, Budgeted, FlushInfo, Mipmapped, SurfaceOrigin},
};

#[cfg(target_os = "linux")]
use crate::gpu_context::VulkanExternalBuffer;
#[cfg(target_os = "macos")]
use crate::gpu_yuv::BiplanarYuv;
#[cfg(target_os = "linux")]
use crate::gpu_yuv::ExternalYuv;
use crate::{
    RenderError,
    gpu::{SHARED_TEXTURE_USAGES, ShaderScratch},
    gpu_blend::{self, Batch, BlendBuffers},
    gpu_context::{GaneshContext, QueueGuard, QueueSync, SharedGpuContext},
    gpu_filter::{self, FilterAtlas, FilterTile},
    gpu_yuv::{self, YuvBuffers, YuvRead},
};

const RESOURCE_CACHE_BYTES: usize = 512 << 20;
const POOLED_TEXTURES: usize = 16;
const POOLED_SHADER_TARGETS: usize = 8;
const POOLED_EXPORT_TEXTURES: usize = 8;
const MAX_TRACKED_LAYOUTS: usize = 256;
const DEFERRED_DROP_FRAMES: u64 = 2;
#[cfg(target_os = "macos")]
const MAX_IOSURFACE_CACHE: usize = 16;
#[cfg(target_os = "macos")]
const IOSURFACE_CACHE_TTL_FRAMES: u64 = 64;
const MAX_ASYNC_IN_FLIGHT_FRAMES: usize = 4;

pub(crate) fn read_mapped(
    device: &wgpu::Device,
    readback: &wgpu::Buffer,
    submission: wgpu::SubmissionIndex,
    label: &str,
    out: &mut [u8],
) -> Result<(), String> {
    let (sender, receiver) = mpsc::channel();
    readback.slice(..).map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    device
        .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
        .map_err(|error| format!("waiting for {label}: {error}"))?;
    // why: another worker's poll can take this callback and run it after this poll returns, so block until it has run.
    receiver
        .recv()
        .map_err(|_| format!("{label} was never mapped"))?
        .map_err(|error| format!("mapping {label}: {error}"))?;
    let data = readback.slice(..).get_mapped_range().map_err(|error| format!("reading {label}: {error}"))?;
    out.copy_from_slice(&data);
    Ok(())
}

struct AsyncInFlight {
    submission: wgpu::SubmissionIndex,
    done: Arc<AtomicBool>,
    pooled: Vec<wgpu::Texture>,
    shader_targets: Vec<wgpu::Texture>,
    _keep_alive: Vec<wgpu::Texture>,
}

pub(crate) struct GpuLane {
    shared: &'static SharedGpuContext,
    context: GaneshContext<'static>,
    textures: Vec<Texture>,
    pub(crate) frame: u64,
    pub(crate) held: Vec<wgpu::Texture>,
    borrowed: Vec<Borrowed>,
    restoring: Vec<Borrowed>,
    pool: Vec<wgpu::Texture>,
    pooled: Vec<wgpu::Texture>,
    shader_target_pool: Vec<wgpu::Texture>,
    shader_targets_used: Vec<wgpu::Texture>,
    export_pool: Vec<wgpu::Texture>,
    shader_scratch: Option<ShaderScratch>,
    deferred_drops: Vec<(u64, Arc<wgpu::Texture>, bool)>,
    yuv: Option<YuvBuffers>,
    #[cfg(target_os = "linux")]
    ext_yuv: Option<ExternalYuv>,
    #[cfg(target_os = "macos")]
    biplanar_yuv: BiplanarYuv,
    async_in_flight: VecDeque<AsyncInFlight>,
    #[cfg(target_os = "macos")]
    metal_fence_buf: Option<wgpu::Buffer>,
    blend: Option<BlendBuffers>,
    filter_atlas: Option<FilterAtlas>,
    #[cfg(target_os = "macos")]
    io_surface: Option<IoSurfaceCache>,
    #[cfg(target_os = "macos")]
    io_surface_targets: Vec<CachedIoSurfaceTarget>,
    #[cfg(target_os = "macos")]
    io_surface_planes: Vec<CachedIoSurfacePlane>,
    pub(crate) unflushed: usize,
    layouts: LayoutTracker,
    pending_wgpu_waits: Vec<QueueSync>,
    pending_skia_waits: Vec<QueueSync>,
    gpu_in_flight: bool,
    reads_reused_textures: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageLayout {
    ColorAttachment,
    General,
    Undefined,
    #[cfg_attr(not(any(target_os = "linux", target_os = "windows", test)), allow(dead_code))]
    ShaderReadOnly,
}

struct LayoutTracker {
    entries: FxHashMap<u64, (u64, ImageLayout)>,
    order: VecDeque<(u64, u64)>,
    clock: u64,
    limit: usize,
}

impl Default for LayoutTracker {
    fn default() -> Self {
        Self::new(MAX_TRACKED_LAYOUTS)
    }
}

impl LayoutTracker {
    fn new(limit: usize) -> Self {
        Self { entries: FxHashMap::default(), order: VecDeque::new(), clock: 0, limit: limit.max(1) }
    }

    fn get(&self, key: u64) -> ImageLayout {
        self.entries.get(&key).map_or(ImageLayout::ColorAttachment, |(_, layout)| *layout)
    }

    fn remove(&mut self, key: u64) {
        self.entries.remove(&key);
    }

    fn set(&mut self, key: u64, layout: ImageLayout) {
        if layout == ImageLayout::ColorAttachment {
            self.entries.remove(&key);
            return;
        }
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;
        if let Some(entry) = self.entries.get_mut(&key) {
            *entry = (stamp, layout);
            self.order.push_back((stamp, key));
            self.maybe_compact();
            return;
        }
        while self.entries.len() >= self.limit {
            if !self.evict_one() {
                break;
            }
        }
        self.entries.insert(key, (stamp, layout));
        self.order.push_back((stamp, key));
        self.maybe_compact();
    }

    fn evict_one(&mut self) -> bool {
        while let Some((stamp, old_key)) = self.order.pop_front() {
            if self.entries.get(&old_key).is_some_and(|(current, _)| *current == stamp) {
                self.entries.remove(&old_key);
                return true;
            }
        }
        if let Some(arbitrary) = self.entries.keys().next().copied() {
            self.entries.remove(&arbitrary);
            return true;
        }
        false
    }

    fn maybe_compact(&mut self) {
        if self.order.len() > self.limit.saturating_mul(2) {
            let entries = &self.entries;
            self.order.retain(|(stamp, key)| entries.get(key).is_some_and(|(current, _)| *current == *stamp));
        }
    }
}

#[cfg(target_os = "macos")]
#[derive(Clone, PartialEq)]
pub(crate) struct IoSurfaceKey {
    size: (i32, i32),
    color_type: ColorType,
    origin: SurfaceOrigin,
    color_space: Option<skia_safe::ColorSpace>,
    sample_count: Option<usize>,
}

#[cfg(target_os = "macos")]
struct IoSurfaceCache {
    surface: Surface,
    key: IoSurfaceKey,
}

#[cfg(target_os = "macos")]
struct CachedIoSurfaceTarget {
    id: u32,
    size: (i32, i32),
    mtl_texture: objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLTexture>>,
    fence_tex: wgpu::Texture,
    used: u64,
}

#[cfg(target_os = "macos")]
struct CachedIoSurfacePlane {
    id: u32,
    plane: usize,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    texture: wgpu::Texture,
    used: u64,
}

#[cfg(target_os = "macos")]
pub(crate) struct IoSurfaceTarget {
    pub(crate) surface: Surface,
    pub(crate) key: IoSurfaceKey,
    pub(crate) fence_tex: wgpu::Texture,
}

// why: one BackendTexture per image keeps Skia's layout tracking in one MutableTextureState and restores it once.
struct Borrowed {
    texture: wgpu::Texture,
    backend: BackendTexture,
    images: [Option<Image>; 2],
    layout: ImageLayout,
    readonly: bool,
}

struct Texture {
    pixels: Arc<Pixels>,
    mipmapped: bool,
    image: Image,
    used: u64,
}

impl GpuLane {
    pub(crate) fn open() -> Result<Self, RenderError> {
        let error = RenderError::gpu_renderer;
        let shared = SharedGpuContext::get().map_err(error)?;
        let mut context = shared.direct_context().map_err(error)?;
        context.set_resource_cache_limit(RESOURCE_CACHE_BYTES);
        Ok(Self {
            shared,
            context,
            textures: Vec::new(),
            frame: 0,
            held: Vec::new(),
            borrowed: Vec::new(),
            restoring: Vec::new(),
            pool: Vec::new(),
            pooled: Vec::new(),
            shader_target_pool: Vec::new(),
            shader_targets_used: Vec::new(),
            export_pool: Vec::new(),
            shader_scratch: None,
            deferred_drops: Vec::new(),
            yuv: None,
            #[cfg(target_os = "linux")]
            ext_yuv: None,
            #[cfg(target_os = "macos")]
            biplanar_yuv: BiplanarYuv::default(),
            async_in_flight: VecDeque::new(),
            #[cfg(target_os = "macos")]
            metal_fence_buf: None,
            blend: None,
            filter_atlas: None,
            #[cfg(target_os = "macos")]
            io_surface: None,
            #[cfg(target_os = "macos")]
            io_surface_targets: Vec::new(),
            #[cfg(target_os = "macos")]
            io_surface_planes: Vec::new(),
            unflushed: 0,
            layouts: LayoutTracker::default(),
            pending_wgpu_waits: Vec::new(),
            pending_skia_waits: Vec::new(),
            gpu_in_flight: false,
            reads_reused_textures: false,
        })
    }

    pub(crate) fn shared(&self) -> &'static SharedGpuContext {
        self.shared
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn lock_metal_canvas(&self) -> Option<crate::gpu_context::MetalCanvasGuard<'static>> {
        self.shared.lock_metal_canvas()
    }

    pub(crate) fn lock_ganesh_queue(&self) -> QueueGuard<'static> {
        self.context.lock_queue()
    }

    pub(crate) fn surface(&mut self, size: (i32, i32)) -> Option<Surface> {
        let info = ImageInfo::new_n32_premul(size, None);
        let props = surface_props();
        gpu::surfaces::render_target(
            &mut self.context,
            Budgeted::Yes,
            &info,
            None,
            SurfaceOrigin::TopLeft,
            Some(&props),
            false,
            None,
        )
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn io_surface_target(
        &mut self,
        io_surface: &objc2_io_surface::IOSurfaceRef,
        (width, height): (i32, i32),
        color_space: Option<skia_safe::ColorSpace>,
    ) -> Option<IoSurfaceTarget> {
        use objc2_metal::{MTLDevice, MTLPixelFormat, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage};
        use skia_safe::{
            gpu::{backend_textures, mtl},
            surface::ContentChangeMode,
        };
        let io_id = io_surface.id();
        let frame = self.frame;
        let (texture, fence_tex) = if io_id != 0
            && let Some(entry) =
                self.io_surface_targets.iter_mut().find(|entry| entry.id == io_id && entry.size == (width, height))
        {
            entry.used = frame;
            (entry.mtl_texture.clone(), entry.fence_tex.clone())
        } else {
            let device = self.shared.metal_device()?;
            // SAFETY: a plain descriptor for a 2D BGRA texture of a positive size, without mipmaps.
            let descriptor = unsafe {
                MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                    MTLPixelFormat::BGRA8Unorm,
                    width as usize,
                    height as usize,
                    false,
                )
            };
            descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            let texture = device.newTextureWithDescriptor_iosurface_plane(&descriptor, io_surface, 0)?;
            // SAFETY: texture is a live 2D BGRA8Unorm IOSurface-backed MTLTexture matching (width, height).
            let hal_texture = unsafe {
                wgpu::hal::metal::Device::texture_from_raw(
                    texture.clone(),
                    wgpu::TextureFormat::Bgra8Unorm,
                    MTLTextureType::Type2D,
                    1,
                    1,
                    wgpu::hal::CopyExtent { width: width as u32, height: height as u32, depth: 1 },
                    None,
                )
            };
            let desc = wgpu::TextureDescriptor {
                label: Some("nsh iosurface fence"),
                size: wgpu::Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Bgra8Unorm,
                usage: wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            };
            // SAFETY: hal_texture wraps the IOSurface-backed MTLTexture rendered by Skia on this same Metal device.
            let fence_tex = unsafe {
                self.shared.device().create_texture_from_hal::<wgpu::hal::api::Metal>(
                    hal_texture,
                    &desc,
                    wgpu::TextureUses::COPY_SRC,
                )
            };
            if io_id != 0 {
                if self.io_surface_targets.len() >= MAX_IOSURFACE_CACHE
                    && let Some(oldest) =
                        self.io_surface_targets.iter().enumerate().min_by_key(|(_, e)| e.used).map(|(i, _)| i)
                {
                    self.io_surface_targets.swap_remove(oldest);
                }
                self.io_surface_targets.push(CachedIoSurfaceTarget {
                    id: io_id,
                    size: (width, height),
                    mtl_texture: texture.clone(),
                    fence_tex: fence_tex.clone(),
                    used: frame,
                });
            }
            (texture, fence_tex)
        };
        // SAFETY: the texture is live for the surface's use; Skia retains its own reference.
        let info = unsafe { mtl::TextureInfo::new(objc2::rc::Retained::as_ptr(&texture).cast()) };
        // SAFETY: the info names a live 2D texture of this size without mipmaps.
        let target = unsafe { backend_textures::make_mtl((width, height), Mipmapped::No, &info, "nsh video frame") };
        let key = IoSurfaceKey {
            size: (width, height),
            color_type: ColorType::BGRA8888,
            origin: SurfaceOrigin::TopLeft,
            color_space: color_space.clone(),
            sample_count: None,
        };
        if let Some(mut cached) = self.io_surface.take().filter(|cached| cached.key == key)
            && cached.surface.replace_backend_texture_with_mode(&target, key.origin, ContentChangeMode::Discard)
        {
            // why: replace_backend_texture_with_mode preserves canvas state from the previous frame.
            cached.surface.canvas().restore_to_count(1);
            cached.surface.canvas().reset_matrix();
            return Some(IoSurfaceTarget { surface: cached.surface, key, fence_tex });
        }
        let props = surface_props();
        let surface = gpu::surfaces::wrap_backend_texture(
            &mut self.context,
            &target,
            key.origin,
            key.sample_count,
            key.color_type,
            color_space,
            Some(&props),
        )?;
        Some(IoSurfaceTarget { surface, key, fence_tex })
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn return_io_surface_target(&mut self, surface: Surface, key: IoSurfaceKey) {
        self.io_surface = Some(IoSurfaceCache { surface, key });
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn biplanar_supported(&self) -> bool {
        gpu_yuv::biplanar_supported(self.shared.adapter())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn bgra_storage_supported(&self) -> bool {
        gpu_blend::bgra_storage_supported(self.shared.device())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn import_io_surface_plane(
        &mut self,
        io_surface: &objc2_io_surface::IOSurfaceRef,
        plane: usize,
        (width, height): (u32, u32),
        format: wgpu::TextureFormat,
    ) -> Option<wgpu::Texture> {
        use objc2_metal::{MTLDevice, MTLPixelFormat, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage};
        let mtl_format = match format {
            wgpu::TextureFormat::R8Unorm => MTLPixelFormat::R8Unorm,
            wgpu::TextureFormat::Rg8Unorm => MTLPixelFormat::RG8Unorm,
            wgpu::TextureFormat::Bgra8Unorm => MTLPixelFormat::BGRA8Unorm,
            _ => return None,
        };
        let io_id = io_surface.id();
        let frame = self.frame;
        if io_id != 0
            && let Some(entry) = self.io_surface_planes.iter_mut().find(|entry| {
                entry.id == io_id && entry.plane == plane && entry.size == (width, height) && entry.format == format
            })
        {
            entry.used = frame;
            return Some(entry.texture.clone());
        }
        let device = self.shared.metal_device()?;
        // SAFETY: a plain descriptor for a 2D single-mip plane texture of positive size.
        let descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                mtl_format,
                width as usize,
                height as usize,
                false,
            )
        };
        descriptor.setUsage(MTLTextureUsage::ShaderWrite | MTLTextureUsage::ShaderRead);
        let raw = device.newTextureWithDescriptor_iosurface_plane(&descriptor, io_surface, plane)?;
        // SAFETY: raw is a live 2D single-mip Metal texture matching the descriptor and CopyExtent.
        let hal_texture = unsafe {
            wgpu::hal::metal::Device::texture_from_raw(
                raw,
                format,
                MTLTextureType::Type2D,
                1,
                1,
                wgpu::hal::CopyExtent { width, height, depth: 1 },
                None,
            )
        };
        let desc = wgpu::TextureDescriptor {
            label: Some("nsh iosurface plane"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        // SAFETY: hal_texture wraps a valid IOSurface-backed MTLTexture on this Metal device.
        let texture = unsafe {
            self.shared.device().create_texture_from_hal::<wgpu::hal::api::Metal>(
                hal_texture,
                &desc,
                wgpu::TextureUses::STORAGE_WRITE_ONLY,
            )
        };
        if io_id != 0 {
            if self.io_surface_planes.len() >= MAX_IOSURFACE_CACHE
                && let Some(oldest) =
                    self.io_surface_planes.iter().enumerate().min_by_key(|(_, e)| e.used).map(|(i, _)| i)
            {
                self.io_surface_planes.swap_remove(oldest);
            }
            self.io_surface_planes.push(CachedIoSurfacePlane {
                id: io_id,
                plane,
                size: (width, height),
                format,
                texture: texture.clone(),
                used: frame,
            });
        }
        Some(texture)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn write_biplanar_io_surface_async(
        &mut self,
        src: &wgpu::Texture,
        y_surface: &objc2_io_surface::IOSurfaceRef,
        uv_surface: &objc2_io_surface::IOSurfaceRef,
    ) -> Result<wgpu::SubmissionIndex, String> {
        let (width, height) = (src.width(), src.height());
        if !gpu_yuv::fits_biplanar(width, height) {
            return Err(format!("a {width}x{height} frame needs even non-zero dimensions for 420v"));
        }
        if !gpu_yuv::biplanar_supported(self.shared.adapter()) {
            return Err("the GPU adapter does not support r8unorm/rg8unorm storage writes".into());
        }
        let plane_y = self
            .import_io_surface_plane(y_surface, 0, (width, height), wgpu::TextureFormat::R8Unorm)
            .ok_or_else(|| "failed to wrap the 420v Y IOSurface plane".to_owned())?;
        let plane_uv = self
            .import_io_surface_plane(uv_surface, 1, (width / 2, height / 2), wgpu::TextureFormat::Rg8Unorm)
            .ok_or_else(|| "failed to wrap the 420v UV IOSurface plane".to_owned())?;
        let mut encoder =
            self.shared.device().create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("nsh 420v") });
        gpu_yuv::encode_biplanar_cached(self.shared, &mut self.biplanar_yuv, &mut encoder, src, &plane_y, &plane_uv)?;
        let done = Arc::new(AtomicBool::new(false));
        let submission =
            self.shared.submit_wgpu_tracked(encoder.finish(), &mut self.pending_wgpu_waits, Arc::clone(&done));
        self.track_async_submission(submission.clone(), done, vec![src.clone(), plane_y, plane_uv]);
        Ok(submission)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn finish_on_gpu_async(&mut self, fence_tex: wgpu::Texture) -> Option<wgpu::SubmissionIndex> {
        self.context.flush_and_submit().ok()?;
        self.unflushed = 0;
        // why: an empty Metal command buffer has no resource dependency on Skia's render pass; a 1x1 blit from the same MTLTexture establishes a Metal hazard edge before wgpu's fence completes.
        let fence_buf = self.metal_fence_buf.get_or_insert_with(|| {
            self.shared.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some("nsh iosurface fence buf"),
                size: u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT),
                usage: wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let mut encoder = self
            .shared
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("nsh iosurface fence") });
        encoder.copy_texture_to_buffer(
            fence_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: fence_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT),
                    rows_per_image: Some(1),
                },
            },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        let done = Arc::new(AtomicBool::new(false));
        let submission =
            self.shared.submit_wgpu_tracked(encoder.finish(), &mut self.pending_wgpu_waits, Arc::clone(&done));
        self.track_async_submission(submission.clone(), done, vec![fence_tex]);
        Some(submission)
    }

    fn track_async_submission(
        &mut self,
        submission: wgpu::SubmissionIndex,
        done: Arc<AtomicBool>,
        mut keep_alive: Vec<wgpu::Texture>,
    ) {
        let pooled = std::mem::take(&mut self.pooled);
        let shader_targets = std::mem::take(&mut self.shader_targets_used);
        keep_alive.append(&mut self.held);
        self.async_in_flight.push_back(AsyncInFlight {
            submission,
            done,
            pooled,
            shader_targets,
            _keep_alive: keep_alive,
        });
    }

    pub(crate) fn shared_texture(&mut self, size: (u32, u32)) -> wgpu::Texture {
        let texture = match self.pool.iter().position(|texture| (texture.width(), texture.height()) == size) {
            Some(index) => {
                let texture = self.pool.remove(index);
                if !self.shared.is_multi_queue() {
                    self.recycle(&texture);
                }
                texture
            }
            None => self.new_texture(size),
        };
        self.pooled.push(texture.clone());
        texture
    }

    pub(crate) fn shader_target(&mut self, size: (u32, u32)) -> wgpu::Texture {
        let texture = match self.shader_target_pool.iter().position(|t| (t.width(), t.height()) == size) {
            Some(index) => self.shader_target_pool.remove(index),
            None => crate::gpu::make_shader_target(self.shared.device(), size.0, size.1),
        };
        self.set_texture_layout(&texture, ImageLayout::ColorAttachment);
        self.shader_targets_used.push(texture.clone());
        texture
    }

    pub(crate) fn shader_scratch_and_waits(&mut self) -> (&mut ShaderScratch, &mut Vec<QueueSync>) {
        let device = self.shared.device();
        let scratch = self.shader_scratch.get_or_insert_with(|| ShaderScratch::new(device));
        (scratch, &mut self.pending_wgpu_waits)
    }

    pub(crate) fn push_skia_wait(&mut self, sync: QueueSync) {
        self.pending_skia_waits.push(sync);
    }

    pub(crate) fn mark_external_wgpu_texture(&mut self) {
        if let Some(sync) = self.shared.signal_from_wgpu() {
            self.pending_skia_waits.push(sync);
        }
    }

    #[cfg(test)]
    pub(crate) fn take_wgpu_waits(&mut self) -> Vec<QueueSync> {
        std::mem::take(&mut self.pending_wgpu_waits)
    }

    fn drain_skia_waits_into(&mut self, surface: &mut Surface) {
        if self.pending_skia_waits.is_empty() {
            return;
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let syncs = std::mem::take(&mut self.pending_skia_waits);
            let backend: Vec<_> = syncs.iter().map(|sync| sync.to_skia_semaphore()).collect();
            if !surface.wait(&backend, true) {
                let _ = self.shared.device().poll(wgpu::PollType::wait_indefinitely());
                for sync in syncs {
                    self.shared.recycle_unused_sync(sync);
                }
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = surface;
            self.pending_skia_waits.clear();
        }
    }

    pub(crate) fn drain_skia_waits_on_canvas(&mut self, canvas: &skia_safe::Canvas) {
        if self.pending_skia_waits.is_empty() {
            return;
        }
        // SAFETY: the canvas belongs to a live Ganesh surface for the duration of this draw call.
        if let Some(mut surface) = unsafe { canvas.surface() } {
            self.drain_skia_waits_into(&mut surface);
        } else {
            let _ = self.shared.device().poll(wgpu::PollType::wait_indefinitely());
            for sync in self.pending_skia_waits.drain(..) {
                self.shared.recycle_unused_sync(sync);
            }
        }
    }

    pub(crate) fn new_texture(&mut self, (width, height): (u32, u32)) -> wgpu::Texture {
        let texture = self.shared.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("nsh shader picture"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: SHARED_TEXTURE_USAGES,
            view_formats: &[],
        });
        self.clear(&texture);
        self.set_texture_layout(&texture, ImageLayout::ColorAttachment);
        texture
    }

    pub(crate) fn export_texture(&mut self, (width, height): (u32, u32)) -> Arc<wgpu::Texture> {
        if let Some(index) =
            self.export_pool.iter().position(|texture| (texture.width(), texture.height()) == (width, height))
        {
            let texture = self.export_pool.remove(index);
            self.set_texture_layout(&texture, ImageLayout::ShaderReadOnly);
            return Arc::new(texture);
        }
        let texture = self.shared.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("nsh shared cache"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: SHARED_TEXTURE_USAGES,
            view_formats: &[],
        });
        self.set_texture_layout(&texture, ImageLayout::Undefined);
        Arc::new(texture)
    }

    fn clear(&mut self, texture: &wgpu::Texture) {
        let view = texture.create_view(&Default::default());
        let mut encoder = self.shared.device().create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        // why: wgpu zero-fills a texture it never wrote before sampling it, which would erase what Skia drew.
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("nsh shader picture"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let (_, signal) = self.shared.submit_wgpu(encoder.finish(), &mut Vec::new(), true);
        if let Some(sync) = signal {
            self.pending_skia_waits.push(sync);
        }
    }

    pub(crate) fn texture_surface(&mut self, texture: &wgpu::Texture) -> Option<Surface> {
        let layout = self.texture_layout(texture);
        let backend = backend_texture(self.shared, texture, layout)?;
        let props = surface_props();
        let mut surface = gpu::surfaces::wrap_backend_texture(
            &mut self.context,
            &backend,
            SurfaceOrigin::TopLeft,
            None,
            ColorType::RGBA8888,
            None,
            Some(&props),
        )?;
        self.drain_skia_waits_into(&mut surface);
        self.held.push(texture.clone());
        self.unflushed += 1;
        self.gpu_in_flight = true;
        Some(surface)
    }

    pub(crate) fn read_yuv(&mut self, texture: &wgpu::Texture, planar: bool, out: &mut [u8]) -> Result<(), String> {
        let result = gpu_yuv::convert(self.shared, &mut self.yuv, texture, planar, &mut self.pending_wgpu_waits, out);
        self.set_texture_layout(texture, ImageLayout::ShaderReadOnly);
        if result.is_ok() {
            self.gpu_in_flight = false;
        }
        result
    }

    pub(crate) fn submit_yuv(&mut self, texture: &wgpu::Texture, planar: bool) -> Result<YuvRead, String> {
        let (read, done) = gpu_yuv::submit(self.shared, &mut self.yuv, texture, planar, &mut self.pending_wgpu_waits)?;
        self.set_texture_layout(texture, ImageLayout::ShaderReadOnly);
        if self.reads_reused_textures {
            self.shared.wait_submission(read.submission())?;
            self.gpu_in_flight = false;
        } else {
            self.track_async_submission(read.submission(), done, vec![texture.clone()]);
        }
        Ok(read)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn write_external_nv12(
        &mut self,
        texture: &wgpu::Texture,
        dst: &VulkanExternalBuffer,
    ) -> Result<wgpu::SubmissionIndex, String> {
        let (submission, done) = gpu_yuv::encode_to_external_nv12(
            self.shared,
            &mut self.ext_yuv,
            texture,
            dst.wgpu_buffer(),
            dst.pitch(),
            &mut self.pending_wgpu_waits,
        )?;
        self.set_texture_layout(texture, ImageLayout::ShaderReadOnly);
        self.track_async_submission(submission.clone(), done, vec![texture.clone()]);
        Ok(submission)
    }

    fn reclaim_async_entry(&mut self, entry: AsyncInFlight) {
        for texture in entry.pooled {
            if self.pool.len() >= POOLED_TEXTURES {
                let evicted = self.pool.remove(0);
                self.forget_texture_layout(&evicted);
            }
            self.pool.push(texture);
        }
        for texture in entry.shader_targets {
            if self.shader_target_pool.len() >= POOLED_SHADER_TARGETS {
                let evicted = self.shader_target_pool.remove(0);
                self.forget_texture_layout(&evicted);
            }
            self.shader_target_pool.push(texture);
        }
        drop(entry._keep_alive);
    }

    fn reclaim_async_in_flight(&mut self) {
        if self.async_in_flight.is_empty() {
            return;
        }
        let _ = self.shared.device().poll(wgpu::PollType::Poll);
        while self.async_in_flight.front().is_some_and(|entry| entry.done.load(Ordering::Acquire)) {
            if let Some(entry) = self.async_in_flight.pop_front() {
                self.reclaim_async_entry(entry);
            }
        }
        while self.async_in_flight.len() > MAX_ASYNC_IN_FLIGHT_FRAMES
            || self.async_in_flight.iter().map(|entry| entry.pooled.len()).sum::<usize>() > POOLED_TEXTURES
        {
            let Some(entry) = self.async_in_flight.pop_front() else {
                break;
            };
            let _ = self.shared.wait_submission(entry.submission.clone());
            self.reclaim_async_entry(entry);
        }
    }

    pub(crate) fn hand_back(&mut self, surface: &mut Surface, texture: &wgpu::Texture) -> bool {
        self.hand_back_all(std::slice::from_mut(surface), std::slice::from_ref(texture), false)
    }

    pub(crate) fn hand_back_final(&mut self, surface: &mut Surface, texture: &wgpu::Texture) -> bool {
        self.hand_back_all(std::slice::from_mut(surface), std::slice::from_ref(texture), true)
    }

    pub(crate) fn hand_back_all(
        &mut self,
        surfaces: &mut [Surface],
        textures: &[wgpu::Texture],
        restore_borrowed: bool,
    ) -> bool {
        debug_assert_eq!(surfaces.len(), textures.len());
        self.unflushed = self.unflushed.saturating_sub(surfaces.len());
        if surfaces.is_empty() {
            return true;
        }
        let _queue = self.context.lock_queue();
        self.drain_skia_waits_into(&mut surfaces[0]);
        let mut ok = true;
        let last = surfaces.len() - 1;
        for (surface, texture) in surfaces[..last].iter_mut().zip(&textures[..last]) {
            let state = handed_back_state(self.shared, self.texture_layout(texture));
            if self.context.flush_surface_with_texture_state(surface, &FlushInfo::default(), state.as_ref()).is_err() {
                ok = false;
            }
        }
        let last_state = handed_back_state(self.shared, self.texture_layout(&textures[last]));
        let signal_sync = self.shared.acquire_skia_signal_sync();
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        let signaled_by_skia = {
            let mut backend_sems = signal_sync.map(|sync| [sync.to_skia_semaphore()]);
            let mut info = FlushInfo::default();
            if let Some(sems) = backend_sems.as_mut() {
                // SAFETY: `backend_sems` lives until after `flush_surface_with_texture_state` returns.
                unsafe { info.set_signal_semaphores(sems) };
            }
            match self.context.flush_surface_with_texture_state(&mut surfaces[last], &info, last_state.as_ref()) {
                Ok(submitted) => submitted == gpu::SemaphoresSubmitted::Yes,
                Err(error) => {
                    ok = false;
                    error.submitted == gpu::SemaphoresSubmitted::Yes
                }
            }
        };
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let signaled_by_skia = {
            let _ = signal_sync;
            if self
                .context
                .flush_surface_with_texture_state(&mut surfaces[last], &FlushInfo::default(), last_state.as_ref())
                .is_err()
            {
                ok = false;
            }
            false
        };
        if restore_borrowed {
            self.queue_borrowed_restores();
        }
        let submitted = self.context.submit(None);
        if let Some(sync) = signal_sync {
            if signaled_by_skia && submitted {
                self.pending_wgpu_waits.push(sync);
            } else if signaled_by_skia {
                let _ = self.context.submit(gpu::SyncCpu::Yes);
                self.shared.destroy_sync(sync);
            } else {
                self.shared.recycle_unused_sync(sync);
            }
        }
        self.gpu_in_flight = true;
        ok && submitted
    }

    pub(crate) fn hand_back_readonly(&mut self, surface: &mut Surface, texture: &wgpu::Texture) -> bool {
        let state = readonly_handed_back_state(self.shared);
        self.unflushed = self.unflushed.saturating_sub(1);
        let _queue = self.context.lock_queue();
        self.drain_skia_waits_into(surface);
        // why: multi-queue workers can sample a published shared-cache texture immediately on another VkQueue.
        let sync = if self.shared.is_multi_queue() { gpu::SyncCpu::Yes } else { gpu::SyncCpu::No };
        let ok = self.context.flush_surface_with_texture_state(surface, &FlushInfo::default(), state.as_ref()).is_ok()
            && self.context.submit(sync);
        if ok {
            self.set_texture_layout(texture, ImageLayout::ShaderReadOnly);
        }
        if !self.shared.is_multi_queue() {
            self.gpu_in_flight = true;
        }
        ok
    }

    pub(crate) fn prepare_for_read_pixels(&mut self, surface: &mut Surface) {
        let _queue = self.context.lock_queue();
        self.drain_skia_waits_into(surface);
        if self.shared.backend() == wgpu::Backend::Vulkan && !self.borrowed.is_empty() {
            let _ = self.context.flush_surface(surface);
            self.queue_borrowed_restores();
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn flush_surface_submit(&mut self, surface: &mut Surface) {
        let _queue = self.context.lock_queue();
        let _ = self.context.flush_surface(surface);
        let _ = self.context.submit(None);
    }

    pub(crate) fn mark_gpu_idle(&mut self) {
        self.gpu_in_flight = false;
    }

    pub(crate) fn flush_unflushed(&mut self) {
        if self.unflushed > 0 {
            let _queue = self.context.lock_queue();
            let _ = self.context.flush_and_submit();
            self.unflushed = 0;
        }
    }

    // why: wgpu tracks a reused texture as last sampled; a clear pass returns the Vulkan image to a color attachment.
    pub(crate) fn recycle(&mut self, texture: &wgpu::Texture) {
        if self.shared.backend() != wgpu::Backend::Metal {
            self.clear(texture);
            self.set_texture_layout(texture, ImageLayout::ColorAttachment);
        }
    }

    fn texture_layout(&self, texture: &wgpu::Texture) -> ImageLayout {
        texture_layout_key(texture).map_or(ImageLayout::ColorAttachment, |key| self.layouts.get(key))
    }

    pub(crate) fn set_texture_layout(&mut self, texture: &wgpu::Texture, layout: ImageLayout) {
        if let Some(key) = texture_layout_key(texture) {
            self.layouts.set(key, layout);
        }
    }

    fn forget_texture_layout(&mut self, texture: &wgpu::Texture) {
        if let Some(key) = texture_layout_key(texture) {
            self.layouts.remove(key);
        }
    }

    pub(crate) fn texture_image(&mut self, texture: &wgpu::Texture, premultiplied: bool) -> Option<Image> {
        let index = match self.borrowed.iter().position(|borrowed| !borrowed.readonly && borrowed.texture == *texture) {
            Some(index) => index,
            None => {
                let layout = self.texture_layout(texture);
                let backend = backend_texture(self.shared, texture, layout)?;
                self.held.push(texture.clone());
                self.borrowed.push(Borrowed {
                    texture: texture.clone(),
                    backend,
                    images: [None, None],
                    layout,
                    readonly: false,
                });
                self.borrowed.len() - 1
            }
        };
        let borrowed = &mut self.borrowed[index];
        if let Some(image) = &borrowed.images[usize::from(premultiplied)] {
            return Some(image.clone());
        }
        let image = borrow_image(&mut self.context, &borrowed.backend, premultiplied)?;
        borrowed.images[usize::from(premultiplied)] = Some(image.clone());
        self.gpu_in_flight = true;
        Some(image)
    }

    pub(crate) fn can_wrap(&mut self, texture: &wgpu::Texture, premultiplied: bool) -> bool {
        backend_texture(self.shared, texture, self.texture_layout(texture))
            .is_some_and(|backend| borrow_image(&mut self.context, &backend, premultiplied).is_some())
    }

    pub(crate) fn import_readonly_texture(&mut self, texture: &Arc<wgpu::Texture>) -> Option<Image> {
        // why: another lane reuses a retired shared texture after two frames, and wgpu does not see Skia's reads of it.
        self.reads_reused_textures = true;
        let index = match self.borrowed.iter().position(|borrowed| borrowed.readonly && borrowed.texture == **texture) {
            Some(index) => index,
            None => {
                let backend = readonly_backend_texture(self.shared, texture)?;
                self.held.push((**texture).clone());
                self.borrowed.push(Borrowed {
                    texture: (**texture).clone(),
                    backend,
                    images: [None, None],
                    layout: ImageLayout::ShaderReadOnly,
                    readonly: true,
                });
                self.borrowed.len() - 1
            }
        };
        let borrowed = &mut self.borrowed[index];
        if let Some(image) = &borrowed.images[1] {
            return Some(image.clone());
        }
        let image = gpu::images::borrow_texture_from(
            &mut self.context,
            &borrowed.backend,
            SurfaceOrigin::TopLeft,
            ColorType::RGBA8888,
            AlphaType::Premul,
            None,
        )?;
        borrowed.images[1] = Some(image.clone());
        self.gpu_in_flight = true;
        Some(image)
    }

    pub(crate) fn copy_readonly_texture(&mut self, texture: &Arc<wgpu::Texture>, size: (i32, i32)) -> Option<Image> {
        let borrowed = self.import_readonly_texture(texture)?;
        let mut target = self.surface(size)?;
        let mut paint = skia_safe::Paint::default();
        paint.set_blend_mode(skia_safe::BlendMode::Src);
        target.canvas().draw_image(&borrowed, (0, 0), Some(&paint));
        let owned = target.image_snapshot();
        self.unflushed += 1;
        Some(owned)
    }

    pub(crate) fn copy_filter_output(&mut self, out_tex: &wgpu::Texture, (w, h): (u32, u32)) -> Option<Image> {
        let mut out_surface = self.surface((w as i32, h as i32))?;
        self.drain_skia_waits_into(&mut out_surface);
        let borrowed = self.texture_image(out_tex, true)?;
        let src_rect = skia_safe::Rect::from_xywh(0.0, 0.0, w as f32, h as f32);
        let mut paint = skia_safe::Paint::default();
        paint.set_blend_mode(skia_safe::BlendMode::Src);
        out_surface.canvas().draw_image_rect_with_sampling_options(
            &borrowed,
            Some((&src_rect, skia_safe::canvas::SrcRectConstraint::Strict)),
            src_rect,
            skia_safe::SamplingOptions::new(skia_safe::FilterMode::Nearest, skia_safe::MipmapMode::None),
            &paint,
        );
        let _queue = self.context.lock_queue();
        let signal_sync = self.shared.acquire_skia_signal_sync();
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        let signaled_by_skia = {
            let mut backend_sems = signal_sync.map(|sync| [sync.to_skia_semaphore()]);
            let mut info = FlushInfo::default();
            if let Some(sems) = backend_sems.as_mut() {
                // SAFETY: `backend_sems` lives until after `flush_surface_with_texture_state` returns.
                unsafe { info.set_signal_semaphores(sems) };
            }
            match self.context.flush_surface_with_texture_state(&mut out_surface, &info, None) {
                Ok(submitted) => submitted == gpu::SemaphoresSubmitted::Yes,
                Err(error) => error.submitted == gpu::SemaphoresSubmitted::Yes,
            }
        };
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let signaled_by_skia = {
            let _ = signal_sync;
            let _ = self.context.flush_surface(&mut out_surface);
            false
        };
        if self.shared.backend() == wgpu::Backend::Vulkan
            && let Some(idx) = self.borrowed.iter().position(|b| !b.readonly && b.texture == *out_tex)
        {
            let entry = self.borrowed.remove(idx);
            if entry.layout != ImageLayout::ShaderReadOnly
                && let Some(state) = handed_back_state(self.shared, entry.layout)
            {
                self.context.set_backend_texture_state(&entry.backend, &state);
                self.restoring.push(entry);
            }
        }
        let submitted = self.context.submit(None);
        if let Some(sync) = signal_sync {
            if signaled_by_skia && submitted {
                self.pending_wgpu_waits.push(sync);
            } else if signaled_by_skia {
                let _ = self.context.submit(gpu::SyncCpu::Yes);
                self.shared.destroy_sync(sync);
            } else {
                self.shared.recycle_unused_sync(sync);
            }
        }
        self.gpu_in_flight = true;
        Some(out_surface.image_snapshot())
    }

    #[cfg(test)]
    pub(crate) fn defer_drop(&mut self, textures: impl IntoIterator<Item = Arc<wgpu::Texture>>) {
        let frame = self.frame;
        self.deferred_drops.extend(textures.into_iter().map(|texture| (frame, texture, false)));
    }

    pub(crate) fn defer_drop_export(&mut self, textures: impl IntoIterator<Item = Arc<wgpu::Texture>>) {
        let frame = self.frame;
        self.deferred_drops.extend(textures.into_iter().map(|texture| (frame, texture, true)));
    }

    pub(crate) fn release_held(&mut self) {
        self.restore_borrowed();
        if !self.pending_wgpu_waits.is_empty() {
            let _queue = self.context.lock_queue();
            let _ = self.context.submit(gpu::SyncCpu::Yes);
            self.gpu_in_flight = false;
            for sync in self.pending_wgpu_waits.drain(..) {
                self.shared.recycle_unused_sync(sync);
            }
        }
        if !self.pending_skia_waits.is_empty() {
            let _ = self.shared.device().poll(wgpu::PollType::wait_indefinitely());
            for sync in self.pending_skia_waits.drain(..) {
                self.shared.recycle_unused_sync(sync);
            }
        }
        if self.shared.is_multi_queue() && self.gpu_in_flight && !self.held.is_empty() {
            let _queue = self.context.lock_queue();
            let _ = self.context.submit(gpu::SyncCpu::Yes);
            self.gpu_in_flight = false;
        }
        self.restoring.clear();
        self.held.clear();
        let pooled = std::mem::take(&mut self.pooled);
        for texture in pooled {
            if self.pool.len() >= POOLED_TEXTURES {
                let evicted = self.pool.remove(0);
                self.forget_texture_layout(&evicted);
            }
            self.pool.push(texture);
        }
        self.reclaim_async_in_flight();
        let shader_targets = std::mem::take(&mut self.shader_targets_used);
        for texture in shader_targets {
            if self.shader_target_pool.len() >= POOLED_SHADER_TARGETS {
                let evicted = self.shader_target_pool.remove(0);
                self.forget_texture_layout(&evicted);
            }
            self.shader_target_pool.push(texture);
        }
        if !self.deferred_drops.is_empty() {
            let _ = self.shared.device().poll(wgpu::PollType::Poll);
            let frame = self.frame;
            let deferred = std::mem::take(&mut self.deferred_drops);
            for (retired_at, texture, reusable_export) in deferred {
                if frame.saturating_sub(retired_at) < DEFERRED_DROP_FRAMES {
                    self.deferred_drops.push((retired_at, texture, reusable_export));
                } else if reusable_export {
                    match Arc::try_unwrap(texture) {
                        Ok(tex) => {
                            if self.export_pool.len() >= POOLED_EXPORT_TEXTURES {
                                let evicted = self.export_pool.remove(0);
                                self.forget_texture_layout(&evicted);
                            }
                            self.export_pool.push(tex);
                        }
                        Err(arc) => self.forget_texture_layout(&arc),
                    }
                } else {
                    self.forget_texture_layout(&texture);
                }
            }
        }
    }

    fn queue_borrowed_restores(&mut self) -> bool {
        let borrowed = std::mem::take(&mut self.borrowed);
        if borrowed.is_empty() || self.shared.backend() != wgpu::Backend::Vulkan {
            return false;
        }
        let mut transitioned = false;
        for entry in &borrowed {
            if entry.readonly || entry.layout == ImageLayout::ShaderReadOnly {
                continue;
            }
            if let Some(state) = handed_back_state(self.shared, entry.layout) {
                self.context.set_backend_texture_state(&entry.backend, &state);
                transitioned = true;
            }
        }
        if transitioned {
            self.restoring.extend(borrowed);
        }
        transitioned
    }

    // why: Skia leaves a sampled Vulkan image in SHADER_READ_ONLY_OPTIMAL, while wgpu expects the tracked layout on next use.
    fn restore_borrowed(&mut self) {
        if self.borrowed.is_empty() || self.shared.backend() != wgpu::Backend::Vulkan {
            self.borrowed.clear();
            return;
        }
        let _queue = self.context.lock_queue();
        if self.unflushed > 0 {
            let _ = self.context.flush_and_submit();
            self.unflushed = 0;
        }
        if self.queue_borrowed_restores() {
            let sync = if self.shared.is_multi_queue() { gpu::SyncCpu::Yes } else { gpu::SyncCpu::No };
            let _ = self.context.submit(sync);
            if self.shared.is_multi_queue() {
                self.gpu_in_flight = false;
            }
        }
    }

    pub(crate) fn texture(
        &mut self,
        pixels: &Arc<Pixels>,
        mipmapped: bool,
        raster: impl FnOnce() -> Option<Image>,
    ) -> Option<Image> {
        let frame = self.frame;
        if let Some(texture) = self
            .textures
            .iter_mut()
            .find(|texture| Arc::ptr_eq(&texture.pixels, pixels) && texture.mipmapped == mipmapped)
        {
            texture.used = frame;
            return Some(texture.image.clone());
        }
        let mips = if mipmapped { Mipmapped::Yes } else { Mipmapped::No };
        let image = raster()?.new_texture_image(&mut self.context, mips)?;
        self.textures.push(Texture { pixels: Arc::clone(pixels), mipmapped, image: image.clone(), used: frame });
        Some(image)
    }

    pub(crate) fn end_frame(&mut self) {
        let frame = self.frame;
        self.textures.retain(|texture| texture.used + 1 >= frame);
        #[cfg(target_os = "macos")]
        {
            self.io_surface_targets.retain(|entry| frame.saturating_sub(entry.used) <= IOSURFACE_CACHE_TTL_FRAMES);
            self.io_surface_planes.retain(|entry| frame.saturating_sub(entry.used) <= IOSURFACE_CACHE_TTL_FRAMES);
        }
        self.reads_reused_textures = false;
        self.frame += 1;
    }

    pub(crate) fn blend(&mut self, batch: &Batch<'_>) -> Result<Option<wgpu::SubmissionIndex>, String> {
        let outcome = gpu_blend::blend(self.shared, &mut self.blend, batch, &mut self.pending_wgpu_waits)?;
        for texture in batch.frames {
            self.set_texture_layout(texture, ImageLayout::ShaderReadOnly);
        }
        if let Some(sync) = outcome.signal {
            self.pending_skia_waits.push(sync);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let (Some(submission), Some(done)) = (&outcome.submission, outcome.done) {
            #[cfg(target_os = "macos")]
            let keep_alive = match &batch.resolve {
                Some(gpu_blend::Resolve::Biplanar { plane_y, plane_uv }) => vec![plane_y.clone(), plane_uv.clone()],
                Some(gpu_blend::Resolve::BgraSurface(bgra)) => vec![bgra.clone()],
                _ => Vec::new(),
            };
            #[cfg(target_os = "linux")]
            let keep_alive = Vec::new();
            self.track_async_submission(submission.clone(), done, keep_alive);
        }
        Ok(outcome.submission)
    }

    pub(crate) fn read_blend(&mut self, submission: wgpu::SubmissionIndex, out: &mut [u8]) -> Result<(), String> {
        let result = gpu_blend::read_pixels(self.shared, &mut self.blend, submission, out);
        if result.is_ok() {
            self.gpu_in_flight = false;
        }
        result
    }

    pub(crate) fn read_blend_yuv(&mut self, submission: wgpu::SubmissionIndex, out: &mut [u8]) -> Result<(), String> {
        let result = gpu_blend::read_yuv(self.shared, &mut self.blend, submission, out);
        if result.is_ok() {
            self.gpu_in_flight = false;
        }
        result
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn blend_target(&self) -> Option<wgpu::Texture> {
        self.blend.as_ref().map(|buffers| buffers.target.clone())
    }

    pub(crate) fn max_filter_atlas_side(&self) -> u32 {
        gpu_filter::max_atlas_side(self.shared.device())
    }

    pub(crate) fn prepare_filter_atlas(&mut self, size: (u32, u32)) -> wgpu::Texture {
        self.reads_reused_textures = true;
        let prev_keys: [Option<u64>; 3] = self
            .filter_atlas
            .as_ref()
            .map_or([None; 3], |atlas| std::array::from_fn(|i| texture_layout_key(&atlas.textures()[i])));
        let (atlas, clear_sync) = gpu_filter::prepare_atlas(self.shared, &mut self.filter_atlas, size);
        let current_keys: [Option<u64>; 3] = std::array::from_fn(|i| texture_layout_key(&atlas.textures()[i]));
        let src = atlas.src_texture().clone();
        for key in prev_keys.into_iter().flatten() {
            if !current_keys.contains(&Some(key)) {
                self.layouts.remove(key);
            }
        }
        if let Some(sync) = clear_sync {
            self.set_texture_layout(&src, ImageLayout::ColorAttachment);
            self.pending_skia_waits.push(sync);
        } else if !self.shared.is_multi_queue() {
            self.recycle(&src);
        }
        src
    }

    pub(crate) fn run_filter_atlas(&mut self, tiles: &[FilterTile]) -> Option<wgpu::Texture> {
        let atlas = self.filter_atlas.as_mut()?;
        let (texture, touched, signal) =
            gpu_filter::run_with_layout(self.shared, atlas, tiles, &mut self.pending_wgpu_waits, true);
        let textures = atlas.textures().clone();
        for (tex, layout) in textures.iter().zip(touched) {
            if let Some(layout) = layout {
                self.set_texture_layout(tex, layout);
            }
        }
        if let Some(sync) = signal {
            self.pending_skia_waits.push(sync);
        }
        Some(texture)
    }
}

fn surface_props() -> SurfaceProps {
    SurfaceProps::new(SurfacePropsFlags::default(), PixelGeometry::Unknown)
}

#[cfg(target_os = "macos")]
fn backend_texture(
    _shared: &SharedGpuContext,
    texture: &wgpu::Texture,
    _layout: ImageLayout,
) -> Option<BackendTexture> {
    use skia_safe::gpu::{backend_textures, mtl};
    // SAFETY: the raw texture is only read; wgpu keeps it alive while the caller holds `texture`.
    let hal = unsafe { texture.as_hal::<wgpu::hal::api::Metal>() }?;
    // SAFETY: a live MTLTexture; Skia retains its own reference to it.
    let info = unsafe { mtl::TextureInfo::new(std::ptr::from_ref(hal.raw_handle()).cast()) };
    let size = (texture.width() as i32, texture.height() as i32);
    // SAFETY: the info names a live 2D texture of this size without mipmaps.
    Some(unsafe { backend_textures::make_mtl(size, Mipmapped::No, &info, "nsh shader") })
}

#[cfg(target_os = "macos")]
fn readonly_backend_texture(shared: &SharedGpuContext, texture: &wgpu::Texture) -> Option<BackendTexture> {
    backend_texture(shared, texture, ImageLayout::ShaderReadOnly)
}

#[cfg(target_os = "macos")]
fn handed_back_state(_shared: &SharedGpuContext, _layout: ImageLayout) -> Option<gpu::MutableTextureState> {
    None
}

#[cfg(target_os = "macos")]
fn readonly_handed_back_state(_shared: &SharedGpuContext) -> Option<gpu::MutableTextureState> {
    None
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl ImageLayout {
    fn to_vk(self) -> skia_safe::gpu::vk::ImageLayout {
        match self {
            Self::ColorAttachment => skia_safe::gpu::vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            Self::General => skia_safe::gpu::vk::ImageLayout::GENERAL,
            Self::Undefined => skia_safe::gpu::vk::ImageLayout::UNDEFINED,
            Self::ShaderReadOnly => skia_safe::gpu::vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn texture_layout_key(texture: &wgpu::Texture) -> Option<u64> {
    use ash::vk::Handle;
    // SAFETY: the raw image handle is only read for lookup; wgpu keeps the texture alive during the call.
    let hal = unsafe { texture.as_hal::<wgpu::hal::api::Vulkan>() }?;
    // SAFETY: as above.
    Some(unsafe { hal.raw_handle() }.as_raw())
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn texture_layout_key(_texture: &wgpu::Texture) -> Option<u64> {
    None
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn backend_texture(shared: &SharedGpuContext, texture: &wgpu::Texture, layout: ImageLayout) -> Option<BackendTexture> {
    backend_texture_with_layout(shared, texture, layout.to_vk())
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn readonly_backend_texture(shared: &SharedGpuContext, texture: &wgpu::Texture) -> Option<BackendTexture> {
    backend_texture_with_layout(shared, texture, skia_safe::gpu::vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn backend_texture_with_layout(
    shared: &SharedGpuContext,
    texture: &wgpu::Texture,
    layout: skia_safe::gpu::vk::ImageLayout,
) -> Option<BackendTexture> {
    use ash::vk::{Handle, ImageUsageFlags};
    use skia_safe::gpu::{backend_textures, vk};
    let family = shared.queue_family()?;
    // SAFETY: the raw image is only read; wgpu keeps it alive while the lane holds `texture`.
    let hal = unsafe { texture.as_hal::<wgpu::hal::api::Vulkan>() }?;
    // SAFETY: as above.
    let image = unsafe { hal.raw_handle() };
    // SAFETY: the lane holds the wgpu texture, and with it the image, until the GPU is done with it.
    let mut info = unsafe {
        vk::ImageInfo::new(
            image.as_raw() as _,
            vk::Alloc::default(),
            vk::ImageTiling::OPTIMAL,
            layout,
            vk::Format::R8G8B8A8_UNORM,
            1,
            family,
            None,
            None,
            None,
        )
    };
    info.image_usage_flags = (ImageUsageFlags::COLOR_ATTACHMENT
        | ImageUsageFlags::SAMPLED
        | ImageUsageFlags::TRANSFER_SRC
        | ImageUsageFlags::TRANSFER_DST)
        .as_raw();
    let size = (texture.width() as i32, texture.height() as i32);
    // SAFETY: the info describes the live image wgpu made for `texture`.
    Some(unsafe { backend_textures::make_vk(size, &info, "nsh shader") })
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn handed_back_state(shared: &SharedGpuContext, layout: ImageLayout) -> Option<gpu::MutableTextureState> {
    // why: wgpu tracks each image in its last-used layout and transitions from that layout on the next pass.
    let target = if layout == ImageLayout::Undefined { ImageLayout::ColorAttachment } else { layout };
    let family = shared.queue_family()?;
    Some(gpu::vk::mutable_texture_states::new_vulkan(target.to_vk(), family))
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn readonly_handed_back_state(shared: &SharedGpuContext) -> Option<gpu::MutableTextureState> {
    let family = shared.queue_family()?;
    Some(gpu::vk::mutable_texture_states::new_vulkan(gpu::vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, family))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn backend_texture(
    _shared: &SharedGpuContext,
    _texture: &wgpu::Texture,
    _layout: ImageLayout,
) -> Option<BackendTexture> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn readonly_backend_texture(_shared: &SharedGpuContext, _texture: &wgpu::Texture) -> Option<BackendTexture> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn handed_back_state(_shared: &SharedGpuContext, _layout: ImageLayout) -> Option<gpu::MutableTextureState> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn readonly_handed_back_state(_shared: &SharedGpuContext) -> Option<gpu::MutableTextureState> {
    None
}

#[cfg(test)]
thread_local! {
    pub(crate) static REFUSE_TO_WRAP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn borrow_image(context: &mut gpu::DirectContext, backend: &BackendTexture, premultiplied: bool) -> Option<Image> {
    #[cfg(test)]
    if REFUSE_TO_WRAP.get() {
        return None;
    }
    let alpha = if premultiplied { AlphaType::Premul } else { AlphaType::Unpremul };
    gpu::images::borrow_texture_from(context, backend, SurfaceOrigin::TopLeft, ColorType::RGBA8888, alpha, None)
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use super::{GpuLane, ImageLayout, LayoutTracker, read_mapped};
    use crate::SharedGpuContext;

    #[test]
    fn every_worker_gets_its_frame_when_many_poll_one_device() {
        const BYTES: u64 = 256;
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        std::thread::scope(|scope| {
            for worker in 0..24u8 {
                scope.spawn(move || {
                    let buffer = |usage| {
                        shared.device().create_buffer(&wgpu::BufferDescriptor {
                            label: None,
                            size: BYTES,
                            usage,
                            mapped_at_creation: false,
                        })
                    };
                    let source = buffer(wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST);
                    let readback = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
                    let mut out = [0; BYTES as usize];
                    for turn in 0..2000 {
                        let expected = [worker.wrapping_add(turn as u8); BYTES as usize];
                        let submission = {
                            let _queue = shared.lock_queue();
                            shared.queue().write_buffer(&source, 0, &expected);
                            let mut encoder = shared.device().create_command_encoder(&Default::default());
                            encoder.copy_buffer_to_buffer(&source, 0, &readback, 0, None);
                            shared.queue().submit([encoder.finish()])
                        };
                        read_mapped(shared.device(), &readback, submission, "the frame", &mut out)
                            .unwrap_or_else(|error| panic!("worker {worker}, turn {turn}: {error}"));
                        readback.unmap();
                        assert_eq!(out, expected);
                    }
                });
            }
        });
    }

    #[test]
    fn layout_tracker_defaults_tracks_general_and_shader_read_only_and_resets_to_color_attachment() {
        let mut tracker = LayoutTracker::default();
        assert_eq!(tracker.get(1), ImageLayout::ColorAttachment);
        tracker.set(1, ImageLayout::General);
        assert_eq!(tracker.get(1), ImageLayout::General);
        tracker.set(2, ImageLayout::ShaderReadOnly);
        assert_eq!(tracker.get(2), ImageLayout::ShaderReadOnly);
        assert_eq!(tracker.entries.len(), 2);
        tracker.set(1, ImageLayout::ColorAttachment);
        assert_eq!(tracker.get(1), ImageLayout::ColorAttachment);
        assert_eq!(tracker.entries.len(), 1);
        tracker.remove(2);
        assert_eq!(tracker.get(2), ImageLayout::ColorAttachment);
        assert!(tracker.entries.is_empty());
    }

    #[test]
    fn layout_tracker_evicts_oldest_entries_past_limit() {
        let mut tracker = LayoutTracker::new(2);
        tracker.set(1, ImageLayout::General);
        tracker.set(2, ImageLayout::ShaderReadOnly);
        tracker.set(1, ImageLayout::ShaderReadOnly);
        tracker.set(3, ImageLayout::General);
        assert_eq!(tracker.entries.len(), 2);
        assert_eq!(tracker.get(1), ImageLayout::ShaderReadOnly);
        assert_eq!(tracker.get(2), ImageLayout::ColorAttachment);
        assert_eq!(tracker.get(3), ImageLayout::General);
    }

    #[test]
    fn a_lane_closes_only_when_no_other_thread_uses_its_vulkan_queue() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        if shared.backend() != wgpu::Backend::Vulkan || shared.ganesh_available().is_err() {
            return;
        }
        let (step, steps) = mpsc::channel();
        let (close, closing) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let lane = GpuLane::open().expect("a lane");
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            let slot = lane.context.queue_index();
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            let slot = 0usize;
            step.send(slot).expect("the test waits");
            closing.recv().expect("the test says when");
            drop(lane);
            step.send(usize::MAX).expect("the test waits");
        });
        let slot = steps.recv().expect("lane opened");
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        let queue = shared.lock_ganesh_queue(slot);
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let queue = {
            let _ = slot;
            shared.lock_queue()
        };
        close.send(()).expect("the lane waits");
        assert!(steps.recv_timeout(Duration::from_millis(300)).is_err(), "the lane closed while its queue was in use");
        drop(queue);
        assert_eq!(steps.recv(), Ok(usize::MAX));
        worker.join().expect("the lane's thread");
    }

    #[test]
    fn shader_target_pool_reuses_same_sized_textures_across_frames_without_aliasing() {
        let Ok(mut lane) = GpuLane::open() else {
            return;
        };
        let a = lane.shader_target((16, 16));
        let b = lane.shader_target((16, 16));
        assert_ne!(a, b, "two targets in the same frame must not alias");
        lane.release_held();
        assert_eq!(lane.shader_target_pool.len(), 2);
        let c = lane.shader_target((16, 16));
        assert!(c == a || c == b, "next frame reuses a pooled shader target");
        lane.release_held();
    }

    #[test]
    fn a_texture_borrowed_twice_in_a_frame_is_wrapped_once() {
        let Ok(mut lane) = GpuLane::open() else {
            return;
        };
        let texture = lane.shared_texture((8, 8));
        let first = lane.texture_image(&texture, true).expect("a borrowed image");
        let again = lane.texture_image(&texture, true).expect("the image again");
        let unpremultiplied = lane.texture_image(&texture, false).expect("an unpremultiplied image");
        assert_eq!(first.unique_id(), again.unique_id(), "a repeat borrow reuses the image");
        assert_ne!(first.unique_id(), unpremultiplied.unique_id());
        assert_eq!(lane.borrowed.len(), 1, "one backend texture, and one restore, per image");
        assert_eq!(lane.held.len(), 1);
        lane.release_held();
        assert!(lane.borrowed.is_empty());
    }

    #[test]
    fn defer_drop_retains_textures_across_release_held_and_end_frame() {
        let Ok(mut lane) = GpuLane::open() else {
            return;
        };
        let texture = std::sync::Arc::new(lane.new_texture((4, 4)));
        let weak = std::sync::Arc::downgrade(&texture);
        lane.defer_drop([texture]);
        lane.release_held();
        assert_eq!(lane.deferred_drops.len(), 1);
        assert!(weak.upgrade().is_some());
        lane.end_frame();
        lane.release_held();
        assert_eq!(lane.deferred_drops.len(), 1);
        assert!(weak.upgrade().is_some());
        lane.end_frame();
        lane.release_held();
        assert!(lane.deferred_drops.is_empty());
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn the_texture_pool_keeps_the_newest_size_after_several_resizes() {
        let Ok(mut lane) = GpuLane::open() else {
            return;
        };
        for side in [8u32, 16, 24] {
            let _textures: Vec<_> = (0..8).map(|_| lane.shared_texture((side, side))).collect();
            lane.release_held();
        }
        assert_eq!(lane.pool.iter().filter(|texture| texture.width() == 24).count(), 8);
    }
}
