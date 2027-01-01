const PI: f32 = 3.14159265358979;
const MAX_LIGHTS: u32 = 128u;
const MAX_SHADOW_LAYERS: u32 = 24u;
const SHADOW_BIAS: f32 = 0.002;

struct Light {
    kind: vec4f,
    vector: vec4f,
    radiance: vec4f,
    axis: vec4f,
    cone: vec4f,
    shadow: vec4f,
}

struct ShadowLayer {
    view_projection: mat4x4f,
    params: vec4f,
    bounds: vec4f,
}

struct Frame {
    view_projection: mat4x4f,
    eye: vec4f,
    ambient: vec4f,
    sh: array<vec4f, 9>,
    info: vec4u,
    fog: vec4f,
    fog_params: vec4f,
    reflect_clip: vec4f,
    lens: vec4f,
    shadows: array<ShadowLayer, MAX_SHADOW_LAYERS>,
    lights: array<Light, MAX_LIGHTS>,
    clip_planes: array<vec4f, 4>,
    clip_info: vec4u,
    clip_params: vec4f,
    sun_dir: vec4f,
    sun_disc: vec4f,
    depth_range: vec4f,
}

struct Draw {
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
    extra: vec4f,
    triplanar: vec4f,
    subsurface: vec4f,
    extra_clips: array<vec4f, 4>,
    extra_clip_info: vec4u,
    extra_params: vec4f,
    light_mask: vec4u,
}

struct SurfaceMap {
    place: vec4u,
    repeat_offset: vec4f,
    turn: vec4f,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d_array;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(0) @binding(3) var env_map: texture_2d<f32>;
@group(0) @binding(4) var env_sampler: sampler;
@group(0) @binding(5) var gobo_textures: texture_2d_array<f32>;
@group(0) @binding(6) var<uniform> gobo_maps: array<SurfaceMap, 12>;
@group(0) @binding(7) var point_shadow_map: texture_depth_2d_array;
@group(1) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(1) var albedo_map: texture_2d<f32>;
@group(1) @binding(2) var albedo_sampler: sampler;
@group(1) @binding(3) var emissive_map: texture_2d<f32>;
@group(1) @binding(4) var emissive_sampler: sampler;
@group(1) @binding(5) var normal_map: texture_2d<f32>;
@group(1) @binding(6) var normal_sampler: sampler;
@group(1) @binding(7) var roughness_map: texture_2d<f32>;
@group(1) @binding(8) var roughness_sampler: sampler;
@group(1) @binding(9) var ao_map: texture_2d<f32>;
@group(1) @binding(10) var ao_sampler: sampler;
@group(1) @binding(11) var surface_textures: texture_2d_array<f32>;
@group(1) @binding(12) var<uniform> surface_maps: array<SurfaceMap, 15>;
@group(2) @binding(0) var transmission_map: texture_2d<f32>;
@group(2) @binding(1) var transmission_sampler: sampler;
@group(2) @binding(2) var soft_depth_ms: texture_depth_multisampled_2d;
@group(2) @binding(3) var soft_depth: texture_depth_2d;

struct VertexIn {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) color: vec4f,
    @location(4) bary: vec3f,
    @location(13) uv1: vec2f,
}

struct InstanceIn {
    @location(5) m0: vec4f,
    @location(6) m1: vec4f,
    @location(7) m2: vec4f,
    @location(8) m3: vec4f,
    @location(9) n0: vec3f,
    @location(10) n1: vec3f,
    @location(11) n2: vec3f,
    @location(12) color: vec4f,
}

struct VertexOut {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(perspective, centroid) world: vec3f,
    @location(1) @interpolate(perspective, centroid) normal: vec3f,
    @location(2) @interpolate(perspective, centroid) uv: vec2f,
    @location(3) @interpolate(perspective, centroid) color: vec4f,
    @location(4) bary: vec3f,
    @location(5) @interpolate(perspective, centroid) uv1: vec2f,
    @location(6) @interpolate(perspective, centroid) local: vec3f,
    @location(7) @interpolate(perspective, centroid) local_normal: vec3f,
}

struct VertexPlainIn {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
}

struct VertexOutPlain {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(perspective, centroid) world: vec3f,
    @location(1) @interpolate(perspective, centroid) normal: vec3f,
}

struct VertexOpaqueNoCoatIn {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) color: vec4f,
}

struct VertexOutOpaqueNoCoat {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(perspective, centroid) world: vec3f,
    @location(1) @interpolate(perspective, centroid) normal: vec3f,
    @location(2) @interpolate(perspective, centroid) uv: vec2f,
    @location(3) @interpolate(perspective, centroid) color: vec4f,
}

struct VertexShadowCatcherIn {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(3) color: vec4f,
}

struct VertexOutShadow {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(perspective, centroid) world: vec3f,
    @location(1) @interpolate(perspective, centroid) normal: vec3f,
    @location(2) @interpolate(perspective, centroid) alpha: f32,
}

fn normalize_or(value: vec3f, fallback: vec3f) -> vec3f {
    let length_squared = dot(value, value);
    if length_squared > 1e-20 && length_squared < 3.0e38 {
        return value * inverseSqrt(length_squared);
    }
    return fallback;
}

@vertex
fn vs_main(vertex: VertexIn) -> VertexOut {
    var out: VertexOut;
    let world = draw.model * vec4f(vertex.position, 1.0);
    let normal_matrix = mat3x3f(draw.normal[0].xyz, draw.normal[1].xyz, draw.normal[2].xyz);
    out.clip = frame.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize_or(normal_matrix * vertex.normal, vec3f(0.0, 1.0, 0.0));
    out.uv = vertex.uv;
    out.uv1 = vertex.uv1;
    out.color = vertex.color;
    out.bary = vertex.bary;
    out.local = vertex.position;
    out.local_normal = vertex.normal;
    return out;
}

@vertex
fn vs_plain(vertex: VertexPlainIn) -> VertexOutPlain {
    var out: VertexOutPlain;
    let world = draw.model * vec4f(vertex.position, 1.0);
    let normal_matrix = mat3x3f(draw.normal[0].xyz, draw.normal[1].xyz, draw.normal[2].xyz);
    out.clip = frame.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize_or(normal_matrix * vertex.normal, vec3f(0.0, 1.0, 0.0));
    return out;
}

@vertex
fn vs_opaque_no_coat(vertex: VertexOpaqueNoCoatIn) -> VertexOutOpaqueNoCoat {
    var out: VertexOutOpaqueNoCoat;
    let world = draw.model * vec4f(vertex.position, 1.0);
    let normal_matrix = mat3x3f(draw.normal[0].xyz, draw.normal[1].xyz, draw.normal[2].xyz);
    out.clip = frame.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize_or(normal_matrix * vertex.normal, vec3f(0.0, 1.0, 0.0));
    out.uv = vertex.uv;
    out.color = vertex.color;
    return out;
}

@vertex
fn vs_instanced_no_coat(vertex: VertexOpaqueNoCoatIn, inst: InstanceIn) -> VertexOutOpaqueNoCoat {
    var out: VertexOutOpaqueNoCoat;
    let model = mat4x4f(inst.m0, inst.m1, inst.m2, inst.m3);
    let world = model * vec4f(vertex.position, 1.0);
    let normal_matrix = mat3x3f(inst.n0, inst.n1, inst.n2);
    out.clip = frame.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize_or(normal_matrix * vertex.normal, vec3f(0.0, 1.0, 0.0));
    out.uv = vertex.uv;
    out.color = vertex.color * inst.color;
    return out;
}

@vertex
fn vs_shadow_catcher(vertex: VertexShadowCatcherIn) -> VertexOutShadow {
    var out: VertexOutShadow;
    let world = draw.model * vec4f(vertex.position, 1.0);
    let normal_matrix = mat3x3f(draw.normal[0].xyz, draw.normal[1].xyz, draw.normal[2].xyz);
    out.clip = frame.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize_or(normal_matrix * vertex.normal, vec3f(0.0, 1.0, 0.0));
    out.alpha = vertex.color.w;
    return out;
}

@vertex
fn vs_instanced(vertex: VertexIn, inst: InstanceIn) -> VertexOut {
    var out: VertexOut;
    let model = mat4x4f(inst.m0, inst.m1, inst.m2, inst.m3);
    let world = model * vec4f(vertex.position, 1.0);
    let normal_matrix = mat3x3f(inst.n0, inst.n1, inst.n2);
    out.clip = frame.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize_or(normal_matrix * vertex.normal, vec3f(0.0, 1.0, 0.0));
    out.uv = vertex.uv;
    out.uv1 = vertex.uv1;
    out.color = vertex.color * inst.color;
    out.bary = vertex.bary;
    out.local = vertex.position;
    out.local_normal = vertex.normal;
    return out;
}

fn clipped_by_plane(world: vec3f) -> bool {
    if (draw.flags.w & 1024u) != 0u && dot(draw.clip_plane.xyz, world) + draw.clip_plane.w < 0.0 {
        return true;
    }
    let extra_count = min(draw.extra_clip_info.x, 4u);
    for (var i = 0u; i < extra_count; i++) {
        let p = draw.extra_clips[i];
        if dot(p.xyz, world) + p.w < 0.0 {
            return true;
        }
    }
    return false;
}

fn clipped_by_scene(world: vec3f) -> bool {
    if clipped_by_plane(world) {
        return true;
    }
    let global_count = min(frame.clip_info.x, 4u);
    for (var i = 0u; i < global_count; i++) {
        let p = frame.clip_planes[i];
        if dot(p.xyz, world) + p.w < 0.0 {
            return true;
        }
    }
    return dot(frame.reflect_clip.xyz, frame.reflect_clip.xyz) > 0.0
        && dot(frame.reflect_clip.xyz, world) + frame.reflect_clip.w < 0.0;
}

fn ggx(nh: f32, alpha2: f32) -> f32 {
    let denominator = nh * nh * (alpha2 - 1.0) + 1.0;
    return alpha2 / max(PI * denominator * denominator, 1e-7);
}

fn smith_pre(nl: f32, nv: f32, nv_term: f32, alpha2: f32, one_minus_alpha2: f32) -> f32 {
    let lambda_v = nl * nv_term;
    let lambda_l = nv * sqrt(nl * nl * one_minus_alpha2 + alpha2);
    return 0.5 / max(lambda_v + lambda_l, 1e-7);
}

fn ggx_aniso(at: f32, ab: f32, th: f32, bh: f32, nh: f32) -> f32 {
    let a2 = at * ab;
    let vx = ab * th;
    let vy = at * bh;
    let vz = a2 * nh;
    let v2 = vx * vx + vy * vy + vz * vz;
    if v2 <= 1e-20 || a2 <= 0.0 {
        return 0.0;
    }
    let w = v2 / a2;
    return a2 / max(PI * w * w, 1e-7);
}

fn smith_aniso(at: f32, ab: f32, tv: f32, bv: f32, tl: f32, bl: f32, nv: f32, nl: f32) -> f32 {
    let lambda_v = nl * length(vec3f(at * tv, ab * bv, nv));
    let lambda_l = nv * length(vec3f(at * tl, ab * bl, nl));
    return 0.5 / max(lambda_v + lambda_l, 1e-7);
}

fn pow5(value: f32) -> f32 {
    let squared = value * value;
    return squared * squared * value;
}

fn env_brdf(roughness: f32, nv: f32) -> vec2f {
    let r = roughness * vec4f(-1.0, -0.0275, -0.572, 0.022) + vec4f(1.0, 0.0425, 1.04, -0.04);
    let a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    return vec2f(-1.04, 1.04) * a004 + r.zw;
}

fn lobe(direction: vec3f, axis: vec3f, power: f32, roughness: f32) -> f32 {
    let blur_exp = 1.0 / (1.0 + roughness * roughness * 14.0);
    let p = max(power * blur_exp, 1.0);
    return pow(max(dot(direction, normalize(axis)), 0.0), p) * sqrt(p / power);
}

const KEY_AXIS: vec3f = normalize(vec3f(-0.62, 0.72, 0.58));
const KEY_RIGHT: vec3f = normalize(cross(KEY_AXIS, vec3f(0.0, 1.0, 0.0)));
const KEY_UP: vec3f = cross(KEY_RIGHT, KEY_AXIS);

const STRIP_AXIS: vec3f = normalize(vec3f(0.98, 0.22, 0.18));
const STRIP_RIGHT: vec3f = normalize(cross(STRIP_AXIS, vec3f(0.0, 1.0, 0.0)));
const STRIP_UP: vec3f = cross(STRIP_RIGHT, STRIP_AXIS);

const RIM_AXIS: vec3f = normalize(vec3f(-0.28, 0.36, -0.96));
const RIM_RIGHT: vec3f = normalize(cross(RIM_AXIS, vec3f(0.0, 1.0, 0.0)));
const RIM_UP: vec3f = cross(RIM_RIGHT, RIM_AXIS);

const WARM_AXIS: vec3f = normalize(vec3f(0.58, -0.10, -0.78));
const WARM_RIGHT: vec3f = normalize(cross(WARM_AXIS, vec3f(0.0, 1.0, 0.0)));
const WARM_UP: vec3f = cross(WARM_RIGHT, WARM_AXIS);

const OVERHEAD_AXIS: vec3f = vec3f(0.0, 1.0, 0.0);
const OVERHEAD_RIGHT: vec3f = vec3f(1.0, 0.0, 0.0);
const OVERHEAD_UP: vec3f = vec3f(0.0, 0.0, 1.0);

fn softbox_eval(facing: f32, u: f32, v: f32, hemi: f32, hu: f32, hv: f32, blur: f32) -> f32 {
    let hu_hi = hu + blur;
    let hv_hi = hv + blur;
    if u >= hu_hi || v >= hv_hi {
        return 0.0;
    }
    let su = 1.0 - smoothstep(max(hu - blur, 0.0), hu_hi, u);
    let sv = 1.0 - smoothstep(max(hv - blur, 0.0), hv_hi, v);
    let blur_e = blur * 0.72;
    let energy = (hu * hv) / ((hu + blur_e) * (hv + blur_e));
    return su * sv * hemi * energy;
}

fn softbox_basis(direction: vec3f, axis: vec3f, right: vec3f, up_axis: vec3f, hu: f32, hv: f32, blur: f32) -> f32 {
    let facing = dot(direction, axis);
    if facing <= 0.0 {
        return 0.0;
    }
    let inv_f = 1.0 / max(facing, 0.18);
    let u = abs(dot(direction, right)) * inv_f;
    let v = abs(dot(direction, up_axis)) * inv_f;
    let hu_hi = hu + blur;
    let hv_hi = hv + blur;
    if u >= hu_hi || v >= hv_hi {
        return 0.0;
    }
    let su = 1.0 - smoothstep(max(hu - blur, 0.0), hu_hi, u);
    let sv = 1.0 - smoothstep(max(hv - blur, 0.0), hv_hi, v);
    let hemi = smoothstep(0.0, 0.28, facing);
    let blur_e = blur * 0.72;
    let energy = (hu * hv) / ((hu + blur_e) * (hv + blur_e));
    return su * sv * hemi * energy;
}

fn softbox_pair(
    direction: vec3f,
    axis: vec3f,
    right: vec3f,
    up_axis: vec3f,
    hu: f32,
    hv: f32,
    blur0: f32,
    blur1: f32,
) -> vec2f {
    let facing = dot(direction, axis);
    if facing <= 0.0 {
        return vec2f(0.0);
    }
    let inv_f = 1.0 / max(facing, 0.18);
    let u = abs(dot(direction, right)) * inv_f;
    let v = abs(dot(direction, up_axis)) * inv_f;
    let max_b = max(blur0, blur1);
    if u >= hu + max_b || v >= hv + max_b {
        return vec2f(0.0);
    }
    let hemi = smoothstep(0.0, 0.28, facing);
    return vec2f(
        softbox_eval(facing, u, v, hemi, hu, hv, blur0),
        softbox_eval(facing, u, v, hemi, hu, hv, blur1),
    );
}

