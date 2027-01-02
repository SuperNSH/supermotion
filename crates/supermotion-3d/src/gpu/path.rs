use std::collections::HashMap;
use std::ffi::OsStr;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use bytemuck::{Pod, Zeroable};
use glam::{Vec3, Vec4};

use super::{RADIANCE, SubmitQueue};
use crate::env_map::EnvMap;
use crate::error::{Error, Result};
use crate::path::Lens;
use crate::path::bvh::Bvh;
use crate::refraction::attenuation_ratio;
use crate::scene::{
    AlphaMode, Environment, Fog, Light, LightKind, Material, PathTrace, Scene, Texture, TextureFilter, TextureWrap,
    rect_area_basis,
};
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

const WRAP_REPEAT: u32 = 0;
const WRAP_CLAMP: u32 = 1;
const WRAP_MIRROR: u32 = 2;

const MAT_FLAG_DOUBLE_SIDED: u32 = 1;
const MAT_FLAG_UNLIT: u32 = 2;
const MAT_FLAG_HAS_CLIP: u32 = 4;
const MAT_FLAG_SOLID: u32 = 8;
const MAT_FLAG_OPAQUE_BLOCKER: u32 = 16;

const PARAM_FLAG_ORTHO: u32 = 1;
const PARAM_FLAG_HAS_BVH: u32 = 2;
const PARAM_FLAG_SHADOW_ANY_OPAQUE: u32 = 4;
const PARAM_FLAG_SHADOW_ANY_ALL: u32 = 8;
const PARAM_FLAG_DENOISE: u32 = 16;

const WORKGROUP: u32 = 8;
const STORAGE_BUFFERS: u32 = 8;
const MAX_ATLAS_DIM: u32 = 8192;
const GPU_BVH_STACK_CAP: usize = 32;
const GPU_BVH_STACK_CAP_DEEP: usize = 128;
// why: Rgba32Float requires FLOAT32_FILTERABLE for hardware samplers, whereas Rgba16Float is filterable on all WebGPU backends.
const PATH_TEX_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
// why: Windows TDR resets the GPU if a single compute submission runs past roughly 2 s.
const MAX_SAMPLES_PER_SUBMIT_TDR: u32 = 16;
const MAX_ROWS_PER_SUBMIT_TDR: u32 = 64;
const MAX_SAMPLES_PER_SUBMIT_VULKAN: u32 = 256;
const MAX_SAMPLES_PER_SUBMIT_VULKAN_DISCRETE: u32 = 512;
const MAX_SAMPLES_PER_SUBMIT_VULKAN_RT: u32 = 1024;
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

const DENOISE_WGSL: &str = r#"
struct DenoiseParams {
    width: u32,
    height: u32,
    samples: u32,
    reach: u32,
}

@group(0) @binding(0) var<uniform> dparams: DenoiseParams;
@group(0) @binding(1) var<storage, read_write> accum: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> buf_a: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> buf_b: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> guide_buf: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> meta_buf: array<vec4<f32>>;

fn d_luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn d_safe_norm(v: vec3<f32>) -> vec3<f32> {
    let l2 = dot(v, v);
    if (l2 > 1e-24 && l2 < 1e24) {
        return v * inverseSqrt(l2);
    }
    return vec3<f32>(0.0, 0.0, 1.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_denoise_setup(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= dparams.width || gid.y >= dparams.height) {
        return;
    }
    let count = dparams.width * dparams.height;
    let idx = gid.y * dparams.width + gid.x;
    let sum = accum[idx];
    let g0 = accum[count + idx];
    let g1 = accum[2u * count + idx];
    let guide_count = accum[3u * count + idx].x;
    if (sum.w <= 0.0 || guide_count <= 0.0 || g0.w <= 0.0 || dot(g1.xyz, g1.xyz) <= 1e-12) {
        buf_a[idx] = vec4<f32>(0.0);
        guide_buf[idx] = vec4<f32>(0.0);
        meta_buf[idx] = vec4<f32>(0.0);
        return;
    }
    let albedo = max(g0.xyz / guide_count, vec3<f32>(0.02));
    let depth = g0.w / guide_count;
    let normal = d_safe_norm(g1.xyz);
    let lum_mean = d_luminance(sum.xyz) / sum.w;
    let luma_var = select(
        max(g1.w / sum.w - lum_mean * lum_mean, 0.0) / max(sum.w - 1.0, 1.0),
        lum_mean * lum_mean,
        sum.w < 2.0,
    );
    let shade = max(d_luminance(albedo), 1e-4);
    let demod = sum.xyz / (albedo * sum.w);
    buf_a[idx] = vec4<f32>(demod, luma_var / (shade * shade));
    guide_buf[idx] = vec4<f32>(normal, depth);
    meta_buf[idx] = vec4<f32>(albedo, 0.0);
}

fn depth_step(x: i32, y: i32, center_d: f32) -> f32 {
    if (x < 0 || y < 0 || u32(x) >= dparams.width || u32(y) >= dparams.height) {
        return -1.0;
    }
    let other_d = guide_buf[u32(y) * dparams.width + u32(x)].w;
    if (other_d <= 0.0) {
        return -1.0;
    }
    return abs(other_d - center_d);
}

fn min_valid(a: f32, b: f32) -> f32 {
    if (a >= 0.0 && b >= 0.0) {
        return min(a, b);
    }
    if (a >= 0.0) {
        return a;
    }
    if (b >= 0.0) {
        return b;
    }
    return 0.0;
}

@compute @workgroup_size(8, 8, 1)
fn cs_denoise_slope(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= dparams.width || gid.y >= dparams.height) {
        return;
    }
    let idx = gid.y * dparams.width + gid.x;
    let g = guide_buf[idx];
    if (g.w <= 0.0) {
        return;
    }
    let ix = i32(gid.x);
    let iy = i32(gid.y);
    let sx = min_valid(depth_step(ix - 1, iy, g.w), depth_step(ix + 1, iy, g.w));
    let sy = min_valid(depth_step(ix, iy - 1, g.w), depth_step(ix, iy + 1, g.w));
    var m = meta_buf[idx];
    m.w = max(sx, sy);
    meta_buf[idx] = m;
}

fn atrous_kernel(d: u32) -> f32 {
    if (d == 0u) {
        return 3.0 / 8.0;
    }
    if (d == 1u) {
        return 1.0 / 4.0;
    }
    return 1.0 / 16.0;
}

