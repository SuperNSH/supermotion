use std::sync::OnceLock;
#[cfg(any(target_os = "linux", target_os = "macos", test))]
use std::sync::{Arc, atomic::AtomicBool};

use crate::{
    blend::{LINEAR_TO_SRGB, SRGB_TO_LINEAR},
    gpu_context::{QueueSync, SharedGpuContext},
};

pub(crate) const BATCH: usize = 16;
const WORKGROUP_X: u32 = 16;
const WORKGROUP_Y: u32 = 4;
const CLEAR: u32 = 1;
const TO_PIXELS: u32 = 2;
#[cfg(any(target_os = "macos", test))]
const TO_TARGET: u32 = 4;
const TO_YUV: u32 = 8;
const YUV_PLANAR: u32 = 16;
const PARAMS_BYTES: u64 = 96;
const DUMMY_BYTES: u64 = 16;
const MAX_CACHED_GROUPS: usize = 8;
#[cfg(any(target_os = "linux", target_os = "macos", test))]
const MAX_TARGET_GROUPS: usize = 16;
const MAX_FAST_TOTAL: u32 = 65_535;

struct Pipeline {
    #[cfg(any(target_os = "macos", test))]
    module: wgpu::ShaderModule,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    srgb_to_linear: wgpu::Buffer,
    linear_to_srgb: wgpu::Buffer,
}

#[cfg(any(target_os = "macos", test))]
struct AuxPipeline {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

#[cfg(any(target_os = "linux", test))]
struct ExternalGroup {
    frames: Vec<wgpu::Texture>,
    dst: wgpu::Buffer,
    group: wgpu::BindGroup,
}

#[cfg(any(target_os = "macos", test))]
struct BiplanarGroup {
    frames: Vec<wgpu::Texture>,
    plane_y: wgpu::Texture,
    plane_uv: wgpu::Texture,
    group: wgpu::BindGroup,
}

#[cfg(any(target_os = "macos", test))]
struct BgraGroup {
    frames: Vec<wgpu::Texture>,
    dst: wgpu::Texture,
    group: wgpu::BindGroup,
}

pub(crate) struct BlendBuffers {
    size: (u32, u32),
    sums: wgpu::Buffer,
    sums_full: bool,
    pixels: wgpu::Buffer,
    readback: [wgpu::Buffer; 2],
    pixels_full: bool,
    yuv: wgpu::Buffer,
    yuv_readback: [wgpu::Buffer; 2],
    yuv_full: bool,
    slot: usize,
    last_slot: usize,
    params: wgpu::Buffer,
    #[cfg(any(target_os = "macos", test))]
    pub(crate) target: wgpu::Texture,
    target_view: wgpu::TextureView,
    #[cfg(any(target_os = "macos", test))]
    target_full: bool,
    groups: Vec<(Vec<wgpu::Texture>, wgpu::BindGroup)>,
    #[cfg(any(target_os = "linux", test))]
    ext_groups: Vec<ExternalGroup>,
    #[cfg(any(target_os = "macos", test))]
    biplanar_groups: Vec<BiplanarGroup>,
    #[cfg(any(target_os = "macos", test))]
    bgra_groups: Vec<BgraGroup>,
}

#[derive(Clone)]
pub(crate) enum Resolve {
    Pixels,
    #[cfg(any(target_os = "macos", test))]
    Target,
    Yuv {
        planar: bool,
    },
    #[cfg(any(target_os = "linux", test))]
    ExternalNv12 {
        dst: wgpu::Buffer,
        pitch: u32,
    },
    #[cfg(any(target_os = "macos", test))]
    Biplanar {
        plane_y: wgpu::Texture,
        plane_uv: wgpu::Texture,
    },
    #[cfg(any(target_os = "macos", test))]
    BgraSurface(wgpu::Texture),
}

pub(crate) struct Batch<'a> {
    pub(crate) frames: &'a [wgpu::Texture],
    pub(crate) weights: &'a [u32],
    pub(crate) total: u32,
    pub(crate) first: bool,
    pub(crate) resolve: Option<Resolve>,
}

pub(crate) struct BlendOutcome {
    pub(crate) submission: Option<wgpu::SubmissionIndex>,
    pub(crate) signal: Option<QueueSync>,
    #[cfg(any(target_os = "linux", target_os = "macos", test))]
    pub(crate) done: Option<Arc<AtomicBool>>,
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn bgra_storage_supported(device: &wgpu::Device) -> bool {
    device.features().contains(wgpu::Features::BGRA8UNORM_STORAGE)
}

fn srgb_to_linear_words() -> Vec<u32> {
    SRGB_TO_LINEAR.iter().map(|&level| u32::from(level)).collect()
}

fn linear_to_srgb_words() -> Vec<u32> {
    let encode = |bucket: usize| -> u32 {
        let base = bucket << 4;
        let lo = u32::from(LINEAR_TO_SRGB[base]);
        let hi = u32::from(LINEAR_TO_SRGB[base + 15]);
        let split = if lo == hi {
            16u32
        } else {
            let thresh =
                (usize::from(SRGB_TO_LINEAR[lo as usize]) + usize::from(SRGB_TO_LINEAR[lo as usize + 1])).div_ceil(2);
            (thresh - base) as u32
        };
        lo | (split << 8)
    };
    let mut words = Vec::with_capacity(2048);
    for pair in 0..2048usize {
        words.push(encode(pair * 2) | (encode(pair * 2 + 1) << 16));
    }
    words
}

fn opaque_alpha_total(total: u32) -> u32 {
    if total <= MAX_FAST_TOTAL { 255 * total } else { 0 }
}

fn inv_total_bits(total: u32) -> u32 {
    if (1..=MAX_FAST_TOTAL).contains(&total) {
        ((1.0f64 / f64::from(total)) as f32).to_bits().saturating_sub(8)
    } else {
        0.0f32.to_bits()
    }
}

fn pipeline(shared: &SharedGpuContext) -> &'static Pipeline {
    static PIPELINE: OnceLock<Pipeline> = OnceLock::new();
    PIPELINE.get_or_init(|| {
        let built = build_pipeline(shared.device(), shared.queue(), shared.wgpu_pipeline_cache());
        shared.save_wgpu_pipeline_cache();
        built
    })
}