fn softbox_overhead(direction: vec3f, hu: f32, hv: f32, blur: f32) -> f32 {
    let facing = direction.y;
    if facing <= 0.0 {
        return 0.0;
    }
    let inv_f = 1.0 / max(facing, 0.18);
    let u = abs(direction.x) * inv_f;
    let v = abs(direction.z) * inv_f;
    let hu_hi = hu + blur;
    let hv_hi = hv + blur;
    if u >= hu_hi || v >= hv_hi {
        return 0.0;
    }
    let su = 1.0 - smoothstep(max(hu - blur, 0.0), hu_hi, u);
    let sv = 1.0 - smoothstep(max(hv - blur, 0.0), hv_hi, v);
    let hemi = smoothstep(0.0, 0.28, facing);
    let blur_e = blur * 0.72;
    let energy = (hu * hv) / ((hu + blur_e) * (hv + blur_e));
    return su * sv * hemi * energy;
}

fn softbox_overhead_pair(direction: vec3f, hu: f32, hv: f32, blur0: f32, blur1: f32) -> vec2f {
    let facing = direction.y;
    if facing <= 0.0 {
        return vec2f(0.0);
    }
    let inv_f = 1.0 / max(facing, 0.18);
    let u = abs(direction.x) * inv_f;
    let v = abs(direction.z) * inv_f;
    let max_b = max(blur0, blur1);
    if u >= hu + max_b || v >= hv + max_b {
        return vec2f(0.0);
    }
    let hemi = smoothstep(0.0, 0.28, facing);
    return vec2f(
        softbox_eval(facing, u, v, hemi, hu, hv, blur0),
        softbox_eval(facing, u, v, hemi, hu, hv, blur1),
    );
}

struct SkyPair {
    base: vec3f,
    coat: vec3f,
}

fn sun_disc_radiance(direction: vec3f, roughness: f32) -> vec3f {
    let inner_cos = frame.sun_dir.w;
    let outer_cos = frame.sun_disc.w;
    if inner_cos <= outer_cos {
        return vec3f(0.0);
    }
    let r = clamp(roughness, 0.0, 1.0);
    let r2 = r * r;
    if r2 <= 1.0e-4 {
        let t = clamp((dot(direction, frame.sun_dir.xyz) - outer_cos) / max(inner_cos - outer_cos, 1.0e-6), 0.0, 1.0);
        return frame.sun_disc.xyz * (t * t * (3.0 - 2.0 * t));
    }
    let outer_angle = acos(clamp(outer_cos, -1.0, 1.0));
    let inner_angle = acos(clamp(inner_cos, -1.0, 1.0));
    let spread = r2 * 0.65;
    let wide_outer = min(outer_angle + spread, PI);
    let wide_inner = max(inner_angle - spread * 0.25, 0.0);
    let e0 = cos(wide_outer);
    let e1 = cos(wide_inner);
    let t = clamp((dot(direction, frame.sun_dir.xyz) - e0) / max(e1 - e0, 1.0e-6), 0.0, 1.0);
    let lobe = t * t * (3.0 - 2.0 * t);
    let energy = (1.0 - outer_cos) / max(1.0 - e0, 1.0e-6);
    return frame.sun_disc.xyz * lobe * min(energy, 1.0);
}

fn env_sample(direction: vec3f, roughness: f32) -> vec3f {
    let uv = vec2f(
        atan2(direction.z, direction.x) * (1.0 / (2.0 * PI)) + 0.5,
        acos(clamp(direction.y, -1.0, 1.0)) * (1.0 / PI),
    );
    return textureSampleLevel(env_map, env_sampler, uv, roughness * f32(frame.info.w)).xyz
        + sun_disc_radiance(direction, roughness);
}

fn env_radiance(direction: vec3f, roughness: f32) -> vec3f {
    if frame.info.y == 4u {
        return env_sample(direction, roughness);
    }
    return sky(direction, roughness);
}

fn sky_pair(direction: vec3f, roughness: f32, coat_roughness: f32) -> SkyPair {
    if frame.info.y == 4u {
        return SkyPair(env_sample(direction, roughness), env_sample(direction, coat_roughness));
    }
    if frame.info.y == 0u {
        let up = clamp(direction.y, -1.0, 1.0);
        let floor_c = vec3f(0.018, 0.019, 0.024);
        let horizon_c = vec3f(0.095, 0.10, 0.115);
        let ceiling_c = vec3f(0.042, 0.046, 0.058);
        var base = mix(horizon_c, floor_c, sqrt(max(-up, 0.0)));
        if up >= 0.0 {
            base = mix(horizon_c, ceiling_c, sqrt(up));
        }
        let b0 = 0.045 + roughness * roughness * 1.45;
        let b1 = 0.045 + coat_roughness * coat_roughness * 1.45;
        let key = softbox_pair(direction, KEY_AXIS, KEY_RIGHT, KEY_UP, 0.46, 0.27, b0, b1);
        let strip = softbox_pair(direction, STRIP_AXIS, STRIP_RIGHT, STRIP_UP, 0.13, 0.68, b0, b1);
        let rim = softbox_pair(direction, RIM_AXIS, RIM_RIGHT, RIM_UP, 0.68, 0.08, b0, b1);
        let warm = softbox_pair(direction, WARM_AXIS, WARM_RIGHT, WARM_UP, 0.34, 0.18, b0, b1);
        let over = softbox_overhead_pair(direction, 0.36, 0.36, b0, b1);
        let c0 = base
            + vec3f(3.15, 3.12, 3.22) * key.x
            + vec3f(2.45, 2.50, 2.65) * strip.x
            + vec3f(1.85, 1.95, 2.15) * rim.x
            + vec3f(1.35, 1.05, 0.72) * warm.x
            + vec3f(0.85, 0.88, 0.94) * over.x;
        let c1 = base
            + vec3f(3.15, 3.12, 3.22) * key.y
            + vec3f(2.45, 2.50, 2.65) * strip.y
            + vec3f(1.85, 1.95, 2.15) * rim.y
            + vec3f(1.35, 1.05, 0.72) * warm.y
            + vec3f(0.85, 0.88, 0.94) * over.y;
        return SkyPair(c0, c1);
    }
    return SkyPair(sky(direction, roughness), sky(direction, coat_roughness));
}

fn sky(direction: vec3f, roughness: f32) -> vec3f {
    let up = clamp(direction.y, -1.0, 1.0);
    switch frame.info.y {
        case 0u: {
            let floor_c = vec3f(0.018, 0.019, 0.024);
            let horizon_c = vec3f(0.095, 0.10, 0.115);
            let ceiling_c = vec3f(0.042, 0.046, 0.058);
            var base = mix(horizon_c, floor_c, sqrt(max(-up, 0.0)));
            if up >= 0.0 {
                base = mix(horizon_c, ceiling_c, sqrt(up));
            }
            let blur = 0.045 + roughness * roughness * 1.45;
            let key = softbox_basis(direction, KEY_AXIS, KEY_RIGHT, KEY_UP, 0.46, 0.27, blur);
            let strip = softbox_basis(direction, STRIP_AXIS, STRIP_RIGHT, STRIP_UP, 0.13, 0.68, blur);
            let rim = softbox_basis(direction, RIM_AXIS, RIM_RIGHT, RIM_UP, 0.68, 0.08, blur);
            let warm_accent = softbox_basis(direction, WARM_AXIS, WARM_RIGHT, WARM_UP, 0.34, 0.18, blur);
            let overhead = softbox_overhead(direction, 0.36, 0.36, blur);
            return base
                + vec3f(3.15, 3.12, 3.22) * key
                + vec3f(2.45, 2.50, 2.65) * strip
                + vec3f(1.85, 1.95, 2.15) * rim
                + vec3f(1.35, 1.05, 0.72) * warm_accent
                + vec3f(0.85, 0.88, 0.94) * overhead;
        }
        case 1u: {
            let horizon = vec3f(1.0, 0.52, 0.30) * 0.55;
            let zenith = vec3f(0.10, 0.14, 0.32) * 0.5;
            let ground = vec3f(0.10, 0.06, 0.05) * 0.4;
            var color = mix(horizon, ground, min(-up, 1.0));
            if up >= 0.0 {
                color = mix(horizon, zenith, pow(up, 0.6));
            }
            return color + vec3f(1.0, 0.78, 0.5) * lobe(direction, vec3f(-0.5, 0.22, -0.8), 40.0, roughness) * 7.0;
        }
        case 2u: {
            let zenith = vec3f(0.008, 0.012, 0.03);
            let horizon = vec3f(0.03, 0.04, 0.08);
            let color = mix(horizon, zenith, sqrt(max(up, 0.0)));
            return color + vec3f(0.7, 0.8, 1.0) * lobe(direction, vec3f(0.6, 0.7, -0.35), 60.0, roughness) * 3.0;
        }
        default: {
            return vec3f(0.0);
        }
    }
}

fn irradiance_div_pi(n: vec3f) -> vec3f {
    return frame.sh[0].xyz
        + frame.sh[3].xyz * n.x
        + frame.sh[1].xyz * n.y
        + frame.sh[2].xyz * n.z
        + frame.sh[8].xyz * (n.x * n.x - n.y * n.y)
        + frame.sh[6].xyz * (n.z * n.z)
        + frame.sh[4].xyz * (n.x * n.y)
        + frame.sh[7].xyz * (n.x * n.z)
        + frame.sh[5].xyz * (n.y * n.z);
}

const PCSS_BLOCKER_TAPS: array<vec2f, 16> = array<vec2f, 16>(
    vec2f(0.1767767, 0.0),
    vec2f(-0.2257722, 0.2068258),
    vec2f(0.0345581, -0.3937712),
    vec2f(0.2845712, 0.3711728),
    vec2f(-0.5222232, -0.0923739),
    vec2f(0.4946954, -0.3146847),
    vec2f(-0.1654659, 0.6155250),
    vec2f(-0.3155615, -0.6075944),
    vec2f(0.6846422, 0.2500302),
    vec2f(-0.7122561, 0.2940090),
    vec2f(0.3433545, -0.7337286),
    vec2f(0.2537302, 0.8089320),
    vec2f(-0.7647459, -0.4431859),
    vec2f(0.8971340, -0.1972324),
    vec2f(-0.5475069, 0.7787722),
    vec2f(-0.1264868, -0.9760897),
);

const PCSS_PCF_TAPS: array<vec2f, 24> = array<vec2f, 24>(
    vec2f(0.1443376, 0.0),
    vec2f(-0.1843422, 0.1688726),
    vec2f(0.0282165, -0.3215128),
    vec2f(0.2323514, 0.3030613),
    vec2f(-0.4263934, -0.0754230),
    vec2f(0.4039171, -0.2569390),
    vec2f(-0.1351024, 0.5025741),
    vec2f(-0.2576549, -0.4960988),
    vec2f(0.5590080, 0.2041488),
    vec2f(-0.5815547, 0.2400573),
    vec2f(0.2803478, -0.5990869),
    vec2f(0.2071699, 0.6604902),
    vec2f(-0.6244124, -0.3618598),
    vec2f(0.7325068, -0.1610396),
    vec2f(-0.4470375, 0.6358649),
    vec2f(-0.1032760, -0.7969739),
    vec2f(0.6340135, 0.5343472),
    vec2f(-0.8531834, 0.0352818),
    vec2f(0.6223318, -0.6193032),
    vec2f(-0.0416364, 0.9004257),
    vec2f(-0.5921507, -0.7095944),
    vec2f(0.9380321, 0.1262109),
    vec2f(-0.7947927, 0.5529960),
    vec2f(0.2171831, -0.9654005),
);

fn gobo_light(light: Light, position: vec3f) -> vec3f {
    let axis = light.axis.xyz;
    let from_light = position - light.vector.xyz;
    let along = dot(from_light, axis);
    if along <= 0.0 {
        return vec3f(0.0);
    }
    let reference = select(vec3f(0.0, 1.0, 0.0), vec3f(0.0, 0.0, 1.0), abs(axis.y) > 0.99);
    let right = normalize_or(cross(axis, reference), vec3f(1.0, 0.0, 0.0));
    let up = cross(right, axis);
    let cos_outer = light.cone.x;
    let half_width = along * sqrt(max(1.0 - cos_outer * cos_outer, 0.0)) / cos_outer;
    let across = vec2f(dot(from_light, right), -dot(from_light, up));
    let uv = across / (2.0 * half_width) + vec2f(0.5);
    return sample_placed(gobo_textures, gobo_maps[u32(light.cone.z) - 1u], uv).xyz;
}

fn sample_shadow_depth(coord: vec2i, array_index: i32, is_point: bool) -> f32 {
    if is_point {
        return textureLoad(point_shadow_map, coord, array_index, 0i);
    }
    return textureLoad(shadow_map, coord, array_index, 0i);
}

fn sample_shadow_compare(uv: vec2f, array_index: u32, depth: f32, is_point: bool) -> f32 {
    if is_point {
        return textureSampleCompareLevel(point_shadow_map, shadow_sampler, uv, array_index, depth);
    }
    return textureSampleCompareLevel(shadow_map, shadow_sampler, uv, array_index, depth);
}

fn shadow_factor(position: vec3f, normal: vec3f, light: Light) -> f32 {
    let packed_first = u32(light.shadow.x);
    let first = i32(packed_first & 63u);
    let array_first = i32(packed_first >> 6u);
    var texel = frame.shadows[first].params.x;
    if light.kind.x > 0.5 {
        let to_light = light.vector.xyz - position;
        texel *= length(to_light);
    }
    let offset = position + normal * (texel * 1.5 * max(light.shadow.z, 1.0) + frame.clip_params.x);
    if light.kind.x > 2.5 {
        let samples = i32(light.kind.y);
        var lit = 0.0;
        for (var sample_idx = 0; sample_idx < samples; sample_idx++) {
            lit += shadow_layer_factor(offset, texel, light, first + sample_idx, array_first + sample_idx);
        }
        return lit / f32(samples);
    }
    var face = 0;
    if light.kind.x > 0.5 && light.kind.y < 0.5 {
        let d = offset - light.vector.xyz;
        let x = abs(d.x);
        let y = abs(d.y);
        let z = abs(d.z);
        if x >= y && x >= z {
            face = select(0i, 1i, d.x < 0.0);
        } else if y >= z {
            face = select(2i, 3i, d.y < 0.0);
        } else {
            face = select(4i, 5i, d.z < 0.0);
        }
    }
    return shadow_layer_factor(offset, texel, light, first + face, array_first + face);
}