@compute @workgroup_size(8, 8, 1)
fn cs_denoise_atrous(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= dparams.width || gid.y >= dparams.height) {
        return;
    }
    let w = i32(dparams.width);
    let h = i32(dparams.height);
    let ix = i32(gid.x);
    let iy = i32(gid.y);
    let idx = gid.y * dparams.width + gid.x;
    let center = buf_a[idx];
    let surf = guide_buf[idx];
    if (surf.w <= 0.0) {
        buf_b[idx] = center;
        return;
    }
    let slope = meta_buf[idx].w;
    var noise = 0.0;
    var around = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        let ny = iy + dy;
        if (ny < 0 || ny >= h) {
            continue;
        }
        let wy = f32(2 - abs(dy));
        for (var dx = -1; dx <= 1; dx++) {
            let nx = ix + dx;
            if (nx < 0 || nx >= w) {
                continue;
            }
            let wt = f32(2 - abs(dx)) * wy;
            noise += buf_a[u32(ny) * dparams.width + u32(nx)].w * wt;
            around += wt;
        }
    }
    let tolerance = 4.0 * sqrt(max(noise / max(around, 1.0), 0.0)) + 1e-4;
    let center_luma = d_luminance(center.xyz);
    let reach = i32(dparams.reach);
    var sum_light = vec3<f32>(0.0);
    var sum_var = 0.0;
    var sum_w = 0.0;
    for (var dy = -2; dy <= 2; dy++) {
        let ny = iy + dy * reach;
        if (ny < 0 || ny >= h) {
            continue;
        }
        let ky = atrous_kernel(u32(abs(dy)));
        for (var dx = -2; dx <= 2; dx++) {
            let nx = ix + dx * reach;
            if (nx < 0 || nx >= w) {
                continue;
            }
            let near_idx = u32(ny) * dparams.width + u32(nx);
            let other = guide_buf[near_idx];
            if (other.w <= 0.0) {
                continue;
            }
            let ndot = max(dot(surf.xyz, other.xyz), 0.0);
            let nearness = ky * atrous_kernel(u32(abs(dx))) * pow(ndot, 64.0);
            if (nearness < 1e-7) {
                continue;
            }
            let dist = sqrt(f32(dx * dx + dy * dy)) * f32(reach);
            let step_d = abs(other.w - surf.w) / (slope * dist + 0.005 * surf.w + 1e-6);
            let val = buf_a[near_idx];
            let other_cov = clamp(accum[near_idx].w / f32(dparams.samples), 0.0, 1.0);
            let shade = abs(d_luminance(val.xyz) - center_luma) / tolerance;
            let weight = nearness * exp(-step_d - shade) * other_cov;
            sum_light += val.xyz * weight;
            sum_var += val.w * weight * weight;
            sum_w += weight;
        }
    }
    if (sum_w > 0.0) {
        buf_b[idx] = vec4<f32>(sum_light / sum_w, sum_var / (sum_w * sum_w));
    } else {
        buf_b[idx] = center;
    }
}