fn base_layout_entries() -> Vec<wgpu::BindGroupLayoutEntry> {
    let entry = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    };
    let storage = |read_only| wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let uniform = || wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let mut entries: Vec<_> = (0..BATCH as u32)
        .map(|binding| {
            entry(
                binding,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            )
        })
        .collect();
    entries.extend([entry(16, storage(false)), entry(17, uniform()), entry(18, uniform()), entry(19, uniform())]);
    entries
}

fn build_pipeline(device: &wgpu::Device, queue: &wgpu::Queue, cache: Option<&wgpu::PipelineCache>) -> Pipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("nsh blend"),
        source: wgpu::ShaderSource::Wgsl(include_str!("gpu_blend.wgsl").into()),
    });
    let entry = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    };
    let storage = |read_only| wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let mut entries = base_layout_entries();
    entries.extend([
        entry(20, storage(false)),
        entry(
            21,
            wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::Rgba8Unorm,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
        ),
        entry(22, storage(false)),
    ]);
    let layout = device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("nsh blend"), entries: &entries });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("nsh blend"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("nsh blend"),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache,
    });
    // why: wgpu's create_buffer_init panics when the device is lost, and a queue write does not.
    let table = |label, words: &[u32], usage| {
        let bytes: &[u8] = bytemuck::cast_slice(words);
        let buffer = make_buffer(device, label, bytes.len() as u64, usage | wgpu::BufferUsages::COPY_DST);
        queue.write_buffer(&buffer, 0, bytes);
        buffer
    };
    let srgb_to_linear = table("nsh blend srgb_to_linear", &srgb_to_linear_words(), wgpu::BufferUsages::UNIFORM);
    let linear_to_srgb = table("nsh blend linear_to_srgb", &linear_to_srgb_words(), wgpu::BufferUsages::UNIFORM);
    Pipeline {
        #[cfg(any(target_os = "macos", test))]
        module,
        pipeline,
        layout,
        srgb_to_linear,
        linear_to_srgb,
    }
}

#[cfg(any(target_os = "macos", test))]
fn biplanar_pipeline(shared: &SharedGpuContext) -> &'static AuxPipeline {
    static PIPELINE: OnceLock<AuxPipeline> = OnceLock::new();
    PIPELINE.get_or_init(|| {
        let device = shared.device();
        let base = pipeline(shared);
        let storage_tex = |binding: u32, format: wgpu::TextureFormat| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        };
        let mut entries = base_layout_entries();
        entries.push(storage_tex(23, wgpu::TextureFormat::R8Unorm));
        entries.push(storage_tex(24, wgpu::TextureFormat::Rg8Unorm));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nsh blend biplanar"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nsh blend biplanar"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let compute = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("nsh blend biplanar"),
            layout: Some(&pipeline_layout),
            module: &base.module,
            entry_point: Some("main_biplanar"),
            compilation_options: Default::default(),
            cache: shared.wgpu_pipeline_cache(),
        });
        shared.save_wgpu_pipeline_cache();
        AuxPipeline { pipeline: compute, layout }
    })
}

#[cfg(any(target_os = "macos", test))]
fn bgra_pipeline(shared: &SharedGpuContext) -> &'static AuxPipeline {
    static PIPELINE: OnceLock<AuxPipeline> = OnceLock::new();
    PIPELINE.get_or_init(|| {
        let device = shared.device();
        let base = pipeline(shared);
        let mut entries = base_layout_entries();
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 25,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::Bgra8Unorm,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nsh blend bgra"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nsh blend bgra"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let compute = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("nsh blend bgra"),
            layout: Some(&pipeline_layout),
            module: &base.module,
            entry_point: Some("main_bgra"),
            compilation_options: Default::default(),
            cache: shared.wgpu_pipeline_cache(),
        });
        shared.save_wgpu_pipeline_cache();
        AuxPipeline { pipeline: compute, layout }
    })
}

fn make_buffer(device: &wgpu::Device, label: &str, bytes: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes, usage, mapped_at_creation: false })
}