fn shadow_layer_factor(offset: vec3f, texel: f32, light: Light, index: i32, array_index: i32) -> f32 {
    let local = light.kind.x > 0.5;
    let is_point = local && light.kind.y < 0.5;
    let radius = light.kind.z;
    let softness = light.shadow.z;
    let layer = frame.shadows[index];
    let size = light.shadow.y;
    let clip = layer.view_projection * vec4f(offset, 1.0);
    let ndc = select(clip.xyz, clip.xyz / clip.w, local);
    var u = (ndc.x * 0.5 + 0.5) * size;
    var v = (0.5 - ndc.y * 0.5) * size;
    if is_point {
        let last = size * 0.9999999;
        u = clamp(u, 0.0, last);
        v = clamp(v, 0.0, last);
    }
    if u < layer.bounds.x
        || u >= layer.bounds.z
        || v < layer.bounds.y
        || v >= layer.bounds.w
        || ndc.z < 0.0
        || ndc.z > 1.0
    {
        return 1.0;
    }
    let params = layer.params;
    let default_bias = select(SHADOW_BIAS, params.w * (params.z - ndc.z) * (params.z - ndc.z), local);
    let bias = select(default_bias, light.radiance.w, light.radiance.w >= 0.0);
    let depth = ndc.z - bias;
    let inv_size = params.y;
    let hi = size - 0.5;
    let layer_index = u32(array_index);
    if radius > 0.0 {
        let max_radius = clamp(size * 0.03125, 2.0, 24.0);
        let min_radius = min(0.5 * max(softness, 1.0), max_radius);
        let min_search = min(max(min_radius, 1.5), max_radius);
        let search_radius = clamp(
            select(radius * 2.0 / texel, radius / texel, local),
            min_search,
            max_radius,
        );
        let max_texel = i32(size) - 1i;
        var blocker_sum = 0.0;
        var blocker_count = 0u;
        for (var i = 0u; i < 16u; i++) {
            let tap = PCSS_BLOCKER_TAPS[i];
            let sx = clamp(i32(floor(u + tap.x * search_radius)), 0i, max_texel);
            let sy = clamp(i32(floor(v + tap.y * search_radius)), 0i, max_texel);
            let sample_z = sample_shadow_depth(vec2i(sx, sy), array_index, is_point);
            if sample_z < depth {
                blocker_sum += sample_z;
                blocker_count += 1u;
            }
        }
        var raw = 1.0;
        if blocker_count > 0u {
            let avg_blocker = blocker_sum / f32(blocker_count);
            var penumbra_texels: f32;
            if local {
                let gap_ratio = max((depth - avg_blocker) / (params.z - depth), 0.0);
                penumbra_texels = (radius * gap_ratio) / texel;
            } else {
                penumbra_texels = radius * max(depth - avg_blocker, 0.0) * 2.0 * size;
            }
            let filter_radius = clamp(penumbra_texels, min_radius, max_radius);
            var lit = 0.0;
            for (var i = 0u; i < 24u; i++) {
                let tap = PCSS_PCF_TAPS[i];
                let su = clamp(u + tap.x * filter_radius, 0.5, hi) * inv_size;
                let sv = clamp(v + tap.y * filter_radius, 0.5, hi) * inv_size;
                lit += sample_shadow_compare(vec2f(su, sv), layer_index, depth, is_point);
            }
            raw = lit * (1.0 / 24.0);
        }
        return 1.0 - light.shadow.w * (1.0 - raw);
    }
    let shadow_type = frame.clip_info.y;
    if shadow_type == 0u {
        let raw = sample_shadow_compare(
            vec2f(clamp(u, 0.5, hi) * inv_size, clamp(v, 0.5, hi) * inv_size),
            layer_index,
            depth,
            is_point,
        );
        return 1.0 - light.shadow.w * (1.0 - raw);
    }
    let blur_samples = min(frame.clip_info.z, 24u);
    if shadow_type >= 2u && blur_samples > 0u {
        let kernel_scale = select(1.75, 2.5, shadow_type >= 3u);
        let filter_radius = max(softness, 1.0) * kernel_scale;
        var lit = 0.0;
        for (var i = 0u; i < blur_samples; i++) {
            let tap = PCSS_PCF_TAPS[i];
            let su = clamp(u + tap.x * filter_radius, 0.5, hi) * inv_size;
            let sv = clamp(v + tap.y * filter_radius, 0.5, hi) * inv_size;
            lit += sample_shadow_compare(vec2f(su, sv), layer_index, depth, is_point);
        }
        let raw = lit / f32(blur_samples);
        return 1.0 - light.shadow.w * (1.0 - raw);
    }
    let softness_eff = select(softness, softness * select(1.75, 2.5, shadow_type >= 3u), shadow_type >= 2u);
    let px = u - 0.5;
    let py = v - 0.5;
    let x0 = floor(px);
    let y0 = floor(py);
    let fx = px - x0;
    let fy = py - y0;
    let w0x = 2.0 - fx;
    let w1x = 1.0 + fx;
    let w0y = 2.0 - fy;
    let w1y = 1.0 + fy;
    let u0 = clamp(u + (-1.0 - fx + 1.0 / w0x) * softness_eff, 0.5, hi) * inv_size;
    let u1 = clamp(u + (1.0 - fx + fx / w1x) * softness_eff, 0.5, hi) * inv_size;
    let v0 = clamp(v + (-1.0 - fy + 1.0 / w0y) * softness_eff, 0.5, hi) * inv_size;
    let v1 = clamp(v + (1.0 - fy + fy / w1y) * softness_eff, 0.5, hi) * inv_size;
    let s00 = sample_shadow_compare(vec2f(u0, v0), layer_index, depth, is_point);
    let s10 = sample_shadow_compare(vec2f(u1, v0), layer_index, depth, is_point);
    let s01 = sample_shadow_compare(vec2f(u0, v1), layer_index, depth, is_point);
    let s11 = sample_shadow_compare(vec2f(u1, v1), layer_index, depth, is_point);
    let raw = ((w0x * s00 + w1x * s10) * w0y + (w0x * s01 + w1x * s11) * w1y) / 9.0;
    return 1.0 - light.shadow.w * (1.0 - raw);
}

fn light_reaches(index: u32) -> bool {
    return (draw.light_mask[index >> 5u] & (1u << (index & 31u))) != 0u;
}

fn shadow_mask(position: vec3f, normal: vec3f) -> f32 {
    var mask = 1.0;
    for (var index = 0u; index < frame.info.x; index++) {
        if !light_reaches(index) {
            continue;
        }
        let light = frame.lights[index];
        if light.shadow.x >= 0.0 {
            mask *= shadow_factor(position, normal, light);
            if mask <= 0.0 {
                return 0.0;
            }
        }
    }
    return mask;
}

