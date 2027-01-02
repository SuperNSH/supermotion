use std::{
    borrow::Cow,
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, mpsc},
};

use rustc_hash::FxHashMap;

use nsh_core::{
    geometry::{Percentage, Points, Size},
    shader::{Shader, ShaderInput, builtins},
};
use nsh_scene::display::ShaderItem;

use crate::gpu_context::{QueueSync, SharedGpuContext};

// why: nsh-engine renders a larger shader frame at a lower scale past this side; painted frames match it.
pub const MAX_SIDE: u32 = 4096;

pub const NO_ADAPTER: &str = "this composition uses a shader, and no GPU adapter was found";

#[derive(Clone, Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub(crate) const SHARED_TEXTURE_USAGES: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::COPY_DST);

#[derive(Clone, Debug)]
pub enum RenderedFrame {
    Pixels(Picture),
    GpuTexture { texture: wgpu::Texture, width: u32, height: u32, premultiplied: bool },
}

const MAX_PIPELINES: usize = 64;
const MAX_LINEAR_TARGETS: usize = 2;

pub(crate) struct ShaderScratch {
    builtins: wgpu::Buffer,
    uniforms: FxHashMap<u32, wgpu::Buffer>,
    linear_targets: Vec<wgpu::Texture>,
}

impl ShaderScratch {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let builtins = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nsh shader builtins"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { builtins, uniforms: FxHashMap::default(), linear_targets: Vec::new() }
    }

    fn uniform_buffer(&mut self, device: &wgpu::Device, size: u32) -> &wgpu::Buffer {
        self.uniforms.entry(size).or_insert_with(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("nsh shader uniforms"),
                size: u64::from(size),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
    }

    fn linear_target(&mut self, device: &wgpu::Device, slot: usize, (width, height): (u32, u32)) -> &wgpu::Texture {
        let slot = slot.min(MAX_LINEAR_TARGETS - 1);
        let needs_alloc =
            self.linear_targets.get(slot).is_none_or(|tex| (tex.width(), tex.height()) != (width, height));
        if needs_alloc {
            let tex = make_linear_target_on(device, width, height);
            if slot < self.linear_targets.len() {
                self.linear_targets[slot] = tex;
            } else {
                while self.linear_targets.len() < slot {
                    self.linear_targets.push(make_linear_target_on(device, width, height));
                }
                self.linear_targets.push(tex);
            }
        }
        &self.linear_targets[slot]
    }
}

struct PipelineCache<T> {
    map: FxHashMap<u64, T>,
    order: VecDeque<u64>,
    cap: usize,
}

impl<T> PipelineCache<T> {
    fn new(cap: usize) -> Self {
        Self { map: FxHashMap::default(), order: VecDeque::new(), cap }
    }

    fn get(&self, key: &u64) -> Option<&T> {
        self.map.get(key)
    }

    fn insert(&mut self, key: u64, value: T) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = value;
            return;
        }
        if self.cap == 0 {
            return;
        }
        while self.map.len() >= self.cap {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key);
        self.map.insert(key, value);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.map.len()
    }
}

pub struct Gpu {
    pipelines: RwLock<PipelineCache<Arc<wgpu::RenderPipeline>>>,
}

// why: nsh_content is premultiplied Rgba8Unorm with view_formats: &[], so an Rgba8UnormSrgb view fails validation and darkens translucent pixels.
const LINEAR_PREPASS_WGSL: &str = r#"
@vertex
fn prepass_vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u) * 2.0 - 1.0, 1.0 - f32(i & 2u) * 2.0);
    return vec4f(p, 0.0, 1.0);
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;

