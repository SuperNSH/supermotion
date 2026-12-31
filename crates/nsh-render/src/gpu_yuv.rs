use std::sync::{Arc, Mutex, OnceLock, PoisonError, atomic::AtomicBool};

use crate::gpu_context::{QueueSync, SharedGpuContext, TrackedVram};

const WORKGROUP_X: u32 = 16;
const WORKGROUP_Y: u32 = 4;
pub(crate) const BLOCK_WIDTH: u32 = 8;
const MAX_CACHED_GROUPS: usize = 16;
const MAX_IDLE_READBACKS: usize = 4;
#[cfg(any(target_os = "linux", test))]
const MAX_EXT_CACHED_GROUPS: usize = 16;
#[cfg(any(target_os = "macos", test))]
const MAX_BIPLANAR_CACHED_GROUPS: usize = 16;
const MAX_DECODE_READBACK_SLOTS: usize = 4;

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodePlaneFormat {
    Nv12 = 0,
    P010le = 1,
    Yuv420p = 2,
    Yuv420p10le = 3,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeMatrix {
    Bt601 = 0,
    Bt709 = 1,
    Bt2020 = 2,
    Smpte240 = 3,
    Fcc = 4,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeTransfer {
    Sdr = 0,
    Pq = 1,
    Hlg = 2,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeToneMapping {
    Auto = 0,
    None = 1,
    Aces = 2,
    Neutral = 3,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DecodeParams {
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub matrix: u32,
    pub full_range: u32,
    pub transfer: u32,
    pub tone_mapping: u32,
    pub wide_gamut: u32,
    pub siting_left: u32,
    pub siting_top: u32,
    pub peak_nits: f32,
    pub _pad: u32,
}

impl DecodeParams {
    pub fn new(
        width: u32,
        height: u32,
        format: DecodePlaneFormat,
        matrix: DecodeMatrix,
        full_range: bool,
        transfer: DecodeTransfer,
        tone_mapping: DecodeToneMapping,
        wide_gamut: bool,
        siting_left: bool,
        siting_top: bool,
        peak_nits: f32,
    ) -> Self {
        Self {
            width,
            height,
            format: format as u32,
            matrix: matrix as u32,
            full_range: u32::from(full_range),
            transfer: transfer as u32,
            tone_mapping: tone_mapping as u32,
            wide_gamut: u32::from(wide_gamut),
            siting_left: u32::from(siting_left),
            siting_top: u32::from(siting_top),
            peak_nits,
            _pad: 0,
        }
    }
}

struct DecodeConverter {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

struct Converter {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

#[cfg(any(target_os = "macos", test))]
struct BiplanarConverter {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

#[cfg(any(target_os = "macos", test))]
struct BiplanarGroup {
    src: wgpu::Texture,
    plane_y: wgpu::Texture,
    plane_uv: wgpu::Texture,
    group: wgpu::BindGroup,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Default)]
pub(crate) struct BiplanarYuv {
    groups: Vec<BiplanarGroup>,
}

#[cfg(any(target_os = "macos", test))]
impl BiplanarYuv {
    fn group(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        src: &wgpu::Texture,
        plane_y: &wgpu::Texture,
        plane_uv: &wgpu::Texture,
    ) -> &wgpu::BindGroup {
        if let Some(index) =
            self.groups.iter().position(|e| e.src == *src && e.plane_y == *plane_y && e.plane_uv == *plane_uv)
        {
            if index + 1 != self.groups.len() {
                let entry = self.groups.remove(index);
                self.groups.push(entry);
            }
            return &self.groups.last().expect("group present").group;
        }
        let src_view = src.create_view(&Default::default());
        let y_view = plane_y.create_view(&Default::default());
        let uv_view = plane_uv.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nsh yuv biplanar"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&src_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&y_view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&uv_view) },
            ],
        });
        if self.groups.len() >= MAX_BIPLANAR_CACHED_GROUPS {
            self.groups.remove(0);
        }
        self.groups.push(BiplanarGroup {
            src: src.clone(),
            plane_y: plane_y.clone(),
            plane_uv: plane_uv.clone(),
            group,
        });
        &self.groups.last().expect("group inserted").group
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) struct ExternalYuv {
    frame: wgpu::Buffer,
    params: (u32, u32, u32),
    groups: Vec<(wgpu::Texture, wgpu::Buffer, wgpu::BindGroup)>,
}

#[cfg(any(target_os = "linux", test))]
impl ExternalYuv {
    fn group(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        texture: &wgpu::Texture,
        dst: &wgpu::Buffer,
    ) -> &wgpu::BindGroup {
        if let Some(index) = self.groups.iter().position(|(t, b, _)| t == texture && b == dst) {
            if index + 1 != self.groups.len() {
                let entry = self.groups.remove(index);
                self.groups.push(entry);
            }
            return &self.groups.last().expect("group present").2;
        }
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nsh yuv ext"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: dst.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.frame.as_entire_binding() },
            ],
        });
        if self.groups.len() >= MAX_EXT_CACHED_GROUPS {
            self.groups.remove(0);
        }
        self.groups.push((texture.clone(), dst.clone(), group));
        &self.groups.last().expect("group inserted").2
    }
}

struct Readback {
    buffer: wgpu::Buffer,
    _vram: TrackedVram,
}

pub struct YuvRead {
    device: wgpu::Device,
    submission: wgpu::SubmissionIndex,
    readback: Readback,
    idle: Arc<Mutex<Vec<Readback>>>,
}

impl YuvRead {
    pub(crate) fn submission(&self) -> wgpu::SubmissionIndex {
        self.submission.clone()
    }

    pub fn finish(self, out: &mut [u8]) -> Result<(), String> {
        let Self { device, submission, readback, idle } = self;
        // why: a failed read can leave the buffer mapped, and a copy into a mapped buffer is invalid, so only a read one is reused.
        crate::gpu_lane::read_mapped(&device, &readback.buffer, submission, "the YUV frame", out)?;
        readback.buffer.unmap();
        let mut idle = idle.lock().unwrap_or_else(PoisonError::into_inner);
        if idle.len() < MAX_IDLE_READBACKS {
            idle.push(readback);
        }
        Ok(())
    }
}

pub(crate) struct YuvBuffers {
    size: (u32, u32),
    planar: Option<bool>,
    planes: wgpu::Buffer,
    idle: Arc<Mutex<Vec<Readback>>>,
    frame: wgpu::Buffer,
    groups: Vec<(wgpu::Texture, wgpu::BindGroup)>,
    _vram: TrackedVram,
}

impl YuvBuffers {
    fn readback(&self, shared: &SharedGpuContext) -> Readback {
        let idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner).pop();
        idle.unwrap_or_else(|| Readback {
            buffer: shared.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some("nsh yuv readback"),
                size: self.planes.size(),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            _vram: shared.track_vram(self.planes.size()),
        })
    }

    fn group(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        texture: &wgpu::Texture,
    ) -> &wgpu::BindGroup {
        if let Some(index) = self.groups.iter().position(|(cached, _)| cached == texture) {
            return &self.groups[index].1;
        }
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nsh yuv"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: self.planes.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.frame.as_entire_binding() },
            ],
        });
        if self.groups.len() >= MAX_CACHED_GROUPS {
            self.groups.remove(0);
        }
        self.groups.push((texture.clone(), group));
        &self.groups.last().expect("group inserted").1
    }
}