fn smoothstep_clamped(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = clamp((value - edge0) / (edge1 - edge0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn charlie_d(nh: f32, inv_alpha: f32) -> f32 {
    let cos2h = nh * nh;
    let sin2h = max(1.0 - cos2h, 0.0078125);
    return (2.0 + inv_alpha) * pow(sin2h, inv_alpha * 0.5) / (2.0 * PI);
}

fn sheen_vis(nl: f32, nv: f32) -> f32 {
    return 1.0 / (4.0 * max(nl + nv - nl * nv, 0.1));
}

fn quantize_toon(value: f32, steps: f32) -> f32 {
    if value <= 0.0 {
        return 0.0;
    }
    return min(ceil(clamp(value, 0.0, 1.0) * steps), steps) / steps;
}

fn ior_to_fresnel0(transmitted_ior: f32, incident_ior: f32) -> f32 {
    let r = (transmitted_ior - incident_ior) / (transmitted_ior + incident_ior);
    return r * r;
}

fn ior_to_fresnel0_vec(transmitted_ior: vec3f, incident_ior: f32) -> vec3f {
    let r = (transmitted_ior - vec3f(incident_ior)) / (transmitted_ior + vec3f(incident_ior));
    return r * r;
}

fn fresnel0_to_ior(fresnel0: vec3f) -> vec3f {
    let sqrt_f0 = sqrt(clamp(fresnel0, vec3f(0.0), vec3f(0.9999)));
    return (vec3f(1.0) + sqrt_f0) / (vec3f(1.0) - sqrt_f0);
}

fn eval_sensitivity(opd: f32, shift: vec3f) -> vec3f {
    let phase = 2.0 * PI * opd * 1.0e-9;
    let val = vec3f(5.4856e-13, 4.4201e-13, 5.2481e-13);
    let pos = vec3f(1.6810e+06, 1.7953e+06, 2.2084e+06);
    let variance = vec3f(4.3278e+09, 9.3046e+09, 6.6121e+09);
    var xyz = val
        * sqrt(2.0 * PI * variance)
        * cos(pos * phase + shift)
        * exp(-phase * phase * variance);
    xyz.x += 9.7470e-14
        * sqrt(2.0 * PI * 4.5282e+09)
        * cos(2.2399e+06 * phase + shift.x)
        * exp(-4.5282e+09 * phase * phase);
    xyz = xyz / 1.0685e-7;
    return vec3f(
        dot(vec3f(3.2404542, -1.5371385, -0.4985314), xyz),
        dot(vec3f(-0.9692660, 1.8760108, 0.0415560), xyz),
        dot(vec3f(0.0556434, -0.2040259, 1.0572252), xyz),
    );
}

fn eval_iridescence(outside_ior: f32, eta2: f32, cos_theta1: f32, thickness_nm: f32, base_f0: vec3f) -> vec3f {
    let cos_t1 = clamp(cos_theta1, 0.0, 1.0);
    let thickness = clamp(thickness_nm, 0.0, 1200.0);
    let irid_ior = outside_ior + (max(eta2, 1.0) - outside_ior) * smoothstep_clamped(0.0, 0.03, thickness);
    let ratio = outside_ior / irid_ior;
    let sin_t2_sq = ratio * ratio * (1.0 - cos_t1 * cos_t1);
    let cos_t2_sq = 1.0 - sin_t2_sq;
    if cos_t2_sq < 0.0 {
        return vec3f(1.0);
    }
    let cos_t2 = sqrt(cos_t2_sq);
    let r0 = ior_to_fresnel0(irid_ior, outside_ior);
    let r12 = r0 + (1.0 - r0) * pow5(1.0 - cos_t1);
    let t121 = 1.0 - r12;
    let phi12 = select(0.0, PI, irid_ior < outside_ior);
    let phi21 = PI - phi12;
    let base_ior = fresnel0_to_ior(base_f0);
    let r1 = ior_to_fresnel0_vec(base_ior, irid_ior);
    let r23 = r1 + (vec3f(1.0) - r1) * pow5(1.0 - cos_t2);
    let phi23 = vec3f(
        select(0.0, PI, base_ior.x < irid_ior),
        select(0.0, PI, base_ior.y < irid_ior),
        select(0.0, PI, base_ior.z < irid_ior),
    );
    let opd = 2.0 * irid_ior * thickness * cos_t2;
    let phi = vec3f(phi21) + phi23;
    let r123 = clamp(r12 * r23, vec3f(1e-5), vec3f(0.9999));
    let sqrt_r123 = sqrt(r123);
    let rs = (t121 * t121) * r23 / (vec3f(1.0) - r123);
    var out = vec3f(r12) + rs;
    var cm = rs - vec3f(t121);
    cm *= sqrt_r123;
    out += cm * (2.0 * eval_sensitivity(opd, phi));
    cm *= sqrt_r123;
    out += cm * (2.0 * eval_sensitivity(2.0 * opd, 2.0 * phi));
    return clamp(out, vec3f(0.0), vec3f(1.0));
}

fn shade_rect_area(
    light: Light,
    position: vec3f,
    normal: vec3f,
    view: vec3f,
    nv: f32,
    albedo: vec3f,
    metalness: f32,
    roughness: f32,
    alpha: f32,
    alpha2: f32,
    one_minus_alpha2: f32,
    nv_term: f32,
    f0: vec3f,
    diffuse_div_pi: vec3f,
    energy_comp: vec3f,
    coat: f32,
    coat_alpha: f32,
    coat_alpha2: f32,
    coat_one_minus_alpha2: f32,
    coat_nv_term: f32,
    sheen: f32,
    sheen_tint: vec3f,
    sheen_inv_alpha: f32,
    rim_factor: f32,
    sheen_atten: f32,
    toon_steps: u32,
    has_aniso: bool,
    at: f32,
    ab: f32,
    tangent: vec3f,
    bitangent: vec3f,
    tv: f32,
    bv: f32,
    iridescence: f32,
    irid_ior: f32,
    irid_thickness: f32,
    f90: f32,
    coat_specular: f32,
    has_gradient_map: bool,
) -> vec3f {
    let light_pos = light.vector.xyz;
    let right = light.axis.xyz;
    let up = light.cone.xyz;
    let forward = cross(up, right);
    let half_width = light.axis.w;
    let half_height = light.cone.w;
    let from_light = position - light_pos;
    let d_plane = dot(from_light, forward);
    if d_plane <= 1e-5 {
        return vec3f(0.0);
    }
    let eu = right * half_width;
    let ev = up * half_height;
    let c_rel = -from_light;
    var corners = array<vec3f, 4>(
        c_rel - eu - ev,
        c_rel + eu - ev,
        c_rel + eu + ev,
        c_rel - eu + ev,
    );
    var heights = array<f32, 4>(
        dot(corners[0], normal),
        dot(corners[1], normal),
        dot(corners[2], normal),
        dot(corners[3], normal),
    );
    let max_h = max(max(heights[0], heights[1]), max(heights[2], heights[3]));
    if max_h <= 0.0 {
        return vec3f(0.0);
    }
    var poly: array<vec3f, 6>;
    var poly_count = 0u;
    if heights[0] >= 0.0 && heights[1] >= 0.0 && heights[2] >= 0.0 && heights[3] >= 0.0 {
        poly[0] = corners[0];
        poly[1] = corners[1];
        poly[2] = corners[2];
        poly[3] = corners[3];
        poly_count = 4u;
    } else {
        for (var i = 0u; i < 4u; i++) {
            let j = (i + 1u) & 3u;
            let curr = corners[i];
            let next = corners[j];
            let hc = heights[i];
            let hn = heights[j];
            if hc >= 0.0 {
                poly[poly_count] = curr;
                poly_count += 1u;
            }
            if (hc > 0.0 && hn < 0.0) || (hc < 0.0 && hn > 0.0) {
                let t = hc / (hc - hn);
                poly[poly_count] = curr + (next - curr) * t;
                poly_count += 1u;
            }
        }
    }
    var vec_irrad = vec3f(0.0);
    for (var i = 0u; i < poly_count; i++) {
        let j = select(i + 1u, 0u, i + 1u == poly_count);
        let a = normalize_or(poly[i], vec3f(0.0));
        let b = normalize_or(poly[j], vec3f(0.0));
        let c = cross(a, b);
        let s = length(c);
        let d = dot(a, b);
        if s > 1e-6 {
            vec_irrad += c * (atan2(s, d) / s);
        } else {
            vec_irrad += c;
        }
    }
    let form_factor = max(dot(vec_irrad, normal) * 0.5, 0.0);
    let to_diff = normalize_or(vec_irrad, normal);
    let half_diff = normalize_or(to_diff + view, vec3f(0.0));
    let vh_diff = max(dot(view, half_diff), 0.0);
    let f_diff_pow5 = pow5(1.0 - vh_diff);
    let is_toon = toon_steps >= 2u || has_gradient_map;
    let has_sheen = sheen > 0.0;
    let has_iridescence = iridescence > 0.0;
    var diffuse = vec3f(0.0);
    if is_toon {
        var q_ff = quantize_toon(form_factor, f32(toon_steps));
        if has_gradient_map {
            q_ff = sample_placed(surface_textures, surface_maps[GRADIENT_MAP], vec2f(clamp(form_factor, 0.0, 1.0), 0.5)).x;
        }
        diffuse = (vec3f(1.0) - f0) * diffuse_div_pi * q_ff;
    } else {
        var fresnel_diff = f0 + (vec3f(f90) - f0) * f_diff_pow5;
        if has_iridescence {
            fresnel_diff = mix(fresnel_diff, eval_iridescence(1.0, irid_ior, vh_diff, irid_thickness, f0), iridescence);
        }
        diffuse = (vec3f(1.0) - fresnel_diff) * diffuse_div_pi * form_factor;
    }
    if has_sheen {
        diffuse = diffuse * sheen_atten + sheen_tint * (0.25 * rim_factor / PI * form_factor);
    }
    if coat > 0.0 {
        let f_coat_diff = (0.04 + 0.96 * f_diff_pow5) * coat;
        diffuse *= 1.0 - f_coat_diff;
    }
    let reflected = normalize_or(2.0 * nv * normal - view, normal);
    let r_u = dot(reflected, right);
    let r_v = dot(reflected, up);
    let r_z = dot(reflected, forward);
    let u0 = dot(from_light, right);
    let v0 = dot(from_light, up);
    var t_plane = 0.0;
    if r_z < -1e-4 {
        t_plane = d_plane / (-r_z);
    } else {
        t_plane = (d_plane / 1e-4) * (1.0 - max(r_z, 0.0));
    }
    let u = clamp(u0 + t_plane * r_u, -half_width, half_width);
    let v = clamp(v0 + t_plane * r_v, -half_height, half_height);
    let rep_offset = (right * u + up * v) - from_light;
    let dist2 = max(dot(rep_offset, rep_offset), 1e-4);
    let dist = sqrt(dist2);
    let to_light = rep_offset * inverseSqrt(dist2);
    let nl = dot(normal, to_light);
    var specular_total = vec3f(0.0);
    if nl > 0.0 {
        let cos_l = max(dot(-to_light, forward), 0.0);
        let area = 4.0 * half_width * half_height;
        let solid_angle = area * cos_l / dist2;
        let half_vector = normalize_or(to_light + view, vec3f(0.0));
        let nh = max(dot(normal, half_vector), 0.0);
        let vh = max(dot(view, half_vector), 0.0);
        let f_pow5 = pow5(1.0 - vh);
        if !is_toon && !has_sheen {
            var fresnel = f0 + (vec3f(f90) - f0) * f_pow5;
            if has_iridescence {
                fresnel = mix(fresnel, eval_iridescence(1.0, irid_ior, vh, irid_thickness, f0), iridescence);
            }
            let radius = sqrt(area * cos_l / PI);
            let alpha_area = radius / (2.0 * dist * sqrt(max(vh, 0.1)));
            let norm_ratio = alpha / (alpha + alpha_area);
            let spec_norm = norm_ratio * norm_ratio;
            var ndf_vis = ggx(nh, alpha2) * smith_pre(nl, nv, nv_term, alpha2, one_minus_alpha2);
            if has_aniso {
                ndf_vis = ggx_aniso(at, ab, dot(tangent, half_vector), dot(bitangent, half_vector), nh)
                    * smith_aniso(at, ab, tv, bv, dot(tangent, to_light), dot(bitangent, to_light), nv, nl);
            }
            var base_spec = fresnel * energy_comp * (ndf_vis * spec_norm);
            if coat > 0.0 {
                let f_coat = (0.04 + 0.96 * f_pow5) * coat;
                let coat_ratio = coat_alpha / (coat_alpha + alpha_area);
                let coat_norm = coat_ratio * coat_ratio;
                let coat_spec = f_coat * ggx(nh, coat_alpha2)
                    * smith_pre(nl, nv, coat_nv_term, coat_alpha2, coat_one_minus_alpha2) * coat_norm;
                base_spec = base_spec * (1.0 - f_coat) + vec3f(coat_spec * coat_specular);
            }
            specular_total = base_spec * (solid_angle * nl);
        } else if is_toon {
            let gloss = clamp((0.8 - roughness) / 0.8, 0.0, 1.0);
            let spec_edge = 1.0 - 0.04 - roughness * 0.08;
            let cel_spec = smoothstep_clamped(spec_edge - 0.008, spec_edge + 0.008, nh) * smoothstep_clamped(0.0, 0.05, nl);
            var spec_base = mix(vec3f(0.4), albedo, metalness);
            if has_iridescence {
                spec_base = mix(spec_base, eval_iridescence(1.0, irid_ior, vh, irid_thickness, f0), iridescence);
            }
            var base_spec = spec_base * (cel_spec * gloss * solid_angle);
            if has_sheen {
                base_spec = base_spec * sheen_atten
                    + sheen_tint * (charlie_d(nh, sheen_inv_alpha) * sheen_vis(nl, nv) * solid_angle * nl);
            }
            if coat > 0.0 {
                let radius = sqrt(area * cos_l / PI);
                let alpha_area = radius / (2.0 * dist * sqrt(max(vh, 0.1)));
                let f_coat = (0.04 + 0.96 * f_pow5) * coat;
                let coat_ratio = coat_alpha / (coat_alpha + alpha_area);
                let coat_norm = coat_ratio * coat_ratio;
                let coat_spec = f_coat * ggx(nh, coat_alpha2)
                    * smith_pre(nl, nv, coat_nv_term, coat_alpha2, coat_one_minus_alpha2) * coat_norm * (solid_angle * nl);
                base_spec = base_spec * (1.0 - f_coat) + vec3f(coat_spec * coat_specular);
            }
            specular_total = base_spec;
        } else {
            var fresnel = f0 + (vec3f(f90) - f0) * f_pow5;
            if has_iridescence {
                fresnel = mix(fresnel, eval_iridescence(1.0, irid_ior, vh, irid_thickness, f0), iridescence);
            }
            let radius = sqrt(area * cos_l / PI);
            let alpha_area = radius / (2.0 * dist * sqrt(max(vh, 0.1)));
            let norm_ratio = alpha / (alpha + alpha_area);
            let spec_norm = norm_ratio * norm_ratio;
            var ndf_vis = ggx(nh, alpha2) * smith_pre(nl, nv, nv_term, alpha2, one_minus_alpha2);
            if has_aniso {
                ndf_vis = ggx_aniso(at, ab, dot(tangent, half_vector), dot(bitangent, half_vector), nh)
                    * smith_aniso(at, ab, tv, bv, dot(tangent, to_light), dot(bitangent, to_light), nv, nl);
            }
            var base_spec = fresnel * energy_comp * (ndf_vis * spec_norm);
            base_spec = base_spec * sheen_atten
                + sheen_tint * (charlie_d(nh, sheen_inv_alpha) * sheen_vis(nl, nv));
            if coat > 0.0 {
                let f_coat = (0.04 + 0.96 * f_pow5) * coat;
                let coat_ratio = coat_alpha / (coat_alpha + alpha_area);
                let coat_norm = coat_ratio * coat_ratio;
                let coat_spec = f_coat * ggx(nh, coat_alpha2)
                    * smith_pre(nl, nv, coat_nv_term, coat_alpha2, coat_one_minus_alpha2) * coat_norm;
                base_spec = base_spec * (1.0 - f_coat) + vec3f(coat_spec * coat_specular);
            }
            specular_total = base_spec * (solid_angle * nl);
        }
    }
    return (diffuse + specular_total) * light.radiance.xyz;
}

struct Layers {
    dielectric_f0: vec3f,
    specular: f32,
    tangent: vec3f,
    has_tangents: bool,
    bitangent: vec3f,
    coat_specular: f32,
    coat_normal: vec3f,
}

fn dielectric_layers(specular_color: vec3f, specular: f32, normal: vec3f) -> Layers {
    let f0 = min(specular_color * draw.aniso.w, vec3f(1.0)) * specular;
    return Layers(f0, specular, vec3f(0.0), false, vec3f(0.0), 1.0, normal);
}

fn shade(
    position: vec3f,
    normal: vec3f,
    albedo: vec3f,
    metalness: f32,
    raw_roughness: f32,
    coat_raw: f32,
    coat_roughness_raw: f32,
    sheen_raw: f32,
    sheen_color_raw: vec3f,
    sheen_roughness_raw: f32,
    toon_steps: u32,
    anisotropy_raw: f32,
    aniso_cos: f32,
    aniso_sin: f32,
    iridescence_raw: f32,
    irid_ior_raw: f32,
    irid_thickness_raw: f32,
    emissive: vec3f,
    ao: f32,
    receive: bool,
    transmission: f32,
    layers: Layers,
    light_map_contrib: vec3f,
    has_gradient_map: bool,
) -> vec3f {
    let view = normalize_or(frame.eye.xyz - position, vec3f(0.0, 0.0, 1.0));
    let nv = max(dot(normal, view), 1e-4);
    let roughness = clamp(raw_roughness, 0.04, 1.0);
    let alpha = max(roughness * roughness, 1e-3);
    let alpha2 = alpha * alpha;
    let one_minus_alpha2 = 1.0 - alpha2;
    let nv2 = nv * nv;
    let nv_term = sqrt(nv2 * one_minus_alpha2 + alpha2);
    let f0 = mix(layers.dielectric_f0, albedo, metalness);
    let f90 = 1.0 - (1.0 - layers.specular) * (1.0 - metalness);
    let coat_specular = layers.coat_specular;
    let diffuse_albedo = albedo * (1.0 - metalness);
    let diffuse_div_pi = diffuse_albedo * (1.0 / PI);
    let diffuse_scale = 1.0 - transmission;
    let brdf = env_brdf(roughness, nv);
    let ess = clamp(brdf.x + brdf.y, 1e-4, 1.0);
    let energy_comp = vec3f(1.0) + f0 * (1.0 / ess - 1.0);
    let coat = clamp(coat_raw, 0.0, 1.0);
    var coat_roughness = 0.04;
    var coat_alpha = 1e-3;
    var coat_alpha2 = 1e-6;
    var coat_one_minus_alpha2 = 1.0;
    var coat_nv_term = nv;
    if coat > 0.0 {
        coat_roughness = clamp(coat_roughness_raw, 0.04, 1.0);
        coat_alpha = max(coat_roughness * coat_roughness, 1e-3);
        coat_alpha2 = coat_alpha * coat_alpha;
        coat_one_minus_alpha2 = 1.0 - coat_alpha2;
        coat_nv_term = sqrt(nv2 * coat_one_minus_alpha2 + coat_alpha2);
    }
    let sheen = clamp(sheen_raw, 0.0, 1.0);
    let has_sheen = sheen > 0.0;
    let sheen_color = select(vec3f(0.0), max(sheen_color_raw, vec3f(0.0)), has_sheen);
    let sheen_tint = sheen_color * sheen;
    var sheen_inv_alpha = 0.0;
    var rim_factor = 0.0;
    var sheen_atten = 1.0;
    if has_sheen {
        let sr = clamp(sheen_roughness_raw, 0.04, 1.0);
        sheen_inv_alpha = 1.0 / max(sr * sr, 0.0016);
        let one_minus_nv = 1.0 - nv;
        rim_factor = one_minus_nv * one_minus_nv * one_minus_nv;
        let max_sheen = min(max(sheen_color.x, max(sheen_color.y, sheen_color.z)), 1.0);
        sheen_atten = 1.0 - 0.15 * sheen * max_sheen * rim_factor;
    }
    let is_toon = toon_steps >= 2u || has_gradient_map;
    let toon_f = f32(toon_steps);
    let anisotropy = clamp(anisotropy_raw, 0.0, 1.0);
    let has_aniso = anisotropy > 0.0;
    var at = alpha;
    var ab = alpha;
    var tangent = vec3f(1.0, 0.0, 0.0);
    var bitangent = vec3f(0.0, 1.0, 0.0);
    var tv = 0.0;
    var bv = 0.0;
    if has_aniso {
        let ref_up = select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(normal.y) > 0.99);
        var t0 = normalize_or(cross(ref_up, normal), vec3f(1.0, 0.0, 0.0));
        var b0 = cross(normal, t0);
        if layers.has_tangents {
            t0 = layers.tangent;
            b0 = layers.bitangent;
        }
        tangent = t0 * aniso_cos + b0 * aniso_sin;
        bitangent = -t0 * aniso_sin + b0 * aniso_cos;
        at = max(mix(alpha, 1.0, anisotropy * anisotropy), 0.001);
        ab = max(alpha, 0.001);
        tv = dot(tangent, view);
        bv = dot(bitangent, view);
    }
    let iridescence = clamp(iridescence_raw, 0.0, 1.0);
    let has_iridescence = iridescence > 0.0;
    let irid_ior = clamp(irid_ior_raw, 1.0, 2.5);
    let irid_thickness = clamp(irid_thickness_raw, 0.0, 1200.0);
    var color = vec3f(0.0);
    var indirect_diffuse = frame.ambient.xyz + light_map_contrib;
    for (var index = 0u; index < frame.info.x; index++) {
        if !light_reaches(index) {
            continue;
        }
        let light = frame.lights[index];
        if light.kind.x > 2.5 {
            var area_visibility = 1.0;
            if light.shadow.x >= 0.0 && receive {
                area_visibility = shadow_factor(position, normal, light);
            }
            color += area_visibility * shade_rect_area(
                light,
                position,
                normal,
                view,
                nv,
                albedo,
                metalness,
                roughness,
                alpha,
                alpha2,
                one_minus_alpha2,
                nv_term,
                f0,
                diffuse_div_pi,
                energy_comp,
                coat,
                coat_alpha,
                coat_alpha2,
                coat_one_minus_alpha2,
                coat_nv_term,
                sheen,
                sheen_tint,
                sheen_inv_alpha,
                rim_factor,
                sheen_atten,
                toon_steps,
                has_aniso,
                at,
                ab,
                tangent,
                bitangent,
                tv,
                bv,
                iridescence,
                irid_ior,
                irid_thickness,
                f90,
                coat_specular,
                has_gradient_map,
            );
            continue;
        }
        if light.kind.x > 1.5 {
            let weight = 0.5 * dot(normal, light.vector.xyz) + 0.5;
            indirect_diffuse += mix(light.axis.xyz, light.radiance.xyz, weight);
            continue;
        }
        var to_light = light.vector.xyz;
        var radiance = light.radiance.xyz;
        if light.kind.x > 0.5 {
            let offset = light.vector.xyz - position;
            let distance2 = max(dot(offset, offset), 1e-4);
            to_light = offset * inverseSqrt(distance2);
            var falloff = 1.0;
            if light.kind.y > 0.5 {
                falloff = smoothstep_clamped(light.cone.x, light.cone.y, dot(-to_light, light.axis.xyz));
            }
            let range = light.kind.w;
            if range > 0.0 {
                let d_over_r = sqrt(distance2) / range;
                let ratio2 = d_over_r * d_over_r;
                let win = clamp(1.0 - ratio2 * ratio2, 0.0, 1.0);
                falloff *= win * win;
            }
            if falloff <= 0.0 {
                continue;
            }
            radiance = radiance * (falloff / distance2);
            if light.kind.y > 0.5 && light.cone.z > 0.0 {
                radiance *= gobo_light(light, position);
            }
        }
        let nl = dot(normal, to_light);
        if nl <= 0.0 {
            continue;
        }
        var visibility = 1.0;
        if light.shadow.x >= 0.0 && receive {
            visibility = shadow_factor(position, normal, light);
        }
        if visibility <= 0.0 {
            continue;
        }
        let half_vector = normalize_or(to_light + view, vec3f(0.0));
        let nh = max(dot(normal, half_vector), 0.0);
        let vh = max(dot(view, half_vector), 0.0);
        let f_pow5 = pow5(1.0 - vh);
        if !is_toon && !has_sheen {
            var fresnel = f0 + (vec3f(f90) - f0) * f_pow5;
            if has_iridescence {
                fresnel = mix(fresnel, eval_iridescence(1.0, irid_ior, vh, irid_thickness, f0), iridescence);
            }
            var ndf_vis = ggx(nh, alpha2) * smith_pre(nl, nv, nv_term, alpha2, one_minus_alpha2);
            if has_aniso {
                ndf_vis = ggx_aniso(at, ab, dot(tangent, half_vector), dot(bitangent, half_vector), nh)
                    * smith_aniso(at, ab, tv, bv, dot(tangent, to_light), dot(bitangent, to_light), nv, nl);
            }
            let specular = fresnel * energy_comp * ndf_vis;
            let diffuse = (vec3f(1.0) - fresnel) * diffuse_div_pi * diffuse_scale;
            var contrib = diffuse + specular;
            if coat > 0.0 {
                let f_coat = (0.04 + 0.96 * f_pow5) * coat;
                let coat_spec = f_coat * ggx(nh, coat_alpha2)
                    * smith_pre(nl, nv, coat_nv_term, coat_alpha2, coat_one_minus_alpha2);
                contrib = contrib * (1.0 - f_coat) + vec3f(coat_spec * coat_specular);
            }
            color += contrib * radiance * (nl * visibility);
        } else if is_toon {
            var toon_nl = quantize_toon(nl, toon_f);
            if has_gradient_map {
                toon_nl = sample_placed(surface_textures, surface_maps[GRADIENT_MAP], vec2f(clamp(nl, 0.0, 1.0), 0.5)).x;
            }
            let diffuse = (vec3f(1.0) - f0) * diffuse_div_pi * diffuse_scale * toon_nl;
            let gloss = clamp((0.8 - roughness) / 0.8, 0.0, 1.0);
            let spec_edge = 1.0 - 0.04 - roughness * 0.08;
            let cel_spec = smoothstep_clamped(spec_edge - 0.008, spec_edge + 0.008, nh) * smoothstep_clamped(0.0, 0.05, nl);
            var spec_base = mix(vec3f(0.4), albedo, metalness);
            if has_iridescence {
                spec_base = mix(spec_base, eval_iridescence(1.0, irid_ior, vh, irid_thickness, f0), iridescence);
            }
            let specular = spec_base * (cel_spec * gloss);
            var contrib = diffuse + specular;
            if has_sheen {
                let sheen_direct = sheen_tint * (charlie_d(nh, sheen_inv_alpha) * sheen_vis(nl, nv) + 0.25 * rim_factor / PI);
                contrib = contrib * sheen_atten + sheen_direct * nl;
            }
            if coat > 0.0 {
                let f_coat = (0.04 + 0.96 * f_pow5) * coat;
                let coat_spec = f_coat * ggx(nh, coat_alpha2)
                    * smith_pre(nl, nv, coat_nv_term, coat_alpha2, coat_one_minus_alpha2) * nl;
                contrib = contrib * (1.0 - f_coat) + vec3f(coat_spec * coat_specular);
            }
            color += contrib * radiance * visibility;
        } else {
            var fresnel = f0 + (vec3f(f90) - f0) * f_pow5;
            if has_iridescence {
                fresnel = mix(fresnel, eval_iridescence(1.0, irid_ior, vh, irid_thickness, f0), iridescence);
            }
            var ndf_vis = ggx(nh, alpha2) * smith_pre(nl, nv, nv_term, alpha2, one_minus_alpha2);
            if has_aniso {
                ndf_vis = ggx_aniso(at, ab, dot(tangent, half_vector), dot(bitangent, half_vector), nh)
                    * smith_aniso(at, ab, tv, bv, dot(tangent, to_light), dot(bitangent, to_light), nv, nl);
            }
            let specular = fresnel * energy_comp * ndf_vis;
            let diffuse = (vec3f(1.0) - fresnel) * diffuse_div_pi * diffuse_scale;
            let sheen_direct = sheen_tint * (charlie_d(nh, sheen_inv_alpha) * sheen_vis(nl, nv) + 0.25 * rim_factor / PI);
            var contrib = (diffuse + specular) * sheen_atten + sheen_direct;
            if coat > 0.0 {
                let f_coat = (0.04 + 0.96 * f_pow5) * coat;
                let coat_spec = f_coat * ggx(nh, coat_alpha2)
                    * smith_pre(nl, nv, coat_nv_term, coat_alpha2, coat_one_minus_alpha2);
                contrib = contrib * (1.0 - f_coat) + vec3f(coat_spec * coat_specular);
            }
            color += contrib * radiance * (nl * visibility);
        }
    }
    var ibl = diffuse_albedo * indirect_diffuse * diffuse_scale;
    var sheen_env = indirect_diffuse;
    var has_coat_ibl = false;
    var coat_f = 0.0;
    var coat_prefiltered = vec3f(0.0);
    let env_scale = frame.ambient.w;
    if frame.info.y != 3u && env_scale > 0.0 {
        let env_normal = rotate_env(normal);
        let diffuse_light = max(irradiance_div_pi(env_normal), vec3f(0.0)) * env_scale;
        var fss_ess = f0 * brdf.x + vec3f(brdf.y * f90);
        if has_iridescence {
            let irid_f = eval_iridescence(1.0, irid_ior, nv, irid_thickness, f0);
            fss_ess = mix(fss_ess, irid_f * ess, iridescence);
        }
        let ems = 1.0 - ess;
        let favg = f0 + (vec3f(1.0) - f0) / 21.0;
        let fms = fss_ess * favg / max(vec3f(1.0) - ems * favg, vec3f(1e-4));
        let reflected = normalize_or(2.0 * nv * normal - view, normal);
        let env_reflected = rotate_env(reflected);
        let env_blur = max(irradiance_div_pi(env_reflected), vec3f(0.0)) * env_scale;
        var prefiltered = env_blur;
        var coat_env = vec3f(0.0);
        if coat > 0.0 {
            if roughness < 1.0 && coat_roughness < 1.0 {
                let pair = sky_pair(env_reflected, roughness, coat_roughness);
                prefiltered = mix(pair.base * env_scale, env_blur, roughness * roughness * roughness);
                coat_env = pair.coat * env_scale;
            } else {
                if roughness < 1.0 {
                    prefiltered = mix(
                        env_radiance(env_reflected, roughness) * env_scale,
                        env_blur,
                        roughness * roughness * roughness,
                    );
                }
                if coat_roughness < 1.0 {
                    coat_env = env_radiance(env_reflected, coat_roughness) * env_scale;
                }
            }
        } else if roughness < 1.0 {
            prefiltered = mix(
                env_radiance(env_reflected, roughness) * env_scale,
                env_blur,
                roughness * roughness * roughness,
            );
        }
        let specular_ibl = fss_ess * prefiltered + fms * ems * diffuse_light;
        let diffuse_ibl = max(vec3f(1.0) - fss_ess - fms * ems, vec3f(0.0)) * diffuse_albedo * diffuse_light * diffuse_scale;
        ibl += diffuse_ibl + specular_ibl;
        if has_sheen {
            sheen_env += diffuse_light;
        }
        if coat > 0.0 {
            let coat_brdf = env_brdf(coat_roughness, max(dot(layers.coat_normal, view), 1e-4));
            coat_f = (0.04 * coat_brdf.x + coat_brdf.y) * coat;
            coat_prefiltered = select(
                env_blur,
                mix(coat_env, env_blur, coat_roughness * coat_roughness * coat_roughness),
                coat_roughness < 1.0,
            );
            has_coat_ibl = true;
        }
    }
    if has_sheen {
        ibl = ibl * sheen_atten + sheen_tint * (rim_factor * 0.5) * sheen_env;
    }
    if has_coat_ibl {
        ibl = ibl * (1.0 - coat_f) + coat_prefiltered * (coat_f * coat_specular);
    }
    let out = color + ibl * ao + emissive;
    if has_sheen || is_toon || has_aniso || has_iridescence {
        return max(out, vec3f(0.0));
    }
    return out;
}

fn subsurface_light(
    position: vec3f,
    normal: vec3f,
    albedo: vec3f,
    metalness: f32,
    transmission: f32,
    thickness: f32,
) -> vec3f {
    let strength = draw.subsurface.w;
    if strength <= 0.0 {
        return vec3f(0.0);
    }
    let view = normalize_or(frame.eye.xyz - position, vec3f(0.0, 0.0, 1.0));
    let through = exp2(-4.0 * thickness);
    var light_in = vec3f(0.0);
    for (var index = 0u; index < frame.info.x; index++) {
        if !light_reaches(index) {
            continue;
        }
        let light = frame.lights[index];
        var to_light = light.vector.xyz;
        var radiance = light.radiance.xyz;
        if light.kind.x > 2.5 {
            let offset = light.vector.xyz - position;
            let distance2 = max(dot(offset, offset), 1e-4);
            to_light = offset * inverseSqrt(distance2);
            let area = 4.0 * light.axis.w * light.cone.w;
            let forward = cross(light.cone.xyz, light.axis.xyz);
            radiance *= min(area * max(dot(-to_light, forward), 0.0) / distance2, 2.0 * PI);
        } else if light.kind.x > 1.5 {
            continue;
        } else if light.kind.x > 0.5 {
            let offset = light.vector.xyz - position;
            let distance2 = max(dot(offset, offset), 1e-4);
            to_light = offset * inverseSqrt(distance2);
            var falloff = 1.0;
            if light.kind.y > 0.5 {
                falloff = smoothstep_clamped(light.cone.x, light.cone.y, dot(-to_light, light.axis.xyz));
            }
            let range = light.kind.w;
            if range > 0.0 {
                let d_over_r = sqrt(distance2) / range;
                let ratio2 = d_over_r * d_over_r;
                let win = clamp(1.0 - ratio2 * ratio2, 0.0, 1.0);
                falloff *= win * win;
            }
            radiance = radiance * (falloff / distance2);
            if light.kind.y > 0.5 && light.cone.z > 0.0 {
                radiance *= gobo_light(light, position);
            }
        }
        let nl = dot(normal, to_light);
        let wrapped = max((nl + 0.5) / 1.5, 0.0) - max(nl, 0.0);
        let facing = max(dot(view, -to_light), 0.0);
        let behind = 0.5 * max(-nl, 0.0) + 0.5 * (facing * facing) * (facing * facing);
        light_in += radiance * (wrapped + through * behind);
    }
    let scale = strength * (1.0 - metalness) * (1.0 - transmission) / PI;
    return light_in * albedo * draw.subsurface.xyz * scale;
}

fn rotate_env(d: vec3f) -> vec3f {
    let c = frame.sh[0].w;
    let s = frame.sh[1].w;
    return vec3f(d.x * c - d.z * s, d.y, d.x * s + d.z * c);
}

fn fog_amount(world: vec3f) -> f32 {
    let d = distance(world, frame.eye.xyz);
    if frame.fog.w == 1.0 {
        return clamp((d - frame.fog_params.x) / max(frame.fog_params.y - frame.fog_params.x, 1e-6), 0.0, 1.0);
    }
    if frame.fog.w == 2.0 {
        let depth = frame.fog_params.z * d;
        return 1.0 - exp(-depth * depth);
    }
    let density = frame.fog_params.x;
    if density <= 0.0 || d <= 0.0 {
        return 0.0;
    }
    let base_y = frame.fog_params.y;
    let falloff = frame.fog_params.z;
    let min_h = clamp(falloff * (min(frame.eye.y, world.y) - base_y), -60.0, 60.0);
    let abs_k = falloff * abs(world.y - frame.eye.y);
    var factor = 1.0 - 0.5 * abs_k;
    if abs_k >= 1e-4 {
        factor = (1.0 - exp(-min(abs_k, 60.0))) / abs_k;
    }
    let optical = max(density * d * exp(-min_h) * factor, 0.0);
    return clamp(1.0 - exp(-optical), 0.0, 1.0);
}

fn edge_distance(weight: f32) -> f32 {
    let gradient = length(vec2f(dpdx(weight), dpdy(weight)));
    return weight / max(gradient, 1e-8);
}

struct UvGrads {
    duv_dx: vec2f,
    duv_dy: vec2f,
    duv1_dx: vec2f,
    duv1_dy: vec2f,
    dloc_dx: vec3f,
    dloc_dy: vec3f,
}

fn safe_uv_coord(uv: vec2f) -> vec2f {
    return select(vec2f(0.0), uv, uv == uv & abs(uv) < vec2f(3.0e38));
}

fn uv_grads_basic(uv: vec2f) -> UvGrads {
    let s = safe_uv_coord(uv);
    return UvGrads(dpdx(s), dpdy(s), vec2f(0.0), vec2f(0.0), vec3f(0.0), vec3f(0.0));
}

fn uv_grads_full(input: VertexOut) -> UvGrads {
    let s0 = safe_uv_coord(input.uv);
    let s1 = safe_uv_coord(input.uv1);
    return UvGrads(dpdx(s0), dpdy(s0), dpdx(s1), dpdy(s1), dpdx(input.local), dpdy(input.local));
}

fn transform_uv(safe_uv: vec2f, repeat: vec2f, xform: vec4f) -> vec2f {
    let scaled = safe_uv * repeat;
    if xform.x == 0.0 && xform.y == 0.0 && xform.z == 1.0 && xform.w == 0.0 {
        return scaled;
    }
    return vec2f(
        scaled.x * xform.z - scaled.y * xform.w + xform.x,
        scaled.x * xform.w + scaled.y * xform.z + xform.y,
    );
}

fn transform_uv_grad(duv: vec2f, repeat: vec2f, xform: vec4f) -> vec2f {
    let scaled = duv * repeat;
    return vec2f(
        scaled.x * xform.z - scaled.y * xform.w,
        scaled.x * xform.w + scaled.y * xform.z,
    );
}

const ALBEDO_SLOT: u32 = 0u;
const GLOW_SLOT: u32 = 1u;
const NORMAL_SLOT: u32 = 2u;
const ROUGHNESS_SLOT: u32 = 3u;
const AO_SLOT: u32 = 4u;

fn sample_map_grad(
    image: texture_2d<f32>,
    image_sampler: sampler,
    slot: u32,
    uv: vec2f,
    duv_dx: vec2f,
    duv_dy: vec2f,
    repeat: vec2f,
    xform: vec4f,
) -> vec4f {
    return textureSampleGrad(
        image,
        image_sampler,
        transform_uv(uv, repeat, xform),
        transform_uv_grad(duv_dx, repeat, xform),
        transform_uv_grad(duv_dy, repeat, xform),
    );
}

fn projected_texel(
    image: texture_2d<f32>,
    image_sampler: sampler,
    slot: u32,
    input: VertexOut,
    uv: vec2f,
    duv_dx: vec2f,
    duv_dy: vec2f,
    dloc_dx: vec3f,
    dloc_dy: vec3f,
    repeat: vec2f,
    xform: vec4f,
) -> vec4f {
    if (draw.flags.w & 0x2000000u) == 0u {
        return sample_map_grad(image, image_sampler, slot, uv, duv_dx, duv_dy, repeat, xform);
    }
    let inv_size = 1.0 / draw.triplanar.x;
    let point = input.local * inv_size;
    let normal = normalize_or(input.local_normal, vec3f(0.0, 1.0, 0.0));
    let side = select(vec3f(1.0), vec3f(-1.0), normal < vec3f(0.0));
    let half = vec2f(0.5);
    let sharp = (normal * normal) * (normal * normal);
    let weights = sharp / (sharp.x + sharp.y + sharp.z);
    let dx = dloc_dx * inv_size;
    let dy = dloc_dy * inv_size;
    let cx = sample_map_grad(
        image,
        image_sampler,
        slot,
        vec2f(-point.z * side.x, -point.y) + half,
        vec2f(-dx.z * side.x, -dx.y),
        vec2f(-dy.z * side.x, -dy.y),
        repeat,
        xform,
    );
    let cy = sample_map_grad(
        image,
        image_sampler,
        slot,
        vec2f(point.x, point.z * side.y) + half,
        vec2f(dx.x, dx.z * side.y),
        vec2f(dy.x, dy.z * side.y),
        repeat,
        xform,
    );
    let cz = sample_map_grad(
        image,
        image_sampler,
        slot,
        vec2f(point.x * side.z, -point.y) + half,
        vec2f(dx.x * side.z, -dx.y),
        vec2f(dy.x * side.z, -dy.y),
        repeat,
        xform,
    );
    return cx * weights.x + cy * weights.y + cz * weights.z;
}

fn shade_opaque(input: VertexOut, normal: vec3f, grads: UvGrads) -> vec4f {
    var albedo = draw.color.xyz * input.color.xyz;
    if (draw.flags.w & 1u) != 0u {
        let safe_uv = safe_uv_coord(input.uv);
        let texel = projected_texel(
            albedo_map,
            albedo_sampler,
            ALBEDO_SLOT,
            input,
            safe_uv,
            grads.duv_dx,
            grads.duv_dy,
            grads.dloc_dx,
            grads.dloc_dy,
            draw.uv_repeat_0.xy,
            draw.uv_xform_albedo,
        );
        albedo *= texel.xyz;
    }
    let receive = (draw.flags.w & 4u) == 0u;
    var shaded = shade(
        input.world,
        normal,
        albedo,
        draw.surface.x,
        draw.surface.y,
        draw.coat.x,
        draw.coat.y,
        draw.sheen.w,
        draw.sheen.xyz,
        draw.emissive.w,
        (draw.flags.w >> 12u) & 31u,
        draw.aniso.x,
        draw.aniso.y,
        draw.aniso.z,
        draw.iridescence.x,
        draw.iridescence.y,
        draw.iridescence.z,
        draw.emissive.xyz + albedo * draw.extra.w,
        1.0,
        receive,
        0.0,
        dielectric_layers(draw.specular.xyz, draw.specular.w, normal),
        vec3f(0.0),
        false,
    );
    shaded += subsurface_light(input.world, normal, albedo, draw.surface.x, 0.0, draw.transmission.z);
    if frame.fog.w > 0.0 {
        shaded = mix(shaded, frame.fog.xyz, fog_amount(input.world));
    }
    return vec4f(shaded, 1.0);
}

fn shade_no_coat(
    position: vec3f,
    normal: vec3f,
    albedo: vec3f,
    metalness: f32,
    raw_roughness: f32,
    emissive: vec3f,
    receive: bool,
) -> vec3f {
    let view = normalize_or(frame.eye.xyz - position, vec3f(0.0, 0.0, 1.0));
    let nv = max(dot(normal, view), 1e-4);
    let roughness = clamp(raw_roughness, 0.04, 1.0);
    let alpha = max(roughness * roughness, 1e-3);
    let alpha2 = alpha * alpha;
    let one_minus_alpha2 = 1.0 - alpha2;
    let nv_term = sqrt(nv * nv * one_minus_alpha2 + alpha2);
    let f0 = mix(vec3f(draw.aniso.w), albedo, metalness);
    let diffuse_albedo = albedo * (1.0 - metalness);
    let diffuse_div_pi = diffuse_albedo * (1.0 / PI);
    let brdf = env_brdf(roughness, nv);
    let ess = clamp(brdf.x + brdf.y, 1e-4, 1.0);
    let energy_comp = vec3f(1.0) + f0 * (1.0 / ess - 1.0);
    var color = vec3f(0.0);
    var indirect_diffuse = frame.ambient.xyz;
    for (var index = 0u; index < frame.info.x; index++) {
        if !light_reaches(index) {
            continue;
        }
        let light = frame.lights[index];
        if light.kind.x > 2.5 {
            var area_visibility = 1.0;
            if light.shadow.x >= 0.0 && receive {
                area_visibility = shadow_factor(position, normal, light);
            }
            color += area_visibility * shade_rect_area(
                light,
                position,
                normal,
                view,
                nv,
                albedo,
                metalness,
                roughness,
                alpha,
                alpha2,
                one_minus_alpha2,
                nv_term,
                f0,
                diffuse_div_pi,
                energy_comp,
                0.0,
                1e-3,
                1e-6,
                1.0,
                nv,
                0.0,
                vec3f(0.0),
                0.0,
                0.0,
                1.0,
                0u,
                false,
                alpha,
                alpha,
                vec3f(1.0, 0.0, 0.0),
                vec3f(0.0, 1.0, 0.0),
                0.0,
                0.0,
                0.0,
                1.3,
                380.0,
                1.0,
                1.0,
                false,
            );
            continue;
        }
        if light.kind.x > 1.5 {
            let weight = 0.5 * dot(normal, light.vector.xyz) + 0.5;
            indirect_diffuse += mix(light.axis.xyz, light.radiance.xyz, weight);
            continue;
        }
        var to_light = light.vector.xyz;
        var radiance = light.radiance.xyz;
        if light.kind.x > 0.5 {
            let offset = light.vector.xyz - position;
            let distance2 = max(dot(offset, offset), 1e-4);
            to_light = offset * inverseSqrt(distance2);
            var falloff = 1.0;
            if light.kind.y > 0.5 {
                falloff = smoothstep_clamped(light.cone.x, light.cone.y, dot(-to_light, light.axis.xyz));
            }
            let range = light.kind.w;
            if range > 0.0 {
                let d_over_r = sqrt(distance2) / range;
                let ratio2 = d_over_r * d_over_r;
                let win = clamp(1.0 - ratio2 * ratio2, 0.0, 1.0);
                falloff *= win * win;
            }
            if falloff <= 0.0 {
                continue;
            }
            radiance = radiance * (falloff / distance2);
            if light.kind.y > 0.5 && light.cone.z > 0.0 {
                radiance *= gobo_light(light, position);
            }
        }
        let nl = dot(normal, to_light);
        if nl <= 0.0 {
            continue;
        }
        var visibility = 1.0;
        if light.shadow.x >= 0.0 && receive {
            visibility = shadow_factor(position, normal, light);
        }
        if visibility <= 0.0 {
            continue;
        }
        let half_vector = normalize_or(to_light + view, vec3f(0.0));
        let nh = max(dot(normal, half_vector), 0.0);
        let vh = max(dot(view, half_vector), 0.0);
        let fresnel = f0 + (vec3f(1.0) - f0) * pow5(1.0 - vh);
        let specular = fresnel * energy_comp * (ggx(nh, alpha2) * smith_pre(nl, nv, nv_term, alpha2, one_minus_alpha2));
        let diffuse = (vec3f(1.0) - fresnel) * diffuse_div_pi;
        color += (diffuse + specular) * radiance * (nl * visibility);
    }
    var ibl = diffuse_albedo * indirect_diffuse;
    let env_scale = frame.ambient.w;
    if frame.info.y != 3u && env_scale > 0.0 {
        let env_normal = rotate_env(normal);
        let diffuse_light = max(irradiance_div_pi(env_normal), vec3f(0.0)) * env_scale;
        let fss_ess = f0 * brdf.x + vec3f(brdf.y);
        let ems = 1.0 - ess;
        let favg = f0 + (vec3f(1.0) - f0) / 21.0;
        let fms = fss_ess * favg / max(vec3f(1.0) - ems * favg, vec3f(1e-4));
        let reflected = normalize_or(2.0 * nv * normal - view, normal);
        let env_reflected = rotate_env(reflected);
        let env_blur = max(irradiance_div_pi(env_reflected), vec3f(0.0)) * env_scale;
        var prefiltered = env_blur;
        if roughness < 1.0 {
            let env_spec = env_radiance(env_reflected, roughness) * env_scale;
            prefiltered = mix(env_spec, env_blur, roughness * roughness * roughness);
        }
        let specular_ibl = fss_ess * prefiltered + fms * ems * diffuse_light;
        let diffuse_ibl = max(vec3f(1.0) - fss_ess - fms * ems, vec3f(0.0)) * diffuse_albedo * diffuse_light;
        ibl += diffuse_ibl + specular_ibl;
    }
    return color + ibl + emissive;
}

fn shade_plain_no_coat(world: vec3f, normal: vec3f) -> vec4f {
    let receive = (draw.flags.w & 4u) == 0u;
    var shaded = shade_no_coat(
        world,
        normal,
        draw.color.xyz,
        draw.surface.x,
        draw.surface.y,
        draw.emissive.xyz + draw.color.xyz * draw.extra.w,
        receive,
    );
    if frame.fog.w > 0.0 {
        shaded = mix(shaded, frame.fog.xyz, fog_amount(world));
    }
    return vec4f(shaded, 1.0);
}

@fragment
fn fs_plain_no_coat(input: VertexOutPlain) -> @location(0) vec4f {
    if clipped_by_scene(input.world) {
        discard;
    }
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    return shade_plain_no_coat(input.world, normal);
}

@fragment
fn fs_plain_no_coat_unclipped(input: VertexOutPlain) -> @location(0) vec4f {
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    return shade_plain_no_coat(input.world, normal);
}

@fragment
fn fs_plain_no_coat_double(input: VertexOutPlain, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    if clipped_by_scene(input.world) {
        discard;
    }
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    return shade_plain_no_coat(input.world, normal);
}

@fragment
fn fs_plain_no_coat_double_unclipped(input: VertexOutPlain, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    return shade_plain_no_coat(input.world, normal);
}

fn shade_plain(world: vec3f, normal: vec3f) -> vec4f {
    let receive = (draw.flags.w & 4u) == 0u;
    var shaded = shade(
        world,
        normal,
        draw.color.xyz,
        draw.surface.x,
        draw.surface.y,
        draw.coat.x,
        draw.coat.y,
        draw.sheen.w,
        draw.sheen.xyz,
        draw.emissive.w,
        (draw.flags.w >> 12u) & 31u,
        draw.aniso.x,
        draw.aniso.y,
        draw.aniso.z,
        draw.iridescence.x,
        draw.iridescence.y,
        draw.iridescence.z,
        draw.emissive.xyz + draw.color.xyz * draw.extra.w,
        1.0,
        receive,
        0.0,
        dielectric_layers(draw.specular.xyz, draw.specular.w, normal),
        vec3f(0.0),
        false,
    );
    shaded += subsurface_light(world, normal, draw.color.xyz, draw.surface.x, 0.0, draw.transmission.z);
    if frame.fog.w > 0.0 {
        shaded = mix(shaded, frame.fog.xyz, fog_amount(world));
    }
    return vec4f(shaded, 1.0);
}

@fragment
fn fs_plain(input: VertexOutPlain) -> @location(0) vec4f {
    if clipped_by_scene(input.world) {
        discard;
    }
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    return shade_plain(input.world, normal);
}

@fragment
fn fs_plain_unclipped(input: VertexOutPlain) -> @location(0) vec4f {
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    return shade_plain(input.world, normal);
}

@fragment
fn fs_plain_double(input: VertexOutPlain, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    if clipped_by_scene(input.world) {
        discard;
    }
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    return shade_plain(input.world, normal);
}

@fragment
fn fs_plain_double_unclipped(input: VertexOutPlain, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    return shade_plain(input.world, normal);
}

fn shade_opaque_no_coat(input: VertexOutOpaqueNoCoat, normal: vec3f, grads: UvGrads) -> vec4f {
    var albedo = draw.color.xyz * input.color.xyz;
    if (draw.flags.w & 1u) != 0u {
        let safe_uv = safe_uv_coord(input.uv);
        let texel = sample_map_grad(
            albedo_map,
            albedo_sampler,
            ALBEDO_SLOT,
            safe_uv,
            grads.duv_dx,
            grads.duv_dy,
            draw.uv_repeat_0.xy,
            draw.uv_xform_albedo,
        );
        albedo *= texel.xyz;
    }
    let receive = (draw.flags.w & 4u) == 0u;
    var shaded = shade_no_coat(
        input.world,
        normal,
        albedo,
        draw.surface.x,
        draw.surface.y,
        draw.emissive.xyz + albedo * draw.extra.w,
        receive,
    );
    if frame.fog.w > 0.0 {
        shaded = mix(shaded, frame.fog.xyz, fog_amount(input.world));
    }
    return vec4f(shaded, 1.0);
}

@fragment
fn fs_opaque_no_coat(input: VertexOutOpaqueNoCoat) -> @location(0) vec4f {
    let grads = uv_grads_basic(input.uv);
    if clipped_by_scene(input.world) {
        discard;
    }
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    return shade_opaque_no_coat(input, normal, grads);
}

@fragment
fn fs_opaque_no_coat_unclipped(input: VertexOutOpaqueNoCoat) -> @location(0) vec4f {
    let grads = uv_grads_basic(input.uv);
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    return shade_opaque_no_coat(input, normal, grads);
}

@fragment
fn fs_opaque_no_coat_double(input: VertexOutOpaqueNoCoat, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let grads = uv_grads_basic(input.uv);
    if clipped_by_scene(input.world) {
        discard;
    }
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    return shade_opaque_no_coat(input, normal, grads);
}

@fragment
fn fs_opaque_no_coat_double_unclipped(input: VertexOutOpaqueNoCoat, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let grads = uv_grads_basic(input.uv);
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    return shade_opaque_no_coat(input, normal, grads);
}

@fragment
fn fs_opaque(input: VertexOut) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    if clipped_by_scene(input.world) {
        discard;
    }
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    return shade_opaque(input, normal, grads);
}

@fragment
fn fs_opaque_unclipped(input: VertexOut) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    return shade_opaque(input, normal, grads);
}