fn srgb_to_linear(c: vec3f) -> vec3f {
    return select(pow((c + vec3f(0.055)) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

@fragment
fn prepass_fragment(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let c = textureLoad(src_tex, vec2i(pos.xy), 0);
    if (c.a <= 0.0) {
        return vec4f(0.0, 0.0, 0.0, 0.0);
    }
    let straight = clamp(c.rgb / c.a, vec3f(0.0), vec3f(1.0));
    return vec4f(srgb_to_linear(straight) * c.a, c.a);
}
"#;

struct Device {
    shared: &'static SharedGpuContext,
    device: wgpu::Device,
    queue: wgpu::Queue,
    layouts: [wgpu::BindGroupLayout; 4],
    pipeline_layouts: [wgpu::PipelineLayout; 4],
    prepass_layout: wgpu::BindGroupLayout,
    prepass_pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    empty: wgpu::TextureView,
    compile: Mutex<()>,
}

impl Gpu {
    pub fn lazy() -> Arc<Gpu> {
        Arc::new(Gpu { pipelines: RwLock::new(PipelineCache::new(MAX_PIPELINES)) })
    }

    pub fn available(&self) -> bool {
        self.open().is_ok()
    }

    pub fn prepare(&self, shader: &Shader) -> Result<(), String> {
        let device = self.open()?;
        self.pipeline(device, shader).map(|_| ())
    }

    pub fn render(
        &self,
        item: &ShaderItem,
        inputs: &[(ShaderInput, &RenderedFrame)],
        resident: bool,
    ) -> Result<RenderedFrame, String> {
        validate_uniforms(item)?;
        let device = self.open()?;
        self.render_on(device, item, inputs, resident)
    }

    pub(crate) fn render_for_lane(
        &self,
        item: &ShaderItem,
        inputs: &[(ShaderInput, &RenderedFrame)],
        target: wgpu::Texture,
        scratch: &mut ShaderScratch,
        waits: &mut Vec<QueueSync>,
    ) -> Result<(RenderedFrame, Option<QueueSync>), String> {
        validate_uniforms(item)?;
        let device = self.open()?;
        let index = layout_index(&item.shader);
        let (width, height) = frame_size(item);
        let limit = device.device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(format!(
                "a shader frame of {width}x{height} is larger than the device's {limit} pixels a side"
            ));
        }
        let pipeline = self.pipeline(device, &item.shader)?;

        let builtins_bytes = builtins_bytes(item);
        device.queue.write_buffer(&scratch.builtins, 0, &builtins_bytes);
        let uniform_size = item.shader.uniform_size();
        let has_uniforms = uniform_size > 0;
        if has_uniforms {
            let uniform_buffer = scratch.uniform_buffer(&device.device, uniform_size);
            device.queue.write_buffer(uniform_buffer, 0, bytemuck::cast_slice(&item.words));
        }

        let mut encoder = device.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        let linear_prepass = needs_linear_prepass(item.shader.wgsl());
        let mut linear_slot = 0usize;
        let mut uploaded: [Option<wgpu::TextureView>; 4] = [None, None, None, None];
        for (input, frame) in inputs {
            let view = input_view(device, frame)?;
            let view = if linear_prepass && matches!(input, ShaderInput::Content | ShaderInput::To) {
                let linear_tex = scratch.linear_target(&device.device, linear_slot, frame_dimensions(frame));
                linear_slot += 1;
                record_linear_prepass_into(device, &mut encoder, &view, linear_tex)
            } else {
                view
            };
            uploaded[input.index()] = Some(view);
        }
        let views: [&wgpu::TextureView; 4] = std::array::from_fn(|i| uploaded[i].as_ref().unwrap_or(&device.empty));
        let uniform_ref = has_uniforms.then(|| scratch.uniforms.get(&uniform_size).expect("uniform buffer inserted"));
        let group = make_bind_group(device, index, &scratch.builtins, uniform_ref, views);
        let target_view = target.create_view(&Default::default());

        record_pass(&mut encoder, &target_view, &pipeline, &group);
        let (_, signal) = device.shared.submit_wgpu(encoder.finish(), waits, true);
        Ok((RenderedFrame::GpuTexture { texture: target, width, height, premultiplied: true }, signal))
    }

    pub fn render_chain(
        &self,
        items: &[&ShaderItem],
        initial: &RenderedFrame,
        resident: bool,
    ) -> Result<RenderedFrame, String> {
        let (width, height) = validate_chain(items)?;
        let device = self.open()?;
        self.render_chain_on(device, items, initial, (width, height), resident)
    }

    fn render_on(
        &self,
        device: &Device,
        item: &ShaderItem,
        inputs: &[(ShaderInput, &RenderedFrame)],
        resident: bool,
    ) -> Result<RenderedFrame, String> {
        let index = layout_index(&item.shader);
        let (width, height) = frame_size(item);
        let limit = device.device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(format!(
                "a shader frame of {width}x{height} is larger than the device's {limit} pixels a side"
            ));
        }
        let pipeline = self.pipeline(device, &item.shader)?;

        let builtins_bytes = builtins_bytes(item);
        let builtins_buffer = make_uniform_buffer(device, "nsh shader builtins", &builtins_bytes);
        let uniform_buffer = (item.shader.uniform_size() > 0)
            .then(|| make_uniform_buffer(device, "nsh shader uniforms", bytemuck::cast_slice(&item.words)));

        let mut encoder = device.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        let linear_prepass = needs_linear_prepass(item.shader.wgsl());
        let mut uploaded: [Option<wgpu::TextureView>; 4] = [None, None, None, None];
        for (input, frame) in inputs {
            let view = input_view(device, frame)?;
            let view = if linear_prepass && matches!(input, ShaderInput::Content | ShaderInput::To) {
                record_linear_prepass(device, &mut encoder, &view, frame_dimensions(frame))
            } else {
                view
            };
            uploaded[input.index()] = Some(view);
        }
        let views: [&wgpu::TextureView; 4] = std::array::from_fn(|i| uploaded[i].as_ref().unwrap_or(&device.empty));
        let group = make_bind_group(device, index, &builtins_buffer, uniform_buffer.as_ref(), views);

        let target = make_target(device, width, height);
        let target_view = target.create_view(&Default::default());

        record_pass(&mut encoder, &target_view, &pipeline, &group);
        finish_frame(device, encoder, target, (width, height), resident)
    }

    fn render_chain_on(
        &self,
        device: &Device,
        items: &[&ShaderItem],
        initial: &RenderedFrame,
        (width, height): (u32, u32),
        resident: bool,
    ) -> Result<RenderedFrame, String> {
        let limit = device.device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(format!(
                "a shader frame of {width}x{height} is larger than the device's {limit} pixels a side"
            ));
        }
        let initial_size = frame_dimensions(initial);
        let initial_view = input_view(device, initial)?;
        let mut targets: Vec<wgpu::Texture> =
            (0..ping_pong_count(items.len())).map(|_| make_target(device, width, height)).collect();
        let target_views: Vec<wgpu::TextureView> = targets.iter().map(|t| t.create_view(&Default::default())).collect();

        let mut encoder = device.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        for (pass_index, item) in items.iter().enumerate() {
            let pipeline = self.pipeline(device, &item.shader)?;
            let index = layout_index(&item.shader);
            let builtins_bytes = builtins_bytes(item);
            let builtins_buffer = make_uniform_buffer(device, "nsh shader builtins", &builtins_bytes);
            let uniform_buffer = (item.shader.uniform_size() > 0)
                .then(|| make_uniform_buffer(device, "nsh shader uniforms", bytemuck::cast_slice(&item.words)));

            let raw_src = if pass_index == 0 { &initial_view } else { &target_views[ping_pong_slot(pass_index - 1)] };
            let linear_src = if needs_linear_prepass(item.shader.wgsl()) {
                let src_size = if pass_index == 0 { initial_size } else { (width, height) };
                Some(record_linear_prepass(device, &mut encoder, raw_src, src_size))
            } else {
                None
            };
            let src_view = linear_src.as_ref().unwrap_or(raw_src);
            let mut views = [&device.empty; 4];
            for input in item.shader.inputs().iter() {
                if matches!(input, ShaderInput::Content | ShaderInput::To) {
                    views[input.index()] = src_view;
                }
            }
            let group = make_bind_group(device, index, &builtins_buffer, uniform_buffer.as_ref(), views);
            let dst_view = &target_views[ping_pong_slot(pass_index)];
            record_pass(&mut encoder, dst_view, &pipeline, &group);
        }

        let target = targets.swap_remove(ping_pong_slot(items.len() - 1));
        finish_frame(device, encoder, target, (width, height), resident)
    }

    fn open(&self) -> Result<&Device, String> {
        static DEVICE: OnceLock<Result<Device, String>> = OnceLock::new();
        DEVICE.get_or_init(open_shader_device).as_ref().map_err(Clone::clone)
    }

    fn pipeline(&self, device: &Device, shader: &Shader) -> Result<Arc<wgpu::RenderPipeline>, String> {
        let key = shader.hash();
        if let Some(pipeline) = self.pipelines.read().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return Ok(Arc::clone(pipeline));
        }
        let _compiling = device.compile.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(pipeline) = self.pipelines.read().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return Ok(Arc::clone(pipeline));
        }
        // why: wgpu 30 error scopes are per thread, so these see only this program's errors, and a shader the
        // driver's compiler refuses (FXC on DX12) is an internal error, not a validation one.
        let scope = device.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let compiler_scope = device.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let module = device.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nsh shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(shader.wgsl())),
        });
        let pipeline = device.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("nsh shader"),
            layout: Some(&device.pipeline_layouts[layout_index(shader)]),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("nsh_vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("nsh_fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: device.shared.wgpu_pipeline_cache(),
        });
        let refused = pollster::block_on(compiler_scope.pop());
        if let Some(error) = pollster::block_on(scope.pop()).or(refused) {
            return Err(format!("the GPU refused the shader: {error}"));
        }
        let pipeline = Arc::new(pipeline);
        device.shared.save_wgpu_pipeline_cache();
        self.pipelines.write().unwrap_or_else(PoisonError::into_inner).insert(key, Arc::clone(&pipeline));
        Ok(pipeline)
    }
}

