use std::{
    borrow::Cow,
    collections::{BTreeMap, VecDeque},
    fs::{self, File},
    io::Write,
    ops::Deref,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError, RwLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
};

use rustc_hash::{FxHashMap, FxHashSet};

use glam::{Mat3, Mat4, Vec2, Vec3, Vec4};
use wgpu::util::DeviceExt;

use crate::contact::{self, Contact, local_bounds};
use crate::data::{self, MAX_SIDE_TARGETS, data_scene};
use crate::env_map::EnvMap;
use crate::equirect;
use crate::error::{Error, Result};
use crate::lens::Bent;
use crate::lut::Lut3D;
use crate::raster::{WVertex, ordered_bits};
use crate::rays::Beam;
use crate::refraction::{Refraction, attenuation_ratio};
use crate::render::{
    BloomKernel, Image, MAX_BLOOM_REACH, MAX_SIDE, bloom_level, camera_basis, camera_up, casts_shadow, check_material,
    coarse_side, custom_dof_taps, dof_use_half, face_normal, halation_steps, halved, in_order, line_material,
    line_quads, no_scenes, point_quads_indexed, points_material, reflection_matrix, reflector_plane, reflector_quad,
    render_path_with, render_scenes, side_outputs, sprite_material, sprite_quad, ssao_use_half, with_output,
};
use crate::scene::{
    AlphaMode, Blending, Dof, Environment, Fog, Instance, LensBend, LightKind, MAX_CLIP_PLANES, MAX_DOF_SAMPLES,
    MAX_GOBOS, MAX_LIGHTS, MAX_SHADER_MAPS, MAX_SHADER_UNIFORMS, Material, Mesh, Object, Output, OutputColorSpace,
    PathTrace, PostFx, Scene, ShaderMaterial, ShaderUniformKind, ShadowMapType, Ssao, StencilFunc, StencilOp,
    StencilState, Texture, TextureFilter, TextureWrap, ToneMapping, check_clip_plane, check_lights, check_points,
    check_sprite, check_transform, linear_to_srgb, rect_area_basis,
};
use crate::shade::project;
use crate::shadow::{self, DepthBias, MAX_LAYERS};
use crate::surface_maps::SurfaceMap;
use crate::world::{World, distance_in_front};

mod icd;
mod lens;
mod path;
mod rays;
mod volume;

pub fn create_instance() -> wgpu::Instance {
    create_instance_with(wgpu::Backends::PRIMARY | wgpu::Backends::GL)
}

pub fn create_instance_with(backends: wgpu::Backends) -> wgpu::Instance {
    icd::prepare_vulkan_icd();
    wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathFallbackReason {
    Lens,
    Caustics,
    Denoise,
    EnvMap,
    Gobos,
    BackgroundEnvironment,
    LightProbe,
    MaterialTextures,
    UnsupportedMaterial,
    AoMap,
    UnsupportedObject,
    FrameTooLarge { width: u32, height: u32 },
    MaskedLights,
    DeviceUnsupported,
    DirectX12,
    SceneBuildUnsupported,
    RayQueryFallback,
    NonColorOutput,
}

impl std::fmt::Display for PathFallbackReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lens => write!(f, "Scene3D lens is active"),
            Self::Caustics => write!(f, "path.caustics is enabled"),
            Self::Denoise => write!(f, "path.denoise is enabled"),
            Self::EnvMap => write!(f, "scene envMap is active"),
            Self::Gobos => write!(f, "scene gobos are active"),
            Self::BackgroundEnvironment => write!(f, "scene backgroundEnvironment is enabled"),
            Self::LightProbe => write!(f, "scene lightProbeSh is active"),
            Self::MaterialTextures => write!(f, "materials use textures unsupported by GPU path tracer"),
            Self::UnsupportedMaterial => write!(
                f,
                "materials use anisotropy, iridescence, dispersion, or smoothClearcoat unsupported by GPU path tracer"
            ),
            Self::AoMap => write!(f, "materials use aoMap unsupported by GPU path tracer"),
            Self::UnsupportedObject => write!(f, "scene contains non-mesh objects"),
            Self::FrameTooLarge { width, height } => {
                write!(f, "frame {width}x{height} exceeds GPU path buffer limits")
            }
            Self::MaskedLights => write!(f, "a Light has only or except"),
            Self::DeviceUnsupported => write!(f, "GPU device limits do not support path tracing"),
            Self::DirectX12 => {
                write!(f, "the GPU path tracer draws a black picture on DirectX 12; a Vulkan driver lets the GPU trace")
            }
            Self::SceneBuildUnsupported => write!(f, "scene could not be built for GPU path tracing"),
            Self::RayQueryFallback => write!(f, "EXPERIMENTAL_RAY_QUERY unavailable; using software BVH"),
            Self::NonColorOutput => write!(f, "non-color output pass requested"),
        }
    }
}

fn strict_gpu_enabled() -> bool {
    std::env::var_os("SUPERMOTION_STRICT_GPU").is_some_and(|v| v == "1" || v == "true")
}

const LIGHT_BYTES: usize = 96;
const COMPILE_STACK_BYTES: usize = 16 << 20;
const SHADOW_LAYER_BYTES: u64 = 64;
const FRAME_HEAD_BYTES: usize = 64 + 16 + 16 + 16 * 9 + 16 + 16 + 16 + 16 + 16;
const SHADOWS_OFFSET: usize = FRAME_HEAD_BYTES;
const SHADOW_LAYER_FRAME_BYTES: usize = 96;
const LIGHTS_OFFSET: usize = SHADOWS_OFFSET + SHADOW_LAYER_FRAME_BYTES * MAX_LAYERS;
const FRAME_TAIL_OFFSET: usize = LIGHTS_OFFSET + LIGHT_BYTES * MAX_LIGHTS;
const FRAME_TAIL_BYTES: usize = 64 + 16 + 16 + 32 + 16;
const FRAME_BYTES: usize = FRAME_TAIL_OFFSET + FRAME_TAIL_BYTES;
const RADIANCE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const GLOW: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const DEPTH_STENCIL: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
const OUTPUT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const VERTEX_FLOATS: usize = 17;
const INSTANCE_FLOATS: usize = 29;
const DRAW_BYTES: u64 = 592;
const SURFACE_MAP_BYTES: usize = 48;
const SHADER_PARAMS_BYTES: u64 = 16 + 16 * (MAX_SHADER_MAPS as u64) * 2 + 16 * MAX_SHADER_UNIFORMS as u64;
const MAX_CUSTOM_PIPELINES: usize = 64;
const BLOOM_BYTES: usize = 16 * 3 + MAX_BLOOM_REACH * 4;
const DOWN_BRIGHT_BYTES: usize = 32;
const SSAO_BYTES: usize = 64;
const DOF_BYTES: usize = 32 + MAX_DOF_SAMPLES as usize * 16;
const POST_BYTES: usize = 176;
const TONE_BYTES: usize = 48 + 16 * 5;
const MAX_TARGETS: usize = 8;
const MAX_LANES: usize = 16;
const MAX_POOLED_OUTPUTS: usize = 16;
const MAX_POOLED_READBACKS: usize = 16;
const DRAW_GROUPS_CAP: usize = 1024;
const STAGING_CHUNK_BYTES: u64 = 256 * 1024;
const DISCRETE_VULKAN_STAGING_CHUNK_BYTES: u64 = 4 * 1024 * 1024;
const PIPELINE_CACHE_MAGIC: &[u8; 4] = b"SMPC";
const PIPELINE_CACHE_VERSION: u32 = 1;
const PIPELINE_CACHE_HEADER_BYTES: usize = 4 + 4 + 32;
const MAX_PIPELINE_CACHE_BYTES: usize = 64 * 1024 * 1024;
const FIRST_PRUNE: usize = 32;
const CONTACT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
const CONTACT_BLUR_BYTES: u64 = 16;

const MATERIAL_SURFACE_COUNT: usize = SurfaceMap::COUNT + 3;

type SamplerKey = (TextureWrap, TextureWrap, TextureFilter, bool, u16);
type DrawGroupKey = ([usize; 5], [SamplerKey; 5], u64);
type GoboTextures = [Option<Arc<Texture>>; SurfaceMap::COUNT];
type GoboKey = [usize; SurfaceMap::COUNT];
type SurfaceTextures = [Option<Arc<Texture>>; MATERIAL_SURFACE_COUNT];
type SurfaceKey = [usize; MATERIAL_SURFACE_COUNT];
type DrawGroupEntry = ([Option<Weak<Texture>>; 5], wgpu::BindGroup, u64);
type GlowKey = ((u32, u32), usize);
type BloomPassKey = (BloomSource, GlowKey);
type DofGroupKey = ((u32, u32, u32), bool, bool);
type DofLayeredGroupKey = ((u32, u32, u32), bool);
type ToneGroupKey = (u32, u32, u32, Option<GlowKey>, bool, u8);
type AccumToneGroupKey = ((u32, u32), Option<GlowKey>);
type PostGroupKey = (u32, u32, bool, [u8; 32]);
type PostGroupEntry = (Option<Weak<Lut3D>>, wgpu::BindGroup);

pub const OUTPUT_USAGES: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::COPY_DST);

#[derive(Clone, Debug)]
pub struct GpuImage {
    pub texture: wgpu::Texture,
    pub width: u32,
    pub height: u32,
}

pub struct PendingRead {
    width: u32,
    height: u32,
    stride: u32,
    needed: u64,
    buffer: wgpu::Buffer,
    size: u64,
    submission: wgpu::SubmissionIndex,
    receiver: mpsc::Receiver<std::result::Result<(), wgpu::BufferAsyncError>>,
}

impl GpuImage {
    pub fn read(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Image> {
        let (width, height) = (self.width, self.height);
        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let needed = u64::from(stride) * u64::from(height);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("supermotion-3d readback"),
            size: needed,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(height),
                },
            },
            extent(width, height),
        );
        let submission = queue.submit([encoder.finish()]);
        let (sender, receiver) = mpsc::channel();
        buffer.slice(..needed).map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        device
            .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
            .map_err(|error| Error::new(format!("Scene3D: waiting for the GPU image: {error}")))?;
        receiver
            .recv()
            .map_err(|_| Error::new("Scene3D: the GPU image was never mapped"))?
            .map_err(|error| Error::new(format!("Scene3D: mapping the GPU image: {error}")))?;
        let data = buffer
            .slice(..needed)
            .get_mapped_range()
            .map_err(|error| Error::new(format!("Scene3D: reading the GPU image: {error}")))?;
        let row = width as usize * 4;
        let mut rgba = Vec::with_capacity(row * height as usize);
        for y in 0..height as usize {
            rgba.extend_from_slice(&data[y * stride as usize..y * stride as usize + row]);
        }
        drop(data);
        buffer.unmap();
        Ok(Image { width, height, rgba })
    }
}

pub fn render_gpu(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene: &Scene,
    width: u32,
    height: u32,
) -> Result<GpuImage> {
    let renderer = GpuRenderer::new(device, queue)?;
    renderer.encode_and_submit(scene, width, height)
}

pub type SubmitGuard = Arc<dyn Fn(&mut dyn FnMut()) + Send + Sync>;

pub(crate) struct SubmitQueue {
    queue: wgpu::Queue,
    guard: Option<SubmitGuard>,
}

impl SubmitQueue {
    pub(crate) fn submit(&self, commands: impl IntoIterator<Item = wgpu::CommandBuffer>) -> wgpu::SubmissionIndex {
        let Some(guard) = &self.guard else {
            return self.queue.submit(commands);
        };
        let mut commands = Some(commands);
        let mut submission = None;
        guard(&mut || submission = commands.take().map(|commands| self.queue.submit(commands)));
        submission.expect("the submit guard runs the submit it is given")
    }
}

impl Deref for SubmitQueue {
    type Target = wgpu::Queue;

    fn deref(&self) -> &wgpu::Queue {
        &self.queue
    }
}

pub struct GpuRenderer {
    device: wgpu::Device,
    queue: SubmitQueue,
    frame_layout: wgpu::BindGroupLayout,
    shadow_frame_layout: wgpu::BindGroupLayout,
    draw_layout: wgpu::BindGroupLayout,
    tone_layout: wgpu::BindGroupLayout,
    tone_env_layout: wgpu::BindGroupLayout,
    bloom_layout: wgpu::BindGroupLayout,
    ssao_depth_layout: wgpu::BindGroupLayout,
    ssao_occ_layout: wgpu::BindGroupLayout,
    ssao_blur_layout: wgpu::BindGroupLayout,
    dof_single_layout: wgpu::BindGroupLayout,
    dof_layered_layout: wgpu::BindGroupLayout,
    dof_upsample_single_layout: wgpu::BindGroupLayout,
    dof_upsample_layered_layout: wgpu::BindGroupLayout,
    post_layout: wgpu::BindGroupLayout,
    transmission_layout: wgpu::BindGroupLayout,
    refraction_layout: wgpu::PipelineLayout,
    soft_layouts: [(wgpu::BindGroupLayout, wgpu::PipelineLayout); 2],
    mip_layout: wgpu::BindGroupLayout,
    mip_pipeline: OnceLock<wgpu::RenderPipeline>,
    backdrop_pipeline: wgpu::RenderPipeline,
    accum_pipeline: wgpu::RenderPipeline,
    down_bright: OnceLock<Option<(wgpu::BindGroupLayout, wgpu::ComputePipeline)>>,
    deform_pipelines: OnceLock<Option<DeformPipelines>>,
    glow_format: wgpu::TextureFormat,
    bloom_pipelines: OnceLock<[wgpu::RenderPipeline; 4]>,
    ssao_pipelines: OnceLock<[wgpu::RenderPipeline; 4]>,
    dof_pipelines: OnceLock<[wgpu::RenderPipeline; 7]>,
    ray_passes: OnceLock<rays::RayPasses>,
    lens_pass: OnceLock<lens::LensPass>,
    volume_pass: OnceLock<volume::VolumePass>,
    path_tracer: OnceLock<path::GpuPathTracer>,
    post_pipeline: OnceLock<[wgpu::RenderPipeline; 2]>,
    shadow_pipeline: wgpu::RenderPipeline,
    shadow_instanced_pipeline: wgpu::RenderPipeline,
    shadow_clip_pipeline: wgpu::RenderPipeline,
    shadow_clip_instanced_pipeline: wgpu::RenderPipeline,
    shadow_stride: u64,
    scene_module: wgpu::ShaderModule,
    scene_layout: wgpu::PipelineLayout,
    shader_params_layout: wgpu::BindGroupLayout,
    custom_pipeline_layout: wgpu::PipelineLayout,
    custom_shadow_layout: wgpu::PipelineLayout,
    shadow_module: wgpu::ShaderModule,
    shader_compile: Mutex<()>,
    tone_pipeline: wgpu::RenderPipeline,
    shadow_sampler: wgpu::Sampler,
    linear_sampler: wgpu::Sampler,
    env_sampler: wgpu::Sampler,
    contact_layouts: [wgpu::BindGroupLayout; 2],
    contact_pipelines: OnceLock<[wgpu::RenderPipeline; 2]>,
    transmission_sampler: wgpu::Sampler,
    white: wgpu::TextureView,
    flat_normal: wgpu::TextureView,
    no_surface: GpuSurface,
    no_gobos: GpuSurface,
    unshadowed: wgpu::TextureView,
    no_glow: wgpu::TextureView,
    no_lut: wgpu::TextureView,
    env_dummy: wgpu::TextureView,
    env_dummy_group: wgpu::BindGroup,
    cache: RwLock<Cache>,
    encoding: Mutex<()>,
    lanes: Mutex<VecDeque<Lane>>,
    outputs: Mutex<Vec<(wgpu::Texture, wgpu::TextureView)>>,
    readbacks: Mutex<Vec<(wgpu::Buffer, u64)>>,
    direct_mappable_ring: bool,
    bypass_staging_belt: bool,
    is_vulkan: bool,
    staging_chunk_bytes: u64,
    pipeline_cache: Option<wgpu::PipelineCache>,
    pipeline_cache_path: Option<PathBuf>,
    pipeline_cache_digest: Mutex<[u8; 32]>,
    unsaved_pipelines: AtomicBool,
    max_immediate_size: u32,
    peak_vram_bytes: AtomicU64,
    tracked_vram_bytes: AtomicU64,
    last_path_fallback: Mutex<Option<PathFallbackReason>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum PipelineKind {
    OpaquePlainNoCoatBack,
    OpaquePlainNoCoatFront,
    OpaquePlainNoCoatDouble,
    OpaquePlainBack,
    OpaquePlainFront,
    OpaquePlainDouble,
    OpaqueNoCoatBack,
    OpaqueNoCoatFront,
    OpaqueNoCoatDouble,
    OpaqueBack,
    OpaqueFront,
    OpaqueDouble,
    OpaqueInstanced,
    AlphaTest,
    Refractive,
    Reflector,
    Contact,
    Transparent,
    TransparentBack,
    TransparentDouble,
    TransparentNoDepth,
    Additive,
    AdditiveInstanced,
    AdditiveNoDepth,
    Multiply,
    MultiplyInstanced,
    MultiplyNoDepth,
    ShadowCatcher,
    CustomOpaque,
    CustomTransparent,
    CustomAdditive,
    CustomMultiply,
}

impl PipelineKind {
    fn is_transparent(self) -> bool {
        matches!(
            self,
            Self::Refractive
                | Self::Transparent
                | Self::TransparentBack
                | Self::TransparentDouble
                | Self::TransparentNoDepth
                | Self::Additive
                | Self::AdditiveInstanced
                | Self::AdditiveNoDepth
                | Self::Multiply
                | Self::MultiplyInstanced
                | Self::MultiplyNoDepth
                | Self::ShadowCatcher
                | Self::CustomTransparent
                | Self::CustomAdditive
                | Self::CustomMultiply
        )
    }

    fn is_layer(self) -> bool {
        let non_layer = matches!(
            self,
            Self::Additive
                | Self::AdditiveInstanced
                | Self::AdditiveNoDepth
                | Self::Multiply
                | Self::MultiplyInstanced
                | Self::MultiplyNoDepth
                | Self::CustomAdditive
                | Self::CustomMultiply
        );
        self.is_transparent() && !non_layer
    }

    fn takes_soft(self) -> bool {
        matches!(
            self,
            Self::Transparent | Self::Additive | Self::AdditiveInstanced | Self::Multiply | Self::MultiplyInstanced
        )
    }

    fn sort_key(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PipelineKey {
    samples: u32,
    kind: PipelineKind,
    solid: bool,
    clipped: bool,
    depth_write: bool,
    color_write: bool,
    polygon_offset: Option<(i32, i32)>,
    stencil: Option<StencilState>,
    depth_format: wgpu::TextureFormat,
    soft: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ScenePass {
    Main,
    Reflected,
    Focus,
}

impl ScenePass {
    fn compiled_key(self, key: PipelineKey) -> PipelineKey {
        PipelineKey { clipped: key.clipped || self == Self::Reflected, ..key }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SoftDepth {
    Attached,
    Copied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CustomPipelineKey {
    wgsl_hash: [u8; 32],
    samples: u32,
    blending: Blending,
    cull_mode: u8,
    transparent: bool,
    instanced: bool,
    depth_write: bool,
    color_write: bool,
    polygon_offset: Option<(i32, i32)>,
    stencil: Option<StencilState>,
    depth_format: wgpu::TextureFormat,
    pass: CustomPass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum CustomPass {
    Scene,
    Reflection,
    Focus,
    Sides { count: u8 },
    Shadow { clipped: bool },
}

type HeldTextures = [Option<Weak<Texture>>; MATERIAL_SURFACE_COUNT];
type HeldGobos = [Option<Weak<Texture>>; SurfaceMap::COUNT];

#[derive(Default)]
struct Cache {
    meshes: FxHashMap<(usize, Shape), (Weak<Mesh>, Arc<Geometry>)>,
    bounds: FxHashMap<usize, (Weak<Mesh>, Option<[Vec3; 2]>)>,
    textures: FxHashMap<(usize, bool), (Weak<Texture>, wgpu::TextureView)>,
    surfaces: FxHashMap<SurfaceKey, (HeldTextures, GpuSurface)>,
    gobos: FxHashMap<GoboKey, (HeldGobos, GpuSurface)>,
    surfaces_made: u64,
    env_maps: FxHashMap<usize, (Weak<EnvMap>, GpuEnv)>,
    luts: FxHashMap<[u8; 32], (Weak<Lut3D>, wgpu::TextureView)>,
    samplers: FxHashMap<SamplerKey, wgpu::Sampler>,
    pipelines: FxHashMap<PipelineKey, wgpu::RenderPipeline>,
    reflected_pipelines: FxHashMap<PipelineKey, wgpu::RenderPipeline>,
    focus_pipelines: FxHashMap<PipelineKey, wgpu::RenderPipeline>,
    custom_pipelines: FxHashMap<CustomPipelineKey, (wgpu::RenderPipeline, u64)>,
    custom_order: BTreeMap<u64, CustomPipelineKey>,
    custom_clock: u64,
    custom_pipeline_compiles: usize,
    prune_meshes_at: usize,
    prune_bounds_at: usize,
    prune_gobos_at: usize,
    prune_env_maps_at: usize,
    prune_luts_at: usize,
}

#[derive(Clone)]
struct GpuSurface {
    id: u64,
    textures: wgpu::TextureView,
    placements: wgpu::Buffer,
}

#[derive(Clone)]
struct GpuEnv {
    view: wgpu::TextureView,
    tone_group: wgpu::BindGroup,
}

type ShaderGroupEntry = ([Option<Weak<Texture>>; MAX_SHADER_MAPS], wgpu::BindGroup);

#[derive(Default)]
struct Lane {
    shadow_maps: Option<ShadowMaps>,
    point_shadow_maps: Option<ShadowMaps>,
    shadow_layer_keys: Vec<u64>,
    point_shadow_layer_keys: Vec<u64>,
    targets: FxHashMap<(u32, u32, u32), TargetEntry>,
    accums: FxHashMap<(u32, u32), wgpu::TextureView>,
    glows: FxHashMap<(u32, u32), Vec<[wgpu::TextureView; 2]>>,
    dof_radiances: FxHashMap<(u32, u32), wgpu::TextureView>,
    dof_coarse_radiances: FxHashMap<(u32, u32), wgpu::TextureView>,
    dof_focus_maps: FxHashMap<(u32, u32), wgpu::TextureView>,
    ray_radiances: FxHashMap<(u32, u32), wgpu::TextureView>,
    down_rads: FxHashMap<(u32, u32), wgpu::TextureView>,
    bright_storages: FxHashMap<(u32, u32), wgpu::TextureView>,
    frame_buffer: Option<wgpu::Buffer>,
    shadow_layer_buffer: Option<wgpu::Buffer>,
    shadow_frame_group: Option<wgpu::BindGroup>,
    frame_group_shadowed:
        Option<(wgpu::TextureView, wgpu::TextureView, Option<wgpu::TextureView>, u64, wgpu::BindGroup)>,
    frame_group_unshadowed: Option<(Option<wgpu::TextureView>, u64, wgpu::BindGroup)>,
    draw_buffer: Option<(wgpu::Buffer, u64)>,
    shader_buffer: Option<(wgpu::Buffer, u64)>,
    shader_groups: FxHashMap<ShaderGroupKey, ShaderGroupEntry>,
    default_draw_group: Option<wgpu::BindGroup>,
    draw_groups: FxHashMap<DrawGroupKey, DrawGroupEntry>,
    draw_group_clock: u64,
    frame_draw_groups: Vec<Option<wgpu::BindGroup>>,
    frame_shader_groups: Vec<Option<wgpu::BindGroup>>,
    world_buffer: Option<(wgpu::Buffer, u64)>,
    world_indices: Option<(wgpu::Buffer, u64)>,
    instance_buffer: Option<(wgpu::Buffer, u64)>,
    bloom_buffers: Option<[wgpu::Buffer; 3]>,
    down_bright_buffer: Option<wgpu::Buffer>,
    dof_buffer: Option<wgpu::Buffer>,
    bloom_passes: FxHashMap<BloomPassKey, Vec<BloomPass>>,
    down_bright_groups: FxHashMap<(u32, u32, u32, u8), wgpu::BindGroup>,
    dof_groups: FxHashMap<DofGroupKey, wgpu::BindGroup>,
    dof_layered_groups: FxHashMap<DofLayeredGroupKey, wgpu::BindGroup>,
    dof_upsample_single_groups: FxHashMap<DofLayeredGroupKey, wgpu::BindGroup>,
    dof_upsample_layered_groups: FxHashMap<DofLayeredGroupKey, wgpu::BindGroup>,
    focus_layers: Option<((u32, u32, u32), FocusLayers)>,
    side_layers: Option<((u32, u32, u32), Vec<FocusLayers>)>,
    transmission: Option<TransmissionCache>,
    reflect_slots: Vec<ReflectSlot>,
    contact_slots: Vec<ContactSlot>,
    ssao_depths: FxHashMap<(u32, u32), wgpu::TextureView>,
    ssao_occs: FxHashMap<(u32, u32), wgpu::TextureView>,
    ssao_buffer: Option<wgpu::Buffer>,
    ssao_depth_groups: FxHashMap<(u32, u32, u32), wgpu::BindGroup>,
    ssao_occ_groups: FxHashMap<(u32, u32, u32), wgpu::BindGroup>,
    ssao_blur_groups: FxHashMap<((u32, u32, u32), bool), wgpu::BindGroup>,
    ssr_radiances: FxHashMap<(u32, u32), wgpu::TextureView>,
    ssr_groups: FxHashMap<(u32, u32, u32), wgpu::BindGroup>,
    tone_buffer: Option<wgpu::Buffer>,
    tone_groups: FxHashMap<ToneGroupKey, wgpu::BindGroup>,
    accum_tone_groups: FxHashMap<AccumToneGroupKey, wgpu::BindGroup>,
    post_sources: FxHashMap<(u32, u32), wgpu::TextureView>,
    post_mids: FxHashMap<(u32, u32), wgpu::TextureView>,
    post_buffer: Option<wgpu::Buffer>,
    post_groups: FxHashMap<PostGroupKey, PostGroupEntry>,
    ray_state: rays::RayState,
    volume_state: volume::VolumeState,
    lens_state: lens::LensState,
    staging_belt: Option<wgpu::util::StagingBelt>,
    bypass_staging_belt: bool,
    staging_chunk_bytes: u64,
}

#[derive(Clone)]
struct Targets {
    radiance: wgpu::TextureView,
    multisampled: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    sampled_depth: wgpu::TextureView,
    copied_depth: Option<wgpu::TextureView>,
}

#[derive(Clone)]
struct TargetEntry {
    radiance: wgpu::TextureView,
    multisampled_transient: Option<wgpu::TextureView>,
    multisampled_retained: Option<wgpu::TextureView>,
    depth_transient: Option<wgpu::TextureView>,
    depth_retained: Option<wgpu::TextureView>,
    depth_stencil: Option<(wgpu::TextureView, wgpu::TextureView)>,
    depth_copy: Option<wgpu::TextureView>,
    sampled_with_stencil: bool,
}

#[derive(Clone)]
struct FocusLayers {
    resolved: wgpu::TextureView,
    multisampled: Option<wgpu::TextureView>,
}

impl FocusLayers {
    fn new(device: &wgpu::Device, (width, height, samples): (u32, u32, u32), label: &str) -> Self {
        let target = |sample_count: u32, usage: wgpu::TextureUsages| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: extent(width, height),
                    mip_level_count: 1,
                    sample_count,
                    dimension: wgpu::TextureDimension::D2,
                    format: RADIANCE,
                    usage: usage | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        Self {
            resolved: target(1, wgpu::TextureUsages::TEXTURE_BINDING),
            multisampled: (samples > 1).then(|| target(samples, wgpu::TextureUsages::TRANSIENT_ATTACHMENT)),
        }
    }
}

#[derive(Clone)]
struct TransmissionCache {
    size: (u32, u32),
    levels: Vec<wgpu::TextureView>,
    group: wgpu::BindGroup,
    mip_groups: Vec<wgpu::BindGroup>,
}

#[derive(Clone)]
struct ShadowMaps {
    layers: u32,
    size: u32,
    texture: wgpu::Texture,
    array: wgpu::TextureView,
    views: Vec<wgpu::TextureView>,
}

struct ReflectSlot {
    frame_buffer: wgpu::Buffer,
    tone_buffer: wgpu::Buffer,
    frame_group_shadowed:
        Option<(wgpu::TextureView, wgpu::TextureView, Option<wgpu::TextureView>, u64, wgpu::BindGroup)>,
    frame_group_unshadowed: Option<(Option<wgpu::TextureView>, u64, wgpu::BindGroup)>,
    tone_group: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    snapshot: Option<TransmissionCache>,
}

struct ContactSlot {
    side: u32,
    layer_buffer: wgpu::Buffer,
    blur_buffers: [wgpu::Buffer; 2],
    depth: wgpu::TextureView,
    across: wgpu::TextureView,
    along: wgpu::TextureView,
    layer_group: wgpu::BindGroup,
    blur_groups: [wgpu::BindGroup; 2],
    map_group: wgpu::BindGroup,
}

struct PreparedContact {
    draw: PreparedDraw,
    contact: Contact,
    casters: Vec<(usize, std::ops::Range<u32>)>,
}

struct PreparedReflector {
    draw: PreparedDraw,
    view_projection: Mat4,
    frame_bytes: [u8; FRAME_BYTES],
    frame_write_len: usize,
    tone_bytes: [u8; TONE_BYTES],
    mip_levels: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Shape {
    Smooth,
    Expanded { flat: bool },
}

struct Geometry {
    vertices: wgpu::Buffer,
    indices: Option<wgpu::Buffer>,
    count: u32,
    local_bounds: Option<[Vec3; 2]>,
    has_vertex_alpha: bool,
    has_vertex_color: bool,
}

enum DrawMesh {
    Static(Arc<Geometry>),
    Instanced { geometry: Arc<Geometry>, instances: std::ops::Range<u32> },
    World,
}

#[derive(Clone)]
struct DrawMaps {
    textures: [Option<(Arc<Texture>, wgpu::TextureView)>; 5],
    sampler_keys: [SamplerKey; 5],
    samplers: [wgpu::Sampler; 5],
    surface: Option<GpuSurface>,
}

type ShaderGroupKey = ([usize; MAX_SHADER_MAPS], [SamplerKey; MAX_SHADER_MAPS]);

#[derive(Clone)]
struct ShaderMapBindings {
    textures: [Option<(Arc<Texture>, wgpu::TextureView)>; MAX_SHADER_MAPS],
    sampler_keys: [SamplerKey; MAX_SHADER_MAPS],
    samplers: [wgpu::Sampler; MAX_SHADER_MAPS],
}

impl DrawMaps {
    fn has_any(&self) -> bool {
        self.surface.is_some() || self.textures.iter().any(Option::is_some)
    }
}

struct PreparedDraw {
    mesh: DrawMesh,
    range: std::ops::Range<u32>,
    maps: DrawMaps,
    shader_maps: Option<Box<ShaderMapBindings>>,
    pipeline: PipelineKind,
    pipeline_key: PipelineKey,
    stencil_ref: Option<u32>,
    render_order: i32,
    casts_shadow: bool,
    clipped: bool,
    draw_offset: u32,
    custom: Option<(usize, u32)>,
    camera_dist_sq: f32,
    world_bounds: Option<[Vec3; 2]>,
}

impl PreparedDraw {
    fn instances(&self) -> std::ops::Range<u32> {
        match &self.mesh {
            DrawMesh::Instanced { instances, .. } => instances.clone(),
            DrawMesh::Static(_) | DrawMesh::World => 0..1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum BloomSource {
    Frame { target: (u32, u32, u32), radiance_source: u8 },
    Accum((u32, u32)),
    BrightStorage,
}

#[derive(Clone, Copy)]
enum BloomStage {
    Bright,
    Halve,
    Blur,
    SmallBlur,
}

#[derive(Clone)]
struct BloomPass {
    stage: BloomStage,
    group: wgpu::BindGroup,
    target: wgpu::TextureView,
}

struct PreparedBloom {
    glow: GlowKey,
    bytes: [[u8; BLOOM_BYTES]; 3],
    down_bright_bytes: Option<[u8; DOWN_BRIGHT_BYTES]>,
}

struct PreparedPost {
    bytes: [u8; POST_BYTES],
    has_pre: bool,
}

struct PreparedFrame {
    view_projection: Mat4,
    draws: Vec<PreparedDraw>,
    world_floats: Vec<f32>,
    world_indices: Vec<u32>,
    instance_floats: Vec<f32>,
    draw_bytes: Vec<u8>,
    shader_bytes: Vec<u8>,
    frame_bytes: [u8; FRAME_BYTES],
    frame_write_len: usize,
    shadow: Option<ShadowSet>,
    env: Option<GpuEnv>,
    gobos: GpuSurface,
    ssao_bytes: Option<[u8; SSAO_BYTES]>,
    ssao_half: bool,
    ssr_bytes: Option<[u8; SSAO_BYTES]>,
    dof: Option<[u8; DOF_BYTES]>,
    dof_half: bool,
    rays: Option<([u8; TONE_BYTES], [u8; rays::RAYS_BYTES])>,
    volumes: Vec<[u8; volume::VOLUME_BYTES]>,
    bloom: Option<PreparedBloom>,
    refraction_levels: Option<u32>,
    soft: Option<SoftDepth>,
    reflectors: Vec<PreparedReflector>,
    contacts: Vec<PreparedContact>,
    tone_bytes: [u8; TONE_BYTES],
    post: Option<PreparedPost>,
    post_lut: Option<([u8; 32], Weak<Lut3D>, wgpu::TextureView)>,
    has_stencil: bool,
    pipelines: FxHashMap<PipelineKey, wgpu::RenderPipeline>,
    reflect_pipelines: FxHashMap<PipelineKey, wgpu::RenderPipeline>,
    focus_pipelines: FxHashMap<PipelineKey, wgpu::RenderPipeline>,
    custom_pipelines: Vec<wgpu::RenderPipeline>,
    custom_reflect_pipelines: Vec<Option<wgpu::RenderPipeline>>,
    custom_focus_pipelines: Vec<Option<wgpu::RenderPipeline>>,
    custom_shadow_pipelines: FxHashMap<(usize, bool), wgpu::RenderPipeline>,
    layered: bool,
}

#[derive(Clone, Copy)]
struct BoundBox {
    min: Vec3,
    max: Vec3,
    matrix: Mat4,
    caster: bool,
    displaced: bool,
}

struct ShadowSet {
    lights: Vec<ShadowLight>,
    layers: Vec<ShadowLayer>,
    size: u32,
    point_size: u32,
    dir_layers: u32,
    point_layers: u32,
    bytes: Vec<u8>,
}

struct ShadowLight {
    light: usize,
    first: usize,
    array_first: usize,
    size: f32,
    softness: f32,
    strength: f32,
    radius: f32,
}

struct ShadowLayer {
    view_projection: Mat4,
    size: u32,
    texel: f32,
    depth_bias: DepthBias,
    bounds: [f32; 4],
    is_point: bool,
    array_layer: u32,
}

struct WorldTriangle {
    corners: [u32; 3],
    key: f32,
    material: usize,
}

struct BufferSpan {
    buffer: wgpu::Buffer,
    offset: u64,
    size: u64,
}

impl BufferSpan {
    fn slice(&self) -> wgpu::BufferSlice<'_> {
        self.buffer.slice(self.offset..self.offset + self.size)
    }
}

struct WorldBuffers {
    vertices: BufferSpan,
    indices: BufferSpan,
}

struct WorldScene {
    floats: Vec<f32>,
    opaque: Vec<WorldTriangle>,
    transparent: Vec<WorldTriangle>,
    materials: Vec<(Material, Mat4)>,
    eye: Vec3,
    reflected: bool,
}

impl GpuRenderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self> {
        Self::open(device, queue, None)
    }

    pub fn with_submit_guard(device: &wgpu::Device, queue: &wgpu::Queue, guard: SubmitGuard) -> Result<Self> {
        Self::open(device, queue, Some(guard))
    }

    fn open(device: &wgpu::Device, queue: &wgpu::Queue, guard: Option<SubmitGuard>) -> Result<Self> {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let renderer = Self::build(device, queue, guard);
        match pollster::block_on(scope.pop()) {
            Some(error) => Err(Error::new(format!("Scene3D: the GPU refused the 3D pipeline: {error}"))),
            None => Ok(renderer),
        }
    }

    fn build(device: &wgpu::Device, queue: &wgpu::Queue, guard: Option<SubmitGuard>) -> Self {
        let adapter_info = device.adapter_info();
        let features = device.features();
        // why: DX12 root 32-bit constants shift CBV bindings to space1 and fault on WARP.
        let max_immediate_size =
            if adapter_info.backend != wgpu::Backend::Dx12 && features.contains(wgpu::Features::IMMEDIATES) {
                device.limits().max_immediate_size
            } else {
                0
            };
        let tone_immediates = max_immediate_size >= TONE_BYTES as u32;
        let ssao_immediates = max_immediate_size >= SSAO_BYTES as u32;
        let contact_immediates = max_immediate_size >= CONTACT_BLUR_BYTES as u32;
        let post_immediates = max_immediate_size >= POST_BYTES as u32;
        // why: MAPPABLE_PRIMARY_BUFFERS direct-bind is only fast on unified-memory Metal; discrete Vulkan/DX12 stay on staging.
        let direct_mappable_ring = adapter_info.backend == wgpu::Backend::Metal
            && adapter_info.device_type == wgpu::DeviceType::IntegratedGpu
            && features.contains(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS);
        // why: wgpu's encoder.map_buffer_on_submit triggers DX12/WARP heap corruption (0xc0000374/0xc0000005).
        let bypass_staging_belt = adapter_info.backend == wgpu::Backend::Dx12;
        let is_vulkan = adapter_info.backend == wgpu::Backend::Vulkan;
        let staging_chunk_bytes = if adapter_info.backend == wgpu::Backend::Vulkan
            && adapter_info.device_type == wgpu::DeviceType::DiscreteGpu
        {
            DISCRETE_VULKAN_STAGING_CHUNK_BYTES.min(device.limits().max_buffer_size)
        } else {
            STAGING_CHUNK_BYTES
        };
        let pipeline_cache_path = (adapter_info.backend == wgpu::Backend::Vulkan
            && features.contains(wgpu::Features::PIPELINE_CACHE))
        .then(|| pipeline_cache_dir().map(|dir| dir.join(pipeline_cache_filename(&adapter_info))))
        .flatten();
        let initial_cache_bytes = pipeline_cache_path.as_deref().and_then(load_pipeline_cache_bytes);
        let initial_cache_digest =
            initial_cache_bytes.as_deref().map_or([0u8; 32], |bytes| *blake3::hash(bytes).as_bytes());
        // why: wgpu::PipelineCache is only backed on Vulkan; other backends ignore or reject it.
        let pipeline_cache = (adapter_info.backend == wgpu::Backend::Vulkan
            && features.contains(wgpu::Features::PIPELINE_CACHE))
        .then(|| {
            // SAFETY: persisted bytes were written by PipelineCache::get_data for this adapter key and verified by blake3 digest, with fallback enabled.
            unsafe {
                device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
                    label: Some("supermotion-3d pipeline cache"),
                    data: initial_cache_bytes.as_deref(),
                    fallback: true,
                })
            }
        });
        let entry = |binding: u32, visibility: wgpu::ShaderStages, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let uniform = |dynamic: bool| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        };
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let filtered = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let filtering_sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d frame"),
            entries: &[
                entry(0, both, uniform(false)),
                entry(
                    1,
                    fragment,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                ),
                entry(2, fragment, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison)),
                entry(3, fragment, filtered),
                entry(4, fragment, filtering_sampler),
                entry(
                    5,
                    fragment,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                ),
                entry(6, fragment, uniform(false)),
                entry(
                    7,
                    fragment,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                ),
            ],
        });
        let shadow_frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d shadow frame"),
            entries: &[entry(0, wgpu::ShaderStages::VERTEX, uniform(true))],
        });
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d draw"),
            entries: &[
                entry(0, both, uniform(true)),
                entry(1, fragment, filtered),
                entry(2, fragment, filtering_sampler),
                entry(3, fragment, filtered),
                entry(4, fragment, filtering_sampler),
                entry(5, fragment, filtered),
                entry(6, fragment, filtering_sampler),
                entry(7, fragment, filtered),
                entry(8, fragment, filtering_sampler),
                entry(9, fragment, filtered),
                entry(10, fragment, filtering_sampler),
                entry(
                    11,
                    fragment,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                ),
                entry(12, fragment, uniform(false)),
            ],
        });
        let tone_layout = if tone_immediates {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("supermotion-3d tone"),
                entries: &[
                    entry(1, fragment, filtered),
                    entry(2, fragment, filtered),
                    entry(3, fragment, filtering_sampler),
                ],
            })
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("supermotion-3d tone"),
                entries: &[
                    entry(0, fragment, uniform(false)),
                    entry(1, fragment, filtered),
                    entry(2, fragment, filtered),
                    entry(3, fragment, filtering_sampler),
                ],
            })
        };
        let tone_env_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d tone environment"),
            entries: &[entry(0, fragment, filtered), entry(1, fragment, filtering_sampler)],
        });
        let bloom_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d bloom"),
            entries: &[
                entry(0, fragment, uniform(false)),
                entry(1, fragment, filtered),
                entry(2, fragment, filtering_sampler),
            ],
        });
        let depth_1x = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let depth_ms = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: true,
        };
        let ssao_depth_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d ssao depth"),
            entries: &[entry(3, fragment, depth_ms)],
        });
        let ssao_occ_layout = if ssao_immediates {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("supermotion-3d ssao occ"),
                entries: &[entry(1, fragment, depth_1x)],
            })
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("supermotion-3d ssao occ"),
                entries: &[entry(0, fragment, uniform(false)), entry(1, fragment, depth_1x)],
            })
        };
        let ssao_blur_layout = if ssao_immediates {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("supermotion-3d ssao blur"),
                entries: &[entry(1, fragment, depth_1x), entry(2, fragment, filtered)],
            })
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("supermotion-3d ssao blur"),
                entries: &[
                    entry(0, fragment, uniform(false)),
                    entry(1, fragment, depth_1x),
                    entry(2, fragment, filtered),
                ],
            })
        };
        let dof_single_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d dof"),
            entries: &[
                entry(0, fragment, uniform(false)),
                entry(1, fragment, filtered),
                entry(2, fragment, filtering_sampler),
                entry(3, fragment, depth_1x),
                entry(4, fragment, filtered),
            ],
        });
        let dof_layered_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d dof layered"),
            entries: &[
                entry(0, fragment, uniform(false)),
                entry(1, fragment, filtered),
                entry(2, fragment, filtering_sampler),
                entry(
                    5,
                    fragment,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
            ],
        });
        let dof_upsample_single_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d dof upsample"),
            entries: &[
                entry(0, fragment, uniform(false)),
                entry(1, fragment, filtered),
                entry(2, fragment, filtering_sampler),
                entry(3, fragment, depth_1x),
                entry(6, fragment, filtered),
            ],
        });
        let dof_upsample_layered_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d dof upsample layered"),
            entries: &[
                entry(0, fragment, uniform(false)),
                entry(1, fragment, filtered),
                entry(2, fragment, filtering_sampler),
                entry(
                    5,
                    fragment,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(6, fragment, filtered),
            ],
        });
        let contact_layouts = [(1, depth_1x), (2, filtered)].map(|(binding, source)| {
            if contact_immediates {
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("supermotion-3d contact blur"),
                    entries: &[entry(binding, fragment, source)],
                })
            } else {
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("supermotion-3d contact blur"),
                    entries: &[entry(0, fragment, uniform(false)), entry(binding, fragment, source)],
                })
            }
        });
        let post_layout = if post_immediates {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("supermotion-3d post"),
                entries: &[
                    entry(1, fragment, filtered),
                    entry(2, fragment, filtering_sampler),
                    entry(
                        3,
                        fragment,
                        wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D3,
                            multisampled: false,
                        },
                    ),
                ],
            })
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("supermotion-3d post"),
                entries: &[
                    entry(0, fragment, uniform(false)),
                    entry(1, fragment, filtered),
                    entry(2, fragment, filtering_sampler),
                    entry(
                        3,
                        fragment,
                        wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D3,
                            multisampled: false,
                        },
                    ),
                ],
            })
        };
        let transmission_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d transmission"),
            entries: &[entry(0, fragment, filtered), entry(1, fragment, filtering_sampler)],
        });
        let shader_params_entries: Vec<wgpu::BindGroupLayoutEntry> = std::iter::once(entry(0, both, uniform(true)))
            .chain((0..MAX_SHADER_MAPS).flat_map(|i| {
                [entry(1 + (i as u32) * 2, fragment, filtered), entry(2 + (i as u32) * 2, fragment, filtering_sampler)]
            }))
            .collect();
        let shader_params_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d custom shader"),
            entries: &shader_params_entries,
        });
        let mip_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d transmission mip"),
            entries: &[entry(0, fragment, filtered)],
        });
        let glow_format = if device.features().contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE) {
            wgpu::TextureFormat::Rg11b10Ufloat
        } else {
            GLOW
        };
        let scene_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d scene"),
            source: wgpu::ShaderSource::Wgsl(filtered_wgsl(include_str!("scene.wgsl"), adapter_info.device_type)),
        });
        let shadow_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d shadow"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("shadow.wgsl"))),
        });
        let tone_source = if tone_immediates {
            Cow::Owned(immediate_wgsl(
                include_str!("tone.wgsl"),
                "@group(0) @binding(0) var<uniform> tone: Tone;",
                "var<immediate> tone: Tone;",
            ))
        } else {
            Cow::Borrowed(include_str!("tone.wgsl"))
        };
        let tone_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d tone"),
            source: wgpu::ShaderSource::Wgsl(tone_source),
        });
        let layout = |groups: &[&wgpu::BindGroupLayout]| {
            let groups: Vec<Option<&wgpu::BindGroupLayout>> = groups.iter().copied().map(Some).collect();
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("supermotion-3d"),
                bind_group_layouts: &groups,
                immediate_size: 0,
            })
        };
        let scene_layout = layout(&[&frame_layout, &draw_layout]);
        let custom_pipeline_layout = layout(&[&frame_layout, &draw_layout, &shader_params_layout]);
        let refraction_layout = layout(&[&frame_layout, &draw_layout, &transmission_layout]);
        let soft_layouts = [(3, false), (2, true)].map(|(binding, multisampled)| {
            let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("supermotion-3d soft depth"),
                entries: &[entry(
                    binding,
                    fragment,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled,
                    },
                )],
            });
            let pipeline = layout(&[&frame_layout, &draw_layout, &group]);
            (group, pipeline)
        });
        let shadow_layout = layout(&[&shadow_frame_layout, &draw_layout]);
        let custom_shadow_layout = layout(&[&shadow_frame_layout, &draw_layout, &shader_params_layout]);
        let tone_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d"),
            bind_group_layouts: &[Some(&tone_layout), Some(&tone_env_layout)],
            immediate_size: if tone_immediates { TONE_BYTES as u32 } else { 0 },
        });
        let fullscreen = |module: &wgpu::ShaderModule, entry_point: &str, pipeline_layout, format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("supermotion-3d fullscreen"),
                layout: Some(pipeline_layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(entry_point),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: pipeline_cache.as_ref(),
            })
        };
        let build_tone = || {
            let backdrop_pipeline = fullscreen(&tone_module, "fs_backdrop", &tone_pipeline_layout, RADIANCE);
            let accum_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("supermotion-3d accum"),
                layout: Some(&tone_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &tone_module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &tone_module,
                    entry_point: Some("fs_accum"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: RADIANCE,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: pipeline_cache.as_ref(),
            });
            let tone_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("supermotion-3d tone"),
                layout: Some(&tone_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &tone_module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &tone_module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: OUTPUT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: pipeline_cache.as_ref(),
            });
            (backdrop_pipeline, accum_pipeline, tone_pipeline)
        };
        let build_shadow = || {
            let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("supermotion-3d shadow"),
                layout: Some(&shadow_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_module,
                    entry_point: Some("vs_shadow"),
                    compilation_options: Default::default(),
                    buffers: &[Some(shadow_vertex_layout())],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(true, true)),
                multisample: wgpu::MultisampleState::default(),
                fragment: None,
                multiview_mask: None,
                cache: pipeline_cache.as_ref(),
            });
            let shadow_instanced_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("supermotion-3d shadow instanced"),
                layout: Some(&shadow_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_module,
                    entry_point: Some("vs_shadow_instanced"),
                    compilation_options: Default::default(),
                    buffers: &[Some(shadow_vertex_layout()), Some(instance_vertex_layout())],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(true, true)),
                multisample: wgpu::MultisampleState::default(),
                fragment: None,
                multiview_mask: None,
                cache: pipeline_cache.as_ref(),
            });
            let shadow_clip_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("supermotion-3d shadow clip"),
                layout: Some(&shadow_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_module,
                    entry_point: Some("vs_shadow_clip"),
                    compilation_options: Default::default(),
                    buffers: &[Some(shadow_vertex_layout())],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(true, true)),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shadow_module,
                    entry_point: Some("fs_shadow_clip"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: pipeline_cache.as_ref(),
            });
            let shadow_clip_instanced_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("supermotion-3d shadow clip instanced"),
                layout: Some(&shadow_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_module,
                    entry_point: Some("vs_shadow_clip_instanced"),
                    compilation_options: Default::default(),
                    buffers: &[Some(shadow_vertex_layout()), Some(instance_vertex_layout())],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(true, true)),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shadow_module,
                    entry_point: Some("fs_shadow_clip"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: pipeline_cache.as_ref(),
            });
            (shadow_pipeline, shadow_instanced_pipeline, shadow_clip_pipeline, shadow_clip_instanced_pipeline)
        };
        // why: concurrent DX12 FXC pipeline compilation triggers heap corruption (0xc0000374) on Windows.
        let (
            (shadow_pipeline, shadow_instanced_pipeline, shadow_clip_pipeline, shadow_clip_instanced_pipeline),
            (backdrop_pipeline, accum_pipeline, tone_pipeline),
        ) = if adapter_info.backend == wgpu::Backend::Dx12 {
            (build_shadow(), build_tone())
        } else {
            std::thread::scope(|scope| {
                let tone_handle = scope.spawn(build_tone);
                let shadows = build_shadow();
                let tone = tone_handle.join().expect("tone pipeline thread");
                (shadows, tone)
            })
        };
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("supermotion-3d shadow"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("supermotion-3d linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let transmission_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("supermotion-3d transmission"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let env_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("supermotion-3d environment"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let white = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("supermotion-3d white"),
                size: extent(1, 1),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[255; 4],
        );
        let flat_normal = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("supermotion-3d flat normal"),
                size: extent(1, 1),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[128, 128, 255, 255],
        );
        let no_glow = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("supermotion-3d no glow"),
                size: extent(1, 1),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: GLOW,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[0; 8],
        );
        let no_lut = device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("supermotion-3d no lut"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D3,
                    format: wgpu::TextureFormat::Rgba32Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[0u8; 16],
            )
            .create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D3),
                ..Default::default()
            });
        let env_dummy = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("supermotion-3d no environment"),
                size: extent(1, 1),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let env_dummy_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d tone environment"),
            layout: &tone_env_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&env_dummy) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&env_sampler) },
            ],
        });
        let renderer = Self {
            device: device.clone(),
            queue: SubmitQueue { queue: queue.clone(), guard },
            frame_layout,
            shadow_frame_layout,
            draw_layout,
            tone_layout,
            tone_env_layout,
            bloom_layout,
            ssao_depth_layout,
            ssao_occ_layout,
            ssao_blur_layout,
            dof_single_layout,
            dof_layered_layout,
            dof_upsample_single_layout,
            dof_upsample_layered_layout,
            post_layout,
            transmission_layout,
            refraction_layout,
            soft_layouts,
            mip_layout,
            mip_pipeline: OnceLock::new(),
            backdrop_pipeline,
            accum_pipeline,
            down_bright: OnceLock::new(),
            deform_pipelines: OnceLock::new(),
            glow_format,
            bloom_pipelines: OnceLock::new(),
            ssao_pipelines: OnceLock::new(),
            dof_pipelines: OnceLock::new(),
            ray_passes: OnceLock::new(),
            lens_pass: OnceLock::new(),
            volume_pass: OnceLock::new(),
            path_tracer: OnceLock::new(),
            post_pipeline: OnceLock::new(),
            shadow_pipeline,
            shadow_instanced_pipeline,
            shadow_clip_pipeline,
            shadow_clip_instanced_pipeline,
            scene_module,
            scene_layout,
            shader_params_layout,
            custom_pipeline_layout,
            custom_shadow_layout,
            shadow_module,
            shader_compile: Mutex::new(()),
            tone_pipeline,
            shadow_sampler,
            linear_sampler,
            env_sampler,
            contact_layouts,
            contact_pipelines: OnceLock::new(),
            transmission_sampler,
            white: white.create_view(&Default::default()),
            flat_normal: flat_normal.create_view(&Default::default()),
            no_surface: upload_surface::<MATERIAL_SURFACE_COUNT>(device, queue, &std::array::from_fn(|_| None), 0),
            no_gobos: upload_surface::<{ SurfaceMap::COUNT }>(device, queue, &std::array::from_fn(|_| None), 0),
            unshadowed: shadow_array(device, "supermotion-3d unshadowed", 1, 1).1,
            no_glow: no_glow.create_view(&Default::default()),
            no_lut,
            env_dummy,
            env_dummy_group,
            cache: RwLock::new(Cache::default()),
            encoding: Mutex::new(()),
            lanes: Mutex::new(VecDeque::new()),
            outputs: Mutex::new(Vec::new()),
            readbacks: Mutex::new(Vec::new()),
            direct_mappable_ring,
            bypass_staging_belt,
            is_vulkan,
            staging_chunk_bytes,
            pipeline_cache,
            pipeline_cache_path,
            pipeline_cache_digest: Mutex::new(initial_cache_digest),
            unsaved_pipelines: AtomicBool::new(false),
            max_immediate_size,
            peak_vram_bytes: AtomicU64::new(0),
            tracked_vram_bytes: AtomicU64::new(0),
            last_path_fallback: Mutex::new(None),
            shadow_stride: SHADOW_LAYER_BYTES
                .next_multiple_of(u64::from(device.limits().min_uniform_buffer_offset_alignment)),
        };
        renderer.save_pipeline_cache();
        renderer
    }

    fn save_pipeline_cache(&self) {
        let (Some(cache), Some(path)) = (&self.pipeline_cache, &self.pipeline_cache_path) else {
            return;
        };
        let Some(data) = cache.get_data() else {
            return;
        };
        if data.is_empty() {
            return;
        }
        let digest = *blake3::hash(&data).as_bytes();
        let mut saved = self.pipeline_cache_digest.lock().unwrap_or_else(PoisonError::into_inner);
        if *saved == digest {
            return;
        }
        if write_pipeline_cache_bytes(path, &data) {
            *saved = digest;
        }
    }

    fn fullscreen_pipeline(
        &self,
        module: &wgpu::ShaderModule,
        entry_point: &str,
        pipeline_layout: &wgpu::PipelineLayout,
        format: wgpu::TextureFormat,
    ) -> wgpu::RenderPipeline {
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("supermotion-3d fullscreen"),
            layout: Some(pipeline_layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: self.pipeline_cache.as_ref(),
        })
    }

    fn supports_immediates(&self, bytes: usize) -> bool {
        self.max_immediate_size >= bytes as u32
    }

    fn pipeline_layout(&self, groups: &[&wgpu::BindGroupLayout]) -> wgpu::PipelineLayout {
        self.immediate_pipeline_layout(groups, 0)
    }

    fn immediate_pipeline_layout(
        &self,
        groups: &[&wgpu::BindGroupLayout],
        immediate_size: u32,
    ) -> wgpu::PipelineLayout {
        let groups: Vec<Option<&wgpu::BindGroupLayout>> = groups.iter().copied().map(Some).collect();
        self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d"),
            bind_group_layouts: &groups,
            immediate_size,
        })
    }

    fn down_bright(&self) -> Option<&(wgpu::BindGroupLayout, wgpu::ComputePipeline)> {
        self.down_bright
            .get_or_init(|| {
                (self.device.limits().max_storage_textures_per_shader_stage >= 2).then(|| {
                    let compute = wgpu::ShaderStages::COMPUTE;
                    let entry =
                        |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: compute, ty, count: None };
                    let storage_rgba16 = wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: RADIANCE,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    };
                    let use_imm = self.supports_immediates(DOWN_BRIGHT_BYTES);
                    let mut entries = vec![
                        entry(
                            1,
                            wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                        ),
                        entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                        entry(3, storage_rgba16),
                        entry(4, storage_rgba16),
                    ];
                    if !use_imm {
                        entries.insert(
                            0,
                            entry(
                                0,
                                wgpu::BindingType::Buffer {
                                    ty: wgpu::BufferBindingType::Uniform,
                                    has_dynamic_offset: false,
                                    min_binding_size: None,
                                },
                            ),
                        );
                    }
                    let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                        label: Some("supermotion-3d down bright"),
                        entries: &entries,
                    });
                    let source = if use_imm {
                        Cow::Owned(immediate_wgsl(
                            include_str!("down_bright.wgsl"),
                            "@group(0) @binding(0) var<uniform> params: DownBright;",
                            "var<immediate> params: DownBright;",
                        ))
                    } else {
                        Cow::Borrowed(include_str!("down_bright.wgsl"))
                    };
                    let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("supermotion-3d down bright"),
                        source: wgpu::ShaderSource::Wgsl(source),
                    });
                    let pipeline_layout =
                        self.immediate_pipeline_layout(&[&layout], if use_imm { DOWN_BRIGHT_BYTES as u32 } else { 0 });
                    let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                        label: Some("supermotion-3d down bright"),
                        layout: Some(&pipeline_layout),
                        module: &module,
                        entry_point: Some("cs_down_bright"),
                        compilation_options: Default::default(),
                        cache: self.pipeline_cache.as_ref(),
                    });
                    self.save_pipeline_cache();
                    (layout, pipeline)
                })
            })
            .as_ref()
    }

    fn deform_pipelines(&self) -> Option<&DeformPipelines> {
        self.deform_pipelines
            .get_or_init(|| {
                compute_deform_supports(&self.device).then(|| {
                    let pipelines = DeformPipelines::new(&self.device, self.pipeline_cache.as_ref());
                    self.save_pipeline_cache();
                    pipelines
                })
            })
            .as_ref()
    }

    fn bloom_pipeline(&self, stage: BloomStage) -> &wgpu::RenderPipeline {
        let [bright, halve, blur, small_blur] = self.bloom_pipelines();
        match stage {
            BloomStage::Bright => bright,
            BloomStage::Halve => halve,
            BloomStage::Blur => blur,
            BloomStage::SmallBlur => small_blur,
        }
    }

    fn bloom_pipelines(&self) -> &[wgpu::RenderPipeline; 4] {
        self.bloom_pipelines.get_or_init(|| {
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("supermotion-3d bloom"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("bloom.wgsl"))),
            });
            let pipeline_layout = self.pipeline_layout(&[&self.bloom_layout]);
            let pipelines = [
                self.fullscreen_pipeline(&module, "fs_bright", &pipeline_layout, self.glow_format),
                self.fullscreen_pipeline(&module, "fs_halve", &pipeline_layout, RADIANCE),
                self.fullscreen_pipeline(&module, "fs_blur", &pipeline_layout, self.glow_format),
                self.fullscreen_pipeline(&module, "fs_blur", &pipeline_layout, RADIANCE),
            ];
            self.save_pipeline_cache();
            pipelines
        })
    }

    fn ssao_pipelines(&self) -> &[wgpu::RenderPipeline; 4] {
        self.ssao_pipelines.get_or_init(|| {
            let use_imm = self.supports_immediates(SSAO_BYTES);
            // why: Naga in wgpu 30 rejects enable subgroups even when the adapter exposes Features::SUBGROUP.
            let source = ssao_wgsl(use_imm, false);
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("supermotion-3d ssao"),
                source: wgpu::ShaderSource::Wgsl(source),
            });
            let imm_size = if use_imm { SSAO_BYTES as u32 } else { 0 };
            let depth_layout = self.pipeline_layout(&[&self.ssao_depth_layout]);
            let occ_layout = self.immediate_pipeline_layout(&[&self.ssao_occ_layout], imm_size);
            let blur_layout = self.immediate_pipeline_layout(&[&self.ssao_blur_layout], imm_size);
            let depth_pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("supermotion-3d ssao depth"),
                layout: Some(&depth_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_depth_resolve"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: self.pipeline_cache.as_ref(),
            });
            let occ_pipeline = self.fullscreen_pipeline(&module, "fs_ssao", &occ_layout, wgpu::TextureFormat::R8Unorm);
            let blur_pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("supermotion-3d ssao blur"),
                layout: Some(&blur_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_ssao_blur"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: RADIANCE,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::Zero,
                                dst_factor: wgpu::BlendFactor::Src,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::Zero,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                        }),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview_mask: None,
                cache: self.pipeline_cache.as_ref(),
            });
            let ssr_pipeline = self.fullscreen_pipeline(&module, "fs_ssr", &blur_layout, RADIANCE);
            self.save_pipeline_cache();
            [depth_pipeline, occ_pipeline, blur_pipeline, ssr_pipeline]
        })
    }

    fn dof_pipelines(&self) -> &[wgpu::RenderPipeline; 7] {
        self.dof_pipelines.get_or_init(|| {
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("supermotion-3d dof"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("dof.wgsl"))),
            });
            let single_layout = self.pipeline_layout(&[&self.dof_single_layout]);
            let layered_layout = self.pipeline_layout(&[&self.dof_layered_layout]);
            let upsample_single_layout = self.pipeline_layout(&[&self.dof_upsample_single_layout]);
            let upsample_layered_layout = self.pipeline_layout(&[&self.dof_upsample_layered_layout]);
            let pipelines = [
                self.fullscreen_pipeline(&module, "fs_single", &single_layout, RADIANCE),
                self.fullscreen_pipeline(&module, "fs_focus_map", &single_layout, wgpu::TextureFormat::Rg16Float),
                self.fullscreen_pipeline(&module, "fs_single_layered", &layered_layout, RADIANCE),
                self.fullscreen_pipeline(&module, "fs_single_coarse", &single_layout, RADIANCE),
                self.fullscreen_pipeline(&module, "fs_single_layered_coarse", &layered_layout, RADIANCE),
                self.fullscreen_pipeline(&module, "fs_upsample_single", &upsample_single_layout, RADIANCE),
                self.fullscreen_pipeline(&module, "fs_upsample_layered", &upsample_layered_layout, RADIANCE),
            ];
            self.save_pipeline_cache();
            pipelines
        })
    }

    fn contact_pipelines(&self) -> &[wgpu::RenderPipeline; 2] {
        self.contact_pipelines.get_or_init(|| {
            let use_imm = self.supports_immediates(CONTACT_BLUR_BYTES as usize);
            let source = if use_imm {
                Cow::Owned(immediate_wgsl(
                    include_str!("contact.wgsl"),
                    "@group(0) @binding(0) var<uniform> blur: Blur;",
                    "var<immediate> blur: Blur;",
                ))
            } else {
                Cow::Borrowed(include_str!("contact.wgsl"))
            };
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("supermotion-3d contact"),
                source: wgpu::ShaderSource::Wgsl(source),
            });
            let imm_size = if use_imm { CONTACT_BLUR_BYTES as u32 } else { 0 };
            let [across_layout, along_layout] =
                [0, 1].map(|index| self.immediate_pipeline_layout(&[&self.contact_layouts[index]], imm_size));
            let pipelines = [
                self.fullscreen_pipeline(&module, "fs_across", &across_layout, CONTACT),
                self.fullscreen_pipeline(&module, "fs_along", &along_layout, CONTACT),
            ];
            self.save_pipeline_cache();
            pipelines
        })
    }

    fn post_pipeline(&self) -> &[wgpu::RenderPipeline; 2] {
        self.post_pipeline.get_or_init(|| {
            let use_imm = self.supports_immediates(POST_BYTES);
            let source = if use_imm {
                Cow::Owned(immediate_wgsl(
                    include_str!("post.wgsl"),
                    "@group(0) @binding(0) var<uniform> post: PostParams;",
                    "var<immediate> post: PostParams;",
                ))
            } else {
                Cow::Borrowed(include_str!("post.wgsl"))
            };
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("supermotion-3d post"),
                source: wgpu::ShaderSource::Wgsl(source),
            });
            let pipeline_layout =
                self.immediate_pipeline_layout(&[&self.post_layout], if use_imm { POST_BYTES as u32 } else { 0 });
            let pre = self.fullscreen_pipeline(&module, "fs_pre", &pipeline_layout, OUTPUT);
            let main = self.fullscreen_pipeline(&module, "fs_main", &pipeline_layout, OUTPUT);
            self.save_pipeline_cache();
            [pre, main]
        })
    }

    fn mip_pipeline(&self) -> &wgpu::RenderPipeline {
        self.mip_pipeline.get_or_init(|| {
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("supermotion-3d transmission mip"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("refraction.wgsl"))),
            });
            let pipeline_layout = self.pipeline_layout(&[&self.mip_layout]);
            let pipeline = self.fullscreen_pipeline(&module, "fs_mip", &pipeline_layout, RADIANCE);
            self.save_pipeline_cache();
            pipeline
        })
    }

    fn ray_passes(&self) -> &rays::RayPasses {
        self.ray_passes.get_or_init(|| {
            let passes = rays::RayPasses::new(
                &self.device,
                &self.tone_env_layout,
                self.max_immediate_size,
                self.pipeline_cache.as_ref(),
            );
            self.save_pipeline_cache();
            passes
        })
    }

    fn lens_pass(&self) -> &lens::LensPass {
        self.lens_pass.get_or_init(|| {
            let pass = lens::LensPass::new(&self.device, self.max_immediate_size, self.pipeline_cache.as_ref());
            self.save_pipeline_cache();
            pass
        })
    }

    fn volume_pass(&self) -> &volume::VolumePass {
        self.volume_pass.get_or_init(|| {
            let pass = volume::VolumePass::new(&self.device, self.pipeline_cache.as_ref());
            self.save_pipeline_cache();
            pass
        })
    }

    fn path_tracer(&self) -> std::result::Result<&path::GpuPathTracer, PathFallbackReason> {
        if let Some(reason) = path::device_refusal(self.device.adapter_info().backend, &self.device.limits()) {
            return Err(reason);
        }
        Ok(self.path_tracer.get_or_init(|| {
            let tracer = path::GpuPathTracer::new(&self.device, self.pipeline_cache.as_ref());
            self.save_pipeline_cache();
            tracer
        }))
    }

    fn record_tracked_vram(&self, bytes: u64) {
        let total = self.tracked_vram_bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.peak_vram_bytes.fetch_max(total, Ordering::Relaxed);
    }

    fn sample_vram_bytes(&self) -> u64 {
        let reported = self.device.generate_allocator_report().map_or(0, |report| report.total_allocated_bytes);
        let current = reported.max(self.tracked_vram_bytes.load(Ordering::Relaxed));
        self.peak_vram_bytes.fetch_max(current, Ordering::Relaxed);
        self.peak_vram_bytes.load(Ordering::Relaxed)
    }

    pub fn peak_vram_bytes(&self) -> u64 {
        self.sample_vram_bytes()
    }

    pub fn reset_peak_vram_bytes(&self) {
        let reported = self.device.generate_allocator_report().map_or(0, |report| report.total_allocated_bytes);
        let current = reported.max(self.tracked_vram_bytes.load(Ordering::Relaxed));
        self.peak_vram_bytes.store(current, Ordering::Relaxed);
    }

    pub fn take_path_fallback(&self) -> Option<PathFallbackReason> {
        self.last_path_fallback.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    fn note_path_fallback(&self, reason: PathFallbackReason) -> Result<()> {
        if strict_gpu_enabled() && !matches!(reason, PathFallbackReason::RayQueryFallback) {
            return Err(Error::new(format!("Scene3D: GPU path tracing unavailable ({reason})")));
        }
        *self.last_path_fallback.lock().unwrap_or_else(PoisonError::into_inner) = Some(reason);
        Ok(())
    }

    pub fn read_image(&self, image: &GpuImage) -> Result<Image> {
        self.finish_read(self.submit_read(image))
    }

    pub fn submit_read(&self, image: &GpuImage) -> PendingRead {
        let (width, height) = (image.width, image.height);
        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let needed = u64::from(stride) * u64::from(height);
        let (buffer, size) = self.take_readback(needed);
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_texture_to_buffer(
            image.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(height),
                },
            },
            extent(width, height),
        );
        let submission = self.queue.submit([encoder.finish()]);
        let (sender, receiver) = mpsc::channel();
        buffer.slice(..needed).map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        PendingRead { width, height, stride, needed, buffer, size, submission, receiver }
    }

    pub fn finish_read(&self, read: PendingRead) -> Result<Image> {
        let PendingRead { width, height, stride, needed, buffer, size, submission, receiver } = read;
        self.device
            .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
            .map_err(|error| Error::new(format!("Scene3D: waiting for the GPU image: {error}")))?;
        receiver
            .recv()
            .map_err(|_| Error::new("Scene3D: the GPU image was never mapped"))?
            .map_err(|error| Error::new(format!("Scene3D: mapping the GPU image: {error}")))?;
        let data = buffer
            .slice(..needed)
            .get_mapped_range()
            .map_err(|error| Error::new(format!("Scene3D: reading the GPU image: {error}")))?;
        let row = width as usize * 4;
        let mut rgba = Vec::with_capacity(row * height as usize);
        for y in 0..height as usize {
            rgba.extend_from_slice(&data[y * stride as usize..y * stride as usize + row]);
        }
        drop(data);
        buffer.unmap();
        self.return_readback(buffer, size);
        Ok(Image { width, height, rgba })
    }

    fn take_readback(&self, needed: u64) -> (wgpu::Buffer, u64) {
        let mut pool = self.readbacks.lock().unwrap_or_else(PoisonError::into_inner);
        let mut best: Option<(usize, u64)> = None;
        for (index, (_, size)) in pool.iter().enumerate() {
            if *size >= needed && best.is_none_or(|(_, best_size)| *size < best_size) {
                best = Some((index, *size));
            }
        }
        if let Some((index, _)) = best {
            return pool.swap_remove(index);
        }
        drop(pool);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("supermotion-3d readback"),
            size: needed,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        self.record_tracked_vram(needed);
        (buffer, needed)
    }

    fn return_readback(&self, buffer: wgpu::Buffer, size: u64) {
        let mut pool = self.readbacks.lock().unwrap_or_else(PoisonError::into_inner);
        if pool.len() < MAX_POOLED_READBACKS {
            pool.push((buffer, size));
        }
    }

    pub fn custom_pipeline_stats(&self) -> (usize, usize) {
        let cache = self.cache_read();
        (cache.custom_pipelines.len(), cache.custom_pipeline_compiles)
    }

    fn upload(&self, image: &Image) -> GpuImage {
        let (texture, _) = self.output(image.width, image.height);
        let layout =
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(image.width * 4), rows_per_image: None };
        self.queue.write_texture(texture.as_image_copy(), &image.rgba, layout, extent(image.width, image.height));
        self.queue.submit([]);
        GpuImage { texture, width: image.width, height: image.height }
    }

    pub fn encode_and_submit(&self, scene: &Scene, width: u32, height: u32) -> Result<GpuImage> {
        if scene.camera.equirect {
            let joined = equirect::render(scene, width, height, |face, side| {
                self.read_image(&self.encode_and_submit(face, side, side)?)
            })?;
            return Ok(self.upload(&joined));
        }
        if let Some(settings) = scene.traced_path() {
            if scene.lens.is_none() {
                match self.try_encode_path_gpu(scene, settings, (width, height))? {
                    Ok(image) => {
                        self.sample_vram_bytes();
                        return Ok(image);
                    }
                    Err(reason) => {
                        self.note_path_fallback(reason)?;
                    }
                }
            } else {
                self.note_path_fallback(PathFallbackReason::Lens)?;
            }
            let image =
                render_path_with(scene, (width, height), 0, &mut |world, materials, scene, lens, size, settings| {
                    if !path::can_trace(scene, materials, settings)
                        || !path::frame_fits_settings(&self.device, size, settings.denoise)
                    {
                        return Ok(None);
                    }
                    let Ok(tracer) = self.path_tracer() else {
                        return Ok(None);
                    };
                    let inputs = path::PathTraceInputs { world, materials, scene, lens, size, settings };
                    // why: an encode reuses the tracer's pooled buffers until its own submit, so a trace must not write them in between.
                    let _encoding = self.encoding.lock().unwrap_or_else(PoisonError::into_inner);
                    tracer.render(&self.device, &self.queue, &inputs).map(Some)
                })?;
            return Ok(self.upload(&image));
        }
        if let Some(bend) = scene.lens {
            return self.encode_and_submit_bent(&[scene], bend, (width, height));
        }
        let data = data_scene(scene, height, true)?;
        let scene = data.as_ref().unwrap_or(scene);
        let (samples, factor) = self.scene_sample_config(scene, width, height)?;
        let prepared = self.prepare(scene, (width, height), samples, factor)?;
        let output = self.output(width, height);
        // why: two encodes at once gave one scene a 1-LSB different pixel at startup (bench three3d at --concurrency 4).
        let encoding = self.encoding.lock().unwrap_or_else(PoisonError::into_inner);
        let mut lane = self.lanes.lock().unwrap_or_else(PoisonError::into_inner).pop_back().unwrap_or_default();
        lane.forget_gone_textures();
        lane.bypass_staging_belt = self.bypass_staging_belt;
        lane.staging_chunk_bytes = self.staging_chunk_bytes;
        let (image, commands) = self.encode_prepared(&prepared, output, (width, height), samples, factor, &mut lane);
        self.queue.submit([commands]);
        let mut lanes = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
        if lanes.len() < MAX_LANES {
            lanes.push_back(lane);
        }
        drop(lanes);
        drop(encoding);
        self.sample_vram_bytes();
        Ok(image)
    }

    pub fn encode_and_submit_outputs(&self, scenes: &[&Scene], width: u32, height: u32) -> Result<Vec<GpuImage>> {
        let Some(&center) = scenes.get(scenes.len() / 2) else {
            return Err(no_scenes());
        };
        let wanted = side_outputs(center)?;
        let image = self.encode_and_submit_scenes(scenes, width, height)?;
        let sides = self.encode_sides(scenes, &wanted, (width, height))?;
        Ok(in_order(center, &wanted, image, &sides))
    }

    fn encode_sides(&self, scenes: &[&Scene], wanted: &[Output], size: (u32, u32)) -> Result<Vec<GpuImage>> {
        let center = scenes[scenes.len() / 2];
        if let Some(bend) = center.lens.filter(|_| !wanted.is_empty() && !center.camera.equirect) {
            let wide_size = self.lens_pass().wide_for(center, bend, size)?;
            let bent = Bent { wide: wide_size, map: Vec::new() };
            let wide: Vec<Scene> = scenes.iter().map(|scene| bent.widen(scene, size.1)).collect();
            let drawn = self.encode_sides(&wide.iter().collect::<Vec<_>>(), wanted, wide_size)?;
            let bend_one = |(output, image): (&Output, GpuImage)| {
                let view = Scene { camera: center.camera, output: output.clone(), ..Scene::default() };
                self.encode_lens(&view, bend, wide_size, size, image)
            };
            return Ok(wanted.iter().zip(drawn).map(bend_one).collect());
        }
        let joins = |output: &Output| !center.camera.equirect && (scenes.len() == 1 || output.is_middle_frame_only());
        let mut drawn: Vec<Option<GpuImage>> = wanted.iter().map(|_| None).collect();
        for samples in [1, 2, 4] {
            let group: Vec<usize> = (0..wanted.len())
                .filter(|&index| joins(&wanted[index]) && data::samples(&wanted[index], center.antialias) == samples)
                .collect();
            for together in group.chunks(side_targets(&self.device.limits())).filter(|chunk| chunk.len() > 1) {
                let outputs: Vec<Output> = together.iter().map(|&index| wanted[index].clone()).collect();
                for (&index, image) in together.iter().zip(self.encode_joined(center, &outputs, size)?) {
                    drawn[index] = Some(image);
                }
            }
        }
        let alone = |(output, image): (&Output, Option<GpuImage>)| match image {
            Some(image) => Ok(image),
            None => {
                let scenes: Vec<Scene> = scenes.iter().map(|scene| with_output(scene, output)).collect();
                self.encode_and_submit_scenes(&scenes.iter().collect::<Vec<_>>(), size.0, size.1)
            }
        };
        wanted.iter().zip(drawn).map(alone).collect()
    }

    fn encode_joined(&self, scene: &Scene, outputs: &[Output], (width, height): (u32, u32)) -> Result<Vec<GpuImage>> {
        let mut scene = data::joined_scene(scene, outputs, height)?;
        let (samples, factor) = self.scene_sample_config(&scene, width, height)?;
        let prepared = self.prepare(&scene, (width, height), samples, factor)?;
        let targets: Vec<_> = outputs.iter().map(|_| self.output(width, height)).collect();
        // why: two encodes at once gave one scene a 1-LSB different pixel at startup (bench three3d at --concurrency 4).
        let _encoding = self.encoding.lock().unwrap_or_else(PoisonError::into_inner);
        let mut lane = self.lanes.lock().unwrap_or_else(PoisonError::into_inner).pop_back().unwrap_or_default();
        lane.forget_gone_textures();
        lane.bypass_staging_belt = self.bypass_staging_belt;
        lane.staging_chunk_bytes = self.staging_chunk_bytes;
        let mut encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("supermotion-3d") });
        let extra = outputs.len() - 1;
        let (first, target_key, _) = self.encode_scene_radiance(
            &mut encoder,
            &prepared,
            (width, height),
            samples,
            factor,
            &prepared.tone_bytes,
            extra,
            &mut lane,
        );
        let layers = lane.side_layers(&self.device, target_key, extra);
        let radiances = std::iter::once(&first).chain(layers.iter().map(|layer| &layer.resolved));
        for ((output, radiance), (_, target)) in outputs.iter().zip(radiances).zip(&targets) {
            scene.output = output.clone();
            let bytes = tone_uniform(&scene, factor, None, (width, height));
            self.encode_side_tone(&mut encoder, &bytes, radiance, target);
        }
        lane.finish_staging(&encoder);
        self.queue.submit([encoder.finish()]);
        let mut lanes = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
        if lanes.len() < MAX_LANES {
            lanes.push_back(lane);
        }
        drop(lanes);
        self.sample_vram_bytes();
        Ok(targets.into_iter().map(|(texture, _)| GpuImage { texture, width, height }).collect())
    }

    fn encode_side_tone(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        bytes: &[u8; TONE_BYTES],
        radiance: &wgpu::TextureView,
        target: &wgpu::TextureView,
    ) {
        let buffer = (!self.supports_immediates(TONE_BYTES)).then(|| {
            init_buffer(
                &self.device,
                &wgpu::util::BufferInitDescriptor {
                    label: Some("supermotion-3d side tone"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::UNIFORM,
                },
            )
        });
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(radiance) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.no_glow) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.linear_sampler) },
        ];
        if let Some(buffer) = &buffer {
            entries.push(wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() });
        }
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d side tone"),
            layout: &self.tone_layout,
            entries: &entries,
        });
        let mut pass = fullscreen_pass(encoder, "supermotion-3d side tone", target);
        pass.set_pipeline(&self.tone_pipeline);
        if buffer.is_none() {
            pass.set_immediates(0, bytes);
        }
        pass.set_bind_group(0, &group, &[]);
        pass.set_bind_group(1, &self.env_dummy_group, &[]);
        pass.draw(0..3, 0..1);
    }

    pub fn encode_and_submit_scenes(&self, scenes: &[&Scene], width: u32, height: u32) -> Result<GpuImage> {
        let Some((&first, rest)) = scenes.split_first() else {
            return Err(no_scenes());
        };
        if rest.is_empty() {
            return self.encode_and_submit(first, width, height);
        }
        let center = scenes[scenes.len() / 2];
        if center.camera.equirect {
            return Err(equirect::refused("motionBlur"));
        }
        if center.output.is_middle_frame_only() {
            return self.encode_and_submit(center, width, height);
        }
        if scenes.iter().any(|scene| scene.traced_path().is_some()) {
            if center.lens.is_some() {
                self.note_path_fallback(PathFallbackReason::Lens)?;
            } else if center.output != Output::Color {
                self.note_path_fallback(PathFallbackReason::NonColorOutput)?;
            } else {
                match self.try_encode_path_scenes_gpu(scenes, (width, height))? {
                    Ok(image) => {
                        self.sample_vram_bytes();
                        return Ok(image);
                    }
                    Err(reason) => {
                        self.note_path_fallback(reason)?;
                    }
                }
            }
            return Ok(self.upload(&render_scenes(scenes, width, height, 0)?));
        }
        if let Some(bend) = center.lens {
            return self.encode_and_submit_bent(scenes, bend, (width, height));
        }
        let data = scenes.iter().map(|scene| data_scene(scene, height, true)).collect::<Result<Vec<_>>>()?;
        let scenes: Vec<&Scene> =
            scenes.iter().zip(&data).map(|(&scene, data)| data.as_ref().unwrap_or(scene)).collect();
        let mut prepared_scenes = Vec::with_capacity(scenes.len());
        for &scene in &scenes {
            let (samples, factor) = self.scene_sample_config(scene, width, height)?;
            let prepared = self.prepare(scene, (width, height), samples, factor)?;
            prepared_scenes.push((scene, samples, factor, prepared));
        }
        let weight = 1.0 / scenes.len() as f32;
        let center = scenes[scenes.len() / 2];
        let final_bloom = self.prepare_bloom(center, (width, height), 1);
        let final_tone_bytes = tone_uniform_with_opts(
            center,
            1,
            center.bloom.map(|bloom| bloom.intensity),
            (width, height),
            camera_basis(&center.camera),
            false,
            0.0,
        );
        let final_post =
            center.post.as_ref().filter(|post| post_is_active(post)).map(|post| post_uniform(post, (width, height)));
        let final_post_lut = prepared_scenes[scenes.len() / 2].3.post_lut.as_ref();
        let output = self.output(width, height);
        // why: two encodes at once gave one scene a 1-LSB different pixel at startup (bench three3d at --concurrency 4).
        let _encoding = self.encoding.lock().unwrap_or_else(PoisonError::into_inner);
        let mut lane = self.lanes.lock().unwrap_or_else(PoisonError::into_inner).pop_back().unwrap_or_default();
        lane.forget_gone_textures();
        lane.bypass_staging_belt = self.bypass_staging_belt;
        lane.staging_chunk_bytes = self.staging_chunk_bytes;
        let accum_view = lane.accum_view(&self.device, (width, height));
        for (index, (scene, samples, factor, prepared)) in prepared_scenes.iter().enumerate() {
            let mut encoder =
                self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("supermotion-3d") });
            let accum_tone_bytes = tone_uniform_with_opts(
                scene,
                *factor,
                None,
                (width, height),
                camera_basis(&scene.camera),
                true,
                weight,
            );
            if !self.supports_immediates(TONE_BYTES) {
                let tone_buffer = lane.tone_buffer(&self.device).clone();
                // why: transmission backdrop inside encode_scene_radiance reads tone_buffer before accum draws.
                lane.write_buffer(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    self.direct_mappable_ring,
                    &tone_buffer,
                    &accum_tone_bytes,
                );
            }
            let (post_radiance, target_key, radiance_source) = self.encode_scene_radiance(
                &mut encoder,
                prepared,
                (width, height),
                *samples,
                *factor,
                &accum_tone_bytes,
                0,
                &mut lane,
            );
            let tone_group =
                lane.tone_group(self, target_key, None, false, radiance_source, &post_radiance, &self.no_glow.clone());
            let tone_env = prepared.env.as_ref().map_or(&self.env_dummy_group, |env| &env.tone_group);
            {
                let load = if index == 0 { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load };
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("supermotion-3d accum"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &accum_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.accum_pipeline);
                if self.supports_immediates(TONE_BYTES) {
                    pass.set_immediates(0, &accum_tone_bytes);
                }
                pass.set_bind_group(0, &tone_group, &[]);
                pass.set_bind_group(1, tone_env, &[]);
                pass.draw(0..3, 0..1);
            }
            // why: subsequent subframes overwrite shared lane uniform and vertex buffers, so each subframe submits before the next writes.
            lane.finish_staging(&encoder);
            self.queue.submit([encoder.finish()]);
        }
        let mut finish_encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("supermotion-3d") });
        let glow_key_and_view = final_bloom.as_ref().map(|bloom| {
            let source = BloomSource::Accum((width, height));
            self.encode_bloom(&mut finish_encoder, &mut lane, bloom, (source, &accum_view))
        });
        let post_source_view = final_post.is_some().then(|| lane.post_source(&self.device, (width, height)));
        if !self.supports_immediates(TONE_BYTES) {
            let tone_buffer = lane.tone_buffer(&self.device).clone();
            lane.write_buffer(
                &self.device,
                &self.queue,
                &mut finish_encoder,
                self.direct_mappable_ring,
                &tone_buffer,
                &final_tone_bytes,
            );
        }
        {
            let (glow_key, glow_view) = match glow_key_and_view {
                Some((key, view)) => (Some(key), view),
                None => (None, self.no_glow.clone()),
            };
            let tone_group = lane.accum_tone_group(self, (width, height), glow_key, &accum_view, &glow_view);
            let tone_target = post_source_view.as_ref().unwrap_or(&output.1);
            let mut pass = fullscreen_pass(&mut finish_encoder, "supermotion-3d tone", tone_target);
            pass.set_pipeline(&self.tone_pipeline);
            if self.supports_immediates(TONE_BYTES) {
                pass.set_immediates(0, &final_tone_bytes);
            }
            pass.set_bind_group(0, &tone_group, &[]);
            pass.set_bind_group(1, &self.env_dummy_group, &[]);
            pass.draw(0..3, 0..1);
        }
        if let (Some(post_bytes), Some(post_source)) = (&final_post, post_source_view.as_ref()) {
            let views = (post_source, &output.1);
            self.encode_post(&mut finish_encoder, &mut lane, (width, height), views, post_bytes, final_post_lut);
        }
        lane.finish_staging(&finish_encoder);
        self.queue.submit([finish_encoder.finish()]);
        let mut lanes = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
        if lanes.len() < MAX_LANES {
            lanes.push_back(lane);
        }
        Ok(GpuImage { texture: output.0, width, height })
    }

    fn scene_sample_config(&self, scene: &Scene, width: u32, height: u32) -> Result<(u32, u32)> {
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(Error::new(format!(
                "Scene3D: the image is {width}x{height}: each side must be from 1 to {MAX_SIDE}"
            )));
        }
        let (samples, factor) = match scene.antialias {
            1 => (1, 1),
            2 => (4, 1),
            4 => (4, 2),
            other => return Err(Error::new(format!("Scene3D: antialias must be 1, 2 or 4, not {other}"))),
        };
        let limit = self.device.limits().max_texture_dimension_2d;
        if width * factor > limit || height * factor > limit {
            return Err(Error::new(format!(
                "Scene3D: a {width}x{height} image at antialias {} is larger than the GPU's {limit} pixels a side",
                scene.antialias
            )));
        }
        Ok((samples, factor))
    }

    fn prepare_bloom(&self, scene: &Scene, (width, height): (u32, u32), factor: u32) -> Option<PreparedBloom> {
        scene.bloom.map(|bloom| {
            let radius_px = bloom.radius * height as f32;
            let half = width >= 512
                && height >= 512
                && width.is_multiple_of(2)
                && height.is_multiple_of(2)
                && radius_px >= 8.0;
            let glow_scale = if half { 2u32 } else { 1u32 };
            let glow_size = (width / glow_scale, height / glow_scale);
            let halvings = bloom_level(radius_px).saturating_sub(glow_scale - 1);
            let small = (0..halvings).fold(glow_size, |size, _| halved(size));
            let taps = bloom_taps(radius_px / (glow_scale << halvings) as f32);
            let bytes = [
                bloom_bright_uniform(scene.exposure, bloom.threshold, factor, glow_scale),
                bloom_blur_uniform(scene.exposure, bloom.threshold, small, true, factor, glow_scale, &taps),
                bloom_blur_uniform(scene.exposure, bloom.threshold, small, false, factor, glow_scale, &taps),
            ];
            let down_bright_bytes = (self.down_bright().is_some() && factor == 2 && glow_scale == 2).then(|| {
                down_bright_uniform(scene.exposure, bloom.threshold, (width * factor, height * factor), glow_size)
            });
            PreparedBloom { glow: (glow_size, halvings as usize), bytes, down_bright_bytes }
        })
    }

    fn encode_bloom(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        lane: &mut Lane,
        bloom: &PreparedBloom,
        (source, light): (BloomSource, &wgpu::TextureView),
    ) -> (GlowKey, wgpu::TextureView) {
        let buffers = lane.bloom_buffers(&self.device).clone();
        for (buffer, bytes) in buffers.iter().zip(&bloom.bytes) {
            lane.write_buffer(&self.device, &self.queue, encoder, self.direct_mappable_ring, buffer, bytes);
        }
        let passes = lane.bloom_passes(self, (source, light), bloom.glow);
        for BloomPass { stage, group, target } in &passes {
            let mut pass = fullscreen_pass(encoder, "supermotion-3d bloom", target);
            pass.set_pipeline(self.bloom_pipeline(*stage));
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
        (bloom.glow, passes[passes.len() - 1].target.clone())
    }

    fn post_lut(&self, post: Option<&PostFx>) -> Option<([u8; 32], Weak<Lut3D>, wgpu::TextureView)> {
        let lut = post.filter(|post| post.lut_intensity > 0.0)?.lut.as_ref()?;
        let cached = self.cache_read().get_lut(lut);
        let view = cached.unwrap_or_else(|| self.cache_write().lut(&self.device, &self.queue, lut));
        Some((lut.hash, Arc::downgrade(lut), view))
    }

    fn encode_post(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        lane: &mut Lane,
        size: (u32, u32),
        (source, target): (&wgpu::TextureView, &wgpu::TextureView),
        post: &PreparedPost,
        lut: Option<&([u8; 32], Weak<Lut3D>, wgpu::TextureView)>,
    ) {
        let use_imm = self.supports_immediates(POST_BYTES);
        if !use_imm {
            let buffer = lane.post_buffer(&self.device).clone();
            lane.write_buffer(&self.device, &self.queue, encoder, self.direct_mappable_ring, &buffer, &post.bytes);
        }
        let [pre_pipeline, main_pipeline] = self.post_pipeline();
        if post.has_pre {
            let mid = lane.post_mid(&self.device, size);
            let pre_group = lane.post_group(self, size, false, source, lut);
            {
                let mut pass = fullscreen_pass(encoder, "supermotion-3d post pre", &mid);
                pass.set_pipeline(pre_pipeline);
                if use_imm {
                    pass.set_immediates(0, &post.bytes);
                }
                pass.set_bind_group(0, &pre_group, &[]);
                pass.draw(0..3, 0..1);
            }
            let main_group = lane.post_group(self, size, true, &mid, lut);
            let mut pass = fullscreen_pass(encoder, "supermotion-3d post", target);
            pass.set_pipeline(main_pipeline);
            if use_imm {
                pass.set_immediates(0, &post.bytes);
            }
            pass.set_bind_group(0, &main_group, &[]);
            pass.draw(0..3, 0..1);
        } else {
            let group = lane.post_group(self, size, false, source, lut);
            let mut pass = fullscreen_pass(encoder, "supermotion-3d post", target);
            pass.set_pipeline(main_pipeline);
            if use_imm {
                pass.set_immediates(0, &post.bytes);
            }
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    fn encode_and_submit_bent(
        &self,
        scenes: &[&Scene],
        bend: LensBend,
        (width, height): (u32, u32),
    ) -> Result<GpuImage> {
        let center = scenes[scenes.len() / 2];
        let wide_size = self.lens_pass().wide_for(center, bend, (width, height))?;
        let bent = Bent { wide: wide_size, map: Vec::new() };
        let wide: Vec<Scene> = scenes.iter().map(|scene| bent.widen(scene, height)).collect();
        let wide: Vec<&Scene> = wide.iter().collect();
        let drawn = self.encode_and_submit_scenes(&wide, bent.wide.0, bent.wide.1)?;
        Ok(self.encode_lens(center, bend, wide_size, (width, height), drawn))
    }

    fn encode_lens(
        &self,
        center: &Scene,
        bend: LensBend,
        wide_size: (u32, u32),
        (width, height): (u32, u32),
        drawn: GpuImage,
    ) -> GpuImage {
        let active_post = center.post.as_ref().filter(|post| post_is_active(post) && center.output == Output::Color);
        let post = active_post.map(|post| (post_uniform(post, (width, height)), self.post_lut(Some(post))));
        let output = self.output(width, height);
        // why: two encodes at once gave one scene a 1-LSB different pixel at startup (bench three3d at --concurrency 4).
        let encoding = self.encoding.lock().unwrap_or_else(PoisonError::into_inner);
        let mut lane = self.lanes.lock().unwrap_or_else(PoisonError::into_inner).pop_back().unwrap_or_default();
        lane.forget_gone_textures();
        lane.bypass_staging_belt = self.bypass_staging_belt;
        lane.staging_chunk_bytes = self.staging_chunk_bytes;
        let mut encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("supermotion-3d") });
        let source = post.is_some().then(|| lane.post_source(&self.device, (width, height)));
        self.lens_pass().encode(
            (&self.device, &*self.queue),
            &mut encoder,
            &mut lane.lens_state,
            center,
            bend,
            wide_size,
            (width, height),
            &drawn.texture,
            source.as_ref().unwrap_or(&output.1),
        );
        if let (Some((bytes, lut)), Some(source)) = (&post, source.as_ref()) {
            self.encode_post(&mut encoder, &mut lane, (width, height), (source, &output.1), bytes, lut.as_ref());
        }
        lane.finish_staging(&encoder);
        self.queue.submit([encoder.finish()]);
        let mut lanes = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
        if lanes.len() < MAX_LANES {
            lanes.push_back(lane);
        }
        drop(lanes);
        drop(encoding);
        self.recycle(drawn.texture);
        GpuImage { texture: output.0, width, height }
    }

    fn try_encode_path_gpu(
        &self,
        scene: &Scene,
        settings: PathTrace,
        (width, height): (u32, u32),
    ) -> Result<std::result::Result<GpuImage, PathFallbackReason>> {
        let max_dim = self.device.limits().max_texture_dimension_2d;
        if width > max_dim
            || height > max_dim
            || !path::frame_fits_settings(&self.device, (width, height), settings.denoise)
        {
            return Ok(Err(PathFallbackReason::FrameTooLarge { width, height }));
        }
        if let Some(reason) = explain_scene_gpu_path(scene, settings) {
            return Ok(Err(reason));
        }
        let tracer = match self.path_tracer() {
            Ok(tracer) => tracer,
            Err(reason) => return Ok(Err(reason)),
        };
        let Some((world, materials, lens)) = build_path_scene(scene, (width, height), settings)? else {
            return Ok(Err(PathFallbackReason::SceneBuildUnsupported));
        };
        if !tracer.has_ray_query() {
            *self.last_path_fallback.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(PathFallbackReason::RayQueryFallback);
        }
        let output = self.output(width, height);
        // why: two encodes at once gave one scene a 1-LSB different pixel at startup (bench three3d at --concurrency 4).
        let _encoding = self.encoding.lock().unwrap_or_else(PoisonError::into_inner);
        let mut lane = self.lanes.lock().unwrap_or_else(PoisonError::into_inner).pop_back().unwrap_or_default();
        lane.forget_gone_textures();
        lane.bypass_staging_belt = self.bypass_staging_belt;
        lane.staging_chunk_bytes = self.staging_chunk_bytes;
        let accum_view = lane.accum_view(&self.device, (width, height));
        let mut encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("supermotion-3d path") });
        let inputs = path::PathTraceInputs {
            world: &world,
            materials: &materials,
            scene,
            lens: &lens,
            size: (width, height),
            settings,
        };
        let scale = 1.0 / settings.samples as f32;
        tracer.render_to_radiance_texture(
            &self.device,
            &self.queue,
            &mut encoder,
            &inputs,
            &accum_view,
            scale,
            false,
        )?;
        let image = self.finish_path_radiance(encoder, lane, &accum_view, output, scene, (width, height));
        Ok(Ok(image))
    }

    fn try_encode_path_scenes_gpu(
        &self,
        scenes: &[&Scene],
        (width, height): (u32, u32),
    ) -> Result<std::result::Result<GpuImage, PathFallbackReason>> {
        let max_dim = self.device.limits().max_texture_dimension_2d;
        if width > max_dim || height > max_dim {
            return Ok(Err(PathFallbackReason::FrameTooLarge { width, height }));
        }
        let mut settings_list = Vec::with_capacity(scenes.len());
        for &scene in scenes {
            let Some(settings) = scene.traced_path() else {
                return Ok(Err(PathFallbackReason::SceneBuildUnsupported));
            };
            if !path::frame_fits_settings(&self.device, (width, height), settings.denoise) {
                return Ok(Err(PathFallbackReason::FrameTooLarge { width, height }));
            }
            if let Some(reason) = explain_scene_gpu_path(scene, settings) {
                return Ok(Err(reason));
            }
            settings_list.push(settings);
        }
        let tracer = match self.path_tracer() {
            Ok(tracer) => tracer,
            Err(reason) => return Ok(Err(reason)),
        };
        let mut built = Vec::with_capacity(scenes.len());
        for (&scene, &settings) in scenes.iter().zip(&settings_list) {
            let Some(parts) = build_path_scene(scene, (width, height), settings)? else {
                return Ok(Err(PathFallbackReason::SceneBuildUnsupported));
            };
            built.push((scene, settings, parts));
        }
        if !tracer.has_ray_query() {
            *self.last_path_fallback.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(PathFallbackReason::RayQueryFallback);
        }
        let output = self.output(width, height);
        // why: two encodes at once gave one scene a 1-LSB different pixel at startup (bench three3d at --concurrency 4).
        let _encoding = self.encoding.lock().unwrap_or_else(PoisonError::into_inner);
        let mut lane = self.lanes.lock().unwrap_or_else(PoisonError::into_inner).pop_back().unwrap_or_default();
        lane.forget_gone_textures();
        lane.bypass_staging_belt = self.bypass_staging_belt;
        lane.staging_chunk_bytes = self.staging_chunk_bytes;
        let accum_view = lane.accum_view(&self.device, (width, height));
        let weight = 1.0 / scenes.len() as f32;
        let mut final_encoder = None;
        for (index, (scene, settings, (world, materials, lens))) in built.iter().enumerate() {
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("supermotion-3d path") });
            let inputs =
                path::PathTraceInputs { world, materials, scene, lens, size: (width, height), settings: *settings };
            let scale = weight / settings.samples as f32;
            tracer.render_to_radiance_texture(
                &self.device,
                &self.queue,
                &mut encoder,
                &inputs,
                &accum_view,
                scale,
                index > 0,
            )?;
            if index + 1 == built.len() {
                final_encoder = Some(encoder);
            } else {
                // why: wgpu runs queue.write_buffer before the next submit, so each subframe submits before the next overwrites pooled buffers.
                self.queue.submit([encoder.finish()]);
            }
        }
        let center = scenes[scenes.len() / 2];
        let encoder = final_encoder.expect("at least one path scene");
        let image = self.finish_path_radiance(encoder, lane, &accum_view, output, center, (width, height));
        Ok(Ok(image))
    }

    fn finish_path_radiance(
        &self,
        mut finish_encoder: wgpu::CommandEncoder,
        mut lane: Lane,
        accum_view: &wgpu::TextureView,
        output: (wgpu::Texture, wgpu::TextureView),
        scene: &Scene,
        (width, height): (u32, u32),
    ) -> GpuImage {
        let final_bloom = self.prepare_bloom(scene, (width, height), 1);
        let final_tone_bytes = tone_uniform_with_opts(
            scene,
            1,
            scene.bloom.map(|bloom| bloom.intensity),
            (width, height),
            camera_basis(&scene.camera),
            true,
            0.0,
        );
        let final_post =
            scene.post.as_ref().filter(|post| post_is_active(post)).map(|post| post_uniform(post, (width, height)));
        let final_post_lut = self.post_lut(scene.post.as_ref());
        let glow_key_and_view = final_bloom.as_ref().map(|bloom| {
            let source = BloomSource::Accum((width, height));
            self.encode_bloom(&mut finish_encoder, &mut lane, bloom, (source, accum_view))
        });
        let post_source_view = final_post.is_some().then(|| lane.post_source(&self.device, (width, height)));
        if !self.supports_immediates(TONE_BYTES) {
            let tone_buffer = lane.tone_buffer(&self.device).clone();
            lane.write_buffer(
                &self.device,
                &self.queue,
                &mut finish_encoder,
                self.direct_mappable_ring,
                &tone_buffer,
                &final_tone_bytes,
            );
        }
        let env_group = scene.env_map.as_ref().map(|map| {
            let cached = self.cache_read().get_env_map(map);
            cached.unwrap_or_else(|| self.cache_write().env_map(self, map)).tone_group
        });
        {
            let (glow_key, glow_view) = match glow_key_and_view {
                Some((key, view)) => (Some(key), view),
                None => (None, self.no_glow.clone()),
            };
            let tone_group = lane.accum_tone_group(self, (width, height), glow_key, accum_view, &glow_view);
            let tone_target = post_source_view.as_ref().unwrap_or(&output.1);
            let mut pass = fullscreen_pass(&mut finish_encoder, "supermotion-3d tone", tone_target);
            pass.set_pipeline(&self.tone_pipeline);
            if self.supports_immediates(TONE_BYTES) {
                pass.set_immediates(0, &final_tone_bytes);
            }
            pass.set_bind_group(0, &tone_group, &[]);
            pass.set_bind_group(1, env_group.as_ref().unwrap_or(&self.env_dummy_group), &[]);
            pass.draw(0..3, 0..1);
        }
        if let (Some(post_bytes), Some(post_source)) = (&final_post, post_source_view.as_ref()) {
            let views = (post_source, &output.1);
            self.encode_post(
                &mut finish_encoder,
                &mut lane,
                (width, height),
                views,
                post_bytes,
                final_post_lut.as_ref(),
            );
        }
        lane.finish_staging(&finish_encoder);
        self.queue.submit([finish_encoder.finish()]);
        let mut lanes = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
        if lanes.len() < MAX_LANES {
            lanes.push_back(lane);
        }
        GpuImage { texture: output.0, width, height }
    }

    pub fn recycle(&self, texture: wgpu::Texture) {
        if texture.format() != OUTPUT || texture.usage() != OUTPUT_USAGES {
            return;
        }
        let view = texture.create_view(&Default::default());
        let mut outputs = self.outputs.lock().unwrap_or_else(PoisonError::into_inner);
        if outputs.len() < MAX_POOLED_OUTPUTS {
            outputs.push((texture, view));
        }
    }

    fn output(&self, width: u32, height: u32) -> (wgpu::Texture, wgpu::TextureView) {
        let mut outputs = self.outputs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) =
            outputs.iter().position(|(texture, _)| (texture.width(), texture.height()) == (width, height))
        {
            return outputs.swap_remove(index);
        }
        drop(outputs);
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("supermotion-3d image"),
            size: extent(width, height),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT,
            usage: OUTPUT_USAGES,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        self.record_tracked_vram(u64::from(width) * u64::from(height) * 4);
        (texture, view)
    }

    fn cache_read(&self) -> std::sync::RwLockReadGuard<'_, Cache> {
        self.cache.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn cache_write(&self) -> std::sync::RwLockWriteGuard<'_, Cache> {
        self.cache.write().unwrap_or_else(PoisonError::into_inner)
    }

    fn prepare(&self, scene: &Scene, (width, height): (u32, u32), samples: u32, factor: u32) -> Result<PreparedFrame> {
        let camera = scene.camera;
        let layout_height = scene.layout_height.unwrap_or(height as f32);
        let view = glam::camera::rh::view::look_at_mat4(camera.position, camera.target, camera_up(&camera));
        let projection = camera.projection(width as f32 / height as f32);
        let view_projection = projection * view;
        if !view_projection.is_finite() {
            return Err(Error::new("Scene3D: the camera has a non-finite projection"));
        }
        if !(scene.exposure.is_finite() && scene.exposure > 0.0) {
            return Err(Error::new(format!("Scene3D: exposure must be above 0, not {}", scene.exposure)));
        }
        scene.check_sky()?;
        if let Some(ssao) = scene.ssao {
            ssao.check()?;
        }
        if let Some(dof) = scene.dof {
            dof.check()?;
        }
        if let Some(post) = &scene.post {
            post.check()?;
        }
        if let Some(fog) = scene.fog {
            fog.check()?;
        }
        if let Some(blur) = scene.motion_blur {
            blur.check()?;
        }
        check_lights(&scene.lights)?;
        scene.objects.iter().try_for_each(check_material)?;
        let alignment =
            DRAW_BYTES.next_multiple_of(u64::from(self.device.limits().min_uniform_buffer_offset_alignment));
        let shader_alignment =
            SHADER_PARAMS_BYTES.next_multiple_of(u64::from(self.device.limits().min_uniform_buffer_offset_alignment));
        let mut world = WorldScene {
            floats: Vec::new(),
            opaque: Vec::new(),
            transparent: Vec::new(),
            materials: Vec::new(),
            eye: camera.position,
            reflected: scene
                .objects
                .iter()
                .any(|object| matches!(object, Object::Reflector { reflectivity, .. } if *reflectivity > 0.0)),
        };
        let mut shadow_boxes: Vec<BoundBox> = Vec::new();
        let mut has_casters = false;
        let mut draws: Vec<PreparedDraw> = Vec::with_capacity(scene.objects.len());
        let mut draw_bytes: Vec<u8> = Vec::with_capacity(scene.objects.len() * alignment as usize);
        let mut shader_bytes: Vec<u8> = Vec::new();
        let mut instance_floats: Vec<f32> = Vec::new();
        let mut pipelines: FxHashMap<PipelineKey, wgpu::RenderPipeline> = FxHashMap::default();
        let mut wanted: Vec<(ScenePass, PipelineKey)> = Vec::new();
        let mut custom_map: FxHashMap<CustomPipelineKey, usize> = FxHashMap::default();
        let mut custom_pipelines: Vec<wgpu::RenderPipeline> = Vec::new();
        let mut custom_shaders: Vec<(CustomPipelineKey, &ShaderMaterial)> = Vec::new();
        let has_normal_transparent = scene_has_normal_transparent(scene);
        let has_stencil = scene_has_stencil(scene);
        let scene_clipped = !scene.clip_planes.is_empty();
        let depth_format = if has_stencil { DEPTH_STENCIL } else { DEPTH };
        let mut cache_hit_all = true;
        {
            let cache = self.cache_read();
            for object in &scene.objects {
                match object {
                    Object::Mesh { mesh, matrix, material } => {
                        check_mesh_object(matrix, material)?;
                        if mesh.indices.is_empty() {
                            continue;
                        }
                        if mesh_uses_world_triangles(mesh, material) {
                            if material.shadow_catcher.is_some() && scene.shadows {
                                match cache.get_bounds(mesh) {
                                    Some(Some([min, max])) => {
                                        shadow_boxes.push(BoundBox {
                                            min,
                                            max,
                                            matrix: *matrix,
                                            caster: false,
                                            displaced: false,
                                        });
                                    }
                                    Some(None) => {}
                                    None => {
                                        cache_hit_all = false;
                                        break;
                                    }
                                }
                            }
                            continue;
                        }
                        let casts_shadow = !material.wireframe && material.cast_shadow;
                        let shape = if material.flat_shading || material.wireframe {
                            Shape::Expanded { flat: material.flat_shading }
                        } else {
                            Shape::Smooth
                        };
                        let Some(geometry) = cache.get_geometry(mesh, shape) else {
                            cache_hit_all = false;
                            break;
                        };
                        if casts_shadow
                            && scene.shadows
                            && let Some([min, max]) = geometry.local_bounds
                        {
                            shadow_boxes.push(caster_box(material, min, max, *matrix));
                            has_casters = true;
                        }
                        let count = geometry.count;
                        let mirrored = matrix.determinant() < 0.0;
                        let pipeline = pipeline_kind(
                            material,
                            mirrored,
                            geometry.has_vertex_alpha,
                            geometry.has_vertex_color,
                            false,
                        );
                        let camera_dist_sq = draw_dist_sq(geometry.local_bounds, matrix, camera.position);
                        let Some(maps) = cache.get_draw_maps(material) else {
                            cache_hit_all = false;
                            break;
                        };
                        let pipeline_key = draw_pipeline_key(samples, pipeline, material, scene_clipped, depth_format);
                        let (custom, shader_maps) = if let Some(shader) = &material.shader {
                            let key =
                                custom_pipeline_key(shader, material, samples, mirrored, false, false, depth_format);
                            let Some(idx) = lookup_custom_cached(
                                &cache,
                                key,
                                shader,
                                &mut custom_map,
                                &mut custom_pipelines,
                                &mut custom_shaders,
                            ) else {
                                cache_hit_all = false;
                                break;
                            };
                            let Some(sm) = cache.get_shader_maps(shader) else {
                                cache_hit_all = false;
                                break;
                            };
                            let offset = push_custom_params(
                                &mut shader_bytes,
                                shader,
                                false,
                                material.blending,
                                shader_alignment,
                            );
                            (Some((idx, offset)), sm)
                        } else {
                            if let std::collections::hash_map::Entry::Vacant(slot) = pipelines.entry(pipeline_key) {
                                let Some(pipe) = cache.pipelines.get(&pipeline_key).cloned() else {
                                    cache_hit_all = false;
                                    break;
                                };
                                slot.insert(pipe);
                            }
                            (None, None)
                        };
                        let draw_offset = draw_bytes.len() as u32;
                        let world_bounds = cull_bounds(material, geometry.local_bounds, matrix);
                        push_draw(&mut draw_bytes, material, matrix, mirrored, alignment);
                        draws.push(PreparedDraw {
                            mesh: DrawMesh::Static(geometry),
                            range: 0..count,
                            maps,
                            shader_maps,
                            pipeline,
                            pipeline_key,
                            stencil_ref: material.stencil().map(|s| s.ref_value),
                            render_order: material.render_order(),
                            casts_shadow,
                            clipped: material_clipped(material),
                            draw_offset,
                            custom,
                            camera_dist_sq,
                            world_bounds,
                        });
                    }
                    Object::InstancedMesh { mesh, matrix, material, instances } => {
                        check_mesh_object(matrix, material)?;
                        if mesh.indices.is_empty() || instances.is_empty() {
                            continue;
                        }
                        let (direct, sorted) = split_instances(mesh, material, instances, has_normal_transparent);
                        if direct.is_empty() {
                            if material.shadow_catcher.is_some() && scene.shadows {
                                match cache.get_bounds(mesh) {
                                    Some(Some([min, max])) => {
                                        for inst in sorted.iter() {
                                            let combined = *matrix * inst.matrix;
                                            check_transform(&combined)?;
                                            shadow_boxes.push(BoundBox {
                                                min,
                                                max,
                                                matrix: combined,
                                                caster: false,
                                                displaced: false,
                                            });
                                        }
                                    }
                                    Some(None) => {}
                                    None => {
                                        cache_hit_all = false;
                                        break;
                                    }
                                }
                            }
                            continue;
                        }
                        let instances = &*direct;
                        let casts_shadow = !material.is_transparent() && !material.wireframe && material.cast_shadow;
                        let shape = if material.flat_shading || material.wireframe {
                            Shape::Expanded { flat: material.flat_shading }
                        } else {
                            Shape::Smooth
                        };
                        let Some(geometry) = cache.get_geometry(mesh, shape) else {
                            cache_hit_all = false;
                            break;
                        };
                        let Some(maps) = cache.get_draw_maps(material) else {
                            cache_hit_all = false;
                            break;
                        };
                        let pipeline = if material.shader.is_some() {
                            match material.blending {
                                Blending::Additive => PipelineKind::CustomAdditive,
                                Blending::Multiply => PipelineKind::CustomMultiply,
                                Blending::Normal => PipelineKind::CustomOpaque,
                            }
                        } else {
                            match material.blending {
                                Blending::Additive => PipelineKind::AdditiveInstanced,
                                Blending::Multiply => PipelineKind::MultiplyInstanced,
                                Blending::Normal => PipelineKind::OpaqueInstanced,
                            }
                        };
                        let (custom_batch, shader_maps) = if let Some(shader) = &material.shader {
                            let transparent = material.is_transparent();
                            let (mut has_normal, mut has_mirrored) = (false, false);
                            for inst in instances {
                                let combined = *matrix * inst.matrix;
                                check_transform(&combined)?;
                                if combined.determinant() < 0.0 {
                                    has_mirrored = true;
                                } else {
                                    has_normal = true;
                                }
                            }
                            let Some(sm) = cache.get_shader_maps(shader) else {
                                cache_hit_all = false;
                                break;
                            };
                            let offset = push_custom_params(
                                &mut shader_bytes,
                                shader,
                                transparent,
                                material.blending,
                                shader_alignment,
                            );
                            let mut pair = [None, None];
                            let mut missed = false;
                            for (slot, (needed, mirrored)) in
                                [(has_normal, false), (has_mirrored, true)].into_iter().enumerate()
                            {
                                if !needed {
                                    continue;
                                }
                                let key = custom_pipeline_key(
                                    shader,
                                    material,
                                    samples,
                                    mirrored,
                                    transparent,
                                    true,
                                    depth_format,
                                );
                                let Some(idx) = lookup_custom_cached(
                                    &cache,
                                    key,
                                    shader,
                                    &mut custom_map,
                                    &mut custom_pipelines,
                                    &mut custom_shaders,
                                ) else {
                                    missed = true;
                                    break;
                                };
                                pair[slot] = Some((idx, offset));
                            }
                            if missed {
                                cache_hit_all = false;
                                break;
                            }
                            (Some(pair), sm)
                        } else {
                            let pkey = draw_pipeline_key(samples, pipeline, material, scene_clipped, depth_format);
                            if let std::collections::hash_map::Entry::Vacant(slot) = pipelines.entry(pkey) {
                                let Some(pipe) = cache.pipelines.get(&pkey).cloned() else {
                                    cache_hit_all = false;
                                    break;
                                };
                                slot.insert(pipe);
                            }
                            (None, None)
                        };
                        push_instanced_draws(
                            geometry,
                            matrix,
                            material,
                            instances,
                            maps,
                            shader_maps,
                            samples,
                            scene_clipped,
                            depth_format,
                            pipeline,
                            custom_batch,
                            casts_shadow,
                            scene.shadows,
                            alignment,
                            &mut shadow_boxes,
                            &mut has_casters,
                            &mut instance_floats,
                            &mut draw_bytes,
                            &mut draws,
                        )?;
                    }
                    Object::Line { .. } | Object::LineSegments { .. } => {}
                    Object::Points {
                        positions,
                        tails,
                        colors,
                        sizes,
                        size,
                        color,
                        texture,
                        matrix,
                        shader,
                        attributes,
                        soft,
                        ..
                    } => {
                        check_points(
                            positions,
                            tails,
                            colors,
                            sizes,
                            *size,
                            *color,
                            texture.as_deref(),
                            matrix,
                            shader.as_deref(),
                            attributes,
                            *soft,
                        )?;
                    }
                    Object::Sprite { position, size, center, rotation, color, texture, matrix, soft, .. } => {
                        check_sprite(*position, *size, *center, *rotation, *color, texture.as_deref(), matrix, *soft)?;
                    }
                    Object::Reflector { .. } | Object::ContactShadows { .. } | Object::Volume(_) => {}
                }
            }
        }
        let mut env = None;
        if cache_hit_all && let Some(map) = &scene.env_map {
            match self.cache_read().get_env_map(map) {
                Some(gpu) => env = Some(gpu),
                None => cache_hit_all = false,
            }
        }
        if !cache_hit_all {
            draws.clear();
            draw_bytes.clear();
            shader_bytes.clear();
            custom_map.clear();
            custom_pipelines.clear();
            custom_shaders.clear();
            instance_floats.clear();
            shadow_boxes.clear();
            has_casters = false;
            let mut cache = self.cache_write();
            cache.maybe_prune();
            if let Some(map) = &scene.env_map {
                env = Some(cache.env_map(self, map));
            }
            for object in &scene.objects {
                match object {
                    Object::Mesh { mesh, matrix, material } => {
                        check_mesh_object(matrix, material)?;
                        if mesh.indices.is_empty() {
                            continue;
                        }
                        if mesh_uses_world_triangles(mesh, material) {
                            if material.shadow_catcher.is_some()
                                && scene.shadows
                                && let Some([min, max]) = cache.mesh_bounds(mesh)
                            {
                                shadow_boxes.push(BoundBox {
                                    min,
                                    max,
                                    matrix: *matrix,
                                    caster: false,
                                    displaced: false,
                                });
                            }
                            continue;
                        }
                        let casts_shadow = !material.wireframe && material.cast_shadow;
                        let shape = if material.flat_shading || material.wireframe {
                            Shape::Expanded { flat: material.flat_shading }
                        } else {
                            Shape::Smooth
                        };
                        let geometry = cache.geometry(&self.device, mesh, shape);
                        if casts_shadow
                            && scene.shadows
                            && let Some([min, max]) = geometry.local_bounds
                        {
                            shadow_boxes.push(caster_box(material, min, max, *matrix));
                            has_casters = true;
                        }
                        let count = geometry.count;
                        let mirrored = matrix.determinant() < 0.0;
                        let pipeline = pipeline_kind(
                            material,
                            mirrored,
                            geometry.has_vertex_alpha,
                            geometry.has_vertex_color,
                            false,
                        );
                        let camera_dist_sq = draw_dist_sq(geometry.local_bounds, matrix, camera.position);
                        let maps = cache.draw_maps(&self.device, &self.queue, material);
                        let pipeline_key = draw_pipeline_key(samples, pipeline, material, scene_clipped, depth_format);
                        let (custom, shader_maps) = if let Some(shader) = &material.shader {
                            let key =
                                custom_pipeline_key(shader, material, samples, mirrored, false, false, depth_format);
                            let idx = resolve_custom_pipeline(
                                self,
                                &mut cache,
                                key,
                                shader,
                                &mut custom_map,
                                &mut custom_pipelines,
                                &mut custom_shaders,
                            )?;
                            let sm = cache.shader_maps(&self.device, &self.queue, shader);
                            let offset = push_custom_params(
                                &mut shader_bytes,
                                shader,
                                false,
                                material.blending,
                                shader_alignment,
                            );
                            (Some((idx, offset)), sm)
                        } else {
                            wanted.push((ScenePass::Main, pipeline_key));
                            (None, None)
                        };
                        let draw_offset = draw_bytes.len() as u32;
                        let world_bounds = cull_bounds(material, geometry.local_bounds, matrix);
                        push_draw(&mut draw_bytes, material, matrix, mirrored, alignment);
                        draws.push(PreparedDraw {
                            mesh: DrawMesh::Static(geometry),
                            range: 0..count,
                            maps,
                            shader_maps,
                            pipeline,
                            pipeline_key,
                            stencil_ref: material.stencil().map(|s| s.ref_value),
                            render_order: material.render_order(),
                            casts_shadow,
                            clipped: material_clipped(material),
                            draw_offset,
                            custom,
                            camera_dist_sq,
                            world_bounds,
                        });
                    }
                    Object::InstancedMesh { mesh, matrix, material, instances } => {
                        check_mesh_object(matrix, material)?;
                        if mesh.indices.is_empty() || instances.is_empty() {
                            continue;
                        }
                        let (direct, sorted) = split_instances(mesh, material, instances, has_normal_transparent);
                        if direct.is_empty() {
                            if material.shadow_catcher.is_some()
                                && scene.shadows
                                && let Some([min, max]) = cache.mesh_bounds(mesh)
                            {
                                for inst in sorted.iter() {
                                    let combined = *matrix * inst.matrix;
                                    check_transform(&combined)?;
                                    shadow_boxes.push(BoundBox {
                                        min,
                                        max,
                                        matrix: combined,
                                        caster: false,
                                        displaced: false,
                                    });
                                }
                            }
                            continue;
                        }
                        let instances = &*direct;
                        let casts_shadow = !material.is_transparent() && !material.wireframe && material.cast_shadow;
                        let shape = if material.flat_shading || material.wireframe {
                            Shape::Expanded { flat: material.flat_shading }
                        } else {
                            Shape::Smooth
                        };
                        let geometry = cache.geometry(&self.device, mesh, shape);
                        let maps = cache.draw_maps(&self.device, &self.queue, material);
                        let pipeline = if material.shader.is_some() {
                            match material.blending {
                                Blending::Additive => PipelineKind::CustomAdditive,
                                Blending::Multiply => PipelineKind::CustomMultiply,
                                Blending::Normal => PipelineKind::CustomOpaque,
                            }
                        } else {
                            match material.blending {
                                Blending::Additive => PipelineKind::AdditiveInstanced,
                                Blending::Multiply => PipelineKind::MultiplyInstanced,
                                Blending::Normal => PipelineKind::OpaqueInstanced,
                            }
                        };
                        let (custom_batch, shader_maps) = if let Some(shader) = &material.shader {
                            let transparent = material.is_transparent();
                            let (mut has_normal, mut has_mirrored) = (false, false);
                            for inst in instances {
                                let combined = *matrix * inst.matrix;
                                check_transform(&combined)?;
                                if combined.determinant() < 0.0 {
                                    has_mirrored = true;
                                } else {
                                    has_normal = true;
                                }
                            }
                            let sm = cache.shader_maps(&self.device, &self.queue, shader);
                            let offset = push_custom_params(
                                &mut shader_bytes,
                                shader,
                                transparent,
                                material.blending,
                                shader_alignment,
                            );
                            let mut pair = [None, None];
                            for (slot, (needed, mirrored)) in
                                [(has_normal, false), (has_mirrored, true)].into_iter().enumerate()
                            {
                                if !needed {
                                    continue;
                                }
                                let key = custom_pipeline_key(
                                    shader,
                                    material,
                                    samples,
                                    mirrored,
                                    transparent,
                                    true,
                                    depth_format,
                                );
                                let idx = resolve_custom_pipeline(
                                    self,
                                    &mut cache,
                                    key,
                                    shader,
                                    &mut custom_map,
                                    &mut custom_pipelines,
                                    &mut custom_shaders,
                                )?;
                                pair[slot] = Some((idx, offset));
                            }
                            (Some(pair), sm)
                        } else {
                            let pkey = draw_pipeline_key(samples, pipeline, material, scene_clipped, depth_format);
                            wanted.push((ScenePass::Main, pkey));
                            (None, None)
                        };
                        push_instanced_draws(
                            geometry,
                            matrix,
                            material,
                            instances,
                            maps,
                            shader_maps,
                            samples,
                            scene_clipped,
                            depth_format,
                            pipeline,
                            custom_batch,
                            casts_shadow,
                            scene.shadows,
                            alignment,
                            &mut shadow_boxes,
                            &mut has_casters,
                            &mut instance_floats,
                            &mut draw_bytes,
                            &mut draws,
                        )?;
                    }
                    Object::Line { .. } | Object::LineSegments { .. } => {}
                    Object::Points {
                        positions,
                        tails,
                        colors,
                        sizes,
                        size,
                        color,
                        texture,
                        matrix,
                        shader,
                        attributes,
                        soft,
                        ..
                    } => {
                        check_points(
                            positions,
                            tails,
                            colors,
                            sizes,
                            *size,
                            *color,
                            texture.as_deref(),
                            matrix,
                            shader.as_deref(),
                            attributes,
                            *soft,
                        )?;
                    }
                    Object::Sprite { position, size, center, rotation, color, texture, matrix, soft, .. } => {
                        check_sprite(*position, *size, *center, *rotation, *color, texture.as_deref(), matrix, *soft)?;
                    }
                    Object::Reflector { .. } | Object::ContactShadows { .. } | Object::Volume(_) => {}
                }
            }
        }
        draws.sort_by(|a, b| {
            a.render_order
                .cmp(&b.render_order)
                .then(a.pipeline.sort_key().cmp(&b.pipeline.sort_key()))
                .then(a.camera_dist_sq.total_cmp(&b.camera_dist_sq))
        });
        for object in &scene.objects {
            match object {
                Object::Mesh { mesh, matrix, material }
                    if !mesh.indices.is_empty() && mesh_uses_world_triangles(mesh, material) =>
                {
                    world.mesh(mesh, matrix, material, Vec4::ONE);
                }
                Object::InstancedMesh { mesh, matrix, material, instances }
                    if !mesh.indices.is_empty() && !instances.is_empty() =>
                {
                    let (_, sorted) = split_instances(mesh, material, instances, has_normal_transparent);
                    for inst in sorted.iter() {
                        let combined = *matrix * inst.matrix;
                        check_transform(&combined)?;
                        world.mesh(mesh, &combined, material, inst.color);
                    }
                }
                Object::Line { color, colors, .. } | Object::LineSegments { color, colors, .. } => {
                    let material = line_material(*color);
                    let index = world.material(&material, Mat4::IDENTITY);
                    let transparent = material.is_transparent() || colors.iter().any(|c| c.w < 1.0);
                    line_quads(object, camera.position, |corners| {
                        let centroid = (corners[0].world + corners[1].world + corners[2].world) / 3.0;
                        world.triangle(corners, index, centroid.distance_squared(camera.position), transparent);
                    });
                }
                Object::Points {
                    positions,
                    tails,
                    colors,
                    sizes,
                    size,
                    color,
                    size_attenuation,
                    blending,
                    texture,
                    matrix,
                    shader,
                    attributes,
                    soft,
                } => {
                    if positions.is_empty() {
                        continue;
                    }
                    let mut material = points_material(*color, *blending, texture, *soft);
                    if let Some(s) = shader {
                        let mut ps = (**s).clone();
                        let names: Vec<String> = attributes.iter().map(|(n, _)| n.clone()).collect();
                        ps.point_attrs = Some(Arc::from(names));
                        material.shader = Some(Box::new(ps));
                        material.point_disc = false;
                    }
                    let index = world.material(&material, Mat4::IDENTITY);
                    let has_attrs = shader.is_some() && !attributes.is_empty();
                    point_quads_indexed(
                        &camera,
                        layout_height,
                        positions,
                        tails,
                        colors,
                        sizes,
                        *size,
                        *size_attenuation,
                        matrix,
                        |point_idx, corners, sort_key| {
                            if has_attrs {
                                let mut a = [0.0f32; 4];
                                for (slot, (_, vals)) in attributes.iter().take(4).enumerate() {
                                    a[slot] = vals.get(point_idx).copied().unwrap_or(0.0);
                                }
                                world.triangle_with_attrs(corners, index, sort_key, true, a);
                            } else {
                                world.triangle(corners, index, sort_key, true);
                            }
                        },
                    );
                }
                Object::Sprite {
                    position,
                    size,
                    center,
                    rotation,
                    color,
                    size_attenuation,
                    blending,
                    depth_test,
                    texture,
                    matrix,
                    axis_lock_y,
                    soft,
                } => {
                    let material = sprite_material(*color, *blending, *depth_test, texture, *soft);
                    let index = world.material(&material, Mat4::IDENTITY);
                    sprite_quad(
                        &camera,
                        layout_height,
                        *position,
                        *size,
                        *center,
                        *rotation,
                        *size_attenuation,
                        *axis_lock_y,
                        matrix,
                        |corners, sort_key| world.triangle(corners, index, sort_key, true),
                    );
                }
                _ => {}
            }
        }
        let mut world_indices: Vec<u32> = Vec::with_capacity((world.opaque.len() + world.transparent.len()) * 3);
        let mut world_runs: Vec<(usize, std::ops::Range<u32>, bool)> = Vec::new();
        let opaque = world.opaque.iter().map(|triangle| (triangle, false));
        let transparent = world.back_to_front().into_iter().map(|index| (&world.transparent[index], true));
        for (triangle, transparent) in opaque.chain(transparent) {
            let start = world_indices.len() as u32;
            world_indices.extend(triangle.corners);
            match world_runs.last_mut() {
                Some((material, range, held)) if (*material, *held) == (triangle.material, transparent) => {
                    range.end = start + 3;
                }
                _ => world_runs.push((triangle.material, start..start + 3, transparent)),
            }
        }
        if !world_runs.is_empty() {
            let mut world_hit_all = true;
            let base_draws = draws.len();
            let base_draw_bytes = draw_bytes.len();
            let base_shader_bytes = shader_bytes.len();
            let base_custom_len = custom_shaders.len();
            {
                let cache = self.cache_read();
                for &(material_idx, ref range, transparent) in &world_runs {
                    let (mat, matrix) = &world.materials[material_idx];
                    let pipeline = pipeline_kind(mat, false, false, true, transparent);
                    let Some(maps) = cache.get_draw_maps(mat) else {
                        world_hit_all = false;
                        break;
                    };
                    let pipeline_key = draw_pipeline_key(samples, pipeline, mat, scene_clipped, depth_format);
                    let (custom, shader_maps) = if let Some(shader) = &mat.shader {
                        let key = custom_pipeline_key(shader, mat, samples, false, transparent, false, depth_format);
                        let Some(idx) = lookup_custom_cached(
                            &cache,
                            key,
                            shader,
                            &mut custom_map,
                            &mut custom_pipelines,
                            &mut custom_shaders,
                        ) else {
                            world_hit_all = false;
                            break;
                        };
                        let Some(sm) = cache.get_shader_maps(shader) else {
                            world_hit_all = false;
                            break;
                        };
                        let offset =
                            push_custom_params(&mut shader_bytes, shader, transparent, mat.blending, shader_alignment);
                        (Some((idx, offset)), sm)
                    } else {
                        if let std::collections::hash_map::Entry::Vacant(slot) = pipelines.entry(pipeline_key) {
                            let Some(pipe) = cache.pipelines.get(&pipeline_key).cloned() else {
                                world_hit_all = false;
                                break;
                            };
                            slot.insert(pipe);
                        }
                        (None, None)
                    };
                    let draw_offset = draw_bytes.len() as u32;
                    push_draw(&mut draw_bytes, mat, matrix, false, alignment);
                    draws.push(PreparedDraw {
                        mesh: DrawMesh::World,
                        range: range.clone(),
                        maps,
                        shader_maps,
                        pipeline,
                        pipeline_key,
                        stencil_ref: mat.stencil().map(|s| s.ref_value),
                        render_order: mat.render_order(),
                        casts_shadow: false,
                        clipped: pipeline_key.clipped,
                        draw_offset,
                        custom,
                        camera_dist_sq: f32::INFINITY,
                        world_bounds: None,
                    });
                }
            }
            if !world_hit_all {
                draws.truncate(base_draws);
                draw_bytes.truncate(base_draw_bytes);
                shader_bytes.truncate(base_shader_bytes);
                custom_pipelines.truncate(base_custom_len);
                custom_shaders.truncate(base_custom_len);
                custom_map.retain(|_, &mut idx| idx < base_custom_len);
                let mut cache = self.cache_write();
                for (material_idx, range, transparent) in world_runs {
                    let (mat, matrix) = &world.materials[material_idx];
                    let pipeline = pipeline_kind(mat, false, false, true, transparent);
                    let maps = cache.draw_maps(&self.device, &self.queue, mat);
                    let pipeline_key = draw_pipeline_key(samples, pipeline, mat, scene_clipped, depth_format);
                    let (custom, shader_maps) = if let Some(shader) = &mat.shader {
                        let key = custom_pipeline_key(shader, mat, samples, false, transparent, false, depth_format);
                        let idx = resolve_custom_pipeline(
                            self,
                            &mut cache,
                            key,
                            shader,
                            &mut custom_map,
                            &mut custom_pipelines,
                            &mut custom_shaders,
                        )?;
                        let sm = cache.shader_maps(&self.device, &self.queue, shader);
                        let offset =
                            push_custom_params(&mut shader_bytes, shader, transparent, mat.blending, shader_alignment);
                        (Some((idx, offset)), sm)
                    } else {
                        wanted.push((ScenePass::Main, pipeline_key));
                        (None, None)
                    };
                    let draw_offset = draw_bytes.len() as u32;
                    push_draw(&mut draw_bytes, mat, matrix, false, alignment);
                    draws.push(PreparedDraw {
                        mesh: DrawMesh::World,
                        range,
                        maps,
                        shader_maps,
                        pipeline,
                        pipeline_key,
                        stencil_ref: mat.stencil().map(|s| s.ref_value),
                        render_order: mat.render_order(),
                        casts_shadow: false,
                        clipped: pipeline_key.clipped,
                        draw_offset,
                        custom,
                        camera_dist_sq: f32::INFINITY,
                        world_bounds: None,
                    });
                }
            }
        }
        let mut reflector_specs = Vec::new();
        for object in &scene.objects {
            if let Object::Reflector { width, depth, matrix, color, reflectivity, fresnel, roughness } = *object
                && reflectivity > 0.0
            {
                reflector_specs.push((width, depth, matrix, color, reflectivity, fresnel, roughness));
            }
        }
        let mut reflector_quads: Vec<(usize, std::ops::Range<u32>, Material)> = Vec::new();
        for (idx, &(rw, rd, matrix, color, reflectivity, fresnel, roughness)) in reflector_specs.iter().enumerate() {
            let (origin, normal, _) = reflector_plane(&matrix);
            if normal.dot(camera.position - origin) <= 0.0 {
                continue;
            }
            let start = world_indices.len() as u32;
            for corners in reflector_quad(rw, rd, &matrix, normal) {
                world_indices.extend(push_corners(&mut world.floats, corners));
            }
            let mat = Material {
                color: color.extend(1.0),
                transmission: reflectivity,
                ior: fresnel,
                roughness,
                unlit: true,
                ..Material::default()
            };
            reflector_quads.push((idx, start..start + 6, mat));
        }
        let shadow =
            if scene.shadows && has_casters { shadow_set(scene, &shadow_boxes, self.shadow_stride)? } else { None };
        let (frame_bytes, frame_write_len) =
            frame_uniform_with(scene, view_projection, scene.camera.position, Vec4::ZERO, shadow.as_ref())?;
        let contacts: Vec<Contact> = scene.objects.iter().filter_map(Contact::new).collect();
        let mut custom_shadow_pipelines = FxHashMap::default();
        if shadow.is_some() || !contacts.is_empty() {
            for draw in draws.iter().filter(|draw| draw.casts_shadow) {
                let Some((idx, _)) = draw.custom.filter(|&(idx, _)| custom_shaders[idx].1.vertex_wgsl.is_some()) else {
                    continue;
                };
                if let std::collections::hash_map::Entry::Vacant(slot) =
                    custom_shadow_pipelines.entry((idx, draw.clipped))
                {
                    let (key, shader) = custom_shaders[idx];
                    let key = CustomPipelineKey {
                        samples: 1,
                        blending: Blending::Normal,
                        cull_mode: 0,
                        pass: CustomPass::Shadow { clipped: draw.clipped },
                        ..key
                    };
                    slot.insert(self.cache_write().custom_pipeline(self, key, shader)?);
                }
            }
        }
        let mut reflectors: Vec<PreparedReflector> = Vec::with_capacity(reflector_quads.len());
        let mut reflect_pipelines: FxHashMap<PipelineKey, wgpu::RenderPipeline> = FxHashMap::default();
        let mut custom_reflect_pipelines: Vec<Option<wgpu::RenderPipeline>> = vec![None; custom_pipelines.len()];
        let reflector_key = PipelineKey {
            samples,
            kind: PipelineKind::Reflector,
            solid: false,
            clipped: false,
            depth_write: true,
            color_write: true,
            polygon_offset: None,
            stencil: None,
            depth_format,
            soft: false,
        };
        if !reflector_quads.is_empty() {
            let (forward, right, up) = camera_basis(&scene.camera);
            let mut cache = self.cache_write();
            wanted.push((ScenePass::Main, reflector_key));
            for draw in &draws {
                if matches!(
                    draw.pipeline,
                    PipelineKind::Refractive | PipelineKind::ShadowCatcher | PipelineKind::Reflector
                ) {
                    continue;
                }
                if let Some((idx, _)) = draw.custom {
                    if custom_reflect_pipelines[idx].is_none() {
                        let (key, shader) = custom_shaders[idx];
                        let reflected_key = CustomPipelineKey { pass: CustomPass::Reflection, ..key };
                        let pipe = cache.custom_pipeline(self, reflected_key, shader)?;
                        custom_reflect_pipelines[idx] = Some(pipe);
                    }
                    continue;
                }
                wanted.push((ScenePass::Reflected, draw.pipeline_key));
            }
            let empty_maps = cache.draw_maps(&self.device, &self.queue, &Material::default());
            drop(cache);
            for (spec_idx, range, mat) in reflector_quads {
                let (_, _, matrix, _, _, _, roughness) = reflector_specs[spec_idx];
                let (origin, normal, clip_plane) = reflector_plane(&matrix);
                let reflect = reflection_matrix(normal, origin);
                let reflect_vp = view_projection * reflect;
                let reflect_eye = reflect.transform_point3(camera.position);
                let (r_frame_bytes, r_frame_write_len) =
                    frame_uniform_with(scene, reflect_vp, reflect_eye, clip_plane, shadow.as_ref())?;
                let r_basis = (
                    reflect.transform_vector3(forward),
                    reflect.transform_vector3(right),
                    reflect.transform_vector3(up),
                );
                let r_tone_bytes = tone_uniform_with_basis(scene, factor, None, (width, height), r_basis);
                let mip_levels = if roughness > 0.0 { Refraction::mip_count((width, height)) } else { 1 };
                let draw_offset = draw_bytes.len() as u32;
                push_draw(&mut draw_bytes, &mat, &Mat4::IDENTITY, false, alignment);
                let maps = empty_maps.clone();
                reflectors.push(PreparedReflector {
                    draw: PreparedDraw {
                        mesh: DrawMesh::World,
                        range,
                        maps,
                        pipeline: PipelineKind::Reflector,
                        pipeline_key: reflector_key,
                        stencil_ref: None,
                        render_order: 0,
                        casts_shadow: false,
                        clipped: false,
                        draw_offset,
                        custom: None,
                        camera_dist_sq: f32::INFINITY,
                        world_bounds: None,
                        shader_maps: None,
                    },
                    view_projection: reflect_vp,
                    frame_bytes: r_frame_bytes,
                    frame_write_len: r_frame_write_len,
                    tone_bytes: r_tone_bytes,
                    mip_levels,
                });
            }
        }
        let contact_key = PipelineKey {
            samples,
            kind: PipelineKind::Contact,
            solid: false,
            clipped: false,
            depth_write: false,
            color_write: true,
            polygon_offset: None,
            stencil: None,
            depth_format,
            soft: false,
        };
        if !contacts.is_empty() {
            wanted.push((ScenePass::Main, contact_key));
        }
        let contacts: Vec<_> = contacts
            .into_iter()
            .map(|contact| {
                let start = world_indices.len() as u32;
                for corners in contact.quad() {
                    world_indices.extend(push_corners(&mut world.floats, corners));
                }
                let material = Material { color: contact.color.extend(contact.opacity), ..Material::default() };
                let draw_offset = draw_bytes.len() as u32;
                push_draw(&mut draw_bytes, &material, &Mat4::IDENTITY, false, alignment);
                let displaced = |index: usize| custom_shaders[index].1.vertex_wgsl.is_some();
                PreparedContact {
                    casters: contact_casters(&contact, &draws, &draw_bytes, &instance_floats, displaced),
                    draw: PreparedDraw {
                        mesh: DrawMesh::World,
                        range: start..start + 6,
                        maps: self.cache_write().draw_maps(&self.device, &self.queue, &material),
                        pipeline: PipelineKind::Contact,
                        pipeline_key: contact_key,
                        stencil_ref: None,
                        render_order: 0,
                        casts_shadow: false,
                        clipped: false,
                        draw_offset,
                        custom: None,
                        camera_dist_sq: f32::INFINITY,
                        world_bounds: None,
                        shader_maps: None,
                    },
                    contact,
                }
            })
            .collect();
        let refraction_levels = draws
            .iter()
            .any(|draw| draw.pipeline == PipelineKind::Refractive)
            .then(|| Refraction::mip_count((width, height)));
        let writes_depth = |draw: &PreparedDraw| {
            draw.custom.map_or(draw.pipeline_key.depth_write, |(index, _)| custom_shaders[index].0.depth_write)
        };
        let soft = draws.iter().any(|draw| draw.pipeline_key.soft).then(|| {
            // why: WebGPU samples a bound depth attachment only when the pass leaves its depth and stencil read-only.
            if has_stencil || draws.iter().any(|draw| draw.pipeline.is_transparent() && writes_depth(draw)) {
                SoftDepth::Copied
            } else {
                SoftDepth::Attached
            }
        });
        let split = refraction_levels.is_some() || soft.is_some();
        let mut focus_pipelines: FxHashMap<PipelineKey, wgpu::RenderPipeline> = FxHashMap::default();
        let mut custom_focus_pipelines: Vec<Option<wgpu::RenderPipeline>> = vec![None; custom_pipelines.len()];
        let active_dof = scene.dof.filter(Dof::is_active);
        let layered = active_dof.is_some() && draws.iter().any(|draw| draw.pipeline.is_layer());
        if layered {
            let mut need_write = false;
            let need_draw = |draw: &PreparedDraw| !split || draw.pipeline.is_transparent();
            let extra_keys: &[PipelineKey] = if split {
                &[]
            } else {
                match (!reflectors.is_empty(), !contacts.is_empty()) {
                    (true, true) => &[reflector_key, contact_key],
                    (true, false) => &[reflector_key],
                    (false, true) => &[contact_key],
                    (false, false) => &[],
                }
            };
            {
                let cache = self.cache_read();
                for draw in draws.iter().filter(|draw| need_draw(draw)) {
                    if let Some((idx, _)) = draw.custom {
                        if custom_focus_pipelines[idx].is_none() {
                            let (key, _) = custom_shaders[idx];
                            let key = CustomPipelineKey { pass: CustomPass::Focus, ..key };
                            if let Some((pipe, _)) = cache.custom_pipelines.get(&key) {
                                custom_focus_pipelines[idx] = Some(pipe.clone());
                            } else {
                                need_write = true;
                            }
                        }
                        continue;
                    }
                    let key = draw.pipeline_key;
                    if let std::collections::hash_map::Entry::Vacant(entry) = focus_pipelines.entry(key) {
                        if let Some(pipe) = cache.focus_pipelines.get(&key) {
                            entry.insert(pipe.clone());
                        } else {
                            need_write = true;
                        }
                    }
                }
                for &key in extra_keys {
                    if let std::collections::hash_map::Entry::Vacant(entry) = focus_pipelines.entry(key) {
                        if let Some(pipe) = cache.focus_pipelines.get(&key) {
                            entry.insert(pipe.clone());
                        } else {
                            need_write = true;
                        }
                    }
                }
            }
            if need_write {
                let mut cache = self.cache_write();
                for draw in draws.iter().filter(|draw| need_draw(draw)) {
                    if let Some((idx, _)) = draw.custom {
                        if custom_focus_pipelines[idx].is_none() {
                            let (key, shader) = custom_shaders[idx];
                            let key = CustomPipelineKey { pass: CustomPass::Focus, ..key };
                            custom_focus_pipelines[idx] = Some(cache.custom_pipeline(self, key, shader)?);
                        }
                        continue;
                    }
                    wanted.push((ScenePass::Focus, draw.pipeline_key));
                }
                wanted.extend(extra_keys.iter().map(|&key| (ScenePass::Focus, key)));
            }
        }
        for ((pass, key), pipeline) in self.scene_pipelines(wanted) {
            match pass {
                ScenePass::Main => pipelines.insert(key, pipeline),
                ScenePass::Reflected => reflect_pipelines.insert(key, pipeline),
                ScenePass::Focus => focus_pipelines.insert(key, pipeline),
            };
        }
        if self.unsaved_pipelines.swap(false, Ordering::Relaxed) {
            self.save_pipeline_cache();
        }
        let full_dims = (width * factor, height * factor);
        let dof_half = active_dof.is_some_and(|dof| dof_use_half(dof, full_dims));
        let dof = active_dof.map(|dof| dof_uniform(dof, &camera, full_dims.1 as f32, layered));
        let bloom = self.prepare_bloom(scene, (width, height), factor);
        let rays = scene.god_rays.map(|rays| {
            let beam = Beam::new(rays, &camera, view_projection, width as f32 / height as f32);
            let tone = tone_uniform_with_basis(scene, factor, None, (width, height), camera_basis(&scene.camera));
            (tone, rays::uniform(beam))
        });
        let (volume_rays, marched) = crate::volume::prepare(scene, width as f32 / height as f32)?;
        let volumes = marched.iter().map(|marched| volume::uniform(&volume_rays, marched)).collect();
        let gtao = scene.post.as_ref().is_some_and(|post| post.gtao);
        let active_ssao = scene.ssao.or_else(|| gtao.then(Ssao::default)).filter(|ssao| ssao.intensity > 0.0);
        let ssao_half = active_ssao.is_some_and(|ssao| ssao_use_half(ssao, projection, &camera, full_dims));
        let ssao_bytes = active_ssao
            .map(|ssao| ssao_uniform(ssao, gtao, projection, camera.ortho_height.is_some(), full_dims, ssao_half));
        let ssr_bytes = scene.post.as_ref().filter(|post| post.ssr_strength > 0.0).map(|post| {
            ssr_uniform(
                post.ssr_strength,
                post.ssr_max_distance,
                projection,
                camera.ortho_height.is_some(),
                (width * factor, height * factor),
            )
        });
        let tone_factor = if bloom.as_ref().is_some_and(|b| b.down_bright_bytes.is_some()) { 1 } else { factor };
        let tone_bytes = tone_uniform(scene, tone_factor, scene.bloom.map(|bloom| bloom.intensity), (width, height));
        let active_post = scene.post.as_ref().filter(|post| post_is_active(post));
        let post = active_post.map(|post| post_uniform(post, (width, height)));
        let post_lut = self.post_lut(active_post);
        let gobos = if scene.gobos.is_empty() {
            self.no_gobos.clone()
        } else {
            let slots: GoboTextures = std::array::from_fn(|index| scene.gobos.get(index).cloned());
            self.cache_write().gobos(&self.device, &self.queue, &slots)
        };
        Ok(PreparedFrame {
            view_projection,
            draws,
            world_floats: world.floats,
            world_indices,
            instance_floats,
            draw_bytes,
            shader_bytes,
            frame_bytes,
            frame_write_len,
            shadow,
            env,
            gobos,
            ssao_bytes,
            ssao_half,
            ssr_bytes,
            dof,
            dof_half,
            rays,
            volumes,
            bloom,
            refraction_levels,
            soft,
            reflectors,
            contacts,
            tone_bytes,
            post,
            post_lut,
            has_stencil,
            pipelines,
            reflect_pipelines,
            focus_pipelines,
            custom_pipelines,
            custom_reflect_pipelines,
            custom_focus_pipelines,
            custom_shadow_pipelines,
            layered,
        })
    }

    fn encode_prepared(
        &self,
        prepared: &PreparedFrame,
        (output, output_view): (wgpu::Texture, wgpu::TextureView),
        (width, height): (u32, u32),
        samples: u32,
        factor: u32,
        lane: &mut Lane,
    ) -> (GpuImage, wgpu::CommandBuffer) {
        let mut encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("supermotion-3d") });
        if !self.supports_immediates(TONE_BYTES) {
            let tone_buffer = lane.tone_buffer(&self.device).clone();
            // why: transmission backdrop inside encode_scene_radiance reads tone_buffer before the final tone pass.
            lane.write_buffer(
                &self.device,
                &self.queue,
                &mut encoder,
                self.direct_mappable_ring,
                &tone_buffer,
                &prepared.tone_bytes,
            );
        }
        let (post_radiance, target_key, radiance_source) = self.encode_scene_radiance(
            &mut encoder,
            prepared,
            (width, height),
            samples,
            factor,
            &prepared.tone_bytes,
            0,
            lane,
        );
        let mut tone_radiance = post_radiance.clone();
        let mut downsampled = false;
        let glow_key_and_view = prepared.bloom.as_ref().map(|bloom| {
            if let (Some((down_layout, down_pipeline)), Some(down_bytes)) =
                (self.down_bright(), &bloom.down_bright_bytes)
            {
                let down_imm = self.supports_immediates(DOWN_BRIGHT_BYTES);
                if !down_imm {
                    let down_buf = lane.down_bright_buffer(&self.device).clone();
                    lane.write_buffer(
                        &self.device,
                        &self.queue,
                        &mut encoder,
                        self.direct_mappable_ring,
                        &down_buf,
                        down_bytes,
                    );
                }
                let (glow_size, _) = bloom.glow;
                let down_rad = lane.down_rad(&self.device, (width, height));
                let bright_storage = lane.bright_storage(&self.device, glow_size);
                let down_group = lane.down_bright_group(
                    self,
                    down_layout,
                    target_key,
                    radiance_source,
                    &post_radiance,
                    &down_rad,
                    &bright_storage,
                );
                {
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("supermotion-3d down bright"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(down_pipeline);
                    if down_imm {
                        pass.set_immediates(0, down_bytes);
                    }
                    pass.set_bind_group(0, &down_group, &[]);
                    pass.dispatch_workgroups(glow_size.0.div_ceil(16), glow_size.1.div_ceil(8), 1);
                }
                tone_radiance = down_rad;
                downsampled = true;
                self.encode_bloom(&mut encoder, lane, bloom, (BloomSource::BrightStorage, &bright_storage))
            } else {
                let source = BloomSource::Frame { target: target_key, radiance_source };
                self.encode_bloom(&mut encoder, lane, bloom, (source, &post_radiance))
            }
        });
        let post_source_view = prepared.post.is_some().then(|| lane.post_source(&self.device, (width, height)));
        {
            let (glow_key, glow_view) = match glow_key_and_view {
                Some((key, view)) => (Some(key), view),
                None => (None, self.no_glow.clone()),
            };
            let tone_group =
                lane.tone_group(self, target_key, glow_key, downsampled, radiance_source, &tone_radiance, &glow_view);
            let tone_env = prepared.env.as_ref().map_or(&self.env_dummy_group, |env| &env.tone_group);
            let tone_target = post_source_view.as_ref().unwrap_or(&output_view);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("supermotion-3d tone"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: tone_target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // SAFETY: fullscreen triangle writes every pixel with blend disabled.
                        load: wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.tone_pipeline);
            if self.supports_immediates(TONE_BYTES) {
                pass.set_immediates(0, &prepared.tone_bytes);
            }
            pass.set_bind_group(0, &tone_group, &[]);
            pass.set_bind_group(1, tone_env, &[]);
            pass.draw(0..3, 0..1);
        }
        if let (Some(post_bytes), Some(post_source)) = (&prepared.post, post_source_view.as_ref()) {
            let views = (post_source, &output_view);
            self.encode_post(&mut encoder, lane, (width, height), views, post_bytes, prepared.post_lut.as_ref());
        }
        lane.finish_staging(&encoder);
        (GpuImage { texture: output, width, height }, encoder.finish())
    }

    fn encode_scene_radiance(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        prepared: &PreparedFrame,
        (width, height): (u32, u32),
        samples: u32,
        factor: u32,
        tone_bytes: &[u8; TONE_BYTES],
        sides: usize,
        lane: &mut Lane,
    ) -> (wgpu::TextureView, (u32, u32, u32), u8) {
        let frame_buffer = lane.frame_buffer(&self.device).clone();
        lane.write_buffer(
            &self.device,
            &self.queue,
            encoder,
            self.direct_mappable_ring,
            &frame_buffer,
            &prepared.frame_bytes[..prepared.frame_write_len],
        );
        if !prepared.draw_bytes.is_empty() {
            let draw_buffer = lane.draw_buffer(&self.device, prepared.draw_bytes.len() as u64).clone();
            lane.write_buffer(
                &self.device,
                &self.queue,
                encoder,
                self.direct_mappable_ring,
                &draw_buffer,
                &prepared.draw_bytes,
            );
        }
        let shader_group_list = (!prepared.shader_bytes.is_empty()).then(|| {
            let buffer = lane.shader_buffer(&self.device, prepared.shader_bytes.len() as u64).clone();
            lane.write_buffer(
                &self.device,
                &self.queue,
                encoder,
                self.direct_mappable_ring,
                &buffer,
                &prepared.shader_bytes,
            );
            let mut groups = std::mem::take(&mut lane.frame_shader_groups);
            groups.clear();
            groups.reserve(prepared.draws.len());
            for draw in &prepared.draws {
                if draw.custom.is_some() {
                    groups.push(Some(lane.shader_group(self, &self.shader_params_layout, draw.shader_maps.as_deref())));
                } else {
                    groups.push(None);
                }
            }
            groups
        });
        let shader_groups_slice = shader_group_list.as_deref().unwrap_or(&[]);
        let world_buffer = (!prepared.world_floats.is_empty()).then(|| {
            let vertices = lane.upload_direct_or_staged(
                &self.device,
                &self.queue,
                encoder,
                self.direct_mappable_ring,
                bytemuck::cast_slice(&prepared.world_floats),
                |lane, device, len| lane.world_buffer(device, len).clone(),
            );
            let indices = lane.upload_direct_or_staged(
                &self.device,
                &self.queue,
                encoder,
                self.direct_mappable_ring,
                bytemuck::cast_slice(&prepared.world_indices),
                |lane, device, len| lane.world_indices(device, len).clone(),
            );
            WorldBuffers { vertices, indices }
        });
        let instance_buffer = (!prepared.instance_floats.is_empty()).then(|| {
            lane.upload_direct_or_staged(
                &self.device,
                &self.queue,
                encoder,
                self.direct_mappable_ring,
                bytemuck::cast_slice(&prepared.instance_floats),
                |lane, device, len| lane.instance_buffer(device, len).clone(),
            )
        });
        let default_group = (!prepared.draws.is_empty()
            || !prepared.reflectors.is_empty()
            || !prepared.contacts.is_empty())
        .then(|| {
            let key = sampler_key(None);
            let cached = self.cache_read().samplers.get(&key).cloned();
            let sampler = cached.unwrap_or_else(|| self.cache_write().sampler_by_key(&self.device, key));
            lane.default_group(self, key, &sampler)
        });
        let mut draw_groups = std::mem::take(&mut lane.frame_draw_groups);
        draw_groups.clear();
        draw_groups.reserve(prepared.draws.len());
        for draw in &prepared.draws {
            if draw.maps.has_any() {
                draw_groups.push(Some(lane.draw_group(self, &draw.maps)));
            } else {
                draw_groups.push(None);
            }
        }

        let dir_maps = prepared
            .shadow
            .as_ref()
            .filter(|set| set.dir_layers > 0)
            .map(|set| lane.shadow_maps(&self.device, set.dir_layers, set.size))
            .cloned();
        let point_maps = prepared
            .shadow
            .as_ref()
            .filter(|set| set.point_layers > 0)
            .map(|set| lane.point_shadow_maps(&self.device, set.point_layers, set.point_size))
            .cloned();
        let has_shadow = dir_maps.is_some() || point_maps.is_some();
        let shadow_view = dir_maps.as_ref().map_or(&self.unshadowed, |maps| &maps.array);
        let point_shadow_view = point_maps.as_ref().map_or(&self.unshadowed, |maps| &maps.array);
        let shadow_group = lane.shadow_frame_group(self);
        let shadow_layer_buffer = lane.shadow_layer_buffer(&self.device, self.shadow_stride).clone();
        let env_view = prepared.env.as_ref().map(|env| &env.view);
        let frame_group = lane.frame_group(self, has_shadow, shadow_view, point_shadow_view, env_view, &prepared.gobos);

        if let (true, Some(set), Some(default_group)) = (has_shadow, &prepared.shadow, &default_group) {
            if lane.shadow_layer_keys.len() != set.dir_layers as usize {
                lane.shadow_layer_keys.resize(set.dir_layers as usize, u64::MAX);
            }
            if lane.point_shadow_layer_keys.len() != set.point_layers as usize {
                lane.point_shadow_layer_keys.resize(set.point_layers as usize, u64::MAX);
            }
            let mut wrote_shadow_layers = false;
            for (index, layer) in set.layers.iter().enumerate() {
                let target_maps = if layer.is_point {
                    point_maps.as_ref().expect("point shadow maps allocated")
                } else {
                    dir_maps.as_ref().expect("directional shadow maps allocated")
                };
                let array_idx = layer.array_layer as usize;
                let shadow_frustum = frustum_planes(layer.view_projection);
                let visible_idx: Vec<usize> = prepared
                    .draws
                    .iter()
                    .enumerate()
                    .filter(|(_, draw)| draw.casts_shadow)
                    .filter(|(_, draw)| {
                        draw.world_bounds.is_none_or(|[min, max]| aabb_in_frustum(&shadow_frustum, min, max))
                    })
                    .map(|(i, _)| i)
                    .collect();
                let visible: Vec<&PreparedDraw> = visible_idx.iter().map(|&i| &prepared.draws[i]).collect();
                let is_empty = shadow_face_is_empty(layer, !visible.is_empty());
                let key = shadow_layer_key(
                    layer,
                    is_empty,
                    &visible,
                    &prepared.draw_bytes,
                    bytemuck::cast_slice(&prepared.instance_floats),
                    &prepared.shader_bytes,
                );
                let cached = if layer.is_point {
                    lane.point_shadow_layer_keys[array_idx]
                } else {
                    lane.shadow_layer_keys[array_idx]
                };
                if cached == key {
                    continue;
                }
                if !is_empty && !wrote_shadow_layers {
                    lane.write_buffer(
                        &self.device,
                        &self.queue,
                        encoder,
                        self.direct_mappable_ring,
                        &shadow_layer_buffer,
                        &set.bytes,
                    );
                    wrote_shadow_layers = true;
                }
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(if layer.is_point { "supermotion-3d point shadow" } else { "supermotion-3d shadow" }),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &target_maps.views[array_idx],
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                if !is_empty {
                    pass.set_bind_group(0, &shadow_group, &[index as u32 * self.shadow_stride as u32]);
                    pass.set_viewport(0.0, 0.0, layer.size as f32, layer.size as f32, 0.0, 1.0);
                    self.record_casters(
                        &mut pass,
                        prepared,
                        visible_idx.into_iter().map(|i| (i, prepared.draws[i].instances())),
                        default_group,
                        shader_groups_slice,
                        (world_buffer.as_ref(), instance_buffer.as_ref()),
                    );
                }
                if layer.is_point {
                    lane.point_shadow_layer_keys[array_idx] = key;
                } else {
                    lane.shadow_layer_keys[array_idx] = key;
                }
            }
        }
        let mut contact_groups: Vec<wgpu::BindGroup> = Vec::with_capacity(prepared.contacts.len());
        if let Some(default_group) = &default_group {
            for (index, PreparedContact { contact, casters, .. }) in prepared.contacts.iter().enumerate() {
                let slot = lane.contact_slot(self, index, contact.side as u32);
                let layer_buffer = slot.layer_buffer.clone();
                let blur_buffers = slot.blur_buffers.clone();
                let matrix = contact.view_projection.to_cols_array();
                lane.write_buffer(
                    &self.device,
                    &self.queue,
                    encoder,
                    self.direct_mappable_ring,
                    &layer_buffer,
                    bytemuck::cast_slice(&matrix),
                );
                let contact_imm = self.supports_immediates(CONTACT_BLUR_BYTES as usize);
                let mut blur_bytes = [[0u8; CONTACT_BLUR_BYTES as usize]; 2];
                for ((step, buffer), sigma) in blur_buffers.iter().enumerate().zip(contact.sigma_texels().to_array()) {
                    let mut out = SliceBytes::new(&mut blur_bytes[step]);
                    out.f32s(&[sigma]);
                    out.u32s(&[contact::blur_reach(sigma, contact.side) as u32]);
                    out.f32s(&[contact::SINK_HEIGHTS]);
                    if !contact_imm {
                        lane.write_buffer(
                            &self.device,
                            &self.queue,
                            encoder,
                            self.direct_mappable_ring,
                            buffer,
                            &blur_bytes[step],
                        );
                    }
                }
                let slot = &lane.contact_slots[index];
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("supermotion-3d contact depth"),
                        color_attachments: &[],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &slot.depth,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(1.0),
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    pass.set_bind_group(0, &slot.layer_group, &[0]);
                    self.record_casters(
                        &mut pass,
                        prepared,
                        casters.iter().map(|&(index, ref instances)| (index, instances.clone())),
                        default_group,
                        shader_groups_slice,
                        (world_buffer.as_ref(), instance_buffer.as_ref()),
                    );
                }
                for (step, target) in [&slot.across, &slot.along].into_iter().enumerate() {
                    let mut pass = fullscreen_pass(encoder, "supermotion-3d contact blur", target);
                    pass.set_pipeline(&self.contact_pipelines()[step]);
                    if contact_imm {
                        pass.set_immediates(0, &blur_bytes[step]);
                    }
                    pass.set_bind_group(0, &slot.blur_groups[step], &[]);
                    pass.draw(0..3, 0..1);
                }
                contact_groups.push(slot.map_group.clone());
            }
        }
        let dof_active = prepared.dof.is_some();
        let ssr_active = prepared.ssr_bytes.is_some();
        let refracts = prepared.refraction_levels.is_some();
        let split = refracts || prepared.soft.is_some();
        let depth_read = dof_active || prepared.ssao_bytes.is_some() || ssr_active || !prepared.volumes.is_empty();
        let target_key = (width * factor, height * factor, samples);
        let Targets { radiance: radiance_view, multisampled, depth, sampled_depth, copied_depth } = lane.targets(
            &self.device,
            target_key,
            split,
            depth_read,
            prepared.has_stencil,
            prepared.soft == Some(SoftDepth::Copied),
        );
        let mut reflect_groups: Vec<wgpu::BindGroup> = Vec::with_capacity(prepared.reflectors.len());
        for (index, reflector) in prepared.reflectors.iter().enumerate() {
            while lane.reflect_slots.len() <= index {
                lane.reflect_slots.push(ReflectSlot {
                    frame_buffer: self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("supermotion-3d reflect frame"),
                        size: FRAME_BYTES as u64,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }),
                    tone_buffer: self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("supermotion-3d reflect tone"),
                        size: TONE_BYTES as u64,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }),
                    frame_group_shadowed: None,
                    frame_group_unshadowed: None,
                    tone_group: None,
                    snapshot: None,
                });
            }
            let (reflect_frame_buffer, reflect_tone_buffer) = {
                let slot = &lane.reflect_slots[index];
                (slot.frame_buffer.clone(), slot.tone_buffer.clone())
            };
            lane.write_buffer(
                &self.device,
                &self.queue,
                encoder,
                self.direct_mappable_ring,
                &reflect_frame_buffer,
                &reflector.frame_bytes[..reflector.frame_write_len],
            );
            if !self.supports_immediates(TONE_BYTES) {
                lane.write_buffer(
                    &self.device,
                    &self.queue,
                    encoder,
                    self.direct_mappable_ring,
                    &reflect_tone_buffer,
                    &reflector.tone_bytes,
                );
            }
            let slot = &mut lane.reflect_slots[index];
            let r_frame_group = {
                let cached = if has_shadow {
                    slot.frame_group_shadowed.as_ref().and_then(
                        |(held_shadow, held_point, held_env, held_gobos, group)| {
                            (held_shadow == shadow_view
                                && held_point == point_shadow_view
                                && held_env.as_ref() == env_view
                                && *held_gobos == prepared.gobos.id)
                                .then(|| group.clone())
                        },
                    )
                } else {
                    slot.frame_group_unshadowed.as_ref().and_then(|(held_env, held_gobos, group)| {
                        (held_env.as_ref() == env_view && *held_gobos == prepared.gobos.id).then(|| group.clone())
                    })
                };
                if let Some(group) = cached {
                    group
                } else {
                    let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("supermotion-3d reflect frame"),
                        layout: &self.frame_layout,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: slot.frame_buffer.as_entire_binding() },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(shadow_view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::Sampler(&self.shadow_sampler),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: wgpu::BindingResource::TextureView(env_view.unwrap_or(&self.env_dummy)),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: wgpu::BindingResource::Sampler(&self.env_sampler),
                            },
                            wgpu::BindGroupEntry {
                                binding: 5,
                                resource: wgpu::BindingResource::TextureView(&prepared.gobos.textures),
                            },
                            wgpu::BindGroupEntry {
                                binding: 6,
                                resource: prepared.gobos.placements.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 7,
                                resource: wgpu::BindingResource::TextureView(point_shadow_view),
                            },
                        ],
                    });
                    if has_shadow {
                        let held = (
                            shadow_view.clone(),
                            point_shadow_view.clone(),
                            env_view.cloned(),
                            prepared.gobos.id,
                            group.clone(),
                        );
                        slot.frame_group_shadowed = Some(held);
                    } else {
                        slot.frame_group_unshadowed = Some((env_view.cloned(), prepared.gobos.id, group.clone()));
                    }
                    group
                }
            };
            {
                let (view, resolve_target) = match &multisampled {
                    Some(view) => (view, Some(&radiance_view)),
                    None => (&radiance_view, None),
                };
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("supermotion-3d reflection"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: if multisampled.is_some() { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store },
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: prepared.has_stencil.then_some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0),
                            store: wgpu::StoreOp::Discard,
                        }),
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &r_frame_group, &[]);
                if let Some(default_group) = &default_group {
                    let reflect_frustum = frustum_planes(reflector.view_projection);
                    for transparent in [false, true] {
                        let mut active: Option<PipelineKey> = None;
                        let mut active_custom: Option<usize> = None;
                        let mut active_stencil_ref: Option<u32> = None;
                        let mut bound_mesh: Option<usize> = None;
                        for (draw_idx, (draw, group)) in prepared.draws.iter().zip(&draw_groups).enumerate() {
                            if draw.pipeline.is_transparent() != transparent
                                || matches!(
                                    draw.pipeline,
                                    PipelineKind::Refractive | PipelineKind::ShadowCatcher | PipelineKind::Reflector
                                )
                            {
                                continue;
                            }
                            if let Some([min, max]) = draw.world_bounds
                                && !aabb_in_frustum(&reflect_frustum, min, max)
                            {
                                continue;
                            }
                            if let Some((idx, shader_offset)) = draw.custom {
                                if active_custom != Some(idx) {
                                    let pipe = prepared.custom_reflect_pipelines[idx]
                                        .as_ref()
                                        .expect("reflected custom pipeline");
                                    pass.set_pipeline(pipe);
                                    active_custom = Some(idx);
                                    active = None;
                                }
                                if let Some(sg) = shader_groups_slice.get(draw_idx).and_then(Option::as_ref) {
                                    pass.set_bind_group(2, sg, &[shader_offset]);
                                }
                            } else if active != Some(draw.pipeline_key) {
                                pass.set_pipeline(&prepared.reflect_pipelines[&draw.pipeline_key]);
                                active = Some(draw.pipeline_key);
                                active_custom = None;
                            }
                            if let Some(sref) = draw.stencil_ref
                                && active_stencil_ref != Some(sref)
                            {
                                pass.set_stencil_reference(sref);
                                active_stencil_ref = Some(sref);
                            }
                            let bind_group = group.as_ref().unwrap_or(default_group);
                            record(
                                &mut pass,
                                draw,
                                bind_group,
                                world_buffer.as_ref(),
                                instance_buffer.as_ref(),
                                draw.draw_offset,
                                &mut bound_mesh,
                            );
                        }
                    }
                }
            }
            let cached_ok = slot
                .snapshot
                .as_ref()
                .is_some_and(|c| c.size == (width, height) && c.levels.len() == reflector.mip_levels as usize);
            if !cached_ok {
                slot.snapshot = Some(build_snapshot_cache(self, (width, height), reflector.mip_levels));
            }
            let snapshot = slot.snapshot.as_ref().expect("snapshot created");
            {
                let r_tone_group = match slot.tone_group.as_ref() {
                    Some((held_radiance, group)) if held_radiance == &radiance_view => group.clone(),
                    _ => {
                        let entries: Vec<wgpu::BindGroupEntry<'_>> = if self.supports_immediates(TONE_BYTES) {
                            vec![
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::TextureView(&radiance_view),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: wgpu::BindingResource::TextureView(&self.no_glow),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 3,
                                    resource: wgpu::BindingResource::Sampler(&self.linear_sampler),
                                },
                            ]
                        } else {
                            vec![
                                wgpu::BindGroupEntry { binding: 0, resource: slot.tone_buffer.as_entire_binding() },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::TextureView(&radiance_view),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: wgpu::BindingResource::TextureView(&self.no_glow),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 3,
                                    resource: wgpu::BindingResource::Sampler(&self.linear_sampler),
                                },
                            ]
                        };
                        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("supermotion-3d reflect tone"),
                            layout: &self.tone_layout,
                            entries: &entries,
                        });
                        slot.tone_group = Some((radiance_view.clone(), group.clone()));
                        group
                    }
                };
                let mut pass = fullscreen_pass(encoder, "supermotion-3d reflection backdrop", &snapshot.levels[0]);
                pass.set_pipeline(&self.backdrop_pipeline);
                if self.supports_immediates(TONE_BYTES) {
                    pass.set_immediates(0, &reflector.tone_bytes);
                }
                pass.set_bind_group(0, &r_tone_group, &[]);
                pass.set_bind_group(1, prepared.env.as_ref().map_or(&self.env_dummy_group, |env| &env.tone_group), &[]);
                pass.draw(0..3, 0..1);
            }
            for (target, group) in snapshot.levels.iter().skip(1).zip(&snapshot.mip_groups) {
                let mut pass = fullscreen_pass(encoder, "supermotion-3d reflection mip", target);
                pass.set_pipeline(self.mip_pipeline());
                pass.set_bind_group(0, group, &[]);
                pass.draw(0..3, 0..1);
            }
            reflect_groups.push(snapshot.group.clone());
        }
        let camera_frustum = frustum_planes(prepared.view_projection);
        let layers = prepared.layered.then(|| lane.focus_layers(&self.device, target_key));
        let side_layers = lane.side_layers(&self.device, target_key, sides);
        fn focus_attachment(layers: &FocusLayers) -> wgpu::RenderPassColorAttachment<'_> {
            let (view, resolve_target, store) = match &layers.multisampled {
                Some(view) => (view, Some(&layers.resolved), wgpu::StoreOp::Discard),
                None => (&layers.resolved, None, wgpu::StoreOp::Store),
            };
            wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store },
            }
        }
        let scene_mrt = !split && layers.is_some();
        {
            let (view, resolve_target, store) = match &multisampled {
                Some(view) if split => (view, refracts.then_some(&radiance_view), wgpu::StoreOp::Store),
                Some(view) => (view, Some(&radiance_view), wgpu::StoreOp::Discard),
                None => (&radiance_view, None, wgpu::StoreOp::Store),
            };
            let color_attachment = || wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store },
            };
            let mut color_attachments = vec![Some(color_attachment())];
            color_attachments.extend(layers.iter().filter(|_| scene_mrt).map(|layers| Some(focus_attachment(layers))));
            color_attachments.extend(side_layers.iter().map(|layers| Some(focus_attachment(layers))));
            let stencil_ops = prepared.has_stencil.then_some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(0),
                store: if split { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("supermotion-3d scene"),
                color_attachments: &color_attachments,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: if split || depth_read { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
                    }),
                    stencil_ops,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &frame_group, &[]);
            if let Some(default_group) = &default_group {
                for transparent in [false, true] {
                    if transparent && !reflect_groups.is_empty() {
                        let first_key = prepared.reflectors[0].draw.pipeline_key;
                        pass.set_pipeline(if scene_mrt {
                            &prepared.focus_pipelines[&first_key]
                        } else {
                            &prepared.pipelines[&first_key]
                        });
                        let mut bound_mesh: Option<usize> = None;
                        for (reflector, snap_group) in prepared.reflectors.iter().zip(&reflect_groups) {
                            pass.set_bind_group(2, snap_group, &[]);
                            record(
                                &mut pass,
                                &reflector.draw,
                                default_group,
                                world_buffer.as_ref(),
                                instance_buffer.as_ref(),
                                reflector.draw.draw_offset,
                                &mut bound_mesh,
                            );
                        }
                    }
                    if transparent && !contact_groups.is_empty() {
                        let first_key = prepared.contacts[0].draw.pipeline_key;
                        pass.set_pipeline(if scene_mrt {
                            &prepared.focus_pipelines[&first_key]
                        } else {
                            &prepared.pipelines[&first_key]
                        });
                        let mut bound_mesh: Option<usize> = None;
                        for (contact, map_group) in prepared.contacts.iter().zip(&contact_groups) {
                            pass.set_bind_group(2, map_group, &[]);
                            record(
                                &mut pass,
                                &contact.draw,
                                default_group,
                                world_buffer.as_ref(),
                                instance_buffer.as_ref(),
                                contact.draw.draw_offset,
                                &mut bound_mesh,
                            );
                        }
                    }
                    if transparent && split {
                        break;
                    }
                    let mut active: Option<PipelineKey> = None;
                    let mut active_custom: Option<usize> = None;
                    let mut active_stencil_ref: Option<u32> = None;
                    let mut bound_mesh: Option<usize> = None;
                    for (draw_idx, (draw, group)) in prepared.draws.iter().zip(&draw_groups).enumerate() {
                        if draw.pipeline.is_transparent() != transparent {
                            continue;
                        }
                        if let Some([min, max]) = draw.world_bounds
                            && !aabb_in_frustum(&camera_frustum, min, max)
                        {
                            continue;
                        }
                        if let Some((idx, shader_offset)) = draw.custom {
                            if active_custom != Some(idx) {
                                let pipeline = if scene_mrt {
                                    prepared.custom_focus_pipelines[idx]
                                        .as_ref()
                                        .expect("custom focus pipeline prepared")
                                } else {
                                    &prepared.custom_pipelines[idx]
                                };
                                pass.set_pipeline(pipeline);
                                active_custom = Some(idx);
                                active = None;
                            }
                            if let Some(sg) = shader_groups_slice.get(draw_idx).and_then(Option::as_ref) {
                                pass.set_bind_group(2, sg, &[shader_offset]);
                            }
                        } else if active != Some(draw.pipeline_key) {
                            pass.set_pipeline(if scene_mrt {
                                &prepared.focus_pipelines[&draw.pipeline_key]
                            } else {
                                &prepared.pipelines[&draw.pipeline_key]
                            });
                            active = Some(draw.pipeline_key);
                            active_custom = None;
                        }
                        if let Some(sref) = draw.stencil_ref
                            && active_stencil_ref != Some(sref)
                        {
                            pass.set_stencil_reference(sref);
                            active_stencil_ref = Some(sref);
                        }
                        let bind_group = group.as_ref().unwrap_or(default_group);
                        record(
                            &mut pass,
                            draw,
                            bind_group,
                            world_buffer.as_ref(),
                            instance_buffer.as_ref(),
                            draw.draw_offset,
                            &mut bound_mesh,
                        );
                    }
                }
            }
        }
        let transmission = prepared.refraction_levels.map(|levels| {
            let transmission = lane.transmission(self, (width, height), levels);
            {
                let group = lane.tone_group(self, target_key, None, false, 0, &radiance_view, &self.no_glow.clone());
                let mut pass =
                    fullscreen_pass(encoder, "supermotion-3d transmission backdrop", &transmission.levels[0]);
                pass.set_pipeline(&self.backdrop_pipeline);
                if self.supports_immediates(TONE_BYTES) {
                    pass.set_immediates(0, tone_bytes);
                }
                pass.set_bind_group(0, &group, &[]);
                pass.set_bind_group(1, prepared.env.as_ref().map_or(&self.env_dummy_group, |env| &env.tone_group), &[]);
                pass.draw(0..3, 0..1);
            }
            for (target, group) in transmission.levels.iter().skip(1).zip(&transmission.mip_groups) {
                let mut pass = fullscreen_pass(encoder, "supermotion-3d transmission mip", target);
                pass.set_pipeline(self.mip_pipeline());
                pass.set_bind_group(0, group, &[]);
                pass.draw(0..3, 0..1);
            }
            transmission
        });
        let soft_group = prepared.soft.map(|_| {
            if let Some(copy) = &copied_depth {
                encoder.copy_texture_to_texture(
                    depth.texture().as_image_copy(),
                    copy.texture().as_image_copy(),
                    depth.texture().size(),
                );
            }
            let (layout, binding) = (&self.soft_layouts[usize::from(samples > 1)].0, if samples > 1 { 2 } else { 3 });
            let view = copied_depth.as_ref().unwrap_or(&sampled_depth);
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("supermotion-3d soft depth"),
                layout,
                entries: &[wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) }],
            })
        });
        if split {
            let (view, resolve_target, store) = match &multisampled {
                Some(view) => (view, Some(&radiance_view), wgpu::StoreOp::Discard),
                None => (&radiance_view, None, wgpu::StoreOp::Store),
            };
            let color_attachment = || wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store },
            };
            let single = [Some(color_attachment())];
            let mrt = layers.as_ref().map(|layers| [Some(color_attachment()), Some(focus_attachment(layers))]);
            let trans_mrt = mrt.is_some();
            let color_attachments: &[Option<wgpu::RenderPassColorAttachment<'_>>] =
                mrt.as_ref().map_or(&single, |pair| pair.as_slice());
            let stencil_ops = prepared
                .has_stencil
                .then_some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Discard });
            let depth_ops = (prepared.soft != Some(SoftDepth::Attached)).then_some(wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: if depth_read { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("supermotion-3d see-through"),
                color_attachments,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops,
                    stencil_ops,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &frame_group, &[]);
            if let Some(default_group) = &default_group {
                let mut active: Option<PipelineKey> = None;
                let mut active_custom: Option<usize> = None;
                let mut active_stencil_ref: Option<u32> = None;
                let mut bound_mesh: Option<usize> = None;
                for (draw_idx, (draw, group)) in prepared.draws.iter().zip(&draw_groups).enumerate() {
                    if !draw.pipeline.is_transparent() {
                        continue;
                    }
                    if let Some([min, max]) = draw.world_bounds
                        && !aabb_in_frustum(&camera_frustum, min, max)
                    {
                        continue;
                    }
                    if let Some((idx, shader_offset)) = draw.custom {
                        if active_custom != Some(idx) {
                            let pipeline = if trans_mrt {
                                prepared.custom_focus_pipelines[idx].as_ref().expect("custom focus pipeline prepared")
                            } else {
                                &prepared.custom_pipelines[idx]
                            };
                            pass.set_pipeline(pipeline);
                            active_custom = Some(idx);
                            active = None;
                        }
                        if let Some(sg) = shader_groups_slice.get(draw_idx).and_then(Option::as_ref) {
                            pass.set_bind_group(2, sg, &[shader_offset]);
                        }
                    } else if active != Some(draw.pipeline_key) {
                        pass.set_pipeline(if trans_mrt {
                            &prepared.focus_pipelines[&draw.pipeline_key]
                        } else {
                            &prepared.pipelines[&draw.pipeline_key]
                        });
                        active = Some(draw.pipeline_key);
                        active_custom = None;
                    }
                    if let Some(sref) = draw.stencil_ref
                        && active_stencil_ref != Some(sref)
                    {
                        pass.set_stencil_reference(sref);
                        active_stencil_ref = Some(sref);
                    }
                    let behind = if draw.pipeline == PipelineKind::Refractive {
                        transmission.as_ref().map(|transmission| &transmission.group)
                    } else if draw.pipeline_key.soft {
                        soft_group.as_ref()
                    } else {
                        None
                    };
                    if let Some(group) = behind {
                        pass.set_bind_group(2, group, &[]);
                    }
                    let bind_group = group.as_ref().unwrap_or(default_group);
                    record(
                        &mut pass,
                        draw,
                        bind_group,
                        world_buffer.as_ref(),
                        instance_buffer.as_ref(),
                        draw.draw_offset,
                        &mut bound_mesh,
                    );
                }
            }
        }
        lane.frame_draw_groups = draw_groups;
        if let Some(groups) = shader_group_list {
            lane.frame_shader_groups = groups;
        }
        let full_size = (width * factor, height * factor);
        let mut resolved_depth_1x: Option<wgpu::TextureView> = None;
        if let Some(ssao_bytes) = &prepared.ssao_bytes {
            let ssao_imm = self.supports_immediates(SSAO_BYTES);
            if !ssao_imm {
                let ssao_buffer = lane.ssao_buffer(&self.device).clone();
                lane.write_buffer(
                    &self.device,
                    &self.queue,
                    encoder,
                    self.direct_mappable_ring,
                    &ssao_buffer,
                    ssao_bytes,
                );
            }
            let depth_1x = if samples > 1 {
                let resolved = self.resolve_depth(encoder, lane, target_key, &sampled_depth, full_size);
                resolved_depth_1x = Some(resolved.clone());
                resolved
            } else {
                sampled_depth.clone()
            };
            let occ_size =
                if prepared.ssao_half { (coarse_side(full_size.0), coarse_side(full_size.1)) } else { full_size };
            let ssao_occ = lane.ssao_occ(&self.device, occ_size);
            let occ_group = lane.ssao_occ_group(self, target_key, &depth_1x);
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("supermotion-3d ssao occ"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &ssao_occ,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.ssao_pipelines()[1]);
                if ssao_imm {
                    pass.set_immediates(0, ssao_bytes);
                }
                pass.set_bind_group(0, &occ_group, &[]);
                pass.draw(0..3, 0..1);
            }
            let blur_group = lane.ssao_blur_group(self, (target_key, prepared.ssao_half), &depth_1x, &ssao_occ);
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("supermotion-3d ssao blur"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &radiance_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.ssao_pipelines()[2]);
                if ssao_imm {
                    pass.set_immediates(0, ssao_bytes);
                }
                pass.set_bind_group(0, &blur_group, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        if !prepared.volumes.is_empty() {
            let depth_1x = if samples > 1 {
                resolved_depth_1x
                    .get_or_insert_with(|| self.resolve_depth(encoder, lane, target_key, &sampled_depth, full_size))
                    .clone()
            } else {
                sampled_depth.clone()
            };
            let gpu = (&self.device, &*self.queue);
            self.volume_pass().encode(
                gpu,
                encoder,
                &mut lane.volume_state,
                &prepared.volumes,
                &depth_1x,
                &radiance_view,
            );
        }
        let scene_radiance = if let Some(ssr_bytes) = &prepared.ssr_bytes {
            let ssao_imm = self.supports_immediates(SSAO_BYTES);
            if !ssao_imm {
                let ssao_buffer = lane.ssao_buffer(&self.device).clone();
                lane.write_buffer(
                    &self.device,
                    &self.queue,
                    encoder,
                    self.direct_mappable_ring,
                    &ssao_buffer,
                    ssr_bytes,
                );
            }
            let depth_1x = if samples > 1 {
                resolved_depth_1x
                    .get_or_insert_with(|| self.resolve_depth(encoder, lane, target_key, &sampled_depth, full_size))
                    .clone()
            } else {
                sampled_depth.clone()
            };
            let ssr_view = lane.ssr_radiance(&self.device, full_size);
            let ssr_group = lane.ssr_group(self, target_key, &depth_1x, &radiance_view);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("supermotion-3d ssr"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &ssr_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // SAFETY: fullscreen triangle writes every pixel with blend disabled.
                        load: wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.ssao_pipelines()[3]);
            if ssao_imm {
                pass.set_immediates(0, ssr_bytes);
            }
            pass.set_bind_group(0, &ssr_group, &[]);
            pass.draw(0..3, 0..1);
            ssr_view
        } else {
            radiance_view.clone()
        };
        let post_radiance = if let Some(dof_bytes) = &prepared.dof {
            let depth_1x = if samples > 1 {
                resolved_depth_1x
                    .unwrap_or_else(|| self.resolve_depth(encoder, lane, target_key, &sampled_depth, full_size))
            } else {
                sampled_depth.clone()
            };
            let dof_buf = lane.dof_buffer(&self.device).clone();
            lane.write_buffer(&self.device, &self.queue, encoder, self.direct_mappable_ring, &dof_buf, dof_bytes);
            let dof_view = lane.dof_radiance(&self.device, full_size);
            let layers = layers.as_ref().map_or(&self.no_glow, |layers| &layers.resolved);
            let dof_group =
                lane.dof_group(self, (target_key, prepared.layered, ssr_active), &scene_radiance, &depth_1x, layers);
            let [
                dof_single,
                dof_focus,
                dof_layered,
                dof_single_coarse,
                dof_layered_coarse,
                dof_upsample_single,
                dof_upsample_layered,
            ] = self.dof_pipelines();
            let focus_map = prepared.layered.then(|| {
                let focus_map = lane.dof_focus_map(&self.device, full_size);
                let mut focus_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("supermotion-3d dof focus"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &focus_map,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            // SAFETY: fullscreen triangle writes every pixel with blend disabled.
                            load: wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                focus_pass.set_pipeline(dof_focus);
                focus_pass.set_bind_group(0, &dof_group, &[]);
                focus_pass.draw(0..3, 0..1);
                drop(focus_pass);
                focus_map
            });
            if prepared.dof_half {
                let coarse_size = (coarse_side(full_size.0), coarse_side(full_size.1));
                let coarse_view = lane.dof_coarse_radiance(&self.device, coarse_size);
                let (coarse_pipe, coarse_group, upsample_pipe, upsample_group) = match &focus_map {
                    Some(focus_map) => {
                        let layered_group =
                            lane.dof_layered_group(self, (target_key, ssr_active), &scene_radiance, focus_map);
                        let upsample_group = lane.dof_upsample_layered_group(
                            self,
                            (target_key, ssr_active),
                            &scene_radiance,
                            focus_map,
                            &coarse_view,
                        );
                        (dof_layered_coarse, layered_group, dof_upsample_layered, upsample_group)
                    }
                    None => {
                        let upsample_group = lane.dof_upsample_single_group(
                            self,
                            (target_key, ssr_active),
                            &scene_radiance,
                            &depth_1x,
                            &coarse_view,
                        );
                        (dof_single_coarse, dof_group, dof_upsample_single, upsample_group)
                    }
                };
                {
                    let mut coarse_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("supermotion-3d dof coarse"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &coarse_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                // SAFETY: fullscreen triangle writes every pixel with blend disabled.
                                load: wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    coarse_pass.set_pipeline(coarse_pipe);
                    coarse_pass.set_bind_group(0, &coarse_group, &[]);
                    coarse_pass.draw(0..3, 0..1);
                }
                let mut upsample_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("supermotion-3d dof upsample"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &dof_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            // SAFETY: fullscreen triangle writes every pixel with blend disabled.
                            load: wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                upsample_pass.set_pipeline(upsample_pipe);
                upsample_pass.set_bind_group(0, &upsample_group, &[]);
                upsample_pass.draw(0..3, 0..1);
            } else {
                let (pipeline, bind_group) = match &focus_map {
                    Some(focus_map) => {
                        let layered_group =
                            lane.dof_layered_group(self, (target_key, ssr_active), &scene_radiance, focus_map);
                        (dof_layered, layered_group)
                    }
                    None => (dof_single, dof_group),
                };
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("supermotion-3d dof"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &dof_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            // SAFETY: fullscreen triangle writes every pixel with blend disabled.
                            load: wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
            dof_view
        } else {
            scene_radiance
        };
        if let Some(rays) = &prepared.rays {
            let beams = lane.ray_radiance(&self.device, full_size);
            let env = prepared.env.as_ref().map_or(&self.env_dummy_group, |env| &env.tone_group);
            self.ray_passes().encode(
                (&self.device, &*self.queue),
                encoder,
                &mut lane.ray_state,
                rays,
                env,
                &post_radiance,
                &beams,
            );
        }
        let radiance_source = if dof_active {
            2
        } else if ssr_active {
            1
        } else {
            0
        };
        (post_radiance, target_key, radiance_source)
    }

    fn resolve_depth(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        lane: &mut Lane,
        target_key: (u32, u32, u32),
        depth: &wgpu::TextureView,
        size: (u32, u32),
    ) -> wgpu::TextureView {
        let resolved = lane.ssao_depth(&self.device, size);
        let depth_group = lane.ssao_depth_group(self, target_key, depth);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("supermotion-3d depth resolve"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &resolved,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.ssao_pipelines()[0]);
        pass.set_bind_group(0, &depth_group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        resolved
    }

    fn record_casters(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        prepared: &PreparedFrame,
        casters: impl Iterator<Item = (usize, std::ops::Range<u32>)>,
        default_group: &wgpu::BindGroup,
        shader_groups: &[Option<wgpu::BindGroup>],
        (world_buffer, instance_buffer): (Option<&WorldBuffers>, Option<&BufferSpan>),
    ) {
        let mut bound_mesh: Option<usize> = None;
        let mut active: Option<(bool, bool, Option<usize>)> = None;
        for (draw_idx, instances) in casters {
            let draw = &prepared.draws[draw_idx];
            let displaced = draw.custom.and_then(|(idx, shader_offset)| {
                let pipeline = prepared.custom_shadow_pipelines.get(&(idx, draw.clipped))?;
                Some((idx, shader_offset, pipeline))
            });
            let instanced = matches!(draw.mesh, DrawMesh::Instanced { .. });
            let key = (instanced, draw.clipped, displaced.map(|(idx, ..)| idx));
            if active != Some(key) {
                pass.set_pipeline(match (displaced, instanced, draw.clipped) {
                    (Some((_, _, pipeline)), ..) => pipeline,
                    (None, false, false) => &self.shadow_pipeline,
                    (None, false, true) => &self.shadow_clip_pipeline,
                    (None, true, false) => &self.shadow_instanced_pipeline,
                    (None, true, true) => &self.shadow_clip_instanced_pipeline,
                });
                active = Some(key);
            }
            if let (Some((_, shader_offset, _)), Some(group)) =
                (displaced, shader_groups.get(draw_idx).and_then(Option::as_ref))
            {
                pass.set_bind_group(2, group, &[shader_offset]);
            }
            record_instances(
                pass,
                draw,
                default_group,
                world_buffer,
                instance_buffer,
                draw.draw_offset,
                instances,
                &mut bound_mesh,
            );
        }
    }

    fn scene_pipelines(
        &self,
        mut wanted: Vec<(ScenePass, PipelineKey)>,
    ) -> Vec<((ScenePass, PipelineKey), wgpu::RenderPipeline)> {
        let mut seen = FxHashSet::default();
        wanted.retain(|&want| seen.insert(want));
        seen.clear();
        let lookup = |cache: &Cache| -> Option<Vec<_>> {
            wanted.iter().map(|&(pass, key)| Some(((pass, key), cache.scene_pipeline(pass, key)?))).collect()
        };
        let cached = lookup(&self.cache_read());
        if let Some(found) = cached {
            return found;
        }
        let mut cache = self.cache_write();
        let missing: Vec<_> = wanted
            .iter()
            .map(|&(pass, key)| (pass, pass.compiled_key(key)))
            .filter(|&(pass, key)| cache.scene_pipeline(pass, key).is_none() && seen.insert((pass, key)))
            .collect();
        for ((pass, key), pipeline) in missing.iter().zip(self.compile_scene_pipelines(&missing)) {
            cache.scene_pipelines_mut(*pass).insert(*key, pipeline);
        }
        lookup(&cache).expect("every missing pipeline was just compiled")
    }

    fn compile_scene_pipelines(&self, keys: &[(ScenePass, PipelineKey)]) -> Vec<wgpu::RenderPipeline> {
        let compile = |&(pass, key): &(ScenePass, PipelineKey)| match pass {
            ScenePass::Main => self.scene_pipeline(key, false, false),
            ScenePass::Reflected => self.scene_pipeline(key, true, false),
            ScenePass::Focus => self.scene_pipeline(key, false, true),
        };
        // why: concurrent DX12 FXC pipeline compilation triggers heap corruption (0xc0000374) on Windows.
        if keys.len() < 2 || self.device.adapter_info().backend == wgpu::Backend::Dx12 {
            return self.with_compile_stack(|| keys.iter().map(compile).collect());
        }
        let at_once = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let mut pipelines = Vec::with_capacity(keys.len());
        for batch in keys.chunks(at_once) {
            std::thread::scope(|scope| {
                let threads: Vec<_> = batch.iter().map(|key| scope.spawn(move || compile(key))).collect();
                pipelines.extend(threads.into_iter().map(|thread| thread.join().expect("scene pipeline thread")));
            });
        }
        pipelines
    }

    // why: Windows' DX12 shader compiler recurses past a Rust thread's default 2 MB stack on the scene shader.
    fn with_compile_stack<T: Send>(&self, compile: impl FnOnce() -> T + Send) -> T {
        if self.device.adapter_info().backend != wgpu::Backend::Dx12 {
            return compile();
        }
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(COMPILE_STACK_BYTES)
                .spawn_scoped(scope, compile)
                .expect("the shader compile thread starts")
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })
    }

    fn scene_pipeline(&self, key: PipelineKey, reflected: bool, mrt: bool) -> wgpu::RenderPipeline {
        self.unsaved_pipelines.store(true, Ordering::Relaxed);
        let samples = key.samples;
        let kind = key.kind;
        let clipped = key.clipped;
        let additive_blend = Some(additive_blend_state());
        let (vs_entry, v_layout, instanced, fs_entry, cull_mode, _, blend) = match kind {
            PipelineKind::OpaquePlainNoCoatBack => {
                ("vs_plain", plain_vertex_layout(), false, "fs_plain_no_coat", Some(wgpu::Face::Back), true, None)
            }
            PipelineKind::OpaquePlainNoCoatFront => {
                ("vs_plain", plain_vertex_layout(), false, "fs_plain_no_coat", Some(wgpu::Face::Front), true, None)
            }
            PipelineKind::OpaquePlainNoCoatDouble => {
                ("vs_plain", plain_vertex_layout(), false, "fs_plain_no_coat_double", None, true, None)
            }
            PipelineKind::OpaquePlainBack => {
                ("vs_plain", plain_vertex_layout(), false, "fs_plain", Some(wgpu::Face::Back), true, None)
            }
            PipelineKind::OpaquePlainFront => {
                ("vs_plain", plain_vertex_layout(), false, "fs_plain", Some(wgpu::Face::Front), true, None)
            }
            PipelineKind::OpaquePlainDouble => {
                ("vs_plain", plain_vertex_layout(), false, "fs_plain_double", None, true, None)
            }
            PipelineKind::OpaqueNoCoatBack => (
                "vs_opaque_no_coat",
                opaque_no_coat_vertex_layout(),
                false,
                "fs_opaque_no_coat",
                Some(wgpu::Face::Back),
                true,
                None,
            ),
            PipelineKind::OpaqueNoCoatFront => (
                "vs_opaque_no_coat",
                opaque_no_coat_vertex_layout(),
                false,
                "fs_opaque_no_coat",
                Some(wgpu::Face::Front),
                true,
                None,
            ),
            PipelineKind::OpaqueNoCoatDouble => (
                "vs_opaque_no_coat",
                opaque_no_coat_vertex_layout(),
                false,
                "fs_opaque_no_coat_double",
                None,
                true,
                None,
            ),
            PipelineKind::OpaqueBack => {
                ("vs_main", vertex_layout(), false, "fs_opaque", Some(wgpu::Face::Back), true, None)
            }
            PipelineKind::OpaqueFront => {
                ("vs_main", vertex_layout(), false, "fs_opaque", Some(wgpu::Face::Front), true, None)
            }
            PipelineKind::OpaqueDouble => ("vs_main", vertex_layout(), false, "fs_opaque_double", None, true, None),
            PipelineKind::OpaqueInstanced => ("vs_instanced", vertex_layout(), true, "fs_main", None, true, None),
            PipelineKind::AlphaTest => (
                "vs_main",
                vertex_layout(),
                false,
                "fs_main",
                None,
                true,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
            PipelineKind::Refractive => (
                "vs_main",
                vertex_layout(),
                false,
                "fs_refractive",
                None,
                false,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
            PipelineKind::Reflector => (
                "vs_main",
                vertex_layout(),
                false,
                "fs_reflector",
                Some(wgpu::Face::Back),
                true,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
            PipelineKind::Contact => (
                "vs_main",
                vertex_layout(),
                false,
                "fs_contact",
                Some(wgpu::Face::Back),
                false,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
            PipelineKind::Transparent | PipelineKind::TransparentNoDepth => (
                "vs_main",
                vertex_layout(),
                false,
                "fs_main",
                None,
                false,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
            PipelineKind::TransparentBack => (
                "vs_main",
                vertex_layout(),
                false,
                "fs_transparent",
                Some(wgpu::Face::Back),
                false,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
            PipelineKind::TransparentDouble => (
                "vs_main",
                vertex_layout(),
                false,
                "fs_transparent_double",
                None,
                false,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
            PipelineKind::Additive | PipelineKind::AdditiveNoDepth => {
                ("vs_main", vertex_layout(), false, "fs_main", None, false, additive_blend)
            }
            PipelineKind::AdditiveInstanced => {
                ("vs_instanced", vertex_layout(), true, "fs_main", None, false, additive_blend)
            }
            PipelineKind::Multiply | PipelineKind::MultiplyNoDepth => {
                ("vs_main", vertex_layout(), false, "fs_main", None, false, Some(multiply_blend_state()))
            }
            PipelineKind::MultiplyInstanced => {
                ("vs_instanced", vertex_layout(), true, "fs_main", None, false, Some(multiply_blend_state()))
            }
            PipelineKind::ShadowCatcher => (
                "vs_shadow_catcher",
                shadow_catcher_vertex_layout(),
                false,
                "fs_shadow_catcher",
                None,
                false,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
            PipelineKind::CustomOpaque
            | PipelineKind::CustomTransparent
            | PipelineKind::CustomAdditive
            | PipelineKind::CustomMultiply => {
                unreachable!("custom shader materials compile their own pipeline")
            }
        };
        // why: on Metal, culling back faces here instead of discarding them moves MSAA edge pixels.
        let (vs_entry, v_layout, fs_entry) = match (key.solid, instanced) {
            (true, true) => ("vs_instanced_no_coat", opaque_no_coat_vertex_layout(), "fs_solid"),
            (true, false) => ("vs_opaque_no_coat", opaque_no_coat_vertex_layout(), "fs_solid"),
            (false, _) => (vs_entry, v_layout, fs_entry),
        };
        let depth_test = !matches!(
            kind,
            PipelineKind::TransparentNoDepth | PipelineKind::AdditiveNoDepth | PipelineKind::MultiplyNoDepth
        );
        let buffers_single = [Some(v_layout.clone())];
        let buffers_instanced = [Some(v_layout), Some(instance_vertex_layout())];
        let buffers: &[Option<wgpu::VertexBufferLayout<'_>>] =
            if instanced { &buffers_instanced } else { &buffers_single };
        let fs_entry = if mrt && kind.is_layer() {
            match kind {
                PipelineKind::Transparent | PipelineKind::TransparentNoDepth => "fs_main_focus",
                PipelineKind::TransparentBack => "fs_transparent_focus",
                PipelineKind::TransparentDouble => "fs_transparent_double_focus",
                PipelineKind::Refractive => "fs_refractive_focus",
                PipelineKind::ShadowCatcher => "fs_shadow_catcher_focus",
                _ => fs_entry,
            }
        } else {
            fs_entry
        };
        let soft = key.soft && !reflected;
        let fs_entry = match (soft, mrt && kind.is_layer(), samples > 1) {
            (false, ..) => fs_entry,
            (true, false, false) => "fs_soft",
            (true, false, true) => "fs_soft_ms",
            (true, true, false) => "fs_soft_focus",
            (true, true, true) => "fs_soft_focus_ms",
        };
        let allow_unclipped = samples == 1 || (self.is_vulkan && !kind.is_transparent());
        // why: Metal diverges along MSAA quad diagonals between fragment shaders with and without discard.
        let fs_entry = if !clipped && !reflected && allow_unclipped { unclipped_fs_entry(fs_entry) } else { fs_entry };
        let write_mask = if key.color_write { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() };
        let color_target = wgpu::ColorTargetState { format: RADIANCE, blend, write_mask };
        let focus_target = if kind.is_layer() {
            wgpu::ColorTargetState {
                format: RADIANCE,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask,
            }
        } else {
            wgpu::ColorTargetState { format: RADIANCE, blend: None, write_mask: wgpu::ColorWrites::empty() }
        };
        let single_targets = [Some(color_target.clone())];
        let mrt_targets = [Some(color_target), Some(focus_target)];
        let targets: &[Option<wgpu::ColorTargetState>] = if mrt { &mrt_targets } else { &single_targets };
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("supermotion-3d scene"),
            layout: Some(
                if matches!(kind, PipelineKind::Refractive | PipelineKind::Reflector | PipelineKind::Contact) {
                    &self.refraction_layout
                } else if soft {
                    &self.soft_layouts[usize::from(samples > 1)].1
                } else {
                    &self.scene_layout
                },
            ),
            vertex: wgpu::VertexState {
                module: &self.scene_module,
                entry_point: Some(vs_entry),
                compilation_options: Default::default(),
                buffers,
            },
            primitive: wgpu::PrimitiveState {
                front_face: if reflected { wgpu::FrontFace::Cw } else { wgpu::FrontFace::Ccw },
                cull_mode,
                ..Default::default()
            },
            depth_stencil: Some(depth_state_ext(
                key.depth_format,
                key.depth_write,
                depth_test,
                key.polygon_offset,
                key.stencil,
            )),
            multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &self.scene_module,
                entry_point: Some(fs_entry),
                compilation_options: Default::default(),
                targets,
            }),
            multiview_mask: None,
            cache: self.pipeline_cache.as_ref(),
        })
    }

    fn compile_custom_pipeline(&self, wgsl: &str, key: CustomPipelineKey) -> Result<wgpu::RenderPipeline> {
        // why: wgpu validation error scopes on one device must not interleave across threads.
        let _guard = self.shader_compile.lock().unwrap_or_else(PoisonError::into_inner);
        let module_scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d custom material"),
            source: wgpu::ShaderSource::Wgsl(filtered_wgsl(wgsl, self.device.adapter_info().device_type)),
        });
        if let Some(error) = pollster::block_on(module_scope.pop()) {
            return Err(Error::new(format!("Material: custom shader failed to compile: {error}")));
        }
        let cull_mode = match key.cull_mode {
            0 => None,
            1 => Some(wgpu::Face::Back),
            _ => Some(wgpu::Face::Front),
        };
        let blend = match key.blending {
            Blending::Additive => Some(additive_blend_state()),
            Blending::Multiply => Some(multiply_blend_state()),
            Blending::Normal if key.transparent => Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            Blending::Normal => None,
        };
        let is_focus_layer = key.pass == CustomPass::Focus && key.transparent && key.blending == Blending::Normal;
        let write_mask = if key.color_write { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() };
        let color_target = wgpu::ColorTargetState { format: RADIANCE, blend, write_mask };
        let count = if let CustomPass::Sides { count } = key.pass { usize::from(count) } else { 1 };
        let own_targets = vec![Some(color_target.clone()); count];
        let focus_target = if is_focus_layer {
            wgpu::ColorTargetState {
                format: RADIANCE,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask,
            }
        } else {
            wgpu::ColorTargetState { format: RADIANCE, blend: None, write_mask: wgpu::ColorWrites::empty() }
        };
        let mrt_targets = [Some(color_target), Some(focus_target)];
        let targets: &[Option<wgpu::ColorTargetState>] =
            if key.pass == CustomPass::Focus { &mrt_targets } else { &own_targets };
        let shaded = wgpu::FragmentState {
            module: &module,
            entry_point: Some(match key.pass {
                CustomPass::Focus if is_focus_layer => "nsh_fs_focus",
                CustomPass::Sides { .. } => "nsh_fs_sides",
                _ => "nsh_fs_custom",
            }),
            compilation_options: Default::default(),
            targets,
        };
        let (layout, vs_entries, fragment, depth_stencil) = match key.pass {
            CustomPass::Scene | CustomPass::Reflection | CustomPass::Focus | CustomPass::Sides { .. } => (
                &self.custom_pipeline_layout,
                ["nsh_vs_main", "nsh_vs_instanced"],
                Some(shaded),
                depth_state_ext(key.depth_format, key.depth_write, true, key.polygon_offset, key.stencil),
            ),
            CustomPass::Shadow { clipped } => {
                let clip = wgpu::FragmentState {
                    module: &self.shadow_module,
                    entry_point: Some("fs_shadow_clip"),
                    compilation_options: Default::default(),
                    targets: &[],
                };
                let entries = ["nsh_vs_shadow", "nsh_vs_shadow_instanced"];
                (&self.custom_shadow_layout, entries, clipped.then_some(clip), depth_state(true, true))
            }
        };
        let single_layout = [Some(vertex_layout())];
        let instanced_layout = [Some(vertex_layout()), Some(instance_vertex_layout())];
        let buffers: &[Option<wgpu::VertexBufferLayout<'_>>] =
            if key.instanced { &instanced_layout } else { &single_layout };
        let front_face = if key.pass == CustomPass::Reflection { wgpu::FrontFace::Cw } else { wgpu::FrontFace::Ccw };
        let pipe_scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        // why: a shader the driver's compiler refuses (FXC on DX12) is an internal error, not a validation one.
        let compiler_scope = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("supermotion-3d custom material"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(vs_entries[usize::from(key.instanced)]),
                compilation_options: Default::default(),
                buffers,
            },
            primitive: wgpu::PrimitiveState { front_face, cull_mode, ..Default::default() },
            depth_stencil: Some(depth_stencil),
            multisample: wgpu::MultisampleState { count: key.samples, ..Default::default() },
            fragment,
            multiview_mask: None,
            cache: self.pipeline_cache.as_ref(),
        });
        let refused = pollster::block_on(compiler_scope.pop());
        if let Some(error) = pollster::block_on(pipe_scope.pop()).or(refused) {
            return Err(Error::new(format!("Material: custom shader pipeline rejected: {error}")));
        }
        Ok(pipeline)
    }
}

fn additive_blend_state() -> wgpu::BlendState {
    wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
    }
}

fn multiply_blend_state() -> wgpu::BlendState {
    wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Dst,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
    }
}

fn custom_pipeline_key(
    shader: &ShaderMaterial,
    material: &Material,
    samples: u32,
    mirrored: bool,
    transparent: bool,
    instanced: bool,
    depth_format: wgpu::TextureFormat,
) -> CustomPipelineKey {
    let blending = material.blending;
    let double_sided = material.double_sided;
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[u8::from(shader.surface)]);
    hasher.update(&(shader.wgsl.len() as u64).to_le_bytes());
    hasher.update(shader.wgsl.as_bytes());
    match &shader.vertex_wgsl {
        Some(vertex_wgsl) => {
            hasher.update(&[1]);
            hasher.update(&(vertex_wgsl.len() as u64).to_le_bytes());
            hasher.update(vertex_wgsl.as_bytes());
        }
        None => {
            hasher.update(&[0]);
        }
    }
    hasher.update(&(shader.uniform_layout.len() as u64).to_le_bytes());
    for (name, kind) in &shader.uniform_layout {
        hasher.update(&(name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
        hasher.update(&[match kind {
            ShaderUniformKind::Float => 0,
            ShaderUniformKind::Vec2 => 1,
            ShaderUniformKind::Vec3 => 2,
            ShaderUniformKind::Vec4 => 3,
        }]);
    }
    hasher.update(&(shader.maps.len() as u64).to_le_bytes());
    for (name, _) in &shader.maps {
        hasher.update(&(name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
    }
    match &shader.point_attrs {
        Some(attrs) => {
            hasher.update(&[1]);
            hasher.update(&(attrs.len() as u64).to_le_bytes());
            for name in attrs.iter() {
                hasher.update(&(name.len() as u64).to_le_bytes());
                hasher.update(name.as_bytes());
            }
        }
        None => {
            hasher.update(&[0]);
        }
    }
    let cull_mode = if double_sided {
        0
    } else if mirrored {
        2
    } else {
        1
    };
    let default_depth_write = !transparent && blending == Blending::Normal;
    CustomPipelineKey {
        wgsl_hash: *hasher.finalize().as_bytes(),
        samples,
        blending,
        cull_mode,
        transparent,
        instanced,
        depth_write: material.depth_write().unwrap_or(default_depth_write),
        color_write: material.color_write(),
        polygon_offset: material_polygon_offset(material),
        stencil: material.stencil(),
        depth_format,
        pass: match shader.side_targets {
            0 => CustomPass::Scene,
            count => CustomPass::Sides { count },
        },
    }
}

fn push_custom_params(
    bytes: &mut Vec<u8>,
    shader: &ShaderMaterial,
    transparent: bool,
    blending: Blending,
    alignment: u64,
) -> u32 {
    let start = bytes.len();
    let stride = alignment as usize;
    bytes.resize(start + stride, 0);
    let mut out = SliceBytes::new(&mut bytes[start..start + stride]);
    let mode = match blending {
        Blending::Additive => 2.0,
        Blending::Multiply => 3.0,
        Blending::Normal if transparent => 1.0,
        Blending::Normal => 0.0,
    };
    out.f32s(&[shader.time, mode, 0.0, 0.0]);
    for i in 0..MAX_SHADER_MAPS {
        let tex = shader.maps.get(i).map(|(_, t)| t);
        out.f32s(&uv_xform(tex));
    }
    for i in 0..MAX_SHADER_MAPS {
        let repeat = shader.maps.get(i).map_or(Vec2::ONE, |(_, t)| t.repeat);
        out.f32s(&[repeat.x, repeat.y, 0.0, 0.0]);
    }
    for slot in &shader.uniforms {
        out.vec4(*slot);
    }
    start as u32
}

fn lookup_custom_cached<'a>(
    cache: &Cache,
    key: CustomPipelineKey,
    shader: &'a ShaderMaterial,
    custom_map: &mut FxHashMap<CustomPipelineKey, usize>,
    custom_pipelines: &mut Vec<wgpu::RenderPipeline>,
    custom_shaders: &mut Vec<(CustomPipelineKey, &'a ShaderMaterial)>,
) -> Option<usize> {
    if let Some(&idx) = custom_map.get(&key) {
        return Some(idx);
    }
    let pipe = cache.get_custom_pipeline(&key)?;
    let idx = custom_pipelines.len();
    custom_pipelines.push(pipe);
    custom_shaders.push((key, shader));
    custom_map.insert(key, idx);
    Some(idx)
}

fn resolve_custom_pipeline<'a>(
    renderer: &GpuRenderer,
    cache: &mut Cache,
    key: CustomPipelineKey,
    shader: &'a ShaderMaterial,
    custom_map: &mut FxHashMap<CustomPipelineKey, usize>,
    custom_pipelines: &mut Vec<wgpu::RenderPipeline>,
    custom_shaders: &mut Vec<(CustomPipelineKey, &'a ShaderMaterial)>,
) -> Result<usize> {
    if let Some(&idx) = custom_map.get(&key) {
        return Ok(idx);
    }
    let pipe = cache.custom_pipeline(renderer, key, shader)?;
    let idx = custom_pipelines.len();
    custom_pipelines.push(pipe);
    custom_shaders.push((key, shader));
    custom_map.insert(key, idx);
    Ok(idx)
}

fn push_params_struct(out: &mut String, shader: &ShaderMaterial) {
    use std::fmt::Write as _;
    if shader.uniform_layout.is_empty() {
        out.push_str(
            r#"struct nsh_Params {
    clock: vec4f,
    nsh_map_xform: array<vec4f, 4>,
    nsh_map_repeat: array<vec4f, 4>,
    u: array<vec4f, 16>,
}
"#,
        );
    } else {
        out.push_str("struct nsh_CustomUniforms {\n");
        for (slot, (name, kind)) in shader.uniform_layout.iter().enumerate() {
            match kind {
                ShaderUniformKind::Float => {
                    let _ = writeln!(
                        out,
                        "    {name}: f32,\n    nsh_pad_{slot}_0: f32,\n    nsh_pad_{slot}_1: f32,\n    nsh_pad_{slot}_2: f32,"
                    );
                }
                ShaderUniformKind::Vec2 => {
                    let _ = writeln!(out, "    {name}: vec2f,\n    nsh_pad_{slot}_0: f32,\n    nsh_pad_{slot}_1: f32,");
                }
                ShaderUniformKind::Vec3 => {
                    let _ = writeln!(out, "    {name}: vec3f,\n    nsh_pad_{slot}_0: f32,");
                }
                ShaderUniformKind::Vec4 => {
                    let _ = writeln!(out, "    {name}: vec4f,");
                }
            }
        }
        out.push_str(
            r#"}
struct nsh_Params {
    clock: vec4f,
    nsh_map_xform: array<vec4f, 4>,
    nsh_map_repeat: array<vec4f, 4>,
    u: nsh_CustomUniforms,
}
"#,
        );
    }
}

fn push_shader_map_bindings(out: &mut String, shader: &ShaderMaterial, transform_fn: &str) {
    use std::fmt::Write as _;
    for i in 0..MAX_SHADER_MAPS {
        let tex_b = 1 + i * 2;
        let smp_b = 2 + i * 2;
        let _ = writeln!(
            out,
            "@group(2) @binding({tex_b}) var nsh_map_{i}: texture_2d<f32>;\n@group(2) @binding({smp_b}) var nsh_sampler_{i}: sampler;"
        );
    }
    for (i, (name, _)) in shader.maps.iter().enumerate() {
        let _ = writeln!(
            out,
            r#"
fn sample_{name}(uv: vec2f) -> vec4f {{
    let safe_uv = select(vec2f(0.0), uv, uv == uv & abs(uv) < vec2f(3.0e38));
    let mapped = {transform_fn}(safe_uv, params.nsh_map_repeat[{i}].xy, params.nsh_map_xform[{i}]);
    return textureSampleLevel(nsh_map_{i}, nsh_sampler_{i}, mapped, 0.0);
}}

fn load_{name}(cell: vec2i) -> vec4f {{
    let dims = vec2i(textureDimensions(nsh_map_{i}));
    let clamped = clamp(cell, vec2i(0), max(dims - vec2i(1), vec2i(0)));
    return textureLoad(nsh_map_{i}, clamped, 0);
}}"#
        );
    }
}

// why: each software driver picks its own anisotropic taps, so mipmapped maps came out unlike on graphics cards.
fn filtered_wgsl(wgsl: &str, device_type: wgpu::DeviceType) -> Cow<'_, str> {
    const BY_DRIVER: &str =
        "fn sample_map_grad(\n    image: texture_2d<f32>,\n    image_sampler: sampler,\n    slot: u32,";
    if device_type != wgpu::DeviceType::Cpu || !wgsl.contains(BY_DRIVER) {
        return Cow::Borrowed(wgsl);
    }
    let by_driver = BY_DRIVER.replace("sample_map_grad", "sample_map_by_driver");
    let mut out = wgsl.replacen(BY_DRIVER, &by_driver, 1);
    out.push_str(include_str!("software_filter.wgsl"));
    Cow::Owned(out)
}

fn compose_surface_wgsl(shader: &ShaderMaterial) -> String {
    let scene = include_str!("scene.wgsl");
    let shaded = scene.find("fn sample_behind(").map_or(scene, |end| &scene[..end]);
    let mut out = shaded
        .replace("const SURFACE_HOOKED: bool = false;", "const SURFACE_HOOKED: bool = true;")
        .replace(
            "fn surface_hook(input: VertexOut, normal: vec3f, front: bool, s: Surface) -> Surface { return s; }",
            "",
        )
        .replace("fn vs_main(", "fn nsh_vs_main(")
        .replace("fn vs_instanced(", "fn nsh_vs_instanced(");
    push_params_struct(&mut out, shader);
    out.push_str("@group(2) @binding(0) var<uniform> params: nsh_Params;\n");
    push_shader_map_bindings(&mut out, shader, "transform_uv");
    out.push_str(
        r#"

struct CustomInput {
    world: vec3f,
    normal: vec3f,
    uv: vec2f,
    color: vec4f,
    view_dir: vec3f,
    time: f32,
    eye: vec3f,
    front_facing: bool,
    instance_attrs: vec4f,
}

fn nsh_screen_size() -> vec2f {
    return vec2f(1.0);
}

fn nsh_sample_depth(_uv: vec2f) -> f32 {
    return 1.0;
}

fn nsh_dither_noise(pos: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(pos, vec2f(0.06711056, 0.00583715)))) - 0.5;
}

fn sample_map(uv: vec2f) -> vec4f {
    if (draw.flags.w & 1u) == 0u {
        return vec4f(1.0);
    }
    let safe_uv = select(vec2f(0.0), uv, uv == uv & abs(uv) < vec2f(3.0e38));
    let mapped = transform_uv(safe_uv, draw.uv_repeat_0.xy, draw.uv_xform_albedo);
    return textureSampleLevel(albedo_map, albedo_sampler, mapped, 0.0);
}

fn surface_hook(input: VertexOut, normal: vec3f, front: bool, s: Surface) -> Surface {
    let safe_uv = select(vec2f(0.0), input.uv, input.uv == input.uv & abs(input.uv) < vec2f(3.0e38));
    let view_dir = normalize_or(frame.eye.xyz - input.world, vec3f(0.0, 0.0, 1.0));
    let ci = CustomInput(
        input.world,
        normal,
        safe_uv,
        draw.color * input.color,
        view_dir,
        params.clock.x,
        frame.eye.xyz,
        front,
        vec4f(0.0),
    );
    var out = surface(ci, s);
    if params.clock.y == 0.0 && draw.flags.x == 0u && out.alpha > 0.0 {
        out.alpha = 1.0;
    }
    return out;
}

"#,
    );
    out.push_str(&shader.wgsl);
    out.push_str(
        r#"

struct nsh_FocusOut {
    @location(0) color: vec4f,
    @location(1) focus: vec4f,
}

@fragment
fn nsh_fs_custom(input: VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    var out = shade_main(input, front_facing, grads).out;
    if draw.extra_clip_info.y != 0u {
        out = vec4f(max(out.xyz + vec3f(nsh_dither_noise(input.clip.xy) / 255.0), vec3f(0.0)), out.w);
    }
    return out;
}

@fragment
fn nsh_fs_focus(input: VertexOut, @builtin(front_facing) front_facing: bool) -> nsh_FocusOut {
    let grads = uv_grads_full(input);
    var out = shade_main(input, front_facing, grads).out;
    if draw.extra_clip_info.y != 0u {
        out = vec4f(max(out.xyz + vec3f(nsh_dither_noise(input.clip.xy) / 255.0), vec3f(0.0)), out.w);
    }
    // why: DirectX hands the fragment position's w over as it is, where Metal and Vulkan give its reciprocal.
    let seen = frame.view_projection * vec4f(input.world, 1.0);
    return nsh_FocusOut(out, focus_layer(out.w, seen, frame.lens));
}
"#,
    );
    out
}

fn custom_bindings_wgsl() -> String {
    let shadows = SHADOW_LAYER_FRAME_BYTES / 16 * MAX_LAYERS;
    let lights = LIGHT_BYTES / 16 * MAX_LIGHTS;
    format!(
        r#"struct nsh_Frame {{
    view_projection: mat4x4f,
    eye: vec4f,
    ambient: vec4f,
    sh: array<vec4f, 9>,
    info: vec4u,
    fog: vec4f,
    fog_params: vec4f,
    reflect_clip: vec4f,
    lens: vec4f,
    shadows: array<vec4f, {shadows}>,
    lights: array<vec4f, {lights}>,
    clip_planes: array<vec4f, 4>,
    clip_info: vec4u,
    clip_params: vec4f,
}}

struct nsh_Draw {{
    model: mat4x4f,
    normal: mat4x4f,
    color: vec4f,
    emissive: vec4f,
    surface: vec4f,
    coat: vec4f,
    sheen: vec4f,
    iridescence: vec4f,
    uv_repeat_0: vec4f,
    uv_repeat_1: vec4f,
    uv_xform_albedo: vec4f,
    uv_xform_emissive: vec4f,
    uv_xform_normal: vec4f,
    uv_xform_roughness: vec4f,
    uv_xform_ao: vec4f,
    flags: vec4u,
    clip_plane: vec4f,
    transmission: vec4f,
    attenuation: vec4f,
    aniso: vec4f,
    specular: vec4f,
    dispersion: vec4f,
    triplanar: vec4f,
    subsurface: vec4f,
    extra_clips: array<vec4f, {MAX_CLIP_PLANES}>,
    extra_clip_info: vec4u,
    extra_params: vec4f,
}}

@group(0) @binding(0) var<uniform> nsh_frame: nsh_Frame;
@group(1) @binding(0) var<uniform> nsh_draw: nsh_Draw;
@group(1) @binding(1) var nsh_albedo_map: texture_2d<f32>;
@group(1) @binding(2) var nsh_albedo_sampler: sampler;
"#
    )
}

fn compose_point_wgsl(shader: &ShaderMaterial, attr_names: &[String]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(shader.wgsl.len() + 3072);
    out.push_str(&custom_bindings_wgsl());
    push_params_struct(&mut out, shader);
    out.push_str("@group(2) @binding(0) var<uniform> params: nsh_Params;\n");
    push_shader_map_bindings(&mut out, shader, "nsh_transform_uv");
    out.push_str(
        r#"

struct PointInput {
    uv: vec2f,
    local: vec2f,
    color: vec4f,
    world: vec3f,
    time: f32,
    attrs: vec4f,
"#,
    );
    for name in attr_names {
        let _ = writeln!(out, "    {name}: f32,");
    }
    out.push_str(
        r#"}

struct nsh_VertexIn {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) color: vec4f,
    @location(4) bary: vec3f,
    @location(13) uv1: vec2f,
}

struct nsh_VertexOut {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(perspective, centroid) world: vec3f,
    @location(1) @interpolate(perspective, centroid) normal: vec3f,
    @location(2) @interpolate(perspective, centroid) uv: vec2f,
    @location(3) @interpolate(perspective, centroid) color: vec4f,
    @location(4) @interpolate(perspective, centroid) attrs: vec4f,
}

fn normalize_or(value: vec3f, fallback: vec3f) -> vec3f {
    let length_squared = dot(value, value);
    if length_squared > 1e-20 && length_squared < 3.0e38 {
        return value * inverseSqrt(length_squared);
    }
    return fallback;
}

fn nsh_transform_uv(safe_uv: vec2f, repeat: vec2f, xform: vec4f) -> vec2f {
    let scaled = safe_uv * repeat;
    if xform.x == 0.0 && xform.y == 0.0 && xform.z == 1.0 && xform.w == 0.0 {
        return scaled;
    }
    return vec2f(
        scaled.x * xform.z - scaled.y * xform.w + xform.x,
        scaled.x * xform.w + scaled.y * xform.z + xform.y,
    );
}

fn sample_map(uv: vec2f) -> vec4f {
    if (nsh_draw.flags.w & 1u) == 0u {
        return vec4f(1.0);
    }
    let safe_uv = select(vec2f(0.0), uv, uv == uv & abs(uv) < vec2f(3.0e38));
    let mapped = nsh_transform_uv(safe_uv, nsh_draw.uv_repeat_0.xy, nsh_draw.uv_xform_albedo);
    return textureSampleLevel(nsh_albedo_map, nsh_albedo_sampler, mapped, 0.0);
}

fn nsh_screen_size() -> vec2f {
    return vec2f(1.0);
}

fn nsh_sample_depth(_uv: vec2f) -> f32 {
    return 1.0;
}

fn nsh_dither_noise(pos: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(pos, vec2f(0.06711056, 0.00583715)))) - 0.5;
}

fn nsh_clipped_by_scene(world: vec3f) -> bool {
    if (nsh_draw.flags.w & 1024u) != 0u && dot(nsh_draw.clip_plane.xyz, world) + nsh_draw.clip_plane.w < 0.0 {
        return true;
    }
    let extra_count = min(nsh_draw.extra_clip_info.x, 4u);
    for (var i = 0u; i < extra_count; i = i + 1u) {
        let p = nsh_draw.extra_clips[i];
        if dot(p.xyz, world) + p.w < 0.0 {
            return true;
        }
    }
    let global_count = min(nsh_frame.clip_info.x, 4u);
    for (var i = 0u; i < global_count; i = i + 1u) {
        let p = nsh_frame.clip_planes[i];
        if dot(p.xyz, world) + p.w < 0.0 {
            return true;
        }
    }
    return dot(nsh_frame.reflect_clip.xyz, nsh_frame.reflect_clip.xyz) > 0.0
        && dot(nsh_frame.reflect_clip.xyz, world) + nsh_frame.reflect_clip.w < 0.0;
}

fn nsh_fog_amount(world: vec3f) -> f32 {
    let d = distance(world, nsh_frame.eye.xyz);
    if nsh_frame.fog.w == 1.0 {
        return clamp((d - nsh_frame.fog_params.x) / max(nsh_frame.fog_params.y - nsh_frame.fog_params.x, 1e-6), 0.0, 1.0);
    }
    if nsh_frame.fog.w == 2.0 {
        let depth = nsh_frame.fog_params.z * d;
        return 1.0 - exp(-depth * depth);
    }
    let density = nsh_frame.fog_params.x;
    if density <= 0.0 || d <= 0.0 {
        return 0.0;
    }
    let base_y = nsh_frame.fog_params.y;
    let falloff = nsh_frame.fog_params.z;
    let min_h = clamp(falloff * (min(nsh_frame.eye.y, world.y) - base_y), -60.0, 60.0);
    let abs_k = falloff * abs(world.y - nsh_frame.eye.y);
    var factor = 1.0 - 0.5 * abs_k;
    if abs_k >= 1e-4 {
        factor = (1.0 - exp(-min(abs_k, 60.0))) / abs_k;
    }
    let optical = max(density * d * exp(-min_h) * factor, 0.0);
    return clamp(1.0 - exp(-optical), 0.0, 1.0);
}

fn nsh_vs_point(vertex: nsh_VertexIn) -> nsh_VertexOut {
    var out: nsh_VertexOut;
    let world = nsh_draw.model * vec4f(vertex.position, 1.0);
    let normal_matrix = mat3x3f(nsh_draw.normal[0].xyz, nsh_draw.normal[1].xyz, nsh_draw.normal[2].xyz);
    out.clip = nsh_frame.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize_or(normal_matrix * vertex.normal, vec3f(0.0, 1.0, 0.0));
    out.uv = vertex.uv;
    out.color = vertex.color;
    out.attrs = vec4f(vertex.bary.x, vertex.bary.y, vertex.bary.z, vertex.uv1.x);
    return out;
}

@vertex
fn nsh_vs_main(vertex: nsh_VertexIn) -> nsh_VertexOut {
    return nsh_vs_point(vertex);
}

@vertex
fn nsh_vs_instanced(vertex: nsh_VertexIn) -> nsh_VertexOut {
    return nsh_vs_point(vertex);
}

"#,
    );
    out.push_str(&shader.wgsl);
    out.push_str(
        r#"

fn nsh_shade(input: nsh_VertexOut, _front_facing: bool) -> vec4f {
    if nsh_clipped_by_scene(input.world) {
        discard;
    }
    let safe_uv = select(vec2f(0.0), input.uv, input.uv == input.uv & abs(input.uv) < vec2f(3.0e38));
    let local = vec2f(safe_uv.x * 2.0 - 1.0, 1.0 - safe_uv.y * 2.0);
    let pi = PointInput(
        safe_uv,
        local,
        nsh_draw.color * input.color,
        input.world,
        params.clock.x,
        input.attrs,
"#,
    );
    for (slot, _) in attr_names.iter().enumerate() {
        let comp = ["x", "y", "z", "w"][slot];
        let _ = writeln!(out, "        input.attrs.{comp},");
    }
    out.push_str(
        r#"    );
    let out = shade_point(pi);
    var rgb = out.xyz;
    if nsh_frame.fog.w > 0.0 {
        rgb = mix(rgb, nsh_frame.fog.xyz, nsh_fog_amount(input.world));
    }
    let alpha = clamp(out.w, 0.0, 1.0);
    if alpha <= 0.0 {
        discard;
    }
    return vec4f(rgb * alpha, alpha);
}

@fragment
fn nsh_fs_custom(input: nsh_VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    return nsh_shade(input, front_facing);
}

"#,
    );
    let scene = include_str!("scene.wgsl");
    let slice = scene.find("fn focus_layer(").zip(scene.find("fn sample_behind("));
    if let Some((start, end)) = slice {
        out.push_str(&scene[start..end].replace("focus_layer(", "nsh_focus_layer("));
    }
    out.push_str(
        r#"struct nsh_FocusOut {
    @location(0) color: vec4f,
    @location(1) focus: vec4f,
}

@fragment
fn nsh_fs_focus(input: nsh_VertexOut, @builtin(front_facing) front_facing: bool) -> nsh_FocusOut {
    let out = nsh_shade(input, front_facing);
    let seen = nsh_frame.view_projection * vec4f(input.world, 1.0);
    return nsh_FocusOut(out, nsh_focus_layer(out.w, seen, nsh_frame.lens));
}
"#,
    );
    out
}

fn compose_custom_wgsl(shader: &ShaderMaterial) -> String {
    if shader.surface {
        return compose_surface_wgsl(shader);
    }
    if let Some(point_attrs) = &shader.point_attrs {
        return compose_point_wgsl(shader, point_attrs);
    }
    let mut out = String::with_capacity(shader.wgsl.len() + 3072);
    out.push_str(&custom_bindings_wgsl());
    push_params_struct(&mut out, shader);
    out.push_str("@group(2) @binding(0) var<uniform> params: nsh_Params;\n");
    push_shader_map_bindings(&mut out, shader, "nsh_transform_uv");
    out.push_str(
        r#"

struct CustomInput {
    world: vec3f,
    normal: vec3f,
    uv: vec2f,
    color: vec4f,
    view_dir: vec3f,
    time: f32,
    eye: vec3f,
    front_facing: bool,
    instance_attrs: vec4f,
}

struct nsh_VertexIn {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) color: vec4f,
    @location(4) bary: vec3f,
}

struct nsh_InstanceIn {
    @location(5) m0: vec4f,
    @location(6) m1: vec4f,
    @location(7) m2: vec4f,
    @location(8) m3: vec4f,
    @location(9) n0: vec3f,
    @location(10) n1: vec3f,
    @location(11) n2: vec3f,
    @location(12) color: vec4f,
}

struct nsh_VertexOut {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(perspective, centroid) world: vec3f,
    @location(1) @interpolate(perspective, centroid) normal: vec3f,
    @location(2) @interpolate(perspective, centroid) uv: vec2f,
    @location(3) @interpolate(perspective, centroid) color: vec4f,
    @location(4) bary: vec3f,
}

fn normalize_or(value: vec3f, fallback: vec3f) -> vec3f {
    let length_squared = dot(value, value);
    if length_squared > 1e-20 && length_squared < 3.0e38 {
        return value * inverseSqrt(length_squared);
    }
    return fallback;
}

fn nsh_transform_uv(safe_uv: vec2f, repeat: vec2f, xform: vec4f) -> vec2f {
    let scaled = safe_uv * repeat;
    if xform.x == 0.0 && xform.y == 0.0 && xform.z == 1.0 && xform.w == 0.0 {
        return scaled;
    }
    return vec2f(
        scaled.x * xform.z - scaled.y * xform.w + xform.x,
        scaled.x * xform.w + scaled.y * xform.z + xform.y,
    );
}

fn sample_map(uv: vec2f) -> vec4f {
    if (nsh_draw.flags.w & 1u) == 0u {
        return vec4f(1.0);
    }
    let safe_uv = select(vec2f(0.0), uv, uv == uv & abs(uv) < vec2f(3.0e38));
    let mapped = nsh_transform_uv(safe_uv, nsh_draw.uv_repeat_0.xy, nsh_draw.uv_xform_albedo);
    return textureSampleLevel(nsh_albedo_map, nsh_albedo_sampler, mapped, 0.0);
}

fn nsh_screen_size() -> vec2f {
    return vec2f(1.0);
}

fn nsh_sample_depth(_uv: vec2f) -> f32 {
    return 1.0;
}

fn nsh_dither_noise(pos: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(pos, vec2f(0.06711056, 0.00583715)))) - 0.5;
}

fn nsh_clipped_by_scene(world: vec3f) -> bool {
    if (nsh_draw.flags.w & 1024u) != 0u && dot(nsh_draw.clip_plane.xyz, world) + nsh_draw.clip_plane.w < 0.0 {
        return true;
    }
    let extra_count = min(nsh_draw.extra_clip_info.x, 4u);
    for (var i = 0u; i < extra_count; i = i + 1u) {
        let p = nsh_draw.extra_clips[i];
        if dot(p.xyz, world) + p.w < 0.0 {
            return true;
        }
    }
    let global_count = min(nsh_frame.clip_info.x, 4u);
    for (var i = 0u; i < global_count; i = i + 1u) {
        let p = nsh_frame.clip_planes[i];
        if dot(p.xyz, world) + p.w < 0.0 {
            return true;
        }
    }
    return dot(nsh_frame.reflect_clip.xyz, nsh_frame.reflect_clip.xyz) > 0.0
        && dot(nsh_frame.reflect_clip.xyz, world) + nsh_frame.reflect_clip.w < 0.0;
}

fn nsh_fog_amount(world: vec3f) -> f32 {
    let d = distance(world, nsh_frame.eye.xyz);
    if nsh_frame.fog.w == 1.0 {
        return clamp((d - nsh_frame.fog_params.x) / max(nsh_frame.fog_params.y - nsh_frame.fog_params.x, 1e-6), 0.0, 1.0);
    }
    if nsh_frame.fog.w == 2.0 {
        let depth = nsh_frame.fog_params.z * d;
        return 1.0 - exp(-depth * depth);
    }
    let density = nsh_frame.fog_params.x;
    if density <= 0.0 || d <= 0.0 {
        return 0.0;
    }
    let base_y = nsh_frame.fog_params.y;
    let falloff = nsh_frame.fog_params.z;
    let min_h = clamp(falloff * (min(nsh_frame.eye.y, world.y) - base_y), -60.0, 60.0);
    let abs_k = falloff * abs(world.y - nsh_frame.eye.y);
    var factor = 1.0 - 0.5 * abs_k;
    if abs_k >= 1e-4 {
        factor = (1.0 - exp(-min(abs_k, 60.0))) / abs_k;
    }
    let optical = max(density * d * exp(-min_h) * factor, 0.0);
    return clamp(1.0 - exp(-optical), 0.0, 1.0);
}

fn nsh_edge_distance(weight: f32) -> f32 {
    let gradient = length(vec2f(dpdx(weight), dpdy(weight)));
    return weight / max(gradient, 1e-8);
}

"#,
    );
    if let Some(vertex_wgsl) = &shader.vertex_wgsl {
        out.push_str(
            r#"struct VertexInput {
    position: vec3f,
    normal: vec3f,
    uv: vec2f,
    color: vec4f,
    time: f32,
}

struct VertexOutput {
    position: vec3f,
    normal: vec3f,
}

struct nsh_Layer {
    view_projection: mat4x4f,
}

struct nsh_ShadowOut {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(perspective, centroid) world: vec3f,
}

@group(0) @binding(0) var<uniform> nsh_layer: nsh_Layer;

"#,
        );
        out.push_str(vertex_wgsl);
        out.push_str(
            r#"

@vertex
fn nsh_vs_shadow(vertex: nsh_VertexIn) -> nsh_ShadowOut {
    let nsh_vi = VertexInput(vertex.position, vertex.normal, vertex.uv, vertex.color, params.clock.x);
    let world = nsh_draw.model * vec4f(displace_vertex(nsh_vi).position, 1.0);
    return nsh_ShadowOut(nsh_layer.view_projection * world, world.xyz);
}

@vertex
fn nsh_vs_shadow_instanced(vertex: nsh_VertexIn, inst: nsh_InstanceIn) -> nsh_ShadowOut {
    let color = vertex.color * inst.color;
    let nsh_vi = VertexInput(vertex.position, vertex.normal, vertex.uv, color, params.clock.x);
    let model = mat4x4f(inst.m0, inst.m1, inst.m2, inst.m3);
    let world = model * vec4f(displace_vertex(nsh_vi).position, 1.0);
    return nsh_ShadowOut(nsh_layer.view_projection * world, world.xyz);
}

@vertex
fn nsh_vs_main(vertex: nsh_VertexIn) -> nsh_VertexOut {
    var out: nsh_VertexOut;
    let nsh_vi = VertexInput(vertex.position, vertex.normal, vertex.uv, vertex.color, params.clock.x);
    let nsh_vo = displace_vertex(nsh_vi);
    let world = nsh_draw.model * vec4f(nsh_vo.position, 1.0);
    let normal_matrix = mat3x3f(nsh_draw.normal[0].xyz, nsh_draw.normal[1].xyz, nsh_draw.normal[2].xyz);
    out.clip = nsh_frame.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize_or(normal_matrix * nsh_vo.normal, vec3f(0.0, 1.0, 0.0));
    out.uv = vertex.uv;
    out.color = vertex.color;
    out.bary = vertex.bary;
    return out;
}

@vertex
fn nsh_vs_instanced(vertex: nsh_VertexIn, inst: nsh_InstanceIn) -> nsh_VertexOut {
    var out: nsh_VertexOut;
    let nsh_color = vertex.color * inst.color;
    let nsh_vi = VertexInput(vertex.position, vertex.normal, vertex.uv, nsh_color, params.clock.x);
    let nsh_vo = displace_vertex(nsh_vi);
    let model = mat4x4f(inst.m0, inst.m1, inst.m2, inst.m3);
    let world = model * vec4f(nsh_vo.position, 1.0);
    let normal_matrix = mat3x3f(inst.n0, inst.n1, inst.n2);
    out.clip = nsh_frame.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize_or(normal_matrix * nsh_vo.normal, vec3f(0.0, 1.0, 0.0));
    out.uv = vertex.uv;
    out.color = nsh_color;
    out.bary = vertex.bary;
    return out;
}

"#,
        );
    } else {
        out.push_str(
            r#"@vertex
fn nsh_vs_main(vertex: nsh_VertexIn) -> nsh_VertexOut {
    var out: nsh_VertexOut;
    let world = nsh_draw.model * vec4f(vertex.position, 1.0);
    let normal_matrix = mat3x3f(nsh_draw.normal[0].xyz, nsh_draw.normal[1].xyz, nsh_draw.normal[2].xyz);
    out.clip = nsh_frame.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize_or(normal_matrix * vertex.normal, vec3f(0.0, 1.0, 0.0));
    out.uv = vertex.uv;
    out.color = vertex.color;
    out.bary = vertex.bary;
    return out;
}

@vertex
fn nsh_vs_instanced(vertex: nsh_VertexIn, inst: nsh_InstanceIn) -> nsh_VertexOut {
    var out: nsh_VertexOut;
    let model = mat4x4f(inst.m0, inst.m1, inst.m2, inst.m3);
    let world = model * vec4f(vertex.position, 1.0);
    let normal_matrix = mat3x3f(inst.n0, inst.n1, inst.n2);
    out.clip = nsh_frame.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize_or(normal_matrix * vertex.normal, vec3f(0.0, 1.0, 0.0));
    out.uv = vertex.uv;
    out.color = vertex.color * inst.color;
    out.bary = vertex.bary;
    return out;
}

"#,
        );
    }
    out.push_str(&shader.wgsl);
    out.push_str(
        r#"

fn nsh_shade(input: nsh_VertexOut, front_facing: bool) -> vec4f {
    let wireframe = nsh_draw.flags.y != 0u;
    if wireframe {
        let edges = vec3f(
            nsh_edge_distance(input.bary.x),
            nsh_edge_distance(input.bary.y),
            nsh_edge_distance(input.bary.z),
        );
        if all(edges >= vec3f(1.0)) {
            discard;
        }
    }
    if nsh_clipped_by_scene(input.world) {
        discard;
    }
    let double_sided = nsh_draw.flags.z != 0u;
    let mirrored = (nsh_draw.flags.w & 2u) != 0u;
    let back = front_facing == mirrored;
    if back && !double_sided {
        discard;
    }
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if back && double_sided {
        normal = -normal;
    }
    let safe_uv = select(vec2f(0.0), input.uv, input.uv == input.uv & abs(input.uv) < vec2f(3.0e38));
    let view_dir = normalize_or(nsh_frame.eye.xyz - input.world, vec3f(0.0, 0.0, 1.0));
    let ci = CustomInput(
        input.world,
        normal,
        safe_uv,
        nsh_draw.color * input.color,
        view_dir,
        params.clock.x,
        nsh_frame.eye.xyz,
        !back,
        vec4f(0.0),
    );
    let out = shade_custom(ci);
    var rgb = out.xyz;
    if nsh_frame.fog.w > 0.0 {
        rgb = mix(rgb, nsh_frame.fog.xyz, nsh_fog_amount(input.world));
    }
    if nsh_draw.extra_clip_info.y != 0u {
        rgb = max(rgb + vec3f(nsh_dither_noise(input.clip.xy) / 255.0), vec3f(0.0));
    }
    if params.clock.y == 0.0 {
        return vec4f(rgb, 1.0);
    }
    let alpha = clamp(out.w, 0.0, 1.0);
    if alpha <= 0.0 {
        return vec4f(0.0);
    }
    return vec4f(rgb * alpha, alpha);
}

@fragment
fn nsh_fs_custom(input: nsh_VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    return nsh_shade(input, front_facing);
}

"#,
    );
    static FOCUS_LAYER_WGSL: OnceLock<String> = OnceLock::new();
    let layer = FOCUS_LAYER_WGSL.get_or_init(|| {
        let scene = include_str!("scene.wgsl");
        let slice = scene.find("fn focus_layer(").zip(scene.find("fn sample_behind("));
        slice.map_or("", |(start, end)| &scene[start..end]).replace("focus_layer(", "nsh_focus_layer(")
    });
    out.push_str(layer);
    out.push_str(
        r#"struct nsh_FocusOut {
    @location(0) color: vec4f,
    @location(1) focus: vec4f,
}

@fragment
fn nsh_fs_focus(input: nsh_VertexOut, @builtin(front_facing) front_facing: bool) -> nsh_FocusOut {
    let out = nsh_shade(input, front_facing);
    // why: DirectX hands the fragment position's w over as it is, where Metal and Vulkan give its reciprocal.
    let seen = nsh_frame.view_projection * vec4f(input.world, 1.0);
    return nsh_FocusOut(out, nsh_focus_layer(out.w, seen, nsh_frame.lens));
}
"#,
    );
    push_side_entry(&mut out, shader.side_targets);
    out
}

fn push_side_entry(out: &mut String, count: u8) {
    use std::fmt::Write as _;
    if count == 0 {
        return;
    }
    out.push_str("struct nsh_SidesOut {\n");
    for index in 0..count {
        let _ = writeln!(out, "    @location({index}) side_{index}: vec4f,");
    }
    out.push_str(
        r#"}

@fragment
fn nsh_fs_sides(input: nsh_VertexOut, @builtin(front_facing) front_facing: bool) -> nsh_SidesOut {
    _ = nsh_shade(input, front_facing);
    var out: nsh_SidesOut;
"#,
    );
    for index in 0..count {
        let _ = writeln!(out, "    out.side_{index} = sides[{index}];");
    }
    out.push_str("    return out;\n}\n");
}

fn side_targets(limits: &wgpu::Limits) -> usize {
    let pixel_bytes = RADIANCE.target_pixel_byte_cost().unwrap_or(8);
    let room = limits.max_color_attachments.min(limits.max_color_attachment_bytes_per_sample / pixel_bytes);
    (room as usize).clamp(1, MAX_SIDE_TARGETS)
}

impl ContactSlot {
    fn new(renderer: &GpuRenderer, side: u32) -> Self {
        let device = &renderer.device;
        let uniform = |label: &str, size: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let map = || {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("supermotion-3d contact map"),
                    size: extent(side, side),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: CONTACT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let layer_buffer = uniform("supermotion-3d contact layer", SHADOW_LAYER_BYTES);
        let blur_buffers = [(); 2].map(|()| uniform("supermotion-3d contact blur", CONTACT_BLUR_BYTES));
        let depth = depth_target(device, "supermotion-3d contact depth", side, side, 1, true, false, DEPTH);
        let (across, along) = (map(), map());
        let layer_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d contact layer"),
            layout: &renderer.shadow_frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &layer_buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(SHADOW_LAYER_BYTES),
                }),
            }],
        });
        let blur_groups = [(0, 1, &depth), (1, 2, &across)].map(|(step, binding, source)| {
            let entries: Vec<wgpu::BindGroupEntry<'_>> = if renderer.supports_immediates(CONTACT_BLUR_BYTES as usize) {
                vec![wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(source) }]
            } else {
                vec![
                    wgpu::BindGroupEntry { binding: 0, resource: blur_buffers[step].as_entire_binding() },
                    wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(source) },
                ]
            };
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("supermotion-3d contact blur"),
                layout: &renderer.contact_layouts[step],
                entries: &entries,
            })
        });
        let map_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d contact map"),
            layout: &renderer.transmission_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&along) },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&renderer.transmission_sampler),
                },
            ],
        });
        Self { side, layer_buffer, blur_buffers, depth, across, along, layer_group, blur_groups, map_group }
    }
}

impl Lane {
    // why: wgpu bind groups retain uploaded GPU textures until dropped, so per-frame texture churn fills VRAM.
    fn forget_gone_textures(&mut self) {
        fn all_live(held: &[Option<Weak<Texture>>]) -> bool {
            held.iter().flatten().all(|texture| texture.strong_count() > 0)
        }
        self.draw_groups.retain(|_, (held, _, _)| all_live(held));
        self.shader_groups.retain(|_, (held, _)| all_live(held));
    }

    fn accum_view(&mut self, device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
        if self.accums.len() >= MAX_TARGETS && !self.accums.contains_key(&size) {
            self.accums.clear();
            self.bloom_passes.clear();
            self.accum_tone_groups.clear();
        }
        self.accums
            .entry(size)
            .or_insert_with(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d accum radiance"),
                        size: extent(size.0, size.1),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: RADIANCE,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    fn accum_tone_group(
        &mut self,
        renderer: &GpuRenderer,
        size: (u32, u32),
        glow_key: Option<GlowKey>,
        accum: &wgpu::TextureView,
        glow: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let key = (size, glow_key);
        if let Some(group) = self.accum_tone_groups.get(&key) {
            return group.clone();
        }
        let buffer = (!renderer.supports_immediates(TONE_BYTES)).then(|| self.tone_buffer(&renderer.device).clone());
        let entries: Vec<wgpu::BindGroupEntry<'_>> = if let Some(buffer) = &buffer {
            vec![
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(accum) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(glow) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
            ]
        } else {
            vec![
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(accum) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(glow) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
            ]
        };
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d tone"),
            layout: &renderer.tone_layout,
            entries: &entries,
        });
        self.accum_tone_groups.insert(key, group.clone());
        group
    }

    fn glows(&mut self, renderer: &GpuRenderer, (size, halvings): GlowKey) -> Vec<[wgpu::TextureView; 2]> {
        if self.glows.len() >= MAX_TARGETS && !self.glows.contains_key(&size) {
            self.glows.clear();
            self.bloom_passes.clear();
            self.tone_groups.clear();
            self.accum_tone_groups.clear();
        }
        let levels = self.glows.entry(size).or_default();
        while levels.len() <= halvings {
            let (width, height) = (0..levels.len()).fold(size, |size, _| halved(size));
            let format = if levels.is_empty() { renderer.glow_format } else { RADIANCE };
            levels.push([0, 1].map(|_| {
                renderer
                    .device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d glow"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            }));
        }
        levels[..=halvings].to_vec()
    }

    fn transmission(&mut self, renderer: &GpuRenderer, size: (u32, u32), levels: u32) -> TransmissionCache {
        if let Some(cached) = &self.transmission
            && cached.size == size
            && cached.levels.len() == levels as usize
        {
            return cached.clone();
        }
        let cached = build_snapshot_cache(renderer, size, levels);
        self.transmission = Some(cached.clone());
        cached
    }

    fn down_rad(&mut self, device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
        if self.down_rads.len() >= MAX_TARGETS && !self.down_rads.contains_key(&(width, height)) {
            self.down_rads.clear();
            self.down_bright_groups.clear();
            self.tone_groups.clear();
        }
        self.down_rads
            .entry((width, height))
            .or_insert_with(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d down rad"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: RADIANCE,
                        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    fn bright_storage(&mut self, device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
        if self.bright_storages.len() >= MAX_TARGETS && !self.bright_storages.contains_key(&(width, height)) {
            self.bright_storages.clear();
            self.down_bright_groups.clear();
            self.bloom_passes.clear();
        }
        self.bright_storages
            .entry((width, height))
            .or_insert_with(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d bright storage"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: RADIANCE,
                        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    fn down_bright_buffer(&mut self, device: &wgpu::Device) -> &wgpu::Buffer {
        self.down_bright_buffer.get_or_insert_with(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d down bright"),
                size: DOWN_BRIGHT_BYTES as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
    }

    fn ray_radiance(&mut self, device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
        if self.ray_radiances.len() >= MAX_TARGETS && !self.ray_radiances.contains_key(&(width, height)) {
            self.ray_radiances.clear();
        }
        self.ray_radiances
            .entry((width, height))
            .or_insert_with(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d god rays"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: RADIANCE,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    fn dof_radiance(&mut self, device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
        if self.dof_radiances.len() >= MAX_TARGETS && !self.dof_radiances.contains_key(&(width, height)) {
            self.dof_radiances.clear();
            self.dof_groups.clear();
            self.dof_upsample_single_groups.clear();
            self.dof_upsample_layered_groups.clear();
            self.bloom_passes.clear();
            self.down_bright_groups.clear();
            self.tone_groups.clear();
        }
        self.dof_radiances
            .entry((width, height))
            .or_insert_with(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d dof radiance"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: RADIANCE,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    fn dof_coarse_radiance(&mut self, device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
        if self.dof_coarse_radiances.len() >= MAX_TARGETS && !self.dof_coarse_radiances.contains_key(&(width, height)) {
            self.dof_coarse_radiances.clear();
            self.dof_upsample_single_groups.clear();
            self.dof_upsample_layered_groups.clear();
        }
        self.dof_coarse_radiances
            .entry((width, height))
            .or_insert_with(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d dof coarse radiance"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: RADIANCE,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    fn dof_focus_map(&mut self, device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
        if self.dof_focus_maps.len() >= MAX_TARGETS && !self.dof_focus_maps.contains_key(&(width, height)) {
            self.dof_focus_maps.clear();
            self.dof_layered_groups.clear();
            self.dof_upsample_layered_groups.clear();
        }
        self.dof_focus_maps
            .entry((width, height))
            .or_insert_with(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d dof focus"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rg16Float,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    fn dof_buffer(&mut self, device: &wgpu::Device) -> &wgpu::Buffer {
        self.dof_buffer.get_or_insert_with(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d dof"),
                size: DOF_BYTES as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
    }

    fn focus_layers(&mut self, device: &wgpu::Device, key: (u32, u32, u32)) -> FocusLayers {
        if let Some((held, layers)) = &self.focus_layers
            && *held == key
        {
            return layers.clone();
        }
        let layers = FocusLayers::new(device, key, "supermotion-3d focus");
        self.dof_groups.retain(|(_, layered, _), _| !layered);
        self.focus_layers = Some((key, layers.clone()));
        layers
    }

    fn side_layers(&mut self, device: &wgpu::Device, key: (u32, u32, u32), count: usize) -> Vec<FocusLayers> {
        if count == 0 {
            return Vec::new();
        }
        self.side_layers = self.side_layers.take().filter(|(held, _)| *held == key);
        let (_, layers) = self.side_layers.get_or_insert_with(|| (key, Vec::new()));
        while layers.len() < count {
            layers.push(FocusLayers::new(device, key, "supermotion-3d side output"));
        }
        layers[..count].to_vec()
    }

    fn dof_group(
        &mut self,
        renderer: &GpuRenderer,
        key: DofGroupKey,
        radiance: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        layers: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        if let Some(group) = self.dof_groups.get(&key) {
            return group.clone();
        }
        let buffer = self.dof_buffer(&renderer.device).clone();
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d dof"),
            layout: &renderer.dof_single_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(radiance) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(depth) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(layers) },
            ],
        });
        self.dof_groups.insert(key, group.clone());
        group
    }

    fn dof_layered_group(
        &mut self,
        renderer: &GpuRenderer,
        key: DofLayeredGroupKey,
        radiance: &wgpu::TextureView,
        focus_map: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        if let Some(group) = self.dof_layered_groups.get(&key) {
            return group.clone();
        }
        let buffer = self.dof_buffer(&renderer.device).clone();
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d dof layered"),
            layout: &renderer.dof_layered_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(radiance) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(focus_map) },
            ],
        });
        self.dof_layered_groups.insert(key, group.clone());
        group
    }

    fn dof_upsample_single_group(
        &mut self,
        renderer: &GpuRenderer,
        key: DofLayeredGroupKey,
        radiance: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        coarse: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        if let Some(group) = self.dof_upsample_single_groups.get(&key) {
            return group.clone();
        }
        let buffer = self.dof_buffer(&renderer.device).clone();
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d dof upsample"),
            layout: &renderer.dof_upsample_single_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(radiance) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(depth) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(coarse) },
            ],
        });
        self.dof_upsample_single_groups.insert(key, group.clone());
        group
    }

    fn dof_upsample_layered_group(
        &mut self,
        renderer: &GpuRenderer,
        key: DofLayeredGroupKey,
        radiance: &wgpu::TextureView,
        focus_map: &wgpu::TextureView,
        coarse: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        if let Some(group) = self.dof_upsample_layered_groups.get(&key) {
            return group.clone();
        }
        let buffer = self.dof_buffer(&renderer.device).clone();
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d dof upsample layered"),
            layout: &renderer.dof_upsample_layered_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(radiance) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(focus_map) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(coarse) },
            ],
        });
        self.dof_upsample_layered_groups.insert(key, group.clone());
        group
    }

    fn down_bright_group(
        &mut self,
        renderer: &GpuRenderer,
        layout: &wgpu::BindGroupLayout,
        target_key: (u32, u32, u32),
        radiance_source: u8,
        radiance: &wgpu::TextureView,
        down_rad: &wgpu::TextureView,
        bright_storage: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let key = (target_key.0, target_key.1, target_key.2, radiance_source);
        if let Some(group) = self.down_bright_groups.get(&key) {
            return group.clone();
        }
        let buffer = (!renderer.supports_immediates(DOWN_BRIGHT_BYTES))
            .then(|| self.down_bright_buffer(&renderer.device).clone());
        let entries: Vec<wgpu::BindGroupEntry<'_>> = if let Some(buffer) = &buffer {
            vec![
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(radiance) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(down_rad) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(bright_storage) },
            ]
        } else {
            vec![
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(radiance) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(down_rad) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(bright_storage) },
            ]
        };
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d down bright"),
            layout,
            entries: &entries,
        });
        self.down_bright_groups.insert(key, group.clone());
        group
    }

    fn shadow_maps(&mut self, device: &wgpu::Device, layers: u32, size: u32) -> &ShadowMaps {
        if !self.shadow_maps.as_ref().is_some_and(|maps| maps.layers >= layers && maps.size == size) {
            let (texture, array) = shadow_array(device, "supermotion-3d shadow map", size, layers);
            self.shadow_maps = Some(ShadowMaps { layers, size, texture, array, views: Vec::new() });
            self.shadow_layer_keys.clear();
            self.frame_group_shadowed = None;
        }
        let maps = self.shadow_maps.as_mut().expect("shadow maps allocated");
        while maps.views.len() < layers as usize {
            let base_array_layer = maps.views.len() as u32;
            maps.views.push(maps.texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                base_array_layer,
                array_layer_count: Some(1),
                ..Default::default()
            }));
        }
        maps
    }

    fn point_shadow_maps(&mut self, device: &wgpu::Device, layers: u32, size: u32) -> &ShadowMaps {
        if !self.point_shadow_maps.as_ref().is_some_and(|maps| maps.layers >= layers && maps.size == size) {
            let (texture, array) = shadow_array(device, "supermotion-3d point shadow map", size, layers);
            self.point_shadow_maps = Some(ShadowMaps { layers, size, texture, array, views: Vec::new() });
            self.point_shadow_layer_keys.clear();
            self.frame_group_shadowed = None;
        }
        let maps = self.point_shadow_maps.as_mut().expect("point shadow maps allocated");
        while maps.views.len() < layers as usize {
            let base_array_layer = maps.views.len() as u32;
            maps.views.push(maps.texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                base_array_layer,
                array_layer_count: Some(1),
                ..Default::default()
            }));
        }
        maps
    }

    fn targets(
        &mut self,
        device: &wgpu::Device,
        key: (u32, u32, u32),
        split: bool,
        depth_read: bool,
        has_stencil: bool,
        copies_depth: bool,
    ) -> Targets {
        let (width, height, samples) = key;
        if !self.targets.contains_key(&key) {
            if self.targets.len() >= MAX_TARGETS {
                self.targets.clear();
                self.dof_groups.clear();
                self.dof_layered_groups.clear();
                self.dof_upsample_single_groups.clear();
                self.dof_upsample_layered_groups.clear();
                self.bloom_passes.clear();
                self.down_bright_groups.clear();
                self.ssao_depth_groups.clear();
                self.ssao_occ_groups.clear();
                self.ssao_blur_groups.clear();
                self.ssr_groups.clear();
                self.tone_groups.clear();
            }
            let radiance = device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("supermotion-3d radiance"),
                    size: extent(width, height),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: RADIANCE,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default());
            self.targets.insert(
                key,
                TargetEntry {
                    radiance,
                    multisampled_transient: None,
                    multisampled_retained: None,
                    depth_transient: None,
                    depth_retained: None,
                    depth_stencil: None,
                    depth_copy: None,
                    sampled_with_stencil: false,
                },
            );
        }
        let entry = self.targets.get_mut(&key).expect("target entry inserted");
        let color_ms = |usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("supermotion-3d multisampled radiance"),
                    size: extent(width, height),
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format: RADIANCE,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let multisampled = (samples > 1).then(|| {
            if split {
                entry
                    .multisampled_retained
                    .get_or_insert_with(|| color_ms(wgpu::TextureUsages::RENDER_ATTACHMENT))
                    .clone()
            } else {
                entry
                    .multisampled_transient
                    .get_or_insert_with(|| {
                        color_ms(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT_ATTACHMENT)
                    })
                    .clone()
            }
        });
        if depth_read && entry.sampled_with_stencil != has_stencil {
            entry.sampled_with_stencil = has_stencil;
            self.dof_groups.clear();
            self.dof_upsample_single_groups.clear();
            self.ssao_depth_groups.clear();
            self.ssao_occ_groups.clear();
            self.ssao_blur_groups.clear();
            self.ssr_groups.clear();
        }
        let (depth, sampled_depth) = if has_stencil {
            entry
                .depth_stencil
                .get_or_insert_with(|| {
                    let label = "supermotion-3d depth stencil";
                    let depth = depth_target(device, label, width, height, samples, true, false, DEPTH_STENCIL);
                    let sampled = depth.texture().create_view(&wgpu::TextureViewDescriptor {
                        aspect: wgpu::TextureAspect::DepthOnly,
                        ..Default::default()
                    });
                    (depth, sampled)
                })
                .clone()
        } else {
            let depth = if split || depth_read {
                entry.depth_retained.get_or_insert_with(|| {
                    depth_target(device, "supermotion-3d depth", width, height, samples, true, false, DEPTH)
                })
            } else {
                entry.depth_transient.get_or_insert_with(|| {
                    depth_target(device, "supermotion-3d depth", width, height, samples, false, true, DEPTH)
                })
            };
            (depth.clone(), depth.clone())
        };
        let copied_depth = copies_depth.then(|| {
            let format = depth.texture().format();
            let held = entry.depth_copy.take().filter(|copy| copy.texture().format() == format);
            let view = held.unwrap_or_else(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d opaque depth"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: samples,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        // why: WebGPU rejects a multisampled texture that cannot be a render attachment.
                        usage: wgpu::TextureUsages::COPY_DST
                            | wgpu::TextureUsages::TEXTURE_BINDING
                            | wgpu::TextureUsages::RENDER_ATTACHMENT,
                        view_formats: &[],
                    })
                    .create_view(&wgpu::TextureViewDescriptor {
                        aspect: wgpu::TextureAspect::DepthOnly,
                        ..Default::default()
                    })
            });
            entry.depth_copy.insert(view).clone()
        });
        Targets { radiance: entry.radiance.clone(), multisampled, depth, sampled_depth, copied_depth }
    }

    fn staging_belt(&mut self, device: &wgpu::Device, direct_mappable_ring: bool) -> &mut wgpu::util::StagingBelt {
        let chunk_bytes = if self.staging_chunk_bytes > 0 { self.staging_chunk_bytes } else { STAGING_CHUNK_BYTES };
        self.staging_belt.get_or_insert_with(|| {
            // why: MAPPABLE_PRIMARY_BUFFERS direct-bind is only fast on unified-memory Metal; discrete Vulkan/DX12 stay on staging.
            let usages = if direct_mappable_ring {
                wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::INDEX
            } else {
                wgpu::BufferUsages::COPY_SRC
            };
            wgpu::util::StagingBelt::new_with_buffer_usages(device.clone(), chunk_bytes, usages)
        })
    }

    fn write_buffer(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        direct_mappable_ring: bool,
        target: &wgpu::Buffer,
        bytes: &[u8],
    ) {
        if bytes.is_empty() {
            return;
        }
        let len = bytes.len() as u64;
        if !self.bypass_staging_belt
            && let Some(size) = wgpu::BufferSize::new(len)
            && len.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        {
            let align = const { wgpu::BufferSize::new(wgpu::COPY_BUFFER_ALIGNMENT).unwrap() };
            let slice = self.staging_belt(device, direct_mappable_ring).allocate(size, align);
            // why: wgpu's StagingBelt::write_buffer panics when the device is lost; the readback reports the loss instead.
            if let Ok(mut view) = slice.get_mapped_range_mut() {
                view.copy_from_slice(bytes);
                drop(view);
                encoder.copy_buffer_to_buffer(slice.buffer(), slice.offset(), target, 0, size.get());
            }
        } else {
            queue.write_buffer(target, 0, bytes);
        }
    }

    fn upload_direct_or_staged(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        direct_mappable_ring: bool,
        bytes: &[u8],
        fallback: impl FnOnce(&mut Self, &wgpu::Device, u64) -> wgpu::Buffer,
    ) -> BufferSpan {
        let len = bytes.len() as u64;
        if direct_mappable_ring
            && let Some(size) = wgpu::BufferSize::new(len)
            && len.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        {
            let align = const { wgpu::BufferSize::new(wgpu::COPY_BUFFER_ALIGNMENT).unwrap() };
            let slice = self.staging_belt(device, true).allocate(size, align);
            let buffer = slice.buffer().clone();
            let offset = slice.offset();
            if let Ok(mut view) = slice.get_mapped_range_mut() {
                view.copy_from_slice(bytes);
            }
            return BufferSpan { buffer, offset, size: len };
        }
        let buffer = fallback(self, device, len);
        self.write_buffer(device, queue, encoder, direct_mappable_ring, &buffer, bytes);
        BufferSpan { buffer, offset: 0, size: len }
    }

    fn finish_staging(&mut self, encoder: &wgpu::CommandEncoder) {
        if let Some(belt) = &mut self.staging_belt {
            belt.finish_and_recall_on_submit(encoder);
        }
    }

    fn frame_buffer(&mut self, device: &wgpu::Device) -> &wgpu::Buffer {
        self.frame_buffer.get_or_insert_with(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d frame"),
                size: FRAME_BYTES as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
    }

    fn shadow_layer_buffer(&mut self, device: &wgpu::Device, stride: u64) -> &wgpu::Buffer {
        self.shadow_layer_buffer.get_or_insert_with(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d shadow layers"),
                size: stride * MAX_LAYERS as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
    }

    fn contact_slot(&mut self, renderer: &GpuRenderer, index: usize, side: u32) -> &ContactSlot {
        if self.contact_slots.get(index).is_none_or(|slot| slot.side != side) {
            let slot = ContactSlot::new(renderer, side);
            if index < self.contact_slots.len() {
                self.contact_slots[index] = slot;
            } else {
                self.contact_slots.push(slot);
            }
        }
        &self.contact_slots[index]
    }

    fn shadow_frame_group(&mut self, renderer: &GpuRenderer) -> wgpu::BindGroup {
        if let Some(group) = &self.shadow_frame_group {
            return group.clone();
        }
        let buffer = self.shadow_layer_buffer(&renderer.device, renderer.shadow_stride).clone();
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d shadow frame"),
            layout: &renderer.shadow_frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(SHADOW_LAYER_BYTES),
                }),
            }],
        });
        self.shadow_frame_group = Some(group.clone());
        group
    }

    fn frame_group(
        &mut self,
        renderer: &GpuRenderer,
        has_shadow: bool,
        shadow_view: &wgpu::TextureView,
        point_shadow_view: &wgpu::TextureView,
        env: Option<&wgpu::TextureView>,
        gobos: &GpuSurface,
    ) -> wgpu::BindGroup {
        if has_shadow {
            if let Some((held_shadow, held_point, held_env, held_gobos, group)) = &self.frame_group_shadowed
                && held_shadow == shadow_view
                && held_point == point_shadow_view
                && held_env.as_ref() == env
                && *held_gobos == gobos.id
            {
                return group.clone();
            }
        } else if let Some((held_env, held_gobos, group)) = &self.frame_group_unshadowed
            && held_env.as_ref() == env
            && *held_gobos == gobos.id
        {
            return group.clone();
        }
        let buffer = self.frame_buffer(&renderer.device).clone();
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d frame"),
            layout: &renderer.frame_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(shadow_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&renderer.shadow_sampler) },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(env.unwrap_or(&renderer.env_dummy)),
                },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&renderer.env_sampler) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&gobos.textures) },
                wgpu::BindGroupEntry { binding: 6, resource: gobos.placements.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(point_shadow_view) },
            ],
        });
        if has_shadow {
            self.frame_group_shadowed =
                Some((shadow_view.clone(), point_shadow_view.clone(), env.cloned(), gobos.id, group.clone()));
        } else {
            self.frame_group_unshadowed = Some((env.cloned(), gobos.id, group.clone()));
        }
        group
    }

    fn draw_buffer(&mut self, device: &wgpu::Device, needed: u64) -> &wgpu::Buffer {
        let grows = self.draw_buffer.as_ref().is_none_or(|(_, cap)| *cap < needed);
        if grows {
            let cap = needed.max(DRAW_BYTES * 64).next_power_of_two();
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d draws"),
                size: cap,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.draw_buffer = Some((buffer, cap));
            self.default_draw_group = None;
            self.draw_groups.clear();
        }
        &self.draw_buffer.as_ref().expect("draw buffer created").0
    }

    fn shader_buffer(&mut self, device: &wgpu::Device, needed: u64) -> &wgpu::Buffer {
        let grows = self.shader_buffer.as_ref().is_none_or(|(_, cap)| *cap < needed);
        if grows {
            let cap = needed.max(SHADER_PARAMS_BYTES * 8).next_power_of_two();
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d custom shaders"),
                size: cap,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.shader_buffer = Some((buffer, cap));
            self.shader_groups.clear();
        }
        &self.shader_buffer.as_ref().expect("shader buffer").0
    }

    fn shader_group(
        &mut self,
        renderer: &GpuRenderer,
        layout: &wgpu::BindGroupLayout,
        maps: Option<&ShaderMapBindings>,
    ) -> wgpu::BindGroup {
        let default_key = sampler_key(None);
        let tex_keys: [usize; MAX_SHADER_MAPS] = std::array::from_fn(|i| {
            maps.and_then(|m| m.textures[i].as_ref()).map_or(0, |(a, _)| Arc::as_ptr(a) as usize)
        });
        let smp_keys: [SamplerKey; MAX_SHADER_MAPS] =
            std::array::from_fn(|i| maps.map_or(default_key, |m| m.sampler_keys[i]));
        let key = (tex_keys, smp_keys);
        if let Some((held, group)) = self.shader_groups.get(&key) {
            let valid = held.iter().enumerate().all(|(i, h)| {
                let t = maps.and_then(|m| m.textures[i].as_ref());
                match (h, t) {
                    (None, None) => true,
                    (Some(weak), Some((arc, _))) => weak.upgrade().is_some_and(|strong| Arc::ptr_eq(&strong, arc)),
                    _ => false,
                }
            });
            if valid {
                return group.clone();
            }
        }
        let buffer = &self.shader_buffer.as_ref().expect("shader buffer initialized").0;
        let mut entries: Vec<wgpu::BindGroupEntry<'_>> = Vec::with_capacity(1 + MAX_SHADER_MAPS * 2);
        entries.push(wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer,
                offset: 0,
                size: wgpu::BufferSize::new(SHADER_PARAMS_BYTES),
            }),
        });
        for i in 0..MAX_SHADER_MAPS {
            let view = maps.and_then(|m| m.textures[i].as_ref()).map_or(&renderer.white, |(_, v)| v);
            let sampler = maps.map_or(&renderer.linear_sampler, |m| &m.samplers[i]);
            entries.push(wgpu::BindGroupEntry {
                binding: 1 + (i as u32) * 2,
                resource: wgpu::BindingResource::TextureView(view),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 2 + (i as u32) * 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            });
        }
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d custom shader"),
            layout,
            entries: &entries,
        });
        let held = std::array::from_fn(|i| maps.and_then(|m| m.textures[i].as_ref()).map(|(a, _)| Arc::downgrade(a)));
        self.shader_groups.insert(key, (held, group.clone()));
        group
    }

    fn default_group(
        &mut self,
        renderer: &GpuRenderer,
        sampler_key: SamplerKey,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        if let Some(group) = &self.default_draw_group {
            return group.clone();
        }
        let maps = DrawMaps {
            textures: [None, None, None, None, None],
            sampler_keys: [sampler_key; 5],
            samplers: [sampler.clone(), sampler.clone(), sampler.clone(), sampler.clone(), sampler.clone()],
            surface: None,
        };
        let group = self.draw_group(renderer, &maps);
        self.default_draw_group = Some(group.clone());
        group
    }

    fn draw_group(&mut self, renderer: &GpuRenderer, maps: &DrawMaps) -> wgpu::BindGroup {
        let tex_keys: [usize; 5] =
            std::array::from_fn(|i| maps.textures[i].as_ref().map_or(0, |(a, _)| Arc::as_ptr(a) as usize));
        let surface = maps.surface.as_ref().unwrap_or(&renderer.no_surface);
        let key = (tex_keys, maps.sampler_keys, surface.id);
        if let Some((held, group, last_used)) = self.draw_groups.get_mut(&key) {
            let valid = held.iter().zip(&maps.textures).all(|(h, t)| match (h, t) {
                (None, None) => true,
                (Some(weak), Some((arc, _))) => weak.upgrade().is_some_and(|strong| Arc::ptr_eq(&strong, arc)),
                _ => false,
            });
            if valid {
                self.draw_group_clock = self.draw_group_clock.wrapping_add(1);
                *last_used = self.draw_group_clock;
                return group.clone();
            }
        }
        let buffer = &self.draw_buffer.as_ref().expect("draw buffer initialized").0;
        let views: [&wgpu::TextureView; 5] = [
            maps.textures[0].as_ref().map_or(&renderer.white, |(_, v)| v),
            maps.textures[1].as_ref().map_or(&renderer.white, |(_, v)| v),
            maps.textures[2].as_ref().map_or(&renderer.flat_normal, |(_, v)| v),
            maps.textures[3].as_ref().map_or(&renderer.white, |(_, v)| v),
            maps.textures[4].as_ref().map_or(&renderer.white, |(_, v)| v),
        ];
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d draw"),
            layout: &renderer.draw_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer,
                        offset: 0,
                        size: wgpu::BufferSize::new(DRAW_BYTES),
                    }),
                },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(views[0]) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&maps.samplers[0]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(views[1]) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&maps.samplers[1]) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(views[2]) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::Sampler(&maps.samplers[2]) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(views[3]) },
                wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::Sampler(&maps.samplers[3]) },
                wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(views[4]) },
                wgpu::BindGroupEntry { binding: 10, resource: wgpu::BindingResource::Sampler(&maps.samplers[4]) },
                wgpu::BindGroupEntry { binding: 11, resource: wgpu::BindingResource::TextureView(&surface.textures) },
                wgpu::BindGroupEntry { binding: 12, resource: surface.placements.as_entire_binding() },
            ],
        });
        if self.draw_groups.len() >= DRAW_GROUPS_CAP && !self.draw_groups.contains_key(&key) {
            self.draw_groups
                .retain(|_, (held, _, _)| held.iter().all(|h| h.as_ref().is_none_or(|w| w.strong_count() > 0)));
            if self.draw_groups.len() >= DRAW_GROUPS_CAP
                && let Some(oldest_key) =
                    self.draw_groups.iter().min_by_key(|(_, (_, _, last_used))| *last_used).map(|(k, _)| *k)
            {
                self.draw_groups.remove(&oldest_key);
            }
        }
        self.draw_group_clock = self.draw_group_clock.wrapping_add(1);
        let held = std::array::from_fn(|i| maps.textures[i].as_ref().map(|(arc, _)| Arc::downgrade(arc)));
        self.draw_groups.insert(key, (held, group.clone(), self.draw_group_clock));
        group
    }

    fn instance_buffer(&mut self, device: &wgpu::Device, needed: u64) -> &wgpu::Buffer {
        if self.instance_buffer.as_ref().is_none_or(|(_, cap)| *cap < needed) {
            let cap = needed.max(4096).next_power_of_two();
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d instances"),
                size: cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.instance_buffer = Some((buffer, cap));
        }
        &self.instance_buffer.as_ref().expect("instance buffer created").0
    }

    fn world_buffer(&mut self, device: &wgpu::Device, needed: u64) -> &wgpu::Buffer {
        if self.world_buffer.as_ref().is_none_or(|(_, cap)| *cap < needed) {
            let cap = needed.max(4096).next_power_of_two();
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d world triangles"),
                size: cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.world_buffer = Some((buffer, cap));
        }
        &self.world_buffer.as_ref().expect("world buffer created").0
    }

    fn world_indices(&mut self, device: &wgpu::Device, needed: u64) -> &wgpu::Buffer {
        if self.world_indices.as_ref().is_none_or(|(_, cap)| *cap < needed) {
            let cap = needed.max(4096).next_power_of_two();
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d world indices"),
                size: cap,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.world_indices = Some((buffer, cap));
        }
        &self.world_indices.as_ref().expect("world indices created").0
    }

    fn bloom_buffers(&mut self, device: &wgpu::Device) -> &[wgpu::Buffer; 3] {
        self.bloom_buffers.get_or_insert_with(|| {
            [0, 1, 2].map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("supermotion-3d bloom"),
                    size: BLOOM_BYTES as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
        })
    }

    fn bloom_passes(
        &mut self,
        renderer: &GpuRenderer,
        (source, light): (BloomSource, &wgpu::TextureView),
        glow: GlowKey,
    ) -> Vec<BloomPass> {
        const BRIGHT: usize = 0;
        const ACROSS: usize = 1;
        const DOWN: usize = 2;
        let glows = self.glows(renderer, glow);
        if let Some(passes) = self.bloom_passes.get(&(source, glow)) {
            return passes.clone();
        }
        let buffers = self.bloom_buffers(&renderer.device).clone();
        let pass = |stage: BloomStage, uniform: usize, from: &wgpu::TextureView, target: &wgpu::TextureView| {
            let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("supermotion-3d bloom"),
                layout: &renderer.bloom_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: buffers[uniform].as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(from) },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler),
                    },
                ],
            });
            BloomPass { stage, group, target: target.clone() }
        };
        let mut passes = Vec::with_capacity(glows.len() + 2);
        let mut sharp = light;
        if source != BloomSource::BrightStorage {
            passes.push(pass(BloomStage::Bright, BRIGHT, light, &glows[0][0]));
            sharp = &glows[0][0];
        }
        for [smaller, _] in &glows[1..] {
            passes.push(pass(BloomStage::Halve, BRIGHT, sharp, smaller));
            sharp = smaller;
        }
        let blur = if glows.len() == 1 { BloomStage::Blur } else { BloomStage::SmallBlur };
        let [first, second] = &glows[glow.1];
        passes.push(pass(blur, ACROSS, sharp, second));
        passes.push(pass(blur, DOWN, second, first));
        self.bloom_passes.insert((source, glow), passes.clone());
        passes
    }

    fn ssao_buffer(&mut self, device: &wgpu::Device) -> &wgpu::Buffer {
        self.ssao_buffer.get_or_insert_with(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d ssao"),
                size: SSAO_BYTES as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
    }

    fn ssao_depth(&mut self, device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
        if self.ssao_depths.len() >= MAX_TARGETS && !self.ssao_depths.contains_key(&(width, height)) {
            self.ssao_depths.clear();
            self.ssao_occ_groups.clear();
            self.ssao_blur_groups.clear();
            self.ssr_groups.clear();
            self.dof_groups.clear();
            self.dof_upsample_single_groups.clear();
        }
        self.ssao_depths
            .entry((width, height))
            .or_insert_with(|| depth_target(device, "supermotion-3d ssao depth", width, height, 1, true, false, DEPTH))
            .clone()
    }

    fn ssao_occ(&mut self, device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
        if self.ssao_occs.len() >= MAX_TARGETS && !self.ssao_occs.contains_key(&(width, height)) {
            self.ssao_occs.clear();
            self.ssao_blur_groups.clear();
        }
        self.ssao_occs
            .entry((width, height))
            .or_insert_with(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d ssao occ"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::R8Unorm,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    fn ssao_depth_group(
        &mut self,
        renderer: &GpuRenderer,
        target_key: (u32, u32, u32),
        depth_ms: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        if let Some(group) = self.ssao_depth_groups.get(&target_key) {
            return group.clone();
        }
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d ssao depth"),
            layout: &renderer.ssao_depth_layout,
            entries: &[wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(depth_ms) }],
        });
        self.ssao_depth_groups.insert(target_key, group.clone());
        group
    }

    fn ssao_occ_group(
        &mut self,
        renderer: &GpuRenderer,
        target_key: (u32, u32, u32),
        depth_1x: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        if let Some(group) = self.ssao_occ_groups.get(&target_key) {
            return group.clone();
        }
        let buffer = (!renderer.supports_immediates(SSAO_BYTES)).then(|| self.ssao_buffer(&renderer.device).clone());
        let entries: Vec<wgpu::BindGroupEntry<'_>> = if let Some(buffer) = &buffer {
            vec![
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(depth_1x) },
            ]
        } else {
            vec![wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(depth_1x) }]
        };
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d ssao occ"),
            layout: &renderer.ssao_occ_layout,
            entries: &entries,
        });
        self.ssao_occ_groups.insert(target_key, group.clone());
        group
    }

    fn ssao_blur_group(
        &mut self,
        renderer: &GpuRenderer,
        key: ((u32, u32, u32), bool),
        depth_1x: &wgpu::TextureView,
        occ: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        if let Some(group) = self.ssao_blur_groups.get(&key) {
            return group.clone();
        }
        let buffer = (!renderer.supports_immediates(SSAO_BYTES)).then(|| self.ssao_buffer(&renderer.device).clone());
        let entries: Vec<wgpu::BindGroupEntry<'_>> = if let Some(buffer) = &buffer {
            vec![
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(depth_1x) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(occ) },
            ]
        } else {
            vec![
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(depth_1x) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(occ) },
            ]
        };
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d ssao blur"),
            layout: &renderer.ssao_blur_layout,
            entries: &entries,
        });
        self.ssao_blur_groups.insert(key, group.clone());
        group
    }

    fn ssr_radiance(&mut self, device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
        if self.ssr_radiances.len() >= MAX_TARGETS && !self.ssr_radiances.contains_key(&(width, height)) {
            self.ssr_radiances.clear();
            self.dof_groups.clear();
            self.dof_layered_groups.clear();
            self.dof_upsample_single_groups.clear();
            self.dof_upsample_layered_groups.clear();
            self.bloom_passes.clear();
            self.down_bright_groups.clear();
            self.tone_groups.clear();
        }
        self.ssr_radiances
            .entry((width, height))
            .or_insert_with(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d ssr radiance"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: RADIANCE,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    fn ssr_group(
        &mut self,
        renderer: &GpuRenderer,
        key: (u32, u32, u32),
        depth_1x: &wgpu::TextureView,
        radiance: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        if let Some(group) = self.ssr_groups.get(&key) {
            return group.clone();
        }
        let buffer = (!renderer.supports_immediates(SSAO_BYTES)).then(|| self.ssao_buffer(&renderer.device).clone());
        let entries: Vec<wgpu::BindGroupEntry<'_>> = if let Some(buffer) = &buffer {
            vec![
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(depth_1x) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(radiance) },
            ]
        } else {
            vec![
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(depth_1x) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(radiance) },
            ]
        };
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d ssr"),
            layout: &renderer.ssao_blur_layout,
            entries: &entries,
        });
        self.ssr_groups.insert(key, group.clone());
        group
    }

    fn tone_buffer(&mut self, device: &wgpu::Device) -> &wgpu::Buffer {
        self.tone_buffer.get_or_insert_with(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d tone"),
                size: TONE_BYTES as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
    }

    fn tone_group(
        &mut self,
        renderer: &GpuRenderer,
        target_key: (u32, u32, u32),
        glow_key: Option<GlowKey>,
        downsampled: bool,
        radiance_source: u8,
        radiance: &wgpu::TextureView,
        glow: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let key = (target_key.0, target_key.1, target_key.2, glow_key, downsampled, radiance_source);
        if let Some(group) = self.tone_groups.get(&key) {
            return group.clone();
        }
        let buffer = (!renderer.supports_immediates(TONE_BYTES)).then(|| self.tone_buffer(&renderer.device).clone());
        let entries: Vec<wgpu::BindGroupEntry<'_>> = if let Some(buffer) = &buffer {
            vec![
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(radiance) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(glow) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
            ]
        } else {
            vec![
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(radiance) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(glow) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
            ]
        };
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d tone"),
            layout: &renderer.tone_layout,
            entries: &entries,
        });
        self.tone_groups.insert(key, group.clone());
        group
    }

    fn post_source(&mut self, device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
        if self.post_sources.len() >= MAX_TARGETS && !self.post_sources.contains_key(&(width, height)) {
            self.post_sources.clear();
            self.post_groups.clear();
        }
        self.post_sources
            .entry((width, height))
            .or_insert_with(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d post source"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: OUTPUT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    fn post_mid(&mut self, device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
        if self.post_mids.len() >= MAX_TARGETS && !self.post_mids.contains_key(&(width, height)) {
            self.post_mids.clear();
            self.post_groups.clear();
        }
        self.post_mids
            .entry((width, height))
            .or_insert_with(|| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("supermotion-3d post mid"),
                        size: extent(width, height),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: OUTPUT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    fn post_buffer(&mut self, device: &wgpu::Device) -> &wgpu::Buffer {
        self.post_buffer.get_or_insert_with(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d post"),
                size: POST_BYTES as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
    }

    fn post_group(
        &mut self,
        renderer: &GpuRenderer,
        size: (u32, u32),
        is_mid: bool,
        source: &wgpu::TextureView,
        lut: Option<&([u8; 32], Weak<Lut3D>, wgpu::TextureView)>,
    ) -> wgpu::BindGroup {
        let key = (size.0, size.1, is_mid, lut.map_or([0u8; 32], |(hash, _, _)| *hash));
        if let Some((held, group)) = self.post_groups.get(&key)
            && held.as_ref().is_none_or(|weak| weak.strong_count() > 0)
        {
            return group.clone();
        }
        if self.post_groups.len() >= MAX_TARGETS * 2 {
            self.post_groups.retain(|_, (held, _)| held.as_ref().is_none_or(|weak| weak.strong_count() > 0));
        }
        let buffer = (!renderer.supports_immediates(POST_BYTES)).then(|| self.post_buffer(&renderer.device).clone());
        let (held, lut_view) = match lut {
            Some((_, weak, view)) => (Some(weak.clone()), view),
            None => (None, &renderer.no_lut),
        };
        let entries: Vec<wgpu::BindGroupEntry<'_>> = if let Some(buffer) = &buffer {
            vec![
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(source) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(lut_view) },
            ]
        } else {
            vec![
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(source) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&renderer.linear_sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(lut_view) },
            ]
        };
        let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d post"),
            layout: &renderer.post_layout,
            entries: &entries,
        });
        self.post_groups.insert(key, (held, group.clone()));
        group
    }
}

fn immediate_wgsl(source: &str, uniform_decl: &str, immediate_decl: &str) -> String {
    assert!(source.contains(uniform_decl), "missing uniform declaration for immediate rewrite");
    source.replacen(uniform_decl, immediate_decl, 1)
}

fn replace_once(source: &str, target: &str, replacement: &str, label: &str) -> String {
    assert!(source.contains(target), "missing {label} for ssao subgroup rewrite");
    source.replacen(target, replacement, 1)
}

fn ssao_wgsl(use_imm: bool, use_subgroups: bool) -> Cow<'static, str> {
    let base = include_str!("ssao.wgsl");
    if !use_imm && !use_subgroups {
        return Cow::Borrowed(base);
    }
    let mut source = if use_imm {
        immediate_wgsl(
            base,
            "@group(0) @binding(0) var<uniform> params: SsaoParams;",
            "var<immediate> params: SsaoParams;",
        )
    } else {
        base.to_owned()
    };
    if use_subgroups {
        source = replace_once(
            &source,
            "    let dc = load_depth(px, py);\n    if dc >= 1.0 {",
            "    let dc = load_depth(px, py);\n    let qx = quadSwapX(dc);\n    let qy = quadSwapY(dc);\n    if dc >= 1.0 {",
            "early depth check",
        );
        source = replace_once(
            &source,
            "    let dl = select(1.0, load_depth(px - 1, py), valid_l);\n    let dr = select(1.0, load_depth(px + 1, py), valid_r);",
            "    var dl = 1.0;\n    var dr = 1.0;\n    if is_half {\n        dl = select(1.0, load_depth(px - 1, py), valid_l);\n        dr = select(1.0, load_depth(px + 1, py), valid_r);\n    } else if (px & 1) != 0 {\n        dl = qx;\n        if valid_r {\n            dr = load_depth(px + 1, py);\n        }\n    } else {\n        dr = select(1.0, qx, valid_r);\n        if valid_l {\n            dl = load_depth(px - 1, py);\n        }\n    }",
            "horizontal neighbor depth loads",
        );
        source = replace_once(
            &source,
            "    let du = select(1.0, load_depth(px, py - 1), valid_u);\n    let dd = select(1.0, load_depth(px, py + 1), valid_d);",
            "    var du = 1.0;\n    var dd = 1.0;\n    if is_half {\n        du = select(1.0, load_depth(px, py - 1), valid_u);\n        dd = select(1.0, load_depth(px, py + 1), valid_d);\n    } else if (py & 1) != 0 {\n        du = qy;\n        if valid_d {\n            dd = load_depth(px, py + 1);\n        }\n    } else {\n        dd = select(1.0, qy, valid_d);\n        if valid_u {\n            du = load_depth(px, py - 1);\n        }\n    }",
            "vertical neighbor depth loads",
        );
        source.insert_str(0, "enable subgroups;\n");
    }
    Cow::Owned(source)
}

impl Cache {
    fn maybe_prune(&mut self) {
        if self.meshes.len() >= self.prune_meshes_at.max(FIRST_PRUNE) {
            self.meshes.retain(|_, (mesh, _)| mesh.strong_count() > 0);
            self.prune_meshes_at = (self.meshes.len() * 2).max(FIRST_PRUNE);
        }
        if self.bounds.len() >= self.prune_bounds_at.max(FIRST_PRUNE) {
            self.bounds.retain(|_, (mesh, _)| mesh.strong_count() > 0);
            self.prune_bounds_at = (self.bounds.len() * 2).max(FIRST_PRUNE);
        }
        // why: these hold uploaded pictures, megabytes each, so a texture that changes every frame must not pile up.
        self.textures.retain(|_, (texture, _)| texture.strong_count() > 0);
        self.surfaces.retain(|_, (held, _)| held.iter().flatten().all(|texture| texture.strong_count() > 0));
        if self.gobos.len() >= self.prune_gobos_at.max(FIRST_PRUNE) {
            self.gobos.retain(|_, (held, _)| held.iter().flatten().all(|texture| texture.strong_count() > 0));
            self.prune_gobos_at = (self.gobos.len() * 2).max(FIRST_PRUNE);
        }
        if self.env_maps.len() >= self.prune_env_maps_at.max(FIRST_PRUNE) {
            self.env_maps.retain(|_, (map, _)| map.strong_count() > 0);
            self.prune_env_maps_at = (self.env_maps.len() * 2).max(FIRST_PRUNE);
        }
        if self.luts.len() >= self.prune_luts_at.max(FIRST_PRUNE) {
            self.luts.retain(|_, (lut, _)| lut.strong_count() > 0);
            self.prune_luts_at = (self.luts.len() * 2).max(FIRST_PRUNE);
        }
    }

    fn get_bounds(&self, mesh: &Arc<Mesh>) -> Option<Option<[Vec3; 2]>> {
        let key = Arc::as_ptr(mesh) as usize;
        let (held, bounds) = self.bounds.get(&key)?;
        held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, mesh)).then_some(*bounds)
    }

    fn mesh_bounds(&mut self, mesh: &Arc<Mesh>) -> Option<[Vec3; 2]> {
        if let Some(bounds) = self.get_bounds(mesh) {
            return bounds;
        }
        let bounds = local_bounds(mesh);
        self.bounds.insert(Arc::as_ptr(mesh) as usize, (Arc::downgrade(mesh), bounds));
        bounds
    }

    fn get_geometry(&self, mesh: &Arc<Mesh>, shape: Shape) -> Option<Arc<Geometry>> {
        let key = (Arc::as_ptr(mesh) as usize, shape);
        let (held, geometry) = self.meshes.get(&key)?;
        held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, mesh)).then(|| geometry.clone())
    }

    fn geometry(&mut self, device: &wgpu::Device, mesh: &Arc<Mesh>, shape: Shape) -> Arc<Geometry> {
        if let Some(existing) = self.get_geometry(mesh, shape) {
            return existing;
        }
        let geometry = Arc::new(upload_mesh(device, mesh, shape));
        self.meshes.insert((Arc::as_ptr(mesh) as usize, shape), (Arc::downgrade(mesh), geometry.clone()));
        geometry
    }

    fn get_texture(&self, texture: &Arc<Texture>, normal_map: bool) -> Option<wgpu::TextureView> {
        let key = (Arc::as_ptr(texture) as usize, normal_map);
        let (held, view) = self.textures.get(&key)?;
        held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, texture)).then(|| view.clone())
    }

    fn texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &Arc<Texture>,
        normal_map: bool,
    ) -> wgpu::TextureView {
        if let Some(existing) = self.get_texture(texture, normal_map) {
            return existing;
        }
        let view = upload_texture(device, queue, texture, normal_map);
        self.textures.insert((Arc::as_ptr(texture) as usize, normal_map), (Arc::downgrade(texture), view.clone()));
        view
    }

    fn get_env_map(&self, map: &Arc<EnvMap>) -> Option<GpuEnv> {
        let (held, env) = self.env_maps.get(&(Arc::as_ptr(map) as usize))?;
        held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, map)).then(|| env.clone())
    }

    fn env_map(&mut self, renderer: &GpuRenderer, map: &Arc<EnvMap>) -> GpuEnv {
        if let Some(existing) = self.get_env_map(map) {
            return existing;
        }
        let view = upload_env(&renderer.device, &renderer.queue, map);
        let tone_group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d tone environment"),
            layout: &renderer.tone_env_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&renderer.env_sampler) },
            ],
        });
        let env = GpuEnv { view: view.clone(), tone_group };
        self.env_maps.insert(Arc::as_ptr(map) as usize, (Arc::downgrade(map), env.clone()));
        env
    }

    fn get_lut(&self, lut: &Arc<Lut3D>) -> Option<wgpu::TextureView> {
        let (held, view) = self.luts.get(&lut.hash)?;
        (held.strong_count() > 0).then(|| view.clone())
    }

    fn lut(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, lut: &Arc<Lut3D>) -> wgpu::TextureView {
        if let Some(existing) = self.get_lut(lut) {
            return existing;
        }
        let view = upload_lut(device, queue, lut);
        self.luts.insert(lut.hash, (Arc::downgrade(lut), view.clone()));
        view
    }

    fn sampler_by_key(&mut self, device: &wgpu::Device, key: SamplerKey) -> wgpu::Sampler {
        self.samplers
            .entry(key)
            .or_insert_with(|| {
                let filter = match key.2 {
                    TextureFilter::Linear => wgpu::FilterMode::Linear,
                    TextureFilter::Nearest => wgpu::FilterMode::Nearest,
                };
                let use_mips = key.3 && key.2 == TextureFilter::Linear;
                let by_driver = device.adapter_info().device_type != wgpu::DeviceType::Cpu;
                let anisotropy = if use_mips && by_driver { key.4.clamp(1, 16) } else { 1 };
                device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("supermotion-3d texture"),
                    address_mode_u: address(key.0),
                    address_mode_v: address(key.1),
                    mag_filter: filter,
                    min_filter: filter,
                    mipmap_filter: if use_mips {
                        wgpu::MipmapFilterMode::Linear
                    } else {
                        wgpu::MipmapFilterMode::Nearest
                    },
                    lod_min_clamp: 0.0,
                    lod_max_clamp: if use_mips { 32.0 } else { 0.0 },
                    // why: wgpu requires linear mag, min, and mipmap filters whenever anisotropy_clamp exceeds 1
                    anisotropy_clamp: anisotropy,
                    ..Default::default()
                })
            })
            .clone()
    }

    fn get_draw_maps(&self, material: &Material) -> Option<DrawMaps> {
        let slots: [Option<&Arc<Texture>>; 5] = [
            material.texture.as_ref(),
            material.matcap.as_ref().or(material.emissive_map.as_ref()),
            material.normal_map.as_ref(),
            material.roughness_map.as_ref(),
            material.ao_map.as_ref(),
        ];
        let mut textures: [Option<(Arc<Texture>, wgpu::TextureView)>; 5] = [None, None, None, None, None];
        let mut sampler_keys = [sampler_key(None); 5];
        let mut samplers_vec = Vec::with_capacity(5);
        for (i, slot) in slots.iter().enumerate() {
            if let Some(tex) = slot {
                let view = self.get_texture(tex, i == 2)?;
                textures[i] = Some(((*tex).clone(), view));
            }
            let key = sampler_key(slot.map(|t| t.as_ref()));
            sampler_keys[i] = key;
            samplers_vec.push(self.samplers.get(&key)?.clone());
        }
        let samplers: [wgpu::Sampler; 5] = samplers_vec.try_into().ok()?;
        let surface = match material_surface_textures(material) {
            Some(slots) => Some(self.get_surface(&slots)?),
            None => None,
        };
        Some(DrawMaps { textures, sampler_keys, samplers, surface })
    }

    fn get_surface(&self, textures: &SurfaceTextures) -> Option<GpuSurface> {
        let (held, surface) = self.surfaces.get(&surface_key(textures))?;
        let alive = held.iter().zip(textures).all(|(held, texture)| match (held, texture) {
            (Some(held), Some(texture)) => held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, texture)),
            _ => held.is_none() && texture.is_none(),
        });
        alive.then(|| surface.clone())
    }

    fn surface(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, textures: &SurfaceTextures) -> GpuSurface {
        if let Some(existing) = self.get_surface(textures) {
            return existing;
        }
        self.surfaces_made += 1;
        let surface = upload_surface(device, queue, textures, self.surfaces_made);
        let held = std::array::from_fn(|index| textures[index].as_ref().map(Arc::downgrade));
        self.surfaces.insert(surface_key(textures), (held, surface.clone()));
        surface
    }

    fn get_gobos(&self, textures: &GoboTextures) -> Option<GpuSurface> {
        let (held, surface) = self.gobos.get(&surface_key(textures))?;
        let alive = held.iter().zip(textures).all(|(held, texture)| match (held, texture) {
            (Some(held), Some(texture)) => held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, texture)),
            _ => held.is_none() && texture.is_none(),
        });
        alive.then(|| surface.clone())
    }

    fn gobos(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, textures: &GoboTextures) -> GpuSurface {
        if let Some(existing) = self.get_gobos(textures) {
            return existing;
        }
        self.surfaces_made += 1;
        let surface = upload_surface(device, queue, textures, self.surfaces_made);
        let held = std::array::from_fn(|index| textures[index].as_ref().map(Arc::downgrade));
        self.gobos.insert(surface_key(textures), (held, surface.clone()));
        surface
    }

    fn get_shader_maps(&self, shader: &ShaderMaterial) -> Option<Option<Box<ShaderMapBindings>>> {
        if shader.maps.is_empty() {
            return Some(None);
        }
        let mut textures: [Option<(Arc<Texture>, wgpu::TextureView)>; MAX_SHADER_MAPS] = std::array::from_fn(|_| None);
        let default_key = sampler_key(None);
        let mut sampler_keys = [default_key; MAX_SHADER_MAPS];
        let mut samplers_vec = Vec::with_capacity(MAX_SHADER_MAPS);
        for i in 0..MAX_SHADER_MAPS {
            let slot = shader.maps.get(i).map(|(_, t)| t);
            if let Some(tex) = slot {
                let view = self.get_texture(tex, false)?;
                textures[i] = Some((tex.clone(), view));
            }
            let key = sampler_key(slot.map(|t| t.as_ref()));
            sampler_keys[i] = key;
            samplers_vec.push(self.samplers.get(&key)?.clone());
        }
        let samplers: [wgpu::Sampler; MAX_SHADER_MAPS] = samplers_vec.try_into().ok()?;
        Some(Some(Box::new(ShaderMapBindings { textures, sampler_keys, samplers })))
    }

    fn shader_maps(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shader: &ShaderMaterial,
    ) -> Option<Box<ShaderMapBindings>> {
        if shader.maps.is_empty() {
            return None;
        }
        let mut textures: [Option<(Arc<Texture>, wgpu::TextureView)>; MAX_SHADER_MAPS] = std::array::from_fn(|_| None);
        let default_key = sampler_key(None);
        let mut sampler_keys = [default_key; MAX_SHADER_MAPS];
        let mut samplers_vec = Vec::with_capacity(MAX_SHADER_MAPS);
        for i in 0..MAX_SHADER_MAPS {
            let slot = shader.maps.get(i).map(|(_, t)| t);
            if let Some(tex) = slot {
                let view = self.texture(device, queue, tex, false);
                textures[i] = Some((tex.clone(), view));
            }
            let key = sampler_key(slot.map(|t| t.as_ref()));
            sampler_keys[i] = key;
            samplers_vec.push(self.sampler_by_key(device, key));
        }
        let samplers: [wgpu::Sampler; MAX_SHADER_MAPS] = samplers_vec.try_into().expect("MAX_SHADER_MAPS samplers");
        Some(Box::new(ShaderMapBindings { textures, sampler_keys, samplers }))
    }

    fn draw_maps(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, material: &Material) -> DrawMaps {
        let slots: [Option<&Arc<Texture>>; 5] = [
            material.texture.as_ref(),
            material.matcap.as_ref().or(material.emissive_map.as_ref()),
            material.normal_map.as_ref(),
            material.roughness_map.as_ref(),
            material.ao_map.as_ref(),
        ];
        let mut textures: [Option<(Arc<Texture>, wgpu::TextureView)>; 5] = [None, None, None, None, None];
        let mut sampler_keys = [sampler_key(None); 5];
        let mut samplers_vec = Vec::with_capacity(5);
        for (i, slot) in slots.iter().enumerate() {
            if let Some(tex) = slot {
                let view = self.texture(device, queue, tex, i == 2);
                textures[i] = Some(((*tex).clone(), view));
            }
            let key = sampler_key(slot.map(|t| t.as_ref()));
            sampler_keys[i] = key;
            samplers_vec.push(self.sampler_by_key(device, key));
        }
        let samplers: [wgpu::Sampler; 5] = samplers_vec.try_into().expect("5 samplers");
        let surface = material_surface_textures(material).map(|slots| self.surface(device, queue, &slots));
        DrawMaps { textures, sampler_keys, samplers, surface }
    }

    fn scene_pipeline(&self, pass: ScenePass, key: PipelineKey) -> Option<wgpu::RenderPipeline> {
        match pass {
            ScenePass::Main => &self.pipelines,
            ScenePass::Reflected => &self.reflected_pipelines,
            ScenePass::Focus => &self.focus_pipelines,
        }
        .get(&pass.compiled_key(key))
        .cloned()
    }

    fn scene_pipelines_mut(&mut self, pass: ScenePass) -> &mut FxHashMap<PipelineKey, wgpu::RenderPipeline> {
        match pass {
            ScenePass::Main => &mut self.pipelines,
            ScenePass::Reflected => &mut self.reflected_pipelines,
            ScenePass::Focus => &mut self.focus_pipelines,
        }
    }

    fn get_custom_pipeline(&self, key: &CustomPipelineKey) -> Option<wgpu::RenderPipeline> {
        self.custom_pipelines.get(key).map(|(pipe, _)| pipe.clone())
    }

    fn custom_pipeline(
        &mut self,
        renderer: &GpuRenderer,
        key: CustomPipelineKey,
        shader: &ShaderMaterial,
    ) -> Result<wgpu::RenderPipeline> {
        if let Some((_, used)) = self.custom_pipelines.get_mut(&key) {
            self.custom_clock += 1;
            let old = *used;
            *used = self.custom_clock;
            self.custom_order.remove(&old);
            self.custom_order.insert(self.custom_clock, key);
            return Ok(self.custom_pipelines[&key].0.clone());
        }
        let wgsl = compose_custom_wgsl(shader);
        let pipe = renderer.with_compile_stack(|| renderer.compile_custom_pipeline(&wgsl, key))?;
        renderer.unsaved_pipelines.store(true, Ordering::Relaxed);
        self.custom_pipeline_compiles += 1;
        while self.custom_pipelines.len() >= MAX_CUSTOM_PIPELINES {
            let Some((_, oldest)) = self.custom_order.pop_first() else {
                break;
            };
            self.custom_pipelines.remove(&oldest);
        }
        self.custom_clock += 1;
        self.custom_order.insert(self.custom_clock, key);
        self.custom_pipelines.insert(key, (pipe.clone(), self.custom_clock));
        Ok(pipe)
    }
}

fn build_snapshot_cache(renderer: &GpuRenderer, size: (u32, u32), levels: u32) -> TransmissionCache {
    let texture = renderer.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("supermotion-3d transmission"),
        size: extent(size.0, size.1),
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: RADIANCE,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let level_view = |level: u32| {
        texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("supermotion-3d transmission level"),
            base_mip_level: level,
            mip_level_count: Some(1),
            ..Default::default()
        })
    };
    let views: Vec<wgpu::TextureView> = (0..levels).map(level_view).collect();
    let group = renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("supermotion-3d transmission"),
        layout: &renderer.transmission_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&renderer.transmission_sampler),
            },
        ],
    });
    let mip_groups: Vec<wgpu::BindGroup> = views
        .iter()
        .take(views.len().saturating_sub(1))
        .map(|source| {
            renderer.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("supermotion-3d transmission mip"),
                layout: &renderer.mip_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(source) }],
            })
        })
        .collect();
    TransmissionCache { size, levels: views, group, mip_groups }
}

fn material_has_surface_maps(material: &Material) -> bool {
    material.surface_maps.is_some()
        || material.alpha_map().is_some()
        || material.light_map().is_some()
        || material.gradient_map().is_some()
}

fn material_surface_textures(material: &Material) -> Option<SurfaceTextures> {
    if !material_has_surface_maps(material) {
        return None;
    }
    Some(std::array::from_fn(|index| match index {
        i if i < SurfaceMap::COUNT => material.surface_maps.as_ref().and_then(|maps| maps.slots()[i].clone()),
        i if i == SurfaceMap::COUNT => material.alpha_map().cloned(),
        i if i == SurfaceMap::COUNT + 1 => material.light_map().cloned(),
        _ => material.gradient_map().cloned(),
    }))
}

fn surface_key<const N: usize>(textures: &[Option<Arc<Texture>>; N]) -> [usize; N] {
    std::array::from_fn(|index| textures[index].as_ref().map_or(0, |texture| Arc::as_ptr(texture) as usize))
}

// why: wgpu's create_buffer_init panics when the device is lost; the readback reports the loss instead.
fn init_buffer(device: &wgpu::Device, descriptor: &wgpu::util::BufferInitDescriptor<'_>) -> wgpu::Buffer {
    let contents = descriptor.contents;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: descriptor.label,
        size: contents.len() as u64,
        usage: descriptor.usage,
        mapped_at_creation: !contents.is_empty(),
    });
    if !contents.is_empty()
        && let Ok(mut view) = buffer.get_mapped_range_mut(..)
    {
        view.slice(..).copy_from_slice(contents);
        drop(view);
        buffer.unmap();
    }
    buffer
}

fn upload_surface<const N: usize>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    textures: &[Option<Arc<Texture>>; N],
    id: u64,
) -> GpuSurface {
    let mut layers: Vec<(&Texture, Cow<'_, [u8]>)> = Vec::new();
    let mut placements = vec![0u8; SURFACE_MAP_BYTES * N];
    for (texture, bytes) in textures.iter().zip(placements.as_chunks_mut::<SURFACE_MAP_BYTES>().0) {
        let Some(texture) = texture.as_deref() else { continue };
        let pixels = encoded_rgba8(texture);
        let same = |(layer, held): &(&Texture, Cow<'_, [u8]>)| {
            (layer.width, layer.height) == (texture.width, texture.height) && *held == pixels
        };
        let layer = layers.iter().position(same).unwrap_or_else(|| {
            layers.push((texture, pixels));
            layers.len() - 1
        });
        let wrap = |wrap: TextureWrap| match wrap {
            TextureWrap::Repeat => 0,
            TextureWrap::ClampToEdge => 1,
            TextureWrap::MirroredRepeat => 2,
        };
        let bits = 1
            | u32::from(texture.filter == TextureFilter::Nearest) << 1
            | u32::from(texture.uv_set != 0) << 2
            | u32::from(!texture.linear) << 3
            | wrap(texture.wrap_u) << 4
            | wrap(texture.wrap_v) << 6;
        let (sin, cos) = texture.rotation.sin_cos();
        let (repeat_y, offset_y) = if texture.flip_y {
            (-texture.repeat.y, 1.0 - texture.offset.y)
        } else {
            (texture.repeat.y, texture.offset.y)
        };
        let mut out = SliceBytes::new(bytes);
        out.u32s(&[layer as u32, texture.width, texture.height, bits]);
        out.f32s(&[texture.repeat.x, repeat_y, texture.offset.x, offset_y]);
        out.f32s(&[cos, sin, 0.0, 0.0]);
    }
    let side = |pick: fn(&Texture) -> u32| layers.iter().map(|(texture, _)| pick(texture)).max().unwrap_or(1);
    let array = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("supermotion-3d surface maps"),
        size: wgpu::Extent3d {
            width: side(|texture| texture.width),
            height: side(|texture| texture.height),
            depth_or_array_layers: layers.len().max(1) as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (layer, (texture, pixels)) in layers.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &array,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: 0, z: layer as u32 },
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(texture.width * 4),
                rows_per_image: Some(texture.height),
            },
            extent(texture.width, texture.height),
        );
    }
    let placements = init_buffer(
        device,
        &wgpu::util::BufferInitDescriptor {
            label: Some("supermotion-3d surface map placements"),
            contents: &placements,
            usage: wgpu::BufferUsages::UNIFORM,
        },
    );
    let textures = array.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    GpuSurface { id, textures, placements }
}

fn encoded_rgba8(texture: &Texture) -> Cow<'_, [u8]> {
    match &texture.raw_rgba8 {
        Some(raw) => Cow::Borrowed(raw.as_ref()),
        None => {
            let encoded: Vec<u8> = texture
                .texels()
                .iter()
                .flat_map(|texel| {
                    let encode = |channel: f32| {
                        let v = if texture.linear {
                            channel.clamp(0.0, 1.0)
                        } else {
                            linear_to_srgb(channel.clamp(0.0, 1.0))
                        };
                        (v * 255.0).round() as u8
                    };
                    [encode(texel.x), encode(texel.y), encode(texel.z), (texel.w.clamp(0.0, 1.0) * 255.0).round() as u8]
                })
                .collect();
            Cow::Owned(encoded)
        }
    }
}

// why: a mip chain takes tens of ms of CPU time, so callers build it before they take the queue and cache locks.
pub fn build_mips(scene: &Scene) {
    if scene.output != Output::Color || scene.traced_path().is_some() {
        return;
    }
    let build = |texture: &Arc<Texture>, normal_map: bool| {
        if texture.use_mipmaps() && (texture.width > 1 || texture.height > 1) {
            texture.mip_chain(normal_map);
        }
    };
    let build_shader = |shader: &ShaderMaterial| {
        for (_, texture) in shader.maps.iter().take(MAX_SHADER_MAPS) {
            build(texture, false);
        }
    };
    let build_material = |material: &Material| {
        let second = material.matcap.as_ref().or(material.emissive_map.as_ref());
        for texture in [material.texture.as_ref(), second, material.roughness_map.as_ref(), material.ao_map.as_ref()]
            .into_iter()
            .flatten()
        {
            build(texture, false);
        }
        if let Some(texture) = &material.normal_map {
            build(texture, true);
        }
        if let Some(shader) = &material.shader {
            build_shader(shader);
        }
    };
    for object in &scene.objects {
        match object {
            Object::Mesh { mesh, material, .. } if !mesh.indices.is_empty() => build_material(material),
            Object::InstancedMesh { mesh, material, instances, .. }
                if !mesh.indices.is_empty() && !instances.is_empty() =>
            {
                build_material(material);
            }
            Object::Points { positions, texture, shader, .. } if !positions.is_empty() => {
                if let Some(texture) = texture {
                    build(texture, false);
                }
                if let Some(shader) = shader {
                    build_shader(shader);
                }
            }
            Object::Sprite { texture: Some(texture), .. } => build(texture, false),
            _ => {}
        }
    }
}

fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &Texture,
    normal_map: bool,
) -> wgpu::TextureView {
    let format = if texture.linear { wgpu::TextureFormat::Rgba8Unorm } else { wgpu::TextureFormat::Rgba8UnormSrgb };
    if !texture.use_mipmaps() || (texture.width <= 1 && texture.height <= 1) {
        let bytes = encoded_rgba8(texture);
        let uploaded = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("supermotion-3d texture"),
                size: extent(texture.width, texture.height),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &bytes,
        );
        return uploaded.create_view(&Default::default());
    }
    let mips = texture.mip_chain(normal_map);
    let uploaded = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("supermotion-3d texture"),
        size: extent(texture.width, texture.height),
        mip_level_count: mips.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, mip) in mips.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &uploaded,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &mip.rgba8,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(mip.width * 4),
                rows_per_image: Some(mip.height),
            },
            extent(mip.width, mip.height),
        );
    }
    uploaded.create_view(&Default::default())
}

fn upload_env(device: &wgpu::Device, queue: &wgpu::Queue, map: &EnvMap) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("supermotion-3d environment map"),
        size: extent(map.width, map.height),
        mip_level_count: map.mips.len() as u32 + 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, (width, height, texels)) in map.levels().enumerate() {
        let half: Vec<u16> =
            texels.iter().flat_map(|texel| [to_f16(texel.x), to_f16(texel.y), to_f16(texel.z), 0x3c00]).collect();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&half),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 8), rows_per_image: Some(height) },
            extent(width, height),
        );
    }
    texture.create_view(&Default::default())
}

fn upload_lut(device: &wgpu::Device, queue: &wgpu::Queue, lut: &Lut3D) -> wgpu::TextureView {
    let side = lut.size as u32;
    let size = wgpu::Extent3d { width: side, height: side, depth_or_array_layers: side };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("supermotion-3d post lut"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let data: Vec<f32> = lut.data.iter().flat_map(|c| [c.x, c.y, c.z, 1.0]).collect();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&data),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(side * 16), rows_per_image: Some(side) },
        size,
    );
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D3),
        ..Default::default()
    })
}

fn to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32 - 112;
    let mantissa = bits & 0x7f_ffff;
    if exponent >= 0x1f {
        return sign | 0x7c00;
    }
    if exponent <= 0 {
        if exponent < -10 {
            return sign;
        }
        let mantissa = mantissa | 0x80_0000;
        let shift = 14 - exponent;
        let kept = mantissa >> shift;
        let dropped = mantissa & ((1 << shift) - 1);
        let up = dropped > 1 << (shift - 1) || dropped == 1 << (shift - 1) && kept & 1 == 1;
        return sign | (kept + u32::from(up)) as u16;
    }
    let kept = (mantissa + 0x0fff + ((mantissa >> 13) & 1)) >> 13;
    sign | (((exponent as u32) << 10) + kept) as u16
}

fn sampler_key(texture: Option<&Texture>) -> SamplerKey {
    texture.map_or((TextureWrap::ClampToEdge, TextureWrap::ClampToEdge, TextureFilter::Nearest, false, 1), |texture| {
        (texture.wrap_u, texture.wrap_v, texture.filter, texture.use_mipmaps(), texture.effective_anisotropy())
    })
}

fn record(
    pass: &mut wgpu::RenderPass<'_>,
    draw: &PreparedDraw,
    group: &wgpu::BindGroup,
    world_buffer: Option<&WorldBuffers>,
    instance_buffer: Option<&BufferSpan>,
    offset: u32,
    bound_mesh: &mut Option<usize>,
) {
    let instances = draw.instances();
    record_instances(pass, draw, group, world_buffer, instance_buffer, offset, instances, bound_mesh);
}

fn record_instances(
    pass: &mut wgpu::RenderPass<'_>,
    draw: &PreparedDraw,
    group: &wgpu::BindGroup,
    world_buffer: Option<&WorldBuffers>,
    instance_buffer: Option<&BufferSpan>,
    offset: u32,
    instances: std::ops::Range<u32>,
    bound_mesh: &mut Option<usize>,
) {
    pass.set_bind_group(1, group, &[offset]);
    match &draw.mesh {
        DrawMesh::Static(geometry) => {
            let key = Arc::as_ptr(geometry) as usize;
            if *bound_mesh != Some(key) {
                pass.set_vertex_buffer(0, geometry.vertices.slice(..));
                if let Some(indices) = &geometry.indices {
                    pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                }
                *bound_mesh = Some(key);
            }
            match &geometry.indices {
                Some(_) => pass.draw_indexed(draw.range.clone(), 0, 0..1),
                None => pass.draw(draw.range.clone(), 0..1),
            }
        }
        DrawMesh::Instanced { geometry, .. } => {
            if let Some(inst_buf) = instance_buffer {
                let key = Arc::as_ptr(geometry) as usize;
                if *bound_mesh != Some(key) {
                    pass.set_vertex_buffer(0, geometry.vertices.slice(..));
                    if let Some(indices) = &geometry.indices {
                        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                    }
                    *bound_mesh = Some(key);
                }
                pass.set_vertex_buffer(1, inst_buf.slice());
                match &geometry.indices {
                    Some(_) => pass.draw_indexed(draw.range.clone(), 0, instances),
                    None => pass.draw(draw.range.clone(), instances),
                }
            }
        }
        DrawMesh::World => {
            if let Some(WorldBuffers { vertices, indices }) = world_buffer {
                if *bound_mesh != Some(0) {
                    pass.set_vertex_buffer(0, vertices.slice());
                    pass.set_index_buffer(indices.slice(), wgpu::IndexFormat::Uint32);
                    *bound_mesh = Some(0);
                }
                pass.draw_indexed(draw.range.clone(), 0, 0..1);
            }
        }
    }
}

fn fullscreen_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                // SAFETY: fullscreen triangle writes every pixel with blend disabled.
                load: wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

fn address(wrap: TextureWrap) -> wgpu::AddressMode {
    match wrap {
        TextureWrap::Repeat => wgpu::AddressMode::Repeat,
        TextureWrap::ClampToEdge => wgpu::AddressMode::ClampToEdge,
        TextureWrap::MirroredRepeat => wgpu::AddressMode::MirrorRepeat,
    }
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d { width, height, depth_or_array_layers: 1 }
}

fn depth_target(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    samples: u32,
    sampled: bool,
    transient: bool,
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    let usage = if transient {
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT_ATTACHMENT
    } else if sampled {
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC
    } else {
        wgpu::TextureUsages::RENDER_ATTACHMENT
    };
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: extent(width, height),
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn shadow_array(device: &wgpu::Device, label: &str, size: u32, layers: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: layers },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let array = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    (texture, array)
}

fn depth_state(write: bool, test: bool) -> wgpu::DepthStencilState {
    depth_state_ext(DEPTH, write, test, None, None)
}

fn depth_state_ext(
    format: wgpu::TextureFormat,
    write: bool,
    test: bool,
    polygon_offset: Option<(i32, i32)>,
    stencil: Option<StencilState>,
) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format,
        depth_write_enabled: Some(write),
        depth_compare: Some(if test { wgpu::CompareFunction::Less } else { wgpu::CompareFunction::Always }),
        stencil: wgpu_stencil_state(stencil),
        bias: depth_bias_state(polygon_offset),
    }
}

fn material_polygon_offset(material: &Material) -> Option<(i32, i32)> {
    material.polygon_offset().then(|| {
        let constant = material.polygon_offset_units().round() as i32;
        let slope_bits = material.polygon_offset_factor().to_bits() as i32;
        (constant, slope_bits)
    })
}

fn depth_bias_state(offset: Option<(i32, i32)>) -> wgpu::DepthBiasState {
    match offset {
        Some((constant, slope_bits)) => {
            wgpu::DepthBiasState { constant, slope_scale: f32::from_bits(slope_bits as u32), clamp: 0.0 }
        }
        None => wgpu::DepthBiasState::default(),
    }
}

fn wgpu_compare(func: StencilFunc) -> wgpu::CompareFunction {
    match func {
        StencilFunc::Never => wgpu::CompareFunction::Never,
        StencilFunc::Less => wgpu::CompareFunction::Less,
        StencilFunc::Equal => wgpu::CompareFunction::Equal,
        StencilFunc::LessEqual => wgpu::CompareFunction::LessEqual,
        StencilFunc::Greater => wgpu::CompareFunction::Greater,
        StencilFunc::NotEqual => wgpu::CompareFunction::NotEqual,
        StencilFunc::GreaterEqual => wgpu::CompareFunction::GreaterEqual,
        StencilFunc::Always => wgpu::CompareFunction::Always,
    }
}

fn wgpu_stencil_op(op: StencilOp) -> wgpu::StencilOperation {
    match op {
        StencilOp::Keep => wgpu::StencilOperation::Keep,
        StencilOp::Zero => wgpu::StencilOperation::Zero,
        StencilOp::Replace => wgpu::StencilOperation::Replace,
        StencilOp::IncrementClamp => wgpu::StencilOperation::IncrementClamp,
        StencilOp::DecrementClamp => wgpu::StencilOperation::DecrementClamp,
        StencilOp::IncrementWrap => wgpu::StencilOperation::IncrementWrap,
        StencilOp::DecrementWrap => wgpu::StencilOperation::DecrementWrap,
        StencilOp::Invert => wgpu::StencilOperation::Invert,
    }
}

fn wgpu_stencil_state(stencil: Option<StencilState>) -> wgpu::StencilState {
    let Some(s) = stencil else {
        return wgpu::StencilState::default();
    };
    let face = wgpu::StencilFaceState {
        compare: wgpu_compare(s.func),
        fail_op: wgpu_stencil_op(s.fail_op),
        depth_fail_op: wgpu_stencil_op(s.z_fail_op),
        pass_op: wgpu_stencil_op(s.pass_op),
    };
    wgpu::StencilState { front: face, back: face, read_mask: s.read_mask, write_mask: s.write_mask }
}

fn default_kind_depth_write(kind: PipelineKind) -> bool {
    matches!(
        kind,
        PipelineKind::OpaquePlainNoCoatBack
            | PipelineKind::OpaquePlainNoCoatFront
            | PipelineKind::OpaquePlainNoCoatDouble
            | PipelineKind::OpaquePlainBack
            | PipelineKind::OpaquePlainFront
            | PipelineKind::OpaquePlainDouble
            | PipelineKind::OpaqueNoCoatBack
            | PipelineKind::OpaqueNoCoatFront
            | PipelineKind::OpaqueNoCoatDouble
            | PipelineKind::OpaqueBack
            | PipelineKind::OpaqueFront
            | PipelineKind::OpaqueDouble
            | PipelineKind::OpaqueInstanced
            | PipelineKind::AlphaTest
            | PipelineKind::Reflector
    )
}

fn material_clipped(material: &Material) -> bool {
    material.clip_plane.is_some() || !material.clip_planes().is_empty()
}

fn uses_solid_shader(kind: PipelineKind, material: &Material) -> bool {
    let maps = [&material.emissive_map, &material.normal_map, &material.roughness_map, &material.ao_map];
    // why: on NVIDIA's Vulkan driver this shader rounds differently from fs_main, so frames would change.
    cfg!(target_os = "macos")
        && matches!(kind, PipelineKind::OpaqueInstanced | PipelineKind::AlphaTest)
        && !matches!(material.alpha_mode, AlphaMode::Mask { .. })
        && !material.wireframe
        && !material.unlit
        && !material.point_disc
        && !material.smooth_clearcoat
        && !material.uv_anisotropy
        && !material.dithering()
        && !material_has_surface_maps(material)
        && material.shadow_catcher.is_none()
        && material.matcap.is_none()
        && material.triplanar.is_none()
        && maps.into_iter().all(|map| uv_set(map.as_ref()) == 0)
}

fn draw_pipeline_key(
    samples: u32,
    kind: PipelineKind,
    material: &Material,
    scene_clipped: bool,
    depth_format: wgpu::TextureFormat,
) -> PipelineKey {
    let default_depth_write = default_kind_depth_write(kind);
    PipelineKey {
        samples,
        kind,
        solid: uses_solid_shader(kind, material),
        clipped: scene_clipped || material_clipped(material),
        depth_write: material.depth_write().unwrap_or(default_depth_write),
        color_write: material.color_write(),
        polygon_offset: material_polygon_offset(material),
        stencil: material.stencil(),
        depth_format,
        soft: material.soft() > 0.0 && kind.takes_soft(),
    }
}

fn scene_has_stencil(scene: &Scene) -> bool {
    scene.objects.iter().any(|object| match object {
        Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } => material.stencil().is_some(),
        _ => false,
    })
}

fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        2 => Float32x2,
        3 => Float32x4,
        4 => Float32x3,
        13 => Float32x2
    ];
    wgpu::VertexBufferLayout {
        array_stride: (VERTEX_FLOATS * 4) as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRIBUTES,
    }
}

fn plain_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRIBUTES: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
    wgpu::VertexBufferLayout {
        array_stride: (VERTEX_FLOATS * 4) as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRIBUTES,
    }
}

fn opaque_no_coat_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        2 => Float32x2,
        3 => Float32x4
    ];
    wgpu::VertexBufferLayout {
        array_stride: (VERTEX_FLOATS * 4) as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRIBUTES,
    }
}

fn shadow_catcher_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRIBUTES: [wgpu::VertexAttribute; 3] = [
        wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
        wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 12, shader_location: 1 },
        wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 32, shader_location: 3 },
    ];
    wgpu::VertexBufferLayout {
        array_stride: (VERTEX_FLOATS * 4) as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRIBUTES,
    }
}

fn shadow_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRIBUTES: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];
    wgpu::VertexBufferLayout {
        array_stride: (VERTEX_FLOATS * 4) as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRIBUTES,
    }
}

fn instance_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRIBUTES: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
        5 => Float32x4,
        6 => Float32x4,
        7 => Float32x4,
        8 => Float32x4,
        9 => Float32x3,
        10 => Float32x3,
        11 => Float32x3,
        12 => Float32x4
    ];
    wgpu::VertexBufferLayout {
        array_stride: (INSTANCE_FLOATS * 4) as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRIBUTES,
    }
}

fn scene_has_normal_transparent(scene: &Scene) -> bool {
    scene.objects.iter().any(|object| match object {
        Object::Mesh { mesh, material, .. } => {
            !mesh.indices.is_empty()
                && mesh_uses_world_triangles(mesh, material)
                && material.blending == Blending::Normal
        }
        Object::InstancedMesh { mesh, material, instances, .. } => {
            !mesh.indices.is_empty()
                && !instances.is_empty()
                && material.blending == Blending::Normal
                && (material.is_transparent()
                    || (material.alpha_mode == AlphaMode::Auto
                        && (mesh.colors.iter().any(|c| c.w < 1.0) || instances.iter().any(|i| i.color.w < 1.0))))
        }
        Object::Line { color, colors, .. } | Object::LineSegments { color, colors, .. } => {
            color.w < 1.0 || colors.iter().any(|c| c.w < 1.0)
        }
        Object::Points { positions, blending, .. } => !positions.is_empty() && *blending == Blending::Normal,
        Object::Sprite { blending, .. } => *blending == Blending::Normal,
        Object::Reflector { .. } | Object::ContactShadows { .. } | Object::Volume(_) => false,
    })
}

fn mesh_uses_world_triangles(mesh: &Mesh, material: &Material) -> bool {
    material.is_transparent()
        || (material.shader.is_none()
            && material.alpha_mode == AlphaMode::Auto
            && mesh.colors.iter().any(|color| color.w < 1.0))
}

fn split_instances<'a>(
    mesh: &Mesh,
    material: &Material,
    instances: &'a [Instance],
    has_normal_transparent: bool,
) -> (Cow<'a, [Instance]>, Cow<'a, [Instance]>) {
    let (all, none) = (Cow::Borrowed(instances), Cow::Borrowed(&[][..]));
    if matches!(material.blending, Blending::Additive | Blending::Multiply) {
        return if has_normal_transparent { (none, all) } else { (all, none) };
    }
    if material.is_transparent() {
        return (none, all);
    }
    if material.alpha_mode != AlphaMode::Auto {
        return (all, none);
    }
    if mesh.colors.iter().any(|color| color.w < 1.0) {
        return (none, all);
    }
    if instances.iter().all(|instance| instance.color.w >= 1.0) {
        return (all, none);
    }
    let (solid, translucent): (Vec<Instance>, Vec<Instance>) =
        instances.iter().cloned().partition(|instance| instance.color.w >= 1.0);
    (Cow::Owned(solid), Cow::Owned(translucent))
}

fn push_instanced_draws(
    geometry: Arc<Geometry>,
    parent_matrix: &Mat4,
    material: &Material,
    instances: &[Instance],
    maps: DrawMaps,
    shader_maps: Option<Box<ShaderMapBindings>>,
    samples: u32,
    scene_clipped: bool,
    depth_format: wgpu::TextureFormat,
    pipeline: PipelineKind,
    custom_batch: Option<[Option<(usize, u32)>; 2]>,
    casts_shadow: bool,
    shadows: bool,
    alignment: u64,
    shadow_boxes: &mut Vec<BoundBox>,
    has_casters: &mut bool,
    instance_floats: &mut Vec<f32>,
    draw_bytes: &mut Vec<u8>,
    draws: &mut Vec<PreparedDraw>,
) -> Result<()> {
    let mut normal_insts: Vec<(Mat4, Vec4)> = Vec::new();
    let mut mirrored_insts: Vec<(Mat4, Vec4)> = Vec::new();
    for inst in instances {
        let combined = *parent_matrix * inst.matrix;
        check_transform(&combined)?;
        if casts_shadow
            && shadows
            && let Some([min, max]) = geometry.local_bounds
        {
            shadow_boxes.push(caster_box(material, min, max, combined));
            *has_casters = true;
        }
        if combined.determinant() < 0.0 {
            mirrored_insts.push((combined, inst.color));
        } else {
            normal_insts.push((combined, inst.color));
        }
    }
    let count = geometry.count;
    let batches: [(bool, Vec<(Mat4, Vec4)>); 2] = [(false, normal_insts), (true, mirrored_insts)];
    let mut maps_opt = Some(maps);
    for (batch_idx, (mirrored, batch)) in batches.into_iter().enumerate() {
        if batch.is_empty() {
            continue;
        }
        let start = (instance_floats.len() / INSTANCE_FLOATS) as u32;
        instance_floats.reserve(batch.len() * INSTANCE_FLOATS);
        let mut world_bounds: Option<[Vec3; 2]> = None;
        for (model, color) in &batch {
            let n = Mat3::from_mat4(*model).inverse().transpose();
            instance_floats.extend_from_slice(&model.to_cols_array());
            instance_floats.extend_from_slice(&n.x_axis.to_array());
            instance_floats.extend_from_slice(&n.y_axis.to_array());
            instance_floats.extend_from_slice(&n.z_axis.to_array());
            instance_floats.extend_from_slice(&color.to_array());
            if let Some([bmin, bmax]) = cull_bounds(material, geometry.local_bounds, model) {
                world_bounds = Some(match world_bounds {
                    Some([cur_min, cur_max]) => [cur_min.min(bmin), cur_max.max(bmax)],
                    None => [bmin, bmax],
                });
            }
        }
        let end = (instance_floats.len() / INSTANCE_FLOATS) as u32;
        let draw_offset = draw_bytes.len() as u32;
        push_draw(draw_bytes, material, &Mat4::IDENTITY, mirrored, alignment);
        let draw_maps = maps_opt.take().unwrap_or_else(|| draws.last().expect("previous batch").maps.clone());
        let pipeline_key = draw_pipeline_key(samples, pipeline, material, scene_clipped, depth_format);
        draws.push(PreparedDraw {
            mesh: DrawMesh::Instanced { geometry: geometry.clone(), instances: start..end },
            range: 0..count,
            maps: draw_maps,
            shader_maps: shader_maps.clone(),
            pipeline,
            pipeline_key,
            stencil_ref: material.stencil().map(|s| s.ref_value),
            render_order: material.render_order(),
            casts_shadow,
            clipped: material_clipped(material),
            draw_offset,
            custom: custom_batch.and_then(|pair| pair[batch_idx]),
            camera_dist_sq: 0.0,
            world_bounds,
        });
    }
    Ok(())
}

fn transform_aabb(min: Vec3, max: Vec3, matrix: &Mat4) -> [Vec3; 2] {
    let center = (min + max) * 0.5;
    let half = (max - min) * 0.5;
    let world_center = matrix.transform_point3(center);
    let world_half = matrix.x_axis.truncate().abs() * half.x
        + matrix.y_axis.truncate().abs() * half.y
        + matrix.z_axis.truncate().abs() * half.z;
    [world_center - world_half, world_center + world_half]
}

fn cull_bounds(material: &Material, local: Option<[Vec3; 2]>, matrix: &Mat4) -> Option<[Vec3; 2]> {
    local.filter(|_| !material.displaces()).map(|[min, max]| transform_aabb(min, max, matrix))
}

fn displaced_reach(displaced: bool, min: Vec3, max: Vec3) -> Vec3 {
    if displaced { Vec3::splat(0.5 * min.distance(max)) } else { Vec3::ZERO }
}

fn caster_box(material: &Material, min: Vec3, max: Vec3, matrix: Mat4) -> BoundBox {
    let displaced = material.displaces();
    let reach = displaced_reach(displaced, min, max);
    BoundBox { min: min - reach, max: max + reach, matrix, caster: true, displaced }
}

fn contact_casters(
    contact: &Contact,
    draws: &[PreparedDraw],
    draw_bytes: &[u8],
    instance_floats: &[f32],
    displaced: impl Fn(usize) -> bool,
) -> Vec<(usize, std::ops::Range<u32>)> {
    let mut casters: Vec<(usize, std::ops::Range<u32>)> = Vec::new();
    for (index, draw) in draws.iter().enumerate().filter(|(_, draw)| draw.casts_shadow) {
        let (DrawMesh::Static(geometry) | DrawMesh::Instanced { geometry, .. }) = &draw.mesh else {
            continue;
        };
        let Some([min, max]) = geometry.local_bounds else {
            continue;
        };
        let reach = displaced_reach(draw.custom.is_some_and(|(shader, _)| displaced(shader)), min, max);
        for instance in draw.instances() {
            let model = if let DrawMesh::Instanced { .. } = draw.mesh {
                Mat4::from_cols_slice(&instance_floats[instance as usize * INSTANCE_FLOATS..][..16])
            } else {
                let at = draw.draw_offset as usize;
                Mat4::from_cols_array(&bytemuck::pod_read_unaligned(&draw_bytes[at..at + size_of::<Mat4>()]))
            };
            if !contact.catches([min - reach, max + reach], &model) {
                continue;
            }
            match casters.last_mut() {
                Some((last, range)) if *last == index && range.end == instance => range.end += 1,
                _ => casters.push((index, instance..instance + 1)),
            }
        }
    }
    casters
}

fn frustum_planes(vp: Mat4) -> [Vec4; 6] {
    let r0 = vp.row(0);
    let r1 = vp.row(1);
    let r2 = vp.row(2);
    let r3 = vp.row(3);
    [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r2, r3 - r2]
}

fn aabb_in_frustum(planes: &[Vec4; 6], min: Vec3, max: Vec3) -> bool {
    if !min.is_finite() || !max.is_finite() {
        return true;
    }
    for &p in planes {
        let px = if p.x >= 0.0 { max.x } else { min.x };
        let py = if p.y >= 0.0 { max.y } else { min.y };
        let pz = if p.z >= 0.0 { max.z } else { min.z };
        if p.x * px + p.y * py + p.z * pz + p.w < 0.0 {
            return false;
        }
    }
    true
}

fn draw_dist_sq(local_bounds: Option<[Vec3; 2]>, matrix: &Mat4, eye: Vec3) -> f32 {
    let center = match local_bounds {
        Some([min, max]) => matrix.transform_point3((min + max) * 0.5),
        None => matrix.w_axis.truncate(),
    };
    center.distance_squared(eye)
}

fn vertex(position: Vec3, normal: Vec3, [uv, uv1]: [Vec2; 2], color: Vec4, bary: Vec3) -> [f32; VERTEX_FLOATS] {
    [
        position.x, position.y, position.z, normal.x, normal.y, normal.z, uv.x, uv.y, color.x, color.y, color.z,
        color.w, bary.x, bary.y, bary.z, uv1.x, uv1.y,
    ]
}

const CORNERS: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];

fn upload_mesh(device: &wgpu::Device, mesh: &Mesh, shape: Shape) -> Geometry {
    let attributes = |index: usize, normal: Vec3, bary: Vec3| {
        vertex(
            mesh.positions[index],
            normal,
            [&mesh.uvs, &mesh.uvs1].map(|uvs| uvs.get(index).copied().unwrap_or(Vec2::ZERO)),
            mesh.colors.get(index).copied().unwrap_or(Vec4::ONE),
            bary,
        )
    };
    let mut floats = Vec::new();
    let (indices, count) = match shape {
        Shape::Smooth => {
            for (index, normal) in mesh.normals.iter().enumerate() {
                floats.extend_from_slice(&attributes(index, *normal, Vec3::ZERO));
            }
            let buffer = init_buffer(
                device,
                &wgpu::util::BufferInitDescriptor {
                    label: Some("supermotion-3d indices"),
                    contents: bytemuck::cast_slice(&mesh.indices),
                    usage: wgpu::BufferUsages::INDEX,
                },
            );
            (Some(buffer), mesh.indices.len() as u32)
        }
        Shape::Expanded { flat } => {
            for face in mesh.indices.as_chunks::<3>().0 {
                let corners = face.map(|index| mesh.positions[index as usize]);
                let normal = face_normal(corners[0], corners[1], corners[2]);
                for (corner, bary) in face.iter().zip(CORNERS) {
                    let index = *corner as usize;
                    floats.extend_from_slice(&attributes(index, if flat { normal } else { mesh.normals[index] }, bary));
                }
            }
            (None, mesh.indices.len() as u32 / 3 * 3)
        }
    };
    let vertices = init_buffer(
        device,
        &wgpu::util::BufferInitDescriptor {
            label: Some("supermotion-3d vertices"),
            contents: bytemuck::cast_slice(&floats),
            usage: wgpu::BufferUsages::VERTEX,
        },
    );
    let has_vertex_alpha = mesh.colors.iter().any(|color| color.w < 1.0);
    let has_vertex_color = mesh.colors.iter().any(|color| *color != Vec4::ONE);
    Geometry { vertices, indices, count, local_bounds: local_bounds(mesh), has_vertex_alpha, has_vertex_color }
}

fn pipeline_kind(
    material: &Material,
    mirrored: bool,
    has_vertex_alpha: bool,
    has_vertex_color: bool,
    transparent: bool,
) -> PipelineKind {
    if material.shader.is_some() {
        return match material.blending {
            Blending::Additive => PipelineKind::CustomAdditive,
            Blending::Multiply => PipelineKind::CustomMultiply,
            Blending::Normal if transparent => PipelineKind::CustomTransparent,
            Blending::Normal => PipelineKind::CustomOpaque,
        };
    }
    if !material.depth_test {
        return match material.blending {
            Blending::Additive => PipelineKind::AdditiveNoDepth,
            Blending::Multiply => PipelineKind::MultiplyNoDepth,
            Blending::Normal => PipelineKind::TransparentNoDepth,
        };
    }
    if material.blending == Blending::Additive {
        return PipelineKind::Additive;
    }
    if material.blending == Blending::Multiply {
        return PipelineKind::Multiply;
    }
    if transparent {
        if material.shadow_catcher.is_some()
            && !material.wireframe
            && !matches!(material.alpha_mode, AlphaMode::Mask { .. })
            && material.texture.is_none()
        {
            return PipelineKind::ShadowCatcher;
        }
        if material.transmission > 0.0 {
            return PipelineKind::Refractive;
        }
        if !material.wireframe
            && !material.unlit
            && !material.has_extra_maps()
            && !matches!(material.alpha_mode, AlphaMode::Mask { .. })
            && material.shadow_catcher.is_none()
            && material.alpha_mode != AlphaMode::Opaque
            && material.soft() <= 0.0
        {
            return if material.double_sided { PipelineKind::TransparentDouble } else { PipelineKind::TransparentBack };
        }
        return PipelineKind::Transparent;
    }
    let solid = !material.wireframe
        && !material.unlit
        && !material.has_extra_maps()
        && !matches!(material.alpha_mode, AlphaMode::Mask { .. })
        && material.shadow_catcher.is_none()
        && (material.alpha_mode == AlphaMode::Opaque
            || (material.color.w >= 1.0
                && !has_vertex_alpha
                && material.texture.as_ref().is_none_or(|texture| !texture.has_alpha)));
    if !solid {
        return PipelineKind::AlphaTest;
    }
    let plain = material.texture.is_none() && !has_vertex_color;
    let no_coat = material.clearcoat <= 0.0
        && material.specular == 1.0
        && material.specular_color == Vec3::ONE
        && material.sheen <= 0.0
        && material.toon_steps == 0
        && material.anisotropy <= 0.0
        && material.iridescence <= 0.0
        && material.subsurface <= 0.0
        && material.transmission <= 0.0;
    let opaque_no_coat = no_coat && material.triplanar.is_none();
    if material.double_sided {
        if plain && no_coat {
            PipelineKind::OpaquePlainNoCoatDouble
        } else if plain {
            PipelineKind::OpaquePlainDouble
        } else if opaque_no_coat {
            PipelineKind::OpaqueNoCoatDouble
        } else {
            PipelineKind::OpaqueDouble
        }
    } else if mirrored {
        if plain && no_coat {
            PipelineKind::OpaquePlainNoCoatFront
        } else if plain {
            PipelineKind::OpaquePlainFront
        } else if opaque_no_coat {
            PipelineKind::OpaqueNoCoatFront
        } else {
            PipelineKind::OpaqueFront
        }
    } else if plain && no_coat {
        PipelineKind::OpaquePlainNoCoatBack
    } else if plain {
        PipelineKind::OpaquePlainBack
    } else if opaque_no_coat {
        PipelineKind::OpaqueNoCoatBack
    } else {
        PipelineKind::OpaqueBack
    }
}

fn same_opt_tex(a: &Option<Arc<Texture>>, b: &Option<Arc<Texture>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(ta), Some(tb)) => Arc::ptr_eq(ta, tb),
        _ => false,
    }
}

fn same_surface_maps(a: &Material, b: &Material) -> bool {
    let base = match (&a.surface_maps, &b.surface_maps) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || surface_key(a.slots()) == surface_key(b.slots()),
        _ => false,
    };
    let same_ref = |x: Option<&Arc<Texture>>, y: Option<&Arc<Texture>>| match (x, y) {
        (None, None) => true,
        (Some(tx), Some(ty)) => Arc::ptr_eq(tx, ty),
        _ => false,
    };
    base && same_ref(a.alpha_map(), b.alpha_map())
        && same_ref(a.light_map(), b.light_map())
        && same_ref(a.gradient_map(), b.gradient_map())
}

fn same_material(a: &Material, b: &Material) -> bool {
    a.light_mask() == b.light_mask()
        && same_opt_tex(&a.texture, &b.texture)
        && same_opt_tex(&a.matcap, &b.matcap)
        && same_opt_tex(&a.emissive_map, &b.emissive_map)
        && same_opt_tex(&a.normal_map, &b.normal_map)
        && same_opt_tex(&a.roughness_map, &b.roughness_map)
        && same_opt_tex(&a.ao_map, &b.ao_map)
        && a.normal_scale.to_bits() == b.normal_scale.to_bits()
        && a.ao_strength.to_bits() == b.ao_strength.to_bits()
        && a.metalness_from_roughness == b.metalness_from_roughness
        && same_surface_maps(a, b)
        && a.iridescence_thickness_min.to_bits() == b.iridescence_thickness_min.to_bits()
        && a.specular.to_bits() == b.specular.to_bits()
        && a.specular_color.to_array().map(f32::to_bits) == b.specular_color.to_array().map(f32::to_bits)
        && a.dispersion.to_bits() == b.dispersion.to_bits()
        && a.triplanar.map(f32::to_bits) == b.triplanar.map(f32::to_bits)
        && a.subsurface.to_bits() == b.subsurface.to_bits()
        && a.subsurface_color.to_array().map(f32::to_bits) == b.subsurface_color.to_array().map(f32::to_bits)
        && a.clearcoat_normal_scale.to_bits() == b.clearcoat_normal_scale.to_bits()
        && a.smooth_clearcoat == b.smooth_clearcoat
        && a.uv_anisotropy == b.uv_anisotropy
        && a.unlit == b.unlit
        && a.blending == b.blending
        && a.color.to_array().map(f32::to_bits) == b.color.to_array().map(f32::to_bits)
        && a.metalness.to_bits() == b.metalness.to_bits()
        && a.roughness.to_bits() == b.roughness.to_bits()
        && a.clearcoat.to_bits() == b.clearcoat.to_bits()
        && a.clearcoat_roughness.to_bits() == b.clearcoat_roughness.to_bits()
        && a.sheen.to_bits() == b.sheen.to_bits()
        && a.sheen_color.to_array().map(f32::to_bits) == b.sheen_color.to_array().map(f32::to_bits)
        && a.sheen_roughness.to_bits() == b.sheen_roughness.to_bits()
        && a.toon_steps == b.toon_steps
        && a.anisotropy.to_bits() == b.anisotropy.to_bits()
        && a.anisotropy_rotation.to_bits() == b.anisotropy_rotation.to_bits()
        && a.iridescence.to_bits() == b.iridescence.to_bits()
        && a.iridescence_ior.to_bits() == b.iridescence_ior.to_bits()
        && a.iridescence_thickness.to_bits() == b.iridescence_thickness.to_bits()
        && a.emissive.to_array().map(f32::to_bits) == b.emissive.to_array().map(f32::to_bits)
        && a.emissive_from_color.to_bits() == b.emissive_from_color.to_bits()
        && a.wireframe == b.wireframe
        && a.flat_shading == b.flat_shading
        && a.double_sided == b.double_sided
        && a.alpha_mode == b.alpha_mode
        && a.shadow_catcher.map(f32::to_bits) == b.shadow_catcher.map(f32::to_bits)
        && a.cast_shadow == b.cast_shadow
        && a.receive_shadow == b.receive_shadow
        && a.clip_plane.map(|p| p.to_array().map(f32::to_bits)) == b.clip_plane.map(|p| p.to_array().map(f32::to_bits))
        && a.clip_planes().len() == b.clip_planes().len()
        && a.clip_planes()
            .iter()
            .zip(b.clip_planes())
            .all(|(x, y)| x.to_array().map(f32::to_bits) == y.to_array().map(f32::to_bits))
        && a.point_disc == b.point_disc
        && a.depth_test == b.depth_test
        && a.depth_write() == b.depth_write()
        && a.color_write() == b.color_write()
        && a.polygon_offset() == b.polygon_offset()
        && a.polygon_offset_factor().to_bits() == b.polygon_offset_factor().to_bits()
        && a.polygon_offset_units().to_bits() == b.polygon_offset_units().to_bits()
        && a.stencil() == b.stencil()
        && a.render_order() == b.render_order()
        && a.dithering() == b.dithering()
        && a.light_map_intensity().to_bits() == b.light_map_intensity().to_bits()
        && a.soft().to_bits() == b.soft().to_bits()
        && a.transmission.to_bits() == b.transmission.to_bits()
        && a.ior.to_bits() == b.ior.to_bits()
        && a.thickness.to_bits() == b.thickness.to_bits()
        && a.attenuation_color.to_array().map(f32::to_bits) == b.attenuation_color.to_array().map(f32::to_bits)
        && a.attenuation_distance.to_bits() == b.attenuation_distance.to_bits()
        && a.shader == b.shader
}

fn check_mesh_object(matrix: &Mat4, material: &Material) -> Result<()> {
    check_transform(matrix)?;
    material.check()?;
    if let Some(plane) = material.clip_plane {
        check_clip_plane(plane)?;
    }
    Ok(())
}

impl WorldScene {
    fn material(&mut self, material: &Material, matrix: Mat4) -> usize {
        if let Some(index) = self.materials.iter().position(|(held, at)| *at == matrix && same_material(held, material))
        {
            return index;
        }
        self.materials.push((material.clone(), matrix));
        self.materials.len() - 1
    }

    fn mesh(&mut self, mesh: &Mesh, matrix: &Mat4, material: &Material, tint: Vec4) {
        let displaced = material.displaces();
        let index = self.material(material, if displaced { *matrix } else { Mat4::IDENTITY });
        let normal_matrix = Mat3::from_mat4(*matrix).inverse().transpose();
        let mirrored = matrix.determinant() < 0.0;
        // why: a triangle that faces away from the camera can face its mirror image.
        let cull_back = !material.double_sided && !displaced && !self.reflected;
        let sorted = material.is_transparent() || material.shader.is_some();
        let split = material.flat_shading || material.wireframe || material.shader.is_some();
        let color = |index: usize| mesh.colors.get(index).copied().unwrap_or(Vec4::ONE) * tint;
        let place = |index: usize, flat: Option<Vec3>, bary: Vec3| {
            let (position, smooth) = if displaced {
                (mesh.positions[index], mesh.normals[index])
            } else {
                let normal = (normal_matrix * mesh.normals[index]).normalize_or(Vec3::Y);
                (matrix.transform_point3(mesh.positions[index]), normal)
            };
            let uv = [&mesh.uvs, &mesh.uvs1].map(|uvs| uvs.get(index).copied().unwrap_or(Vec2::ZERO));
            vertex(position, flat.unwrap_or(smooth), uv, color(index), bary)
        };
        let first = self.next_vertex();
        if !split {
            self.floats.reserve(mesh.positions.len() * VERTEX_FLOATS);
            (0..mesh.positions.len()).for_each(|index| self.floats.extend(place(index, None, Vec3::ZERO)));
        }
        let translucent = tint.w < 1.0 || mesh.colors.iter().any(|color| color.w < 1.0);
        for (triangle, face) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
            let order = if mirrored { [face[0], face[2], face[1]] } else { *face };
            let world = order.map(|index| matrix.transform_point3(mesh.positions[index as usize]));
            let cross = (world[1] - world[0]).cross(world[2] - world[0]);
            if cull_back && cross.dot(self.eye - world[0]) < -1e-6 {
                continue;
            }
            let corners = if split {
                let flat = material.flat_shading.then(|| {
                    if displaced {
                        let [a, b, c] = face.map(|index| mesh.positions[index as usize]);
                        face_normal(a, b, c)
                    } else {
                        cross.normalize_or(Vec3::Y)
                    }
                });
                let next = self.next_vertex();
                for (index, bary) in order.into_iter().zip(CORNERS) {
                    self.floats.extend(place(index as usize, flat, bary));
                }
                [next, next + 1, next + 2]
            } else {
                order.map(|index| first + index)
            };
            let key = match mesh.laid_on.get(triangle) {
                Some(&under) => distance_in_front(matrix.transform_point3(under), self.eye),
                None => ((world[0] + world[1] + world[2]) * (1.0 / 3.0)).distance_squared(self.eye),
            };
            let transparent = sorted || (translucent && order.iter().any(|&index| color(index as usize).w < 1.0));
            let out = if transparent { &mut self.transparent } else { &mut self.opaque };
            out.push(WorldTriangle { corners, key, material: index });
        }
    }

    fn next_vertex(&self) -> u32 {
        (self.floats.len() / VERTEX_FLOATS) as u32
    }

    fn triangle(&mut self, corners: [WVertex; 3], material: usize, key: f32, transparent: bool) {
        let corners = push_corners(&mut self.floats, corners);
        let out = if transparent { &mut self.transparent } else { &mut self.opaque };
        out.push(WorldTriangle { corners, key, material });
    }

    fn triangle_with_attrs(
        &mut self,
        corners: [WVertex; 3],
        material: usize,
        key: f32,
        transparent: bool,
        attrs: [f32; 4],
    ) {
        let next = (self.floats.len() / VERTEX_FLOATS) as u32;
        let packed = Vec3::new(attrs[0], attrs[1], attrs[2]);
        for corner in corners {
            let WVertex { world, normal, uv, color, .. } = corner;
            self.floats.extend(vertex(world, normal, [uv, Vec2::new(attrs[3], 0.0)], color, packed));
        }
        let out = if transparent { &mut self.transparent } else { &mut self.opaque };
        out.push(WorldTriangle { corners: [next, next + 1, next + 2], key, material });
    }

    fn back_to_front(&self) -> Vec<usize> {
        let layers: Vec<(i32, bool)> =
            self.materials.iter().map(|(material, _)| (material.render_order(), material.transmission > 0.0)).collect();
        let mut keys: Vec<(i32, u64)> = self
            .transparent
            .iter()
            .enumerate()
            .map(|(index, triangle)| {
                let (render_order, refractive) = layers[triangle.material];
                let farthest_first = u64::from(!ordered_bits(triangle.key)) << 31;
                (render_order, (u64::from(!refractive) << 63) | farthest_first | index as u64)
            })
            .collect();
        keys.sort_unstable();
        keys.into_iter().map(|(_, key)| (key & ((1 << 31) - 1)) as usize).collect()
    }
}

fn push_corners(floats: &mut Vec<f32>, corners: [WVertex; 3]) -> [u32; 3] {
    let next = (floats.len() / VERTEX_FLOATS) as u32;
    for (corner, bary) in corners.into_iter().zip(CORNERS) {
        let WVertex { world, normal, uv, uv1, color } = corner;
        floats.extend(vertex(world, normal, [uv, uv1], color, bary));
    }
    [next, next + 1, next + 2]
}

fn box_corners(min: Vec3, max: Vec3) -> [Vec3; 8] {
    [
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(max.x, min.y, min.z),
        Vec3::new(min.x, max.y, min.z),
        Vec3::new(max.x, max.y, min.z),
        Vec3::new(min.x, min.y, max.z),
        Vec3::new(max.x, min.y, max.z),
        Vec3::new(min.x, max.y, max.z),
        Vec3::new(max.x, max.y, max.z),
    ]
}

fn unclipped_fs_entry(entry: &'static str) -> &'static str {
    match entry {
        "fs_plain_no_coat" => "fs_plain_no_coat_unclipped",
        "fs_plain_no_coat_double" => "fs_plain_no_coat_double_unclipped",
        "fs_plain" => "fs_plain_unclipped",
        "fs_plain_double" => "fs_plain_double_unclipped",
        "fs_opaque_no_coat" => "fs_opaque_no_coat_unclipped",
        "fs_opaque_no_coat_double" => "fs_opaque_no_coat_double_unclipped",
        "fs_opaque" => "fs_opaque_unclipped",
        "fs_opaque_double" => "fs_opaque_double_unclipped",
        "fs_transparent" => "fs_transparent_unclipped",
        "fs_transparent_double" => "fs_transparent_double_unclipped",
        "fs_transparent_focus" => "fs_transparent_focus_unclipped",
        "fs_transparent_double_focus" => "fs_transparent_double_focus_unclipped",
        _ => entry,
    }
}

fn pack_shadow_first(first: usize, array_first: usize) -> f32 {
    (first | (array_first << 6)) as f32
}

fn shadow_face_is_empty(layer: &ShadowLayer, has_casters_in_frustum: bool) -> bool {
    !has_casters_in_frustum || layer.bounds[0] >= layer.bounds[2] || layer.bounds[1] >= layer.bounds[3]
}

const DRAW_MODEL_END: usize = 64;
const DRAW_FLAGS_W_OFFSET: usize = 348;
const DRAW_CLIP_PLANE_OFFSET: usize = 352;
const DRAW_CLIP_PLANE_END: usize = 368;
const DRAW_EXTRA_CLIPS_OFFSET: usize = 480;
const DRAW_EXTRA_CLIPS_END: usize = 544;
const DRAW_EXTRA_CLIP_COUNT_OFFSET: usize = 544;
const DRAW_EXTRA_CLIP_COUNT_END: usize = 548;
const DRAW_PRIMARY_CLIP_BIT: u32 = 1 << 10;

fn hash_shadow_draw_uniforms(
    clipped: bool,
    custom: Option<(usize, u32)>,
    draw_offset: u32,
    draw_bytes: &[u8],
    shader_bytes: &[u8],
    hasher: &mut rustc_hash::FxHasher,
) {
    use std::hash::Hash;
    clipped.hash(hasher);
    let draw_start = draw_offset as usize;
    let draw_end = (draw_start + DRAW_BYTES as usize).min(draw_bytes.len());
    if draw_start < draw_end {
        let slice = &draw_bytes[draw_start..draw_end];
        if custom.is_some() || slice.len() < DRAW_BYTES as usize {
            slice.hash(hasher);
        } else {
            slice[..DRAW_MODEL_END].hash(hasher);
            if clipped {
                let bits = u32::from_le_bytes(
                    slice[DRAW_FLAGS_W_OFFSET..DRAW_FLAGS_W_OFFSET + 4].try_into().expect("4 bytes"),
                );
                (bits & DRAW_PRIMARY_CLIP_BIT).hash(hasher);
                slice[DRAW_CLIP_PLANE_OFFSET..DRAW_CLIP_PLANE_END].hash(hasher);
                slice[DRAW_EXTRA_CLIPS_OFFSET..DRAW_EXTRA_CLIPS_END].hash(hasher);
                slice[DRAW_EXTRA_CLIP_COUNT_OFFSET..DRAW_EXTRA_CLIP_COUNT_END].hash(hasher);
            }
        }
    }
    if let Some((idx, offset)) = custom {
        idx.hash(hasher);
        offset.hash(hasher);
        let s_start = offset as usize;
        let s_end = (s_start + SHADER_PARAMS_BYTES as usize).min(shader_bytes.len());
        if s_start < s_end {
            shader_bytes[s_start..s_end].hash(hasher);
        }
    }
}

fn shadow_layer_key(
    layer: &ShadowLayer,
    is_empty: bool,
    visible: &[&PreparedDraw],
    draw_bytes: &[u8],
    instance_bytes: &[u8],
    shader_bytes: &[u8],
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = rustc_hash::FxHasher::default();
    layer.is_point.hash(&mut hasher);
    layer.array_layer.hash(&mut hasher);
    layer.size.hash(&mut hasher);
    is_empty.hash(&mut hasher);
    if is_empty {
        return hasher.finish();
    }
    for value in layer.view_projection.to_cols_array() {
        value.to_bits().hash(&mut hasher);
    }
    for value in layer.bounds {
        value.to_bits().hash(&mut hasher);
    }
    visible.len().hash(&mut hasher);
    for draw in visible {
        match &draw.mesh {
            DrawMesh::Static(geometry) => {
                0u8.hash(&mut hasher);
                (Arc::as_ptr(geometry) as usize).hash(&mut hasher);
                geometry.count.hash(&mut hasher);
            }
            DrawMesh::Instanced { geometry, instances } => {
                1u8.hash(&mut hasher);
                (Arc::as_ptr(geometry) as usize).hash(&mut hasher);
                geometry.count.hash(&mut hasher);
                let start = instances.start as usize * INSTANCE_FLOATS * 4;
                let end = (instances.end as usize * INSTANCE_FLOATS * 4).min(instance_bytes.len());
                if start < end {
                    instance_bytes[start..end].hash(&mut hasher);
                }
            }
            DrawMesh::World => {
                2u8.hash(&mut hasher);
            }
        }
        draw.range.start.hash(&mut hasher);
        draw.range.end.hash(&mut hasher);
        hash_shadow_draw_uniforms(draw.clipped, draw.custom, draw.draw_offset, draw_bytes, shader_bytes, &mut hasher);
    }
    hasher.finish()
}

fn shadow_set(scene: &Scene, boxes: &[BoundBox], stride: u64) -> Result<Option<ShadowSet>> {
    if boxes.is_empty() || !scene.lights.iter().any(shadow::casts) {
        return Ok(None);
    }
    let world_corners =
        || boxes.iter().flat_map(|b| box_corners(b.min, b.max).map(|corner| b.matrix.transform_point3(corner)));
    let (low, high) = world_corners()
        .fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(low, high), point| (low.min(point), high.max(point)));
    let center = (low + high) / 2.0;
    let radius = world_corners().map(|point| point.distance_squared(center)).fold(0.0f32, f32::max).sqrt().max(1e-3);
    let plans = shadow::plan(&scene.lights, center, radius, scene.shadow_map_type)?;
    let layer_count: usize = plans.iter().map(|plan| plan.view_projections.len()).sum();
    let casters: Vec<&BoundBox> = boxes.iter().filter(|b| b.caster).collect();
    let mut bytes = vec![0u8; layer_count * stride as usize];
    let mut lights = Vec::new();
    let mut layers = Vec::with_capacity(layer_count);
    let mut dir_layers = 0u32;
    let mut point_layers = 0u32;
    for (light_index, light) in scene.lights.iter().enumerate() {
        if !shadow::casts(light) {
            continue;
        }
        let is_point = matches!(light.kind, LightKind::Point);
        let plan = &plans[lights.len()];
        let first = layers.len();
        let array_first = if is_point { point_layers as usize } else { dir_layers as usize };
        for (face, &view_projection) in plan.view_projections.iter().enumerate() {
            let array_layer = if is_point {
                let id = point_layers;
                point_layers += 1;
                id
            } else {
                let id = dir_layers;
                dir_layers += 1;
                id
            };
            layers.push(ShadowLayer {
                view_projection,
                size: plan.size as u32,
                texel: plan.texel,
                depth_bias: plan.depth_bias,
                bounds: texel_bounds(
                    view_projection,
                    plan.depth_bias,
                    &casters,
                    plan.size as f32,
                    plan.softness,
                    plan.shadow_radius,
                ),
                is_point,
                array_layer,
            });
            let at = (first + face) * stride as usize;
            bytes[at..at + SHADOW_LAYER_BYTES as usize]
                .copy_from_slice(bytemuck::cast_slice(&view_projection.to_cols_array()));
        }
        lights.push(ShadowLight {
            light: light_index,
            first,
            array_first,
            size: plan.size as f32,
            softness: plan.softness,
            strength: plan.strength,
            radius: plan.shadow_radius,
        });
    }
    let size =
        layers.iter().filter(|layer| !layer.is_point).map(|layer| layer.size).max().unwrap_or(1).next_power_of_two();
    let point_size =
        layers.iter().filter(|layer| layer.is_point).map(|layer| layer.size).max().map_or(0, u32::next_power_of_two);
    Ok(Some(ShadowSet { lights, layers, size, point_size, dir_layers, point_layers, bytes }))
}

fn texel_bounds(
    view_projection: Mat4,
    depth_bias: DepthBias,
    casters: &[&BoundBox],
    size: f32,
    softness: f32,
    shadow_radius: f32,
) -> [f32; 4] {
    if casters.iter().any(|b| b.displaced) {
        return [0.0, 0.0, size, size];
    }
    let mut min_u = size;
    let mut min_v = size;
    let mut max_u = 0.0f32;
    let mut max_v = 0.0f32;
    let mut in_front = true;
    let perspective = depth_bias != DepthBias::Orthographic;
    for b in casters {
        let mvp = view_projection * b.matrix;
        for corner in box_corners(b.min, b.max) {
            let clip = mvp * corner.extend(1.0);
            if perspective && clip.w <= 0.0 {
                in_front = false;
                continue;
            }
            let ndc = if perspective { clip.truncate() / clip.w } else { clip.truncate() };
            let u = (ndc.x * 0.5 + 0.5) * size;
            let v = (0.5 - ndc.y * 0.5) * size;
            min_u = min_u.min(u);
            min_v = min_v.min(v);
            max_u = max_u.max(u);
            max_v = max_v.max(v);
        }
    }
    if !in_front {
        return [0.0, 0.0, size, size];
    }
    let pad = 2.5 * softness.max(1.0) + if shadow_radius > 0.0 { shadow::pcss_max_radius(size) } else { 0.0 };
    [(min_u - pad).max(0.0), (min_v - pad).max(0.0), (max_u + pad).min(size), (max_v + pad).min(size)]
}

struct BloomTaps {
    center_weight: f32,
    max_delta: f32,
    tap_count: u32,
    pairs: [f32; MAX_BLOOM_REACH],
}

fn bloom_taps(radius_px: f32) -> BloomTaps {
    let BloomKernel { weights, reach } = BloomKernel::new(radius_px);
    let mut pairs = [0.0f32; MAX_BLOOM_REACH];
    let tap_count = reach.div_ceil(2);
    let mut max_delta = 0.0f32;
    for (index, slot) in pairs.as_chunks_mut::<2>().0.iter_mut().take(tap_count).enumerate() {
        let near = 2 * index + 1;
        let (near_weight, far_weight) = (weights[near], weights[near + 1]);
        let weight = near_weight + far_weight;
        let delta = if weight > 0.0 {
            (near as f32 * near_weight + (near + 1) as f32 * far_weight) / weight
        } else {
            near as f32
        };
        *slot = [delta, weight];
        max_delta = max_delta.max(delta);
    }
    BloomTaps { center_weight: weights[0], max_delta, tap_count: tap_count as u32, pairs }
}

fn down_bright_uniform(
    exposure: f32,
    threshold: f32,
    rad_size: (u32, u32),
    glow_size: (u32, u32),
) -> [u8; DOWN_BRIGHT_BYTES] {
    let mut out = [0u8; DOWN_BRIGHT_BYTES];
    let mut w = SliceBytes::new(&mut out);
    w.f32s(&[exposure, threshold, 1.0 / rad_size.0 as f32, 1.0 / rad_size.1 as f32]);
    w.u32s(&[glow_size.0, glow_size.1, 0, 0]);
    out
}

fn bloom_bright_uniform(exposure: f32, threshold: f32, factor: u32, glow_scale: u32) -> [u8; BLOOM_BYTES] {
    let mut out = [0u8; BLOOM_BYTES];
    let mut w = SliceBytes::new(&mut out);
    w.f32s(&[exposure, threshold, 0.0, 0.0]);
    w.f32s(&[0.0; 4]);
    w.u32s(&[factor, 0, glow_scale, 0]);
    out
}

fn bloom_blur_uniform(
    exposure: f32,
    threshold: f32,
    glow_size: (u32, u32),
    horizontal: bool,
    factor: u32,
    glow_scale: u32,
    taps: &BloomTaps,
) -> [u8; BLOOM_BYTES] {
    let mut out = [0u8; BLOOM_BYTES];
    let mut w = SliceBytes::new(&mut out);
    let (flimit, inv_limit, dir_u, dir_v) = if horizontal {
        let l = glow_size.0 as f32;
        (l, 1.0 / l, 1.0 / l, 0.0)
    } else {
        let l = glow_size.1 as f32;
        (l, 1.0 / l, 0.0, 1.0 / l)
    };
    w.f32s(&[exposure, threshold, taps.center_weight, taps.max_delta]);
    w.f32s(&[dir_u, dir_v, flimit, inv_limit]);
    w.u32s(&[factor, u32::from(horizontal), glow_scale, taps.tap_count]);
    w.f32s(&taps.pairs);
    out
}

struct SliceBytes<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl<'a> SliceBytes<'a> {
    fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn f32s(&mut self, values: &[f32]) {
        let bytes = bytemuck::cast_slice(values);
        self.buf[self.pos..self.pos + bytes.len()].copy_from_slice(bytes);
        self.pos += bytes.len();
    }

    fn u32s(&mut self, values: &[u32]) {
        let bytes = bytemuck::cast_slice(values);
        self.buf[self.pos..self.pos + bytes.len()].copy_from_slice(bytes);
        self.pos += bytes.len();
    }

    fn vec4(&mut self, value: Vec4) {
        self.f32s(&value.to_array());
    }

    fn mat4(&mut self, value: &Mat4) {
        self.f32s(&value.to_cols_array());
    }
}

fn uv_xform(texture: Option<&Arc<Texture>>) -> [f32; 4] {
    match texture {
        Some(t) if t.rotation != 0.0 || t.offset != Vec2::ZERO || t.flip_y => {
            let (s, c) = t.rotation.sin_cos();
            let offset_y = if t.flip_y { 1.0 - t.offset.y } else { t.offset.y };
            [t.offset.x, offset_y, c, s]
        }
        _ => [0.0, 0.0, 1.0, 0.0],
    }
}

fn uv_repeat(texture: Option<&Arc<Texture>>) -> Vec2 {
    texture.map_or(Vec2::ONE, |t| if t.flip_y { Vec2::new(t.repeat.x, -t.repeat.y) } else { t.repeat })
}

fn flip_y_flag(texture: Option<&Arc<Texture>>, bit: u32) -> u32 {
    u32::from(texture.is_some_and(|t| t.flip_y)) << bit
}

fn uv_set(texture: Option<&Arc<Texture>>) -> u32 {
    texture.map_or(0, |texture| u32::from(texture.uv_set != 0))
}

fn anisotropy_bits(texture: Option<&Arc<Texture>>, slot: u32) -> u32 {
    texture.map_or(0, |texture| u32::from(texture.effective_anisotropy()) << (slot * 5))
}

fn push_draw(bytes: &mut Vec<u8>, material: &Material, matrix: &Mat4, mirrored: bool, alignment: u64) {
    let start = bytes.len();
    let stride = alignment as usize;
    bytes.resize(start + stride, 0);
    let mut draw = SliceBytes::new(&mut bytes[start..start + stride]);
    draw.mat4(matrix);
    draw.mat4(&Mat4::from_mat3(Mat3::from_mat4(*matrix).inverse().transpose()));
    draw.vec4(material.color);
    draw.vec4(material.emissive.extend(material.sheen_roughness));
    let (mode, cutoff) = match material.alpha_mode {
        AlphaMode::Auto | AlphaMode::Blend => (0, 0.0),
        AlphaMode::Opaque => (1, 0.0),
        AlphaMode::Mask { cutoff } => (2, cutoff),
    };
    draw.f32s(&[material.metalness, material.roughness, cutoff, material.shadow_catcher.unwrap_or(0.0)]);
    let ao_repeat = uv_repeat(material.ao_map.as_ref());
    draw.f32s(&[material.clearcoat, material.clearcoat_roughness, ao_repeat.x, ao_repeat.y]);
    draw.vec4(material.sheen_color.extend(material.sheen));
    draw.vec4(Vec4::new(
        material.iridescence,
        material.iridescence_ior,
        material.iridescence_thickness,
        material.normal_scale,
    ));
    let glow_slot = material.matcap.as_ref().or(material.emissive_map.as_ref());
    let albedo_repeat = uv_repeat(material.texture.as_ref());
    let emissive_repeat = uv_repeat(glow_slot);
    let normal_repeat = uv_repeat(material.normal_map.as_ref());
    let rough_repeat = uv_repeat(material.roughness_map.as_ref());
    draw.f32s(&[albedo_repeat.x, albedo_repeat.y, emissive_repeat.x, emissive_repeat.y]);
    draw.f32s(&[normal_repeat.x, normal_repeat.y, rough_repeat.x, rough_repeat.y]);
    draw.f32s(&uv_xform(material.texture.as_ref()));
    draw.f32s(&uv_xform(glow_slot));
    draw.f32s(&uv_xform(material.normal_map.as_ref()));
    draw.f32s(&uv_xform(material.roughness_map.as_ref()));
    draw.f32s(&uv_xform(material.ao_map.as_ref()));
    let mut clips = material.every_clip_plane().map(normalize_plane);
    let primary_clip = clips.next();
    let bits = u32::from(material.texture.is_some())
        | (u32::from(mirrored) << 1)
        | (u32::from(!material.receive_shadow) << 2)
        | (u32::from(material.shadow_catcher.is_some()) << 3)
        | (u32::from(material.unlit) << 4)
        | (u32::from(material.emissive_map.is_some()) << 5)
        | (u32::from(material.normal_map.is_some()) << 6)
        | (u32::from(material.roughness_map.is_some()) << 7)
        | (u32::from(material.metalness_from_roughness) << 8)
        | (u32::from(material.ao_map.is_some()) << 9)
        | (u32::from(primary_clip.is_some()) << 10)
        | (u32::from(material.point_disc) << 11)
        | ((material.toon_steps & 31) << 12)
        | (uv_set(glow_slot) << 17)
        | (uv_set(material.normal_map.as_ref()) << 18)
        | (uv_set(material.roughness_map.as_ref()) << 19)
        | (uv_set(material.ao_map.as_ref()) << 20)
        | (u32::from(material_has_surface_maps(material)) << 21)
        | (u32::from(material.smooth_clearcoat) << 22)
        | (u32::from(material.uv_anisotropy) << 23)
        | (u32::from(material.matcap.is_some()) << 24)
        | (u32::from(material.triplanar.is_some()) << 25);
    draw.u32s(&[mode, u32::from(material.wireframe), u32::from(material.double_sided), bits]);
    draw.vec4(primary_clip.unwrap_or(Vec4::ZERO));
    draw.f32s(&[
        material.transmission,
        material.ior,
        material.thickness,
        attenuation_ratio(material.attenuation_distance),
    ]);
    draw.vec4(material.attenuation_color.extend(material.ao_strength));
    let (aniso_sin, aniso_cos) =
        if material.anisotropy > 0.0 { material.anisotropy_rotation.sin_cos() } else { (0.0, 1.0) };
    draw.f32s(&[material.anisotropy, aniso_cos, aniso_sin, material.f0()]);
    draw.vec4(material.specular_color.extend(material.specular));
    draw.f32s(&[
        material.dispersion,
        material.iridescence_thickness_min,
        material.clearcoat_normal_scale,
        material.emissive_from_color,
    ]);
    draw.f32s(&[material.triplanar.unwrap_or(0.0), 0.0, 0.0, 0.0]);
    draw.vec4(material.subsurface_color.extend(material.subsurface));
    let mut extra_count = 0u32;
    for _ in 0..MAX_CLIP_PLANES {
        let plane = clips.next();
        extra_count += u32::from(plane.is_some());
        draw.vec4(plane.unwrap_or(Vec4::ZERO));
    }
    let flip_y_flags = flip_y_flag(material.texture.as_ref(), 0)
        | flip_y_flag(glow_slot, 1)
        | flip_y_flag(material.normal_map.as_ref(), 2)
        | flip_y_flag(material.roughness_map.as_ref(), 3)
        | flip_y_flag(material.ao_map.as_ref(), 4);
    let anisotropy = anisotropy_bits(material.texture.as_ref(), 0)
        | anisotropy_bits(glow_slot, 1)
        | anisotropy_bits(material.normal_map.as_ref(), 2)
        | anisotropy_bits(material.roughness_map.as_ref(), 3)
        | anisotropy_bits(material.ao_map.as_ref(), 4);
    draw.u32s(&[extra_count, u32::from(material.dithering()), flip_y_flags, anisotropy]);
    draw.f32s(&[material.light_map_intensity(), material.soft(), 0.0, 0.0]);
    let mask = material.light_mask();
    draw.u32s(&[mask as u32, (mask >> 32) as u32, (mask >> 64) as u32, (mask >> 96) as u32]);
}

fn normalize_plane(plane: Vec4) -> Vec4 {
    let len = plane.truncate().length();
    if len > 0.0 { plane / len } else { Vec4::ZERO }
}

fn frame_uniform_with(
    scene: &Scene,
    view_projection: Mat4,
    eye: Vec3,
    reflect_clip: Vec4,
    shadows: Option<&ShadowSet>,
) -> Result<([u8; FRAME_BYTES], usize)> {
    let mut out = [0u8; FRAME_BYTES];
    let mut ambient = Vec3::ZERO;
    let mut count = 0u32;
    let mut lights = SliceBytes::new(&mut out[LIGHTS_OFFSET..]);
    for (index, light) in scene.lights.iter().enumerate() {
        let radiance = light.color * light.intensity;
        let shadow = shadows.and_then(|set| set.lights.iter().find(|entry| entry.light == index));
        let (slot, radius) = match shadow {
            Some(entry) => (
                [pack_shadow_first(entry.first, entry.array_first), entry.size, entry.softness, entry.strength],
                entry.radius,
            ),
            None => ([-1.0, 0.0, 0.0, 0.0], 0.0),
        };
        let range = light.distance.unwrap_or(0.0);
        let bias = light.shadow_bias.unwrap_or(-1.0);
        match light.kind {
            LightKind::Ambient => {
                ambient += radiance;
                continue;
            }
            LightKind::Hemisphere { ground_color } => {
                lights.f32s(&[2.0, 0.0, 0.0, 0.0]);
                lights.vec4((light.position - light.target).normalize_or(Vec3::Y).extend(0.0));
                lights.vec4(radiance.extend(bias));
                lights.vec4((ground_color * light.intensity).extend(0.0));
                lights.f32s(&[0.0; 4]);
                lights.f32s(&slot);
            }
            LightKind::Directional => {
                lights.f32s(&[0.0, 0.0, radius, 0.0]);
                lights.vec4((light.position - light.target).normalize_or(Vec3::Y).extend(0.0));
                lights.vec4(radiance.extend(bias));
                lights.f32s(&[0.0; 8]);
                lights.f32s(&slot);
            }
            LightKind::Point => {
                lights.f32s(&[1.0, 0.0, radius, range]);
                lights.vec4(light.position.extend(1.0));
                lights.vec4(radiance.extend(bias));
                lights.f32s(&[0.0; 8]);
                lights.f32s(&slot);
            }
            LightKind::Spot { cone_degrees } => {
                let (outer, inner) = light.cone_cosines(cone_degrees);
                lights.f32s(&[1.0, 1.0, radius, range]);
                lights.vec4(light.position.extend(1.0));
                lights.vec4(radiance.extend(bias));
                lights.vec4((light.target - light.position).normalize_or(Vec3::NEG_Y).extend(0.0));
                let gobo = light.gobo.filter(|index| (*index as usize) < scene.gobos.len().min(MAX_GOBOS));
                lights.f32s(&[outer, inner, gobo.map_or(0.0, |index| index as f32 + 1.0), 0.0]);
                lights.f32s(&slot);
            }
            LightKind::RectArea { .. } => {
                let (right, up, _, half_width, half_height) = rect_area_basis(light)?;
                let samples = if shadow.is_some() { light.shadow_samples as f32 } else { 0.0 };
                lights.f32s(&[3.0, samples, radius, 0.0]);
                lights.vec4(light.position.extend(1.0));
                lights.vec4(radiance.extend(bias));
                lights.vec4(right.extend(half_width));
                lights.vec4(up.extend(half_height));
                lights.f32s(&slot);
            }
        }
        count += 1;
    }
    let mut frame = SliceBytes::new(&mut out[..LIGHTS_OFFSET]);
    frame.mat4(&view_projection);
    frame.vec4(eye.extend(0.0));
    frame.vec4(ambient.extend(scene.env_intensity.max(0.0)));
    let mut sh = scene.env_map.as_ref().map_or_else(|| project(scene.environment), |map| map.sh);
    if let Some(probe) = &scene.light_probe_sh {
        for (slot, coeff) in sh.iter_mut().zip(probe) {
            *slot += *coeff * scene.light_probe_intensity;
        }
    }
    let inv_pi = 1.0 / std::f32::consts::PI;
    let c1 = 0.429_043 * inv_pi;
    let c2 = 0.511_664 * inv_pi;
    let c3 = 0.743_125 * inv_pi;
    let c4 = 0.886_227 * inv_pi;
    let c5 = 0.247_708 * inv_pi;
    let scaled_sh = [
        c4 * sh[0] - c5 * sh[6],
        2.0 * c2 * sh[1],
        2.0 * c2 * sh[2],
        2.0 * c2 * sh[3],
        2.0 * c1 * sh[4],
        2.0 * c1 * sh[5],
        c3 * sh[6],
        2.0 * c1 * sh[7],
        c1 * sh[8],
    ];
    let (env_sin, env_cos) = scene.env_rotation.sin_cos();
    for (index, coefficient) in scaled_sh.into_iter().enumerate() {
        let w = match index {
            0 => env_cos,
            1 => env_sin,
            _ => 0.0,
        };
        frame.vec4(coefficient.extend(w));
    }
    let (environment, env_level) = match &scene.env_map {
        Some(map) => (4, map.max_level() as u32),
        None => (
            match scene.environment {
                Environment::Studio => 0,
                Environment::Sunset => 1,
                Environment::Night => 2,
                Environment::None => 3,
            },
            0,
        ),
    };
    let layer_count = shadows.map_or(0, |set| set.layers.len()) as u32;
    frame.u32s(&[count, environment, layer_count, env_level]);
    let (fog_color, mode, params) = match scene.fog.filter(Fog::is_active) {
        None => (Vec3::ZERO, 0.0, [0.0; 4]),
        Some(Fog::Linear { near, far, color }) => (color, 1.0, [near, far, 0.0, 0.0]),
        Some(Fog::Exp2 { density, color }) => (color, 2.0, [0.0, 0.0, density, 0.0]),
        Some(Fog::Height { density, base_y, falloff, color }) => (color, 3.0, [density, base_y, falloff, 0.0]),
    };
    frame.vec4(fog_color.extend(mode));
    frame.f32s(&params);
    frame.vec4(reflect_clip);
    let camera = &scene.camera;
    let lens = scene.dof.filter(Dof::is_active).map_or([0.0; 4], |dof| {
        let span = camera.ortho_height.map_or(0.0, |_| camera.far - camera.near);
        [dof.focus_distance, dof.aperture, camera.near, span]
    });
    frame.f32s(&lens);
    if let Some(set) = shadows {
        let mut layers = SliceBytes::new(&mut out[SHADOWS_OFFSET..]);
        for layer in &set.layers {
            let (offset, scale) = match layer.depth_bias {
                DepthBias::Orthographic => (0.0, 0.0),
                DepthBias::Perspective { offset, scale, .. } => (offset, scale),
            };
            let inv_layer_size = 1.0 / if layer.is_point { set.point_size } else { set.size } as f32;
            layers.mat4(&layer.view_projection);
            layers.f32s(&[layer.texel, inv_layer_size, offset, scale]);
            layers.f32s(&layer.bounds);
        }
    }
    let mut tail = SliceBytes::new(&mut out[FRAME_TAIL_OFFSET..FRAME_BYTES]);
    let mut global_clip_count = 0u32;
    for slot in 0..4 {
        if let Some(plane) = scene.clip_planes.get(slot).copied() {
            tail.vec4(normalize_plane(plane));
            global_clip_count += 1;
        } else {
            tail.vec4(Vec4::ZERO);
        }
    }
    let shadow_map_type = match scene.shadow_map_type {
        ShadowMapType::Basic => 0u32,
        ShadowMapType::Pcf => 1u32,
        ShadowMapType::PcfSoft => 2u32,
        ShadowMapType::Vsm => 3u32,
        ShadowMapType::Pcss => 4u32,
    };
    let shadow_blur_samples = scene.lights.iter().map(|light| light.shadow_blur_samples).max().unwrap_or(0);
    tail.u32s(&[global_clip_count, shadow_map_type, shadow_blur_samples, 0]);
    let shadow_normal_bias = scene.lights.iter().map(|light| light.shadow_normal_bias).fold(0.0f32, f32::max);
    tail.f32s(&[shadow_normal_bias, 0.0, 0.0, 0.0]);
    let (sun_dir, sun_disc) = match scene.env_map.as_ref().and_then(|map| map.sun_disc()) {
        Some(disc) => (disc.direction.extend(disc.inner_cos), disc.radiance.extend(disc.outer_cos)),
        None => (Vec4::ZERO, Vec4::ZERO),
    };
    tail.vec4(sun_dir);
    tail.vec4(sun_disc);
    let camera = &scene.camera;
    tail.f32s(&[camera.near, camera.far, f32::from(u8::from(camera.ortho_height.is_some())), 0.0]);
    let write_len = FRAME_BYTES;
    Ok((out, write_len))
}

fn ssao_uniform(
    ssao: Ssao,
    gtao: bool,
    projection: Mat4,
    ortho: bool,
    size: (u32, u32),
    half: bool,
) -> [u8; SSAO_BYTES] {
    let mut out = [0u8; SSAO_BYTES];
    let mut bytes = SliceBytes::new(&mut out);
    let p00 = projection.col(0).x;
    let p11 = projection.col(1).y;
    let p22 = projection.col(2).z;
    let p32 = projection.col(3).z;
    bytes.f32s(&[p00, p11, p22, p32]);
    bytes.f32s(&[1.0 / p00, 1.0 / p11, 0.0, 0.0]);
    bytes.f32s(&[ssao.radius, ssao.intensity, ssao.bias, if ortho { 1.0 } else { 0.0 }]);
    bytes.u32s(&[size.0, size.1, u32::from(gtao), u32::from(half)]);
    out
}

fn ssr_uniform(strength: f32, max_distance: f32, projection: Mat4, ortho: bool, size: (u32, u32)) -> [u8; SSAO_BYTES] {
    let mut out = [0u8; SSAO_BYTES];
    let mut bytes = SliceBytes::new(&mut out);
    let p00 = projection.col(0).x;
    let p11 = projection.col(1).y;
    let p22 = projection.col(2).z;
    let p32 = projection.col(3).z;
    bytes.f32s(&[p00, p11, p22, p32]);
    bytes.f32s(&[1.0 / p00, 1.0 / p11, 0.0, 0.0]);
    bytes.f32s(&[strength, max_distance, 0.05, if ortho { 1.0 } else { 0.0 }]);
    bytes.u32s(&[size.0, size.1, 0, 0]);
    out
}

fn dof_uniform(dof: Dof, camera: &crate::scene::Camera, viewport_height: f32, layered: bool) -> [u8; DOF_BYTES] {
    let mut out = [0u8; DOF_BYTES];
    let mut w = SliceBytes::new(&mut out);
    let ortho = if camera.ortho_height.is_some() { 1.0 } else { 0.0 };
    w.f32s(&[dof.focus_distance, dof.aperture, dof.max_blur * viewport_height, camera.near]);
    let taps = custom_dof_taps(dof);
    let custom_count = taps.as_ref().map_or(0, Vec::len);
    w.f32s(&[camera.far, ortho, custom_count as f32, f32::from(u8::from(layered))]);
    for (x, y, r) in taps.iter().flatten() {
        w.f32s(&[*x, *y, *r, 0.0]);
    }
    out
}

fn post_is_active(post: &PostFx) -> bool {
    post.is_post_pass_active()
}

fn post_uniform(post: &PostFx, size: (u32, u32)) -> PreparedPost {
    let mut out = [0u8; POST_BYTES];
    let mut w = SliceBytes::new(&mut out);
    w.f32s(&[post.vignette, post.chromatic_aberration, post.saturation, post.contrast]);
    w.f32s(&[post.grain]);
    w.u32s(&[post.grain_seed, size.0, size.1]);
    if let Some(lut) = post.lut.as_deref().filter(|_| post.lut_intensity > 0.0) {
        let inv_span = Vec3::ONE / (lut.domain_max - lut.domain_min);
        w.vec4(lut.domain_min.extend(post.lut_intensity));
        w.vec4(inv_span.extend(lut.size as f32));
    } else {
        w.f32s(&[0.0; 8]);
    }
    let (straight, diagonal) = halation_steps(size);
    w.f32s(&[post.halation, post.halation_threshold, straight as f32, diagonal as f32]);
    w.f32s(&[post.sharpen, f32::from(u8::from(post.fxaa)), f32::from(u8::from(post.smaa)), 0.0]);
    w.f32s(&[post.halftone_scale, post.halftone_angle, post.halftone_dot_size, post.glitch]);
    w.f32s(&[post.glitch_seed, post.tilt_shift_focus, post.tilt_shift_range, post.tilt_shift_blur]);
    w.vec4(post.outline_color.extend(post.outline_thickness));
    w.f32s(&[post.outline_threshold, post.anamorphic_threshold, post.anamorphic_intensity, post.anamorphic_length]);
    w.vec4(post.anamorphic_color.extend(0.0));
    PreparedPost { bytes: out, has_pre: post.glitch > 0.0 || post.fxaa || post.smaa || post.sharpen > 0.0 }
}

fn tone_uniform(scene: &Scene, factor: u32, bloom: Option<f32>, size: (u32, u32)) -> [u8; TONE_BYTES] {
    tone_uniform_with_basis(scene, factor, bloom, size, camera_basis(&scene.camera))
}

fn tone_uniform_with_basis(
    scene: &Scene,
    factor: u32,
    bloom: Option<f32>,
    size: (u32, u32),
    basis: (Vec3, Vec3, Vec3),
) -> [u8; TONE_BYTES] {
    tone_uniform_with_opts(scene, factor, bloom, size, basis, true, 0.0)
}

fn tone_uniform_with_opts(
    scene: &Scene,
    factor: u32,
    bloom: Option<f32>,
    size: (u32, u32),
    (forward, right, up): (Vec3, Vec3, Vec3),
    allow_sky: bool,
    weight: f32,
) -> [u8; TONE_BYTES] {
    let mut out = [0u8; TONE_BYTES];
    let mut tone = SliceBytes::new(&mut out);
    tone.vec4(scene.background.unwrap_or(Vec4::ZERO));
    let mode = match scene.output {
        Output::Color => match scene.tone_mapping {
            ToneMapping::Aces => 0,
            ToneMapping::Neutral => 1,
            ToneMapping::Linear => 2,
            ToneMapping::AgX => 3,
            ToneMapping::Reinhard => 4,
            ToneMapping::Cineon => 5,
        },
        Output::Depth { .. } => 8,
        Output::Normal => 9,
        Output::ObjectId => 10,
        Output::Matte { .. } => 11,
    };
    let sky = allow_sky && scene.background_environment && scene.env_map.is_some();
    let sun_disc = if sky { scene.env_map.as_ref().and_then(|map| map.sun_disc()) } else { None };
    let (sun_x, sun_y, sun_z, sun_packed) = match sun_disc {
        Some(disc) => (
            disc.direction.x,
            disc.direction.y,
            disc.direction.z,
            f32::from_bits(crate::sky::pack_rgb9e5(disc.radiance)),
        ),
        None => (0.0, 0.0, 0.0, 0.0),
    };
    let backdrop = if sky { 2 } else { u32::from(scene.background.is_some()) };
    tone.u32s(&[backdrop, factor, mode, u32::from(bloom.is_some())]);
    tone.f32s(&[scene.exposure, bloom.unwrap_or(0.0), weight, sun_x]);
    let half_tangent = (scene.camera.fov_y_degrees.to_radians() * 0.5).tan();
    tone.vec4(forward.extend(half_tangent * size.0 as f32 / size.1 as f32));
    tone.vec4(right.extend(half_tangent));
    tone.vec4(up.extend(if scene.camera.ortho_height.is_some() { 1.0 } else { 0.0 }));
    let (env_sin, env_cos) = scene.sky_rotation().sin_cos();
    tone.vec4(Vec4::new(env_cos, env_sin, scene.env_intensity.max(0.0), scene.sky_level()));
    let space = match scene.output_color_space {
        OutputColorSpace::Srgb => 0.0,
        OutputColorSpace::DisplayP3 => 1.0,
        OutputColorSpace::Rec2020 => 2.0,
    };
    tone.vec4(Vec4::new(space, sun_y, sun_z, sun_packed));
    out
}

const DEFORM_STORAGE_BUFFERS: u32 = 6;
const DEFORM_WORKGROUP: u32 = 64;
const WATER_WORKGROUP: u32 = 8;
const DEFORM_FLAG_SKIN: u32 = 1;
const DEFORM_FLAG_MORPH_NORMALS: u32 = 2;
const DEFORM_FLAG_FLAT: u32 = 4;
const WATER_FOAM_RAMP: f64 = 0.4;
const WATER_FOAM_FADE: f64 = 0.25;
const WATER_GRAVITY: f64 = 9.81;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DeformParams {
    vertex_count: u32,
    joint_count: u32,
    morph_count: u32,
    flags: u32,
    triangle_count: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GpuWave {
    dir_number_amp: [f32; 4],
    shift_pad: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct WaterParams {
    size: [f32; 2],
    segments: u32,
    wave_count: u32,
    pinch: f32,
    spread: f32,
    foam: f32,
    _pad0: f32,
    base_color: [f32; 4],
}

struct DeformPipelines {
    skin_morph_layout: wgpu::BindGroupLayout,
    skin_morph_pipeline: wgpu::ComputePipeline,
    flat_normals_layout: wgpu::BindGroupLayout,
    flat_normals_pipeline: wgpu::ComputePipeline,
    water_layout: wgpu::BindGroupLayout,
    water_pipeline: wgpu::ComputePipeline,
}

impl DeformPipelines {
    fn new(device: &wgpu::Device, cache: Option<&wgpu::PipelineCache>) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let buffer_entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: compute,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let uniform = wgpu::BufferBindingType::Uniform;
        let read_storage = wgpu::BufferBindingType::Storage { read_only: true };
        let rw_storage = wgpu::BufferBindingType::Storage { read_only: false };

        let skin_morph_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d skin morph layout"),
            entries: &[
                buffer_entry(0, uniform),
                buffer_entry(1, read_storage),
                buffer_entry(2, read_storage),
                buffer_entry(3, read_storage),
                buffer_entry(4, read_storage),
                buffer_entry(5, read_storage),
                buffer_entry(6, rw_storage),
            ],
        });
        let flat_normals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d flat normals layout"),
            entries: &[buffer_entry(0, uniform), buffer_entry(6, rw_storage)],
        });
        let water_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d water layout"),
            entries: &[buffer_entry(6, rw_storage), buffer_entry(7, uniform), buffer_entry(8, read_storage)],
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d skin deform"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("skin.wgsl"))),
        });

        let skin_morph_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d skin morph pipeline layout"),
            bind_group_layouts: &[Some(&skin_morph_layout)],
            immediate_size: 0,
        });
        let skin_morph_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("supermotion-3d skin morph"),
            layout: Some(&skin_morph_pl),
            module: &module,
            entry_point: Some("cs_skin_morph"),
            compilation_options: Default::default(),
            cache,
        });

        let flat_normals_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d flat normals pipeline layout"),
            bind_group_layouts: &[Some(&flat_normals_layout)],
            immediate_size: 0,
        });
        let flat_normals_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("supermotion-3d flat normals"),
            layout: Some(&flat_normals_pl),
            module: &module,
            entry_point: Some("cs_flat_normals"),
            compilation_options: Default::default(),
            cache,
        });

        let water_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d water pipeline layout"),
            bind_group_layouts: &[Some(&water_layout)],
            immediate_size: 0,
        });
        let water_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("supermotion-3d water"),
            layout: Some(&water_pl),
            module: &module,
            entry_point: Some("cs_water"),
            compilation_options: Default::default(),
            cache,
        });

        Self {
            skin_morph_layout,
            skin_morph_pipeline,
            flat_normals_layout,
            flat_normals_pipeline,
            water_layout,
            water_pipeline,
        }
    }
}

fn compute_deform_supports(device: &wgpu::Device) -> bool {
    let limits = device.limits();
    limits.max_storage_buffers_per_shader_stage >= DEFORM_STORAGE_BUFFERS
        && limits.max_compute_invocations_per_workgroup >= DEFORM_WORKGROUP
        && limits.max_compute_workgroup_size_x >= DEFORM_WORKGROUP
        && limits.max_compute_workgroup_size_y >= WATER_WORKGROUP
        && limits.max_storage_buffer_binding_size >= 64
}

pub struct WaterWaveInput {
    pub x: f64,
    pub z: f64,
    pub number: f64,
    pub amplitude: f64,
    pub phase: f64,
}

pub type SkinInputs<'a> = (&'a [[u16; 4]], &'a [Vec4], &'a [Mat4]);

fn prepare_water_gpu_data(
    size: [f32; 2],
    segments: u32,
    waves: &[WaterWaveInput],
    pinch: f64,
    spread: f64,
    foam: f32,
    base_color: Vec3,
    time: f32,
) -> (WaterParams, Vec<GpuWave>) {
    let gpu_waves: Vec<GpuWave> = waves
        .iter()
        .map(|w| {
            let shift =
                (w.phase - (WATER_GRAVITY * w.number).sqrt() * f64::from(time)).rem_euclid(std::f64::consts::TAU);
            GpuWave {
                dir_number_amp: [w.x as f32, w.z as f32, w.number as f32, w.amplitude as f32],
                shift_pad: [shift as f32, 0.0, 0.0, 0.0],
            }
        })
        .collect();
    let params = WaterParams {
        size,
        segments,
        wave_count: gpu_waves.len() as u32,
        pinch: pinch as f32,
        spread: spread as f32,
        foam,
        _pad0: 0.0,
        base_color: [base_color.x, base_color.y, base_color.z, 1.0],
    };
    (params, gpu_waves)
}

fn pack_rest_pos_norm(positions: &[Vec3], normals: &[Vec3]) -> Vec<f32> {
    let mut out = Vec::with_capacity(positions.len() * 6);
    for (&p, &n) in positions.iter().zip(normals) {
        out.extend_from_slice(&[p.x, p.y, p.z, n.x, n.y, n.z]);
    }
    out
}

fn pack_skin_data(joints: &[[u16; 4]], weights: &[Vec4]) -> Vec<u32> {
    let mut out = Vec::with_capacity(joints.len() * 6);
    for (&j, &w) in joints.iter().zip(weights) {
        let p0 = u32::from(j[0]) | (u32::from(j[1]) << 16);
        let p1 = u32::from(j[2]) | (u32::from(j[3]) << 16);
        out.extend_from_slice(&[p0, p1, w.x.to_bits(), w.y.to_bits(), w.z.to_bits(), w.w.to_bits()]);
    }
    out
}

fn pack_morph_deltas(vertex_count: usize, morph_positions: &[Vec3], morph_normals: &[Vec3]) -> Vec<f32> {
    if vertex_count == 0 || morph_positions.is_empty() {
        return Vec::new();
    }
    let targets = morph_positions.len() / vertex_count;
    let has_normals = morph_normals.len() == morph_positions.len();
    let mut out = Vec::with_capacity(targets * vertex_count * 6);
    for t in 0..targets {
        let base = t * vertex_count;
        for v in 0..vertex_count {
            let dp = morph_positions[base + v];
            let dn = if has_normals { morph_normals[base + v] } else { Vec3::ZERO };
            out.extend_from_slice(&[dp.x, dp.y, dp.z, dn.x, dn.y, dn.z]);
        }
    }
    out
}

fn deform_skin_morph_cpu(
    positions: &[Vec3],
    normals: &[Vec3],
    skin: Option<SkinInputs<'_>>,
    morph_positions: &[Vec3],
    morph_normals: &[Vec3],
    morph_weights: &[f32],
    flat: bool,
    out_vertices: &mut [f32],
) {
    let vertex_count = positions.len();
    let mut posed_pos = positions.to_vec();
    let mut posed_norm = normals.to_vec();
    let has_morph_normals = !morph_normals.is_empty() && morph_normals.len() == morph_positions.len();
    for (target, &weight) in morph_positions.chunks_exact(vertex_count).zip(morph_weights) {
        if weight == 0.0 {
            continue;
        }
        for (p, &d) in posed_pos.iter_mut().zip(target) {
            *p += weight * d;
        }
    }
    if has_morph_normals {
        for (target, &weight) in morph_normals.chunks_exact(vertex_count).zip(morph_weights) {
            if weight == 0.0 {
                continue;
            }
            for (n, &d) in posed_norm.iter_mut().zip(target) {
                *n += weight * d;
            }
        }
        if !flat {
            for n in &mut posed_norm {
                *n = n.normalize_or(Vec3::Y);
            }
        }
    }
    if let Some((skin_joints, skin_weights, palette)) = skin {
        for v in 0..vertex_count {
            let j = skin_joints[v];
            let w = skin_weights[v];
            let mut m = Mat4::ZERO;
            if w.x != 0.0 {
                m += palette[j[0] as usize] * w.x;
            }
            if w.y != 0.0 {
                m += palette[j[1] as usize] * w.y;
            }
            if w.z != 0.0 {
                m += palette[j[2] as usize] * w.z;
            }
            if w.w != 0.0 {
                m += palette[j[3] as usize] * w.w;
            }
            posed_pos[v] = m.transform_point3(posed_pos[v]);
            posed_norm[v] = (Mat3::from_mat4(m) * posed_norm[v]).normalize_or(Vec3::Y);
        }
    }
    if flat {
        for tri in posed_pos.as_chunks::<3>().0.iter().enumerate() {
            let (t, &[p0, p1, p2]) = tri;
            let n = face_normal(p0, p1, p2);
            posed_norm[t * 3] = n;
            posed_norm[t * 3 + 1] = n;
            posed_norm[t * 3 + 2] = n;
        }
    }
    for v in 0..vertex_count {
        let base = v * VERTEX_FLOATS;
        out_vertices[base] = posed_pos[v].x;
        out_vertices[base + 1] = posed_pos[v].y;
        out_vertices[base + 2] = posed_pos[v].z;
        out_vertices[base + 3] = posed_norm[v].x;
        out_vertices[base + 4] = posed_norm[v].y;
        out_vertices[base + 5] = posed_norm[v].z;
    }
}

fn gerstner_water_cpu(
    size: [f32; 2],
    segments: u32,
    waves: &[WaterWaveInput],
    pinch: f64,
    spread: f64,
    foam: f32,
    base_color: Vec3,
    time: f32,
) -> Vec<f32> {
    let [width, depth] = size.map(f64::from);
    let foam_f = f64::from(foam);
    let cols = segments + 1;
    let mut out = vec![0.0f32; (cols * cols) as usize * VERTEX_FLOATS];
    for row in 0..=segments {
        let v = f64::from(row) / f64::from(segments);
        let rest_z = depth * (0.5 - v);
        for col in 0..=segments {
            let u = f64::from(col) / f64::from(segments);
            let rest_x = width * (u - 0.5);
            let mut pos = [rest_x, 0.0, rest_z];
            let mut across = [1.0, 0.0, 0.0];
            let mut down = [0.0, 0.0, 1.0];
            for w in waves {
                let shift = w.phase - (WATER_GRAVITY * w.number).sqrt() * f64::from(time);
                let (s, c) = (w.number * (w.x * rest_x + w.z * rest_z) + shift).sin_cos();
                let drift = pinch * w.amplitude * s;
                pos[0] -= w.x * drift;
                pos[1] += w.amplitude * c;
                pos[2] -= w.z * drift;
                let squeeze = pinch * w.amplitude * w.number * c;
                let rise = w.amplitude * w.number * s;
                across[0] -= w.x * w.x * squeeze;
                across[1] -= w.x * rise;
                across[2] -= w.x * w.z * squeeze;
                down[0] -= w.x * w.z * squeeze;
                down[1] -= w.z * rise;
                down[2] -= w.z * w.z * squeeze;
            }
            let p = Vec3::new(pos[0] as f32, pos[1] as f32, pos[2] as f32);
            let a = Vec3::new(across[0] as f32, across[1] as f32, across[2] as f32);
            let d = Vec3::new(down[0] as f32, down[1] as f32, down[2] as f32);
            let n = d.cross(a).try_normalize().unwrap_or(Vec3::Y);
            let color = if foam_f > 0.0 && spread > 0.0 {
                let start = 2.0 * (1.0 - foam_f);
                let over = ((pos[1] / spread - start) / WATER_FOAM_RAMP).clamp(0.0, 1.0);
                let white = (over * over * (3.0 - 2.0 * over) * (foam_f / WATER_FOAM_FADE).min(1.0)) as f32;
                base_color.lerp(Vec3::ONE, white).extend(1.0)
            } else if foam_f > 0.0 {
                base_color.extend(1.0)
            } else {
                Vec4::ONE
            };
            let idx = (row * cols + col) as usize * VERTEX_FLOATS;
            out[idx..idx + VERTEX_FLOATS].copy_from_slice(&vertex(
                p,
                n,
                [Vec2::new(u as f32, (1.0 - v) as f32), Vec2::ZERO],
                color,
                Vec3::ZERO,
            ));
        }
    }
    out
}

impl GpuRenderer {
    fn dispatch_skin_morph_gpu(
        &self,
        rest_pos_norm: &[f32],
        skin_data: &[u32],
        joints: &[Mat4],
        morph_deltas: &[f32],
        morph_weights: &[f32],
        has_skin: bool,
        has_morph_normals: bool,
        flat: bool,
        initial_vertices: &[f32],
    ) -> Result<Option<wgpu::Buffer>> {
        let Some(pipelines) = self.deform_pipelines() else {
            return Ok(None);
        };
        let vertex_count = (rest_pos_norm.len() / 6) as u32;
        if vertex_count == 0 {
            return Ok(None);
        }
        let mut flags = 0u32;
        if has_skin {
            flags |= DEFORM_FLAG_SKIN;
        }
        if has_morph_normals {
            flags |= DEFORM_FLAG_MORPH_NORMALS;
        }
        if flat {
            flags |= DEFORM_FLAG_FLAT;
        }
        let params = DeformParams {
            vertex_count,
            joint_count: joints.len().max(1) as u32,
            morph_count: morph_weights.len() as u32,
            flags,
            triangle_count: vertex_count / 3,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
        };

        let dummy_u32 = [0u32; 4];
        let dummy_f32 = [0.0f32; 4];
        let dummy_mat = [Mat4::IDENTITY.to_cols_array()];

        let params_buf = init_buffer(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("supermotion-3d deform params"),
                contents: bytemuck::bytes_of(&params),
                usage: wgpu::BufferUsages::UNIFORM,
            },
        );
        let rest_buf = init_buffer(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("supermotion-3d deform rest"),
                contents: bytemuck::cast_slice(rest_pos_norm),
                usage: wgpu::BufferUsages::STORAGE,
            },
        );
        let skin_buf = init_buffer(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("supermotion-3d deform skin"),
                contents: bytemuck::cast_slice(if skin_data.is_empty() { &dummy_u32 } else { skin_data }),
                usage: wgpu::BufferUsages::STORAGE,
            },
        );
        let joint_cols: Vec<[f32; 16]> = joints.iter().map(Mat4::to_cols_array).collect();
        let joints_buf = init_buffer(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("supermotion-3d deform joints"),
                contents: bytemuck::cast_slice(if joint_cols.is_empty() { &dummy_mat } else { &joint_cols }),
                usage: wgpu::BufferUsages::STORAGE,
            },
        );
        let morph_buf = init_buffer(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("supermotion-3d deform morphs"),
                contents: bytemuck::cast_slice(if morph_deltas.is_empty() { &dummy_f32 } else { morph_deltas }),
                usage: wgpu::BufferUsages::STORAGE,
            },
        );
        let weights_buf = init_buffer(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("supermotion-3d deform weights"),
                contents: bytemuck::cast_slice(if morph_weights.is_empty() { &dummy_f32 } else { morph_weights }),
                usage: wgpu::BufferUsages::STORAGE,
            },
        );
        let out_buf = init_buffer(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("supermotion-3d deform out"),
                contents: bytemuck::cast_slice(initial_vertices),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC,
            },
        );

        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d skin morph bind group"),
            layout: &pipelines.skin_morph_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: rest_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: skin_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: joints_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: morph_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: weights_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: out_buf.as_entire_binding() },
            ],
        });

        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("supermotion-3d skin morph encoder"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("supermotion-3d skin morph pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipelines.skin_morph_pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(vertex_count.div_ceil(DEFORM_WORKGROUP), 1, 1);
            if flat && params.triangle_count > 0 {
                let flat_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("supermotion-3d flat normals bind group"),
                    layout: &pipelines.flat_normals_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: params_buf.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 6, resource: out_buf.as_entire_binding() },
                    ],
                });
                pass.set_pipeline(&pipelines.flat_normals_pipeline);
                pass.set_bind_group(0, &flat_group, &[]);
                pass.dispatch_workgroups(params.triangle_count.div_ceil(DEFORM_WORKGROUP), 1, 1);
            }
        }
        self.queue.submit([encoder.finish()]);
        Ok(Some(out_buf))
    }

    fn dispatch_water_gpu(&self, params: &WaterParams, waves: &[GpuWave]) -> Result<Option<wgpu::Buffer>> {
        let Some(pipelines) = self.deform_pipelines() else {
            return Ok(None);
        };
        let cols = params.segments + 1;
        let byte_size = (cols as u64) * (cols as u64) * (VERTEX_FLOATS as u64) * 4;
        if byte_size == 0 {
            return Ok(None);
        }
        let dummy_wave = [GpuWave { dir_number_amp: [0.0; 4], shift_pad: [0.0; 4] }];
        let params_buf = init_buffer(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("supermotion-3d water params"),
                contents: bytemuck::bytes_of(params),
                usage: wgpu::BufferUsages::UNIFORM,
            },
        );
        let waves_buf = init_buffer(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("supermotion-3d water waves"),
                contents: bytemuck::cast_slice(if waves.is_empty() { &dummy_wave } else { waves }),
                usage: wgpu::BufferUsages::STORAGE,
            },
        );
        let out_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("supermotion-3d water out"),
            size: byte_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d water bind group"),
            layout: &pipelines.water_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 6, resource: out_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: params_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 8, resource: waves_buf.as_entire_binding() },
            ],
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("supermotion-3d water encoder") });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("supermotion-3d water pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipelines.water_pipeline);
            pass.set_bind_group(0, &group, &[]);
            let groups = cols.div_ceil(WATER_WORKGROUP);
            pass.dispatch_workgroups(groups, groups, 1);
        }
        self.queue.submit([encoder.finish()]);
        Ok(Some(out_buf))
    }

    pub fn deform_skin_morph_or_cpu(
        &self,
        positions: &[Vec3],
        normals: &[Vec3],
        skin: Option<SkinInputs<'_>>,
        morph_positions: &[Vec3],
        morph_normals: &[Vec3],
        morph_weights: &[f32],
        flat: bool,
        initial_vertices: &[f32],
    ) -> Result<(wgpu::Buffer, bool)> {
        let rest_pos_norm = pack_rest_pos_norm(positions, normals);
        let (has_skin, skin_data, joints) = match skin {
            Some((j, w, p)) => (true, pack_skin_data(j, w), p),
            None => (false, Vec::new(), &[][..]),
        };
        let morph_deltas = pack_morph_deltas(positions.len(), morph_positions, morph_normals);
        let has_morph_normals = !morph_normals.is_empty() && morph_normals.len() == morph_positions.len();
        if let Some(buffer) = self.dispatch_skin_morph_gpu(
            &rest_pos_norm,
            &skin_data,
            joints,
            &morph_deltas,
            morph_weights,
            has_skin,
            has_morph_normals,
            flat,
            initial_vertices,
        )? {
            return Ok((buffer, true));
        }
        let mut cpu_vertices = initial_vertices.to_vec();
        deform_skin_morph_cpu(
            positions,
            normals,
            skin,
            morph_positions,
            morph_normals,
            morph_weights,
            flat,
            &mut cpu_vertices,
        );
        let buffer = init_buffer(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("supermotion-3d deform cpu fallback"),
                contents: bytemuck::cast_slice(&cpu_vertices),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC,
            },
        );
        Ok((buffer, false))
    }

    pub fn gerstner_water_or_cpu(
        &self,
        size: [f32; 2],
        segments: u32,
        waves: &[WaterWaveInput],
        pinch: f64,
        spread: f64,
        foam: f32,
        base_color: Vec3,
        time: f32,
    ) -> Result<(wgpu::Buffer, bool)> {
        let (params, gpu_waves) = prepare_water_gpu_data(size, segments, waves, pinch, spread, foam, base_color, time);
        if let Some(buffer) = self.dispatch_water_gpu(&params, &gpu_waves)? {
            return Ok((buffer, true));
        }
        let cpu_vertices = gerstner_water_cpu(size, segments, waves, pinch, spread, foam, base_color, time);
        let buffer = init_buffer(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("supermotion-3d water cpu fallback"),
                contents: bytemuck::cast_slice(&cpu_vertices),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC,
            },
        );
        Ok((buffer, false))
    }
}

impl Drop for GpuRenderer {
    fn drop(&mut self) {
        self.save_pipeline_cache();
    }
}

fn pipeline_cache_dir() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".cache")))
            .map(|p| p.join("supermotion").join("wgpu-3d"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(|h| PathBuf::from(h).join("Library").join("Caches").join("supermotion").join("wgpu-3d"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .filter(|p| !p.is_empty())
            .map(|p| PathBuf::from(p).join("supermotion").join("wgpu-3d"))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

fn pipeline_cache_filename(info: &wgpu::AdapterInfo) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(format!("{:?}", info.backend).as_bytes());
    hasher.update(&[0]);
    hasher.update(&info.vendor.to_le_bytes());
    hasher.update(&info.device.to_le_bytes());
    hasher.update(info.driver.as_bytes());
    hasher.update(&[0]);
    hasher.update(info.driver_info.as_bytes());
    hasher.update(&[0]);
    hasher.update(info.name.as_bytes());
    hasher.update(&[0]);
    hasher.update(&(std::mem::size_of::<usize>() as u64).to_le_bytes());
    let hex = hasher.finalize().to_hex();
    format!("vulkan-{:08x}-{:08x}-{}.bin", info.vendor, info.device, &hex[..16])
}

fn encode_pipeline_cache(payload: &[u8]) -> Vec<u8> {
    let digest = blake3::hash(payload);
    let mut encoded = Vec::with_capacity(PIPELINE_CACHE_HEADER_BYTES + payload.len());
    encoded.extend_from_slice(PIPELINE_CACHE_MAGIC);
    encoded.extend_from_slice(&PIPELINE_CACHE_VERSION.to_le_bytes());
    encoded.extend_from_slice(digest.as_bytes());
    encoded.extend_from_slice(payload);
    encoded
}

fn decode_pipeline_cache(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < PIPELINE_CACHE_HEADER_BYTES || &bytes[0..4] != PIPELINE_CACHE_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    if version != PIPELINE_CACHE_VERSION {
        return None;
    }
    let payload = &bytes[PIPELINE_CACHE_HEADER_BYTES..];
    if payload.is_empty() || payload.len() > MAX_PIPELINE_CACHE_BYTES {
        return None;
    }
    if blake3::hash(payload).as_bytes() != &bytes[8..PIPELINE_CACHE_HEADER_BYTES] {
        return None;
    }
    Some(payload)
}

fn load_pipeline_cache_bytes(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::metadata(path).ok()?;
    let max_file = (PIPELINE_CACHE_HEADER_BYTES + MAX_PIPELINE_CACHE_BYTES) as u64;
    if !meta.is_file() || meta.len() > max_file {
        let _ = fs::remove_file(path);
        return None;
    }
    let raw = fs::read(path).ok()?;
    match decode_pipeline_cache(&raw) {
        Some(payload) => Some(payload.to_vec()),
        None => {
            let _ = fs::remove_file(path);
            None
        }
    }
}

fn write_pipeline_cache_bytes(path: &Path, payload: &[u8]) -> bool {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if payload.is_empty() {
        return false;
    }
    // why: the driver never drops old entries, so a full file is deleted for the next run to start a new one.
    if payload.len() > MAX_PIPELINE_CACHE_BYTES {
        let _ = fs::remove_file(path);
        return false;
    }
    let Some(dir) = path.parent() else {
        return false;
    };
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let encoded = encode_pipeline_cache(payload);
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("cache");
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("{stem}.{}.{seq}.tmp", std::process::id()));
    let written = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp)?;
        file.write_all(&encoded)?;
        file.flush()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    true
}

fn explain_scene_gpu_path(scene: &Scene, settings: PathTrace) -> Option<PathFallbackReason> {
    if let Some(reason) = path::explain_unsupported(scene, &[], settings) {
        return Some(reason);
    }
    for object in &scene.objects {
        match object {
            Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } => {
                if let Some(reason) = path::explain_unsupported(scene, std::slice::from_ref(material), settings) {
                    return Some(reason);
                }
            }
            Object::Line { .. } | Object::LineSegments { .. } | Object::Sprite { .. } => {}
            _ => return Some(PathFallbackReason::UnsupportedObject),
        }
    }
    None
}

fn build_path_scene(
    scene: &Scene,
    (width, height): (u32, u32),
    settings: PathTrace,
) -> Result<Option<(World, Vec<Material>, crate::path::Lens)>> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(Error::new(format!(
            "Scene3D: the image is {width}x{height}: each side must be from 1 to {MAX_SIDE}"
        )));
    }
    crate::path::check_gpu(scene, settings)?;
    if !matches!(scene.antialias, 1 | 2 | 4) {
        return Err(Error::new(format!("Scene3D: antialias must be 1, 2 or 4, not {}", scene.antialias)));
    }
    let camera = scene.camera;
    let view = glam::camera::rh::view::look_at_mat4(camera.position, camera.target, camera_up(&camera));
    let aspect = width as f32 / height as f32;
    let projection = camera.projection(aspect);
    if !(projection * view).is_finite() {
        return Err(Error::new("Scene3D: the camera has a non-finite projection"));
    }
    let layout_height = scene.layout_height.unwrap_or(height as f32);
    let mut materials = Vec::new();
    let mut world = World::default();
    for object in &scene.objects {
        check_material(object)?;
        match object {
            Object::Mesh { mesh, matrix, material } => {
                let mut mat = material.clone();
                if let Some(plane) = mat.clip_plane {
                    mat.clip_plane = Some(check_clip_plane(plane)?);
                }
                let material_index = materials.len() as u32;
                materials.push(mat);
                let mat_ref = &materials[material_index as usize];
                let casts = casts_shadow(mat_ref, mesh);
                world.add_mesh(mesh, matrix, mat_ref.flat_shading, Vec4::ONE, material_index, casts)?;
            }
            Object::InstancedMesh { mesh, matrix, material, instances } => {
                check_transform(matrix)?;
                if instances.is_empty() {
                    continue;
                }
                let mut mat = material.clone();
                if let Some(plane) = mat.clip_plane {
                    mat.clip_plane = Some(check_clip_plane(plane)?);
                }
                let material_index = materials.len() as u32;
                materials.push(mat);
                let mat_ref = &materials[material_index as usize];
                let casts = casts_shadow(mat_ref, mesh);
                let auto = mat_ref.alpha_mode == AlphaMode::Auto;
                for inst in instances {
                    let combined = *matrix * inst.matrix;
                    let casts = casts && !(auto && inst.color.w < 1.0);
                    world.add_mesh(mesh, &combined, mat_ref.flat_shading, inst.color, material_index, casts)?;
                }
            }
            Object::Line { color, .. } | Object::LineSegments { color, .. } => {
                let material_index = materials.len() as u32;
                materials.push(line_material(*color));
                line_quads(object, camera.position, |vertices| {
                    world.add_triangle(vertices, material_index, None, None);
                });
            }
            Object::Sprite {
                position,
                size,
                center,
                rotation,
                color,
                size_attenuation,
                blending,
                depth_test,
                axis_lock_y,
                texture,
                matrix,
                soft,
            } => {
                check_sprite(*position, *size, *center, *rotation, *color, texture.as_deref(), matrix, *soft)?;
                let material_index = materials.len() as u32;
                materials.push(sprite_material(*color, *blending, *depth_test, texture, *soft));
                sprite_quad(
                    &camera,
                    layout_height,
                    *position,
                    *size,
                    *center,
                    *rotation,
                    *size_attenuation,
                    *axis_lock_y,
                    matrix,
                    |vertices, sort_key| {
                        world.add_triangle(vertices, material_index, Some(sort_key), None);
                    },
                );
            }
            _ => return Ok(None),
        }
    }
    if !(scene.exposure.is_finite() && scene.exposure > 0.0) {
        return Err(Error::new(format!("Scene3D: exposure must be above 0, not {}", scene.exposure)));
    }
    scene.check_sky()?;
    if let Some(ssao) = scene.ssao {
        ssao.check()?;
    }
    if let Some(dof) = scene.dof {
        dof.check()?;
    }
    if let Some(post) = &scene.post {
        post.check()?;
    }
    if let Some(fog) = scene.fog {
        fog.check()?;
    }
    if let Some(blur) = scene.motion_blur {
        blur.check()?;
    }
    check_lights(&scene.lights)?;
    if !path::can_trace(scene, &materials, settings) {
        return Ok(None);
    }
    let active_dof = scene.dof.filter(Dof::is_active);
    let lens = crate::path::Lens::new(&camera, (width, height), active_dof);
    Ok(Some((world, materials, lens)))
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc, PoisonError,
        atomic::{AtomicUsize, Ordering},
    };

    use glam::{Mat4, Vec3, Vec4};

    use super::{GpuRenderer, side_targets, ssao_wgsl};
    use crate::graphics_card::{adapter, open_device};
    use crate::{Light, LightKind, Material, Object, Scene, primitive};

    #[test]
    fn side_outputs_share_a_pass_within_the_limits_of_the_graphics_card() {
        let limits = |max_color_attachments, max_color_attachment_bytes_per_sample| wgpu::Limits {
            max_color_attachments,
            max_color_attachment_bytes_per_sample,
            ..wgpu::Limits::default()
        };
        assert_eq!(side_targets(&limits(8, 32)), 4, "the bytes of a sample run out first");
        assert_eq!(side_targets(&limits(2, 128)), 2);
        assert_eq!(side_targets(&limits(8, 128)), 5, "the shader has room for five");
        assert_eq!(side_targets(&limits(4, 4)), 1, "one picture always fits");
    }

    #[test]
    fn a_lost_device_fails_the_frame_instead_of_panicking() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        device.on_uncaptured_error(Arc::new(|_| {}));
        let renderer = GpuRenderer::new(&device, &queue).expect("a renderer");
        device.destroy();
        let frame =
            renderer.encode_and_submit(&shadowed_scene(1), 64, 64).and_then(|image| image.read(&device, &queue));
        assert!(frame.is_err());
    }

    fn shadowed_scene(antialias: u32) -> Scene {
        let sun = Light {
            kind: LightKind::Directional,
            position: Vec3::new(2.0, 4.0, 3.0),
            intensity: 2.0,
            ..Light::default()
        };
        let mut scene = Scene {
            shadows: true,
            antialias,
            background: Some(Vec4::new(0.02, 0.03, 0.05, 1.0)),
            lights: vec![sun],
            ..Scene::default()
        };
        scene.camera.position = Vec3::new(0.4, 1.2, 4.6);
        let mesh = |geometry: &str, args: &[f32], matrix: Mat4| Object::Mesh {
            mesh: Arc::new(primitive(geometry, args).expect("a primitive")),
            matrix,
            material: Material::default(),
        };
        scene.objects = vec![
            mesh("sphere", &[0.6], Mat4::IDENTITY),
            mesh("box", &[5.0, 0.1, 5.0], Mat4::from_translation(Vec3::new(0.0, -0.65, 0.0))),
        ];
        scene
    }

    #[test]
    fn frames_reuse_the_shadow_map_and_targets_and_stay_bit_identical() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("a renderer");
        let scene = shadowed_scene(4);
        let held = |key| {
            let lanes = renderer.lanes.lock().unwrap_or_else(PoisonError::into_inner);
            let lane = lanes.front().expect("a lane after a frame");
            let targets = lane.targets.get(&key).cloned().expect("targets after a frame");
            (
                lane.shadow_maps.as_ref().expect("a shadow map after a shadowed frame").array.clone(),
                targets.radiance,
                targets.depth_transient.clone().or(targets.depth_retained),
            )
        };
        let mut frames = Vec::new();
        let mut outputs = Vec::new();
        let mut first = None;
        for _ in 0..3 {
            let image = renderer.encode_and_submit(&scene, 96, 64).expect("the scene encodes");
            frames.push(image.read(&device, &queue).expect("a readback").rgba);
            outputs.push(image.texture);
            let now = held((192, 128, 4));
            assert_eq!(*first.get_or_insert_with(|| now.clone()), now, "the shadow map and targets are reused");
        }
        assert!(frames.windows(2).all(|pair| pair[0] == pair[1]), "repeated frames are bit-identical");
        assert!(
            frames[0].as_chunks::<4>().0.iter().any(|pixel| pixel[..3] != frames[0][..3]),
            "the frame is not blank"
        );
        assert!(outputs[0] != outputs[1] && outputs[1] != outputs[2], "each frame has its own output texture");
        let image = renderer.encode_and_submit(&scene, 48, 32).expect("a smaller frame encodes");
        assert_eq!(image.read(&device, &queue).expect("a readback").width, 48);
        let resized = held((96, 64, 4));
        let first = first.expect("a first frame");
        assert_eq!(resized.0, first.0, "the shadow map does not depend on the size");
        assert!(resized.1 != first.1, "a new size has its own targets");
        renderer.encode_and_submit(&scene, 96, 64).expect("the first size encodes again");
        assert_eq!(held((192, 128, 4)), first, "going back to a size reuses its targets");
    }

    struct Cached(crate::MeshCache);

    impl crate::Assets for Cached {
        fn model(&mut self, src: &str) -> crate::Result<Arc<Vec<crate::ModelPart>>> {
            Err(crate::Error::new(format!("no model {src}")))
        }

        fn texture(&mut self, src: &str) -> crate::Result<Arc<crate::Texture>> {
            Err(crate::Error::new(format!("no texture {src}")))
        }

        fn mesh(
            &mut self,
            key: crate::MeshKey,
            build: &mut dyn FnMut() -> crate::Result<crate::Mesh>,
        ) -> crate::Result<Arc<crate::Mesh>> {
            self.0.get_or_build(key, build)
        }
    }

    #[test]
    fn frames_of_cached_meshes_upload_their_geometry_once() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("a renderer");
        let mut assets = Cached(crate::MeshCache::new(16));
        let identity = "[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]";
        let geometries = |renderer: &GpuRenderer| {
            let cache = renderer.cache.read().unwrap_or_else(PoisonError::into_inner);
            let mut held: Vec<Arc<super::Geometry>> =
                cache.meshes.values().map(|(_, geometry)| geometry.clone()).collect();
            held.sort_unstable_by_key(|geometry| Arc::as_ptr(geometry) as usize);
            held
        };
        let mut seen: Vec<Vec<Arc<super::Geometry>>> = Vec::new();
        for x in [0.0, 0.5, 1.0] {
            let json = format!(
                r#"{{"camera":{{"position":[{x},1,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","objects":[{{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[0.6],"matrix":{identity}}},{{"kind":"extrude","component":"Text3D","contours":[[0,0,1,0,0,1]],"depth":0.2,"matrix":{identity}}}]}}"#
            );
            let scene = crate::parse_scene(&json, &mut assets).expect("the scene parses");
            renderer.encode_and_submit(&scene, 32, 32).expect("the scene encodes");
            drop(scene);
            seen.push(geometries(&renderer));
        }
        assert_eq!(seen[0].len(), 2);
        let same = |left: &[Arc<super::Geometry>], right: &[Arc<super::Geometry>]| {
            left.len() == right.len() && left.iter().zip(right).all(|(left, right)| Arc::ptr_eq(left, right))
        };
        assert!(seen.windows(2).all(|pair| same(&pair[0], &pair[1])), "every frame draws the first frame's geometry");
    }

    #[test]
    fn built_mips_are_the_ones_a_draw_uploads() {
        let map = || Arc::new(crate::Texture::from_srgb_rgba8(2, 2, &[120; 16]).expect("a texture"));
        let material = Material {
            texture: Some(map()),
            matcap: Some(map()),
            emissive_map: Some(map()),
            normal_map: Some(map()),
            roughness_map: Some(map()),
            ao_map: Some(map()),
            ..Material::default()
        };
        let (dot, sprite, unmipped, unused) = (
            map(),
            map(),
            Arc::new((*map()).clone().with_mipmaps(false)),
            Material { texture: Some(map()), ..Material::default() },
        );
        let plane = Arc::new(primitive("plane", &[1.0, 1.0]).expect("a plane"));
        let object = |mesh: &Arc<crate::Mesh>, material: &Material| Object::Mesh {
            mesh: mesh.clone(),
            matrix: Mat4::IDENTITY,
            material: material.clone(),
        };
        let json = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"none","objects":[{"kind":"points","component":"Points3D","positions":[0,0,0],"size":1,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]},{"kind":"sprite","component":"Sprite3D","position":[0,0,0],"size":[1,1],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}]}"#;
        let mut scene = crate::parse_scene(json, &mut Cached(crate::MeshCache::new(1))).expect("the scene parses");
        for held in &mut scene.objects {
            match held {
                Object::Points { texture, .. } => *texture = Some(dot.clone()),
                Object::Sprite { texture, .. } => *texture = Some(sprite.clone()),
                _ => unreachable!("points and a sprite"),
            }
        }
        scene.objects.push(object(&plane, &material));
        scene.objects.push(object(&plane, &Material { texture: Some(unmipped.clone()), ..Material::default() }));
        scene.objects.push(object(&Arc::default(), &unused));
        super::build_mips(&scene);
        let built = |texture: &Option<Arc<crate::Texture>>| {
            let texture = texture.as_ref().expect("a map");
            (texture.mips_ready(false), texture.mips_ready(true))
        };
        for texture in [&material.texture, &material.matcap, &material.roughness_map, &material.ao_map] {
            assert_eq!(built(texture), (true, false));
        }
        assert_eq!(built(&material.normal_map), (false, true));
        assert_eq!(built(&material.emissive_map), (false, false), "a matcap takes the emissive map's slot");
        assert_eq!(built(&Some(dot)), (true, false));
        assert_eq!(built(&Some(sprite)), (true, false));
        assert_eq!(built(&Some(unmipped)), (false, false));
        assert_eq!(built(&unused.texture), (false, false), "an empty mesh draws nothing");
    }

    #[test]
    fn an_encode_while_a_lane_is_busy_draws_into_its_own_shadow_map_and_targets() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("a renderer");
        let scene = shadowed_scene(2);
        renderer.encode_and_submit(&scene, 32, 32).expect("the scene encodes");
        let busy = renderer.lanes.lock().unwrap_or_else(PoisonError::into_inner).pop_front().expect("a lane");
        renderer.encode_and_submit(&scene, 32, 32).expect("the scene encodes beside a busy lane");
        let lanes = renderer.lanes.lock().unwrap_or_else(PoisonError::into_inner);
        let other = lanes.front().expect("a second lane");
        let array = |lane: &super::Lane| lane.shadow_maps.as_ref().map(|maps| maps.array.clone());
        assert!(array(&busy).is_some() && array(other).is_some());
        assert_ne!(array(&busy), array(other), "a busy lane's shadow map is not shared");
        let key = (32, 32, 4);
        assert!(busy.targets[&key].radiance != other.targets[&key].radiance, "a busy lane's targets are not shared");
    }

    #[test]
    fn a_recycled_output_texture_is_drawn_into_again() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("a renderer");
        let scene = shadowed_scene(1);
        let first = renderer.encode_and_submit(&scene, 24, 16).expect("the scene encodes");
        let pixels = first.read(&device, &queue).expect("a readback").rgba;
        renderer.recycle(first.texture.clone());
        let second = renderer.encode_and_submit(&scene, 24, 16).expect("the scene encodes again");
        assert!(second.texture == first.texture, "the recycled texture is reused");
        assert_eq!(second.read(&device, &queue).expect("a readback").rgba, pixels);
        let third = renderer.encode_and_submit(&scene, 24, 16).expect("a third frame encodes");
        assert!(third.texture != first.texture, "a texture in use is not handed out twice");
    }

    #[test]
    fn every_submit_of_a_draw_runs_inside_the_submit_guard() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let submits = Arc::new(AtomicUsize::new(0));
        let guard: super::SubmitGuard = {
            let submits = submits.clone();
            Arc::new(move |submit: &mut dyn FnMut()| {
                submits.fetch_add(1, Ordering::Relaxed);
                submit();
            })
        };
        let guarded = GpuRenderer::with_submit_guard(&device, &queue, guard).expect("a guarded renderer");
        let plain = GpuRenderer::new(&device, &queue).expect("a renderer");
        let mut around = shadowed_scene(1);
        around.camera.equirect = true;
        for (scene, size, expected) in [(shadowed_scene(1), (24, 16), 2), (around, (64, 32), 14)] {
            submits.store(0, Ordering::Relaxed);
            let draw = |renderer: &GpuRenderer| {
                let image = renderer.encode_and_submit(&scene, size.0, size.1).expect("the scene encodes");
                renderer.read_image(&image).expect("a readback").rgba
            };
            assert_eq!(draw(&guarded), draw(&plain));
            assert_eq!(submits.load(Ordering::Relaxed), expected);
        }
    }

    #[test]
    fn reads_in_flight_together_keep_their_own_pixels() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("a renderer");
        let image = |background: Vec4| {
            let scene = crate::Scene { background: Some(background), ..shadowed_scene(1) };
            renderer.encode_and_submit(&scene, 24, 16).expect("the scene encodes")
        };
        let (red, blue) = (image(Vec4::new(1.0, 0.0, 0.0, 1.0)), image(Vec4::new(0.0, 0.0, 1.0, 1.0)));
        let alone = [&red, &blue].map(|image| image.read(&device, &queue).expect("a readback").rgba);
        assert_ne!(alone[0], alone[1]);
        let (first, second) = (renderer.submit_read(&red), renderer.submit_read(&blue));
        let second = renderer.finish_read(second).expect("the second read").rgba;
        let first = renderer.finish_read(first).expect("the first read").rgba;
        assert!([first, second] == alone, "each read returns its own picture");
    }

    enum Corners {
        All,
        Some(Vec<u32>),
    }

    fn corners(mesh: &crate::Mesh) -> Corners {
        let mut used = vec![false; mesh.positions.len()];
        mesh.indices.iter().for_each(|&index| used[index as usize] = true);
        if used.iter().all(|used| *used) {
            return Corners::All;
        }
        Corners::Some((0..used.len() as u32).filter(|&index| used[index as usize]).collect())
    }

    #[test]
    fn shadow_bounds_skip_vertices_no_triangle_uses() {
        let mut mesh = primitive("box", &[1.0, 1.0, 1.0]).expect("a box");
        let far = mesh.positions.len() as u32;
        mesh.positions.push(Vec3::splat(50.0));
        mesh.normals.push(Vec3::Y);
        if !mesh.uvs.is_empty() {
            mesh.uvs.push(glam::Vec2::ZERO);
        }
        let Corners::Some(used) = corners(&mesh) else {
            panic!("the far vertex is unused");
        };
        assert!(!used.contains(&far));
        let full = primitive("box", &[1.0, 1.0, 1.0]).expect("a box");
        assert!(matches!(corners(&full), Corners::All));
        let scene = shadowed_scene(1);
        let by_index: Vec<Vec3> = mesh.indices.iter().map(|&index| mesh.positions[index as usize]).collect();
        let by_corner: Vec<Vec3> = used.iter().map(|&index| mesh.positions[index as usize]).collect();
        let planned = |points: &[Vec3]| {
            let [low, high] = crate::world::bounds_of(points);
            let center = (low + high) / 2.0;
            let radius = points.iter().map(|point| point.distance(center)).fold(1e-3f32, f32::max);
            crate::shadow::plan(&scene.lights, center, radius, crate::ShadowMapType::Pcf).expect("a plan").remove(0)
        };
        let (left, right) = (planned(&by_index), planned(&by_corner));
        let [min, max] = super::local_bounds(&mesh).expect("box bounds");
        let streamed =
            super::shadow_set(&scene, &[super::caster_box(&Material::default(), min, max, Mat4::IDENTITY)], 256)
                .expect("a shadow set")
                .expect("a layer")
                .layers
                .remove(0);
        let bits = |matrix: &Mat4, texel: f32| (matrix.to_cols_array().map(f32::to_bits), texel.to_bits());
        assert_eq!(
            bits(&left.view_projections[0], left.texel),
            bits(&right.view_projections[0], right.texel),
            "unique corners give bit-identical shadow bounds"
        );
        assert_eq!(
            bits(&right.view_projections[0], right.texel),
            bits(&streamed.view_projection, streamed.texel),
            "AABB shadow bounds are bit-identical for axis-aligned box"
        );
    }

    #[test]
    fn lane_reuses_uniform_buffers_and_bind_groups_across_frames() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("a renderer");
        let mut scene = shadowed_scene(2);
        scene.bloom = Some(crate::Bloom::default());
        renderer.encode_and_submit(&scene, 64, 64).expect("first frame");
        let first = {
            let lanes = renderer.lanes.lock().unwrap_or_else(PoisonError::into_inner);
            let lane = lanes.front().expect("lane");
            (
                lane.frame_buffer.clone().expect("frame buffer"),
                lane.draw_buffer.as_ref().expect("draw buffer").0.clone(),
                lane.draw_groups.len(),
                lane.bloom_passes.len(),
                lane.tone_groups.len(),
            )
        };
        renderer.encode_and_submit(&scene, 64, 64).expect("second frame");
        let second = {
            let lanes = renderer.lanes.lock().unwrap_or_else(PoisonError::into_inner);
            let lane = lanes.front().expect("lane");
            (
                lane.frame_buffer.clone().expect("frame buffer"),
                lane.draw_buffer.as_ref().expect("draw buffer").0.clone(),
                lane.draw_groups.len(),
                lane.bloom_passes.len(),
                lane.tone_groups.len(),
            )
        };
        assert_eq!(first, second, "persistent buffers and bind groups are reused across frames");
        assert_eq!(first.2, 1, "untextured meshes share one draw bind group");
    }

    #[test]
    fn opaque_fast_path_matches_cpu_for_mirrored_and_double_sided_meshes() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let mut scene = shadowed_scene(1);
        let mirrored_box = Object::Mesh {
            mesh: Arc::new(primitive("box", &[0.8, 0.8, 0.8]).expect("box")),
            matrix: Mat4::from_translation(Vec3::new(-1.1, 0.0, 0.0)) * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)),
            material: Material { color: Vec4::new(0.8, 0.3, 0.2, 1.0), ..Material::default() },
        };
        let double_plane = Object::Mesh {
            mesh: Arc::new(primitive("plane", &[0.9, 0.9]).expect("plane")),
            matrix: Mat4::from_translation(Vec3::new(1.1, 0.1, 0.0)) * Mat4::from_rotation_y(std::f32::consts::PI),
            material: Material { color: Vec4::new(0.2, 0.6, 0.9, 1.0), double_sided: true, ..Material::default() },
        };
        scene.objects.push(mirrored_box);
        scene.objects.push(double_plane);
        let cpu = crate::render(&scene, 128, 96, 2).expect("cpu");
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let gpu = renderer.encode_and_submit(&scene, 128, 96).expect("gpu").read(&device, &queue).expect("read");
        let mse: f64 = cpu
            .rgba
            .iter()
            .zip(&gpu.rgba)
            .map(|(&a, &b)| {
                let d = f64::from(a) - f64::from(b);
                d * d
            })
            .sum::<f64>()
            / cpu.rgba.len() as f64;
        let psnr = if mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() };
        assert!(psnr >= 45.0, "mirrored and double-sided opaque pipelines match CPU: {psnr:.2} dB");
    }

    #[test]
    fn shadow_catcher_pipeline_and_four_tap_pcf_match_cpu() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let mut scene = Scene {
            shadows: true,
            antialias: 1,
            environment: crate::Environment::None,
            background: None,
            lights: vec![Light {
                kind: LightKind::Directional,
                position: Vec3::new(3.0, 6.0, 2.0),
                target: Vec3::ZERO,
                intensity: 2.0,
                ..Light::default()
            }],
            ..Scene::default()
        };
        scene.camera.position = Vec3::new(0.0, 3.5, 5.5);
        scene.camera.target = Vec3::new(0.0, -0.5, 0.0);
        scene.objects = vec![
            Object::Mesh {
                mesh: Arc::new(primitive("plane", &[24.0, 24.0]).expect("plane")),
                matrix: Mat4::from_translation(Vec3::new(0.0, -1.0, 0.0))
                    * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
                material: Material {
                    shadow_catcher: Some(0.6),
                    cast_shadow: false,
                    receive_shadow: true,
                    ..Material::default()
                },
            },
            Object::Mesh {
                mesh: Arc::new(primitive("sphere", &[0.6]).expect("sphere")),
                matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0)),
                material: Material { color: Vec4::new(0.7, 0.7, 0.7, 1.0), ..Material::default() },
            },
        ];
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let prepared = renderer.prepare(&scene, (128, 96), 1, 1).expect("prepare");
        assert!(
            prepared.draws.iter().any(|draw| draw.pipeline == super::PipelineKind::ShadowCatcher),
            "shadow catcher routes to dedicated pipeline"
        );
        let cpu = crate::render(&scene, 128, 96, 2).expect("cpu");
        let gpu = renderer.encode_and_submit(&scene, 128, 96).expect("gpu").read(&device, &queue).expect("read");
        let mse: f64 = cpu
            .rgba
            .iter()
            .zip(&gpu.rgba)
            .map(|(&a, &b)| {
                let d = f64::from(a) - f64::from(b);
                d * d
            })
            .sum::<f64>()
            / cpu.rgba.len() as f64;
        let psnr = if mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() };
        assert!(psnr >= 45.0, "shadow catcher fast path and 4-tap PCF match CPU: {psnr:.2} dB");
    }

    #[test]
    fn transparent_fast_path_and_material_interning_merge_identical_glass_meshes() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let mut scene = shadowed_scene(1);
        let glass = Material {
            color: Vec4::new(0.7, 0.85, 1.0, 0.36),
            metalness: 0.05,
            roughness: 0.1,
            clearcoat: 0.9,
            clearcoat_roughness: 0.06,
            ..Material::default()
        };
        let box_mesh = Arc::new(primitive("roundedBox", &[0.8, 1.4, 0.2, 0.04]).expect("rbox"));
        scene.objects.push(Object::Mesh {
            mesh: box_mesh.clone(),
            matrix: Mat4::from_translation(Vec3::new(-0.9, 0.0, 0.5)) * Mat4::from_rotation_y(0.3),
            material: glass.clone(),
        });
        scene.objects.push(Object::Mesh {
            mesh: box_mesh,
            matrix: Mat4::from_translation(Vec3::new(0.9, 0.0, 0.4)) * Mat4::from_rotation_y(-0.3),
            material: glass,
        });
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let prepared = renderer.prepare(&scene, (128, 96), 1, 1).expect("prepare");
        let glass_draws: Vec<_> =
            prepared.draws.iter().filter(|draw| draw.pipeline == super::PipelineKind::TransparentBack).collect();
        assert_eq!(glass_draws.len(), 1, "identical single-sided glass meshes merge into one draw call");
        let cpu = crate::render(&scene, 128, 96, 2).expect("cpu");
        let gpu = renderer.encode_and_submit(&scene, 128, 96).expect("gpu").read(&device, &queue).expect("read");
        let mse: f64 = cpu
            .rgba
            .iter()
            .zip(&gpu.rgba)
            .map(|(&a, &b)| {
                let d = f64::from(a) - f64::from(b);
                d * d
            })
            .sum::<f64>()
            / cpu.rgba.len() as f64;
        let psnr = if mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() };
        assert!(psnr >= 45.0, "merged single-sided clearcoat glass matches CPU: {psnr:.2} dB");
    }

    #[test]
    fn half_float_conversion_rounds_to_nearest_even_and_saturates() {
        let half = super::to_f16;
        assert_eq!(half(0.0), 0x0000);
        assert_eq!(half(-0.0), 0x8000);
        assert_eq!(half(1.0), 0x3c00);
        assert_eq!(half(-2.0), 0xc000);
        assert_eq!(half(65504.0), 0x7bff);
        assert_eq!(half(65520.0), 0x7c00, "the rounding boundary above the largest half float is infinity");
        assert_eq!(half(1.0 + 2.0f32.powi(-12)), 0x3c00, "below half an ulp stays");
        assert_eq!(half(1.0 + 2.0f32.powi(-11)), 0x3c00, "a tie rounds to the even mantissa");
        assert_eq!(half(1.0 + 2.0f32.powi(-11) + 2.0f32.powi(-20)), 0x3c01, "above the tie rounds up");
        assert_eq!(half(2.0f32.powi(-14)), 0x0400, "the smallest normal");
        assert_eq!(half(2.0f32.powi(-24)), 0x0001, "the smallest subnormal");
        assert_eq!(half(2.0f32.powi(-25)), 0x0000, "half the smallest subnormal is a tie to zero");
        assert_eq!(half(5.0 * 2.0f32.powi(-26)), 0x0001);
        assert_eq!(half(3.0 * 2.0f32.powi(-25)), 0x0002, "1.5 subnormals tie to the even one");
        assert_eq!(half(65519.0), 0x7bff, "below 65520 it stays the largest finite");
        assert_eq!(half(65521.0), 0x7c00, "above 65520 it is infinity");
        assert_eq!(half(2.0f32.powi(-14) - 2.0f32.powi(-26)), 0x0400, "a subnormal carry becomes the smallest normal");
    }

    #[test]
    fn half_float_conversion_is_right_on_both_sides_of_every_rounding_boundary() {
        let value = |bits: u16| {
            let (exponent, mantissa) = (i32::from(bits >> 10), f32::from(bits & 0x3ff));
            if exponent == 0 { mantissa * 2.0f32.powi(-24) } else { (1024.0 + mantissa) * 2.0f32.powi(exponent - 25) }
        };
        for low in 0..0x7c00u16 {
            let middle = f32::midpoint(value(low), value(low + 1));
            let even = low + (low & 1);
            for (given, expected) in [
                (value(low), low),
                (middle.next_down(), low),
                (middle, even),
                (middle.next_up(), low + 1),
                (value(low + 1).next_down(), low + 1),
            ] {
                assert_eq!(super::to_f16(given), expected, "{given:e} after {low:#06x}");
                assert_eq!(super::to_f16(-given), expected | 0x8000, "-{given:e}");
            }
        }
    }

    #[test]
    fn bloom_taps_pair_up_and_weigh_one_together() {
        for (radius_px, max_taps) in [(0.0f32, 0u32), (0.5, 1), (6.0, 3), (13.5, 7), (16.0, 8)] {
            let taps = super::bloom_taps(radius_px);
            assert_eq!(taps.tap_count, max_taps, "tap count for radius {radius_px}");
            let mut sum = taps.center_weight;
            for i in 0..taps.tap_count as usize {
                sum += 2.0 * taps.pairs[i * 2 + 1];
            }
            assert!((sum - 1.0).abs() < 1e-5, "weights sum to 1.0 for radius {radius_px}: {sum}");
        }
    }

    #[test]
    fn cold_cache_miss_still_rejects_non_finite_line() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let mut scene = shadowed_scene(1);
        scene.objects.push(Object::Line {
            points: vec![Vec3::ZERO, Vec3::new(f32::NAN, 1.0, 0.0)],
            width: 0.05,
            color: Vec4::ONE,
            matrix: Mat4::IDENTITY,
            closed: false,
            dash_size: 0.0,
            gap_size: 0.0,
            dash_scale: 1.0,
            dash_offset: 0.0,
            colors: Vec::new(),
        });
        assert!(renderer.encode_and_submit(&scene, 32, 32).is_err(), "cold cache miss must reject NaN line");
    }

    #[test]
    fn bounds_cache_prunes_dead_shadow_catcher_meshes_independently() {
        let mut cache = super::Cache::default();
        for _ in 0..=super::FIRST_PRUNE {
            let mesh = Arc::new(primitive("plane", &[4.0, 4.0]).expect("plane"));
            assert!(cache.mesh_bounds(&mesh).is_some());
        }
        cache.maybe_prune();
        assert!(cache.bounds.is_empty(), "dead catcher bounds should prune even with zero cached meshes");
    }

    #[test]
    fn opaque_shadow_catcher_with_zero_color_alpha_still_renders_shadow() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let mut scene = Scene {
            shadows: true,
            antialias: 1,
            environment: crate::Environment::None,
            background: None,
            lights: vec![Light {
                kind: LightKind::Directional,
                position: Vec3::new(2.0, 6.0, 1.0),
                target: Vec3::ZERO,
                intensity: 2.0,
                ..Light::default()
            }],
            ..Scene::default()
        };
        scene.camera.position = Vec3::new(0.0, 4.0, 0.01);
        scene.camera.target = Vec3::ZERO;
        scene.objects = vec![
            Object::Mesh {
                mesh: Arc::new(primitive("plane", &[10.0, 10.0]).expect("plane")),
                matrix: Mat4::from_translation(Vec3::new(0.0, -0.5, 0.0))
                    * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
                material: Material {
                    color: Vec4::new(1.0, 1.0, 1.0, 0.0),
                    alpha_mode: crate::AlphaMode::Opaque,
                    shadow_catcher: Some(0.7),
                    cast_shadow: false,
                    receive_shadow: true,
                    ..Material::default()
                },
            },
            Object::Mesh {
                mesh: Arc::new(primitive("sphere", &[0.6]).expect("sphere")),
                matrix: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
                material: Material::default(),
            },
        ];
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let gpu = renderer.encode_and_submit(&scene, 96, 96).expect("gpu").read(&device, &queue).expect("read");
        let max_shadow_alpha = gpu
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] == 0 && px[1] == 0 && px[2] == 0 && px[3] < 250)
            .map(|px| px[3])
            .max()
            .unwrap_or(0);
        assert!(
            max_shadow_alpha > 100,
            "Opaque shadow catcher with color.w=0 must still darken shadow: {max_shadow_alpha}"
        );
    }

    #[test]
    fn scene_pipelines_are_saved_while_the_renderer_is_alive() {
        let Some(adapter) = adapter() else {
            return;
        };
        let features = adapter.features() & wgpu::Features::PIPELINE_CACHE;
        if features.is_empty() {
            return;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("device");
        let mut renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        assert!(renderer.pipeline_cache.is_some(), "a device with PIPELINE_CACHE has a pipeline cache");
        let sphere = Arc::new(primitive("sphere", &[0.6]).expect("sphere"));
        let scene = |double_sided| Scene {
            objects: vec![Object::Mesh {
                mesh: sphere.clone(),
                matrix: Mat4::IDENTITY,
                material: Material { double_sided, ..Material::default() },
            }],
            ..Scene::default()
        };
        renderer.encode_and_submit(&scene(false), 32, 32).expect("gpu");

        let dir = std::env::temp_dir().join(format!("supermotion-scene-pipelines-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("cache.bin");
        renderer.pipeline_cache_path = Some(path.clone());
        *renderer.pipeline_cache_digest.lock().expect("digest") = [0; 32];
        renderer.encode_and_submit(&scene(true), 32, 32).expect("gpu");
        let saved = super::load_pipeline_cache_bytes(&path).is_some();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(saved, "the scene's pipelines were not saved");
    }

    #[test]
    fn opaque_line_uses_alpha_test_pipeline() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let mut scene = shadowed_scene(1);
        scene.objects = vec![Object::Line {
            points: vec![Vec3::new(-1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
            width: 0.1,
            color: Vec4::new(1.0, 0.5, 0.2, 1.0),
            matrix: Mat4::IDENTITY,
            closed: false,
            dash_size: 0.0,
            gap_size: 0.0,
            dash_scale: 1.0,
            dash_offset: 0.0,
            colors: Vec::new(),
        }];
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let prepared = renderer.prepare(&scene, (64, 64), 1, 1).expect("prepare");
        assert_eq!(prepared.draws.len(), 1);
        assert_eq!(prepared.draws[0].pipeline, super::PipelineKind::AlphaTest);

        let mut translucent_scene = shadowed_scene(1);
        translucent_scene.objects = vec![Object::Line {
            points: vec![Vec3::new(-1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
            width: 0.1,
            color: Vec4::ONE,
            matrix: Mat4::IDENTITY,
            closed: false,
            dash_size: 0.0,
            gap_size: 0.0,
            dash_scale: 1.0,
            dash_offset: 0.0,
            colors: vec![Vec4::new(1.0, 0.0, 0.0, 0.5), Vec4::new(0.0, 0.0, 1.0, 1.0)],
        }];
        assert!(super::scene_has_normal_transparent(&translucent_scene));
        let prepared = renderer.prepare(&translucent_scene, (64, 64), 1, 1).expect("prepare");
        assert_eq!(prepared.draws.len(), 1);
        assert_eq!(prepared.draws[0].pipeline, super::PipelineKind::Transparent);
    }

    #[test]
    fn opaque_textured_and_vertex_colored_meshes_use_no_coat_pipeline() {
        let tex = Arc::new(crate::Texture::from_srgb_rgba8(1, 1, &[255, 255, 255, 255]).expect("tex"));
        let plain_tex = Material { texture: Some(tex), ..Material::default() };
        assert_eq!(super::pipeline_kind(&plain_tex, false, false, false, false), super::PipelineKind::OpaqueNoCoatBack);
        assert_eq!(super::pipeline_kind(&plain_tex, true, false, false, false), super::PipelineKind::OpaqueNoCoatFront);
        let double_tex = Material { double_sided: true, ..plain_tex.clone() };
        assert_eq!(
            super::pipeline_kind(&double_tex, false, false, false, false),
            super::PipelineKind::OpaqueNoCoatDouble
        );
        let vcol = Material::default();
        assert_eq!(super::pipeline_kind(&vcol, false, false, true, false), super::PipelineKind::OpaqueNoCoatBack);
        let coated = Material { clearcoat: 0.5, ..plain_tex.clone() };
        assert_eq!(super::pipeline_kind(&coated, false, false, false, false), super::PipelineKind::OpaqueBack);
        let triplanar = Material { triplanar: Some(1.0), ..plain_tex };
        assert_eq!(super::pipeline_kind(&triplanar, false, false, false, false), super::PipelineKind::OpaqueBack);
        let key_global_clip =
            super::draw_pipeline_key(4, super::PipelineKind::OpaqueNoCoatBack, &vcol, true, super::DEPTH);
        assert!(key_global_clip.clipped);
    }

    #[test]
    fn opaque_plain_meshes_use_compact_pipeline_and_sort_front_to_back() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let mut scene = shadowed_scene(1);
        let far_mesh = Arc::new(primitive("sphere", &[0.4]).expect("sphere"));
        let near_mesh = Arc::new(primitive("box", &[0.4, 0.4, 0.4]).expect("box"));
        let coat_mesh = Arc::new(primitive("box", &[0.3, 0.3, 0.3]).expect("box"));
        let mat = Material { color: Vec4::new(0.8, 0.4, 0.2, 1.0), roughness: 0.4, ..Material::default() };
        let coat_mat = Material { clearcoat: 0.8, ..mat.clone() };
        let irid_mesh = Arc::new(primitive("box", &[0.3, 0.3, 0.3]).expect("box"));
        let irid_mat = Material { iridescence: 0.7, ..mat.clone() };
        scene.objects = vec![
            Object::Mesh {
                mesh: far_mesh,
                matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0)),
                material: mat.clone(),
            },
            Object::Mesh { mesh: near_mesh, matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, 1.5)), material: mat },
            Object::Mesh {
                mesh: coat_mesh,
                matrix: Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)),
                material: coat_mat,
            },
            Object::Mesh {
                mesh: irid_mesh,
                matrix: Mat4::from_translation(Vec3::new(-1.0, 0.0, 0.0)),
                material: irid_mat,
            },
        ];
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let prepared = renderer.prepare(&scene, (128, 96), 1, 1).expect("prepare");
        assert_eq!(prepared.draws.len(), 4);
        assert_eq!(prepared.draws[0].pipeline, super::PipelineKind::OpaquePlainNoCoatBack);
        assert_eq!(prepared.draws[1].pipeline, super::PipelineKind::OpaquePlainNoCoatBack);
        assert_eq!(prepared.draws[2].pipeline, super::PipelineKind::OpaquePlainBack);
        assert_eq!(prepared.draws[3].pipeline, super::PipelineKind::OpaquePlainBack);
        assert!(prepared.draws[0].camera_dist_sq <= prepared.draws[1].camera_dist_sq);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn solid_instanced_and_mapped_meshes_match_the_general_shader_bit_for_bit() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let texels = (0..64u8).flat_map(|i| [i * 3, 255 - i * 2, 90 + i, 255]).collect::<Vec<u8>>();
        let map = Arc::new(crate::Texture::from_linear_rgba8(8, 8, &texels).expect("texture"));
        let scene = |general: bool, double_sided: bool| {
            let material = Material {
                color: Vec4::new(0.8, 0.4, 0.2, 1.0),
                roughness: 0.4,
                clearcoat: 0.5,
                uv_anisotropy: general,
                double_sided,
                ..Material::default()
            };
            let at = |x: f32, flip: f32| crate::Instance {
                matrix: Mat4::from_translation(Vec3::new(x, 0.2, 0.6)) * Mat4::from_scale(Vec3::new(flip, 1.0, 1.0)),
                color: Vec4::new(0.9, 0.7, 1.0, 1.0),
                ..crate::Instance::default()
            };
            let mapped = Material {
                normal_map: Some(map.clone()),
                roughness_map: Some(map.clone()),
                ao_map: Some(map.clone()),
                texture: Some(map.clone()),
                ..material.clone()
            };
            let mut scene = shadowed_scene(4);
            scene.objects = vec![
                Object::InstancedMesh {
                    mesh: Arc::new(primitive("torus", &[0.3, 0.1]).expect("torus")),
                    matrix: Mat4::IDENTITY,
                    material,
                    instances: vec![at(-0.5, 1.0), at(0.5, -1.0)],
                },
                Object::Mesh {
                    mesh: Arc::new(primitive("box", &[3.0, 0.1, 3.0]).expect("box")),
                    matrix: Mat4::from_translation(Vec3::new(0.0, -0.4, 0.0)),
                    material: mapped,
                },
            ];
            scene
        };
        for double_sided in [false, true] {
            for general in [false, true] {
                let prepared = renderer.prepare(&scene(general, double_sided), (256, 256), 4, 1).expect("prepare");
                let drawn: Vec<_> = prepared.draws.iter().map(|draw| draw.pipeline).collect();
                let mapped = drawn.iter().filter(|&&kind| kind == super::PipelineKind::AlphaTest).count();
                let instanced = drawn.iter().filter(|&&kind| kind == super::PipelineKind::OpaqueInstanced).count();
                assert_eq!((mapped, instanced), (1, 2));
                assert!(prepared.draws.iter().all(|draw| draw.pipeline_key.solid != general));
            }
            let image = |general: bool| {
                let scene = scene(general, double_sided);
                renderer.encode_and_submit(&scene, 256, 256).expect("gpu").read(&device, &queue).expect("read").rgba
            };
            let solid = image(false);
            assert!(solid.as_chunks::<4>().0.iter().any(|pixel| pixel != &solid[..4]), "the scene draws something");
            assert!(solid == image(true), "double_sided={double_sided}");
        }
    }

    #[test]
    fn rg11b10_glow_and_fused_downsample_bright_match_cpu_at_antialias_4() {
        let Some(adapter) = adapter() else {
            return;
        };
        let features = adapter.features() & wgpu::Features::RG11B10UFLOAT_RENDERABLE;
        let limits = adapter.limits();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            required_limits: limits,
            ..Default::default()
        }))
        .expect("device");
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        assert!(renderer.down_bright().is_some());
        if features.contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE) {
            assert_eq!(renderer.glow_format, wgpu::TextureFormat::Rg11b10Ufloat);
        }
        let mut scene = shadowed_scene(4);
        scene.bloom = Some(crate::Bloom { threshold: 0.8, intensity: 0.45, radius: 0.025 });
        let emissive = Material {
            color: Vec4::new(1.0, 0.9, 0.6, 1.0),
            emissive: Vec3::new(2.5, 1.8, 0.8),
            roughness: 0.2,
            ..Material::default()
        };
        scene.objects.push(Object::Mesh {
            mesh: Arc::new(primitive("sphere", &[0.35]).expect("sphere")),
            matrix: Mat4::from_translation(Vec3::new(0.6, 0.4, 0.4)),
            material: emissive,
        });
        let cpu = crate::render(&scene, 512, 512, 4).expect("cpu");
        let gpu_a = renderer.encode_and_submit(&scene, 512, 512).expect("gpu a").read(&device, &queue).expect("read a");
        let gpu_b = renderer.encode_and_submit(&scene, 512, 512).expect("gpu b").read(&device, &queue).expect("read b");
        assert_eq!(gpu_a.rgba, gpu_b.rgba);
        let mse: f64 = cpu
            .rgba
            .iter()
            .zip(&gpu_a.rgba)
            .map(|(&a, &b)| {
                let d = f64::from(a) - f64::from(b);
                d * d
            })
            .sum::<f64>()
            / cpu.rgba.len() as f64;
        let psnr = if mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() };
        assert!(psnr >= 37.0, "aa4 bloom + rg11b10 + fused downsample matches CPU: {psnr:.2} dB");
    }

    #[test]
    fn extreme_hdr_blue_emissive_stays_finite_with_rg11b10_glow() {
        let Some(adapter) = adapter() else {
            return;
        };
        let features = adapter.features() & wgpu::Features::RG11B10UFLOAT_RENDERABLE;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("device");
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        for antialias in [2u32, 4] {
            let mut scene = shadowed_scene(antialias);
            scene.environment = crate::Environment::None;
            scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
            scene.lights.clear();
            scene.bloom = Some(crate::Bloom { threshold: 1.0, intensity: 0.6, radius: 0.04 });
            let blue_sun = Material {
                color: Vec4::new(0.0, 0.0, 0.0, 1.0),
                emissive: Vec3::new(0.0, 0.0, 100_000.0),
                roughness: 1.0,
                ..Material::default()
            };
            scene.objects = vec![Object::Mesh {
                mesh: Arc::new(primitive("sphere", &[0.5]).expect("sphere")),
                matrix: Mat4::IDENTITY,
                material: blue_sun,
            }];
            let img = renderer.encode_and_submit(&scene, 512, 512).expect("gpu").read(&device, &queue).expect("read");
            let bright_blue = img.rgba.as_chunks::<4>().0.iter().filter(|p| p[2] > 200).count();
            let halo_blue = img.rgba.as_chunks::<4>().0.iter().filter(|p| p[2] > 10 && p[2] < 240).count();
            let center_b = img.rgba[(256 * 512 + 256) * 4 + 2];
            assert!(
                bright_blue > 5000 && halo_blue > 500 && center_b > 200,
                "aa={antialias} blue bloom halo corrupted: bright={bright_blue}, halo={halo_blue}, center_b={center_b}"
            );
        }
    }

    #[test]
    fn draw_groups_cache_never_exceeds_hard_cap_with_live_textures() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("a renderer");
        let plane = Arc::new(primitive("plane", &[0.2, 0.2]).expect("plane"));
        let count = super::DRAW_GROUPS_CAP + 16;
        let textures: Vec<Arc<crate::Texture>> = (0..count)
            .map(|i| {
                let lo = (i & 0xff) as u8;
                let hi = ((i >> 8) * 60) as u8;
                Arc::new(crate::Texture::from_srgb_rgba8(1, 1, &[lo, 255 - lo, hi, 255]).expect("tex"))
            })
            .collect();
        let mut scene = Scene { environment: crate::Environment::None, antialias: 1, ..Scene::default() };
        scene.camera.position = Vec3::new(0.0, 0.0, 5.0);
        scene.objects = textures
            .iter()
            .enumerate()
            .map(|(i, tex)| {
                let mat = Material { texture: Some(tex.clone()), unlit: true, ..Material::default() };
                Object::Mesh {
                    mesh: plane.clone(),
                    matrix: Mat4::from_translation(Vec3::new(
                        (i % 32) as f32 * 0.1 - 1.5,
                        (i / 32) as f32 * 0.1 - 1.5,
                        0.0,
                    )),
                    material: mat,
                }
            })
            .collect();
        renderer.encode_and_submit(&scene, 64, 64).expect("renders");
        let lanes = renderer.lanes.lock().unwrap_or_else(PoisonError::into_inner);
        let lane = lanes.front().expect("lane");
        assert!(
            lane.draw_groups.len() <= super::DRAW_GROUPS_CAP,
            "draw_groups exceeded hard cap: {}",
            lane.draw_groups.len()
        );
    }

    #[test]
    fn ssao_wgsl_gates_subgroups_and_composes_with_immediates() {
        let base = ssao_wgsl(false, false);
        assert_eq!(base.as_ref(), include_str!("ssao.wgsl"));
        assert!(!base.contains("enable subgroups;"));
        assert!(!base.contains("quadSwap"));

        let imm_only = ssao_wgsl(true, false);
        assert!(imm_only.contains("var<immediate> params: SsaoParams;"));
        assert!(!imm_only.contains("@group(0) @binding(0) var<uniform> params: SsaoParams;"));
        assert!(!imm_only.contains("enable subgroups;"));

        for use_imm in [false, true] {
            let src = ssao_wgsl(use_imm, true);
            assert!(src.starts_with("enable subgroups;\n"));
            assert_eq!(src.contains("var<immediate> params: SsaoParams;"), use_imm);
            assert_eq!(src.contains("@group(0) @binding(0) var<uniform> params: SsaoParams;"), !use_imm);
            let qx = src.find("quadSwapX(dc)").expect("quadSwapX");
            let qy = src.find("quadSwapY(dc)").expect("quadSwapY");
            let early = src.find("if dc >= 1.0").expect("early depth exit");
            assert!(qx < early && qy < early);
        }
    }

    #[test]
    fn only_software_devices_get_the_shader_that_filters_by_itself() {
        let scene = include_str!("scene.wgsl");
        for device_type in [wgpu::DeviceType::DiscreteGpu, wgpu::DeviceType::IntegratedGpu] {
            assert_eq!(super::filtered_wgsl(scene, device_type), scene);
        }
        let own = "fn sample_map_grad(uv: vec2f) -> vec4f { return vec4f(uv, 0.0, 1.0); }";
        assert_eq!(super::filtered_wgsl(own, wgpu::DeviceType::Cpu), own, "a custom shader keeps its own function");
        let filtered = super::filtered_wgsl(scene, wgpu::DeviceType::Cpu);
        assert!(filtered.contains("fn sample_map_by_driver("));
        let module = wgpu::naga::front::wgsl::parse_str(&filtered).expect("the software shader parses");
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        );
        validator.validate(&module).expect("the software shader validates");
    }

    #[test]
    fn a_draw_carries_the_anisotropy_of_each_map() {
        let map = |anisotropy: u16| {
            let texture = crate::Texture::from_srgb_rgba8(2, 2, &[255; 16]).expect("texture");
            Some(Arc::new(texture.with_mipmaps(true).with_anisotropy(anisotropy)))
        };
        let material = Material {
            texture: map(1),
            emissive_map: map(2),
            normal_map: map(4),
            roughness_map: map(8),
            ao_map: map(16),
            ..Material::default()
        };
        let mut bytes = Vec::new();
        super::push_draw(&mut bytes, &material, &Mat4::IDENTITY, false, 1024);
        let scene = wgpu::naga::front::wgsl::parse_str(include_str!("scene.wgsl")).expect("scene.wgsl parses");
        let draw = scene.types.iter().map(|(_, kind)| kind).find(|kind| kind.name.as_deref() == Some("Draw"));
        let Some(wgpu::naga::TypeInner::Struct { members, .. }) = draw.map(|kind| &kind.inner) else {
            panic!("no struct Draw")
        };
        let info = members.iter().find(|member| member.name.as_deref() == Some("extra_clip_info")).expect("the field");
        let at = info.offset as usize + 12;
        let bits = u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"));
        assert_eq!([0, 1, 2, 3, 4].map(|slot| (bits >> (slot * 5)) & 31), [1, 2, 4, 8, 16]);
    }

    #[test]
    fn scene_unclipped_entry_points_have_no_kill_in_naga() {
        let src = include_str!("scene.wgsl");
        let module = wgpu::naga::front::wgsl::parse_str(src).expect("scene.wgsl parses");
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        );
        validator.validate(&module).expect("scene.wgsl validates");

        fn block_has_kill(block: &wgpu::naga::Block, module: &wgpu::naga::Module, seen: &mut Vec<usize>) -> bool {
            for stmt in block.iter() {
                match stmt {
                    wgpu::naga::Statement::Kill => return true,
                    wgpu::naga::Statement::Block(inner) => {
                        if block_has_kill(inner, module, seen) {
                            return true;
                        }
                    }
                    wgpu::naga::Statement::If { accept, reject, .. } => {
                        if block_has_kill(accept, module, seen) || block_has_kill(reject, module, seen) {
                            return true;
                        }
                    }
                    wgpu::naga::Statement::Switch { cases, .. } => {
                        for case in cases {
                            if block_has_kill(&case.body, module, seen) {
                                return true;
                            }
                        }
                    }
                    wgpu::naga::Statement::Loop { body, continuing, .. } => {
                        if block_has_kill(body, module, seen) || block_has_kill(continuing, module, seen) {
                            return true;
                        }
                    }
                    wgpu::naga::Statement::Call { function, .. } => {
                        let idx = function.index();
                        if !seen.contains(&idx) {
                            seen.push(idx);
                            if block_has_kill(&module.functions[*function].body, module, seen) {
                                return true;
                            }
                        }
                    }
                    _ => {}
                }
            }
            false
        }

        let required = [
            "fs_plain_no_coat_unclipped",
            "fs_plain_no_coat_double_unclipped",
            "fs_plain_unclipped",
            "fs_plain_double_unclipped",
            "fs_opaque_no_coat_unclipped",
            "fs_opaque_no_coat_double_unclipped",
            "fs_opaque_unclipped",
            "fs_opaque_double_unclipped",
            "fs_transparent_unclipped",
            "fs_transparent_double_unclipped",
            "fs_transparent_focus_unclipped",
            "fs_transparent_double_focus_unclipped",
        ];
        for name in required {
            let entry = module
                .entry_points
                .iter()
                .find(|ep| ep.name == name)
                .unwrap_or_else(|| panic!("missing unclipped entry point: {name}"));
            let mut seen = Vec::new();
            assert!(
                !block_has_kill(&entry.function.body, &module, &mut seen),
                "entry point {name} must not contain Kill/discard"
            );
        }
    }

    #[test]
    fn optimized_post_and_effect_shaders_validate_in_naga() {
        let lens_imm = include_str!("lens.wgsl").replacen(
            "@group(0) @binding(1) var<uniform> lens: Lens;",
            "var<immediate> lens: Lens;",
            1,
        );
        for (label, source, caps) in [
            ("bloom.wgsl", include_str!("bloom.wgsl"), wgpu::naga::valid::Capabilities::empty()),
            ("dof.wgsl", include_str!("dof.wgsl"), wgpu::naga::valid::Capabilities::empty()),
            ("volume.wgsl", include_str!("volume.wgsl"), wgpu::naga::valid::Capabilities::empty()),
            ("lens.wgsl", include_str!("lens.wgsl"), wgpu::naga::valid::Capabilities::empty()),
            ("lens_imm.wgsl", lens_imm.as_str(), wgpu::naga::valid::Capabilities::all()),
            ("ssao.wgsl", include_str!("ssao.wgsl"), wgpu::naga::valid::Capabilities::empty()),
        ] {
            let module = wgpu::naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{label}: {e}"));
            let mut validator = wgpu::naga::valid::Validator::new(wgpu::naga::valid::ValidationFlags::all(), caps);
            validator.validate(&module).unwrap_or_else(|e| panic!("{label} validate: {e}"));
        }
    }

    #[test]
    fn point_shadow_uses_dedicated_array_without_inflating_directional_size() {
        let mut scene = shadowed_scene(1);
        scene.lights.push(Light {
            kind: LightKind::Point,
            position: Vec3::new(0.0, 2.0, 0.0),
            intensity: 5.0,
            cast_shadow: true,
            ..Default::default()
        });
        let set = super::shadow_set(
            &scene,
            &[super::caster_box(&Material::default(), Vec3::splat(-0.5), Vec3::splat(0.5), Mat4::IDENTITY)],
            256,
        )
        .expect("shadow_set")
        .expect("shadow set");
        assert_eq!(set.dir_layers, 1);
        assert_eq!(set.point_layers, 6);
        assert_eq!(set.size, crate::shadow::DEFAULT_SIZE as u32);
        assert_eq!(set.point_size, crate::shadow::LOCAL_SIZE as u32);
        assert_eq!(set.layers.len(), 7);
        assert!(!set.layers[0].is_point);
        assert_eq!(set.layers[0].array_layer, 0);
        for (face, layer) in set.layers[1..].iter().enumerate() {
            assert!(layer.is_point);
            assert_eq!(layer.array_layer, face as u32);
        }
        assert_eq!(set.lights[0].first, 0);
        assert_eq!(set.lights[0].array_first, 0);
        assert_eq!(set.lights[1].first, 1);
        assert_eq!(set.lights[1].array_first, 0);
    }

    #[test]
    fn shadow_cache_key_invalidates_on_change_and_skips_empty_faces() {
        let empty_layer = super::ShadowLayer {
            view_projection: Mat4::IDENTITY,
            size: 1024,
            texel: 1.0 / 512.0,
            depth_bias: crate::shadow::DepthBias::Orthographic,
            bounds: [10.0, 10.0, 10.0, 10.0],
            is_point: true,
            array_layer: 2,
        };
        assert!(super::shadow_face_is_empty(&empty_layer, false));
        assert!(super::shadow_face_is_empty(&empty_layer, true));

        let active_layer = super::ShadowLayer { bounds: [0.0, 0.0, 1024.0, 1024.0], ..empty_layer };
        assert!(!super::shadow_face_is_empty(&active_layer, true));
        assert!(super::shadow_face_is_empty(&active_layer, false));

        let k_empty_a = super::shadow_layer_key(&empty_layer, true, &[], &[], &[], &[]);
        let k_empty_b = super::shadow_layer_key(&active_layer, true, &[], &[], &[], &[]);
        assert_eq!(k_empty_a, k_empty_b);

        let moved_layer = super::ShadowLayer { view_projection: Mat4::from_translation(Vec3::X), ..active_layer };
        let k_active = super::shadow_layer_key(&active_layer, false, &[], &[], &[], &[]);
        let k_moved = super::shadow_layer_key(&moved_layer, false, &[], &[], &[], &[]);
        assert_ne!(k_active, k_moved);
        assert_ne!(k_empty_a, k_active);

        let alignment = super::DRAW_BYTES.next_multiple_of(256);
        let mat_a = Material {
            color: Vec4::new(1.0, 0.0, 0.0, 1.0),
            emissive: Vec3::new(0.1, 0.2, 0.3),
            ..Material::default()
        };
        let mat_b = Material {
            color: Vec4::new(0.0, 1.0, 0.0, 1.0),
            emissive: Vec3::new(0.9, 0.8, 0.7),
            roughness: 0.2,
            ..mat_a.clone()
        };

        let mut bytes_a = Vec::new();
        super::push_draw(&mut bytes_a, &mat_a, &Mat4::IDENTITY, false, alignment);
        let mut bytes_b = Vec::new();
        super::push_draw(&mut bytes_b, &mat_b, &Mat4::IDENTITY, false, alignment);
        let mut bytes_moved = Vec::new();
        super::push_draw(&mut bytes_moved, &mat_a, &Mat4::from_translation(Vec3::Y), false, alignment);

        let hash_one = |clipped: bool, custom: Option<(usize, u32)>, draw_bytes: &[u8], shader_bytes: &[u8]| {
            use std::hash::Hasher;
            let mut hasher = rustc_hash::FxHasher::default();
            super::hash_shadow_draw_uniforms(clipped, custom, 0, draw_bytes, shader_bytes, &mut hasher);
            hasher.finish()
        };
        let ka = hash_one(false, None, &bytes_a, &[]);
        let kb = hash_one(false, None, &bytes_b, &[]);
        let km = hash_one(false, None, &bytes_moved, &[]);
        assert_eq!(ka, kb, "non-shadow material fields must not invalidate shadow key");
        assert_ne!(ka, km, "model matrix change must invalidate shadow key");

        let mat_clip_1 = Material { clip_plane: Some(Vec4::new(0.0, 1.0, 0.0, 0.0)), ..mat_a.clone() };
        let mat_clip_2 = Material { clip_plane: Some(Vec4::new(0.0, 1.0, 0.0, 0.5)), ..mat_a.clone() };
        let mut bytes_c1 = Vec::new();
        super::push_draw(&mut bytes_c1, &mat_clip_1, &Mat4::IDENTITY, false, alignment);
        let mut bytes_c2 = Vec::new();
        super::push_draw(&mut bytes_c2, &mat_clip_2, &Mat4::IDENTITY, false, alignment);
        let kc1 = hash_one(true, None, &bytes_c1, &[]);
        let kc2 = hash_one(true, None, &bytes_c2, &[]);
        assert_ne!(kc1, kc2, "clip plane change must invalidate clipped shadow key");

        let shader_stride = super::SHADER_PARAMS_BYTES.next_multiple_of(256) as usize;
        let mut shader_a = vec![0u8; shader_stride * 2];
        shader_a[0] = 1;
        shader_a[shader_stride] = 10;
        let mut shader_b = shader_a.clone();
        shader_b[shader_stride] = 99;
        let mut shader_c = shader_a.clone();
        shader_c[0] = 2;
        let ks_a = hash_one(false, Some((0, 0)), &bytes_a, &shader_a);
        let ks_b = hash_one(false, Some((0, 0)), &bytes_a, &shader_b);
        let ks_c = hash_one(false, Some((0, 0)), &bytes_a, &shader_c);
        assert_eq!(ks_a, ks_b, "later custom draw shader params must not invalidate earlier shadow caster");
        assert_ne!(ks_a, ks_c, "own custom draw shader params must invalidate shadow caster");
    }

    fn read_f32_buffer(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &wgpu::Buffer, count: usize) -> Vec<f32> {
        let size = (count * 4) as u64;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("supermotion-3d test readback"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, size);
        let submission = queue.submit([encoder.finish()]);
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None });
        rx.recv().expect("map reply").expect("map ok");
        let data = slice.get_mapped_range().unwrap();
        let out = bytemuck::cast_slice(&data).to_vec();
        drop(data);
        staging.unmap();
        out
    }

    fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max)
    }

    #[test]
    fn compute_deform_skin_and_morph_match_cpu_reference() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let positions = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 1.0, 0.5),
        ];
        let normals = vec![Vec3::Z, Vec3::Z, Vec3::Z, Vec3::new(0.0, 0.6, 0.8)];
        let joints = vec![[0, 1, 0, 0], [0, 1, 2, 0], [1, 2, 0, 0], [0, 1, 2, 3]];
        let weights = vec![
            Vec4::new(0.75, 0.25, 0.0, 0.0),
            Vec4::new(0.5, 0.3, 0.2, 0.0),
            Vec4::new(0.4, 0.6, 0.0, 0.0),
            Vec4::new(0.25, 0.25, 0.25, 0.25),
        ];
        let palette = vec![
            Mat4::from_translation(Vec3::new(0.2, -0.1, 0.3)),
            Mat4::from_rotation_y(0.6) * Mat4::from_translation(Vec3::new(0.0, 0.4, 0.0)),
            Mat4::from_scale_rotation_translation(
                Vec3::new(1.1, 0.9, 1.0),
                glam::Quat::from_rotation_z(0.4),
                Vec3::new(-0.2, 0.1, 0.2),
            ),
            Mat4::from_rotation_x(-0.3),
        ];
        let morph_pos = vec![
            Vec3::new(0.1, 0.2, 0.0),
            Vec3::new(-0.1, 0.0, 0.2),
            Vec3::new(0.0, 0.3, -0.1),
            Vec3::new(0.2, -0.1, 0.1),
            Vec3::new(0.0, 0.1, 0.3),
            Vec3::new(0.2, 0.0, -0.2),
            Vec3::new(-0.1, 0.1, 0.0),
            Vec3::new(0.0, -0.2, 0.2),
        ];
        let morph_norm = vec![
            Vec3::new(0.1, 0.0, 0.0),
            Vec3::new(0.0, 0.2, 0.0),
            Vec3::new(-0.1, 0.1, 0.0),
            Vec3::new(0.0, -0.1, 0.1),
            Vec3::new(0.0, 0.1, -0.1),
            Vec3::new(0.2, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.2),
            Vec3::new(-0.1, 0.1, 0.0),
        ];
        let morph_weights = [0.6f32, 0.35f32];
        let mut initial = vec![0.0f32; positions.len() * super::VERTEX_FLOATS];
        for v in 0..positions.len() {
            let b = v * super::VERTEX_FLOATS;
            initial[b + 6] = 0.25;
            initial[b + 7] = 0.75;
            initial[b + 8] = 0.5;
            initial[b + 11] = 1.0;
        }
        let mut cpu = initial.clone();
        super::deform_skin_morph_cpu(
            &positions,
            &normals,
            Some((&joints, &weights, &palette)),
            &morph_pos,
            &morph_norm,
            &morph_weights,
            false,
            &mut cpu,
        );
        let (buf, used_gpu) = renderer
            .deform_skin_morph_or_cpu(
                &positions,
                &normals,
                Some((&joints, &weights, &palette)),
                &morph_pos,
                &morph_norm,
                &morph_weights,
                false,
                &initial,
            )
            .expect("deform");
        let gpu = read_f32_buffer(&device, &queue, &buf, cpu.len());
        let diff = max_abs_diff(&gpu, &cpu);
        assert!(diff < 1e-5, "skin+morph diff={diff} used_gpu={used_gpu}");
        for v in 0..positions.len() {
            let b = v * super::VERTEX_FLOATS;
            assert_eq!(gpu[b + 6], 0.25);
            assert_eq!(gpu[b + 7], 0.75);
            assert_eq!(gpu[b + 8], 0.5);
            assert_eq!(gpu[b + 11], 1.0);
        }
    }

    #[test]
    fn compute_deform_flat_normals_match_cpu_reference() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let positions = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        let normals = vec![Vec3::Z; 3];
        let morph_pos = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.5), Vec3::new(0.0, 0.0, 0.2)];
        let morph_weights = [1.0f32];
        let initial = vec![0.0f32; positions.len() * super::VERTEX_FLOATS];
        let mut cpu = initial.clone();
        super::deform_skin_morph_cpu(&positions, &normals, None, &morph_pos, &[], &morph_weights, true, &mut cpu);
        let (buf, used_gpu) = renderer
            .deform_skin_morph_or_cpu(&positions, &normals, None, &morph_pos, &[], &morph_weights, true, &initial)
            .expect("deform");
        let gpu = read_f32_buffer(&device, &queue, &buf, cpu.len());
        let diff = max_abs_diff(&gpu, &cpu);
        assert!(diff < 1e-5, "flat normals diff={diff} used_gpu={used_gpu}");
    }

    #[test]
    fn compute_gerstner_water_matches_cpu_reference_and_large_time() {
        let Some((device, queue)) = open_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let waves = vec![
            super::WaterWaveInput { x: 1.0, z: 0.0, number: 0.8, amplitude: 0.25, phase: 0.0 },
            super::WaterWaveInput { x: 0.7, z: 0.7141428, number: 1.6, amplitude: 0.12, phase: 1.3 },
            super::WaterWaveInput { x: -0.3, z: 0.9539392, number: 2.3, amplitude: 0.08, phase: 2.7 },
        ];
        for time in [1.25f32, 12_345.5f32] {
            let cpu =
                super::gerstner_water_cpu([10.0, 8.0], 12, &waves, 0.7, 0.2, 0.35, Vec3::new(0.1, 0.35, 0.55), time);
            let (buf, used_gpu) = renderer
                .gerstner_water_or_cpu([10.0, 8.0], 12, &waves, 0.7, 0.2, 0.35, Vec3::new(0.1, 0.35, 0.55), time)
                .expect("water");
            let gpu = read_f32_buffer(&device, &queue, &buf, cpu.len());
            let diff = max_abs_diff(&gpu, &cpu);
            let tol = if time > 100.0 { 2e-3 } else { 1e-4 };
            assert!(diff < tol, "water time={time} diff={diff} tol={tol} used_gpu={used_gpu}");
        }
    }

    #[test]
    fn pipeline_cache_disk_round_trip_rejects_corrupt_files_and_keys_adapters() {
        let dir = std::env::temp_dir().join(format!("supermotion-wgpu-cache-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("cache.bin");
        let payload = b"compiled-vulkan-pipeline-blob-1234";
        assert!(super::write_pipeline_cache_bytes(&path, payload));
        assert_eq!(super::load_pipeline_cache_bytes(&path).as_deref(), Some(payload.as_slice()));

        let mut corrupt = std::fs::read(&path).expect("read");
        let last = corrupt.len() - 1;
        corrupt[last] ^= 0xff;
        std::fs::write(&path, &corrupt).expect("write corrupt");
        assert!(super::load_pipeline_cache_bytes(&path).is_none());
        assert!(!path.exists());

        assert!(super::write_pipeline_cache_bytes(&path, payload));
        assert!(!super::write_pipeline_cache_bytes(&path, &vec![1; super::MAX_PIPELINE_CACHE_BYTES + 1]));
        assert!(!path.exists(), "a full cache file must not block every later save");
        let _ = std::fs::remove_dir_all(&dir);

        let base = wgpu::AdapterInfo {
            name: "RTX PRO 6000".into(),
            vendor: 0x10de,
            device: 0x2bb1,
            device_type: wgpu::DeviceType::DiscreteGpu,
            driver: "NVIDIA".into(),
            driver_info: "570.0".into(),
            backend: wgpu::Backend::Vulkan,
            device_pci_bus_id: String::new(),
            subgroup_min_size: 32,
            subgroup_max_size: 32,
            transient_saves_memory: Some(false),
            limit_bucket: None,
        };
        let mut diff_driver = base.clone();
        diff_driver.driver_info = "575.0".into();
        let mut diff_device = base.clone();
        diff_device.device = 0x2bb2;
        assert_ne!(super::pipeline_cache_filename(&base), super::pipeline_cache_filename(&diff_driver));
        assert_ne!(super::pipeline_cache_filename(&base), super::pipeline_cache_filename(&diff_device));
    }

    #[test]
    fn gpu_resident_path_trace_bloom_post_and_motion_blur_match_cpu_deterministically() {
        let Some(adapter) = adapter() else {
            return;
        };
        let (device, queue) = pollster::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor { required_limits: adapter.limits(), ..Default::default() }),
        )
        .expect("device");
        if super::path::device_refusal(device.adapter_info().backend, &device.limits()).is_some() {
            return;
        }
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");
        let mut scene = Scene {
            environment: crate::Environment::Studio,
            background: Some(Vec4::new(0.02, 0.03, 0.05, 1.0)),
            path: Some(crate::PathTrace { samples: 8, bounces: 3, seed: 5, denoise: false, caustics: false }),
            bloom: Some(crate::Bloom { threshold: 0.7, intensity: 0.35, radius: 0.03 }),
            post: Some(crate::PostFx { vignette: 0.25, contrast: 0.1, ..crate::PostFx::default() }),
            lights: vec![Light {
                kind: LightKind::Directional,
                position: Vec3::new(2.0, 4.0, 2.5),
                intensity: 2.5,
                ..Light::default()
            }],
            objects: vec![
                Object::Mesh {
                    mesh: Arc::new(primitive("box", &[6.0, 0.1, 6.0]).expect("floor")),
                    matrix: Mat4::from_translation(Vec3::new(0.0, -0.5, 0.0)),
                    material: Material { color: Vec4::new(0.8, 0.8, 0.8, 1.0), roughness: 0.8, ..Material::default() },
                },
                Object::Mesh {
                    mesh: Arc::new(primitive("sphere", &[0.65]).expect("sphere")),
                    matrix: Mat4::from_translation(Vec3::new(-0.3, 0.2, 0.0)),
                    material: Material {
                        color: Vec4::new(0.95, 0.4, 0.2, 1.0),
                        emissive: Vec3::new(1.5, 0.6, 0.2),
                        roughness: 0.25,
                        ..Material::default()
                    },
                },
            ],
            ..Scene::default()
        };
        scene.camera.position = Vec3::new(0.0, 1.5, 4.5);
        scene.camera.target = Vec3::new(0.0, 0.2, 0.0);

        let cpu = crate::render(&scene, 128, 96, 4).expect("cpu");
        let gpu_a = renderer.encode_and_submit(&scene, 128, 96).expect("gpu a").read(&device, &queue).expect("read a");
        let gpu_b = renderer.encode_and_submit(&scene, 128, 96).expect("gpu b").read(&device, &queue).expect("read b");
        assert_eq!(gpu_a.rgba, gpu_b.rgba, "GPU-resident path trace must be bit-identical across runs");
        let mse = cpu
            .rgba
            .iter()
            .zip(&gpu_a.rgba)
            .map(|(&a, &b)| {
                let d = f64::from(a) - f64::from(b);
                d * d
            })
            .sum::<f64>()
            / cpu.rgba.len() as f64;
        let psnr = if mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() };
        assert!(psnr >= 37.0, "GPU-resident path+bloom+post parity too low: {psnr:.2} dB");

        let mut moved = scene.clone();
        moved.camera.position.x += 0.4;
        let cpu_blur = crate::render_scenes(&[&scene, &moved], 128, 96, 4).expect("cpu blur");
        let gpu_blur_a = renderer
            .encode_and_submit_scenes(&[&scene, &moved], 128, 96)
            .expect("gpu blur a")
            .read(&device, &queue)
            .expect("read blur a");
        let gpu_blur_b = renderer
            .encode_and_submit_scenes(&[&scene, &moved], 128, 96)
            .expect("gpu blur b")
            .read(&device, &queue)
            .expect("read blur b");
        assert_eq!(gpu_blur_a.rgba, gpu_blur_b.rgba, "GPU-resident path motion blur must be deterministic");
        let blur_mse = cpu_blur
            .rgba
            .iter()
            .zip(&gpu_blur_a.rgba)
            .map(|(&a, &b)| {
                let d = f64::from(a) - f64::from(b);
                d * d
            })
            .sum::<f64>()
            / cpu_blur.rgba.len() as f64;
        let blur_psnr = if blur_mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / blur_mse).log10() };
        assert!(blur_psnr >= 37.0, "GPU-resident path motion blur parity too low: {blur_psnr:.2} dB");
    }

    #[test]
    fn directx_12_and_small_devices_leave_path_tracing_to_the_cpu() {
        let refusal = super::path::device_refusal;
        let roomy = wgpu::Limits::default();
        assert_eq!(refusal(wgpu::Backend::Dx12, &roomy), Some(super::PathFallbackReason::DirectX12));
        assert_eq!(refusal(wgpu::Backend::Vulkan, &roomy), None);
        assert_eq!(refusal(wgpu::Backend::Metal, &roomy), None);
        let small = wgpu::Limits { max_storage_buffers_per_shader_stage: 0, ..roomy };
        assert_eq!(refusal(wgpu::Backend::Vulkan, &small), Some(super::PathFallbackReason::DeviceUnsupported));
    }

    #[test]
    fn path_fallback_reason_explains_unsupported_features() {
        let mut scene = Scene::default();
        let mut settings = crate::PathTrace { samples: 4, bounces: 2, seed: 1, denoise: true, caustics: false };
        assert_eq!(super::explain_scene_gpu_path(&scene, settings), None);
        settings.denoise = false;
        settings.caustics = true;
        assert_eq!(super::explain_scene_gpu_path(&scene, settings), Some(super::PathFallbackReason::Caustics));
        settings.caustics = false;
        scene.background_environment = true;
        assert_eq!(super::explain_scene_gpu_path(&scene, settings), None);
        scene.light_probe_sh = Some([Vec3::ONE; 9]);
        scene.light_probe_intensity = 1.0;
        assert_eq!(super::explain_scene_gpu_path(&scene, settings), Some(super::PathFallbackReason::LightProbe));
        scene.light_probe_sh = None;
        scene.objects.push(Object::Points {
            positions: vec![Vec3::ZERO],
            tails: Vec::new(),
            colors: Vec::new(),
            sizes: Vec::new(),
            size: 1.0,
            color: Vec4::ONE,
            size_attenuation: true,
            blending: crate::Blending::Normal,
            texture: None,
            matrix: Mat4::IDENTITY,
            shader: None,
            attributes: Vec::new(),
            soft: 0.0,
        });
        assert_eq!(super::explain_scene_gpu_path(&scene, settings), Some(super::PathFallbackReason::UnsupportedObject));
        let mut material = Material::default();
        material.set_light_mask(!1);
        let mesh = Arc::new(primitive("box", &[1.0, 1.0, 1.0]).expect("a primitive"));
        scene.objects = vec![Object::Mesh { mesh, matrix: Mat4::IDENTITY, material }];
        assert_eq!(super::explain_scene_gpu_path(&scene, settings), Some(super::PathFallbackReason::MaskedLights));
    }

    #[test]
    fn the_shaders_and_the_frame_agree_on_the_uniform_layout() {
        let layout = |source: &str, name: &str| {
            let module = wgpu::naga::front::wgsl::parse_str(source).expect("the shader parses");
            let structure = module.types.iter().map(|(_, kind)| kind).find(|kind| kind.name.as_deref() == Some(name));
            let Some(wgpu::naga::TypeInner::Struct { members, span }) = structure.map(|kind| &kind.inner) else {
                panic!("no struct {name}")
            };
            let offsets: Vec<_> = members.iter().map(|member| (member.name.clone(), member.offset)).collect();
            (offsets, *span as usize)
        };
        let (scene, custom) = (include_str!("scene.wgsl"), super::custom_bindings_wgsl());
        let (frame, frame_span) = layout(scene, "Frame");
        let (custom_frame, _) = layout(&custom, "nsh_Frame");
        assert_eq!(frame_span, super::FRAME_BYTES);
        assert_eq!(custom_frame, frame[..custom_frame.len()]);
        assert_eq!(layout(scene, "Draw").1, super::DRAW_BYTES as usize);
        let guaranteed = wgpu::Limits::downlevel_defaults().max_uniform_buffer_binding_size;
        assert!(super::FRAME_BYTES as u64 <= guaranteed);
    }
}