@fragment
fn fs_opaque_double(input: VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    if clipped_by_scene(input.world) {
        discard;
    }
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    return shade_opaque(input, normal, grads);
}

@fragment
fn fs_opaque_double_unclipped(input: VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    return shade_opaque(input, normal, grads);
}

fn shade_transparent(input: VertexOut, normal: vec3f, grads: UvGrads) -> vec4f {
    var albedo = draw.color.xyz * input.color.xyz;
    var alpha = draw.color.w * input.color.w;
    if (draw.flags.w & 1u) != 0u {
        let safe_uv = safe_uv_coord(input.uv);
        let texel = projected_texel(
            albedo_map,
            albedo_sampler,
            ALBEDO_SLOT,
            input,
            safe_uv,
            grads.duv_dx,
            grads.duv_dy,
            grads.dloc_dx,
            grads.dloc_dy,
            draw.uv_repeat_0.xy,
            draw.uv_xform_albedo,
        );
        albedo *= texel.xyz;
        alpha *= texel.w;
    }
    if alpha <= 0.0 {
        return vec4f(0.0);
    }
    let receive = (draw.flags.w & 4u) == 0u;
    var shaded = shade(
        input.world,
        normal,
        albedo,
        draw.surface.x,
        draw.surface.y,
        draw.coat.x,
        draw.coat.y,
        draw.sheen.w,
        draw.sheen.xyz,
        draw.emissive.w,
        (draw.flags.w >> 12u) & 31u,
        draw.aniso.x,
        draw.aniso.y,
        draw.aniso.z,
        draw.iridescence.x,
        draw.iridescence.y,
        draw.iridescence.z,
        draw.emissive.xyz + albedo * draw.extra.w,
        1.0,
        receive,
        0.0,
        dielectric_layers(draw.specular.xyz, draw.specular.w, normal),
        vec3f(0.0),
        false,
    );
    shaded += subsurface_light(input.world, normal, albedo, draw.surface.x, 0.0, draw.transmission.z);
    if frame.fog.w > 0.0 {
        shaded = mix(shaded, frame.fog.xyz, fog_amount(input.world));
    }
    return vec4f(shaded * alpha, alpha);
}