// why: Ganesh draws only on Vulkan or Metal, so Linux and Windows try Vulkan before GL and DX12.
fn backend_order() -> Vec<wgpu::Backends> {
    if cfg!(target_os = "linux") {
        vec![wgpu::Backends::VULKAN, wgpu::Backends::GL, wgpu::Backends::PRIMARY]
    } else if cfg!(windows) {
        vec![wgpu::Backends::VULKAN, wgpu::Backends::DX12, wgpu::Backends::PRIMARY | wgpu::Backends::GL]
    } else if cfg!(target_os = "macos") {
        vec![wgpu::Backends::METAL, wgpu::Backends::PRIMARY | wgpu::Backends::GL]
    } else {
        vec![wgpu::Backends::PRIMARY | wgpu::Backends::GL]
    }
}

fn adapter_rank(device_type: wgpu::DeviceType) -> u8 {
    match device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    }
}

fn order_adapter_indices(device_types: &[wgpu::DeviceType], last_entry: bool) -> Vec<usize> {
    let mut indices: Vec<usize> =
        (0..device_types.len()).filter(|&i| last_entry || device_types[i] != wgpu::DeviceType::Cpu).collect();
    indices.sort_by_key(|&i| adapter_rank(device_types[i]));
    indices
}

// why: DX12 sizes its descriptor heap from max_non_sampler_bindings when the device opens.
pub(crate) fn device_limits(adapter: wgpu::Limits) -> wgpu::Limits {
    wgpu::Limits { max_non_sampler_bindings: adapter.max_non_sampler_bindings.min(65_536), ..adapter }
}