pub(crate) fn fits(width: u32, height: u32) -> bool {
    width > 0 && height > 0 && width.is_multiple_of(BLOCK_WIDTH) && height.is_multiple_of(2)
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn fits_biplanar(width: u32, height: u32) -> bool {
    width > 0 && height > 0 && width.is_multiple_of(2) && height.is_multiple_of(2)
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn biplanar_supported(adapter: &wgpu::Adapter) -> bool {
    if !adapter.features().contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES) {
        return false;
    }
    let y = adapter.get_texture_format_features(wgpu::TextureFormat::R8Unorm).flags;
    let uv = adapter.get_texture_format_features(wgpu::TextureFormat::Rg8Unorm).flags;
    y.contains(wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY)
        && uv.contains(wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY)
}

fn shader_module(device: &wgpu::Device) -> &'static wgpu::ShaderModule {
    static MODULE: OnceLock<wgpu::ShaderModule> = OnceLock::new();
    MODULE.get_or_init(|| {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nsh yuv"),
            source: wgpu::ShaderSource::Wgsl(include_str!("gpu_yuv.wgsl").into()),
        })
    })
}

fn converter(shared: &SharedGpuContext) -> &'static Converter {
    static CONVERTER: OnceLock<Converter> = OnceLock::new();
    CONVERTER.get_or_init(|| {
        let device = shared.device();
        let module = shader_module(device);
        let entry = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nsh yuv"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nsh yuv"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("nsh yuv"),
            layout: Some(&pipeline_layout),
            module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: shared.wgpu_pipeline_cache(),
        });
        shared.save_wgpu_pipeline_cache();
        Converter { pipeline, layout }
    })
}

#[cfg(any(target_os = "macos", test))]
fn biplanar_converter(shared: &SharedGpuContext) -> &'static BiplanarConverter {
    static CONVERTER: OnceLock<BiplanarConverter> = OnceLock::new();
    CONVERTER.get_or_init(|| {
        let device = shared.device();
        let module = shader_module(device);
        let entry = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let storage = |format: wgpu::TextureFormat| wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nsh yuv biplanar"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(3, storage(wgpu::TextureFormat::R8Unorm)),
                entry(4, storage(wgpu::TextureFormat::Rg8Unorm)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nsh yuv biplanar"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("nsh yuv biplanar"),
            layout: Some(&pipeline_layout),
            module,
            entry_point: Some("main_biplanar"),
            compilation_options: Default::default(),
            cache: shared.wgpu_pipeline_cache(),
        });
        shared.save_wgpu_pipeline_cache();
        BiplanarConverter { pipeline, layout }
    })
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn encode_biplanar_cached(
    shared: &SharedGpuContext,
    held: &mut BiplanarYuv,
    encoder: &mut wgpu::CommandEncoder,
    src: &wgpu::Texture,
    plane_y: &wgpu::Texture,
    plane_uv: &wgpu::Texture,
) -> Result<(), String> {
    if !biplanar_supported(shared.adapter()) {
        return Err("the GPU adapter does not support r8unorm/rg8unorm storage writes".into());
    }
    let (width, height) = (src.width(), src.height());
    if !fits_biplanar(width, height) {
        return Err(format!("a {width}x{height} frame needs even non-zero dimensions for biplanar 4:2:0"));
    }
    if plane_y.format() != wgpu::TextureFormat::R8Unorm || (plane_y.width(), plane_y.height()) != (width, height) {
        return Err(format!("plane_y must be r8unorm {width}x{height}"));
    }
    let (uv_w, uv_h) = (width / 2, height / 2);
    if plane_uv.format() != wgpu::TextureFormat::Rg8Unorm || (plane_uv.width(), plane_uv.height()) != (uv_w, uv_h) {
        return Err(format!("plane_uv must be rg8unorm {uv_w}x{uv_h}"));
    }
    let converter = biplanar_converter(shared);
    let group = held.group(shared.device(), &converter.layout, src, plane_y, plane_uv);
    let mut pass = encoder
        .begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("nsh yuv biplanar"), timestamp_writes: None });
    pass.set_pipeline(&converter.pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.dispatch_workgroups(uv_w.div_ceil(WORKGROUP_X), uv_h.div_ceil(WORKGROUP_Y), 1);
    Ok(())
}