@fragment
fn fs_transparent(input: VertexOut) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    if clipped_by_scene(input.world) {
        discard;
    }
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    return shade_transparent(input, normal, grads);
}

@fragment
fn fs_transparent_unclipped(input: VertexOut) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    return shade_transparent(input, normal, grads);
}

@fragment
fn fs_transparent_double(input: VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    if clipped_by_scene(input.world) {
        discard;
    }
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    return shade_transparent(input, normal, grads);
}

@fragment
fn fs_transparent_double_unclipped(input: VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    return shade_transparent(input, normal, grads);
}

struct SceneFocusOut {
    @location(0) color: vec4f,
    @location(1) focus: vec4f,
}

fn shade_shadow_catcher(input: VertexOutShadow, front_facing: bool) -> vec4f {
    if clipped_by_scene(input.world) {
        discard;
    }
    let double_sided = draw.flags.z != 0u;
    let mirrored = (draw.flags.w & 2u) != 0u;
    let back = front_facing == mirrored;
    let alpha = select(draw.color.w * input.alpha, 1.0, draw.flags.x == 1u);
    if (back && !double_sided) || frame.info.z == 0u || alpha <= 0.0 {
        discard;
    }
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if back && double_sided {
        normal = -normal;
    }
    let darkness = draw.surface.w * (1.0 - shadow_mask(input.world, normal));
    if darkness <= 0.0 {
        discard;
    }
    return vec4f(0.0, 0.0, 0.0, darkness);
}

@fragment
fn fs_shadow_catcher(input: VertexOutShadow, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    return shade_shadow_catcher(input, front_facing);
}

@fragment
fn fs_shadow_catcher_focus(input: VertexOutShadow, @builtin(front_facing) front_facing: bool) -> SceneFocusOut {
    let out = shade_shadow_catcher(input, front_facing);
    // why: DirectX hands the fragment position's w over as it is, where Metal and Vulkan give its reciprocal.
    let seen = frame.view_projection * vec4f(input.world, 1.0);
    return SceneFocusOut(out, focus_layer(out.w, seen, frame.lens));
}

struct Tangents {
    tangent: vec3f,
    bitangent: vec3f,
    valid: bool,
}

fn uv_tangents(dp1: vec3f, dp2: vec3f, duv1: vec2f, duv2: vec2f, normal: vec3f) -> Tangents {
    let det = duv1.x * duv2.y - duv1.y * duv2.x;
    if abs(det) < 1e-12 {
        return Tangents(vec3f(0.0), vec3f(0.0), false);
    }
    let inv_det = 1.0 / det;
    let raw_t = (dp1 * duv2.y - dp2 * duv1.y) * inv_det;
    let raw_b = (dp2 * duv1.x - dp1 * duv2.x) * inv_det;
    let t = normalize_or(raw_t - normal * dot(normal, raw_t), vec3f(1.0, 0.0, 0.0));
    // why: a normal map's green points up its image, and v grows down it
    let sign = select(1.0, -1.0, dot(cross(normal, t), raw_b) > 0.0);
    return Tangents(t, cross(normal, t) * sign, true);
}

fn perturb_normal(basis: Tangents, normal: vec3f, map_sample: vec3f, scale: f32) -> vec3f {
    if !basis.valid {
        return normal;
    }
    let ts = (map_sample * 2.0 - vec3f(1.0)) * vec3f(scale, scale, 1.0);
    return normalize_or(basis.tangent * ts.x + basis.bitangent * ts.y + normal * ts.z, normal);
}

const CLEARCOAT_MAP: u32 = 0u;
const CLEARCOAT_ROUGHNESS_MAP: u32 = 1u;
const CLEARCOAT_NORMAL_MAP: u32 = 2u;
const SHEEN_COLOR_MAP: u32 = 3u;
const SHEEN_ROUGHNESS_MAP: u32 = 4u;
const IRIDESCENCE_MAP: u32 = 5u;
const IRIDESCENCE_THICKNESS_MAP: u32 = 6u;
const ANISOTROPY_MAP: u32 = 7u;
const TRANSMISSION_MAP: u32 = 8u;
const THICKNESS_MAP: u32 = 9u;
const SPECULAR_MAP: u32 = 10u;
const SPECULAR_COLOR_MAP: u32 = 11u;
const ALPHA_MAP: u32 = 12u;
const LIGHT_MAP: u32 = 13u;
const GRADIENT_MAP: u32 = 14u;

const MAP_PRESENT: u32 = 1u;
const MAP_NEAREST: u32 = 2u;
const MAP_SECOND_UV: u32 = 4u;
const MAP_SRGB: u32 = 8u;

fn surface_map_bits(slot: u32) -> u32 {
    return surface_maps[slot].place.w;
}

fn positive_modulo(value: i32, size: i32) -> i32 {
    return ((value % size) + size) % size;
}