// why: NVIDIA takes about 30 ms to open and close each queue, and painters gain nothing past four of their own.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const MAX_VULKAN_QUEUES: usize = 5;

#[cfg(any(target_os = "linux", target_os = "windows"))]
static QUEUE_PRIORITIES: [f32; MAX_VULKAN_QUEUES] = [1.0; MAX_VULKAN_QUEUES];

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn open_vulkan_multi_queue(
    adapter: &wgpu::Adapter,
    desc: &wgpu::DeviceDescriptor<'static>,
) -> Option<Result<(wgpu::Device, wgpu::Queue, u32), String>> {
    // SAFETY: reads adapter Vulkan handles and opens a logical device with extra queues on family 0.
    let hal_adapter = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
    let instance = hal_adapter.shared_instance().raw_instance();
    let phd = hal_adapter.raw_physical_device();
    // SAFETY: queries queue family properties of the live physical device from its instance.
    let families = unsafe { instance.get_physical_device_queue_family_properties(phd) };
    let available = families.first().map_or(0, |family| family.queue_count) as usize;
    let queue_count = available.min(MAX_VULKAN_QUEUES);
    if queue_count < 2 {
        return None;
    }
    let priorities = &QUEUE_PRIORITIES[..queue_count];
    let callback: Box<wgpu::hal::vulkan::CreateDeviceCallback<'static>> = Box::new(move |args| {
        if let Some(info) = args.queue_create_infos.first_mut() {
            *info = ash::vk::DeviceQueueCreateInfo::default()
                .queue_family_index(info.queue_family_index)
                .queue_priorities(priorities);
        }
    });
    // SAFETY: requests only the features and limits in `desc` and raises family 0 queue count within `available`.
    let open = unsafe {
        hal_adapter.open_with_callback(
            desc.required_features,
            &desc.required_limits,
            &desc.memory_hints,
            Some(callback),
        )
    };
    drop(hal_adapter);
    let open = match open {
        Ok(open) => open,
        Err(error) => return Some(Err(error.to_string())),
    };
    // SAFETY: `open` was created directly from `adapter` with `desc`'s features and limits.
    let created = unsafe { adapter.create_device_from_hal::<wgpu::hal::api::Vulkan>(open, desc) };
    Some(created.map(|(device, queue)| (device, queue, queue_count as u32)).map_err(|error| error.to_string()))
}