#[cfg(test)]
pub(crate) fn encode_biplanar(
    shared: &SharedGpuContext,
    encoder: &mut wgpu::CommandEncoder,
    src: &wgpu::Texture,
    plane_y: &wgpu::Texture,
    plane_uv: &wgpu::Texture,
) -> Result<(), String> {
    let mut held = BiplanarYuv::default();
    encode_biplanar_cached(shared, &mut held, encoder, src, plane_y, plane_uv)
}

fn buffers<'a>(shared: &SharedGpuContext, held: &'a mut Option<YuvBuffers>, size: (u32, u32)) -> &'a mut YuvBuffers {
    if held.as_ref().is_none_or(|buffers| buffers.size != size) {
        let device = shared.device();
        let bytes = u64::from(size.0) * u64::from(size.1) * 3 / 2;
        *held = Some(YuvBuffers {
            size,
            planar: None,
            planes: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("nsh yuv planes"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            idle: Arc::default(),
            frame: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("nsh yuv frame"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            groups: Vec::new(),
            _vram: shared.track_vram(bytes.saturating_add(16)),
        });
    }
    held.as_mut().expect("the buffers were just made")
}

pub(crate) fn convert(
    shared: &SharedGpuContext,
    held: &mut Option<YuvBuffers>,
    texture: &wgpu::Texture,
    planar: bool,
    waits: &mut Vec<QueueSync>,
    out: &mut [u8],
) -> Result<(), String> {
    let (width, height) = (texture.width(), texture.height());
    if out.len() as u64 != u64::from(width) * u64::from(height) * 3 / 2 {
        return Err(format!("a {width}x{height} frame does not fit a {} byte 4:2:0 buffer", out.len()));
    }
    submit(shared, held, texture, planar, waits)?.0.finish(out)
}

pub(crate) fn submit(
    shared: &SharedGpuContext,
    held: &mut Option<YuvBuffers>,
    texture: &wgpu::Texture,
    planar: bool,
    waits: &mut Vec<QueueSync>,
) -> Result<(YuvRead, Arc<AtomicBool>), String> {
    let (width, height) = (texture.width(), texture.height());
    let (device, queue) = (shared.device(), shared.queue());
    if !fits(width, height) {
        return Err(format!("a {width}x{height} frame does not fit the 4:2:0 converter"));
    }
    let converter = converter(shared);
    let buffers = buffers(shared, held, (width, height));
    let readback = buffers.readback(shared);
    if buffers.planar != Some(planar) {
        let words = [width, height, u32::from(planar), 0];
        queue.write_buffer(&buffers.frame, 0, bytemuck::cast_slice(&words));
        buffers.planar = Some(planar);
    }
    let group = buffers.group(device, &converter.layout, texture);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("nsh yuv") });
    {
        let mut pass =
            encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("nsh yuv"), timestamp_writes: None });
        pass.set_pipeline(&converter.pipeline);
        pass.set_bind_group(0, group, &[]);
        let blocks = (width / BLOCK_WIDTH, height / 2);
        pass.dispatch_workgroups(blocks.0.div_ceil(WORKGROUP_X), blocks.1.div_ceil(WORKGROUP_Y), 1);
    }
    encoder.copy_buffer_to_buffer(&buffers.planes, 0, &readback.buffer, 0, None);
    let done = Arc::new(AtomicBool::new(false));
    let submission = shared.submit_wgpu_tracked(encoder.finish(), waits, Arc::clone(&done));
    Ok((YuvRead { device: device.clone(), submission, readback, idle: Arc::clone(&buffers.idle) }, done))
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn encode_to_external_nv12(
    shared: &SharedGpuContext,
    held: &mut Option<ExternalYuv>,
    texture: &wgpu::Texture,
    dst: &wgpu::Buffer,
    pitch: u32,
    waits: &mut Vec<QueueSync>,
) -> Result<(wgpu::SubmissionIndex, Arc<AtomicBool>), String> {
    let (width, height) = (texture.width(), texture.height());
    if !fits(width, height) || pitch < width || !pitch.is_multiple_of(BLOCK_WIDTH) {
        return Err(format!("a {width}x{height} frame with pitch {pitch} does not fit external NV12"));
    }
    let required = u64::from(pitch) * u64::from(height) * 3 / 2;
    if dst.size() < required {
        return Err(format!("external NV12 buffer is {} bytes, need at least {required}", dst.size()));
    }
    let (device, queue) = (shared.device(), shared.queue());
    let converter = converter(shared);
    let state = held.get_or_insert_with(|| ExternalYuv {
        frame: device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nsh yuv ext frame"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
        params: (0, 0, 0),
        groups: Vec::new(),
    });
    if state.params != (width, height, pitch) {
        let words = [width, height, 0, pitch];
        queue.write_buffer(&state.frame, 0, bytemuck::cast_slice(&words));
        state.params = (width, height, pitch);
        state.groups.clear();
    }
    let group = state.group(device, &converter.layout, texture, dst);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("nsh yuv ext") });
    {
        let mut pass = encoder
            .begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("nsh yuv ext"), timestamp_writes: None });
        pass.set_pipeline(&converter.pipeline);
        pass.set_bind_group(0, group, &[]);
        let blocks = (width / BLOCK_WIDTH, height / 2);
        pass.dispatch_workgroups(blocks.0.div_ceil(WORKGROUP_X), blocks.1.div_ceil(WORKGROUP_Y), 1);
    }
    let done = Arc::new(AtomicBool::new(false));
    let submission = shared.submit_wgpu_tracked(encoder.finish(), waits, Arc::clone(&done));
    Ok((submission, done))
}