fn wrapped_index(index: i32, size: i32, wrap: u32) -> i32 {
    if index >= 0 && index < size {
        return index;
    }
    if wrap == 1u {
        return clamp(index, 0, size - 1);
    }
    if wrap == 2u {
        let period = size * 2;
        if index >= size && index < period {
            return period - 1 - index;
        }
        if index == -1 || index == period {
            return 0;
        }
        let position = positive_modulo(index, period);
        return select(period - 1 - position, position, position < size);
    }
    if index == -1 {
        return size - 1;
    }
    if index == size {
        return 0;
    }
    return positive_modulo(index, size);
}

fn wrapped_coord(coord: f32, wrap: u32) -> f32 {
    if wrap == 1u {
        return clamp(coord, 0.0, 1.0);
    }
    if wrap == 2u {
        return coord - 2.0 * floor(coord * 0.5);
    }
    return fract(coord);
}

fn srgb_to_linear(value: vec3f) -> vec3f {
    return select(pow((value + vec3f(0.055)) / 1.055, vec3f(2.4)), value / 12.92, value <= vec3f(0.04045));
}

fn placed_texel(textures: texture_2d_array<f32>, place: vec4u, x: i32, y: i32) -> vec4f {
    let texel = textureLoad(textures, vec2i(x, y), i32(place.x), 0);
    if (place.w & MAP_SRGB) != 0u {
        return vec4f(srgb_to_linear(texel.xyz), texel.w);
    }
    return texel;
}

fn sample_surface(slot: u32, uv0: vec2f, uv1: vec2f) -> vec4f {
    let map = surface_maps[slot];
    return sample_placed(surface_textures, map, select(uv0, uv1, (map.place.w & MAP_SECOND_UV) != 0u));
}

fn sample_placed(textures: texture_2d_array<f32>, map: SurfaceMap, at: vec2f) -> vec4f {
    let size = vec2i(map.place.yz);
    let bits = map.place.w;
    let wraps = vec2u((bits >> 4u) & 3u, (bits >> 6u) & 3u);
    let scaled = at * map.repeat_offset.xy;
    let uv = vec2f(
        scaled.x * map.turn.x - scaled.y * map.turn.y + map.repeat_offset.z,
        scaled.x * map.turn.y + scaled.y * map.turn.x + map.repeat_offset.w,
    );
    let position = vec2f(wrapped_coord(uv.x, wraps.x), wrapped_coord(uv.y, wraps.y)) * vec2f(size);
    if (bits & MAP_NEAREST) != 0u {
        let texel = vec2i(floor(position));
        return placed_texel(
            textures, map.place,
            wrapped_index(min(texel.x, size.x * select(1, 2, wraps.x == 2u) - 1), size.x, wraps.x),
            wrapped_index(min(texel.y, size.y * select(1, 2, wraps.y == 2u) - 1), size.y, wraps.y),
        );
    }
    let base = floor(position - vec2f(0.5));
    let blend = position - vec2f(0.5) - base;
    let low = vec2i(base);
    var x0 = low.x;
    var x1 = low.x + 1;
    if low.x < 0 || x1 >= size.x {
        x0 = wrapped_index(low.x, size.x, wraps.x);
        x1 = wrapped_index(x1, size.x, wraps.x);
    }
    var y0 = low.y;
    var y1 = low.y + 1;
    if low.y < 0 || y1 >= size.y {
        y0 = wrapped_index(low.y, size.y, wraps.y);
        y1 = wrapped_index(y1, size.y, wraps.y);
    }
    let top = mix(placed_texel(textures, map.place, x0, y0), placed_texel(textures, map.place, x1, y0), blend.x);
    let bottom = mix(placed_texel(textures, map.place, x0, y1), placed_texel(textures, map.place, x1, y1), blend.x);
    return mix(top, bottom, blend.y);
}

fn matcap_uv(world: vec3f, normal: vec3f) -> vec2f {
    let columns = frame.view_projection;
    var view = normalize_or(frame.eye.xyz - world, vec3f(0.0, 0.0, 1.0));
    if all(vec3f(columns[0].w, columns[1].w, columns[2].w) == vec3f(0.0)) {
        view = normalize_or(-vec3f(columns[0].z, columns[1].z, columns[2].z), vec3f(0.0, 0.0, 1.0));
    }
    let row = vec3f(columns[0].y, columns[1].y, columns[2].y);
    let right = normalize_or(cross(normalize_or(row, vec3f(0.0, 1.0, 0.0)), view), vec3f(1.0, 0.0, 0.0));
    return vec2f(0.5) + vec2f(dot(right, normal), -dot(cross(view, right), normal)) * 0.495;
}

struct Surface {
    albedo: vec3f,
    alpha: f32,
    roughness: f32,
    metalness: f32,
    emissive: vec3f,
    normal: vec3f,
}

const SURFACE_HOOKED: bool = false;
const SOLID_FLAGS: u32 = 0xfc01f7e7u;

fn surface_hook(input: VertexOut, normal: vec3f, front: bool, s: Surface) -> Surface { return s; }

struct ShadedMain {
    out: vec4f,
    world: vec3f,
    normal: vec3f,
    albedo: vec3f,
    shaded: vec3f,
    alpha: f32,
    roughness: f32,
    refractive: bool,
    transmission: f32,
    thickness: f32,
}

fn shade_main(input: VertexOut, front_facing: bool, grads: UvGrads) -> ShadedMain {
    return shade_surface(input, front_facing, grads, false);
}

// why: a literal true for solid lets the driver drop the branches below; removing the map or coat ones moves rounding on Metal.
fn shade_surface(input: VertexOut, front_facing: bool, grads: UvGrads, solid: bool) -> ShadedMain {
    let flags = select(draw.flags.w, draw.flags.w & SOLID_FLAGS, solid);
    let wireframe = !solid && draw.flags.y != 0u;
    let mapped = (flags & 0x200000u) != 0u;
    let safe_uv = safe_uv_coord(input.uv);
    let safe_uv1 = safe_uv_coord(input.uv1);
    let emissive_second = (flags & 0x20000u) != 0u;
    let normal_second = (flags & 0x40000u) != 0u;
    let roughness_second = (flags & 0x80000u) != 0u;
    let ao_second = (flags & 0x100000u) != 0u;
    let emissive_uv = select(safe_uv, safe_uv1, emissive_second);
    let emissive_duv_dx = select(grads.duv_dx, grads.duv1_dx, emissive_second);
    let emissive_duv_dy = select(grads.duv_dy, grads.duv1_dy, emissive_second);
    let normal_uv = select(safe_uv, safe_uv1, normal_second);
    let normal_duv_dx = select(grads.duv_dx, grads.duv1_dx, normal_second);
    let normal_duv_dy = select(grads.duv_dy, grads.duv1_dy, normal_second);
    let roughness_uv = select(safe_uv, safe_uv1, roughness_second);
    let roughness_duv_dx = select(grads.duv_dx, grads.duv1_dx, roughness_second);
    let roughness_duv_dy = select(grads.duv_dy, grads.duv1_dy, roughness_second);
    let ao_uv = select(safe_uv, safe_uv1, ao_second);
    let ao_duv_dx = select(grads.duv_dx, grads.duv1_dx, ao_second);
    let ao_duv_dy = select(grads.duv_dy, grads.duv1_dy, ao_second);
    let no_pbr_deriv = wireframe || (flags & 8u) != 0u;
    let need_normal_deriv = !no_pbr_deriv
        && (flags & 64u) != 0u
        && ((flags & 16u) == 0u || (flags & 0x1000000u) != 0u);
    let is_pbr_path = !no_pbr_deriv && (flags & 16u) == 0u && (flags & 0x1000000u) == 0u;
    let coat_normal_bits = select(0u, surface_maps[CLEARCOAT_NORMAL_MAP].place.w, mapped);
    let need_coat_deriv = is_pbr_path && coat_normal_bits != 0u;
    let aniso_bits = select(0u, surface_maps[ANISOTROPY_MAP].place.w, mapped);
    let need_aniso_deriv = is_pbr_path && draw.aniso.x > 0.0 && (aniso_bits != 0u || (flags & 0x800000u) != 0u);
    let need_dp = need_normal_deriv || need_coat_deriv || need_aniso_deriv;
    var dp1 = vec3f(0.0);
    var dp2 = vec3f(0.0);
    if need_dp {
        dp1 = dpdx(input.world);
        dp2 = dpdy(input.world);
    }
    let duv1 = grads.duv_dx;
    let duv2 = grads.duv_dy;
    let second_duv1 = grads.duv1_dx;
    let second_duv2 = grads.duv1_dy;
    let double_sided = draw.flags.z != 0u;
    let mirrored = (flags & 2u) != 0u;
    let back = front_facing == mirrored;
    if wireframe {
        let edges = vec3f(edge_distance(input.bary.x), edge_distance(input.bary.y), edge_distance(input.bary.z));
        if all(edges >= vec3f(1.0)) {
            discard;
        }
    }
    if clipped_by_scene(input.world) {
        discard;
    }
    if back && !double_sided {
        discard;
    }
    var albedo = draw.color.xyz * input.color.xyz;
    var alpha = draw.color.w * input.color.w;
    if (flags & 2048u) != 0u {
        let d = length(safe_uv - vec2f(0.5));
        let t = clamp((0.5 - d) / (0.5 - 0.32), 0.0, 1.0);
        alpha *= t * t * (3.0 - 2.0 * t);
    }
    if (flags & 1u) != 0u {
        let texel = projected_texel(
            albedo_map,
            albedo_sampler,
            ALBEDO_SLOT,
            input,
            safe_uv,
            grads.duv_dx,
            grads.duv_dy,
            grads.dloc_dx,
            grads.dloc_dy,
            draw.uv_repeat_0.xy,
            draw.uv_xform_albedo,
        );
        albedo *= texel.xyz;
        alpha *= texel.w;
    }
    if mapped && surface_map_bits(ALPHA_MAP) != 0u {
        alpha *= sample_surface(ALPHA_MAP, safe_uv, safe_uv1).y;
    }
    if draw.flags.x == 1u {
        alpha = 1.0;
    } else if !solid && draw.flags.x == 2u {
        if alpha < draw.surface.z {
            discard;
        }
        alpha = 1.0;
    }
    if alpha <= 0.0 {
        discard;
    }
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if back && double_sided {
        normal = -normal;
    }
    if (flags & 8u) != 0u {
        let darkness = draw.surface.w * (1.0 - shadow_mask(input.world, normal));
        if darkness <= 0.0 {
            discard;
        }
        return ShadedMain(vec4f(0.0, 0.0, 0.0, darkness), input.world, normal, albedo, vec3f(0.0), alpha, 0.0, false, 0.0, 0.0);
    }
    if (flags & 0x1000000u) != 0u {
        var facing = normal;
        if !wireframe && (flags & 64u) != 0u {
            let n_sample = sample_map_grad(
                normal_map,
                normal_sampler,
                NORMAL_SLOT,
                normal_uv,
                normal_duv_dx,
                normal_duv_dy,
                draw.uv_repeat_1.xy,
                draw.uv_xform_normal,
            ).xyz;
            let second = (flags & 0x40000u) != 0u;
            let tangents = uv_tangents(dp1, dp2, select(duv1, second_duv1, second), select(duv2, second_duv2, second), normal);
            facing = perturb_normal(tangents, normal, n_sample, draw.iridescence.w);
        }
        let ball = transform_uv(matcap_uv(input.world, facing), draw.uv_repeat_0.zw, draw.uv_xform_emissive);
        var painted = albedo * textureSampleLevel(emissive_map, emissive_sampler, ball, 0.0).xyz;
        if frame.fog.w > 0.0 {
            painted = mix(painted, frame.fog.xyz, fog_amount(input.world));
        }
        return ShadedMain(vec4f(painted * alpha, alpha), input.world, facing, albedo, vec3f(0.0), alpha, 0.0, false, 0.0, 0.0);
    }
    if (flags & 16u) != 0u {
        return ShadedMain(vec4f(albedo * alpha, alpha), input.world, normal, albedo, vec3f(0.0), alpha, 0.0, false, 0.0, 0.0);
    }
    var shaded = albedo;
    var roughness = 0.0;
    var transmission = select(draw.transmission.x, 0.0, solid);
    var thickness = draw.transmission.z;
    if !wireframe {
        let smooth_normal = normal;
        if (flags & 64u) != 0u {
            let n_sample = sample_map_grad(
                normal_map,
                normal_sampler,
                NORMAL_SLOT,
                normal_uv,
                normal_duv_dx,
                normal_duv_dy,
                draw.uv_repeat_1.xy,
                draw.uv_xform_normal,
            ).xyz;
            let second = (flags & 0x40000u) != 0u;
            let tangents = uv_tangents(dp1, dp2, select(duv1, second_duv1, second), select(duv2, second_duv2, second), normal);
            normal = perturb_normal(tangents, normal, n_sample, draw.iridescence.w);
        }
        var metalness = draw.surface.x;
        roughness = draw.surface.y;
        if (flags & 128u) != 0u {
            let r_sample = projected_texel(
                roughness_map,
                roughness_sampler,
                ROUGHNESS_SLOT,
                input,
                roughness_uv,
                roughness_duv_dx,
                roughness_duv_dy,
                grads.dloc_dx,
                grads.dloc_dy,
                draw.uv_repeat_1.zw,
                draw.uv_xform_roughness,
            );
            roughness *= r_sample.y;
            if (flags & 256u) != 0u {
                metalness *= r_sample.z;
            }
        }
        var emissive = draw.emissive.xyz;
        if (flags & 32u) != 0u {
            emissive *= sample_map_grad(
                emissive_map,
                emissive_sampler,
                GLOW_SLOT,
                emissive_uv,
                emissive_duv_dx,
                emissive_duv_dy,
                draw.uv_repeat_0.zw,
                draw.uv_xform_emissive,
            ).xyz;
        }
        emissive += albedo * draw.extra.w;
        var ao = 1.0;
        if (flags & 512u) != 0u {
            let strength = draw.attenuation.w;
            ao = sample_map_grad(
                ao_map,
                ao_sampler,
                AO_SLOT,
                ao_uv,
                ao_duv_dx,
                ao_duv_dy,
                draw.coat.zw,
                draw.uv_xform_ao,
            ).x * strength + (1.0 - strength);
        }
        let receive = (flags & 4u) == 0u;
        var coat = draw.coat.x;
        var coat_roughness = draw.coat.y;
        var coat_normal = normal;
        if (flags & 0x400000u) != 0u {
            coat_normal = smooth_normal;
        }
        var sheen_color = draw.sheen.xyz;
        var sheen_roughness = draw.emissive.w;
        var iridescence = draw.iridescence.x;
        var iridescence_thickness = draw.iridescence.z;
        var anisotropy = draw.aniso.x;
        var anisotropy_direction = draw.aniso.yz;
        var tangent_uvs = 0u;
        var specular = draw.specular;
        var light_map_contrib = vec3f(0.0);
        var has_gradient_map = false;
        if mapped {
            if surface_map_bits(CLEARCOAT_MAP) != 0u {
                coat *= sample_surface(CLEARCOAT_MAP, safe_uv, safe_uv1).x;
            }
            if surface_map_bits(CLEARCOAT_ROUGHNESS_MAP) != 0u {
                coat_roughness *= sample_surface(CLEARCOAT_ROUGHNESS_MAP, safe_uv, safe_uv1).y;
            }
            let coat_bits = surface_map_bits(CLEARCOAT_NORMAL_MAP);
            if coat_bits != 0u {
                let second = (coat_bits & MAP_SECOND_UV) != 0u;
                let tangents = uv_tangents(
                    dp1,
                    dp2,
                    select(duv1, second_duv1, second),
                    select(duv2, second_duv2, second),
                    smooth_normal,
                );
                let sample = sample_surface(CLEARCOAT_NORMAL_MAP, safe_uv, safe_uv1).xyz;
                coat_normal = perturb_normal(tangents, smooth_normal, sample, draw.extra.z);
            }
            if surface_map_bits(SHEEN_COLOR_MAP) != 0u {
                sheen_color *= sample_surface(SHEEN_COLOR_MAP, safe_uv, safe_uv1).xyz;
            }
            if surface_map_bits(SHEEN_ROUGHNESS_MAP) != 0u {
                sheen_roughness *= sample_surface(SHEEN_ROUGHNESS_MAP, safe_uv, safe_uv1).w;
            }
            if surface_map_bits(IRIDESCENCE_MAP) != 0u {
                iridescence *= sample_surface(IRIDESCENCE_MAP, safe_uv, safe_uv1).x;
            }
            if surface_map_bits(IRIDESCENCE_THICKNESS_MAP) != 0u {
                let amount = sample_surface(IRIDESCENCE_THICKNESS_MAP, safe_uv, safe_uv1).y;
                iridescence_thickness = draw.extra.y + (iridescence_thickness - draw.extra.y) * amount;
            }
            tangent_uvs = surface_map_bits(ANISOTROPY_MAP);
            if tangent_uvs != 0u && anisotropy > 0.0 {
                let sample = sample_surface(ANISOTROPY_MAP, safe_uv, safe_uv1).xyz;
                anisotropy *= sample.z;
                let raw = sample.xy * 2.0 - vec2f(1.0);
                let turn = normalize_or(vec3f(raw, 0.0), vec3f(1.0, 0.0, 0.0)).xy;
                anisotropy_direction = vec2f(
                    anisotropy_direction.x * turn.x - anisotropy_direction.y * turn.y,
                    anisotropy_direction.x * turn.y + anisotropy_direction.y * turn.x,
                );
            }
            if surface_map_bits(TRANSMISSION_MAP) != 0u {
                transmission *= sample_surface(TRANSMISSION_MAP, safe_uv, safe_uv1).x;
            }
            if surface_map_bits(THICKNESS_MAP) != 0u {
                thickness *= sample_surface(THICKNESS_MAP, safe_uv, safe_uv1).y;
            }
            if surface_map_bits(SPECULAR_MAP) != 0u {
                specular.w *= sample_surface(SPECULAR_MAP, safe_uv, safe_uv1).w;
            }
            if surface_map_bits(SPECULAR_COLOR_MAP) != 0u {
                specular = vec4f(specular.xyz * sample_surface(SPECULAR_COLOR_MAP, safe_uv, safe_uv1).xyz, specular.w);
            }
            if surface_map_bits(LIGHT_MAP) != 0u {
                light_map_contrib = sample_surface(LIGHT_MAP, safe_uv, safe_uv1).xyz * draw.extra_params.x;
            }
            has_gradient_map = surface_map_bits(GRADIENT_MAP) != 0u;
        }
        if SURFACE_HOOKED {
            let given = Surface(albedo, alpha, roughness, metalness, emissive, normal);
            let s = surface_hook(input, smooth_normal, !back, given);
            albedo = s.albedo;
            alpha = s.alpha;
            roughness = s.roughness;
            metalness = s.metalness;
            emissive = s.emissive;
            if alpha <= 0.0 || (draw.flags.x == 2u && alpha < draw.surface.z) {
                discard;
            }
            if draw.flags.x != 0u {
                alpha = 1.0;
            }
            let hooked_normal = normalize_or(s.normal, normal);
            if all(coat_normal == normal) {
                coat_normal = hooked_normal;
            }
            normal = hooked_normal;
        }
        var layers = dielectric_layers(specular.xyz, specular.w, coat_normal);
        if anisotropy > 0.0 && (tangent_uvs != 0u || (flags & 0x800000u) != 0u) {
            let second = (tangent_uvs & MAP_SECOND_UV) != 0u;
            let tangents = uv_tangents(
                dp1,
                dp2,
                select(duv1, second_duv1, second),
                select(duv2, second_duv2, second),
                normal,
            );
            layers.tangent = tangents.tangent;
            layers.bitangent = tangents.bitangent;
            layers.has_tangents = tangents.valid;
        }
        let split_coat = coat > 0.0 && any(coat_normal != normal);
        layers.coat_specular = select(1.0, 0.0, split_coat);
        shaded = shade(
            input.world,
            normal,
            albedo,
            metalness,
            roughness,
            coat,
            coat_roughness,
            draw.sheen.w,
            sheen_color,
            sheen_roughness,
            (flags >> 12u) & 31u,
            anisotropy,
            anisotropy_direction.x,
            anisotropy_direction.y,
            iridescence,
            draw.iridescence.y,
            iridescence_thickness,
            emissive,
            ao,
            receive,
            transmission,
            layers,
            light_map_contrib,
            has_gradient_map,
        );
        if split_coat {
            shaded += shade(
                input.world,
                coat_normal,
                vec3f(0.0),
                0.0,
                roughness,
                coat,
                coat_roughness,
                0.0,
                vec3f(0.0),
                1.0,
                0u,
                0.0,
                1.0,
                0.0,
                0.0,
                1.0,
                0.0,
                vec3f(0.0),
                ao,
                receive,
                transmission,
                dielectric_layers(vec3f(0.0), 0.0, coat_normal),
                vec3f(0.0),
                false,
            );
        }
        shaded += subsurface_light(input.world, normal, albedo, metalness, transmission, thickness);
    }
    var fogged = shaded;
    if frame.fog.w > 0.0 {
        fogged = mix(shaded, frame.fog.xyz, fog_amount(input.world));
    }
    return ShadedMain(
        vec4f(fogged * alpha, alpha),
        input.world,
        normal,
        albedo,
        shaded,
        alpha,
        roughness,
        draw.transmission.x > 0.0 && !wireframe,
        transmission,
        thickness,
    );
}

