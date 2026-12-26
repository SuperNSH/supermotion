use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use nsh_scene::display::Pixels;
use rustc_hash::FxHashMap;
use skia_safe::{
    AlphaType, ColorType, Image, ImageInfo, PixelGeometry, Surface, SurfaceProps, SurfacePropsFlags,
    gpu::{self, BackendTexture, Budgeted, FlushInfo, Mipmapped, SurfaceOrigin},
};

use crate::{
    RenderError,
    gpu::SHARED_TEXTURE_USAGES,
    gpu_blend::{self, Batch, BlendBuffers},
    gpu_context::{GaneshContext, SharedGpuContext},
    gpu_filter::{self, FilterAtlas, FilterTile},
    gpu_yuv::{self, YuvBuffers},
};

const RESOURCE_CACHE_BYTES: usize = 512 << 20;
const POOLED_TEXTURES: usize = 16;
const DEFERRED_DROP_FRAMES: u64 = 2;
pub(crate) const MAP_PENDING: u8 = 0;
const MAP_READY: u8 = 1;
const MAP_FAILED: u8 = 2;

pub(crate) fn read_mapped(
    device: &wgpu::Device,
    readback: &wgpu::Buffer,
    map_state: &Arc<AtomicU8>,
    submission: wgpu::SubmissionIndex,
    label: &str,
    out: &mut [u8],
) -> Result<(), String> {
    let state = Arc::clone(map_state);
    state.store(MAP_PENDING, Ordering::Release);
    readback.slice(..).map_async(wgpu::MapMode::Read, move |result| {
        state.store(if result.is_ok() { MAP_READY } else { MAP_FAILED }, Ordering::Release);
    });
    device
        .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
        .map_err(|error| format!("waiting for {label}: {error}"))?;
    let mut status = map_state.load(Ordering::Acquire);
    if status == MAP_PENDING {
        device.poll(wgpu::PollType::Poll).map_err(|error| format!("waiting for {label}: {error}"))?;
        status = map_state.load(Ordering::Acquire);
    }
    if status == MAP_PENDING {
        device.poll(wgpu::PollType::wait_indefinitely()).map_err(|error| format!("waiting for {label}: {error}"))?;
        status = map_state.load(Ordering::Acquire);
    }
    match status {
        MAP_READY => {}
        MAP_FAILED => return Err(format!("mapping {label} failed")),
        _ => return Err(format!("{label} was never mapped")),
    }
    let data = readback.slice(..).get_mapped_range().map_err(|error| format!("reading {label}: {error}"))?;
    out.copy_from_slice(&data);
    Ok(())
}

pub(crate) struct GpuLane {
    shared: &'static SharedGpuContext,
    context: GaneshContext<'static>,
    textures: Vec<Texture>,
    pub(crate) frame: u64,
    pub(crate) held: Vec<wgpu::Texture>,
    borrowed: Vec<Borrowed>,
    pool: Vec<wgpu::Texture>,
    pooled: Vec<wgpu::Texture>,
    deferred_drops: Vec<(u64, Arc<wgpu::Texture>)>,
    yuv: Option<YuvBuffers>,
    blend: Option<BlendBuffers>,
    filter_atlas: Option<FilterAtlas>,
    #[cfg(target_os = "macos")]
    io_surface: Option<IoSurfaceCache>,
    pub(crate) unflushed: usize,
    layouts: LayoutTracker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageLayout {
    ColorAttachment,
    General,
    #[cfg_attr(not(any(target_os = "linux", target_os = "windows", test)), allow(dead_code))]
    ShaderReadOnly,
}

#[derive(Default)]
struct LayoutTracker {
    entries: FxHashMap<u64, ImageLayout>,
}

impl LayoutTracker {
    fn get(&self, key: u64) -> ImageLayout {
        self.entries.get(&key).copied().unwrap_or(ImageLayout::ColorAttachment)
    }

    fn set(&mut self, key: u64, layout: ImageLayout) {
        if layout == ImageLayout::ColorAttachment {
            self.entries.remove(&key);
        } else {
            self.entries.insert(key, layout);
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
pub(crate) struct IoSurfaceTarget {
    pub(crate) surface: Surface,
    pub(crate) key: IoSurfaceKey,
    pub(crate) _texture: objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLTexture>>,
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
            pool: Vec::new(),
            pooled: Vec::new(),
            deferred_drops: Vec::new(),
            yuv: None,
            blend: None,
            filter_atlas: None,
            #[cfg(target_os = "macos")]
            io_surface: None,
            unflushed: 0,
            layouts: LayoutTracker::default(),
        })
    }