pub(crate) fn open_shared_device(
    no_adapter: &str,
    request: impl Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue, u32), String> {
    open_device_inner(no_adapter, request, true)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn open_device(
    no_adapter: &str,
    request: impl Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let (adapter, device, queue, _) = open_device_inner(no_adapter, request, false)?;
    Ok((adapter, device, queue))
}

fn open_device_inner(
    no_adapter: &str,
    request: impl Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>,
    multi_queue: bool,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue, u32), String> {
    crate::vulkan_icd::prepare_vulkan_icd();
    let order = backend_order();
    let mut last = no_adapter.to_owned();
    for (i, &backends) in order.iter().enumerate() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            flags: wgpu::InstanceFlags::DISCARD_HAL_LABELS.with_env(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapters = pollster::block_on(instance.enumerate_adapters(backends));
        let infos: Vec<wgpu::AdapterInfo> = adapters.iter().map(wgpu::Adapter::get_info).collect();
        let device_types: Vec<wgpu::DeviceType> = infos.iter().map(|info| info.device_type).collect();
        let ranked = order_adapter_indices(&device_types, i + 1 == order.len());
        if ranked.is_empty() {
            if adapters.is_empty() && last == no_adapter {
                last = format!("{no_adapter} (no adapter on {backends:?})");
            }
            continue;
        }
        for index in ranked {
            let adapter = &adapters[index];
            let info = &infos[index];
            let desc = request(adapter);
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            if multi_queue && info.backend == wgpu::Backend::Vulkan {
                match open_vulkan_multi_queue(adapter, &desc) {
                    Some(Ok((device, queue, queue_count))) => {
                        log::info!(
                            "selected GPU adapter: {} ({:?}, {:?}, {queue_count} Vulkan queues)",
                            info.name,
                            info.device_type,
                            info.backend
                        );
                        return Ok((adapter.clone(), device, queue, queue_count));
                    }
                    Some(Err(error)) => {
                        log::warn!(
                            "multi-queue Vulkan open failed for {}, falling back to single queue: {error}",
                            info.name
                        );
                    }
                    None => {}
                }
            }
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            let _ = multi_queue;
            match pollster::block_on(adapter.request_device(&desc)) {
                Ok((device, queue)) => {
                    log::info!("selected GPU adapter: {} ({:?}, {:?})", info.name, info.device_type, info.backend);
                    return Ok((adapter.clone(), device, queue, 1));
                }
                Err(e) => {
                    log::warn!(
                        "GPU adapter failed to open: {} ({:?}, {:?}): {e}",
                        info.name,
                        info.device_type,
                        info.backend
                    );
                    last = format!("{no_adapter} ({e})");
                }
            }
        }
    }
    Err(last)
}

fn read_back(
    device: &Device,
    mut encoder: wgpu::CommandEncoder,
    target: &wgpu::Texture,
    (width, height): (u32, u32),
) -> Result<Vec<u8>, String> {
    let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let readback = device.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("nsh shader readback"),
        size: u64::from(stride) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    let queue = device.shared.lock_queue();
    let submission = device.queue.submit([encoder.finish()]);
    // why: the lock guards only the submit; holding it through the wait stalls every Skia context on the queue.
    drop(queue);
    let (sender, receiver) = mpsc::channel();
    readback.slice(..).map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    device
        .device
        .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
        .map_err(|e| format!("waiting for the shader's frame: {e}"))?;
    receiver
        .recv()
        .map_err(|_| "the shader's frame was never mapped".to_string())?
        .map_err(|e| format!("mapping the shader's frame: {e}"))?;
    let row = (width * 4) as usize;
    let data = readback.slice(..).get_mapped_range().map_err(|e| format!("reading the shader's frame: {e}"))?;
    if stride as usize == row {
        return Ok(data[..row * height as usize].to_vec());
    }
    let mut pixels = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        let start = y * stride as usize;
        pixels.extend_from_slice(&data[start..start + row]);
    }
    Ok(pixels)
}

fn open_shader_device() -> Result<Device, String> {
    let shared = SharedGpuContext::get()?;
    let (device, queue) = (shared.device().clone(), shared.queue().clone());

    let entry = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
        ty,
        count: None,
    };
    let uniform = || wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let pictures = || {
        let fragment = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        std::iter::once(fragment(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering))).chain(
            ShaderInput::ALL.into_iter().map(move |input| {
                fragment(
                    3 + input.index() as u32,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                )
            }),
        )
    };
    let layouts = [
        vec![entry(0, uniform())],
        vec![entry(0, uniform()), entry(1, uniform())],
        std::iter::once(entry(0, uniform())).chain(pictures()).collect(),
        [entry(0, uniform()), entry(1, uniform())].into_iter().chain(pictures()).collect(),
    ]
    .map(|entries: Vec<wgpu::BindGroupLayoutEntry>| {
        device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("nsh shader"), entries: &entries })
    });
    let pipeline_layouts = [0, 1, 2, 3].map(|i| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nsh shader"),
            bind_group_layouts: &[Some(&layouts[i])],
            immediate_size: 0,
        })
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("nsh shader pictures"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let empty_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nsh shader empty picture"),
        size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        empty_texture.as_image_copy(),
        &[0, 0, 0, 0],
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
        wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
    );
    let prepass_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("nsh shader linear prepass"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });
    let prepass_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("nsh shader linear prepass"),
        bind_group_layouts: &[Some(&prepass_layout)],
        immediate_size: 0,
    });
    let prepass_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("nsh shader linear prepass"),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(LINEAR_PREPASS_WGSL)),
    });
    let prepass_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("nsh shader linear prepass"),
        layout: Some(&prepass_pipeline_layout),
        vertex: wgpu::VertexState {
            module: &prepass_module,
            entry_point: Some("prepass_vertex"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &prepass_module,
            entry_point: Some("prepass_fragment"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: shared.wgpu_pipeline_cache(),
    });
    shared.save_wgpu_pipeline_cache();
    let empty = empty_texture.create_view(&Default::default());
    Ok(Device {
        shared,
        device,
        queue,
        layouts,
        pipeline_layouts,
        prepass_layout,
        prepass_pipeline,
        sampler,
        empty,
        compile: Mutex::new(()),
    })
}