fn make_target_texture(device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nsh blend target"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn buffers<'a>(
    device: &wgpu::Device,
    held: &'a mut Option<BlendBuffers>,
    size: (u32, u32),
    need_sums: bool,
    need_pixels: bool,
    need_yuv: bool,
    need_target: bool,
) -> &'a mut BlendBuffers {
    let pixels = u64::from(size.0) * u64::from(size.1);
    let yuv_bytes = pixels * 3 / 2;
    if held.as_ref().is_none_or(|buffers| buffers.size != size) {
        let target = make_target_texture(device, if need_target { size } else { (1, 1) });
        let target_view = target.create_view(&Default::default());
        *held = Some(BlendBuffers {
            size,
            sums: make_buffer(
                device,
                "nsh blend sums",
                if need_sums { pixels * 16 } else { DUMMY_BYTES },
                wgpu::BufferUsages::STORAGE,
            ),
            sums_full: need_sums,
            pixels: make_buffer(
                device,
                "nsh blend pixels",
                if need_pixels { pixels * 4 } else { DUMMY_BYTES },
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            ),
            readback: [
                make_buffer(
                    device,
                    "nsh blend readback 0",
                    if need_pixels { pixels * 4 } else { DUMMY_BYTES },
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                ),
                make_buffer(
                    device,
                    "nsh blend readback 1",
                    if need_pixels { pixels * 4 } else { DUMMY_BYTES },
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                ),
            ],
            pixels_full: need_pixels,
            yuv: make_buffer(
                device,
                "nsh blend yuv",
                if need_yuv { yuv_bytes } else { DUMMY_BYTES },
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            ),
            yuv_readback: [
                make_buffer(
                    device,
                    "nsh blend yuv readback 0",
                    if need_yuv { yuv_bytes } else { DUMMY_BYTES },
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                ),
                make_buffer(
                    device,
                    "nsh blend yuv readback 1",
                    if need_yuv { yuv_bytes } else { DUMMY_BYTES },
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                ),
            ],
            yuv_full: need_yuv,
            slot: 0,
            last_slot: 0,
            params: make_buffer(
                device,
                "nsh blend params",
                PARAMS_BYTES,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            ),
            #[cfg(any(target_os = "macos", test))]
            target,
            target_view,
            #[cfg(any(target_os = "macos", test))]
            target_full: need_target,
            groups: Vec::new(),
            #[cfg(any(target_os = "linux", test))]
            ext_groups: Vec::new(),
            #[cfg(any(target_os = "macos", test))]
            biplanar_groups: Vec::new(),
            #[cfg(any(target_os = "macos", test))]
            bgra_groups: Vec::new(),
        });
    }
    let buffers = held.as_mut().expect("the buffers were just made");
    if need_sums && !buffers.sums_full {
        buffers.sums = make_buffer(device, "nsh blend sums", pixels * 16, wgpu::BufferUsages::STORAGE);
        buffers.sums_full = true;
        buffers.clear_all_groups();
    }
    if need_pixels && !buffers.pixels_full {
        buffers.pixels = make_buffer(
            device,
            "nsh blend pixels",
            pixels * 4,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        buffers.readback = [
            make_buffer(
                device,
                "nsh blend readback 0",
                pixels * 4,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
            make_buffer(
                device,
                "nsh blend readback 1",
                pixels * 4,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
        ];
        buffers.pixels_full = true;
        buffers.clear_main_groups();
    }
    if need_yuv && !buffers.yuv_full {
        buffers.yuv =
            make_buffer(device, "nsh blend yuv", yuv_bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        buffers.yuv_readback = [
            make_buffer(
                device,
                "nsh blend yuv readback 0",
                yuv_bytes,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
            make_buffer(
                device,
                "nsh blend yuv readback 1",
                yuv_bytes,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
        ];
        buffers.yuv_full = true;
        buffers.groups.clear();
    }
    #[cfg(any(target_os = "macos", test))]
    if need_target && !buffers.target_full {
        buffers.target = make_target_texture(device, size);
        buffers.target_view = buffers.target.create_view(&Default::default());
        buffers.target_full = true;
        buffers.clear_main_groups();
    }
    buffers
}

impl BlendBuffers {
    fn clear_main_groups(&mut self) {
        self.groups.clear();
        #[cfg(any(target_os = "linux", test))]
        self.ext_groups.clear();
    }

    fn clear_all_groups(&mut self) {
        self.clear_main_groups();
        #[cfg(any(target_os = "macos", test))]
        {
            self.biplanar_groups.clear();
            self.bgra_groups.clear();
        }
    }

    fn frame_views(frames: &[wgpu::Texture]) -> Vec<wgpu::TextureView> {
        (0..BATCH).map(|index| frames[index.min(frames.len() - 1)].create_view(&Default::default())).collect()
    }

    fn base_entries<'a>(
        &'a self,
        pipeline: &'a Pipeline,
        views: &'a [wgpu::TextureView],
    ) -> Vec<wgpu::BindGroupEntry<'a>> {
        let mut entries: Vec<_> = views
            .iter()
            .enumerate()
            .map(|(binding, view)| wgpu::BindGroupEntry {
                binding: binding as u32,
                resource: wgpu::BindingResource::TextureView(view),
            })
            .collect();
        entries.extend([
            wgpu::BindGroupEntry { binding: 16, resource: self.sums.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 17, resource: self.params.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 18, resource: pipeline.srgb_to_linear.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 19, resource: pipeline.linear_to_srgb.as_entire_binding() },
        ]);
        entries
    }

    fn group(&mut self, device: &wgpu::Device, pipeline: &Pipeline, frames: &[wgpu::Texture]) -> &wgpu::BindGroup {
        if let Some(index) = self.groups.iter().position(|(cached, _)| cached.as_slice() == frames) {
            return &self.groups[index].1;
        }
        let views = Self::frame_views(frames);
        let mut entries = self.base_entries(pipeline, &views);
        entries.extend([
            wgpu::BindGroupEntry { binding: 20, resource: self.pixels.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 21, resource: wgpu::BindingResource::TextureView(&self.target_view) },
            wgpu::BindGroupEntry { binding: 22, resource: self.yuv.as_entire_binding() },
        ]);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nsh blend"),
            layout: &pipeline.layout,
            entries: &entries,
        });
        if self.groups.len() >= MAX_CACHED_GROUPS {
            self.groups.remove(0);
        }
        self.groups.push((frames.to_vec(), group));
        &self.groups.last().expect("group inserted").1
    }

    #[cfg(any(target_os = "linux", test))]
    fn external_nv12_group(
        &mut self,
        device: &wgpu::Device,
        pipeline: &Pipeline,
        frames: &[wgpu::Texture],
        dst: &wgpu::Buffer,
    ) -> &wgpu::BindGroup {
        if let Some(index) = self.ext_groups.iter().position(|e| e.frames.as_slice() == frames && e.dst == *dst) {
            if index + 1 != self.ext_groups.len() {
                let entry = self.ext_groups.remove(index);
                self.ext_groups.push(entry);
            }
            return &self.ext_groups.last().expect("group present").group;
        }
        let views = Self::frame_views(frames);
        let mut entries = self.base_entries(pipeline, &views);
        entries.extend([
            wgpu::BindGroupEntry { binding: 20, resource: self.pixels.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 21, resource: wgpu::BindingResource::TextureView(&self.target_view) },
            wgpu::BindGroupEntry { binding: 22, resource: dst.as_entire_binding() },
        ]);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nsh blend ext nv12"),
            layout: &pipeline.layout,
            entries: &entries,
        });
        if self.ext_groups.len() >= MAX_TARGET_GROUPS {
            self.ext_groups.remove(0);
        }
        self.ext_groups.push(ExternalGroup { frames: frames.to_vec(), dst: dst.clone(), group });
        &self.ext_groups.last().expect("group inserted").group
    }

    #[cfg(any(target_os = "macos", test))]
    fn biplanar_group(
        &mut self,
        device: &wgpu::Device,
        base: &Pipeline,
        layout: &wgpu::BindGroupLayout,
        frames: &[wgpu::Texture],
        plane_y: &wgpu::Texture,
        plane_uv: &wgpu::Texture,
    ) -> &wgpu::BindGroup {
        if let Some(index) = self
            .biplanar_groups
            .iter()
            .position(|e| e.frames.as_slice() == frames && e.plane_y == *plane_y && e.plane_uv == *plane_uv)
        {
            if index + 1 != self.biplanar_groups.len() {
                let entry = self.biplanar_groups.remove(index);
                self.biplanar_groups.push(entry);
            }
            return &self.biplanar_groups.last().expect("group present").group;
        }
        let views = Self::frame_views(frames);
        let y_view = plane_y.create_view(&Default::default());
        let uv_view = plane_uv.create_view(&Default::default());
        let mut entries = self.base_entries(base, &views);
        entries.push(wgpu::BindGroupEntry { binding: 23, resource: wgpu::BindingResource::TextureView(&y_view) });
        entries.push(wgpu::BindGroupEntry { binding: 24, resource: wgpu::BindingResource::TextureView(&uv_view) });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nsh blend biplanar"),
            layout,
            entries: &entries,
        });
        if self.biplanar_groups.len() >= MAX_TARGET_GROUPS {
            self.biplanar_groups.remove(0);
        }
        self.biplanar_groups.push(BiplanarGroup {
            frames: frames.to_vec(),
            plane_y: plane_y.clone(),
            plane_uv: plane_uv.clone(),
            group,
        });
        &self.biplanar_groups.last().expect("group inserted").group
    }

    #[cfg(any(target_os = "macos", test))]
    fn bgra_group(
        &mut self,
        device: &wgpu::Device,
        base: &Pipeline,
        layout: &wgpu::BindGroupLayout,
        frames: &[wgpu::Texture],
        bgra: &wgpu::Texture,
    ) -> &wgpu::BindGroup {
        if let Some(index) = self.bgra_groups.iter().position(|e| e.frames.as_slice() == frames && e.dst == *bgra) {
            if index + 1 != self.bgra_groups.len() {
                let entry = self.bgra_groups.remove(index);
                self.bgra_groups.push(entry);
            }
            return &self.bgra_groups.last().expect("group present").group;
        }
        let views = Self::frame_views(frames);
        let bgra_view = bgra.create_view(&Default::default());
        let mut entries = self.base_entries(base, &views);
        entries.push(wgpu::BindGroupEntry { binding: 25, resource: wgpu::BindingResource::TextureView(&bgra_view) });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nsh blend bgra"),
            layout,
            entries: &entries,
        });
        if self.bgra_groups.len() >= MAX_TARGET_GROUPS {
            self.bgra_groups.remove(0);
        }
        self.bgra_groups.push(BgraGroup { frames: frames.to_vec(), dst: bgra.clone(), group });
        &self.bgra_groups.last().expect("group inserted").group
    }
}