    pub(crate) fn shared(&self) -> &'static SharedGpuContext {
        self.shared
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
        use objc2_metal::{MTLDevice, MTLPixelFormat, MTLTextureDescriptor, MTLTextureUsage};
        use skia_safe::{
            gpu::{backend_textures, mtl},
            surface::ContentChangeMode,
        };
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
            return Some(IoSurfaceTarget { surface: cached.surface, key, _texture: texture });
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
        Some(IoSurfaceTarget { surface, key, _texture: texture })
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
    pub(crate) fn import_io_surface_plane(
        &self,
        io_surface: &objc2_io_surface::IOSurfaceRef,
        plane: usize,
        (width, height): (u32, u32),
        format: wgpu::TextureFormat,
    ) -> Option<wgpu::Texture> {
        use objc2_metal::{MTLDevice, MTLPixelFormat, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage};
        let mtl_format = match format {
            wgpu::TextureFormat::R8Unorm => MTLPixelFormat::R8Unorm,
            wgpu::TextureFormat::Rg8Unorm => MTLPixelFormat::RG8Unorm,
            _ => return None,
        };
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
            label: Some("nsh 420v plane"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        // SAFETY: hal_texture wraps a valid IOSurface-backed MTLTexture owned for this frame only.
        Some(unsafe {
            self.shared.device().create_texture_from_hal::<wgpu::hal::api::Metal>(
                hal_texture,
                &desc,
                wgpu::TextureUses::STORAGE_WRITE_ONLY,
            )
        })
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn write_biplanar_io_surface(
        &self,
        src: &wgpu::Texture,
        y_surface: &objc2_io_surface::IOSurfaceRef,
        uv_surface: &objc2_io_surface::IOSurfaceRef,
    ) -> Result<(), String> {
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
        gpu_yuv::encode_biplanar(self.shared, &mut encoder, src, &plane_y, &plane_uv)?;
        let submission = self.shared.queue().submit([encoder.finish()]);
        self.shared
            .device()
            .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
            .map_err(|error| format!("waiting for the 420v IOSurface write: {error}"))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn finish_on_gpu(&mut self) -> bool {
        self.context.flush_submit_and_sync_cpu().is_ok()
    }

    pub(crate) fn shared_texture(&mut self, size: (u32, u32)) -> wgpu::Texture {
        let texture = match self.pool.iter().position(|texture| (texture.width(), texture.height()) == size) {
            Some(index) => {
                let texture = self.pool.remove(index);
                self.recycle(&texture);
                texture
            }
            None => self.new_texture(size),
        };
        self.pooled.push(texture.clone());
        texture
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

    fn clear(&self, texture: &wgpu::Texture) {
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
        let _queue = self.shared.lock_queue();
        self.shared.queue().submit([encoder.finish()]);
    }

    pub(crate) fn texture_surface(&mut self, texture: &wgpu::Texture) -> Option<Surface> {
        let layout = self.texture_layout(texture);
        let backend = backend_texture(self.shared, texture, layout)?;
        let props = surface_props();
        let surface = gpu::surfaces::wrap_backend_texture(
            &mut self.context,
            &backend,
            SurfaceOrigin::TopLeft,
            None,
            ColorType::RGBA8888,
            None,
            Some(&props),
        )?;
        self.held.push(texture.clone());
        self.unflushed += 1;
        Some(surface)
    }

    pub(crate) fn read_yuv(&mut self, texture: &wgpu::Texture, planar: bool, out: &mut [u8]) -> Result<(), String> {
        gpu_yuv::convert(self.shared, &mut self.yuv, texture, planar, out)
    }

    pub(crate) fn hand_back(&mut self, surface: &mut Surface) -> bool {
        self.hand_back_all(std::slice::from_mut(surface))
    }

    pub(crate) fn hand_back_all(&mut self, surfaces: &mut [Surface]) -> bool {
        let state = handed_back_state(self.shared, ImageLayout::ColorAttachment);
        self.unflushed = self.unflushed.saturating_sub(surfaces.len());
        let _queue = self.shared.lock_queue();
        surfaces.iter_mut().all(|surface| {
            self.context.flush_surface_with_texture_state(surface, &FlushInfo::default(), state.as_ref()).is_ok()
        }) && self.context.submit(None)
    }

    pub(crate) fn hand_back_readonly(&mut self, surface: &mut Surface) -> bool {
        let state = readonly_handed_back_state(self.shared);
        self.unflushed = self.unflushed.saturating_sub(1);
        let _queue = self.shared.lock_queue();
        self.context.flush_surface_with_texture_state(surface, &FlushInfo::default(), state.as_ref()).is_ok()
            && self.context.submit(None)
    }

    pub(crate) fn flush_unflushed(&mut self) {
        if self.unflushed > 0 {
            let _queue = self.shared.lock_queue();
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

    fn set_texture_layout(&mut self, texture: &wgpu::Texture, layout: ImageLayout) {
        if let Some(key) = texture_layout_key(texture) {
            self.layouts.set(key, layout);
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
        let alpha = if premultiplied { AlphaType::Premul } else { AlphaType::Unpremul };
        let image = gpu::images::borrow_texture_from(
            &mut self.context,
            &borrowed.backend,
            SurfaceOrigin::TopLeft,
            ColorType::RGBA8888,
            alpha,
            None,
        )?;
        borrowed.images[usize::from(premultiplied)] = Some(image.clone());
        Some(image)
    }

    pub(crate) fn import_readonly_texture(&mut self, texture: &Arc<wgpu::Texture>) -> Option<Image> {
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

    pub(crate) fn defer_drop(&mut self, textures: impl IntoIterator<Item = Arc<wgpu::Texture>>) {
        let frame = self.frame;
        self.deferred_drops.extend(textures.into_iter().map(|texture| (frame, texture)));
    }

    pub(crate) fn release_held(&mut self) {
        self.restore_borrowed();
        self.held.clear();
        for texture in self.pooled.drain(..) {
            if self.pool.len() >= POOLED_TEXTURES {
                self.pool.remove(0);
            }
            self.pool.push(texture);
        }
        let _ = self.shared.device().poll(wgpu::PollType::Poll);
        let frame = self.frame;
        self.deferred_drops.retain(|(retired_at, _)| frame.saturating_sub(*retired_at) < DEFERRED_DROP_FRAMES);
    }

    // why: Skia leaves a sampled Vulkan image in SHADER_READ_ONLY_OPTIMAL, while wgpu expects the tracked layout on next use.
    fn restore_borrowed(&mut self) {
        let borrowed = std::mem::take(&mut self.borrowed);
        if borrowed.is_empty() || self.shared.backend() != wgpu::Backend::Vulkan {
            return;
        }
        let _queue = self.shared.lock_queue();
        let _ = self.context.flush_and_submit();
        for entry in &borrowed {
            let state = if entry.readonly {
                readonly_handed_back_state(self.shared)
            } else {
                handed_back_state(self.shared, entry.layout)
            };
            if let Some(state) = state {
                self.context.set_backend_texture_state(&entry.backend, &state);
            }
        }
        self.context.submit(None);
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
        self.frame += 1;
    }

    pub(crate) fn blend(&mut self, batch: &Batch<'_>) -> Result<Option<wgpu::SubmissionIndex>, String> {
        gpu_blend::blend(self.shared, &mut self.blend, batch)
    }

    pub(crate) fn read_blend(&mut self, submission: wgpu::SubmissionIndex, out: &mut [u8]) -> Result<(), String> {
        gpu_blend::read_pixels(self.shared, &mut self.blend, submission, out)
    }

    pub(crate) fn read_blend_yuv(&mut self, submission: wgpu::SubmissionIndex, out: &mut [u8]) -> Result<(), String> {
        gpu_blend::read_yuv(self.shared, &mut self.blend, submission, out)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn blend_target(&self) -> Option<wgpu::Texture> {
        self.blend.as_ref().map(|buffers| buffers.target.clone())
    }

    pub(crate) fn max_filter_atlas_side(&self) -> u32 {
        gpu_filter::max_atlas_side(self.shared.device())
    }

    pub(crate) fn prepare_filter_atlas(&mut self, size: (u32, u32)) -> wgpu::Texture {
        let atlas = gpu_filter::prepare_atlas(self.shared, &mut self.filter_atlas, size);
        let src = atlas.src_texture().clone();
        self.recycle(&src);
        src
    }

    pub(crate) fn run_filter_atlas(&mut self, tiles: &[FilterTile]) -> Option<wgpu::Texture> {
        let atlas = self.filter_atlas.as_mut()?;
        let (texture, layout) = gpu_filter::run_with_layout(self.shared, atlas, tiles);
        self.set_texture_layout(&texture, layout);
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
    let family = shared.queue_family()?;
    Some(gpu::vk::mutable_texture_states::new_vulkan(layout.to_vk(), family))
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
mod tests {
    use std::{sync::mpsc, time::Duration};

    use super::{GpuLane, ImageLayout, LayoutTracker};
    use crate::SharedGpuContext;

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
    }

    #[test]
    fn a_lane_closes_only_when_no_other_thread_uses_the_vulkan_queue() {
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
            step.send("open").expect("the test waits");
            closing.recv().expect("the test says when");
            drop(lane);
            step.send("closed").expect("the test waits");
        });
        assert_eq!(steps.recv(), Ok("open"));
        let queue = shared.lock_queue();
        close.send(()).expect("the lane waits");
        assert!(steps.recv_timeout(Duration::from_millis(300)).is_err(), "the lane closed while the queue was in use");
        drop(queue);
        assert_eq!(steps.recv(), Ok("closed"));
        worker.join().expect("the lane's thread");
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