fn validate_uniforms(item: &ShaderItem) -> Result<(), String> {
    let words = item.shader.uniform_size() / 4;
    if item.words.len() as u32 != words {
        return Err(format!("the shader's uniforms take {words} words, the layer holds {}", item.words.len()));
    }
    Ok(())
}

fn validate_chain(items: &[&ShaderItem]) -> Result<(u32, u32), String> {
    let first = items.first().ok_or_else(|| "a shader chain needs at least one pass".to_string())?;
    let size = frame_size(first);
    for item in items {
        validate_uniforms(item)?;
        if frame_size(item) != size {
            return Err("a shader chain's passes must share one frame size".to_string());
        }
        for input in item.shader.inputs().iter() {
            if !matches!(input, ShaderInput::Content | ShaderInput::To) {
                return Err("a chained shader pass can only read content".to_string());
            }
        }
    }
    Ok(size)
}

fn ping_pong_count(pass_count: usize) -> usize {
    pass_count.min(2)
}

fn ping_pong_slot(pass_index: usize) -> usize {
    pass_index % 2
}

fn make_uniform_buffer(device: &Device, label: &str, bytes: &[u8]) -> wgpu::Buffer {
    let buffer = device.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    device.queue.write_buffer(&buffer, 0, bytes);
    buffer
}

fn input_view(device: &Device, frame: &RenderedFrame) -> Result<wgpu::TextureView, String> {
    match frame {
        RenderedFrame::Pixels(picture) => upload(device, picture),
        RenderedFrame::GpuTexture { texture, .. } => Ok(texture.create_view(&Default::default())),
    }
}

fn needs_linear_prepass(wgsl: &str) -> bool {
    wgsl.contains("fn fx_light(")
}

#[cfg(test)]
fn premul_srgb_to_premul_linear(c: [f32; 4]) -> [f32; 4] {
    let a = c[3];
    if a <= 0.0 {
        return [0.0, 0.0, 0.0, 0.0];
    }
    let decode = |v: f32| {
        let s = (v / a).clamp(0.0, 1.0);
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    [decode(c[0]) * a, decode(c[1]) * a, decode(c[2]) * a, a]
}

fn frame_dimensions(frame: &RenderedFrame) -> (u32, u32) {
    match frame {
        RenderedFrame::Pixels(picture) => (picture.width, picture.height),
        RenderedFrame::GpuTexture { width, height, .. } => (*width, *height),
    }
}

fn make_linear_target_on(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nsh shader linear frame"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn record_linear_prepass_into(
    device: &Device,
    encoder: &mut wgpu::CommandEncoder,
    src_view: &wgpu::TextureView,
    linear_tex: &wgpu::Texture,
) -> wgpu::TextureView {
    let linear_view = linear_tex.create_view(&Default::default());
    let group = device.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nsh shader linear prepass"),
        layout: &device.prepass_layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src_view) }],
    });
    record_pass(encoder, &linear_view, &device.prepass_pipeline, &group);
    linear_view
}

fn record_linear_prepass(
    device: &Device,
    encoder: &mut wgpu::CommandEncoder,
    src_view: &wgpu::TextureView,
    (width, height): (u32, u32),
) -> wgpu::TextureView {
    let linear_tex = make_linear_target_on(&device.device, width, height);
    record_linear_prepass_into(device, encoder, src_view, &linear_tex)
}

pub(crate) fn make_shader_target(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nsh shader frame"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: SHARED_TEXTURE_USAGES,
        view_formats: &[],
    })
}

fn make_target(device: &Device, width: u32, height: u32) -> wgpu::Texture {
    make_shader_target(&device.device, width, height)
}

