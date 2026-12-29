use std::ffi::OsStr;
use std::sync::{Mutex, PoisonError};

use bytemuck::{Pod, Zeroable};
use glam::{Vec3, Vec4};

use super::RADIANCE;
use crate::error::{Error, Result};
use crate::path::Lens;
use crate::path::bvh::Bvh;
use crate::refraction::attenuation_ratio;
use crate::scene::{AlphaMode, Environment, Light, LightKind, Material, PathTrace, Scene, rect_area_basis};
use crate::world::World;

const ENV_NONE: u32 = 0;
const ENV_STUDIO: u32 = 1;
const ENV_SUNSET: u32 = 2;
const ENV_NIGHT: u32 = 3;

const LIGHT_SUN: u32 = 0;
const LIGHT_POINT: u32 = 1;
const LIGHT_SPOT: u32 = 2;
const LIGHT_RECT: u32 = 3;

const ALPHA_OPAQUE: u32 = 0;
const ALPHA_MASK: u32 = 1;
const ALPHA_BLEND: u32 = 2;

const MAT_FLAG_DOUBLE_SIDED: u32 = 1;
const MAT_FLAG_UNLIT: u32 = 2;
const MAT_FLAG_HAS_CLIP: u32 = 4;
const MAT_FLAG_SOLID: u32 = 8;
const MAT_FLAG_OPAQUE_BLOCKER: u32 = 16;

const PARAM_FLAG_ORTHO: u32 = 1;
const PARAM_FLAG_HAS_BVH: u32 = 2;
const PARAM_FLAG_SHADOW_ANY_OPAQUE: u32 = 4;
const PARAM_FLAG_SHADOW_ANY_ALL: u32 = 8;

const WORKGROUP: u32 = 8;
const STORAGE_BUFFERS: u32 = 8;
// why: Windows TDR resets the GPU if a single compute submission runs past roughly 2 s.
const MAX_SAMPLES_PER_SUBMIT_TDR: u32 = 16;
const MAX_ROWS_PER_SUBMIT_TDR: u32 = 64;
const MAX_SAMPLES_PER_SUBMIT_VULKAN: u32 = 128;
const MAX_SAMPLES_PER_SUBMIT_OTHER: u32 = 64;

const RESOLVE_WGSL: &str = r#"
struct ResolveParams {
    width: u32,
    height: u32,
    scale: f32,
    pad: u32,
}

@group(0) @binding(0) var<uniform> resolve: ResolveParams;
@group(0) @binding(1) var<storage, read> accum: array<vec4<f32>>;

@vertex
fn vs_resolve(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_resolve(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let x = u32(pos.x);
    let y = u32(pos.y);
    let pixel = accum[y * resolve.width + x] * resolve.scale;
    return clamp(pixel, vec4<f32>(0.0), vec4<f32>(65504.0));
}
"#;

const RAY_QUERY_TRAVERSAL_WGSL: &str = r#"fn ray_tmin(near: f32) -> f32 {
    if (near > 0.0) {
        return bitcast<f32>(bitcast<u32>(near) + 1u);
    }
    return 1e-30;
}

fn bvh_closest(ray: Ray, near: f32, far: f32) -> Hit {
    if ((params.flags & PARAM_FLAG_HAS_BVH) == 0u) {
        return Hit(0u, 0.0, 0.0, 0.0, false);
    }
    let tmin = ray_tmin(near);
    if (tmin >= far) {
        return Hit(0u, 0.0, 0.0, 0.0, false);
    }
    var rq: ray_query;
    rayQueryInitialize(
        &rq,
        acc_struct,
        RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xFFu, tmin, far, ray.origin, ray.direction),
    );
    while (rayQueryProceed(&rq)) {}
    let hit = rayQueryGetCommittedIntersection(&rq);
    if (hit.kind == RAY_QUERY_INTERSECTION_TRIANGLE && hit.t > near && hit.t <= far) {
        return Hit(hit.primitive_index, hit.t, hit.barycentrics.x, hit.barycentrics.y, true);
    }
    return Hit(0u, 0.0, 0.0, 0.0, false);
}