pub(crate) fn blend(
    shared: &SharedGpuContext,
    held: &mut Option<BlendBuffers>,
    batch: &Batch<'_>,
    waits: &mut Vec<QueueSync>,
) -> Result<BlendOutcome, String> {
    let Some(first) = batch.frames.first() else {
        return Err("a blend batch has no frames".to_owned());
    };
    if batch.frames.len() > BATCH || batch.weights.len() != batch.frames.len() || batch.total == 0 {
        return Err(format!("a blend batch of {} frames does not fit", batch.frames.len()));
    }
    let (width, height) = (first.width(), first.height());
    let (device, queue) = (shared.device(), shared.queue());
    let pipeline = pipeline(shared);
    let need_sums = !batch.first || batch.resolve.is_none();
    let need_pixels = matches!(batch.resolve, Some(Resolve::Pixels));
    let need_yuv = matches!(batch.resolve, Some(Resolve::Yuv { .. }));
    #[cfg(any(target_os = "macos", test))]
    let need_target = matches!(batch.resolve, Some(Resolve::Target));
    #[cfg(not(any(target_os = "macos", test)))]
    let need_target = false;
    if need_yuv && !crate::gpu_yuv::fits(width, height) {
        return Err(format!("a {width}x{height} blend does not fit a 4:2:0 buffer"));
    }
    #[cfg(any(target_os = "linux", test))]
    if let Some(Resolve::ExternalNv12 { dst, pitch }) = &batch.resolve {
        if !crate::gpu_yuv::fits(width, height) || *pitch < width || !pitch.is_multiple_of(crate::gpu_yuv::BLOCK_WIDTH)
        {
            return Err(format!("a {width}x{height} blend with pitch {pitch} does not fit external NV12"));
        }
        let required = u64::from(*pitch) * u64::from(height) * 3 / 2;
        if dst.size() < required {
            return Err(format!("external NV12 buffer is {} bytes, need at least {required}", dst.size()));
        }
    }
    #[cfg(any(target_os = "macos", test))]
    if let Some(Resolve::Biplanar { plane_y, plane_uv }) = &batch.resolve {
        if !crate::gpu_yuv::biplanar_supported(shared.adapter()) {
            return Err("the GPU adapter does not support r8unorm/rg8unorm storage writes".into());
        }
        if !crate::gpu_yuv::fits_biplanar(width, height) {
            return Err(format!("a {width}x{height} blend needs even non-zero dimensions for biplanar 4:2:0"));
        }
        if plane_y.format() != wgpu::TextureFormat::R8Unorm || (plane_y.width(), plane_y.height()) != (width, height) {
            return Err(format!("plane_y must be r8unorm {width}x{height}"));
        }
        let (uv_w, uv_h) = (width / 2, height / 2);
        if plane_uv.format() != wgpu::TextureFormat::Rg8Unorm || (plane_uv.width(), plane_uv.height()) != (uv_w, uv_h) {
            return Err(format!("plane_uv must be rg8unorm {uv_w}x{uv_h}"));
        }
    }
    #[cfg(any(target_os = "macos", test))]
    if let Some(Resolve::BgraSurface(bgra)) = &batch.resolve {
        if !bgra_storage_supported(device) {
            return Err("the GPU adapter does not support bgra8unorm storage writes".into());
        }
        if bgra.format() != wgpu::TextureFormat::Bgra8Unorm || (bgra.width(), bgra.height()) != (width, height) {
            return Err(format!("bgra target must be bgra8unorm {width}x{height}"));
        }
    }

    let buffers = buffers(device, held, (width, height), need_sums, need_pixels, need_yuv, need_target);
    #[cfg(any(target_os = "linux", test))]
    let pitch = match &batch.resolve {
        Some(Resolve::ExternalNv12 { pitch, .. }) => *pitch,
        _ => 0,
    };
    #[cfg(not(any(target_os = "linux", test)))]
    let pitch = 0u32;
    let flags = (u32::from(batch.first) * CLEAR)
        | match &batch.resolve {
            Some(Resolve::Pixels) => TO_PIXELS,
            #[cfg(any(target_os = "macos", test))]
            Some(Resolve::Target) => TO_TARGET,
            Some(Resolve::Yuv { planar: true }) => TO_YUV | YUV_PLANAR,
            Some(Resolve::Yuv { planar: false }) => TO_YUV,
            #[cfg(any(target_os = "linux", test))]
            Some(Resolve::ExternalNv12 { .. }) => TO_YUV,
            #[cfg(any(target_os = "macos", test))]
            Some(Resolve::Biplanar { .. } | Resolve::BgraSurface(_)) => 0,
            None => 0,
        };
    let mut words = [0u32; PARAMS_BYTES as usize / 4];
    words[..8].copy_from_slice(&[
        width,
        height,
        batch.frames.len() as u32,
        flags,
        batch.total,
        pitch,
        opaque_alpha_total(batch.total),
        inv_total_bits(batch.total),
    ]);
    words[8..8 + batch.weights.len()].copy_from_slice(batch.weights);
    queue.write_buffer(&buffers.params, 0, bytemuck::cast_slice(&words));

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("nsh blend") });
    let wg = (width.div_ceil(WORKGROUP_X), height.div_ceil(WORKGROUP_Y));
    #[cfg(any(target_os = "linux", target_os = "macos", test))]
    let tracked = match &batch.resolve {
        #[cfg(any(target_os = "linux", test))]
        Some(Resolve::ExternalNv12 { dst, .. }) => {
            let group = buffers.external_nv12_group(device, pipeline, batch.frames, dst);
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("nsh blend ext nv12"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipeline.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(wg.0, wg.1, 1);
            true
        }
        #[cfg(any(target_os = "macos", test))]
        Some(Resolve::Biplanar { plane_y, plane_uv }) => {
            let aux = biplanar_pipeline(shared);
            let group = buffers.biplanar_group(device, pipeline, &aux.layout, batch.frames, plane_y, plane_uv);
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("nsh blend biplanar"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&aux.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(wg.0, wg.1, 1);
            true
        }
        #[cfg(any(target_os = "macos", test))]
        Some(Resolve::BgraSurface(bgra)) => {
            let aux = bgra_pipeline(shared);
            let group = buffers.bgra_group(device, pipeline, &aux.layout, batch.frames, bgra);
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("nsh blend bgra"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&aux.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(wg.0, wg.1, 1);
            true
        }
        _ => {
            let group = buffers.group(device, pipeline, batch.frames);
            let mut pass = encoder
                .begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("nsh blend"), timestamp_writes: None });
            pass.set_pipeline(&pipeline.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(wg.0, wg.1, 1);
            false
        }
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos", test)))]
    {
        let group = buffers.group(device, pipeline, batch.frames);
        let mut pass = encoder
            .begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("nsh blend"), timestamp_writes: None });
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.dispatch_workgroups(wg.0, wg.1, 1);
    }
    if need_pixels || need_yuv {
        let slot = buffers.slot;
        buffers.last_slot = slot;
        buffers.slot = (slot + 1) % 2;
        if need_pixels {
            encoder.copy_buffer_to_buffer(&buffers.pixels, 0, &buffers.readback[slot], 0, None);
        }
        if need_yuv {
            encoder.copy_buffer_to_buffer(&buffers.yuv, 0, &buffers.yuv_readback[slot], 0, None);
        }
    }
    #[cfg(any(target_os = "linux", target_os = "macos", test))]
    if tracked {
        let done = Arc::new(AtomicBool::new(false));
        let submission = shared.submit_wgpu_tracked(encoder.finish(), waits, Arc::clone(&done));
        return Ok(BlendOutcome { submission: Some(submission), signal: None, done: Some(done) });
    }
    let (submission, signal) = shared.submit_wgpu(encoder.finish(), waits, batch.resolve.is_none());
    Ok(BlendOutcome {
        submission: batch.resolve.as_ref().map(|_| submission),
        signal,
        #[cfg(any(target_os = "linux", target_os = "macos", test))]
        done: None,
    })
}