@compute @workgroup_size(8, 8, 1)
fn cs_denoise_remodulate(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= dparams.width || gid.y >= dparams.height) {
        return;
    }
    let idx = gid.y * dparams.width + gid.x;
    let g = guide_buf[idx];
    if (g.w <= 0.0) {
        return;
    }
    let filtered = buf_b[idx].xyz;
    let albedo = meta_buf[idx].xyz;
    let sum = accum[idx];
    accum[idx] = vec4<f32>(filtered * albedo * sum.w, sum.w);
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
    pub env_meta: [u32; 4],
    pub bg_params: [f32; 4],
    pub sun_dir: [f32; 4],
    pub sun_disc: [f32; 4],
    pub fog_color: [f32; 4],
    pub fog_params: [f32; 4],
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
struct GpuDenoiseParams {
    width: u32,
    height: u32,
    samples: u32,
    reach: u32,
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
    uv_uv1: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct GpuTexSlot {
    rect_info: [u32; 4],
    uv_flags: [u32; 4],
    xform: [f32; 4],
    rot_scale: [f32; 4],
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
    base_tex: GpuTexSlot,
    normal_tex: GpuTexSlot,
    roughness_tex: GpuTexSlot,
    emissive_tex: GpuTexSlot,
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

fn submit_chunk(backend: wgpu::Backend, device_type: wgpu::DeviceType, use_rt: bool) -> (u32, u32) {
    if cfg!(target_os = "windows") || backend == wgpu::Backend::Dx12 {
        (MAX_SAMPLES_PER_SUBMIT_TDR, MAX_ROWS_PER_SUBMIT_TDR)
    } else if backend == wgpu::Backend::Vulkan {
        let samples = match device_type {
            wgpu::DeviceType::DiscreteGpu if use_rt => MAX_SAMPLES_PER_SUBMIT_VULKAN_RT,
            wgpu::DeviceType::DiscreteGpu => MAX_SAMPLES_PER_SUBMIT_VULKAN_DISCRETE,
            _ => MAX_SAMPLES_PER_SUBMIT_VULKAN,
        };
        (samples, u32::MAX)
    } else {
        (MAX_SAMPLES_PER_SUBMIT_OTHER, u32::MAX)
    }
}

fn deep_bvh_wgsl() -> String {
    let base = include_str!("path.wgsl");
    let marker = "const BVH_STACK_CAP: u32 = 32u;";
    assert!(base.contains(marker), "missing BVH_STACK_CAP in path.wgsl");
    base.replacen(marker, &format!("const BVH_STACK_CAP: u32 = {GPU_BVH_STACK_CAP_DEEP}u;"), 1)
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

pub(crate) fn device_refusal(backend: wgpu::Backend, limits: &wgpu::Limits) -> Option<super::PathFallbackReason> {
    // why: on DX12 (seen on WARP) the tracer compiles without an error and every pixel comes out black.
    if backend == wgpu::Backend::Dx12 {
        return Some(super::PathFallbackReason::DirectX12);
    }
    let fits = limits.max_storage_buffers_per_shader_stage >= STORAGE_BUFFERS
        && limits.max_compute_invocations_per_workgroup >= WORKGROUP * WORKGROUP
        && limits.max_compute_workgroup_size_x >= WORKGROUP
        && limits.max_compute_workgroup_size_y >= WORKGROUP
        && limits.max_storage_buffer_binding_size >= 16
        && limits.max_bind_groups >= 2
        && limits.max_sampled_textures_per_shader_stage >= 2
        && limits.max_samplers_per_shader_stage >= 2;
    (!fits).then_some(super::PathFallbackReason::DeviceUnsupported)
}

pub(crate) fn frame_fits_settings(device: &wgpu::Device, (width, height): (u32, u32), denoise: bool) -> bool {
    let factor = if denoise { 4u64 } else { 1u64 };
    let Some(bytes) = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|n| n.checked_mul(16))
        .and_then(|n| n.checked_mul(factor))
    else {
        return false;
    };
    bytes <= device.limits().max_storage_buffer_binding_size
}

pub(crate) fn explain_unsupported(
    scene: &Scene,
    materials: &[Material],
    settings: PathTrace,
) -> Option<super::PathFallbackReason> {
    if settings.caustics {
        return Some(super::PathFallbackReason::Caustics);
    }
    if !scene.gobos.is_empty() {
        return Some(super::PathFallbackReason::Gobos);
    }
    if scene.light_probe_sh.is_some() && scene.light_probe_intensity != 0.0 {
        return Some(super::PathFallbackReason::LightProbe);
    }
    for material in materials {
        if material.light_mask() != u128::MAX {
            return Some(super::PathFallbackReason::MaskedLights);
        }
        if material.ao_map.is_some() {
            return Some(super::PathFallbackReason::AoMap);
        }
        if material.surface_maps.is_some() || material.alpha_map().is_some() {
            return Some(super::PathFallbackReason::MaterialTextures);
        }
        if material.anisotropy > 0.0
            || material.iridescence > 0.0
            || material.dispersion > 0.0
            || material.smooth_clearcoat
        {
            return Some(super::PathFallbackReason::UnsupportedMaterial);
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

fn wrap_code(wrap: TextureWrap) -> u32 {
    match wrap {
        TextureWrap::Repeat => WRAP_REPEAT,
        TextureWrap::ClampToEdge => WRAP_CLAMP,
        TextureWrap::MirroredRepeat => WRAP_MIRROR,
    }
}

fn make_tex_slot(
    tex: Option<&Arc<Texture>>,
    atlas_rects: &HashMap<TexKey, [u32; 4]>,
    extra_scale: f32,
    extra_flag: f32,
) -> GpuTexSlot {
    let Some(tex) = tex else {
        return GpuTexSlot::default();
    };
    let key = (Arc::as_ptr(tex) as usize, tex.pixel_digest(), tex.linear, tex.wrap_u, tex.wrap_v);
    let Some(&rect) = atlas_rects.get(&key) else {
        return GpuTexSlot::default();
    };
    let (sin_r, cos_r) = tex.rotation.sin_cos();
    let filter_bit = u32::from(matches!(tex.filter, TextureFilter::Nearest));
    let flip_bit = u32::from(tex.flip_y) << 1;
    GpuTexSlot {
        rect_info: rect,
        uv_flags: [u32::from(tex.uv_set), wrap_code(tex.wrap_u), wrap_code(tex.wrap_v), filter_bit | flip_bit],
        xform: [tex.repeat.x, tex.repeat.y, tex.offset.x, tex.offset.y],
        rot_scale: [cos_r, sin_r, extra_scale, extra_flag],
    }
}

fn pack_material(material: &Material, opaque_blocker: bool, atlas_rects: &HashMap<TexKey, [u32; 4]>) -> GpuMaterial {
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
        base_tex: make_tex_slot(material.texture.as_ref(), atlas_rects, 1.0, 0.0),
        normal_tex: make_tex_slot(material.normal_map.as_ref(), atlas_rects, material.normal_scale, 0.0),
        roughness_tex: make_tex_slot(
            material.roughness_map.as_ref(),
            atlas_rects,
            1.0,
            f32::from(u8::from(material.metalness_from_roughness)),
        ),
        emissive_tex: make_tex_slot(material.emissive_map.as_ref(), atlas_rects, 1.0, 0.0),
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

type TexKey = (usize, [u8; 32], bool, TextureWrap, TextureWrap);

fn to_f16(value: f32) -> u16 {
    let value = if value.is_finite() { value.clamp(-65504.0, 65504.0) } else { 0.0 };
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32 - 112;
    let mantissa = bits & 0x7f_ffff;
    if exponent >= 0x1f {
        return sign | 0x7bff;
    }
    if exponent <= 0 {
        if exponent < -10 {
            return sign;
        }
        let mantissa = mantissa | 0x80_0000;
        let shift = 14 - exponent;
        let kept = mantissa >> shift;
        let dropped = mantissa & ((1u32 << shift) - 1);
        let half = 1u32 << (shift - 1);
        let up = dropped > half || (dropped == half && kept & 1 == 1);
        return sign | (kept + u32::from(up)) as u16;
    }
    let kept = (mantissa + 0x0fff + ((mantissa >> 13) & 1)) >> 13;
    sign | (((exponent as u32) << 10) + kept) as u16
}

fn vec4_to_f16(v: Vec4) -> [u16; 4] {
    [to_f16(v.x), to_f16(v.y), to_f16(v.z), to_f16(v.w)]
}

fn border_index(coord: i32, size: u32, wrap: TextureWrap) -> u32 {
    if coord < 0 {
        match wrap {
            TextureWrap::Repeat => size - 1,
            TextureWrap::ClampToEdge | TextureWrap::MirroredRepeat => 0,
        }
    } else if coord >= size as i32 {
        match wrap {
            TextureWrap::Repeat => 0,
            TextureWrap::ClampToEdge | TextureWrap::MirroredRepeat => size - 1,
        }
    } else {
        coord as u32
    }
}

fn collect_textures(materials: &[Material]) -> Vec<(TexKey, Arc<Texture>)> {
    let mut seen: HashMap<TexKey, usize> = HashMap::new();
    let mut list = Vec::new();
    for mat in materials {
        for slot in [&mat.texture, &mat.normal_map, &mat.roughness_map, &mat.emissive_map] {
            let Some(tex) = slot else { continue };
            if tex.width == 0 || tex.height == 0 {
                continue;
            }
            let key = (Arc::as_ptr(tex) as usize, tex.pixel_digest(), tex.linear, tex.wrap_u, tex.wrap_v);
            if let std::collections::hash_map::Entry::Vacant(e) = seen.entry(key) {
                e.insert(list.len());
                list.push((key, Arc::clone(tex)));
            }
        }
    }
    list
}

fn build_atlas(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    textures: &[(TexKey, Arc<Texture>)],
) -> Result<(wgpu::TextureView, HashMap<TexKey, [u32; 4]>)> {
    let mut rects = HashMap::new();
    if textures.is_empty() {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("supermotion-3d path dummy atlas"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PATH_TEX_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let zero = [0u16; 4];
        queue.write_texture(
            tex.as_image_copy(),
            bytemuck::bytes_of(&zero),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8), rows_per_image: Some(1) },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        return Ok((tex.create_view(&Default::default()), rects));
    }
    let limit = device.limits().max_texture_dimension_2d.min(MAX_ATLAS_DIM);
    let mut ordered: Vec<_> = textures.iter().collect();
    ordered.sort_by_key(|(_, tex)| std::cmp::Reverse(tex.height));
    let mut x = 0u32;
    let mut y = 0u32;
    let mut row_h = 0u32;
    let mut atlas_w = 1u32;
    for (key, tex) in &ordered {
        let tile_w = tex.width.saturating_add(2);
        let tile_h = tex.height.saturating_add(2);
        if tile_w > limit || tile_h > limit {
            return Err(Error::new(format!(
                "Scene3D: texture {}x{} exceeds GPU path atlas limit {limit}",
                tex.width, tex.height
            )));
        }
        if x + tile_w > limit {
            y = y.saturating_add(row_h);
            x = 0;
            row_h = 0;
        }
        if y + tile_h > limit {
            return Err(Error::new(format!("Scene3D: GPU path texture atlas exceeds {limit}x{limit}")));
        }
        rects.insert(*key, [x + 1, y + 1, tex.width, tex.height]);
        atlas_w = atlas_w.max(x + tile_w);
        x += tile_w;
        row_h = row_h.max(tile_h);
    }
    let atlas_h = (y + row_h).max(1);
    let mut pixels = vec![[0u16; 4]; atlas_w as usize * atlas_h as usize];
    let aw = atlas_w as usize;
    for (key, tex) in &ordered {
        let [ox, oy, tw, th] = rects[key];
        let texels = tex.texels();
        let left_src = border_index(-1, tw, tex.wrap_u) as usize;
        let right_src = border_index(tw as i32, tw, tex.wrap_u) as usize;
        let tw_u = tw as usize;
        for row in 0..th as usize {
            let src = &texels[row * tw_u..(row + 1) * tw_u];
            let row_base = (oy as usize + row) * aw + ox as usize;
            pixels[row_base - 1] = vec4_to_f16(src[left_src]);
            for (dst, &val) in pixels[row_base..row_base + tw_u].iter_mut().zip(src) {
                *dst = vec4_to_f16(val);
            }
            pixels[row_base + tw_u] = vec4_to_f16(src[right_src]);
        }
        let span = tw_u + 2;
        let x0 = (ox - 1) as usize;
        let top_src_row = (oy + border_index(-1, th, tex.wrap_v)) as usize;
        let top_src = top_src_row * aw + x0;
        let top_dst = (oy - 1) as usize * aw + x0;
        pixels.copy_within(top_src..top_src + span, top_dst);
        let bot_src_row = (oy + border_index(th as i32, th, tex.wrap_v)) as usize;
        let bot_src = bot_src_row * aw + x0;
        let bot_dst = (oy + th) as usize * aw + x0;
        pixels.copy_within(bot_src..bot_src + span, bot_dst);
    }
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("supermotion-3d path atlas"),
        size: wgpu::Extent3d { width: atlas_w, height: atlas_h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: PATH_TEX_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        tex.as_image_copy(),
        bytemuck::cast_slice(&pixels),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(atlas_w * 8), rows_per_image: Some(atlas_h) },
        wgpu::Extent3d { width: atlas_w, height: atlas_h, depth_or_array_layers: 1 },
    );
    Ok((tex.create_view(&Default::default()), rects))
}

fn upload_env_texture(device: &wgpu::Device, queue: &wgpu::Queue, env_map: Option<&Arc<EnvMap>>) -> wgpu::TextureView {
    let Some(map) = env_map else {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("supermotion-3d path dummy env"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PATH_TEX_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let zero = [0u16; 4];
        queue.write_texture(
            tex.as_image_copy(),
            bytemuck::bytes_of(&zero),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8), rows_per_image: Some(1) },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        return tex.create_view(&Default::default());
    };
    let mip_level_count = map.mips.len() as u32 + 1;
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("supermotion-3d path env"),
        size: wgpu::Extent3d { width: map.width, height: map.height, depth_or_array_layers: 1 },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: PATH_TEX_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut pixels = Vec::with_capacity(map.texels.len());
    for (level, (width, height, texels)) in map.levels().enumerate() {
        pixels.clear();
        for &t in texels {
            pixels.push([to_f16(t.x), to_f16(t.y), to_f16(t.z), 0x3c00u16]);
        }
        let mut copy = tex.as_image_copy();
        copy.mip_level = level as u32;
        queue.write_texture(
            copy,
            bytemuck::cast_slice(&pixels),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 8), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
    }
    tex.create_view(&Default::default())
}

type AccelKey = ([u8; 32], [u8; 32]);

fn hash_pod_slice<T: Pod>(items: &[T]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&(items.len() as u64).to_le_bytes());
    hasher.update(bytemuck::cast_slice(items));
    *hasher.finalize().as_bytes()
}

fn hash_world_faces(world: &World) -> ([u8; 32], [u8; 32], usize) {
    let mut faces_hasher = blake3::Hasher::new();
    let mut topo_hasher = blake3::Hasher::new();
    let mut face_count = 0usize;
    for part in &world.parts {
        let slice = &world.corners[part.corners.clone()];
        if slice.is_empty() {
            continue;
        }
        face_count += slice.len();
        let raw: &[u8] = bytemuck::cast_slice(slice);
        faces_hasher.update(&part.material.to_le_bytes());
        faces_hasher.update(&(slice.len() as u64).to_le_bytes());
        faces_hasher.update(raw);
        topo_hasher.update(raw);
    }
    let count_bytes = (face_count as u64).to_le_bytes();
    faces_hasher.update(&count_bytes);
    topo_hasher.update(&count_bytes);
    (*faces_hasher.finalize().as_bytes(), *topo_hasher.finalize().as_bytes(), face_count)
}

fn hash_world_vertices(world: &World) -> ([u8; 32], [u8; 32]) {
    let mut pos_hasher = blake3::Hasher::new();
    pos_hasher.update(&(world.positions.len() as u64).to_le_bytes());
    for p in &world.positions {
        let arr = p.to_array();
        pos_hasher.update(bytemuck::bytes_of(&arr));
    }
    let positions_hash = *pos_hasher.finalize().as_bytes();
    let mut vert_hasher = blake3::Hasher::new();
    vert_hasher.update(&positions_hash);
    vert_hasher.update(&(world.attributes.len() as u64).to_le_bytes());
    for a in &world.attributes {
        let raw = [
            a.normal.x, a.normal.y, a.normal.z, a.uv.x, a.uv.y, a.uv1.x, a.uv1.y, a.color.x, a.color.y, a.color.z,
            a.color.w,
        ];
        vert_hasher.update(bytemuck::bytes_of(&raw));
    }
    (positions_hash, *vert_hasher.finalize().as_bytes())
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

struct CachedAtlas {
    keys: Vec<TexKey>,
    rects: HashMap<TexKey, [u32; 4]>,
    view: wgpu::TextureView,
}

struct CachedEnv {
    held: Option<(Weak<EnvMap>, usize)>,
    view: wgpu::TextureView,
}

struct PathBufferPool {
    accum: Option<PooledBuffer>,
    readback: Option<PooledBuffer>,
    params_buf: wgpu::Buffer,
    resolve_buf: wgpu::Buffer,
    denoise_params_bufs: [wgpu::Buffer; 5],
    denoise_a: Option<PooledBuffer>,
    denoise_b: Option<PooledBuffer>,
    denoise_guide: Option<PooledBuffer>,
    denoise_meta: Option<PooledBuffer>,
    denoise_groups: Option<[wgpu::BindGroup; 5]>,
    nodes_buf: Option<PooledBuffer>,
    tris_buf: Option<PooledBuffer>,
    faces_buf: Option<PooledBuffer>,
    verts_buf: Option<PooledBuffer>,
    mats_buf: Option<PooledBuffer>,
    lights_buf: Option<PooledBuffer>,
    hemi_buf: Option<PooledBuffer>,
    atlas: Option<CachedAtlas>,
    env: Option<CachedEnv>,
    tex_group: Option<wgpu::BindGroup>,
    trace_group: Option<wgpu::BindGroup>,
    resolve_group: Option<wgpu::BindGroup>,
    rt_indices_buf: Option<PooledBuffer>,
    rt_blas: Option<RtBlas>,
    rt_tlas: Option<wgpu::Tlas>,
    rt_group: Option<wgpu::BindGroup>,
    faces_hash: Option<[u8; 32]>,
    verts_hash: Option<[u8; 32]>,
    mats_hash: Option<[u8; 32]>,
    lights_hash: Option<[u8; 32]>,
    hemi_hash: Option<[u8; 32]>,
    sw_bvh_state: Option<(AccelKey, bool, usize)>,
    rt_accel_state: Option<AccelKey>,
    denoise_params_state: Option<(u32, u32, u32)>,
    resolve_params_state: Option<(u32, u32, u32)>,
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
        let denoise_params_bufs = std::array::from_fn(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d path denoise params"),
                size: std::mem::size_of::<GpuDenoiseParams>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        Self {
            accum: None,
            readback: None,
            params_buf,
            resolve_buf,
            denoise_params_bufs,
            denoise_a: None,
            denoise_b: None,
            denoise_guide: None,
            denoise_meta: None,
            denoise_groups: None,
            nodes_buf: None,
            tris_buf: None,
            faces_buf: None,
            verts_buf: None,
            mats_buf: None,
            lights_buf: None,
            hemi_buf: None,
            atlas: None,
            env: None,
            tex_group: None,
            trace_group: None,
            resolve_group: None,
            rt_indices_buf: None,
            rt_blas: None,
            rt_tlas: None,
            rt_group: None,
            faces_hash: None,
            verts_hash: None,
            mats_hash: None,
            lights_hash: None,
            hemi_hash: None,
            sw_bvh_state: None,
            rt_accel_state: None,
            denoise_params_state: None,
            resolve_params_state: None,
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
    tex_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipeline: wgpu::ComputePipeline,
    deep_pipeline: OnceLock<wgpu::ComputePipeline>,
    rt: Option<RtPipeline>,
    atlas_sampler: wgpu::Sampler,
    env_sampler: wgpu::Sampler,
    denoise_layout: wgpu::BindGroupLayout,
    denoise_setup: wgpu::ComputePipeline,
    denoise_slope: wgpu::ComputePipeline,
    denoise_atrous: wgpu::ComputePipeline,
    denoise_remodulate: wgpu::ComputePipeline,
    resolve_layout: wgpu::BindGroupLayout,
    resolve_replace: wgpu::RenderPipeline,
    resolve_add: wgpu::RenderPipeline,
    pool: Mutex<Option<PathBufferPool>>,
}

impl GpuPathTracer {
    pub(crate) fn has_ray_query(&self) -> bool {
        self.rt.is_some()
    }

    fn deep_pipeline(&self, device: &wgpu::Device) -> &wgpu::ComputePipeline {
        self.deep_pipeline.get_or_init(|| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("supermotion-3d path tracer deep bvh"),
                source: wgpu::ShaderSource::Wgsl(deep_bvh_wgsl().into()),
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("supermotion-3d path tracer deep bvh"),
                layout: Some(&self.pipeline_layout),
                module: &module,
                entry_point: Some("cs_trace"),
                compilation_options: Default::default(),
                cache: None,
            })
        })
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
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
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
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d path tracer textures"),
            entries: &[tex_entry(0), tex_entry(1), sampler_entry(2), sampler_entry(3)],
        });
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("supermotion-3d path atlas sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let env_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("supermotion-3d path env sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d path tracer"),
            bind_group_layouts: &[Some(&layout), Some(&tex_layout)],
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
                bind_group_layouts: &[Some(&rt_layout), Some(&tex_layout)],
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

        let denoise_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d path denoise"),
            source: wgpu::ShaderSource::Wgsl(DENOISE_WGSL.into()),
        });
        let denoise_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d path denoise"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::COMPUTE),
                storage_entry(1, false),
                storage_entry(2, false),
                storage_entry(3, false),
                storage_entry(4, false),
                storage_entry(5, false),
            ],
        });
        let denoise_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d path denoise"),
            bind_group_layouts: &[Some(&denoise_layout)],
            immediate_size: 0,
        });
        let make_denoise = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&denoise_pipeline_layout),
                module: &denoise_module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache,
            })
        };
        let denoise_setup = make_denoise("cs_denoise_setup");
        let denoise_slope = make_denoise("cs_denoise_slope");
        let denoise_atrous = make_denoise("cs_denoise_atrous");
        let denoise_remodulate = make_denoise("cs_denoise_remodulate");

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

        Self {
            layout,
            tex_layout,
            pipeline_layout,
            pipeline,
            deep_pipeline: OnceLock::new(),
            rt,
            atlas_sampler,
            env_sampler,
            denoise_layout,
            denoise_setup,
            denoise_slope,
            denoise_atrous,
            denoise_remodulate,
            resolve_layout,
            resolve_replace,
            resolve_add,
            pool: Mutex::new(None),
        }
    }

    fn trace_into_pool(
        &self,
        pool: &mut PathBufferPool,
        device: &wgpu::Device,
        queue: &SubmitQueue,
        mut final_encoder: Option<&mut wgpu::CommandEncoder>,
        inputs: &PathTraceInputs<'_>,
    ) -> Result<u64> {
        let PathTraceInputs { world, materials, scene, lens, size: (width, height), settings } = *inputs;
        let (faces_hash, topo_hash, face_count) = hash_world_faces(world);
        let (positions_hash, verts_hash) = hash_world_vertices(world);
        let accel_key = (topo_hash, positions_hash);
        let vertex_count = world.positions.len();

        let textures = collect_textures(materials);
        let tex_keys: Vec<TexKey> = textures.iter().map(|(k, _)| *k).collect();
        let atlas_changed = pool.atlas.as_ref().is_none_or(|a| a.keys != tex_keys);
        if atlas_changed {
            let (view, rects) = build_atlas(device, queue, &textures)?;
            pool.atlas = Some(CachedAtlas { keys: tex_keys, rects, view });
            pool.tex_group = None;
        }
        let atlas_rects = &pool.atlas.as_ref().expect("atlas").rects;

        let env_changed = match (&pool.env, &scene.env_map) {
            (None, _) => true,
            (Some(cached), None) => cached.held.is_some(),
            (Some(cached), Some(map)) => {
                !cached.held.as_ref().is_some_and(|(w, ptr)| *ptr == Arc::as_ptr(map) as usize && w.upgrade().is_some())
            }
        };
        if env_changed {
            let view = upload_env_texture(device, queue, scene.env_map.as_ref());
            let held = scene.env_map.as_ref().map(|m| (Arc::downgrade(m), Arc::as_ptr(m) as usize));
            pool.env = Some(CachedEnv { held, view });
            pool.tex_group = None;
        }

        if pool.tex_group.is_none() {
            pool.tex_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("supermotion-3d path tracer textures"),
                layout: &self.tex_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&pool.atlas.as_ref().expect("atlas").view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&pool.env.as_ref().expect("env").view),
                    },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.atlas_sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.env_sampler) },
                ],
            }));
        }

        let (has_stochastic_alpha, has_non_opaque_shadow, opaque_blocker) = classify_shadow_materials(world, materials);
        let gpu_materials: Vec<GpuMaterial> =
            materials.iter().enumerate().map(|(i, mat)| pack_material(mat, opaque_blocker[i], atlas_rects)).collect();
        let (gpu_lights, hemispheres, ambient) = pack_lights(&scene.lights)?;

        let pixel_count = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| Error::new("Scene3D: path trace frame size overflow"))?;
        let single_bytes = (pixel_count * std::mem::size_of::<[f32; 4]>()) as u64;
        let accum_bytes = if settings.denoise { single_bytes * 4 } else { single_bytes };
        let max_storage = device.limits().max_storage_buffer_binding_size;
        let max_buffer = device.limits().max_buffer_size;

        let use_rt = self.rt.is_some()
            && face_count > 0
            && vertex_count > 0
            && face_count <= device.limits().max_blas_primitive_count as usize;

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
            pool.denoise_groups = None;
        }

        let storage_rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let verts_usage = if self.rt.is_some() { storage_rw | wgpu::BufferUsages::BLAS_INPUT } else { storage_rw };
        let faces_changed = if pool.faces_hash == Some(faces_hash) && pool.faces_buf.is_some() {
            false
        } else {
            pool.faces_hash = None;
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
            let changed = PooledBuffer::upload(
                &mut pool.faces_buf,
                device,
                queue,
                "supermotion-3d path faces",
                &faces,
                storage_rw,
                max_storage,
            )?;
            pool.faces_hash = Some(faces_hash);
            changed
        };
        let verts_changed = if pool.verts_hash == Some(verts_hash) && pool.verts_buf.is_some() {
            false
        } else {
            pool.verts_hash = None;
            let vertices: Vec<GpuVertex> = (0..vertex_count as u32)
                .map(|index| {
                    let v = world.vertex(index);
                    GpuVertex {
                        position: v.world.extend(0.0).to_array(),
                        normal: v.normal.extend(0.0).to_array(),
                        color: v.color.to_array(),
                        uv_uv1: [v.uv.x, v.uv.y, v.uv1.x, v.uv1.y],
                    }
                })
                .collect();
            let changed = PooledBuffer::upload(
                &mut pool.verts_buf,
                device,
                queue,
                "supermotion-3d path vertices",
                &vertices,
                verts_usage,
                max_storage,
            )?;
            pool.verts_hash = Some(verts_hash);
            changed
        };
        let mats_hash = hash_pod_slice(&gpu_materials);
        let mats_changed = if pool.mats_hash == Some(mats_hash) && pool.mats_buf.is_some() {
            false
        } else {
            pool.mats_hash = None;
            let changed = PooledBuffer::upload(
                &mut pool.mats_buf,
                device,
                queue,
                "supermotion-3d path materials",
                &gpu_materials,
                storage_rw,
                max_storage,
            )?;
            pool.mats_hash = Some(mats_hash);
            changed
        };
        let lights_hash = hash_pod_slice(&gpu_lights);
        let lights_changed = if pool.lights_hash == Some(lights_hash) && pool.lights_buf.is_some() {
            false
        } else {
            pool.lights_hash = None;
            let changed = PooledBuffer::upload(
                &mut pool.lights_buf,
                device,
                queue,
                "supermotion-3d path lights",
                &gpu_lights,
                storage_rw,
                max_storage,
            )?;
            pool.lights_hash = Some(lights_hash);
            changed
        };
        let hemi_hash = hash_pod_slice(&hemispheres);
        let hemi_changed = if pool.hemi_hash == Some(hemi_hash) && pool.hemi_buf.is_some() {
            false
        } else {
            pool.hemi_hash = None;
            let changed = PooledBuffer::upload(
                &mut pool.hemi_buf,
                device,
                queue,
                "supermotion-3d path hemispheres",
                &hemispheres,
                storage_rw,
                max_storage,
            )?;
            pool.hemi_hash = Some(hemi_hash);
            changed
        };
        let common_changed =
            accum_changed || faces_changed || verts_changed || mats_changed || lights_changed || hemi_changed;

        let mut rt_build_needed = false;
        let mut rt_size_desc = None;
        let has_bvh;
        let mut bvh_depth = 0usize;

        if use_rt {
            has_bvh = true;
            let rt_hit = pool.rt_accel_state == Some(accel_key)
                && pool.rt_blas.is_some()
                && pool.rt_tlas.is_some()
                && pool.rt_indices_buf.is_some();
            let mut tlas_created = false;
            if !rt_hit {
                pool.rt_accel_state = None;
                let rt_indices: Vec<u32> = world
                    .parts
                    .iter()
                    .flat_map(|part| world.corners[part.corners.clone()].iter().flat_map(|&[v0, v1, v2]| [v0, v1, v2]))
                    .collect();
                let index_count = rt_indices.len() as u32;
                let vertex_count = vertex_count as u32;
                PooledBuffer::upload(
                    &mut pool.rt_indices_buf,
                    device,
                    queue,
                    "supermotion-3d path rt indices",
                    &rt_indices,
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::BLAS_INPUT,
                    max_buffer,
                )?;
                let needs_blas = pool
                    .rt_blas
                    .as_ref()
                    .is_none_or(|blas| blas.vertex_cap < vertex_count || blas.index_cap < index_count);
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
                tlas_created = pool.rt_tlas.is_none();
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
            }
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
            let bvh_hit = pool.sw_bvh_state.is_some_and(|(key, _, _)| key == accel_key)
                && pool.nodes_buf.is_some()
                && pool.tris_buf.is_some();
            let (nodes_changed, tris_changed) = if bvh_hit {
                let (_, cached_has_bvh, cached_depth) = pool.sw_bvh_state.expect("sw bvh");
                has_bvh = cached_has_bvh;
                bvh_depth = cached_depth;
                (false, false)
            } else {
                pool.sw_bvh_state = None;
                let bvh = Bvh::new(
                    world
                        .parts
                        .iter()
                        .flat_map(|part| {
                            world.corners[part.corners.clone()].iter().map(|&[v0, v1, v2]| {
                                [
                                    world.positions[v0 as usize],
                                    world.positions[v1 as usize],
                                    world.positions[v2 as usize],
                                ]
                            })
                        })
                        .collect(),
                );
                let depth = bvh.max_depth();
                if depth > GPU_BVH_STACK_CAP_DEEP {
                    return Err(Error::new(format!(
                        "Scene3D: BVH depth {depth} exceeds GPU traversal stack capacity {GPU_BVH_STACK_CAP_DEEP}"
                    )));
                }
                has_bvh = !bvh.nodes().is_empty();
                bvh_depth = depth;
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
                pool.sw_bvh_state = Some((accel_key, has_bvh, bvh_depth));
                (nodes_changed, tris_changed)
            };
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

        if settings.denoise {
            let da_changed = PooledBuffer::ensure(
                &mut pool.denoise_a,
                device,
                "supermotion-3d path denoise a",
                single_bytes,
                wgpu::BufferUsages::STORAGE,
                max_storage,
            )?;
            let db_changed = PooledBuffer::ensure(
                &mut pool.denoise_b,
                device,
                "supermotion-3d path denoise b",
                single_bytes,
                wgpu::BufferUsages::STORAGE,
                max_storage,
            )?;
            let dg_changed = PooledBuffer::ensure(
                &mut pool.denoise_guide,
                device,
                "supermotion-3d path denoise guide",
                single_bytes,
                wgpu::BufferUsages::STORAGE,
                max_storage,
            )?;
            let dm_changed = PooledBuffer::ensure(
                &mut pool.denoise_meta,
                device,
                "supermotion-3d path denoise meta",
                single_bytes,
                wgpu::BufferUsages::STORAGE,
                max_storage,
            )?;
            if da_changed || db_changed || dg_changed || dm_changed {
                pool.denoise_groups = None;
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
        if settings.denoise {
            flags |= PARAM_FLAG_DENOISE;
        }

        let env_meta = match &scene.env_map {
            Some(map) => [map.width, map.height, 1, u32::from(scene.background_environment)],
            None => [1, 1, 0, 0],
        };
        let (bg_sin, bg_cos) = scene.sky_rotation().sin_cos();
        let bg_max_level = scene.env_map.as_ref().map_or(0.0, |map| map.max_level());
        let bg_params = [bg_cos, bg_sin, scene.sky_level(), bg_max_level];
        let (sun_dir, sun_disc) = match scene.env_map.as_ref().and_then(|map| map.sun_disc()) {
            Some(disc) => {
                (disc.direction.extend(disc.inner_cos).to_array(), disc.radiance.extend(disc.outer_cos).to_array())
            }
            None => ([0.0; 4], [0.0; 4]),
        };
        let (fog_color, fog_params) = match scene.fog.filter(Fog::is_active) {
            None => ([0.0; 4], [0.0; 4]),
            Some(Fog::Linear { near, far, color }) => ([color.x, color.y, color.z, 1.0], [near, far, 0.0, 0.0]),
            Some(Fog::Exp2 { density, color }) => ([color.x, color.y, color.z, 2.0], [density, 0.0, 0.0, 0.0]),
            Some(Fog::Height { density, base_y, falloff, color }) => {
                ([color.x, color.y, color.z, 3.0], [density, base_y, falloff, 0.0])
            }
        };

        let adapter_info = device.adapter_info();
        let (max_samples, max_rows) = submit_chunk(adapter_info.backend, adapter_info.device_type, use_rt);
        let pipeline = if use_rt {
            &self.rt.as_ref().expect("rt pipeline").pipeline
        } else if bvh_depth > GPU_BVH_STACK_CAP {
            self.deep_pipeline(device)
        } else {
            &self.pipeline
        };
        let group = if use_rt {
            pool.rt_group.as_ref().expect("rt bind group").clone()
        } else {
            pool.trace_group.as_ref().expect("trace bind group").clone()
        };
        let tex_group = pool.tex_group.as_ref().expect("tex bind group").clone();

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
                    env_meta,
                    bg_params,
                    sun_dir,
                    sun_disc,
                    fog_color,
                    fog_params,
                };
                queue.write_buffer(&pool.params_buf, 0, bytemuck::bytes_of(&params));

                let mut owned_encoder = None;
                let encoder: &mut wgpu::CommandEncoder = match final_encoder.as_deref_mut() {
                    Some(enc) => enc,
                    None => owned_encoder.insert(device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("supermotion-3d path tracer"),
                    })),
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
                    pool.rt_accel_state = Some(accel_key);
                    rt_build_needed = false;
                }
                {
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("supermotion-3d path tracer"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &group, &[]);
                    pass.set_bind_group(1, &tex_group, &[]);
                    pass.dispatch_workgroups(width.div_ceil(WORKGROUP), row_count.div_ceil(WORKGROUP), 1);
                }
                if is_last_chunk && settings.denoise {
                    self.encode_denoise(pool, device, queue, encoder, width, height, settings.samples);
                }
                if let Some(encoder) = owned_encoder {
                    queue.submit([encoder.finish()]);
                } else if !is_last_chunk && let Some(enc) = final_encoder.as_deref_mut() {
                    let finished = std::mem::replace(
                        enc,
                        device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("supermotion-3d path tracer"),
                        }),
                    );
                    queue.submit([finished.finish()]);
                }
                row_offset += row_count;
            }
            start_sample += sample_count;
        }
        Ok(single_bytes)
    }

    fn encode_denoise(
        &self,
        pool: &mut PathBufferPool,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        width: u32,
        height: u32,
        samples: u32,
    ) {
        let accum_buf = &pool.accum.as_ref().expect("accum").buffer;
        let buf_a = &pool.denoise_a.as_ref().expect("denoise a").buffer;
        let buf_b = &pool.denoise_b.as_ref().expect("denoise b").buffer;
        let guide_buf = &pool.denoise_guide.as_ref().expect("denoise guide").buffer;
        let meta_buf = &pool.denoise_meta.as_ref().expect("denoise meta").buffer;

        let denoise_key = (width, height, samples);
        if pool.denoise_params_state != Some(denoise_key) {
            for (i, reach) in [1u32, 2, 4, 8, 16].into_iter().enumerate() {
                let dp = GpuDenoiseParams { width, height, samples, reach };
                queue.write_buffer(&pool.denoise_params_bufs[i], 0, bytemuck::bytes_of(&dp));
            }
            pool.denoise_params_state = Some(denoise_key);
        }

        let make_group = |pbuf: &wgpu::Buffer, a: &wgpu::Buffer, b: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("supermotion-3d path denoise"),
                layout: &self.denoise_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: pbuf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: accum_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: a.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: b.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 4, resource: guide_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 5, resource: meta_buf.as_entire_binding() },
                ],
            })
        };
        let wg_x = width.div_ceil(WORKGROUP);
        let wg_y = height.div_ceil(WORKGROUP);

        let groups = pool.denoise_groups.get_or_insert_with(|| {
            [
                make_group(&pool.denoise_params_bufs[0], buf_a, buf_b),
                make_group(&pool.denoise_params_bufs[1], buf_b, buf_a),
                make_group(&pool.denoise_params_bufs[2], buf_a, buf_b),
                make_group(&pool.denoise_params_bufs[3], buf_b, buf_a),
                make_group(&pool.denoise_params_bufs[4], buf_a, buf_b),
            ]
        });

        for (label, pipeline, group) in [
            ("denoise setup", &self.denoise_setup, &groups[0]),
            ("denoise slope", &self.denoise_slope, &groups[0]),
            ("denoise atrous 1", &self.denoise_atrous, &groups[0]),
            ("denoise atrous 2", &self.denoise_atrous, &groups[1]),
            ("denoise atrous 4", &self.denoise_atrous, &groups[2]),
            ("denoise atrous 8", &self.denoise_atrous, &groups[3]),
            ("denoise atrous 16", &self.denoise_atrous, &groups[4]),
            ("denoise remodulate", &self.denoise_remodulate, &groups[0]),
        ] {
            let mut pass =
                encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(label), timestamp_writes: None });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
    }

    pub(crate) fn render_to_radiance_texture(
        &self,
        device: &wgpu::Device,
        queue: &SubmitQueue,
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
        let resolve_key = (width, height, scale.to_bits());
        if pool.resolve_params_state != Some(resolve_key) {
            let resolve_params = GpuResolveParams { width, height, scale, pad: 0 };
            queue.write_buffer(&pool.resolve_buf, 0, bytemuck::bytes_of(&resolve_params));
            pool.resolve_params_state = Some(resolve_key);
        }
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
        queue: &SubmitQueue,
        inputs: &PathTraceInputs<'_>,
    ) -> Result<Vec<[f32; 4]>> {
        let mut guard = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let pool = guard.get_or_insert_with(|| PathBufferPool::new(device));
        let mut encoder = device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("supermotion-3d path render") });
        let accum_bytes = self.trace_into_pool(pool, device, queue, Some(&mut encoder), inputs)?;
        let max_buffer = device.limits().max_buffer_size;
        if let Err(err) = PooledBuffer::ensure(
            &mut pool.readback,
            device,
            "supermotion-3d path readback",
            accum_bytes,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            max_buffer,
        ) {
            pool.rt_accel_state = None;
            return Err(err);
        }
        let accum = &pool.accum.as_ref().expect("accum").buffer;
        let readback = &pool.readback.as_ref().expect("readback").buffer;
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
        assert_eq!(std::mem::size_of::<GpuPathParams>(), 288);
        assert_eq!(std::mem::size_of::<GpuResolveParams>(), 16);
        assert_eq!(std::mem::size_of::<GpuDenoiseParams>(), 16);
        assert_eq!(std::mem::size_of::<GpuBvhNode>(), 32);
        assert_eq!(std::mem::size_of::<GpuBvhTri>(), 48);
        assert_eq!(std::mem::size_of::<GpuFace>(), 16);
        assert_eq!(std::mem::size_of::<GpuVertex>(), 64);
        assert_eq!(std::mem::size_of::<GpuTexSlot>(), 64);
        assert_eq!(std::mem::size_of::<GpuMaterial>(), 432);
        assert_eq!(std::mem::size_of::<GpuLight>(), 128);
        assert_eq!(std::mem::size_of::<GpuHemisphere>(), 48);
    }

    #[test]
    fn can_trace_supports_textures_env_map_denoise_and_rejects_caustics_gobos_probe() {
        let scene = Scene::default();
        let plain = [Material::default()];
        let base = PathTrace::default();
        assert!(can_trace(&scene, &plain, base));
        assert!(can_trace(&scene, &plain, PathTrace { denoise: true, ..base }));
        assert!(!can_trace(&scene, &plain, PathTrace { caustics: true, ..base }));
        let bg_env = Scene { background_environment: true, ..Scene::default() };
        assert!(can_trace(&bg_env, &plain, base));
        let probed = Scene { light_probe_sh: Some([Vec3::ONE; 9]), light_probe_intensity: 1.0, ..Scene::default() };
        assert!(!can_trace(&probed, &plain, base));
        let textured = Material {
            texture: Some(Arc::new(Texture::from_srgb_rgba8(1, 1, &[255; 4]).expect("tex"))),
            normal_map: Some(Arc::new(Texture::from_linear_rgba8(1, 1, &[128, 128, 255, 255]).expect("nrm"))),
            roughness_map: Some(Arc::new(Texture::from_linear_rgba8(1, 1, &[255; 4]).expect("rgh"))),
            emissive_map: Some(Arc::new(Texture::from_srgb_rgba8(1, 1, &[255; 4]).expect("em"))),
            ..Material::default()
        };
        assert!(can_trace(&scene, &[textured], base));
        let with_ao = Material {
            ao_map: Some(Arc::new(Texture::from_linear_rgba8(1, 1, &[255; 4]).expect("ao"))),
            ..Material::default()
        };
        assert_eq!(explain_unsupported(&scene, &[with_ao], base), Some(crate::gpu::PathFallbackReason::AoMap));
        let mut with_alpha = Material::default();
        with_alpha.set_alpha_map(Some(Arc::new(Texture::from_linear_rgba8(1, 1, &[255; 4]).expect("alpha"))));
        assert_eq!(
            explain_unsupported(&scene, &[with_alpha], base),
            Some(crate::gpu::PathFallbackReason::MaterialTextures)
        );
        for mat in [
            Material { anisotropy: 0.5, ..Material::default() },
            Material { iridescence: 0.5, ..Material::default() },
            Material { dispersion: 0.5, ..Material::default() },
            Material { smooth_clearcoat: true, ..Material::default() },
        ] {
            assert_eq!(
                explain_unsupported(&scene, &[mat], base),
                Some(crate::gpu::PathFallbackReason::UnsupportedMaterial)
            );
        }
    }

    #[test]
    fn large_skewed_bvh_fits_within_gpu_stack_cap() {
        let mut triangles = Vec::with_capacity(40_000);
        for i in 0..40_000u32 {
            let x = (i as f32) * 0.01 + ((i % 97) as f32) * 1e-4;
            let y = ((i * 37) % 1000) as f32 * 0.01;
            let z = ((i * 73) % 1000) as f32 * 0.01;
            triangles.push([Vec3::new(x, y, z), Vec3::new(x + 0.005, y, z), Vec3::new(x, y + 0.005, z + 0.002)]);
        }
        let bvh = Bvh::new(triangles);
        let depth = bvh.max_depth();
        assert!(
            depth <= GPU_BVH_STACK_CAP,
            "40k-triangle BVH depth {depth} exceeds GPU_BVH_STACK_CAP {GPU_BVH_STACK_CAP}"
        );
    }

    #[test]
    fn adversarial_deep_bvh_exceeds_fast_cap_and_fits_deep_fallback() {
        let mut triangles = Vec::with_capacity(160);
        let tri_at = |x: f32| [Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1e-6, 0.0), Vec3::new(x, 0.0, 1e-6)];
        for _ in 0..128 {
            triangles.push(tri_at(0.0));
        }
        for k in 0..32i32 {
            triangles.push(tri_at(12.5_f32.powi(k - 18)));
        }
        let bvh = Bvh::new(triangles);
        let depth = bvh.max_depth();
        assert!(depth > GPU_BVH_STACK_CAP, "expected adversarial BVH depth > {GPU_BVH_STACK_CAP}, got {depth}");
        assert!(
            depth <= GPU_BVH_STACK_CAP_DEEP,
            "adversarial BVH depth {depth} exceeds GPU_BVH_STACK_CAP_DEEP {GPU_BVH_STACK_CAP_DEEP}"
        );
    }

    #[test]
    fn path_tex_helpers_encode_f16_and_wrap_borders_accurately() {
        assert_eq!(to_f16(0.0), 0x0000);
        assert_eq!(to_f16(1.0), 0x3c00);
        assert_eq!(to_f16(0.5), 0x3800);
        assert_eq!(to_f16(-1.0), 0xbc00);
        assert_eq!(to_f16(65504.0), 0x7bff);
        assert_eq!(to_f16(1.0e9), 0x7bff);
        assert_eq!(to_f16(f32::NAN), 0x0000);
        assert_eq!(border_index(-1, 8, TextureWrap::Repeat), 7);
        assert_eq!(border_index(8, 8, TextureWrap::Repeat), 0);
        assert_eq!(border_index(-1, 8, TextureWrap::ClampToEdge), 0);
        assert_eq!(border_index(8, 8, TextureWrap::ClampToEdge), 7);
        assert_eq!(border_index(-1, 8, TextureWrap::MirroredRepeat), 0);
        assert_eq!(border_index(8, 8, TextureWrap::MirroredRepeat), 7);
        assert_eq!(border_index(3, 8, TextureWrap::Repeat), 3);
    }

    #[test]
    fn path_and_ray_query_shaders_validate_in_naga() {
        for (label, source, caps) in [
            ("path.wgsl", include_str!("path.wgsl").to_owned(), wgpu::naga::valid::Capabilities::empty()),
            ("path_deep.wgsl", deep_bvh_wgsl(), wgpu::naga::valid::Capabilities::empty()),
            ("resolve.wgsl", RESOLVE_WGSL.to_owned(), wgpu::naga::valid::Capabilities::empty()),
            ("denoise.wgsl", DENOISE_WGSL.to_owned(), wgpu::naga::valid::Capabilities::empty()),
            ("path_rt.wgsl", ray_query_wgsl(), wgpu::naga::valid::Capabilities::RAY_QUERY),
        ] {
            let module = wgpu::naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{label}: {e}"));
            let mut validator = wgpu::naga::valid::Validator::new(wgpu::naga::valid::ValidationFlags::all(), caps);
            validator.validate(&module).unwrap_or_else(|e| panic!("{label} validate: {e}"));
        }
    }

    #[test]
    fn submit_chunk_throttles_dx12_and_unthrottles_non_windows_backends() {
        assert_eq!(
            submit_chunk(wgpu::Backend::Dx12, wgpu::DeviceType::DiscreteGpu, false),
            (MAX_SAMPLES_PER_SUBMIT_TDR, MAX_ROWS_PER_SUBMIT_TDR)
        );
        if !cfg!(target_os = "windows") {
            assert_eq!(
                submit_chunk(wgpu::Backend::Vulkan, wgpu::DeviceType::IntegratedGpu, false),
                (MAX_SAMPLES_PER_SUBMIT_VULKAN, u32::MAX)
            );
            assert_eq!(
                submit_chunk(wgpu::Backend::Vulkan, wgpu::DeviceType::DiscreteGpu, false),
                (MAX_SAMPLES_PER_SUBMIT_VULKAN_DISCRETE, u32::MAX)
            );
            assert_eq!(
                submit_chunk(wgpu::Backend::Vulkan, wgpu::DeviceType::DiscreteGpu, true),
                (MAX_SAMPLES_PER_SUBMIT_VULKAN_RT, u32::MAX)
            );
            assert_eq!(
                submit_chunk(wgpu::Backend::Metal, wgpu::DeviceType::IntegratedGpu, false),
                (MAX_SAMPLES_PER_SUBMIT_OTHER, u32::MAX)
            );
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

    fn mean_rgba(rgba: &[u8]) -> [usize; 4] {
        [0, 1, 2, 3].map(|channel| {
            rgba.iter().skip(channel).step_by(4).map(|&value| usize::from(value)).sum::<usize>() * 4 / rgba.len()
        })
    }

    fn run_parity_suite(device: &wgpu::Device, queue: &wgpu::Queue, label: &str) {
        if device_refusal(device.adapter_info().backend, &device.limits()).is_some() {
            return;
        }
        let queue = &SubmitQueue { queue: queue.clone(), guard: None };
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
            let means = [mean_rgba(&cpu.rgba), mean_rgba(&gpu.rgba)];
            assert!(
                db >= min_db,
                "{label}/{name}: GPU/CPU path parity too low ({db:.2} dB < {min_db:.1} dB), mean RGBA on CPU and GPU {means:?}"
            );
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

    #[test]
    fn path_geometry_hashes_invalidate_on_pose_attribute_and_material_changes() {
        let mesh = primitive("box", &[1.0, 1.0, 1.0]).expect("box");
        let build = |matrix: Mat4, mat_idx: u32, tint: Vec4| {
            let mut world = World::default();
            world.add_mesh(&mesh, &matrix, false, tint, mat_idx, true).expect("add");
            world
        };
        let base = build(Mat4::IDENTITY, 0, Vec4::ONE);
        let same = build(Mat4::IDENTITY, 0, Vec4::ONE);
        assert_eq!(hash_world_faces(&base), hash_world_faces(&same));
        assert_eq!(hash_world_vertices(&base), hash_world_vertices(&same));

        let moved = build(Mat4::from_translation(Vec3::new(0.01, 0.0, 0.0)), 0, Vec4::ONE);
        assert_ne!(hash_world_vertices(&base).0, hash_world_vertices(&moved).0);
        assert_ne!(hash_world_vertices(&base).1, hash_world_vertices(&moved).1);

        let tinted = build(Mat4::IDENTITY, 0, Vec4::new(0.5, 1.0, 1.0, 1.0));
        assert_eq!(hash_world_vertices(&base).0, hash_world_vertices(&tinted).0);
        assert_ne!(hash_world_vertices(&base).1, hash_world_vertices(&tinted).1);

        let re_mat = build(Mat4::IDENTITY, 1, Vec4::ONE);
        assert_ne!(hash_world_faces(&base).0, hash_world_faces(&re_mat).0);
        assert_eq!(hash_world_faces(&base).1, hash_world_faces(&re_mat).1);
    }
}