fn decode_converter(shared: &SharedGpuContext) -> &'static DecodeConverter {
    static CONVERTER: OnceLock<DecodeConverter> = OnceLock::new();
    CONVERTER.get_or_init(|| {
        let device = shared.device();
        let module = shader_module(device);
        let entry = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nsh yuv decode"),
            entries: &[
                entry(
                    5,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    6,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    7,
                    wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nsh yuv decode"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("nsh yuv decode"),
            layout: Some(&pipeline_layout),
            module,
            entry_point: Some("decode_yuv_to_rgba"),
            compilation_options: Default::default(),
            cache: shared.wgpu_pipeline_cache(),
        });
        shared.save_wgpu_pipeline_cache();
        DecodeConverter { pipeline, layout }
    })
}

struct DecodeUploadPool {
    src_buf: wgpu::Buffer,
    src_capacity: u64,
    param_buf: wgpu::Buffer,
    _src_vram: TrackedVram,
    _param_vram: TrackedVram,
}

struct DecodeReadbackSlot {
    size: (u32, u32),
    padded_row: u32,
    dst: wgpu::Texture,
    readback: wgpu::Buffer,
    scratch: Vec<u8>,
    _vram: TrackedVram,
}

fn decode_upload_pool() -> &'static Mutex<Option<DecodeUploadPool>> {
    static POOL: OnceLock<Mutex<Option<DecodeUploadPool>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(None))
}

fn decode_readback_pool() -> &'static Mutex<Vec<DecodeReadbackSlot>> {
    static POOL: OnceLock<Mutex<Vec<DecodeReadbackSlot>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(Vec::new()))
}

fn required_raw_planes_len(params: DecodeParams) -> Result<usize, String> {
    if params.width == 0 || params.height == 0 {
        return Err("decode dimensions must be non-zero".to_owned());
    }
    let sample_bytes = match params.format {
        0 | 2 => 1u64,
        1 | 3 => 2u64,
        other => return Err(format!("unsupported decode plane format {other}")),
    };
    let y_count = u64::from(params.width).checked_mul(u64::from(params.height)).ok_or("decode size overflow")?;
    let cw = u64::from(params.width.div_ceil(2));
    let ch = u64::from(params.height.div_ceil(2));
    let uv_samples = cw.checked_mul(ch).and_then(|c| c.checked_mul(2)).ok_or("decode chroma size overflow")?;
    let total_bytes =
        y_count.checked_add(uv_samples).and_then(|s| s.checked_mul(sample_bytes)).ok_or("decode buffer overflow")?;
    usize::try_from(total_bytes).map_err(|_| "decode buffer size exceeds address space".to_owned())
}

fn acquire_decode_readback_slot(
    shared: &SharedGpuContext,
    width: u32,
    height: u32,
) -> Result<DecodeReadbackSlot, String> {
    let mut pool = decode_readback_pool().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(pos) = pool.iter().position(|slot| slot.size == (width, height)) {
        return Ok(pool.remove(pos));
    }
    drop(pool);
    let device = shared.device();
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let row_bytes = width.checked_mul(4).ok_or("decode RGBA row size overflow")?;
    let padded_row = row_bytes.div_ceil(align).checked_mul(align).ok_or("decode padded row overflow")?;
    let readback_bytes = u64::from(padded_row) * u64::from(height);
    let tex_bytes = u64::from(row_bytes) * u64::from(height);
    let dst = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nsh yuv decode dst"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("nsh yuv decode readback"),
        size: readback_bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let scratch = if padded_row == row_bytes { Vec::new() } else { vec![0u8; readback_bytes as usize] };
    Ok(DecodeReadbackSlot {
        size: (width, height),
        padded_row,
        dst,
        readback,
        scratch,
        _vram: shared.track_vram(readback_bytes.saturating_add(tex_bytes)),
    })
}