pub(crate) fn read_pixels(
    shared: &SharedGpuContext,
    held: &mut Option<BlendBuffers>,
    submission: wgpu::SubmissionIndex,
    out: &mut [u8],
) -> Result<(), String> {
    read_buffer(shared, held, false, submission, out)
}

pub(crate) fn read_yuv(
    shared: &SharedGpuContext,
    held: &mut Option<BlendBuffers>,
    submission: wgpu::SubmissionIndex,
    out: &mut [u8],
) -> Result<(), String> {
    read_buffer(shared, held, true, submission, out)
}

fn read_buffer(
    shared: &SharedGpuContext,
    held: &mut Option<BlendBuffers>,
    yuv: bool,
    submission: wgpu::SubmissionIndex,
    out: &mut [u8],
) -> Result<(), String> {
    let Some(buffers) = held.as_ref() else {
        return Err("no blend was resolved".to_owned());
    };
    let slot = buffers.last_slot;
    let readback = if yuv { &buffers.yuv_readback[slot] } else { &buffers.readback[slot] };
    if out.len() as u64 != readback.size() {
        return Err(format!("a {}x{} blend does not fit {} bytes", buffers.size.0, buffers.size.1, out.len()));
    }
    let read = crate::gpu_lane::read_mapped(shared.device(), readback, submission, "the blended frame", out);
    // why: a failed read can leave the readback mapped, and the next frame's copy into a mapped buffer is invalid.
    if read.is_err() {
        *held = None;
    } else {
        readback.unmap();
    }
    read
}

#[cfg(test)]
mod tests {
    use std::sync::{atomic::Ordering, mpsc};

    use super::*;
    use crate::{blend, gpu::SHARED_TEXTURE_USAGES};