fn make_bind_group(
    device: &Device,
    index: usize,
    builtins_buffer: &wgpu::Buffer,
    uniform_buffer: Option<&wgpu::Buffer>,
    views: [&wgpu::TextureView; 4],
) -> wgpu::BindGroup {
    let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: builtins_buffer.as_entire_binding() }];
    if let Some(buffer) = uniform_buffer {
        entries.push(wgpu::BindGroupEntry { binding: 1, resource: buffer.as_entire_binding() });
    }
    if index >= 2 {
        entries.push(wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&device.sampler) });
        for (i, view) in views.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry {
                binding: 3 + i as u32,
                resource: wgpu::BindingResource::TextureView(view),
            });
        }
    }
    device.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nsh shader"),
        layout: &device.layouts[index],
        entries: &entries,
    })
}

fn record_pass(
    encoder: &mut wgpu::CommandEncoder,
    target_view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("nsh shader"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target_view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

fn finish_frame(
    device: &Device,
    encoder: wgpu::CommandEncoder,
    target: wgpu::Texture,
    (width, height): (u32, u32),
    resident: bool,
) -> Result<RenderedFrame, String> {
    if resident {
        let queue = device.shared.lock_queue();
        device.queue.submit([encoder.finish()]);
        drop(queue);
        return Ok(RenderedFrame::GpuTexture { texture: target, width, height, premultiplied: true });
    }
    let pixels = read_back(device, encoder, &target, (width, height))?;
    Ok(RenderedFrame::Pixels(Picture { width, height, pixels }))
}

fn upload(device: &Device, picture: &Picture) -> Result<wgpu::TextureView, String> {
    let limit = device.device.limits().max_texture_dimension_2d;
    if picture.width > limit || picture.height > limit {
        return Err(format!(
            "a shader's picture of {}x{} is larger than the device's {limit} pixels a side",
            picture.width, picture.height
        ));
    }
    let texture = device.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nsh shader picture"),
        size: wgpu::Extent3d { width: picture.width, height: picture.height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    device.queue.write_texture(
        texture.as_image_copy(),
        &picture.pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(picture.width * 4),
            rows_per_image: Some(picture.height),
        },
        wgpu::Extent3d { width: picture.width, height: picture.height, depth_or_array_layers: 1 },
    );
    Ok(texture.create_view(&Default::default()))
}

fn layout_index(shader: &Shader) -> usize {
    usize::from(shader.uniform_size() > 0) + 2 * usize::from(!shader.inputs().is_empty())
}

pub fn frame_size(item: &ShaderItem) -> (u32, u32) {
    let (w, h) = grown(item);
    let mut scale = item.scale.max(0.0) * item.render_scale;
    let side = w.max(h) * scale;
    if side > MAX_SIDE as f32 {
        scale *= MAX_SIDE as f32 / side;
    }
    // why: wgpu refuses a zero-size texture, so a box under half a pixel still gets one pixel.
    (pixels(w * scale).max(1), pixels(h * scale).max(1))
}

pub fn picture_size(item: &ShaderItem) -> (u32, u32) {
    let (w, h) = grown(item);
    (pixels(w * item.scale), pixels(h * item.scale))
}

fn grown(item: &ShaderItem) -> (f32, f32) {
    let grow = 2.0 * item.overflow;
    (item.size.width + grow, item.size.height + grow)
}

fn pixels(n: f32) -> u32 {
    n.round().max(0.0) as u32
}

fn builtins_bytes(item: &ShaderItem) -> [u8; 32] {
    let (frame_w, _) = frame_size(item);
    let (w, _) = grown(item);
    // why: nsh-engine defines nsh.scale as the frame's pixels per point after the render scale and the side limit.
    let scale = frame_w as f32 / w.max(f32::MIN_POSITIVE);
    let words = builtins(
        Size { width: Points(item.size.width), height: Points(item.size.height) },
        item.time_s,
        scale,
        Percentage(item.progress),
        Points(item.overflow),
    );
    let mut bytes = [0; 32];
    for (to, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *to = word.to_le_bytes();
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_rank_prefers_discrete_over_integrated_virtual_other_and_cpu() {
        assert!(adapter_rank(wgpu::DeviceType::DiscreteGpu) < adapter_rank(wgpu::DeviceType::IntegratedGpu));
        assert!(adapter_rank(wgpu::DeviceType::IntegratedGpu) < adapter_rank(wgpu::DeviceType::VirtualGpu));
        assert!(adapter_rank(wgpu::DeviceType::VirtualGpu) < adapter_rank(wgpu::DeviceType::Other));
        assert!(adapter_rank(wgpu::DeviceType::Other) < adapter_rank(wgpu::DeviceType::Cpu));
    }

    #[test]
    fn order_adapter_indices_ranks_hardware_ahead_of_cpu_and_preserves_ties() {
        let types = [
            wgpu::DeviceType::Cpu,
            wgpu::DeviceType::VirtualGpu,
            wgpu::DeviceType::DiscreteGpu,
            wgpu::DeviceType::IntegratedGpu,
            wgpu::DeviceType::DiscreteGpu,
            wgpu::DeviceType::Other,
        ];
        assert_eq!(order_adapter_indices(&types, false), vec![2, 4, 3, 1, 5]);
        assert_eq!(order_adapter_indices(&types, true), vec![2, 4, 3, 1, 5, 0]);
        assert_eq!(order_adapter_indices(&[wgpu::DeviceType::Cpu], false), Vec::<usize>::new());
        assert_eq!(order_adapter_indices(&[wgpu::DeviceType::Cpu], true), vec![0]);
    }

    #[test]
    fn the_device_asks_for_the_adapters_limits_with_bindings_capped() {
        let adapter = wgpu::Limits {
            max_texture_dimension_2d: 16_384,
            max_non_sampler_bindings: 1_000_000,
            ..Default::default()
        };
        let limits = device_limits(adapter.clone());
        assert_eq!(limits.max_non_sampler_bindings, 65_536);
        assert_eq!(limits.max_texture_dimension_2d, 16_384, "the adapter's resolution");
        let small = wgpu::Limits { max_non_sampler_bindings: 1_000, ..wgpu::Limits::downlevel_webgl2_defaults() };
        assert_eq!(device_limits(small.clone()), small, "a GL adapter's own limits are kept");
    }

    #[test]
    fn ping_pong_uses_at_most_two_targets_without_aliasing() {
        assert_eq!(ping_pong_count(1), 1);
        assert_eq!(ping_pong_count(2), 2);
        assert_eq!(ping_pong_count(5), 2);
        for pass_index in 1..6 {
            assert_ne!(ping_pong_slot(pass_index - 1), ping_pong_slot(pass_index));
        }
        assert_eq!(ping_pong_slot(0), 0);
        assert_eq!(ping_pong_slot(1), 1);
        assert_eq!(ping_pong_slot(2), 0);
        assert_eq!(ping_pong_slot(4), 0);
    }

    #[test]
    fn render_chain_rejects_empty_pass_list() {
        assert!(validate_chain(&[]).is_err());
    }

    #[test]
    fn linear_prepass_converts_premul_srgb_at_half_and_zero_alpha() {
        let half_grey_premul = [0.25, 0.25, 0.25, 0.5];
        let out = premul_srgb_to_premul_linear(half_grey_premul);
        let expected_straight = ((0.5_f32 + 0.055) / 1.055).powf(2.4);
        let expected_premul = expected_straight * 0.5;
        let wrong_hardware_srgb = ((0.25_f32 + 0.055) / 1.055).powf(2.4);
        assert!((out[0] - expected_premul).abs() < 1e-6);
        assert!((out[1] - expected_premul).abs() < 1e-6);
        assert!((out[2] - expected_premul).abs() < 1e-6);
        assert_eq!(out[3], 0.5);
        assert!(out[0] > wrong_hardware_srgb * 2.0);

        assert_eq!(premul_srgb_to_premul_linear([0.0, 0.0, 0.0, 0.0]), [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(premul_srgb_to_premul_linear([0.5, 0.5, 0.5, 0.0]), [0.0, 0.0, 0.0, 0.0]);

        assert!(needs_linear_prepass("fn fx_light(p: vec2f) -> vec4f { return fx_sample(p); }"));
        assert!(!needs_linear_prepass("fn shade(uv: vec2f) -> vec4f { return sample_content(uv); }"));
    }

    #[test]
    fn pipeline_cache_evicts_oldest_past_cap_without_growing() {
        let mut cache = PipelineCache::new(3);
        cache.insert(1, "p1");
        cache.insert(2, "p2");
        cache.insert(3, "p3");
        assert_eq!(cache.len(), 3);

        cache.insert(2, "p2-updated");
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.get(&2), Some(&"p2-updated"));

        cache.insert(4, "p4");
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.get(&1), None);
        assert_eq!(cache.get(&2), Some(&"p2-updated"));
        assert_eq!(cache.get(&3), Some(&"p3"));
        assert_eq!(cache.get(&4), Some(&"p4"));

        let mut bounded = PipelineCache::new(MAX_PIPELINES);
        for key in 0..(MAX_PIPELINES as u64 + 16) {
            bounded.insert(key, key);
        }
        assert_eq!(bounded.len(), MAX_PIPELINES);
        for evicted in 0..16u64 {
            assert_eq!(bounded.get(&evicted), None);
        }
        for retained in 16..(MAX_PIPELINES as u64 + 16) {
            assert_eq!(bounded.get(&retained), Some(&retained));
        }
    }
}