pub fn decode_to_rgba_texture(
    shared: &SharedGpuContext,
    raw_planes: &[u8],
    params: DecodeParams,
    dst: &wgpu::Texture,
) -> Result<wgpu::SubmissionIndex, String> {
    let required = required_raw_planes_len(params)?;
    if raw_planes.len() < required {
        return Err(format!("raw_planes is {} bytes, need at least {required}", raw_planes.len()));
    }
    if dst.format() != wgpu::TextureFormat::Rgba8Unorm || (dst.width(), dst.height()) != (params.width, params.height) {
        return Err(format!(
            "decode destination texture must be rgba8unorm {}x{}, got {:?}",
            params.width,
            params.height,
            (dst.format(), dst.width(), dst.height())
        ));
    }
    let (device, queue) = (shared.device(), shared.queue());
    let converter = decode_converter(shared);
    let upload_bytes = &raw_planes[..required];
    let padded_len = (required.next_multiple_of(4).max(4)) as u64;

    let _queue = shared.lock_queue();
    let mut upload_guard = decode_upload_pool().lock().unwrap_or_else(PoisonError::into_inner);
    if upload_guard.as_ref().is_none_or(|existing| existing.src_capacity < padded_len) {
        let cap = padded_len.next_power_of_two().max(padded_len);
        let src_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nsh yuv decode src"),
            size: cap,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let param_size = std::mem::size_of::<DecodeParams>() as u64;
        let (param_buf, param_vram) = match upload_guard.take() {
            Some(prev) => (prev.param_buf, prev._param_vram),
            None => (
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("nsh yuv decode params"),
                    size: param_size,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                shared.track_vram(param_size),
            ),
        };
        *upload_guard = Some(DecodeUploadPool {
            src_buf,
            src_capacity: cap,
            param_buf,
            _src_vram: shared.track_vram(cap),
            _param_vram: param_vram,
        });
    }
    let pool = upload_guard.as_ref().expect("decode upload pool initialized");

    let aligned = upload_bytes.len() & !3usize;
    if aligned > 0 {
        queue.write_buffer(&pool.src_buf, 0, &upload_bytes[..aligned]);
    }
    if aligned < upload_bytes.len() {
        let mut tail = [0u8; 4];
        let rem = upload_bytes.len() - aligned;
        tail[..rem].copy_from_slice(&upload_bytes[aligned..]);
        queue.write_buffer(&pool.src_buf, aligned as u64, &tail);
    }
    queue.write_buffer(&pool.param_buf, 0, bytemuck::bytes_of(&params));

    let dst_view = dst.create_view(&Default::default());
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nsh yuv decode"),
        layout: &converter.layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 5, resource: pool.src_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 6, resource: pool.param_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&dst_view) },
        ],
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("nsh yuv decode") });
    {
        let mut pass = encoder
            .begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("nsh yuv decode"), timestamp_writes: None });
        pass.set_pipeline(&converter.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(params.width.div_ceil(WORKGROUP_X), params.height.div_ceil(WORKGROUP_Y), 1);
    }
    let (submission, _) = shared.submit_wgpu(encoder.finish(), &mut Vec::new(), false);
    drop(upload_guard);
    Ok(submission)
}