    // why: another thread's wgpu poll can take the done callback and run it after wait_submission returns.
    fn finishes(shared: &SharedGpuContext, done: &AtomicBool) -> bool {
        let started = std::time::Instant::now();
        while !done.load(Ordering::Acquire) {
            if started.elapsed() > std::time::Duration::from_secs(10) {
                return false;
            }
            let _ = shared.device().poll(wgpu::PollType::Poll);
            std::thread::yield_now();
        }
        true
    }

    #[test]
    fn compact_linear_to_srgb_table_matches_full_table_bit_for_bit() {
        let words = linear_to_srgb_words();
        assert_eq!(words.len(), 2048);
        for linear in 0..=65_535u32 {
            let b = linear >> 4;
            let word = words[(b >> 1) as usize];
            let entry = (word >> ((b & 1) * 16)) & 65_535;
            let got = (entry & 255) + u32::from((linear & 15) >= (entry >> 8));
            assert_eq!(got, u32::from(LINEAR_TO_SRGB[linear as usize]), "linear={linear}");
        }
    }

    #[test]
    fn exact_inv_total_matches_integer_division_across_totals() {
        for total in [1u32, 2, 3, 4, 5, 7, 8, 12, 16, 24, 32, 64, 255, 256, 1000, 16_383, 65_535] {
            let inv = f32::from_bits(inv_total_bits(total));
            assert!(inv > 0.0);
            assert_eq!(opaque_alpha_total(total), 255 * total);
            let half = total >> 1;
            for k in [0u32, 1, 2, 127, 255, 1024, 32_767, 65_534, 65_535] {
                for delta in [0u32, half, total - 1] {
                    let x = k.saturating_mul(total).saturating_add(delta).min(65_535 * total + half);
                    let q = (x as f32 * inv) as u32;
                    let got = q + u32::from(x - q * total >= total);
                    assert_eq!(got, x / total, "total={total} x={x}");
                }
            }
        }
        assert_eq!(opaque_alpha_total(65_536), 0);
        assert_eq!(f32::from_bits(inv_total_bits(65_536)), 0.0);
    }

    #[test]
    fn a_lost_device_does_not_panic_the_pipeline_build() {
        let Ok((_, device, queue)) =
            crate::gpu::open_device(crate::gpu::NO_ADAPTER, |adapter| wgpu::DeviceDescriptor {
                required_limits: crate::gpu::device_limits(adapter.limits()),
                ..Default::default()
            })
        else {
            return;
        };
        device.on_uncaptured_error(std::sync::Arc::new(|_| {}));
        device.destroy();
        build_pipeline(&device, &queue, None);
    }

    fn premul_texel(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
        let scale = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
        [scale(r), scale(g), scale(b), a]
    }

    fn cpu_from_premul(frames: &[Vec<u8>], weights: &[u32], total: u32) -> Vec<u8> {
        let len = frames[0].len();
        let mut sums = vec![0u32; len];
        for (frame, &weight) in frames.iter().zip(weights) {
            let mut straight = vec![0u8; len];
            for (src, dst) in frame.as_chunks::<4>().0.iter().zip(straight.as_chunks_mut::<4>().0.iter_mut()) {
                let a = u32::from(src[3]);
                for c in 0..3 {
                    dst[c] = (u32::from(src[c]) * 255 + a / 2).checked_div(a).map_or(0, |v| v.min(255) as u8);
                }
                dst[3] = src[3];
            }
            blend::accumulate(&straight, weight, &mut sums, false);
        }
        let mut out = vec![0u8; len];
        blend::resolve(&sums, total, &mut out);
        out
    }

    fn upload_frame(shared: &SharedGpuContext, width: u32, height: u32, rgba: &[u8]) -> wgpu::Texture {
        let tex = shared.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("blend test"),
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
            rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        tex
    }