fn focus_layer(alpha: f32, seen: vec4f, lens: vec4f) -> vec4f {
    let distance = select(seen.w, lens.z + seen.z * lens.w, lens.w > 0.0);
    let blur = clamp(abs(distance - lens.x) * lens.y / max(distance, 1e-4), 0.0, 1.0);
    return vec4f(blur * alpha, alpha / distance, 1.0, alpha);
}

fn sample_behind(m: ShadedMain, view: vec3f, facing: vec3f, ior: f32) -> vec4f {
    let exit = m.world + refract(-view, facing, 1.0 / ior) * m.thickness;
    var clip = frame.view_projection * vec4f(exit, 1.0);
    if clip.w <= 0.0 {
        clip = frame.view_projection * vec4f(m.world, 1.0);
    }
    let uv = clamp(vec2f(clip.x / clip.w * 0.5 + 0.5, 0.5 - clip.y / clip.w * 0.5), vec2f(0.0), vec2f(1.0));
    let level = m.roughness * (f32(textureNumLevels(transmission_map)) - 1.0);
    return textureSampleLevel(transmission_map, transmission_sampler, uv, level);
}

fn refractive_fragment(m: ShadedMain) -> vec4f {
    let view = normalize_or(frame.eye.xyz - m.world, vec3f(0.0, 0.0, 1.0));
    let facing = select(-m.normal, m.normal, dot(m.normal, view) >= 0.0);
    let ior = draw.transmission.y;
    var behind = sample_behind(m, view, facing, ior);
    if draw.extra.x > 0.0 {
        let half_spread = (ior - 1.0) * 0.025 * draw.extra.x;
        let red = sample_behind(m, view, facing, ior - half_spread);
        let blue = sample_behind(m, view, facing, ior + half_spread);
        behind = vec4f(red.x, behind.y, blue.z, (red.w + behind.w + blue.w) / 3.0);
    }
    let tint = exp(log(max(draw.attenuation.xyz, vec3f(1e-4))) * (m.thickness * draw.transmission.w)) * m.albedo;
    let transmission = m.transmission;
    var straight = m.shaded + transmission * behind.xyz * tint;
    if frame.fog.w > 0.0 {
        straight = mix(straight, frame.fog.xyz, fog_amount(m.world));
    }
    let coverage = 1.0 - transmission * (1.0 - behind.w);
    let glow = clamp(max(straight.x, max(straight.y, straight.z)), 0.0, 1.0) * (1.0 - coverage);
    return vec4f(straight * m.alpha, m.alpha * (coverage + glow));
}

fn apply_dither(color: vec4f, frag_pos: vec4f) -> vec4f {
    if draw.extra_clip_info.y == 0u {
        return color;
    }
    let n = (fract(52.9829189 * fract(dot(frag_pos.xy, vec2f(0.06711056, 0.00583715)))) - 0.5) / 255.0;
    return vec4f(max(color.rgb + vec3f(n), vec3f(0.0)), color.a);
}

fn widened(input: VertexOutOpaqueNoCoat) -> VertexOut {
    var out: VertexOut;
    out.clip = input.clip;
    out.world = input.world;
    out.normal = input.normal;
    out.uv = input.uv;
    out.color = input.color;
    return out;
}

@fragment
fn fs_solid(input: VertexOutOpaqueNoCoat, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    return shade_surface(widened(input), front_facing, uv_grads_basic(input.uv), true).out;
}

@fragment
fn fs_main(input: VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    return apply_dither(shade_main(input, front_facing, grads).out, input.clip);
}

@fragment
fn fs_main_focus(input: VertexOut, @builtin(front_facing) front_facing: bool) -> SceneFocusOut {
    let grads = uv_grads_full(input);
    let out = apply_dither(shade_main(input, front_facing, grads).out, input.clip);
    // why: DirectX hands the fragment position's w over as it is, where Metal and Vulkan give its reciprocal.
    let seen = frame.view_projection * vec4f(input.world, 1.0);
    return SceneFocusOut(out, focus_layer(out.w, seen, frame.lens));
}

@fragment
fn fs_transparent_focus(input: VertexOut) -> SceneFocusOut {
    let grads = uv_grads_full(input);
    if clipped_by_scene(input.world) {
        discard;
    }
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    let out = shade_transparent(input, normal, grads);
    // why: DirectX hands the fragment position's w over as it is, where Metal and Vulkan give its reciprocal.
    let seen = frame.view_projection * vec4f(input.world, 1.0);
    return SceneFocusOut(out, focus_layer(out.w, seen, frame.lens));
}

@fragment
fn fs_transparent_focus_unclipped(input: VertexOut) -> SceneFocusOut {
    let grads = uv_grads_full(input);
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    let out = shade_transparent(input, normal, grads);
    // why: DirectX hands the fragment position's w over as it is, where Metal and Vulkan give its reciprocal.
    let seen = frame.view_projection * vec4f(input.world, 1.0);
    return SceneFocusOut(out, focus_layer(out.w, seen, frame.lens));
}

@fragment
fn fs_transparent_double_focus(input: VertexOut, @builtin(front_facing) front_facing: bool) -> SceneFocusOut {
    let grads = uv_grads_full(input);
    if clipped_by_scene(input.world) {
        discard;
    }
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    let out = shade_transparent(input, normal, grads);
    // why: DirectX hands the fragment position's w over as it is, where Metal and Vulkan give its reciprocal.
    let seen = frame.view_projection * vec4f(input.world, 1.0);
    return SceneFocusOut(out, focus_layer(out.w, seen, frame.lens));
}

@fragment
fn fs_transparent_double_focus_unclipped(input: VertexOut, @builtin(front_facing) front_facing: bool) -> SceneFocusOut {
    let grads = uv_grads_full(input);
    let mirrored = (draw.flags.w & 2u) != 0u;
    var normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    if front_facing == mirrored {
        normal = -normal;
    }
    let out = shade_transparent(input, normal, grads);
    // why: DirectX hands the fragment position's w over as it is, where Metal and Vulkan give its reciprocal.
    let seen = frame.view_projection * vec4f(input.world, 1.0);
    return SceneFocusOut(out, focus_layer(out.w, seen, frame.lens));
}

@fragment
fn fs_refractive(input: VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    let m = shade_main(input, front_facing, grads);
    if m.refractive {
        return refractive_fragment(m);
    }
    return m.out;
}

@fragment
fn fs_refractive_focus(input: VertexOut, @builtin(front_facing) front_facing: bool) -> SceneFocusOut {
    let grads = uv_grads_full(input);
    let m = shade_main(input, front_facing, grads);
    let color = select(m.out, refractive_fragment(m), m.refractive);
    // why: DirectX hands the fragment position's w over as it is, where Metal and Vulkan give its reciprocal.
    let seen = frame.view_projection * vec4f(input.world, 1.0);
    return SceneFocusOut(color, focus_layer(m.out.w, seen, frame.lens));
}

@fragment
fn fs_reflector(input: VertexOut) -> @location(0) vec4f {
    let normal = normalize_or(input.normal, vec3f(0.0, 1.0, 0.0));
    let view = normalize_or(frame.eye.xyz - input.world, vec3f(0.0, 0.0, 1.0));
    let nv = clamp(dot(normal, view), 0.0, 1.0);
    let fresnel_term = pow(1.0 - nv, 5.0);
    let strength = clamp(draw.transmission.x * (1.0 + draw.transmission.y * fresnel_term), 0.0, 1.0);
    let clip = frame.view_projection * vec4f(input.world, 1.0);
    if clip.w <= 0.0 || strength <= 0.0 {
        discard;
    }
    let uv = clamp(vec2f(clip.x / clip.w * 0.5 + 0.5, 0.5 - clip.y / clip.w * 0.5), vec2f(0.0), vec2f(1.0));
    let level = draw.surface.y * (f32(textureNumLevels(transmission_map)) - 1.0);
    let sample = textureSampleLevel(transmission_map, transmission_sampler, uv, level);
    let alpha = sample.w * strength;
    if alpha <= 0.0 {
        discard;
    }
    return vec4f(sample.xyz * draw.color.xyz * strength, alpha);
}

@fragment
fn fs_contact(input: VertexOut) -> @location(0) vec4f {
    let alpha = textureSampleLevel(transmission_map, transmission_sampler, input.uv, 0.0).x * draw.color.w;
    if alpha <= 0.0 {
        discard;
    }
    var rgb = draw.color.xyz;
    if frame.fog.w > 0.0 {
        rgb = mix(rgb, frame.fog.xyz, fog_amount(input.world));
    }
    return vec4f(rgb * alpha, alpha);
}

fn view_distance(stored: f32) -> f32 {
    let near = frame.depth_range.x;
    let far = frame.depth_range.y;
    let d = clamp(stored, 0.0, 1.0);
    if frame.depth_range.z > 0.5 {
        return near + d * (far - near);
    }
    return near * far / max(far - d * (far - near), 1e-6);
}

fn soft_step(stored: f32, at: f32) -> f32 {
    let t = clamp((view_distance(stored) - at) / draw.extra_params.y, 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn soft_fade_ms(clip: vec4f, mask: u32) -> f32 {
    let at = view_distance(clip.z);
    var sum = 0.0;
    var count = 0.0;
    for (var i = 0u; i < textureNumSamples(soft_depth_ms); i++) {
        let stored = textureLoad(soft_depth_ms, vec2i(clip.xy), i32(i));
        if ((mask >> i) & 1u) == 1u && stored > clip.z {
            sum += soft_step(stored, at);
            count += 1.0;
        }
    }
    return sum / max(count, 1.0);
}

fn soft_fade(clip: vec4f) -> f32 {
    return soft_step(textureLoad(soft_depth, vec2i(clip.xy), 0), view_distance(clip.z));
}

fn soft_focus(out: vec4f, world: vec3f) -> SceneFocusOut {
    // why: DirectX hands the fragment position's w over as it is, where Metal and Vulkan give its reciprocal.
    let seen = frame.view_projection * vec4f(world, 1.0);
    return SceneFocusOut(out, focus_layer(out.w, seen, frame.lens));
}

@fragment
fn fs_soft(input: VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    return apply_dither(shade_main(input, front_facing, grads).out, input.clip) * soft_fade(input.clip);
}

@fragment
fn fs_soft_ms(
    input: VertexOut,
    @builtin(front_facing) front_facing: bool,
    @builtin(sample_mask) mask: u32,
) -> @location(0) vec4f {
    let grads = uv_grads_full(input);
    return apply_dither(shade_main(input, front_facing, grads).out, input.clip) * soft_fade_ms(input.clip, mask);
}

@fragment
fn fs_soft_focus(input: VertexOut, @builtin(front_facing) front_facing: bool) -> SceneFocusOut {
    let grads = uv_grads_full(input);
    let color = apply_dither(shade_main(input, front_facing, grads).out, input.clip);
    return soft_focus(color * soft_fade(input.clip), input.world);
}

@fragment
fn fs_soft_focus_ms(
    input: VertexOut,
    @builtin(front_facing) front_facing: bool,
    @builtin(sample_mask) mask: u32,
) -> SceneFocusOut {
    let grads = uv_grads_full(input);
    let color = apply_dither(shade_main(input, front_facing, grads).out, input.clip);
    return soft_focus(color * soft_fade_ms(input.clip, mask), input.world);
}