pub fn decode_to_rgba(
    shared: &SharedGpuContext,
    raw_planes: &[u8],
    params: DecodeParams,
    out_rgba: &mut [u8],
) -> Result<(), String> {
    let required = required_raw_planes_len(params)?;
    if raw_planes.len() < required {
        return Err(format!("raw_planes is {} bytes, need at least {required}", raw_planes.len()));
    }
    let expected = (params.width as usize)
        .checked_mul(params.height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or("decode RGBA output size overflow")?;
    if out_rgba.len() != expected {
        return Err(format!("output buffer is {} bytes, expected {expected}", out_rgba.len()));
    }
    let mut slot = acquire_decode_readback_slot(shared, params.width, params.height)?;
    let _ = decode_to_rgba_texture(shared, raw_planes, params, &slot.dst)?;
    let device = shared.device();
    let row_bytes = params.width * 4;
    let padded_row = slot.padded_row;
    let mut encoder =
        device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("nsh yuv decode readback") });
    encoder.copy_texture_to_buffer(
        slot.dst.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &slot.readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row),
                rows_per_image: Some(params.height),
            },
        },
        wgpu::Extent3d { width: params.width, height: params.height, depth_or_array_layers: 1 },
    );
    let mut waits = Vec::new();
    let (copy_sub, _) = shared.submit_wgpu(encoder.finish(), &mut waits, false);
    let read = if padded_row == row_bytes {
        crate::gpu_lane::read_mapped(device, &slot.readback, copy_sub, "decoded RGBA", out_rgba)
    } else {
        let res = crate::gpu_lane::read_mapped(device, &slot.readback, copy_sub, "decoded RGBA", &mut slot.scratch);
        if res.is_ok() {
            for (y, dst_row) in out_rgba.chunks_exact_mut(row_bytes as usize).enumerate() {
                let src_start = y * padded_row as usize;
                dst_row.copy_from_slice(&slot.scratch[src_start..src_start + row_bytes as usize]);
            }
        }
        res
    };
    if read.is_ok() {
        slot.readback.unmap();
        let mut pool = decode_readback_pool().lock().unwrap_or_else(PoisonError::into_inner);
        if pool.len() < MAX_DECODE_READBACK_SLOTS {
            pool.push(slot);
        }
    }
    read
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::gpu::SHARED_TEXTURE_USAGES;

    #[test]
    fn cached_bind_group_reuses_entry_and_matches_cpu_yuv_for_planar_and_nv12() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let _queue = shared.lock_queue();
        let (width, height) = (16u32, 8u32);
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[((x * 17) & 255) as u8, ((y * 31) & 255) as u8, ((x + y) * 9) as u8, 255]);
            }
        }
        let tex = shared.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("yuv test"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: SHARED_TEXTURE_USAGES,
            view_formats: &[],
        });
        shared.queue().write_texture(
            tex.as_image_copy(),
            &rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let mut held = None;
        let len = (width * height * 3 / 2) as usize;
        let (mut planar_a, mut planar_b, mut nv12) = (vec![0u8; len], vec![0u8; len], vec![0u8; len]);
        convert(shared, &mut held, &tex, true, &mut Vec::new(), &mut planar_a).expect("planar 1");
        convert(shared, &mut held, &tex, true, &mut Vec::new(), &mut planar_b).expect("planar 2");
        assert_eq!(planar_a, planar_b);
        assert_eq!(held.as_ref().expect("buffers").groups.len(), 1, "reused texture reuses cached bind group");
        assert_eq!(held.as_ref().expect("buffers").idle.lock().unwrap().len(), 1, "a read buffer is reused");
        convert(shared, &mut held, &tex, false, &mut Vec::new(), &mut nv12).expect("nv12");
        assert_eq!(held.as_ref().expect("buffers").groups.len(), 1);
        let y_len = (width * height) as usize;
        let uv_len = y_len / 4;
        assert_eq!(&planar_a[..y_len], &nv12[..y_len]);
        for i in 0..uv_len {
            assert_eq!(planar_a[y_len + i], nv12[y_len + i * 2]);
            assert_eq!(planar_a[y_len + uv_len + i], nv12[y_len + i * 2 + 1]);
        }
        let luma = |r: i32, g: i32, b: i32| (16 + ((187 * r + 629 * g + 63 * b + 512) >> 10)) as u8;
        for y in 0..height as usize {
            for x in 0..width as usize {
                let p = &rgba[(y * width as usize + x) * 4..];
                assert_eq!(planar_a[y * width as usize + x], luma(p[0] as i32, p[1] as i32, p[2] as i32));
            }
        }
    }

    #[test]
    fn biplanar_output_matches_packed_nv12_bit_for_bit() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        if !biplanar_supported(shared.adapter()) {
            return;
        }
        let _queue = shared.lock_queue();
        let (width, height) = (16u32, 8u32);
        let (uv_w, uv_h) = (width / 2, height / 2);
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[((x * 17) & 255) as u8, ((y * 31) & 255) as u8, ((x + y) * 9) as u8, 255]);
            }
        }
        let device = shared.device();
        let queue = shared.queue();
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("yuv biplanar src"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: SHARED_TEXTURE_USAGES,
            view_formats: &[],
        });
        queue.write_texture(
            tex.as_image_copy(),
            &rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let mut held = None;
        let mut packed = vec![0u8; (width * height * 3 / 2) as usize];
        convert(shared, &mut held, &tex, false, &mut Vec::new(), &mut packed).expect("packed nv12");

        let make_plane = |label, format, w, h| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let plane_y = make_plane("plane y", wgpu::TextureFormat::R8Unorm, width, height);
        let plane_uv = make_plane("plane uv", wgpu::TextureFormat::Rg8Unorm, uv_w, uv_h);

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let y_padded = width.div_ceil(align) * align;
        let uv_padded = (uv_w * 2).div_ceil(align) * align;
        let y_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("y readback"),
            size: u64::from(y_padded * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let uv_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uv readback"),
            size: u64::from(uv_padded * uv_h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("biplanar") });
        encode_biplanar(shared, &mut encoder, &tex, &plane_y, &plane_uv).expect("encode biplanar");
        encoder.copy_texture_to_buffer(
            plane_y.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &y_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(y_padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        encoder.copy_texture_to_buffer(
            plane_uv.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &uv_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(uv_padded),
                    rows_per_image: Some(uv_h),
                },
            },
            wgpu::Extent3d { width: uv_w, height: uv_h, depth_or_array_layers: 1 },
        );
        let submission = queue.submit([encoder.finish()]);
        let (y_tx, y_rx) = mpsc::channel();
        let (uv_tx, uv_rx) = mpsc::channel();
        y_buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = y_tx.send(r);
        });
        uv_buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = uv_tx.send(r);
        });
        device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None }).expect("poll");
        y_rx.recv().unwrap().unwrap();
        uv_rx.recv().unwrap().unwrap();
        let y_data = y_buf.slice(..).get_mapped_range().unwrap();
        let uv_data = uv_buf.slice(..).get_mapped_range().unwrap();
        let y_len = (width * height) as usize;
        for row in 0..height as usize {
            let expected = &packed[row * width as usize..(row + 1) * width as usize];
            let actual = &y_data[row * y_padded as usize..row * y_padded as usize + width as usize];
            assert_eq!(actual, expected, "Y mismatch at row {row}");
        }
        for row in 0..uv_h as usize {
            let expected = &packed[y_len + row * width as usize..y_len + (row + 1) * width as usize];
            let actual = &uv_data[row * uv_padded as usize..row * uv_padded as usize + width as usize];
            assert_eq!(actual, expected, "UV mismatch at row {row}");
        }
    }

    #[test]
    fn external_nv12_pitch_matches_packed_nv12_bit_for_bit_and_preserves_padding() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let device = shared.device();
        let queue = shared.queue();
        let mut ext_held = None;
        for (width, height, pitch) in [(16u32, 8u32, 256u32), (24u32, 10u32, 256u32)] {
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    rgba.extend_from_slice(&[
                        ((x * 23 + y * 5) & 255) as u8,
                        ((y * 41 + x * 3) & 255) as u8,
                        ((x * 11 + y * 19) & 255) as u8,
                        255,
                    ]);
                }
            }
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("yuv ext src"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: SHARED_TEXTURE_USAGES,
                view_formats: &[],
            });
            queue.write_texture(
                tex.as_image_copy(),
                &rgba,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            );
            let mut packed_held = None;
            let mut packed = vec![0u8; (width * height * 3 / 2) as usize];
            convert(shared, &mut packed_held, &tex, false, &mut Vec::new(), &mut packed).expect("packed nv12");

            let ext_bytes = (u64::from(pitch) * u64::from(height) * 3 / 2) as usize;
            let dst = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("yuv ext dst"),
                size: ext_bytes as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let sentinel = vec![0xA5u8; ext_bytes];
            queue.write_buffer(&dst, 0, &sentinel);

            let (sub, done) =
                encode_to_external_nv12(shared, &mut ext_held, &tex, &dst, pitch, &mut Vec::new()).expect("ext nv12");
            shared.wait_submission(sub).expect("wait submission");

            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("yuv ext readback"),
                size: ext_bytes as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("yuv ext readback") });
            encoder.copy_buffer_to_buffer(&dst, 0, &readback, 0, None);
            let copy_sub = queue.submit([encoder.finish()]);
            let (tx, rx) = mpsc::channel();
            readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            shared.wait_submission(copy_sub).expect("wait readback");
            assert!(done.load(std::sync::atomic::Ordering::Acquire));
            rx.recv().unwrap().unwrap();
            let actual = readback.slice(..).get_mapped_range().unwrap();

            let w = width as usize;
            let h = height as usize;
            let p = pitch as usize;
            let y_len = w * h;
            let ext_y_len = p * h;
            for row in 0..h {
                assert_eq!(&actual[row * p..row * p + w], &packed[row * w..(row + 1) * w], "Y row {row}");
                assert!(actual[row * p + w..(row + 1) * p].iter().all(|&b| b == 0xA5), "Y padding row {row}");
            }
            for row in 0..h / 2 {
                let ext_start = ext_y_len + row * p;
                let packed_start = y_len + row * w;
                assert_eq!(&actual[ext_start..ext_start + w], &packed[packed_start..packed_start + w], "UV row {row}");
                assert!(actual[ext_start + w..ext_start + p].iter().all(|&b| b == 0xA5), "UV padding row {row}");
            }
        }
    }

    #[test]
    fn gpu_decode_nv12_and_p010_hdr_tonemap_match_reference_levels() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let _queue = shared.lock_queue();
        let (width, height) = (16u32, 8u32);
        let y_count = (width * height) as usize;
        let c_count = ((width / 2) * (height / 2)) as usize;

        let mut nv12 = vec![88u8; y_count];
        for _ in 0..c_count {
            nv12.push(103);
            nv12.push(206);
        }
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        let params_sdr = DecodeParams::new(
            width,
            height,
            DecodePlaneFormat::Nv12,
            DecodeMatrix::Bt709,
            false,
            DecodeTransfer::Sdr,
            DecodeToneMapping::Auto,
            false,
            true,
            false,
            1000.0,
        );
        decode_to_rgba(shared, &nv12, params_sdr, &mut rgba).expect("decode nv12");
        for px in rgba.as_chunks::<4>().0 {
            assert!(px[0].abs_diff(224) <= 2, "{px:?}");
            assert!(px[1].abs_diff(48) <= 2, "{px:?}");
            assert!(px[2].abs_diff(32) <= 2, "{px:?}");
            assert_eq!(px[3], 255);
        }

        let white_203_nits_pq = 64u16 + (876.0f32 * 0.5807) as u16;
        let mut p010 = Vec::with_capacity((y_count + c_count * 2) * 2);
        for _ in 0..y_count {
            p010.extend_from_slice(&(white_203_nits_pq << 6).to_le_bytes());
        }
        for _ in 0..c_count {
            p010.extend_from_slice(&(512u16 << 6).to_le_bytes());
            p010.extend_from_slice(&(512u16 << 6).to_le_bytes());
        }
        for tone in
            [DecodeToneMapping::Auto, DecodeToneMapping::Aces, DecodeToneMapping::Neutral, DecodeToneMapping::None]
        {
            let mut hdr_rgba = vec![0u8; (width * height * 4) as usize];
            let params_hdr = DecodeParams::new(
                width,
                height,
                DecodePlaneFormat::P010le,
                DecodeMatrix::Bt2020,
                false,
                DecodeTransfer::Pq,
                tone,
                true,
                true,
                true,
                1000.0,
            );
            decode_to_rgba(shared, &p010, params_hdr, &mut hdr_rgba).expect("decode p010 hdr");
            let px = &hdr_rgba[..4];
            match tone {
                DecodeToneMapping::Auto => assert!(px[0] > 205 && px[0].abs_diff(px[1]) <= 1, "auto={px:?}"),
                DecodeToneMapping::None => assert!((146..=150).contains(&px[0]), "none={px:?}"),
                DecodeToneMapping::Aces => assert!(px[0] > 180 && px[0] < 245, "aces={px:?}"),
                DecodeToneMapping::Neutral => assert!(px[0] > 190 && px[0].abs_diff(px[1]) <= 1, "neutral={px:?}"),
            }
        }
    }

    #[test]
    fn external_yuv_bind_group_cache_is_bounded_with_lru_and_resets_on_params_change() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let device = shared.device();
        let (width, height, pitch) = (16u32, 8u32, 256u32);
        let ext_bytes = u64::from(pitch) * u64::from(height) * 3 / 2;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("yuv lru src"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: SHARED_TEXTURE_USAGES,
            view_formats: &[],
        });
        let make_dst = || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("yuv lru dst"),
                size: ext_bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        };
        let buffers: Vec<_> = (0..=MAX_EXT_CACHED_GROUPS).map(|_| make_dst()).collect();
        let mut held = None;
        for buf in &buffers[..MAX_EXT_CACHED_GROUPS] {
            let (sub, _) =
                encode_to_external_nv12(shared, &mut held, &tex, buf, pitch, &mut Vec::new()).expect("ext nv12");
            shared.wait_submission(sub).expect("wait");
        }
        assert_eq!(held.as_ref().expect("state").groups.len(), MAX_EXT_CACHED_GROUPS);

        let (sub, _) =
            encode_to_external_nv12(shared, &mut held, &tex, &buffers[0], pitch, &mut Vec::new()).expect("promote 0");
        shared.wait_submission(sub).expect("wait");
        let (sub, _) =
            encode_to_external_nv12(shared, &mut held, &tex, &buffers[MAX_EXT_CACHED_GROUPS], pitch, &mut Vec::new())
                .expect("insert extra");
        shared.wait_submission(sub).expect("wait");

        let groups = &held.as_ref().expect("state").groups;
        assert_eq!(groups.len(), MAX_EXT_CACHED_GROUPS);
        assert!(groups.iter().any(|(_, b, _)| *b == buffers[0]), "recently used entry stayed");
        assert!(!groups.iter().any(|(_, b, _)| *b == buffers[1]), "oldest unused entry evicted");

        let (w2, h2) = (24u32, 10u32);
        let tex2 = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("yuv lru src 2"),
            size: wgpu::Extent3d { width: w2, height: h2, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: SHARED_TEXTURE_USAGES,
            view_formats: &[],
        });
        let dst2 = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("yuv lru dst 2"),
            size: u64::from(pitch) * u64::from(h2) * 3 / 2,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let (sub, _) =
            encode_to_external_nv12(shared, &mut held, &tex2, &dst2, pitch, &mut Vec::new()).expect("resize");
        shared.wait_submission(sub).expect("wait");
        assert_eq!(held.as_ref().expect("state").groups.len(), 1);
    }

    #[test]
    fn decode_to_rgba_validates_raw_planes_and_reuses_pooled_gpu_buffers() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let params = DecodeParams::new(
            6,
            6,
            DecodePlaneFormat::Nv12,
            DecodeMatrix::Bt709,
            false,
            DecodeTransfer::Sdr,
            DecodeToneMapping::None,
            false,
            true,
            true,
            1000.0,
        );
        let mut rgba = vec![0u8; 6 * 6 * 4];
        let short = vec![0u8; 53];
        assert!(decode_to_rgba(shared, &short, params, &mut rgba).is_err());

        let mut bad_fmt = params;
        bad_fmt.format = 99;
        assert!(decode_to_rgba(shared, &[0u8; 128], bad_fmt, &mut rgba).is_err());

        let mut nv12 = vec![235u8; 36];
        nv12.extend(std::iter::repeat_n(128u8, 18));
        assert_eq!(nv12.len(), 54);
        decode_to_rgba(shared, &nv12, params, &mut rgba).expect("first odd-length nv12 decode");
        assert!(rgba[0] >= 250 && rgba[1] >= 250 && rgba[2] >= 250 && rgba[3] == 255, "{:?}", &rgba[..4]);

        let mut rgba2 = vec![0u8; 6 * 6 * 4];
        decode_to_rgba(shared, &nv12, params, &mut rgba2).expect("second pooled nv12 decode");
        assert_eq!(rgba, rgba2);
    }
}