    #[test]
    fn a_16_frame_batch_blends_in_one_dispatch_matching_cpu_for_opaque_and_translucent_pixels() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let _queue = shared.lock_queue();
        assert_eq!(BATCH, 16);
        let (width, height) = (16u32, 8u32);
        let mut raw_frames = Vec::new();
        let mut textures = Vec::new();
        let weights: Vec<u32> = (1..=16).map(|i| (i % 4) + 1).collect();
        let total: u32 = weights.iter().sum();
        for f in 0..16u32 {
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let a = match (x + y + f) % 5 {
                        0 => 0,
                        1 | 2 => 255,
                        3 => 128,
                        _ => ((x * 19 + f * 13) & 255) as u8,
                    };
                    let r = ((x * 17 + f * 29) & 255) as u8;
                    let g = ((y * 31 + f * 11) & 255) as u8;
                    let b = (((x + y) * 23 + f * 7) & 255) as u8;
                    rgba.extend_from_slice(&premul_texel(r, g, b, a));
                }
            }
            textures.push(upload_frame(shared, width, height, &rgba));
            raw_frames.push(rgba);
        }
        let expected = cpu_from_premul(&raw_frames, &weights, total);
        let mut held = None;
        let batch = Batch { frames: &textures, weights: &weights, total, first: true, resolve: Some(Resolve::Pixels) };
        let sub = super::blend(shared, &mut held, &batch, &mut Vec::new()).expect("blend 1").submission.expect("sub");
        assert!(!held.as_ref().expect("buffers").target_full, "Pixels resolve skips full target texture");
        let mut out_a = vec![0u8; (width * height * 4) as usize];
        read_pixels(shared, &mut held, sub, &mut out_a).expect("read 1");
        assert_eq!(out_a, expected);

        let sub2 = super::blend(shared, &mut held, &batch, &mut Vec::new()).expect("blend 2").submission.expect("sub");
        let mut out_b = vec![0u8; (width * height * 4) as usize];
        read_pixels(shared, &mut held, sub2, &mut out_b).expect("read 2");
        assert_eq!(out_b, expected);
    }

    #[test]
    fn multi_batch_over_16_frames_matches_cpu_blend() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let _queue = shared.lock_queue();
        let (width, height) = (16u32, 8u32);
        let count = 20usize;
        let weights: Vec<u32> = (0..count).map(|i| (i as u32 % 3) + 1).collect();
        let total: u32 = weights.iter().sum();
        let mut raw_frames = Vec::new();
        let mut textures = Vec::new();
        for f in 0..count as u32 {
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let a = if (x + f) % 3 == 0 { 255 } else { ((y * 37 + f * 17) & 255) as u8 };
                    let r = ((x * 23 + f * 13) & 255) as u8;
                    let g = ((y * 19 + f * 7) & 255) as u8;
                    let b = (((x + y) * 11 + f * 31) & 255) as u8;
                    rgba.extend_from_slice(&premul_texel(r, g, b, a));
                }
            }
            textures.push(upload_frame(shared, width, height, &rgba));
            raw_frames.push(rgba);
        }
        let expected = cpu_from_premul(&raw_frames, &weights, total);
        let mut held = None;
        let first = Batch { frames: &textures[..BATCH], weights: &weights[..BATCH], total, first: true, resolve: None };
        let outcome = super::blend(shared, &mut held, &first, &mut Vec::new()).expect("batch 1");
        if let Some(sig) = outcome.signal {
            let _ = shared.device().poll(wgpu::PollType::wait_indefinitely());
            shared.destroy_sync(sig);
        }
        let second = Batch {
            frames: &textures[BATCH..],
            weights: &weights[BATCH..],
            total,
            first: false,
            resolve: Some(Resolve::Pixels),
        };
        let sub = super::blend(shared, &mut held, &second, &mut Vec::new()).expect("batch 2").submission.expect("sub");
        let mut out = vec![0u8; (width * height * 4) as usize];
        read_pixels(shared, &mut held, sub, &mut out).expect("read");
        assert_eq!(out, expected);
    }

    #[test]
    fn fused_yuv_matches_separate_target_blend_and_yuv_pass_for_partial_workgroups() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let _queue = shared.lock_queue();
        let (width, height) = (24u32, 10u32);
        let weights = [1u32, 2, 3, 2];
        let total: u32 = weights.iter().sum();
        let mut textures = Vec::new();
        for f in 0..weights.len() as u32 {
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let a = if (x + y + f).is_multiple_of(3) { 255 } else { ((x * 29 + y * 13 + f * 7) & 255) as u8 };
                    let r = ((x * 17 + f * 23) & 255) as u8;
                    let g = ((y * 31 + f * 11) & 255) as u8;
                    let b = (((x + y) * 19 + f * 5) & 255) as u8;
                    rgba.extend_from_slice(&premul_texel(r, g, b, a));
                }
            }
            textures.push(upload_frame(shared, width, height, &rgba));
        }
        let mut held = None;
        let mut yuv_held = None;
        let len = (width * height * 3 / 2) as usize;
        for planar in [false, true] {
            let target_batch =
                Batch { frames: &textures, weights: &weights, total, first: true, resolve: Some(Resolve::Target) };
            super::blend(shared, &mut held, &target_batch, &mut Vec::new()).expect("target blend");
            let target = held.as_ref().expect("buffers").target.clone();
            let mut expected = vec![0u8; len];
            crate::gpu_yuv::convert(shared, &mut yuv_held, &target, planar, &mut Vec::new(), &mut expected)
                .expect("yuv pass");

            let fused_batch = Batch {
                frames: &textures,
                weights: &weights,
                total,
                first: true,
                resolve: Some(Resolve::Yuv { planar }),
            };
            let sub = super::blend(shared, &mut held, &fused_batch, &mut Vec::new())
                .expect("fused blend")
                .submission
                .expect("submission");
            let mut fused = vec![0u8; len];
            read_yuv(shared, &mut held, sub, &mut fused).expect("read fused yuv");
            assert_eq!(fused, expected, "planar={planar}");
        }
    }

    #[test]
    fn fused_external_nv12_matches_packed_nv12_and_preserves_pitch_padding() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let _queue = shared.lock_queue();
        let (width, height, pitch) = (24u32, 10u32, 256u32);
        let weights = [1u32, 3, 2, 1];
        let total: u32 = weights.iter().sum();
        let mut textures = Vec::new();
        for f in 0..weights.len() as u32 {
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let a = if (x + y + f).is_multiple_of(4) { ((x * 23 + f * 9) & 255) as u8 } else { 255 };
                    rgba.extend_from_slice(&premul_texel(
                        ((x * 19 + f * 11) & 255) as u8,
                        ((y * 29 + f * 7) & 255) as u8,
                        (((x + y) * 13 + f * 17) & 255) as u8,
                        a,
                    ));
                }
            }
            textures.push(upload_frame(shared, width, height, &rgba));
        }

        let mut held = None;
        let packed_batch = Batch {
            frames: &textures,
            weights: &weights,
            total,
            first: true,
            resolve: Some(Resolve::Yuv { planar: false }),
        };
        let sub = super::blend(shared, &mut held, &packed_batch, &mut Vec::new())
            .expect("packed blend")
            .submission
            .expect("submission");
        let mut packed = vec![0u8; (width * height * 3 / 2) as usize];
        read_yuv(shared, &mut held, sub, &mut packed).expect("read packed");

        let device = shared.device();
        let queue = shared.queue();
        let ext_bytes = (u64::from(pitch) * u64::from(height) * 3 / 2) as usize;
        let dst = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("blend ext dst"),
            size: ext_bytes as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&dst, 0, &vec![0xA5u8; ext_bytes]);

        let mut ext_held = None;
        let ext_batch = Batch {
            frames: &textures,
            weights: &weights,
            total,
            first: true,
            resolve: Some(Resolve::ExternalNv12 { dst: dst.clone(), pitch }),
        };
        let outcome = super::blend(shared, &mut ext_held, &ext_batch, &mut Vec::new()).expect("ext blend");
        assert!(!ext_held.as_ref().expect("buffers").target_full);
        shared.wait_submission(outcome.submission.expect("submission")).expect("wait ext");
        assert!(finishes(shared, &outcome.done.expect("done")));

        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("blend ext readback"),
            size: ext_bytes as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_buffer_to_buffer(&dst, 0, &readback, 0, None);
        let copy_sub = queue.submit([encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        shared.wait_submission(copy_sub).expect("wait readback");
        rx.recv().unwrap().unwrap();
        let actual = readback.slice(..).get_mapped_range().unwrap();

        let (w, h, p) = (width as usize, height as usize, pitch as usize);
        for row in 0..h {
            assert_eq!(&actual[row * p..row * p + w], &packed[row * w..(row + 1) * w], "Y row {row}");
            assert!(actual[row * p + w..(row + 1) * p].iter().all(|&b| b == 0xA5), "Y padding row {row}");
        }
        for row in 0..h / 2 {
            let ext_start = p * h + row * p;
            let packed_start = w * h + row * w;
            assert_eq!(&actual[ext_start..ext_start + w], &packed[packed_start..packed_start + w], "UV row {row}");
            assert!(actual[ext_start + w..ext_start + p].iter().all(|&b| b == 0xA5), "UV padding row {row}");
        }
    }

    #[test]
    fn fused_biplanar_and_bgra_match_separate_target_resolves() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let _queue = shared.lock_queue();
        let (width, height) = (18u32, 10u32);
        let weights = [2u32, 1, 3];
        let total: u32 = weights.iter().sum();
        let mut textures = Vec::new();
        for f in 0..weights.len() as u32 {
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let a = if (x + y + f).is_multiple_of(3) { 180 } else { 255 };
                    rgba.extend_from_slice(&premul_texel(
                        ((x * 13 + f * 17) & 255) as u8,
                        ((y * 29 + f * 7) & 255) as u8,
                        (((x + y) * 19 + f * 3) & 255) as u8,
                        a,
                    ));
                }
            }
            textures.push(upload_frame(shared, width, height, &rgba));
        }

        let device = shared.device();
        let queue = shared.queue();
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let read_tex = |tex: &wgpu::Texture, w: u32, h: u32, bpp: u32| -> Vec<u8> {
            let padded = (w * bpp).div_ceil(align) * align;
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("blend tex readback"),
                size: u64::from(padded * h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            encoder.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            let sub = queue.submit([encoder.finish()]);
            let (tx, rx) = mpsc::channel();
            buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            shared.wait_submission(sub).expect("wait tex readback");
            rx.recv().unwrap().unwrap();
            let mapped = buf.slice(..).get_mapped_range().unwrap();
            let mut out = Vec::with_capacity((w * h * bpp) as usize);
            for row in 0..h as usize {
                out.extend_from_slice(&mapped[row * padded as usize..row * padded as usize + (w * bpp) as usize]);
            }
            out
        };

        let mut target_held = None;
        let target_batch =
            Batch { frames: &textures, weights: &weights, total, first: true, resolve: Some(Resolve::Target) };
        let sub = super::blend(shared, &mut target_held, &target_batch, &mut Vec::new())
            .expect("target blend")
            .submission
            .expect("submission");
        shared.wait_submission(sub).expect("wait target");
        let target = target_held.as_ref().expect("buffers").target.clone();

        if crate::gpu_yuv::biplanar_supported(shared.adapter()) {
            let (uv_w, uv_h) = (width / 2, height / 2);
            let make_plane = |format, w, h| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("blend biplanar test"),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                })
            };
            let ref_y = make_plane(wgpu::TextureFormat::R8Unorm, width, height);
            let ref_uv = make_plane(wgpu::TextureFormat::Rg8Unorm, uv_w, uv_h);
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            crate::gpu_yuv::encode_biplanar(shared, &mut enc, &target, &ref_y, &ref_uv).expect("ref biplanar");
            shared.wait_submission(queue.submit([enc.finish()])).expect("wait ref biplanar");

            let fused_y = make_plane(wgpu::TextureFormat::R8Unorm, width, height);
            let fused_uv = make_plane(wgpu::TextureFormat::Rg8Unorm, uv_w, uv_h);
            let mut bi_held = None;
            let bi_batch = Batch {
                frames: &textures,
                weights: &weights,
                total,
                first: true,
                resolve: Some(Resolve::Biplanar { plane_y: fused_y.clone(), plane_uv: fused_uv.clone() }),
            };
            let outcome = super::blend(shared, &mut bi_held, &bi_batch, &mut Vec::new()).expect("fused biplanar");
            assert!(!bi_held.as_ref().expect("buffers").target_full);
            shared.wait_submission(outcome.submission.expect("sub")).expect("wait fused biplanar");
            assert!(finishes(shared, &outcome.done.expect("done")));
            assert_eq!(read_tex(&fused_y, width, height, 1), read_tex(&ref_y, width, height, 1));
            assert_eq!(read_tex(&fused_uv, uv_w, uv_h, 2), read_tex(&ref_uv, uv_w, uv_h, 2));
        }

        if bgra_storage_supported(device) {
            let bgra = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("blend bgra test"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Bgra8Unorm,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let mut bgra_held = None;
            let bgra_batch = Batch {
                frames: &textures,
                weights: &weights,
                total,
                first: true,
                resolve: Some(Resolve::BgraSurface(bgra.clone())),
            };
            let outcome = super::blend(shared, &mut bgra_held, &bgra_batch, &mut Vec::new()).expect("fused bgra");
            assert!(!bgra_held.as_ref().expect("buffers").target_full);
            shared.wait_submission(outcome.submission.expect("sub")).expect("wait fused bgra");
            assert!(finishes(shared, &outcome.done.expect("done")));
            let got_bgra = read_tex(&bgra, width, height, 4);
            let mut ref_rgba = vec![0u8; (width * height * 4) as usize];
            let rgba_batch =
                Batch { frames: &textures, weights: &weights, total, first: true, resolve: Some(Resolve::Pixels) };
            let sub = super::blend(shared, &mut target_held, &rgba_batch, &mut Vec::new())
                .expect("rgba")
                .submission
                .expect("sub");
            read_pixels(shared, &mut target_held, sub, &mut ref_rgba).expect("read rgba");
            for (bgra_px, rgba_px) in got_bgra.as_chunks::<4>().0.iter().zip(ref_rgba.as_chunks::<4>().0.iter()) {
                let scale = |c: u8, a: u8| {
                    if a == 255 {
                        c
                    } else {
                        let s = u32::from(c) * u32::from(a) + 128;
                        ((s + (s >> 8)) >> 8) as u8
                    }
                };
                assert_eq!(bgra_px[0], scale(rgba_px[2], rgba_px[3]));
                assert_eq!(bgra_px[1], scale(rgba_px[1], rgba_px[3]));
                assert_eq!(bgra_px[2], scale(rgba_px[0], rgba_px[3]));
                assert_eq!(bgra_px[3], rgba_px[3]);
            }
        }
    }
}