fn bvh_any_hit(ray: Ray, near: f32, far: f32, check_opaque: bool) -> bool {
    if ((params.flags & PARAM_FLAG_HAS_BVH) == 0u) {
        return false;
    }
    let tmin = ray_tmin(near);
    if (tmin >= far) {
        return false;
    }
    var rq: ray_query;
    if (!check_opaque) {
        rayQueryInitialize(
            &rq,
            acc_struct,
            RayDesc(
                RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_TERMINATE_ON_FIRST_HIT,
                0xFFu,
                tmin,
                far,
                ray.origin,
                ray.direction,
            ),
        );
        while (rayQueryProceed(&rq)) {}
        let hit = rayQueryGetCommittedIntersection(&rq);
        return hit.kind == RAY_QUERY_INTERSECTION_TRIANGLE && hit.t > near && hit.t <= far;
    }
    rayQueryInitialize(
        &rq,
        acc_struct,
        RayDesc(RAY_FLAG_FORCE_NO_OPAQUE, 0xFFu, tmin, far, ray.origin, ray.direction),
    );
    while (rayQueryProceed(&rq)) {
        let cand = rayQueryGetCandidateIntersection(&rq);
        if (cand.kind == RAY_QUERY_INTERSECTION_TRIANGLE
            && cand.t > near
            && cand.t <= far
            && (materials[faces[cand.primitive_index].material].flags_alpha.x & MAT_FLAG_OPAQUE_BLOCKER) != 0u)
        {
            rayQueryTerminate(&rq);
            return true;
        }
    }
    return false;
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct GpuPathParams {
    pub width: u32,
    pub height: u32,
    pub row_offset: u32,
    pub row_count: u32,
    pub start_sample: u32,
    pub sample_count: u32,
    pub bounces: u32,
    pub seed: u32,
    pub light_count: u32,
    pub hemisphere_count: u32,
    pub env_kind: u32,
    pub has_background: u32,
    pub env_intensity: f32,
    pub env_cos: f32,
    pub env_sin: f32,
    pub flags: u32,
    pub eye: [f32; 4],
    pub forward: [f32; 4],
    pub right: [f32; 4],
    pub up: [f32; 4],
    pub spread_near_far: [f32; 4],
    pub focus_radius_aperture: [f32; 4],
    pub background: [f32; 4],
    pub ambient: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuResolveParams {
    width: u32,
    height: u32,
    scale: f32,
    pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuBvhNode {
    low: [f32; 3],
    first: u32,
    high: [f32; 3],
    count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuBvhTri {
    a: [f32; 3],
    tri_idx: u32,
    ab: [f32; 3],
    pad0: u32,
    ac: [f32; 3],
    pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuFace {
    v0: u32,
    v1: u32,
    v2: u32,
    material: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuVertex {
    position: [f32; 4],
    normal: [f32; 4],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuMaterial {
    color: [f32; 4],
    emissive: [f32; 4],
    specular_color: [f32; 4],
    attenuation_color: [f32; 4],
    sheen_color: [f32; 4],
    clip_plane: [f32; 4],
    pbr0: [f32; 4],
    pbr1: [f32; 4],
    coat_sheen: [f32; 4],
    flags_alpha: [u32; 4],
    alpha_cutoff: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuLight {
    position: [f32; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    radiance: [f32; 4],
    params: [f32; 4],
    cone_distance: [f32; 4],
    kind_shadow: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuHemisphere {
    up: [f32; 4],
    sky: [f32; 4],
    ground: [f32; 4],
}

fn submit_chunk(backend: wgpu::Backend) -> (u32, u32) {
    if cfg!(target_os = "windows") || backend == wgpu::Backend::Dx12 {
        (MAX_SAMPLES_PER_SUBMIT_TDR, MAX_ROWS_PER_SUBMIT_TDR)
    } else if backend == wgpu::Backend::Vulkan {
        (MAX_SAMPLES_PER_SUBMIT_VULKAN, u32::MAX)
    } else {
        (MAX_SAMPLES_PER_SUBMIT_OTHER, u32::MAX)
    }
}

fn ray_query_supported(device: &wgpu::Device) -> bool {
    if std::env::var_os("SUPERMOTION_RAY_QUERY").as_deref() == Some(OsStr::new("0")) {
        return false;
    }
    let limits = device.limits();
    device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
        && limits.max_acceleration_structures_per_shader_stage >= 1
        && limits.max_blas_geometry_count >= 1
        && limits.max_tlas_instance_count >= 1
        && limits.max_blas_primitive_count >= 1
}

fn ray_query_wgsl() -> String {
    let base = include_str!("path.wgsl");
    let bvh_bindings = "@group(0) @binding(1) var<storage, read> bvh_nodes: array<BvhNode>;\n@group(0) @binding(2) var<storage, read> bvh_tris: array<BvhTri>;";
    assert!(base.contains(bvh_bindings), "missing BVH bindings in path.wgsl");
    let mut source = base.replacen(bvh_bindings, "@group(0) @binding(1) var acc_struct: acceleration_structure;", 1);
    let start = source.find("fn ray_inverse(").expect("missing ray_inverse in path.wgsl");
    let end = source.find("fn empty_point(").expect("missing empty_point in path.wgsl");
    source.replace_range(start..end, &format!("{RAY_QUERY_TRAVERSAL_WGSL}\n"));
    source.insert_str(0, "enable wgpu_ray_query;\n");
    source
}

pub(crate) fn device_supports(device: &wgpu::Device) -> bool {
    let limits = device.limits();
    limits.max_storage_buffers_per_shader_stage >= STORAGE_BUFFERS
        && limits.max_compute_invocations_per_workgroup >= WORKGROUP * WORKGROUP
        && limits.max_compute_workgroup_size_x >= WORKGROUP
        && limits.max_compute_workgroup_size_y >= WORKGROUP
        && limits.max_storage_buffer_binding_size >= 16
}

pub(crate) fn frame_fits(device: &wgpu::Device, (width, height): (u32, u32)) -> bool {
    let Some(bytes) = u64::from(width).checked_mul(u64::from(height)).and_then(|n| n.checked_mul(16)) else {
        return false;
    };
    bytes <= device.limits().max_storage_buffer_binding_size
}

pub(crate) fn explain_unsupported(
    scene: &Scene,
    materials: &[Material],
    settings: PathTrace,
) -> Option<super::PathFallbackReason> {
    if settings.denoise {
        return Some(super::PathFallbackReason::Denoise);
    }
    if settings.caustics {
        return Some(super::PathFallbackReason::Caustics);
    }
    if scene.env_map.is_some() {
        return Some(super::PathFallbackReason::EnvMap);
    }
    if !scene.gobos.is_empty() {
        return Some(super::PathFallbackReason::Gobos);
    }
    if scene.background_environment {
        return Some(super::PathFallbackReason::BackgroundEnvironment);
    }
    if scene.light_probe_sh.is_some() && scene.light_probe_intensity != 0.0 {
        return Some(super::PathFallbackReason::LightProbe);
    }
    for material in materials {
        if material.texture.is_some()
            || material.normal_map.is_some()
            || material.roughness_map.is_some()
            || material.emissive_map.is_some()
            || material.ao_map.is_some()
            || material.surface_maps.is_some()
        {
            return Some(super::PathFallbackReason::MaterialTextures);
        }
    }
    None
}

pub(crate) fn can_trace(scene: &Scene, materials: &[Material], settings: PathTrace) -> bool {
    explain_unsupported(scene, materials, settings).is_none()
}

fn env_kind(env: Environment) -> u32 {
    match env {
        Environment::None => ENV_NONE,
        Environment::Studio => ENV_STUDIO,
        Environment::Sunset => ENV_SUNSET,
        Environment::Night => ENV_NIGHT,
    }
}

fn pack_material(material: &Material, opaque_blocker: bool) -> GpuMaterial {
    let mut flags = 0u32;
    if material.double_sided {
        flags |= MAT_FLAG_DOUBLE_SIDED;
    }
    if material.unlit {
        flags |= MAT_FLAG_UNLIT;
    }
    if material.clip_plane.is_some() {
        flags |= MAT_FLAG_HAS_CLIP;
    }
    if material.transmission > 0.0 && material.thickness > 0.0 {
        flags |= MAT_FLAG_SOLID;
    }
    if opaque_blocker {
        flags |= MAT_FLAG_OPAQUE_BLOCKER;
    }
    let (alpha_mode, alpha_cutoff) = match material.alpha_mode {
        AlphaMode::Opaque => (ALPHA_OPAQUE, 0.0),
        AlphaMode::Mask { cutoff } => (ALPHA_MASK, cutoff),
        AlphaMode::Auto | AlphaMode::Blend => (ALPHA_BLEND, 0.0),
    };
    let ratio = attenuation_ratio(material.attenuation_distance);
    GpuMaterial {
        color: material.color.to_array(),
        emissive: material.emissive.extend(material.emissive_from_color).to_array(),
        specular_color: material.specular_color.extend(0.0).to_array(),
        attenuation_color: material.attenuation_color.extend(ratio).to_array(),
        sheen_color: material.sheen_color.extend(0.0).to_array(),
        clip_plane: material.clip_plane.unwrap_or(Vec4::ZERO).to_array(),
        pbr0: [material.metalness, material.roughness, material.specular, material.ior],
        pbr1: [material.transmission, 0.0, 0.0, 0.0],
        coat_sheen: [material.clearcoat, material.clearcoat_roughness, material.sheen, material.sheen_roughness],
        flags_alpha: [flags, alpha_mode, 0, 0],
        alpha_cutoff: [alpha_cutoff, 0.0, 0.0, 0.0],
    }
}

fn classify_shadow_materials(world: &World, materials: &[Material]) -> (bool, bool, Vec<bool>) {
    let mut has_stochastic_alpha = false;
    let mut has_non_opaque_shadow = false;
    let mut opaque_blocker = vec![true; materials.len()];
    for part in &world.parts {
        let index = part.material as usize;
        let material = &materials[index];
        let may_fade = material.color.w != 1.0
            || material.texture.is_some()
            || world.corners[part.corners.clone()]
                .iter()
                .flatten()
                .any(|&corner| world.attributes[corner as usize].color.w != 1.0);
        let stochastic = matches!(material.alpha_mode, AlphaMode::Auto | AlphaMode::Blend) && may_fade;
        let non_opaque = material.transmission > 0.0
            || material.surface_maps.is_some()
            || matches!(material.alpha_mode, AlphaMode::Mask { .. })
            || stochastic
            || material.clip_plane.is_some();
        has_stochastic_alpha |= stochastic;
        has_non_opaque_shadow |= non_opaque;
        opaque_blocker[index] &= !non_opaque;
    }
    (has_stochastic_alpha, has_non_opaque_shadow, opaque_blocker)
}

fn pack_lights(lights: &[Light]) -> Result<(Vec<GpuLight>, Vec<GpuHemisphere>, Vec3)> {
    let mut gpu_lights = Vec::new();
    let mut hemispheres = Vec::new();
    let mut ambient = Vec3::ZERO;
    for light in lights {
        let radiance = light.color * light.intensity;
        let cast = u32::from(light.cast_shadow);
        match light.kind {
            LightKind::Ambient => ambient += radiance,
            LightKind::Hemisphere { ground_color } => {
                let up = (light.position - light.target).normalize_or(Vec3::Y);
                hemispheres.push(GpuHemisphere {
                    up: up.extend(0.0).to_array(),
                    sky: radiance.extend(0.0).to_array(),
                    ground: (ground_color * light.intensity).extend(0.0).to_array(),
                });
            }
            LightKind::Directional => {
                let to_light = (light.position - light.target).normalize_or(Vec3::Y);
                gpu_lights.push(GpuLight {
                    position: [0.0; 4],
                    forward: to_light.extend(0.0).to_array(),
                    right: [0.0; 4],
                    up: [0.0; 4],
                    radiance: radiance.extend(0.0).to_array(),
                    params: [0.0; 4],
                    cone_distance: [0.0; 4],
                    kind_shadow: [LIGHT_SUN, cast, 0, 0],
                });
            }
            LightKind::Point => {
                let (dist, has_dist) = light.distance.map_or((0.0, 0.0), |d| (d, 1.0));
                gpu_lights.push(GpuLight {
                    position: light.position.extend(0.0).to_array(),
                    forward: [0.0; 4],
                    right: [0.0; 4],
                    up: [0.0; 4],
                    radiance: radiance.extend(0.0).to_array(),
                    params: [0.0; 4],
                    cone_distance: [0.0, 0.0, dist, has_dist],
                    kind_shadow: [LIGHT_POINT, cast, 0, 0],
                });
            }
            LightKind::Spot { cone_degrees } => {
                let (cos_outer, cos_inner) = light.cone_cosines(cone_degrees);
                let axis = (light.target - light.position).normalize_or(Vec3::NEG_Y);
                let (dist, has_dist) = light.distance.map_or((0.0, 0.0), |d| (d, 1.0));
                gpu_lights.push(GpuLight {
                    position: light.position.extend(0.0).to_array(),
                    forward: axis.extend(0.0).to_array(),
                    right: [0.0; 4],
                    up: [0.0; 4],
                    radiance: radiance.extend(0.0).to_array(),
                    params: [0.0; 4],
                    cone_distance: [cos_outer, cos_inner, dist, has_dist],
                    kind_shadow: [LIGHT_SPOT, cast, 0, 0],
                });
            }
            LightKind::RectArea { .. } => {
                let (right, up, forward, half_width, half_height) = rect_area_basis(light)?;
                gpu_lights.push(GpuLight {
                    position: light.position.extend(0.0).to_array(),
                    forward: forward.extend(0.0).to_array(),
                    right: right.extend(0.0).to_array(),
                    up: up.extend(0.0).to_array(),
                    radiance: radiance.extend(0.0).to_array(),
                    params: [half_width, half_height, 0.0, 0.0],
                    cone_distance: [0.0; 4],
                    kind_shadow: [LIGHT_RECT, cast, 0, 0],
                });
            }
        }
    }
    Ok((gpu_lights, hemispheres, ambient))
}

struct PooledBuffer {
    buffer: wgpu::Buffer,
    cap: u64,
}

impl PooledBuffer {
    fn ensure(
        slot: &mut Option<Self>,
        device: &wgpu::Device,
        label: &str,
        needed: u64,
        usage: wgpu::BufferUsages,
        max_size: u64,
    ) -> Result<bool> {
        let min_bytes = needed.max(16);
        if min_bytes > max_size {
            return Err(Error::new(format!("Scene3D: path trace buffer {label} exceeds device limit ({min_bytes} B)")));
        }
        if slot.as_ref().is_some_and(|entry| entry.cap >= min_bytes) {
            return Ok(false);
        }
        let grown = min_bytes.checked_next_power_of_two().unwrap_or(min_bytes).min(max_size);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: grown,
            usage,
            mapped_at_creation: false,
        });
        *slot = Some(Self { buffer, cap: grown });
        Ok(true)
    }

    fn upload<T: Pod + Zeroable>(
        slot: &mut Option<Self>,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        items: &[T],
        usage: wgpu::BufferUsages,
        max_size: u64,
    ) -> Result<bool> {
        let bytes: &[u8] = bytemuck::cast_slice(items);
        let needed = (bytes.len() as u64).max(std::mem::size_of::<T>() as u64);
        let reallocated = Self::ensure(slot, device, label, needed, usage, max_size)?;
        if !bytes.is_empty() {
            queue.write_buffer(&slot.as_ref().expect("buffer allocated").buffer, 0, bytes);
        }
        Ok(reallocated)
    }
}

struct RtBlas {
    blas: wgpu::Blas,
    vertex_cap: u32,
    index_cap: u32,
}

struct RtPipeline {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

struct PathBufferPool {
    accum: Option<PooledBuffer>,
    readback: Option<PooledBuffer>,
    params_buf: wgpu::Buffer,
    resolve_buf: wgpu::Buffer,
    nodes_buf: Option<PooledBuffer>,
    tris_buf: Option<PooledBuffer>,
    faces_buf: Option<PooledBuffer>,
    verts_buf: Option<PooledBuffer>,
    mats_buf: Option<PooledBuffer>,
    lights_buf: Option<PooledBuffer>,
    hemi_buf: Option<PooledBuffer>,
    trace_group: Option<wgpu::BindGroup>,
    resolve_group: Option<wgpu::BindGroup>,
    rt_indices_buf: Option<PooledBuffer>,
    rt_blas: Option<RtBlas>,
    rt_tlas: Option<wgpu::Tlas>,
    rt_group: Option<wgpu::BindGroup>,
}

impl PathBufferPool {
    fn new(device: &wgpu::Device) -> Self {
        let params_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("supermotion-3d path params"),
            size: std::mem::size_of::<GpuPathParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let resolve_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("supermotion-3d path resolve params"),
            size: std::mem::size_of::<GpuResolveParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            accum: None,
            readback: None,
            params_buf,
            resolve_buf,
            nodes_buf: None,
            tris_buf: None,
            faces_buf: None,
            verts_buf: None,
            mats_buf: None,
            lights_buf: None,
            hemi_buf: None,
            trace_group: None,
            resolve_group: None,
            rt_indices_buf: None,
            rt_blas: None,
            rt_tlas: None,
            rt_group: None,
        }
    }
}

pub(crate) struct PathTraceInputs<'a> {
    pub(crate) world: &'a World,
    pub(crate) materials: &'a [Material],
    pub(crate) scene: &'a Scene,
    pub(crate) lens: &'a Lens,
    pub(crate) size: (u32, u32),
    pub(crate) settings: PathTrace,
}

pub(crate) struct GpuPathTracer {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    rt: Option<RtPipeline>,
    resolve_layout: wgpu::BindGroupLayout,
    resolve_replace: wgpu::RenderPipeline,
    resolve_add: wgpu::RenderPipeline,
    pool: Mutex<Option<PathBufferPool>>,
}

impl GpuPathTracer {
    pub(crate) fn has_ray_query(&self) -> bool {
        self.rt.is_some()
    }

    pub(crate) fn new(device: &wgpu::Device, cache: Option<&wgpu::PipelineCache>) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d path tracer"),
            source: wgpu::ShaderSource::Wgsl(include_str!("path.wgsl").into()),
        });
        let storage_entry = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let uniform_entry = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d path tracer"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::COMPUTE),
                storage_entry(1, true),
                storage_entry(2, true),
                storage_entry(3, true),
                storage_entry(4, true),
                storage_entry(5, true),
                storage_entry(6, true),
                storage_entry(7, true),
                storage_entry(8, false),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d path tracer"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("supermotion-3d path tracer"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("cs_trace"),
            compilation_options: Default::default(),
            cache,
        });

        let rt = ray_query_supported(device).then(|| {
            let rt_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("supermotion-3d path tracer rt"),
                source: wgpu::ShaderSource::Wgsl(ray_query_wgsl().into()),
            });
            let rt_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("supermotion-3d path tracer rt"),
                entries: &[
                    uniform_entry(0, wgpu::ShaderStages::COMPUTE),
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::AccelerationStructure { vertex_return: false },
                        count: None,
                    },
                    storage_entry(3, true),
                    storage_entry(4, true),
                    storage_entry(5, true),
                    storage_entry(6, true),
                    storage_entry(7, true),
                    storage_entry(8, false),
                ],
            });
            let rt_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("supermotion-3d path tracer rt"),
                bind_group_layouts: &[Some(&rt_layout)],
                immediate_size: 0,
            });
            let rt_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("supermotion-3d path tracer rt"),
                layout: Some(&rt_pipeline_layout),
                module: &rt_module,
                entry_point: Some("cs_trace"),
                compilation_options: Default::default(),
                cache,
            });
            RtPipeline { layout: rt_layout, pipeline: rt_pipeline }
        });

        let resolve_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d path resolve"),
            source: wgpu::ShaderSource::Wgsl(RESOLVE_WGSL.into()),
        });
        let resolve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d path resolve"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let resolve_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d path resolve"),
            bind_group_layouts: &[Some(&resolve_layout)],
            immediate_size: 0,
        });
        let make_resolve = |label, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&resolve_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &resolve_module,
                    entry_point: Some("vs_resolve"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &resolve_module,
                    entry_point: Some("fs_resolve"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: RADIANCE,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache,
            })
        };
        let add_blend = wgpu::BlendState {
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
        };
        let resolve_replace = make_resolve("supermotion-3d path resolve", None);
        let resolve_add = make_resolve("supermotion-3d path resolve add", Some(add_blend));

        Self { layout, pipeline, rt, resolve_layout, resolve_replace, resolve_add, pool: Mutex::new(None) }
    }

    fn trace_into_pool(
        &self,
        pool: &mut PathBufferPool,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mut final_encoder: Option<&mut wgpu::CommandEncoder>,
        inputs: &PathTraceInputs<'_>,
    ) -> Result<u64> {
        let PathTraceInputs { world, materials, scene, lens, size: (width, height), settings } = *inputs;
        let faces: Vec<GpuFace> = world
            .parts
            .iter()
            .flat_map(|part| {
                world.corners[part.corners.clone()].iter().map(|&[v0, v1, v2]| GpuFace {
                    v0,
                    v1,
                    v2,
                    material: part.material,
                })
            })
            .collect();
        let vertices: Vec<GpuVertex> = (0..world.positions.len() as u32)
            .map(|index| {
                let v = world.vertex(index);
                GpuVertex {
                    position: v.world.extend(0.0).to_array(),
                    normal: v.normal.extend(0.0).to_array(),
                    color: v.color.to_array(),
                }
            })
            .collect();
        let (has_stochastic_alpha, has_non_opaque_shadow, opaque_blocker) = classify_shadow_materials(world, materials);
        let gpu_materials: Vec<GpuMaterial> =
            materials.iter().enumerate().map(|(i, mat)| pack_material(mat, opaque_blocker[i])).collect();
        let (gpu_lights, hemispheres, ambient) = pack_lights(&scene.lights)?;

        let pixel_count = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| Error::new("Scene3D: path trace frame size overflow"))?;
        let accum_bytes = (pixel_count * std::mem::size_of::<[f32; 4]>()) as u64;
        let max_storage = device.limits().max_storage_buffer_binding_size;
        let max_buffer = device.limits().max_buffer_size;

        let use_rt = self.rt.is_some()
            && !faces.is_empty()
            && !vertices.is_empty()
            && faces.len() <= device.limits().max_blas_primitive_count as usize;

        let accum_changed = PooledBuffer::ensure(
            &mut pool.accum,
            device,
            "supermotion-3d path accum",
            accum_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            max_storage,
        )?;
        if accum_changed {
            pool.resolve_group = None;
        }

        let storage_rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let verts_usage = if self.rt.is_some() { storage_rw | wgpu::BufferUsages::BLAS_INPUT } else { storage_rw };
        let faces_changed = PooledBuffer::upload(
            &mut pool.faces_buf,
            device,
            queue,
            "supermotion-3d path faces",
            &faces,
            storage_rw,
            max_storage,
        )?;
        let verts_changed = PooledBuffer::upload(
            &mut pool.verts_buf,
            device,
            queue,
            "supermotion-3d path vertices",
            &vertices,
            verts_usage,
            max_storage,
        )?;
        let mats_changed = PooledBuffer::upload(
            &mut pool.mats_buf,
            device,
            queue,
            "supermotion-3d path materials",
            &gpu_materials,
            storage_rw,
            max_storage,
        )?;
        let lights_changed = PooledBuffer::upload(
            &mut pool.lights_buf,
            device,
            queue,
            "supermotion-3d path lights",
            &gpu_lights,
            storage_rw,
            max_storage,
        )?;
        let hemi_changed = PooledBuffer::upload(
            &mut pool.hemi_buf,
            device,
            queue,
            "supermotion-3d path hemispheres",
            &hemispheres,
            storage_rw,
            max_storage,
        )?;
        let common_changed =
            accum_changed || faces_changed || verts_changed || mats_changed || lights_changed || hemi_changed;

        let mut rt_build_needed = false;
        let mut rt_size_desc = None;
        let has_bvh;

        if use_rt {
            has_bvh = true;
            let rt_indices: Vec<u32> = faces.iter().flat_map(|face| [face.v0, face.v1, face.v2]).collect();
            let index_count = rt_indices.len() as u32;
            let vertex_count = vertices.len() as u32;
            PooledBuffer::upload(
                &mut pool.rt_indices_buf,
                device,
                queue,
                "supermotion-3d path rt indices",
                &rt_indices,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::BLAS_INPUT,
                max_buffer,
            )?;
            let needs_blas =
                pool.rt_blas.as_ref().is_none_or(|blas| blas.vertex_cap < vertex_count || blas.index_cap < index_count);
            if needs_blas {
                let vertex_cap = vertex_count.next_power_of_two().max(64);
                let index_cap = index_count.next_power_of_two().max(192);
                let cap_desc = wgpu::BlasTriangleGeometrySizeDescriptor {
                    vertex_format: wgpu::VertexFormat::Float32x3,
                    vertex_count: vertex_cap,
                    index_format: Some(wgpu::IndexFormat::Uint32),
                    index_count: Some(index_cap),
                    flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
                };
                let blas = device.create_blas(
                    &wgpu::CreateBlasDescriptor {
                        label: Some("supermotion-3d path blas"),
                        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                    },
                    wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors: vec![cap_desc] },
                );
                pool.rt_blas = Some(RtBlas { blas, vertex_cap, index_cap });
            }
            let tlas_created = pool.rt_tlas.is_none();
            let tlas = pool.rt_tlas.get_or_insert_with(|| {
                device.create_tlas(&wgpu::CreateTlasDescriptor {
                    label: Some("supermotion-3d path tlas"),
                    max_instances: 1,
                    flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                })
            });
            let blas = &pool.rt_blas.as_ref().expect("blas created").blas;
            let identity = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
            tlas[0] = Some(wgpu::TlasInstance::new(blas, identity, 0, 0xFF));
            rt_size_desc = Some(wgpu::BlasTriangleGeometrySizeDescriptor {
                vertex_format: wgpu::VertexFormat::Float32x3,
                vertex_count,
                index_format: Some(wgpu::IndexFormat::Uint32),
                index_count: Some(index_count),
                flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
            });
            rt_build_needed = true;
            if common_changed || tlas_created || pool.rt_group.is_none() {
                let rt = self.rt.as_ref().expect("rt pipeline");
                pool.rt_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("supermotion-3d path tracer rt"),
                    layout: &rt.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: pool.params_buf.as_entire_binding() },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: pool.rt_tlas.as_ref().expect("tlas").as_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: pool.faces_buf.as_ref().expect("faces").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: pool.verts_buf.as_ref().expect("verts").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: pool.mats_buf.as_ref().expect("mats").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: pool.lights_buf.as_ref().expect("lights").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: pool.hemi_buf.as_ref().expect("hemi").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 8,
                            resource: pool.accum.as_ref().expect("accum").buffer.as_entire_binding(),
                        },
                    ],
                }));
            }
        } else {
            let bvh = Bvh::new(
                faces
                    .iter()
                    .map(|face| {
                        [
                            world.positions[face.v0 as usize],
                            world.positions[face.v1 as usize],
                            world.positions[face.v2 as usize],
                        ]
                    })
                    .collect(),
            );
            has_bvh = !bvh.nodes().is_empty();
            let bvh_nodes: Vec<GpuBvhNode> = bvh
                .nodes()
                .iter()
                .map(|node| GpuBvhNode {
                    low: node.low.to_array(),
                    first: node.first,
                    high: node.high.to_array(),
                    count: node.count,
                })
                .collect();
            let bvh_tris: Vec<GpuBvhTri> = bvh
                .triangles()
                .iter()
                .map(|tri| GpuBvhTri {
                    a: tri.a.to_array(),
                    tri_idx: tri.id,
                    ab: tri.ab.to_array(),
                    pad0: 0,
                    ac: tri.ac.to_array(),
                    pad1: 0,
                })
                .collect();
            let nodes_changed = PooledBuffer::upload(
                &mut pool.nodes_buf,
                device,
                queue,
                "supermotion-3d path bvh nodes",
                &bvh_nodes,
                storage_rw,
                max_storage,
            )?;
            let tris_changed = PooledBuffer::upload(
                &mut pool.tris_buf,
                device,
                queue,
                "supermotion-3d path bvh tris",
                &bvh_tris,
                storage_rw,
                max_storage,
            )?;
            if common_changed || nodes_changed || tris_changed || pool.trace_group.is_none() {
                pool.trace_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("supermotion-3d path tracer"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: pool.params_buf.as_entire_binding() },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: pool.nodes_buf.as_ref().expect("nodes").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: pool.tris_buf.as_ref().expect("tris").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: pool.faces_buf.as_ref().expect("faces").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: pool.verts_buf.as_ref().expect("verts").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: pool.mats_buf.as_ref().expect("mats").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: pool.lights_buf.as_ref().expect("lights").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: pool.hemi_buf.as_ref().expect("hemi").buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 8,
                            resource: pool.accum.as_ref().expect("accum").buffer.as_entire_binding(),
                        },
                    ],
                }));
            }
        }

        let (has_bg, bg) = match scene.background {
            Some(color) => (1u32, (color.truncate() * color.w).extend(color.w).to_array()),
            None => (0u32, [0.0; 4]),
        };

        let mut flags = 0u32;
        if lens.ortho {
            flags |= PARAM_FLAG_ORTHO;
        }
        if has_bvh {
            flags |= PARAM_FLAG_HAS_BVH;
        }
        if !has_stochastic_alpha {
            if !has_non_opaque_shadow {
                flags |= PARAM_FLAG_SHADOW_ANY_ALL;
            } else {
                flags |= PARAM_FLAG_SHADOW_ANY_OPAQUE;
            }
        }

        let (max_samples, max_rows) = submit_chunk(device.adapter_info().backend);
        let pipeline = if use_rt { &self.rt.as_ref().expect("rt pipeline").pipeline } else { &self.pipeline };
        let group = if use_rt {
            pool.rt_group.as_ref().expect("rt bind group")
        } else {
            pool.trace_group.as_ref().expect("trace bind group")
        };

        let mut start_sample = 0u32;
        while start_sample < settings.samples {
            let sample_count = (settings.samples - start_sample).min(max_samples);
            let is_last_sample_batch = start_sample + sample_count >= settings.samples;
            let mut row_offset = 0u32;
            while row_offset < height {
                let row_count = (height - row_offset).min(max_rows);
                let is_last_chunk = is_last_sample_batch && row_offset + row_count >= height;
                let params = GpuPathParams {
                    width,
                    height,
                    row_offset,
                    row_count,
                    start_sample,
                    sample_count,
                    bounces: settings.bounces,
                    seed: settings.seed,
                    light_count: gpu_lights.len() as u32,
                    hemisphere_count: hemispheres.len() as u32,
                    env_kind: env_kind(scene.environment),
                    has_background: has_bg,
                    env_intensity: scene.env_intensity.max(0.0),
                    env_cos: scene.env_rotation.cos(),
                    env_sin: scene.env_rotation.sin(),
                    flags,
                    eye: lens.eye.extend(0.0).to_array(),
                    forward: lens.forward.extend(0.0).to_array(),
                    right: lens.right.extend(0.0).to_array(),
                    up: lens.up.extend(0.0).to_array(),
                    spread_near_far: [lens.spread.x, lens.spread.y, lens.near, lens.far],
                    focus_radius_aperture: [lens.focus, lens.radius, lens.aperture, 0.0],
                    background: bg,
                    ambient: ambient.extend(0.0).to_array(),
                };
                queue.write_buffer(&pool.params_buf, 0, bytemuck::bytes_of(&params));

                let mut temp_encoder = None;
                let encoder: &mut wgpu::CommandEncoder = if is_last_chunk && final_encoder.is_some() {
                    final_encoder.as_deref_mut().expect("final encoder")
                } else {
                    temp_encoder.insert(device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("supermotion-3d path tracer"),
                    }))
                };
                if rt_build_needed {
                    let size_desc = rt_size_desc.as_ref().expect("rt size desc");
                    let blas_entry = wgpu::BlasBuildEntry {
                        blas: &pool.rt_blas.as_ref().expect("blas").blas,
                        geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                            size: size_desc,
                            vertex_buffer: &pool.verts_buf.as_ref().expect("verts").buffer,
                            first_vertex: 0,
                            vertex_stride: std::mem::size_of::<GpuVertex>() as u64,
                            index_buffer: Some(&pool.rt_indices_buf.as_ref().expect("rt indices").buffer),
                            first_index: Some(0),
                            transform_buffer: None,
                            transform_buffer_offset: None,
                        }]),
                    };
                    let tlas = pool.rt_tlas.as_ref().expect("tlas");
                    encoder.build_acceleration_structures([&blas_entry], [tlas]);
                    rt_build_needed = false;
                }
                {
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("supermotion-3d path tracer"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, group, &[]);
                    pass.dispatch_workgroups(width.div_ceil(WORKGROUP), row_count.div_ceil(WORKGROUP), 1);
                }
                if let Some(encoder) = temp_encoder {
                    queue.submit([encoder.finish()]);
                }
                row_offset += row_count;
            }
            start_sample += sample_count;
        }
        Ok(accum_bytes)
    }

    pub(crate) fn render_to_radiance_texture(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &PathTraceInputs<'_>,
        target: &wgpu::TextureView,
        scale: f32,
        accumulate: bool,
    ) -> Result<()> {
        let (width, height) = inputs.size;
        let mut guard = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let pool = guard.get_or_insert_with(|| PathBufferPool::new(device));
        self.trace_into_pool(pool, device, queue, Some(encoder), inputs)?;
        let resolve_params = GpuResolveParams { width, height, scale, pad: 0 };
        queue.write_buffer(&pool.resolve_buf, 0, bytemuck::bytes_of(&resolve_params));
        let resolve_group = pool.resolve_group.get_or_insert_with(|| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("supermotion-3d path resolve"),
                layout: &self.resolve_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: pool.resolve_buf.as_entire_binding() },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: pool.accum.as_ref().expect("accum").buffer.as_entire_binding(),
                    },
                ],
            })
        });
        let load = if accumulate {
            wgpu::LoadOp::Load
        } else {
            // SAFETY: fullscreen triangle writes every pixel with blend disabled.
            wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() })
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("supermotion-3d path resolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(if accumulate { &self.resolve_add } else { &self.resolve_replace });
        pass.set_bind_group(0, &*resolve_group, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }

    pub(crate) fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        inputs: &PathTraceInputs<'_>,
    ) -> Result<Vec<[f32; 4]>> {
        let mut guard = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let pool = guard.get_or_insert_with(|| PathBufferPool::new(device));
        let accum_bytes = self.trace_into_pool(pool, device, queue, None, inputs)?;
        let max_buffer = device.limits().max_buffer_size;
        PooledBuffer::ensure(
            &mut pool.readback,
            device,
            "supermotion-3d path readback",
            accum_bytes,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            max_buffer,
        )?;
        let accum = &pool.accum.as_ref().expect("accum").buffer;
        let readback = &pool.readback.as_ref().expect("readback").buffer;
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("supermotion-3d path copy") });
        encoder.copy_buffer_to_buffer(accum, 0, readback, 0, accum_bytes);
        let submission = queue.submit([encoder.finish()]);
        let slice = readback.slice(..accum_bytes);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |status| {
            let _ = sender.send(status);
        });
        let read_result = (|| -> Result<Vec<[f32; 4]>> {
            device
                .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
                .map_err(|error| Error::new(format!("Scene3D: path trace readback poll failed: {error}")))?;
            receiver
                .recv()
                .map_err(|_| Error::new("Scene3D: path trace readback channel closed"))?
                .map_err(|error| Error::new(format!("Scene3D: path trace readback failed: {error}")))?;
            let data = slice
                .get_mapped_range()
                .map_err(|error| Error::new(format!("Scene3D: path trace readback map failed: {error}")))?;
            let raw: &[[f32; 4]] = bytemuck::cast_slice(&data);
            let weight = 1.0 / inputs.settings.samples as f32;
            let out = raw.iter().map(|pixel| pixel.map(|channel| channel * weight)).collect();
            drop(data);
            readback.unmap();
            Ok(out)
        })();
        if read_result.is_err() {
            pool.readback = None;
        }
        read_result
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::Mat4;

    use super::*;
    use crate::path::Random;
    use crate::scene::{Object, ToneMapping};
    use crate::{primitive, render as render_cpu};

    fn u64_add_limbs(a: [u32; 2], b: [u32; 2]) -> [u32; 2] {
        let lo = a[0].wrapping_add(b[0]);
        let carry = u32::from(lo < a[0]);
        [lo, a[1].wrapping_add(b[1]).wrapping_add(carry)]
    }

    fn u64_xor_limbs(a: [u32; 2], b: [u32; 2]) -> [u32; 2] {
        [a[0] ^ b[0], a[1] ^ b[1]]
    }

    fn u64_shr_limbs(a: [u32; 2], shift: u32) -> [u32; 2] {
        if shift == 0 {
            return a;
        }
        if shift >= 32 {
            return [a[1] >> (shift - 32), 0];
        }
        [(a[0] >> shift) | (a[1] << (32 - shift)), a[1] >> shift]
    }

    fn mul32_wide_limbs(a: u32, b: u32) -> [u32; 2] {
        let a0 = a & 0xffff;
        let a1 = a >> 16;
        let b0 = b & 0xffff;
        let b1 = b >> 16;
        let p00 = a0.wrapping_mul(b0);
        let p01 = a0.wrapping_mul(b1);
        let p10 = a1.wrapping_mul(b0);
        let p11 = a1.wrapping_mul(b1);
        let mid = (p00 >> 16).wrapping_add(p01 & 0xffff).wrapping_add(p10 & 0xffff);
        let lo = (p00 & 0xffff) | (mid << 16);
        let hi = p11.wrapping_add(p01 >> 16).wrapping_add(p10 >> 16).wrapping_add(mid >> 16);
        [lo, hi]
    }

    fn u64_mul_limbs(a: [u32; 2], b: [u32; 2]) -> [u32; 2] {
        let p = mul32_wide_limbs(a[0], b[0]);
        let hi = p[1].wrapping_add(a[0].wrapping_mul(b[1])).wrapping_add(a[1].wrapping_mul(b[0]));
        [p[0], hi]
    }

    fn wgsl_mix(value: [u32; 2]) -> [u32; 2] {
        let m1 = [0x1CE4_E5B9, 0xBF58_476D];
        let m2 = [0x1331_11EB, 0x94D0_49BB];
        let v = u64_mul_limbs(u64_xor_limbs(value, u64_shr_limbs(value, 30)), m1);
        let v = u64_mul_limbs(u64_xor_limbs(v, u64_shr_limbs(v, 27)), m2);
        u64_xor_limbs(v, u64_shr_limbs(v, 31))
    }

    fn wgsl_rng_new(seed: u32, pixel: u32, sample: u32) -> [u32; 2] {
        let s = wgsl_mix([seed, 0]);
        wgsl_mix(u64_xor_limbs(s, [sample, pixel]))
    }

    fn wgsl_rng_next(state: &mut [u32; 2]) -> f32 {
        *state = u64_add_limbs(*state, [0x7F4A_7C15, 0x9E37_79B9]);
        let mixed = wgsl_mix(*state);
        (mixed[1] >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    #[test]
    fn wgsl_u32_pair_rng_matches_cpu_u64_rng() {
        for seed in [0u32, 7, 42, u32::MAX] {
            for pixel in [0u32, 13, 1920 * 540 + 960] {
                for sample in [0u32, 1, 63] {
                    let mut cpu = Random::new(seed, pixel, sample);
                    let mut gpu = wgsl_rng_new(seed, pixel, sample);
                    for step in 0..32 {
                        assert_eq!(
                            wgsl_rng_next(&mut gpu).to_bits(),
                            cpu.next().to_bits(),
                            "seed={seed} pixel={pixel} sample={sample} step={step}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn gpu_path_struct_sizes_match_wgsl_layout() {
        assert_eq!(std::mem::size_of::<GpuPathParams>(), 192);
        assert_eq!(std::mem::size_of::<GpuResolveParams>(), 16);
        assert_eq!(std::mem::size_of::<GpuBvhNode>(), 32);
        assert_eq!(std::mem::size_of::<GpuBvhTri>(), 48);
        assert_eq!(std::mem::size_of::<GpuFace>(), 16);
        assert_eq!(std::mem::size_of::<GpuVertex>(), 48);
        assert_eq!(std::mem::size_of::<GpuMaterial>(), 176);
        assert_eq!(std::mem::size_of::<GpuLight>(), 128);
        assert_eq!(std::mem::size_of::<GpuHemisphere>(), 48);
    }

    #[test]
    fn can_trace_rejects_unsupported_features() {
        let scene = Scene::default();
        let plain = [Material::default()];
        let base = PathTrace::default();
        assert!(can_trace(&scene, &plain, base));
        assert!(!can_trace(&scene, &plain, PathTrace { denoise: true, ..base }));
        assert!(!can_trace(&scene, &plain, PathTrace { caustics: true, ..base }));
        let bg_env = Scene { background_environment: true, ..Scene::default() };
        assert!(!can_trace(&bg_env, &plain, base));
        let probed = Scene { light_probe_sh: Some([Vec3::ONE; 9]), light_probe_intensity: 1.0, ..Scene::default() };
        assert!(!can_trace(&probed, &plain, base));
    }

    #[test]
    fn path_and_ray_query_shaders_validate_in_naga() {
        for (label, source, caps) in [
            ("path.wgsl", include_str!("path.wgsl").to_owned(), wgpu::naga::valid::Capabilities::empty()),
            ("resolve.wgsl", RESOLVE_WGSL.to_owned(), wgpu::naga::valid::Capabilities::empty()),
            ("path_rt.wgsl", ray_query_wgsl(), wgpu::naga::valid::Capabilities::RAY_QUERY),
        ] {
            let module = wgpu::naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{label}: {e}"));
            let mut validator = wgpu::naga::valid::Validator::new(wgpu::naga::valid::ValidationFlags::all(), caps);
            validator.validate(&module).unwrap_or_else(|e| panic!("{label} validate: {e}"));
        }
    }

    #[test]
    fn submit_chunk_throttles_dx12_and_unthrottles_non_windows_backends() {
        assert_eq!(submit_chunk(wgpu::Backend::Dx12), (MAX_SAMPLES_PER_SUBMIT_TDR, MAX_ROWS_PER_SUBMIT_TDR));
        if !cfg!(target_os = "windows") {
            assert_eq!(submit_chunk(wgpu::Backend::Vulkan), (MAX_SAMPLES_PER_SUBMIT_VULKAN, u32::MAX));
            assert_eq!(submit_chunk(wgpu::Backend::Metal), (MAX_SAMPLES_PER_SUBMIT_OTHER, u32::MAX));
        }
    }

    fn test_adapter() -> Option<wgpu::Adapter> {
        let instance = crate::gpu::create_instance_with(wgpu::Backends::PRIMARY);
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()
    }

    fn mixed_shadow_scene(stochastic: bool, include_glass: bool, empty: bool) -> Scene {
        let mut scene = Scene {
            environment: Environment::Studio,
            tone_mapping: ToneMapping::Aces,
            background: Some(Vec4::new(0.03, 0.04, 0.06, 1.0)),
            path: Some(PathTrace { samples: 8, bounces: 3, seed: 11, denoise: false, caustics: false }),
            lights: vec![
                Light {
                    kind: LightKind::Directional,
                    position: Vec3::new(2.5, 4.0, 2.0),
                    intensity: 2.4,
                    ..Light::default()
                },
                Light {
                    kind: LightKind::Point,
                    position: Vec3::new(-1.8, 1.6, 1.5),
                    intensity: 4.0,
                    color: Vec3::new(1.0, 0.7, 0.4),
                    ..Light::default()
                },
            ],
            ..Scene::default()
        };
        scene.camera.position = Vec3::new(0.0, 1.8, 4.5);
        scene.camera.target = Vec3::new(0.0, 0.2, 0.0);
        if empty {
            return scene;
        }
        let floor_mat = Material { color: Vec4::new(0.8, 0.8, 0.82, 1.0), roughness: 0.85, ..Material::default() };
        let blocker_mat = Material { color: Vec4::new(0.9, 0.2, 0.15, 1.0), roughness: 0.35, ..Material::default() };
        scene.objects.push(Object::Mesh {
            mesh: Arc::new(primitive("box", &[6.0, 0.1, 6.0]).expect("floor")),
            matrix: Mat4::from_translation(Vec3::new(0.0, -0.5, 0.0)),
            material: floor_mat,
        });
        scene.objects.push(Object::Mesh {
            mesh: Arc::new(primitive("sphere", &[0.65]).expect("sphere")),
            matrix: Mat4::from_translation(Vec3::new(-0.6, 0.2, 0.0)),
            material: blocker_mat,
        });
        if include_glass {
            let glass = Material {
                color: Vec4::new(0.85, 0.95, 1.0, 1.0),
                roughness: 0.05,
                transmission: 1.0,
                thickness: 0.8,
                ..Material::default()
            };
            scene.objects.push(Object::Mesh {
                mesh: Arc::new(primitive("sphere", &[0.45]).expect("glass")),
                matrix: Mat4::from_translation(Vec3::new(0.7, 0.1, 0.4)),
                material: glass,
            });
        }
        if stochastic {
            let veil = Material {
                color: Vec4::new(0.3, 0.7, 1.0, 0.5),
                alpha_mode: AlphaMode::Blend,
                roughness: 0.2,
                ..Material::default()
            };
            scene.objects.push(Object::Mesh {
                mesh: Arc::new(primitive("plane", &[1.4, 1.4]).expect("veil")),
                matrix: Mat4::from_translation(Vec3::new(0.0, 0.5, 1.4)),
                material: veil,
            });
        }
        scene
    }

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let mse = a
            .iter()
            .zip(b)
            .map(|(&x, &y)| {
                let d = f64::from(x) - f64::from(y);
                d * d
            })
            .sum::<f64>()
            / a.len() as f64;
        if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() }
    }

    fn run_parity_suite(device: &wgpu::Device, queue: &wgpu::Queue, label: &str) {
        if !device_supports(device) {
            return;
        }
        let tracer = GpuPathTracer::new(device, None);
        let mut masked_and_rect = mixed_shadow_scene(false, true, false);
        let mut mask_mat = Material {
            color: Vec4::new(0.2, 0.8, 0.3, 0.25),
            alpha_mode: AlphaMode::Mask { cutoff: 0.5 },
            roughness: 0.5,
            ..Material::default()
        };
        mask_mat.double_sided = true;
        masked_and_rect.objects.push(Object::Mesh {
            mesh: Arc::new(primitive("plane", &[1.0, 1.0]).expect("mask")),
            matrix: Mat4::from_translation(Vec3::new(0.0, 0.4, 1.2)),
            material: mask_mat,
        });
        let rect = Light {
            kind: LightKind::RectArea { width: 1.5, height: 1.0 },
            position: Vec3::new(0.0, 3.0, 2.0),
            intensity: 2.0,
            ..Light::default()
        };
        masked_and_rect.lights.push(rect);

        let cases = [
            ("opaque_only", mixed_shadow_scene(false, false, false), (96, 72), 50.0),
            ("opaque_plus_glass", mixed_shadow_scene(false, true, false), (80, 60), 48.0),
            ("masked_and_rect", masked_and_rect, (80, 60), 48.0),
            ("stochastic_alpha", mixed_shadow_scene(true, true, false), (96, 72), 48.0),
            ("empty_after_non_empty", mixed_shadow_scene(false, false, true), (64, 48), 55.0),
            ("grow_after_empty", mixed_shadow_scene(false, false, false), (128, 96), 50.0),
        ];
        for (name, scene, size, min_db) in cases {
            let cpu = render_cpu(&scene, size.0, size.1, 4).expect("cpu render");
            let render_once = || {
                crate::render::render_path_with(
                    &scene,
                    size,
                    4,
                    &mut |world, materials, scene, lens, size, settings| {
                        assert!(can_trace(scene, materials, settings));
                        let inputs = PathTraceInputs { world, materials, scene, lens, size, settings };
                        tracer.render(device, queue, &inputs).map(Some)
                    },
                )
                .expect("gpu path render")
            };
            let gpu = render_once();
            let repeat = render_once();
            assert_eq!(gpu.rgba, repeat.rgba, "{label}/{name}: GPU path trace must be deterministic");
            let db = psnr(&cpu.rgba, &gpu.rgba);
            assert!(db >= min_db, "{label}/{name}: GPU/CPU path parity too low ({db:.2} dB < {min_db:.1} dB)");
        }
    }

    #[test]
    fn gpu_software_bvh_matches_cpu_across_shadow_modes_and_pool_reuse() {
        let Some(adapter) = test_adapter() else {
            return;
        };
        let (device, queue) = pollster::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor { required_limits: adapter.limits(), ..Default::default() }),
        )
        .expect("device");
        run_parity_suite(&device, &queue, "sw-bvh");
    }

    #[test]
    fn gpu_hardware_ray_query_matches_cpu_when_supported() {
        let Some(adapter) = test_adapter() else {
            return;
        };
        if !adapter.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
            return;
        }
        // SAFETY: opting into experimental ray query strictly for hardware RT-core test coverage.
        let experimental_features = unsafe { wgpu::ExperimentalFeatures::enabled() };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: wgpu::Features::EXPERIMENTAL_RAY_QUERY,
            required_limits: adapter.limits(),
            experimental_features,
            ..Default::default()
        }))
        .expect("rt device");
        assert!(ray_query_supported(&device));
        run_parity_suite(&device, &queue, "hw-rt");
    }
}
