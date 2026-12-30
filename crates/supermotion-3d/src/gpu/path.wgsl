const PI: f32 = 3.14159265358979323846;
const TAU: f32 = 6.28318530717958647692;
const EDGE: f32 = 1e-6;
const SMOOTH_GLASS: f32 = 0.05;
const ATTENUATION_FLOOR: f32 = 1e-4;
const MAX_PATH_BOUNCES: u32 = 16u;
// why: 64 entries halve per-thread local stack on GPU SMs and exceed the SAH+median BVH depth ceiling.
const BVH_STACK_CAP: u32 = 64u;

const ENV_NONE: u32 = 0u;
const ENV_STUDIO: u32 = 1u;
const ENV_SUNSET: u32 = 2u;
const ENV_NIGHT: u32 = 3u;

const LIGHT_SUN: u32 = 0u;
const LIGHT_POINT: u32 = 1u;
const LIGHT_SPOT: u32 = 2u;
const LIGHT_RECT: u32 = 3u;

const ALPHA_OPAQUE: u32 = 0u;
const ALPHA_MASK: u32 = 1u;
const ALPHA_BLEND: u32 = 2u;

const WRAP_REPEAT: u32 = 0u;
const WRAP_CLAMP: u32 = 1u;
const WRAP_MIRROR: u32 = 2u;

const MAT_FLAG_DOUBLE_SIDED: u32 = 1u;
const MAT_FLAG_UNLIT: u32 = 2u;
const MAT_FLAG_HAS_CLIP: u32 = 4u;
const MAT_FLAG_SOLID: u32 = 8u;
const MAT_FLAG_OPAQUE_BLOCKER: u32 = 16u;

const PARAM_FLAG_ORTHO: u32 = 1u;
const PARAM_FLAG_HAS_BVH: u32 = 2u;
const PARAM_FLAG_SHADOW_ANY_OPAQUE: u32 = 4u;
const PARAM_FLAG_SHADOW_ANY_ALL: u32 = 8u;
const PARAM_FLAG_DENOISE: u32 = 16u;

const ARRIVAL_CAMERA: u32 = 0u;
const ARRIVAL_SCATTER: u32 = 1u;
const ARRIVAL_MIRROR: u32 = 2u;
const ARRIVAL_BENT: u32 = 3u;

const PASS_STRAIGHT: u32 = 0u;
const PASS_SCATTERED: u32 = 1u;
const PASS_TURNED: u32 = 2u;

struct PathParams {
    width: u32,
    height: u32,
    row_offset: u32,
    row_count: u32,
    start_sample: u32,
    sample_count: u32,
    bounces: u32,
    seed: u32,
    light_count: u32,
    hemisphere_count: u32,
    env_kind: u32,
    has_background: u32,
    env_intensity: f32,
    env_cos: f32,
    env_sin: f32,
    flags: u32,
    eye: vec4<f32>,
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    spread_near_far: vec4<f32>,
    focus_radius_aperture: vec4<f32>,
    background: vec4<f32>,
    ambient: vec4<f32>,
    env_meta: vec4<u32>,
    bg_params: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_disc: vec4<f32>,
    fog_color: vec4<f32>,
    fog_params: vec4<f32>,
}

struct BvhNode {
    low: vec3<f32>,
    first: u32,
    high: vec3<f32>,
    count: u32,
}

struct BvhTri {
    a: vec3<f32>,
    tri_idx: u32,
    ab: vec3<f32>,
    pad0: u32,
    ac: vec3<f32>,
    pad1: u32,
}

struct Face {
    v0: u32,
    v1: u32,
    v2: u32,
    material: u32,
}

struct Vertex {
    position: vec4<f32>,
    normal: vec4<f32>,
    color: vec4<f32>,
    uv_uv1: vec4<f32>,
}

struct TexSlot {
    rect_info: vec4<u32>,
    uv_flags: vec4<u32>,
    xform: vec4<f32>,
    rot_scale: vec4<f32>,
}

struct Material {
    color: vec4<f32>,
    emissive: vec4<f32>,
    specular_color: vec4<f32>,
    attenuation_color: vec4<f32>,
    sheen_color: vec4<f32>,
    clip_plane: vec4<f32>,
    pbr0: vec4<f32>,
    pbr1: vec4<f32>,
    coat_sheen: vec4<f32>,
    flags_alpha: vec4<u32>,
    alpha_cutoff: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    base_tex: TexSlot,
    normal_tex: TexSlot,
    roughness_tex: TexSlot,
    emissive_tex: TexSlot,
}

struct Light {
    position: vec4<f32>,
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    radiance: vec4<f32>,
    params: vec4<f32>,
    cone_distance: vec4<f32>,
    kind_shadow: vec4<u32>,
}

struct Hemisphere {
    up: vec4<f32>,
    sky: vec4<f32>,
    ground: vec4<f32>,
}

struct Ray {
    origin: vec3<f32>,
    direction: vec3<f32>,
}

struct Leg {
    ray: Ray,
    near: f32,
    reach: f32,
    valid: bool,
}

struct Hit {
    triangle: u32,
    t: f32,
    u: f32,
    v: f32,
    found: bool,
}

struct Point {
    position: vec3<f32>,
    geometric: vec3<f32>,
    normal: vec3<f32>,
    view: vec3<f32>,
    emissive: vec3<f32>,
    diffuse: vec3<f32>,
    f0: vec3<f32>,
    f90: f32,
    roughness: f32,
    mat_idx: u32,
    t: f32,
    faded: bool,
    back: bool,
    solid: bool,
    transmission: f32,
    tint: vec3<f32>,
    triangle: u32,
    coat: f32,
    coat_alpha: f32,
    coat_normal: vec3<f32>,
    sheen: Vec3Wrap,
    sheen_color: f32,
    sheen_inv_alpha: f32,
    frost: f32,
    valid: bool,
}

struct Vec3Wrap {
    v: vec3<f32>,
}

struct Reflected {
    specular: vec3<f32>,
    diffuse: vec3<f32>,
    density: f32,
}

struct Bounce {
    ray: Ray,
    weight: vec3<f32>,
    matte: vec3<f32>,
    density: f32,
    valid: bool,
}

struct PassResult {
    kind: u32,
    ray: Ray,
    tint: vec3<f32>,
    crossed: bool,
}

struct GuideSample {
    albedo: vec3<f32>,
    depth: f32,
    normal: vec3<f32>,
    has_surface: f32,
}

@group(0) @binding(0) var<uniform> params: PathParams;
@group(0) @binding(1) var<storage, read> bvh_nodes: array<BvhNode>;
@group(0) @binding(2) var<storage, read> bvh_tris: array<BvhTri>;
@group(0) @binding(3) var<storage, read> faces: array<Face>;
@group(0) @binding(4) var<storage, read> vertices: array<Vertex>;
@group(0) @binding(5) var<storage, read> materials: array<Material>;
@group(0) @binding(6) var<storage, read> lights: array<Light>;
@group(0) @binding(7) var<storage, read> hemispheres: array<Hemisphere>;
@group(0) @binding(8) var<storage, read_write> accum: array<vec4<f32>>;

@group(1) @binding(0) var tex_atlas: texture_2d<f32>;
@group(1) @binding(1) var env_tex: texture_2d<f32>;

// why: WGSL core lacks 64-bit integers, so the CPU u64 RNG state is emulated as (low, high) u32 limbs.
fn u64_add(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let lo = a.x + b.x;
    let carry = select(0u, 1u, lo < a.x);
    return vec2<u32>(lo, a.y + b.y + carry);
}

fn u64_xor(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    return vec2<u32>(a.x ^ b.x, a.y ^ b.y);
}

fn u64_shr(a: vec2<u32>, shift: u32) -> vec2<u32> {
    if (shift == 0u) {
        return a;
    }
    if (shift >= 32u) {
        return vec2<u32>(a.y >> (shift - 32u), 0u);
    }
    return vec2<u32>((a.x >> shift) | (a.y << (32u - shift)), a.y >> shift);
}

fn mul32_wide(a: u32, b: u32) -> vec2<u32> {
    let a0 = a & 0xffffu;
    let a1 = a >> 16u;
    let b0 = b & 0xffffu;
    let b1 = b >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 16u) + (p01 & 0xffffu) + (p10 & 0xffffu);
    let lo = (p00 & 0xffffu) | (mid << 16u);
    let hi = p11 + (p01 >> 16u) + (p10 >> 16u) + (mid >> 16u);
    return vec2<u32>(lo, hi);
}

fn u64_mul(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let p = mul32_wide(a.x, b.x);
    let hi = p.y + a.x * b.y + a.y * b.x;
    return vec2<u32>(p.x, hi);
}

fn rng_mix(value: vec2<u32>) -> vec2<u32> {
    let m1 = vec2<u32>(0x1CE4E5B9u, 0xBF58476Du);
    let m2 = vec2<u32>(0x133111EBu, 0x94D049BBu);
    var v = u64_mul(u64_xor(value, u64_shr(value, 30u)), m1);
    v = u64_mul(u64_xor(v, u64_shr(v, 27u)), m2);
    return u64_xor(v, u64_shr(v, 31u));
}

fn rng_new(seed: u32, pixel: u32, sample_idx: u32) -> vec2<u32> {
    let s = rng_mix(vec2<u32>(seed, 0u));
    return rng_mix(u64_xor(s, vec2<u32>(sample_idx, pixel)));
}

fn rng_next(state: ptr<function, vec2<u32>>) -> f32 {
    let inc = vec2<u32>(0x7F4A7C15u, 0x9E3779B9u);
    *state = u64_add(*state, inc);
    let mixed = rng_mix(*state);
    let top24 = mixed.y >> 8u;
    return f32(top24) * (1.0 / 16777216.0);
}

fn safe_normalize(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let len2 = dot(v, v);
    if (len2 > 1e-30 && len2 < 1e30) {
        return v * inverseSqrt(len2);
    }
    return fallback;
}

fn try_normalize(v: vec3<f32>) -> vec4<f32> {
    let len2 = dot(v, v);
    if (len2 > 1e-30 && len2 < 1e30) {
        return vec4<f32>(v * inverseSqrt(len2), 1.0);
    }
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}

fn any_orthonormal_vector(n: vec3<f32>) -> vec3<f32> {
    let sign = select(1.0, -1.0, (bitcast<u32>(n.z) & 0x80000000u) != 0u);
    let a = -1.0 / (sign + n.z);
    let b = n.x * n.y * a;
    return vec3<f32>(b, sign + n.y * n.y * a, -n.y);
}

fn around(axis: vec3<f32>, cosine: f32, turn: f32) -> vec3<f32> {
    let tangent = any_orthonormal_vector(axis);
    let sine = sqrt(max(1.0 - cosine * cosine, 0.0));
    return (tangent * cos(turn) + cross(axis, tangent) * sin(turn)) * sine + axis * cosine;
}

fn ggx_cosine(alpha: f32, u: f32) -> f32 {
    return sqrt((1.0 - u) / (1.0 + (alpha * alpha - 1.0) * u));
}

fn luminance(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn max3(v: vec3<f32>) -> f32 {
    return max(v.x, max(v.y, v.z));
}

fn min3(v: vec3<f32>) -> f32 {
    return min(v.x, min(v.y, v.z));
}

fn pow5(x: f32) -> f32 {
    let t = clamp(x, 0.0, 1.0);
    let t2 = t * t;
    return t2 * t2 * t;
}

fn smoothstep_range(edge0: f32, edge1: f32, value: f32) -> f32 {
    let denom = edge1 - edge0;
    if (abs(denom) < 1e-20) {
        return select(0.0, 1.0, value >= edge1);
    }
    let t = clamp((value - edge0) / denom, 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn power_weight(chosen: f32, other: f32) -> f32 {
    let c2 = chosen * chosen;
    return c2 / max(c2 + other * other, 1e-20);
}

fn ggx(nh: f32, alpha2: f32) -> f32 {
    let denom = nh * nh * (alpha2 - 1.0) + 1.0;
    return alpha2 / max(PI * denom * denom, 1e-7);
}

fn smith(nl: f32, nv: f32, alpha2: f32) -> f32 {
    let lambda_v = nl * sqrt(nv * nv * (1.0 - alpha2) + alpha2);
    let lambda_l = nv * sqrt(nl * nl * (1.0 - alpha2) + alpha2);
    return 0.5 / max(lambda_v + lambda_l, 1e-7);
}

fn env_brdf(roughness: f32, nv: f32) -> vec2<f32> {
    let r = vec4<f32>(-1.0, -0.0275, -0.572, 0.022) * roughness + vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    return vec2<f32>(-1.04 * a004 + r.z, 1.04 * a004 + r.w);
}

fn charlie_d(nh: f32, inv_alpha: f32) -> f32 {
    let cos2h = nh * nh;
    let sin2h = max(1.0 - cos2h, 0.0078125);
    return (2.0 + inv_alpha) * pow(sin2h, inv_alpha * 0.5) / (2.0 * PI);
}

fn sheen_vis(nl: f32, nv: f32) -> f32 {
    return 1.0 / (4.0 * max(nl + nv - nl * nv, 0.1));
}

fn face_normal(a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    return safe_normalize(cross(b - a, c - a), vec3<f32>(0.0, 1.0, 0.0));
}

fn material_f0(mat: Material) -> vec3<f32> {
    let ior = mat.pbr0.w;
    let r = (ior - 1.0) / (ior + 1.0);
    return vec3<f32>(r * r);
}

fn attenuation(mat: Material, thickness: f32) -> vec3<f32> {
    let ratio = mat.attenuation_color.w;
    let scale = thickness * ratio;
    if (scale == 0.0) {
        return vec3<f32>(1.0);
    }
    let col = max(mat.attenuation_color.xyz, vec3<f32>(ATTENUATION_FLOOR));
    return exp(log(col) * scale);
}

fn wrap_nearest_coord(coord: f32, size: u32, mode: u32) -> i32 {
    var u = 0.0;
    if (mode == WRAP_REPEAT) {
        let frac = coord - floor(coord);
        u = select(frac, 0.0, frac >= 1.0);
    } else if (mode == WRAP_CLAMP) {
        u = clamp(coord, 0.0, 1.0);
    } else {
        let period = coord - floor(coord * 0.5) * 2.0;
        u = select(2.0 - period, period, period <= 1.0);
    }
    return min(i32(floor(u * f32(size))), i32(size) - 1);
}

fn wrap_linear_coord(coord: f32, size: u32, mode: u32) -> vec3<f32> {
    let size_i = i32(size);
    let size_f = f32(size);
    if (mode == WRAP_REPEAT) {
        let frac = coord - floor(coord);
        let u = select(frac, 0.0, frac >= 1.0);
        let pos = u * size_f - 0.5;
        let base = floor(pos);
        let i0 = i32(base);
        var i0w = i0;
        if (i0w < 0) {
            i0w = size_i - 1;
        } else if (i0w >= size_i) {
            i0w = 0;
        }
        var i1w = i0 + 1;
        if (i1w < 0) {
            i1w = size_i - 1;
        } else if (i1w >= size_i) {
            i1w = 0;
        }
        return vec3<f32>(f32(i0w), f32(i1w), pos - base);
    }
    if (mode == WRAP_CLAMP) {
        let pos = clamp(coord, 0.0, 1.0) * size_f - 0.5;
        let base = floor(pos);
        let i0 = i32(base);
        let max_i = size_i - 1;
        return vec3<f32>(f32(clamp(i0, 0, max_i)), f32(clamp(i0 + 1, 0, max_i)), pos - base);
    }
    let period_f = coord - floor(coord * 0.5) * 2.0;
    let pos = period_f * size_f - 0.5;
    let base = floor(pos);
    let i0 = i32(base);
    let p2 = size_i * 2;
    let w0 = ((i0 % p2) + p2) % p2;
    let w1 = (((i0 + 1) % p2) + p2) % p2;
    let m0 = select(p2 - 1 - w0, w0, w0 < size_i);
    let m1 = select(p2 - 1 - w1, w1, w1 < size_i);
    return vec3<f32>(f32(m0), f32(m1), pos - base);
}

fn transform_uv(slot: TexSlot, uv_in: vec2<f32>) -> vec2<f32> {
    let flip_y = (slot.uv_flags.w & 2u) != 0u;
    let raw_v = select(0.0, uv_in.y, abs(uv_in.y) < 1e30);
    let v_coord = select(raw_v, 1.0 - raw_v, flip_y);
    let u = select(0.0, uv_in.x * slot.xform.x, abs(uv_in.x) < 1e30);
    let v = v_coord * slot.xform.y;
    let c = slot.rot_scale.x;
    let s = slot.rot_scale.y;
    return vec2<f32>(u * c - v * s + slot.xform.z, u * s + v * c + slot.xform.w);
}

fn sample_tex_slot(slot: TexSlot, uv0: vec2<f32>, uv1: vec2<f32>) -> vec4<f32> {
    let uv_in = select(uv1, uv0, slot.uv_flags.x == 0u);
    let uv = transform_uv(slot, uv_in);
    let ox = i32(slot.rect_info.x);
    let oy = i32(slot.rect_info.y);
    let tw = slot.rect_info.z;
    let th = slot.rect_info.w;
    let nearest = (slot.uv_flags.w & 1u) != 0u;
    if (nearest) {
        let tx = wrap_nearest_coord(uv.x, tw, slot.uv_flags.y);
        let ty = wrap_nearest_coord(uv.y, th, slot.uv_flags.z);
        return textureLoad(tex_atlas, vec2<i32>(ox + tx, oy + ty), 0);
    }
    let wx = wrap_linear_coord(uv.x, tw, slot.uv_flags.y);
    let wy = wrap_linear_coord(uv.y, th, slot.uv_flags.z);
    let x0 = ox + i32(wx.x);
    let x1 = ox + i32(wx.y);
    let y0 = oy + i32(wy.x);
    let y1 = oy + i32(wy.y);
    let c00 = textureLoad(tex_atlas, vec2<i32>(x0, y0), 0);
    let c10 = textureLoad(tex_atlas, vec2<i32>(x1, y0), 0);
    let c01 = textureLoad(tex_atlas, vec2<i32>(x0, y1), 0);
    let c11 = textureLoad(tex_atlas, vec2<i32>(x1, y1), 0);
    return mix(mix(c00, c10, wx.z), mix(c01, c11, wx.z), wy.z);
}

fn perturb_normal_tri(
    p0: vec3<f32>,
    p1: vec3<f32>,
    p2: vec3<f32>,
    uv0: vec2<f32>,
    uv1: vec2<f32>,
    uv2: vec2<f32>,
    normal: vec3<f32>,
    map_sample: vec3<f32>,
    scale: f32,
) -> vec3<f32> {
    let dp1 = p1 - p0;
    let dp2 = p2 - p0;
    let duv1 = uv1 - uv0;
    let duv2 = uv2 - uv0;
    let det = duv1.x * duv2.y - duv1.y * duv2.x;
    if (abs(det) < 1e-12) {
        return normal;
    }
    let inv_det = 1.0 / det;
    let raw_t = (dp1 * duv2.y - dp2 * duv1.y) * inv_det;
    let raw_b = (dp2 * duv1.x - dp1 * duv2.x) * inv_det;
    let tn = try_normalize(raw_t - normal * dot(normal, raw_t));
    let t = select(vec3<f32>(1.0, 0.0, 0.0), tn.xyz, tn.w > 0.0);
    let sign = select(1.0, -1.0, dot(cross(normal, t), raw_b) > 0.0);
    let b = cross(normal, t) * sign;
    let ts = (map_sample * 2.0 - vec3<f32>(1.0)) * vec3<f32>(scale, scale, 1.0);
    return safe_normalize(t * ts.x + b * ts.y + normal * ts.z, normal);
}

fn sample_env_map_mip(u: f32, v: f32, mip: i32) -> vec3<f32> {
    let dims = textureDimensions(env_tex, mip);
    let wx = wrap_linear_coord(u, dims.x, WRAP_REPEAT);
    let wy = wrap_linear_coord(v, dims.y, WRAP_CLAMP);
    let x0 = i32(wx.x);
    let x1 = i32(wx.y);
    let y0 = i32(wy.x);
    let y1 = i32(wy.y);
    let c00 = textureLoad(env_tex, vec2<i32>(x0, y0), mip).xyz;
    let c10 = textureLoad(env_tex, vec2<i32>(x1, y0), mip).xyz;
    let c01 = textureLoad(env_tex, vec2<i32>(x0, y1), mip).xyz;
    let c11 = textureLoad(env_tex, vec2<i32>(x1, y1), mip).xyz;
    return mix(mix(c00, c10, wx.z), mix(c01, c11, wx.z), wy.z);
}

fn sample_env_map(direction: vec3<f32>) -> vec3<f32> {
    let u = atan2(direction.z, direction.x) / TAU + 0.5;
    let v = acos(clamp(direction.y, -1.0, 1.0)) / PI;
    return sample_env_map_mip(u, v, 0);
}

fn sample_env_map_level(direction: vec3<f32>, level_in: f32) -> vec3<f32> {
    let u = atan2(direction.z, direction.x) / TAU + 0.5;
    let v = acos(clamp(direction.y, -1.0, 1.0)) / PI;
    let max_level = params.bg_params.w;
    let level = clamp(level_in, 0.0, max_level);
    let low = floor(level);
    let mip_low = i32(low);
    let color = sample_env_map_mip(u, v, mip_low);
    if (low >= max_level) {
        return color;
    }
    let frac = level - low;
    if (frac <= 0.0) {
        return color;
    }
    return mix(color, sample_env_map_mip(u, v, mip_low + 1), frac);
}

fn sun_disc_radiance_rough(direction: vec3<f32>, roughness: f32) -> vec3<f32> {
    let inner_cos = params.sun_dir.w;
    let outer_cos = params.sun_disc.w;
    if (inner_cos <= outer_cos) {
        return vec3<f32>(0.0);
    }
    let r = clamp(roughness, 0.0, 1.0);
    let r2 = r * r;
    if (r2 <= 1.0e-4) {
        return params.sun_disc.xyz * smoothstep_range(outer_cos, inner_cos, dot(direction, params.sun_dir.xyz));
    }
    let outer_angle = acos(clamp(outer_cos, -1.0, 1.0));
    let inner_angle = acos(clamp(inner_cos, -1.0, 1.0));
    let spread = r2 * 0.65;
    let wide_outer = min(outer_angle + spread, PI);
    let wide_inner = max(inner_angle - spread * 0.25, 0.0);
    let e0 = cos(wide_outer);
    let e1 = cos(wide_inner);
    let lobe = smoothstep_range(e0, e1, dot(direction, params.sun_dir.xyz));
    let energy = (1.0 - outer_cos) / max(1.0 - e0, 1.0e-6);
    return params.sun_disc.xyz * lobe * min(energy, 1.0);
}

fn sun_disc_radiance(direction: vec3<f32>) -> vec3<f32> {
    return sun_disc_radiance_rough(direction, 0.0);
}

fn rotate_env(d: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        d.x * params.env_cos - d.z * params.env_sin,
        d.y,
        d.x * params.env_sin + d.z * params.env_cos,
    );
}

fn rotate_bg(d: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        d.x * params.bg_params.x - d.z * params.bg_params.y,
        d.y,
        d.x * params.bg_params.y + d.z * params.bg_params.x,
    );
}

fn softbox(direction: vec3<f32>, center: vec3<f32>, ref_up: vec3<f32>, hu: f32, hv: f32, blur: f32) -> f32 {
    let axis = safe_normalize(center, vec3<f32>(0.0, 1.0, 0.0));
    let right = safe_normalize(cross(ref_up, axis), vec3<f32>(1.0, 0.0, 0.0));
    let up_axis = cross(axis, right);
    let facing = dot(direction, axis);
    if (facing <= 0.0) {
        return 0.0;
    }
    let inv_f = 1.0 / max(facing, 0.18);
    let u = abs(dot(direction, right)) * inv_f;
    let v = abs(dot(direction, up_axis)) * inv_f;
    let su = 1.0 - smoothstep_range(max(hu - blur, 0.0), hu + blur, u);
    if (su <= 0.0) {
        return 0.0;
    }
    let sv = 1.0 - smoothstep_range(max(hv - blur, 0.0), hv + blur, v);
    let hemi = smoothstep_range(0.0, 0.28, facing);
    let energy = (hu * hv) / ((hu + blur * 0.72) * (hv + blur * 0.72));
    return su * sv * hemi * energy;
}

fn sky_radiance(direction_in: vec3<f32>) -> vec3<f32> {
    if (params.env_kind == ENV_NONE || params.env_intensity <= 0.0) {
        return vec3<f32>(0.0);
    }
    let direction = rotate_env(direction_in);
    if (params.env_meta.z != 0u) {
        return (sample_env_map(direction) + sun_disc_radiance(direction)) * params.env_intensity;
    }
    let up = clamp(direction.y, -1.0, 1.0);
    var radiance = vec3<f32>(0.0);
    if (params.env_kind == ENV_STUDIO) {
        let floor_c = vec3<f32>(0.018, 0.019, 0.024);
        let horizon = vec3<f32>(0.095, 0.10, 0.115);
        let ceiling = vec3<f32>(0.042, 0.046, 0.058);
        let base = select(
            mix(horizon, floor_c, sqrt(max(-up, 0.0))),
            mix(horizon, ceiling, sqrt(max(up, 0.0))),
            up >= 0.0,
        );
        let blur = 0.045;
        let k = softbox(direction, vec3<f32>(-0.62, 0.72, 0.58), vec3<f32>(0.0, 1.0, 0.0), 0.46, 0.27, blur);
        let s = softbox(direction, vec3<f32>(0.98, 0.22, 0.18), vec3<f32>(0.0, 1.0, 0.0), 0.13, 0.68, blur);
        let r = softbox(direction, vec3<f32>(-0.28, 0.36, -0.96), vec3<f32>(0.0, 1.0, 0.0), 0.68, 0.08, blur);
        let w = softbox(direction, vec3<f32>(0.58, -0.10, -0.78), vec3<f32>(0.0, 1.0, 0.0), 0.34, 0.18, blur);
        let o = softbox(direction, vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), 0.36, 0.36, blur);
        radiance = base
            + vec3<f32>(3.15, 3.12, 3.22) * k
            + vec3<f32>(2.45, 2.50, 2.65) * s
            + vec3<f32>(1.85, 1.95, 2.15) * r
            + vec3<f32>(1.35, 1.05, 0.72) * w
            + vec3<f32>(0.85, 0.88, 0.94) * o;
    } else if (params.env_kind == ENV_SUNSET) {
        let horizon = vec3<f32>(1.0, 0.52, 0.30) * 0.55;
        let zenith = vec3<f32>(0.10, 0.14, 0.32) * 0.5;
        let ground = vec3<f32>(0.10, 0.06, 0.05) * 0.4;
        let sky = select(
            mix(horizon, ground, min(max(-up, 0.0), 1.0)),
            mix(horizon, zenith, pow(max(up, 0.0), 0.6)),
            up >= 0.0,
        );
        let sun_dir = normalize(vec3<f32>(-0.5, 0.22, -0.8));
        radiance = sky + vec3<f32>(1.0, 0.78, 0.5) * pow(max(dot(direction, sun_dir), 0.0), 40.0) * 7.0;
    } else if (params.env_kind == ENV_NIGHT) {
        let zenith = vec3<f32>(0.008, 0.012, 0.03);
        let horizon = vec3<f32>(0.03, 0.04, 0.08);
        let sky = mix(horizon, zenith, sqrt(max(up, 0.0)));
        let moon_dir = normalize(vec3<f32>(0.6, 0.7, -0.35));
        radiance = sky + vec3<f32>(0.7, 0.8, 1.0) * pow(max(dot(direction, moon_dir), 0.0), 60.0) * 3.0;
    }
    return radiance * params.env_intensity;
}

fn fog_amount(p0: vec3<f32>, p1: vec3<f32>) -> f32 {
    let mode = params.fog_color.w;
    if (mode <= 0.0) {
        return 0.0;
    }
    let d = distance(p0, p1);
    if (mode < 1.5) {
        return clamp((d - params.fog_params.x) / max(params.fog_params.y - params.fog_params.x, 1e-6), 0.0, 1.0);
    }
    if (mode < 2.5) {
        let depth = params.fog_params.x * d;
        return 1.0 - exp(-depth * depth);
    }
    let density = params.fog_params.x;
    if (density <= 0.0 || d <= 0.0) {
        return 0.0;
    }
    let base_y = params.fog_params.y;
    let falloff = params.fog_params.z;
    let min_h = clamp(falloff * (min(p0.y, p1.y) - base_y), -60.0, 60.0);
    let abs_k = falloff * abs(p1.y - p0.y);
    let factor = select((1.0 - exp(-min(abs_k, 60.0))) / max(abs_k, 1e-12), 1.0 - 0.5 * abs_k, abs_k < 1e-4);
    let optical = max(density * d * exp(-min_h) * factor, 0.0);
    return clamp(1.0 - exp(-optical), 0.0, 1.0);
}

fn matte_fill(direction: vec3<f32>) -> vec3<f32> {
    var fill = params.ambient.xyz;
    let count = params.hemisphere_count;
    for (var i = 0u; i < count; i++) {
        let h = hemispheres[i];
        let t = 0.5 * dot(direction, h.up.xyz) + 0.5;
        fill += mix(h.ground.xyz, h.sky.xyz, t);
    }
    return fill;
}

fn ray_inverse(direction: vec3<f32>) -> vec3<f32> {
    let tiny = abs(direction) < vec3<f32>(1e-20);
    let safe = select(direction, vec3<f32>(1.0), tiny);
    let fallback = select(vec3<f32>(-1e20), vec3<f32>(1e20), direction >= vec3<f32>(0.0));
    return select(vec3<f32>(1.0) / safe, fallback, tiny);
}

fn node_entry(node: BvhNode, origin: vec3<f32>, inverse: vec3<f32>, near: f32, far: f32) -> f32 {
    let to_low = (node.low - origin) * inverse;
    let to_high = (node.high - origin) * inverse;
    let enter = max(max3(min(to_low, to_high)), near);
    let leave = min(min3(max(to_low, to_high)) * 1.000001, far);
    return select(-1.0, enter, enter <= leave);
}

fn intersect_triangle(ray: Ray, a: vec3<f32>, ab: vec3<f32>, ac: vec3<f32>, tri_idx: u32) -> Hit {
    let p = cross(ray.direction, ac);
    let det = dot(ab, p);
    let abs_det = abs(det);
    if (abs_det < 1e-12) {
        return Hit(0u, 0.0, 0.0, 0.0, false);
    }
    let offset = ray.origin - a;
    let u_det = dot(offset, p);
    let margin = 3.0 * EDGE * abs_det;
    if (det > 0.0) {
        if (u_det < -margin || u_det > abs_det + margin) {
            return Hit(0u, 0.0, 0.0, 0.0, false);
        }
    } else if (u_det > margin || u_det < -abs_det - margin) {
        return Hit(0u, 0.0, 0.0, 0.0, false);
    }
    let inv = 1.0 / det;
    let u = u_det * inv;
    if (u < -EDGE || u > 1.0 + 2.0 * EDGE) {
        return Hit(0u, 0.0, 0.0, 0.0, false);
    }
    let q = cross(offset, ab);
    let v = dot(ray.direction, q) * inv;
    if (v >= -EDGE && u + v <= 1.0 + EDGE) {
        return Hit(tri_idx, dot(ac, q) * inv, u, v, true);
    }
    return Hit(0u, 0.0, 0.0, 0.0, false);
}

fn bvh_closest(ray: Ray, near: f32, far: f32) -> Hit {
    var best = Hit(0u, 0.0, 0.0, 0.0, false);
    if ((params.flags & PARAM_FLAG_HAS_BVH) == 0u) {
        return best;
    }
    let inverse = ray_inverse(ray.direction);
    var best_t = far;
    if (node_entry(bvh_nodes[0], ray.origin, inverse, near, best_t) < 0.0) {
        return best;
    }
    var stack_idx: array<u32, BVH_STACK_CAP>;
    var stack_t: array<f32, BVH_STACK_CAP>;
    var waiting = 0u;
    var cur = 0u;
    loop {
        let node = bvh_nodes[cur];
        let first = node.first;
        if (node.count == 0u) {
            let ea = node_entry(bvh_nodes[first], ray.origin, inverse, near, best_t);
            let eb = node_entry(bvh_nodes[first + 1u], ray.origin, inverse, near, best_t);
            if (ea >= 0.0 && eb >= 0.0) {
                if (ea <= eb) {
                    if (waiting < BVH_STACK_CAP) {
                        stack_idx[waiting] = first + 1u;
                        stack_t[waiting] = eb;
                        waiting += 1u;
                    }
                    cur = first;
                    continue;
                } else {
                    if (waiting < BVH_STACK_CAP) {
                        stack_idx[waiting] = first;
                        stack_t[waiting] = ea;
                        waiting += 1u;
                    }
                    cur = first + 1u;
                    continue;
                }
            } else if (ea >= 0.0) {
                cur = first;
                continue;
            } else if (eb >= 0.0) {
                cur = first + 1u;
                continue;
            }
        } else {
            for (var i = 0u; i < node.count; i++) {
                let tri = bvh_tris[first + i];
                let hit = intersect_triangle(ray, tri.a, tri.ab, tri.ac, tri.tri_idx);
                if (!hit.found) {
                    continue;
                }
                let closer = !best.found || hit.t < best.t || (hit.t == best.t && hit.triangle < best.triangle);
                if (hit.t > near && hit.t <= best_t && closer) {
                    best = hit;
                    best_t = hit.t;
                }
            }
        }
        var has_next = false;
        while (waiting > 0u) {
            waiting -= 1u;
            if (stack_t[waiting] <= best_t) {
                cur = stack_idx[waiting];
                has_next = true;
                break;
            }
        }
        if (!has_next) {
            break;
        }
    }
    return best;
}

fn bvh_any_hit(ray: Ray, near: f32, far: f32, check_opaque: bool) -> bool {
    if ((params.flags & PARAM_FLAG_HAS_BVH) == 0u) {
        return false;
    }
    let inverse = ray_inverse(ray.direction);
    if (node_entry(bvh_nodes[0], ray.origin, inverse, near, far) < 0.0) {
        return false;
    }
    var stack: array<u32, BVH_STACK_CAP>;
    var waiting = 0u;
    var cur = 0u;
    loop {
        let node = bvh_nodes[cur];
        let first = node.first;
        if (node.count == 0u) {
            let hit_a = node_entry(bvh_nodes[first], ray.origin, inverse, near, far) >= 0.0;
            let hit_b = node_entry(bvh_nodes[first + 1u], ray.origin, inverse, near, far) >= 0.0;
            if (hit_a && hit_b) {
                if (waiting < BVH_STACK_CAP) {
                    stack[waiting] = first + 1u;
                    waiting += 1u;
                }
                cur = first;
                continue;
            } else if (hit_a) {
                cur = first;
                continue;
            } else if (hit_b) {
                cur = first + 1u;
                continue;
            }
        } else {
            for (var i = 0u; i < node.count; i++) {
                let tri = bvh_tris[first + i];
                let hit = intersect_triangle(ray, tri.a, tri.ab, tri.ac, tri.tri_idx);
                if (hit.found && hit.t > near && hit.t <= far) {
                    if (!check_opaque
                        || (materials[faces[hit.triangle].material].flags_alpha.x & MAT_FLAG_OPAQUE_BLOCKER) != 0u)
                    {
                        return true;
                    }
                }
            }
        }
        if (waiting == 0u) {
            return false;
        }
        waiting -= 1u;
        cur = stack[waiting];
    }
    return false;
}

fn empty_point() -> Point {
    return Point(
        vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0),
        vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0),
        0.0, 1.0, 0u, 0.0, false, false, false, 0.0, vec3<f32>(0.0), 0u,
        0.0, 0.0, vec3<f32>(0.0), Vec3Wrap(vec3<f32>(0.0)), 0.0, 0.0, 0.0, false,
    );
}

fn eval_point(ray: Ray, hit: Hit, primary: bool, state: ptr<function, vec2<u32>>) -> Point {
    let face = faces[hit.triangle];
    let mat = materials[face.material];
    let va = vertices[face.v0];
    let vb = vertices[face.v1];
    let vc = vertices[face.v2];
    let w0 = 1.0 - hit.u - hit.v;
    let w1 = hit.u;
    let w2 = hit.v;
    let position = va.position.xyz * w0 + vb.position.xyz * w1 + vc.position.xyz * w2;
    let geometric = face_normal(va.position.xyz, vb.position.xyz, vc.position.xyz);
    let back = dot(geometric, ray.direction) > 0.0;
    let flags = mat.flags_alpha.x;
    if (primary && back && (flags & MAT_FLAG_DOUBLE_SIDED) == 0u) {
        return empty_point();
    }
    if ((flags & MAT_FLAG_HAS_CLIP) != 0u && dot(mat.clip_plane.xyz, position) + mat.clip_plane.w < 0.0) {
        return empty_point();
    }
    let uv = va.uv_uv1.xy * w0 + vb.uv_uv1.xy * w1 + vc.uv_uv1.xy * w2;
    let uv1 = va.uv_uv1.zw * w0 + vb.uv_uv1.zw * w1 + vc.uv_uv1.zw * w2;
    let color = va.color * w0 + vb.color * w1 + vc.color * w2;
    var albedo = mat.color.xyz * color.xyz;
    let has_base_tex = mat.base_tex.rect_info.z > 0u;
    let opaque_alpha = !has_base_tex && mat.color.w == 1.0 && va.color.w == 1.0 && vb.color.w == 1.0 && vc.color.w == 1.0;
    var alpha = select(mat.color.w * color.w, 1.0, opaque_alpha);
    if (has_base_tex) {
        let texel = sample_tex_slot(mat.base_tex, uv, uv1);
        albedo *= texel.xyz;
        alpha *= texel.w;
    }
    let alpha_mode = mat.flags_alpha.y;
    var faded = false;
    if (alpha_mode == ALPHA_MASK) {
        if (alpha < mat.alpha_cutoff) {
            return empty_point();
        }
    } else if (alpha_mode == ALPHA_BLEND) {
        faded = alpha < 1.0 && rng_next(state) >= alpha;
    }
    if (faded) {
        return empty_point();
    }
    let facing = select(geometric, -geometric, back);
    let view = -ray.direction;
    var pt = empty_point();
    pt.valid = true;
    pt.position = position;
    pt.geometric = facing;
    pt.normal = facing;
    pt.view = view;
    pt.emissive = albedo;
    pt.mat_idx = face.material;
    pt.t = hit.t;
    pt.back = back;
    pt.solid = (flags & MAT_FLAG_SOLID) != 0u;
    pt.tint = albedo;
    pt.triangle = hit.triangle;
    pt.coat_normal = facing;
    if ((flags & MAT_FLAG_UNLIT) != 0u) {
        return pt;
    }
    let smooth_n = safe_normalize(va.normal.xyz * w0 + vb.normal.xyz * w1 + vc.normal.xyz * w2, geometric);
    var nrm = select(smooth_n, -smooth_n, back);
    if (mat.normal_tex.rect_info.z > 0u) {
        let use_uv0 = mat.normal_tex.uv_flags.x == 0u;
        let t_uv0 = select(va.uv_uv1.zw, va.uv_uv1.xy, use_uv0);
        let t_uv1 = select(vb.uv_uv1.zw, vb.uv_uv1.xy, use_uv0);
        let t_uv2 = select(vc.uv_uv1.zw, vc.uv_uv1.xy, use_uv0);
        let n_sample = sample_tex_slot(mat.normal_tex, uv, uv1).xyz;
        nrm = perturb_normal_tri(
            va.position.xyz,
            vb.position.xyz,
            vc.position.xyz,
            t_uv0,
            t_uv1,
            t_uv2,
            nrm,
            n_sample,
            mat.normal_tex.rot_scale.z,
        );
    }
    if (dot(nrm, view) > 0.0) {
        pt.normal = nrm;
    }
    var metalness = mat.pbr0.x;
    var roughness = mat.pbr0.y;
    if (mat.roughness_tex.rect_info.z > 0u) {
        let r_sample = sample_tex_slot(mat.roughness_tex, uv, uv1);
        roughness *= r_sample.y;
        if (mat.roughness_tex.rot_scale.w > 0.5) {
            metalness *= r_sample.z;
        }
    }
    let specular = mat.pbr0.z;
    let specular_color = mat.specular_color.xyz;
    pt.diffuse = albedo * (1.0 - metalness);
    let die_f0 = min(specular_color * material_f0(mat), vec3<f32>(1.0)) * specular;
    pt.f0 = mix(die_f0, albedo, metalness);
    pt.coat_normal = pt.normal;
    var emissive = mat.emissive.xyz;
    if (mat.emissive_tex.rect_info.z > 0u) {
        emissive *= sample_tex_slot(mat.emissive_tex, uv, uv1).xyz;
    }
    pt.emissive = emissive + albedo * mat.emissive.w;
    pt.f90 = 1.0 - (1.0 - specular) * (1.0 - metalness);
    pt.roughness = clamp(roughness, 0.04, 1.0);
    pt.frost = select(0.0, pt.roughness, roughness > SMOOTH_GLASS);
    pt.coat = clamp(mat.coat_sheen.x, 0.0, 1.0);
    let coat_r = clamp(mat.coat_sheen.y, 0.04, 1.0);
    pt.coat_alpha = max(coat_r * coat_r, 1e-3);
    let sheen = clamp(mat.coat_sheen.z, 0.0, 1.0);
    if (sheen > 0.0) {
        let sc = max(mat.sheen_color.xyz, vec3<f32>(0.0));
        let sw = clamp(mat.coat_sheen.w, 0.04, 1.0);
        pt.sheen = Vec3Wrap(sc * sheen);
        pt.sheen_color = sheen * min(max3(sc), 1.0);
        pt.sheen_inv_alpha = 1.0 / max(sw * sw, 0.0016);
    }
    pt.transmission = clamp(mat.pbr1.x * (1.0 - metalness), 0.0, 1.0);
    return pt;
}

fn nearest_point(ray: Ray, near_in: f32, far: f32, primary: bool, state: ptr<function, vec2<u32>>) -> Point {
    var near = near_in;
    for (var step = 0u; step < 64u; step++) {
        let hit = bvh_closest(ray, near, far);
        if (!hit.found) {
            return empty_point();
        }
        let pt = eval_point(ray, hit, primary, state);
        if (pt.valid) {
            return pt;
        }
        near = hit.t;
    }
    return empty_point();
}

fn point_offset(pt: Point) -> vec3<f32> {
    return pt.geometric * (max(max3(abs(pt.position)), 1.0) * 1e-5);
}

fn point_lifted(pt: Point) -> vec3<f32> {
    return pt.position + point_offset(pt);
}

fn point_fresnel(pt: Point, cosine: f32) -> vec3<f32> {
    return pt.f0 + (vec3<f32>(pt.f90) - pt.f0) * pow5(1.0 - cosine);
}

fn coat_fresnel(pt: Point, cosine: f32) -> f32 {
    return (0.04 + 0.96 * pow5(1.0 - cosine)) * pt.coat;
}

fn glass_reflectance(pt: Point, cosine: f32) -> f32 {
    let f0 = material_f0(materials[pt.mat_idx]).x;
    let face = f0 + (1.0 - f0) * pow5(1.0 - cosine);
    return select(2.0 * face / (1.0 + face), face, pt.solid);
}

fn shadow_tint(pt: Point, ray: Ray) -> vec3<f32> {
    if (pt.transmission <= 0.0) {
        return vec3<f32>(0.0);
    }
    let cosine = abs(dot(pt.normal, ray.direction));
    let tint = pt.tint * (pt.transmission * (1.0 - glass_reflectance(pt, cosine)));
    if (pt.solid && pt.back) {
        return attenuation(materials[pt.mat_idx], pt.t) * tint;
    }
    return tint;
}

fn point_lobes(pt: Point) -> vec2<f32> {
    let nv = max(dot(pt.normal, pt.view), 1e-4);
    let fr = point_fresnel(pt, nv);
    let matte = luminance((vec3<f32>(1.0) - fr) * pt.diffuse) + luminance(pt.sheen.v);
    return vec2<f32>(luminance(fr), matte);
}

fn coat_share(pt: Point) -> f32 {
    if (pt.coat <= 0.0) {
        return 0.0;
    }
    let lobes = point_lobes(pt);
    if (lobes.x + lobes.y <= 0.0) {
        return 1.0;
    }
    let c = coat_fresnel(pt, max(dot(pt.coat_normal, pt.view), 1e-4));
    return clamp(c / (c + lobes.x + lobes.y), 0.25 * pt.coat, 0.75);
}

fn glossy_share(pt: Point) -> f32 {
    let lobes = point_lobes(pt);
    if (lobes.x > 0.0 && lobes.y > 0.0) {
        return clamp(lobes.x / (lobes.x + lobes.y), 0.1, 0.9);
    }
    return select(0.0, 1.0, lobes.x > 0.0);
}

fn eval_reflected(pt: Point, direction: vec3<f32>) -> Reflected {
    let normal = pt.normal;
    let view = pt.view;
    let nv = max(dot(normal, view), 1e-4);
    let nl = dot(normal, direction);
    let alpha = max(pt.roughness * pt.roughness, 1e-3);
    let alpha2 = alpha * alpha;
    let half_v = safe_normalize(direction + view, normal);
    let nh = max(dot(normal, half_v), 0.0);
    let vh = max(dot(view, half_v), 1e-4);
    let fr = point_fresnel(pt, vh);
    let brdf = env_brdf(pt.roughness, nv);
    let comp = vec3<f32>(1.0) + pt.f0 * (1.0 / clamp(brdf.x + brdf.y, 1e-4, 1.0) - 1.0);
    let share = glossy_share(pt);
    var spec = fr * comp * (ggx(nh, alpha2) * smith(nl, nv, alpha2));
    var diff = (vec3<f32>(1.0) - fr) * pt.diffuse / PI;
    var density = share * ggx(nh, alpha2) * nh / (4.0 * vh) + (1.0 - share) * nl / PI;
    if (any(pt.sheen.v != vec3<f32>(0.0))) {
        let om = 1.0 - nv;
        let rim = om * om * om;
        let kept = 1.0 - 0.15 * pt.sheen_color * rim;
        let cloth = pt.sheen.v * (charlie_d(nh, pt.sheen_inv_alpha) * sheen_vis(nl, nv) + 0.25 * rim / PI);
        spec *= kept;
        diff = diff * kept + cloth;
    }
    if (pt.coat > 0.0) {
        let coat_nl = dot(pt.coat_normal, direction);
        let coat_nv = max(dot(pt.coat_normal, view), 1e-4);
        let coat_nh = max(dot(pt.coat_normal, half_v), 0.0);
        let coat_a2 = pt.coat_alpha * pt.coat_alpha;
        let c = coat_fresnel(pt, vh);
        let gloss = c * ggx(coat_nh, coat_a2) * smith(coat_nl, coat_nv, coat_a2);
        let base = 1.0 - c;
        spec = spec * base + vec3<f32>(gloss * max(coat_nl, 0.0) / max(nl, 1e-4));
        diff *= base;
        let chosen = coat_share(pt);
        density = (1.0 - chosen) * density + chosen * ggx(coat_nh, coat_a2) * coat_nh / (4.0 * vh);
    }
    return Reflected(spec, diff, density);
}

fn eval_bounce(pt: Point, state: ptr<function, vec2<u32>>) -> Bounce {
    let lobes = point_lobes(pt);
    if (lobes.x + lobes.y <= 0.0 && pt.coat <= 0.0) {
        return Bounce(Ray(vec3<f32>(0.0), vec3<f32>(0.0)), vec3<f32>(0.0), vec3<f32>(0.0), 0.0, false);
    }
    let alpha = max(pt.roughness * pt.roughness, 1e-3);
    let pick = rng_next(state);
    let u = rng_next(state);
    let turn = rng_next(state) * TAU;
    let coated = coat_share(pt);
    var raw_dir = vec3<f32>(0.0);
    if (pick < coated) {
        let h = around(pt.coat_normal, ggx_cosine(pt.coat_alpha, u), turn);
        raw_dir = 2.0 * dot(pt.view, h) * h - pt.view;
    } else if ((pick - coated) / (1.0 - coated) < glossy_share(pt)) {
        let h = around(pt.normal, ggx_cosine(alpha, u), turn);
        raw_dir = 2.0 * dot(pt.view, h) * h - pt.view;
    } else {
        raw_dir = around(pt.normal, sqrt(1.0 - u), turn);
    }
    let nrm = try_normalize(raw_dir);
    if (nrm.w == 0.0) {
        return Bounce(Ray(vec3<f32>(0.0), vec3<f32>(0.0)), vec3<f32>(0.0), vec3<f32>(0.0), 0.0, false);
    }
    let direction = nrm.xyz;
    let nl = dot(pt.normal, direction);
    if (nl <= 0.0 || dot(pt.geometric, direction) <= 0.0) {
        return Bounce(Ray(vec3<f32>(0.0), vec3<f32>(0.0)), vec3<f32>(0.0), vec3<f32>(0.0), 0.0, false);
    }
    let r = eval_reflected(pt, direction);
    if (r.density <= 0.0) {
        return Bounce(Ray(vec3<f32>(0.0), vec3<f32>(0.0)), vec3<f32>(0.0), vec3<f32>(0.0), 0.0, false);
    }
    let scale = nl / r.density;
    return Bounce(
        Ray(point_lifted(pt), direction),
        (r.specular + r.diffuse) * scale,
        r.diffuse * scale,
        r.density,
        true,
    );
}

fn refract_hit(pt: Point, ray: Ray, state: ptr<function, vec2<u32>>) -> PassResult {
    var normal = pt.normal;
    if (pt.frost > 0.0) {
        let facet = around(pt.normal, ggx_cosine(pt.frost * pt.frost, rng_next(state)), rng_next(state) * TAU);
        if (dot(facet, pt.view) > 0.0) {
            normal = facet;
        }
    }
    let cosine = clamp(dot(normal, pt.view), 0.0, 1.0);
    let ior = materials[pt.mat_idx].pbr0.w;
    let eta = select(1.0 / ior, ior, pt.back);
    let bent = refract(ray.direction, normal, eta);
    let bent_zero = dot(bent, bent) < 1e-20;
    let outer = select(cosine, abs(dot(bent, normal)), pt.solid && pt.back);
    let refl = select(glass_reflectance(pt, outer), 1.0, pt.solid && bent_zero);
    if (rng_next(state) < refl) {
        let dir = safe_normalize(reflect(ray.direction, normal), pt.geometric);
        return PassResult(PASS_TURNED, Ray(point_lifted(pt), dir), vec3<f32>(1.0), false);
    }
    if (!pt.solid) {
        if (pt.frost <= 0.0) {
            return PassResult(PASS_STRAIGHT, ray, pt.tint, false);
        }
        let sc = safe_normalize(reflect(reflect(ray.direction, normal), pt.normal), ray.direction);
        return PassResult(PASS_SCATTERED, Ray(pt.position - point_offset(pt), sc), pt.tint, false);
    }
    let tint = select(pt.tint, vec3<f32>(1.0), pt.back);
    let dir = safe_normalize(bent, ray.direction);
    return PassResult(PASS_TURNED, Ray(pt.position - point_offset(pt), dir), tint, true);
}

fn solid_angle_density(light: Light, distance2: f32, facing: f32) -> f32 {
    return distance2 / (4.0 * light.params.x * light.params.y * max(facing, 1e-6));
}

fn rect_lights(ray: Ray, near: f32, far: f32, arrival: u32, from_pos: vec3<f32>, density: f32) -> vec3<f32> {
    if (arrival == ARRIVAL_CAMERA || arrival == ARRIVAL_BENT) {
        return vec3<f32>(0.0);
    }
    var sum = vec3<f32>(0.0);
    let count = params.light_count;
    for (var i = 0u; i < count; i++) {
        let light = lights[i];
        if (light.kind_shadow.x != LIGHT_RECT) {
            continue;
        }
        let facing = -dot(ray.direction, light.forward.xyz);
        if (facing <= 0.0) {
            continue;
        }
        let t = dot(ray.origin - light.position.xyz, light.forward.xyz) / facing;
        let offset = ray.origin + ray.direction * t - light.position.xyz;
        if (t <= near || t >= far || abs(dot(offset, light.right.xyz)) > light.params.x || abs(dot(offset, light.up.xyz)) > light.params.y) {
            continue;
        }
        var weight = 1.0;
        if (arrival == ARRIVAL_SCATTER) {
            let diff = ray.origin + ray.direction * t - from_pos;
            weight = power_weight(density, solid_angle_density(light, dot(diff, diff), facing));
        }
        sum += light.radiance.xyz * weight;
    }
    return sum;
}

fn transmittance(ray: Ray, far: f32, state: ptr<function, vec2<u32>>) -> vec3<f32> {
    if ((params.flags & PARAM_FLAG_SHADOW_ANY_ALL) != 0u) {
        return select(vec3<f32>(1.0), vec3<f32>(0.0), bvh_any_hit(ray, 0.0, far, false));
    }
    if ((params.flags & PARAM_FLAG_SHADOW_ANY_OPAQUE) != 0u) {
        if (bvh_any_hit(ray, 0.0, far, true)) {
            return vec3<f32>(0.0);
        }
    }
    var through = vec3<f32>(1.0);
    var near = 0.0;
    for (var step = 0u; step < 64u; step++) {
        if (all(through == vec3<f32>(0.0))) {
            break;
        }
        let pt = nearest_point(ray, near, far, false, state);
        if (!pt.valid) {
            break;
        }
        through *= shadow_tint(pt, ray);
        near = pt.t;
    }
    return through;
}

fn direct_lighting(pt: Point, state: ptr<function, vec2<u32>>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let count = params.light_count;
    for (var i = 0u; i < count; i++) {
        let light = lights[i];
        let kind = light.kind_shadow.x;
        let casts = light.kind_shadow.y != 0u;
        var to_light = vec3<f32>(0.0);
        var reach = 1e30;
        var radiance = vec3<f32>(0.0);
        var has_rect = false;
        var rect_density = 0.0;
        if (kind == LIGHT_RECT) {
            let across = light.right.xyz * ((rng_next(state) * 2.0 - 1.0) * light.params.x);
            let along = light.up.xyz * ((rng_next(state) * 2.0 - 1.0) * light.params.y);
            let offset = light.position.xyz + across + along - pt.position;
            let dist2 = max(dot(offset, offset), 1e-8);
            let dist = sqrt(dist2);
            to_light = offset / dist;
            let facing = -dot(to_light, light.forward.xyz);
            if (facing <= 0.0) {
                continue;
            }
            rect_density = solid_angle_density(light, dist2, facing);
            radiance = light.radiance.xyz / rect_density;
            reach = dist;
            has_rect = true;
        } else if (kind == LIGHT_SUN) {
            to_light = light.forward.xyz;
            radiance = light.radiance.xyz;
        } else {
            let offset = light.position.xyz - pt.position;
            let dist2 = max(dot(offset, offset), 1e-4);
            let d = sqrt(dist2);
            to_light = offset / d;
            var falloff = 1.0;
            if (kind == LIGHT_SPOT) {
                let cos_angle = dot(-to_light, light.forward.xyz);
                falloff = smoothstep_range(light.cone_distance.x, light.cone_distance.y, cos_angle);
            }
            if (light.cone_distance.w > 0.0) {
                let r = clamp(d / light.cone_distance.z, 0.0, 1.0);
                let w = clamp(1.0 - r * r * r * r, 0.0, 1.0);
                falloff *= w * w;
            }
            if (falloff <= 0.0) {
                continue;
            }
            radiance = light.radiance.xyz * (falloff / dist2);
            reach = d;
        }
        let cosine = dot(pt.normal, to_light);
        if (cosine <= 0.0 || dot(pt.geometric, to_light) <= 0.0) {
            continue;
        }
        var through = vec3<f32>(1.0);
        if (casts) {
            through = transmittance(Ray(point_lifted(pt), to_light), reach, state);
        }
        if (all(through == vec3<f32>(0.0))) {
            continue;
        }
        let r = eval_reflected(pt, to_light);
        let weight = select(1.0, power_weight(rect_density, r.density), has_rect);
        sum += (r.specular + r.diffuse) * radiance * through * (cosine * weight);
    }
    return sum;
}

fn make_leg(origin: vec3<f32>, direction: vec3<f32>, from_d: f32, to_d: f32) -> Leg {
    let near_c = params.spread_near_far.z;
    let far_c = params.spread_near_far.w;
    let from_t = max(from_d, near_c);
    let to_t = min(to_d, far_c);
    if (from_t >= to_t) {
        return Leg(Ray(vec3<f32>(0.0), vec3<f32>(0.0)), 0.0, 0.0, false);
    }
    let dir = safe_normalize(direction, params.forward.xyz);
    let along = max(dot(dir, params.forward.xyz), 1e-4);
    return Leg(Ray(origin, dir), from_t / along, to_t / along, true);
}

fn lens_legs(ndc: vec2<f32>, state: ptr<function, vec2<u32>>) -> array<Leg, 3> {
    let spread = params.spread_near_far.xy;
    let across = params.right.xyz * (ndc.x * spread.x) + params.up.xyz * (ndc.y * spread.y);
    let empty = Leg(Ray(vec3<f32>(0.0), vec3<f32>(0.0)), 0.0, 0.0, false);
    if ((params.flags & PARAM_FLAG_ORTHO) != 0u) {
        let leg = Leg(Ray(params.eye.xyz + across, params.forward.xyz), params.spread_near_far.z, params.spread_near_far.w, true);
        return array<Leg, 3>(leg, empty, empty);
    }
    let through = params.forward.xyz + across;
    let radius = params.focus_radius_aperture.y;
    if (radius <= 0.0) {
        return array<Leg, 3>(make_leg(params.eye.xyz, through, params.spread_near_far.z, params.spread_near_far.w), empty, empty);
    }
    let focus = params.focus_radius_aperture.x;
    let aperture = params.focus_radius_aperture.z;
    let distance = radius * sqrt(rng_next(state));
    let turn = rng_next(state) * TAU;
    let offset = (params.right.xyz * cos(turn) + params.up.xyz * sin(turn)) * distance;
    let capped = through * (focus * aperture);
    let narrow = focus * aperture / (aperture + 1.0);
    let wide = select(params.spread_near_far.w, focus * aperture / (aperture - 1.0), aperture > 1.0);
    return array<Leg, 3>(
        make_leg(params.eye.xyz, capped + offset, params.spread_near_far.z, narrow),
        make_leg(params.eye.xyz + offset, through * focus - offset, narrow, wide),
        make_leg(params.eye.xyz, capped - offset, wide, params.spread_near_far.w),
    );
}

fn bg_sky_radiance(direction_in: vec3<f32>) -> vec3<f32> {
    let dir = rotate_bg(direction_in);
    let level = params.bg_params.z;
    let max_level = params.bg_params.w;
    let roughness = select(0.0, clamp(level / max_level, 0.0, 1.0), max_level > 0.0);
    return (sample_env_map_level(dir, level) + sun_disc_radiance_rough(dir, roughness)) * params.env_intensity;
}

fn trace_path(
    legs: array<Leg, 3>,
    bounces: u32,
    state: ptr<function, vec2<u32>>,
    guide: ptr<function, GuideSample>,
) -> vec4<f32> {
    var leg_idx = 0u;
    while (leg_idx < 3u && !legs[leg_idx].valid) {
        leg_idx += 1u;
    }
    if (leg_idx >= 3u) {
        return vec4<f32>(0.0);
    }
    var ray = legs[leg_idx].ray;
    var near = legs[leg_idx].near;
    var reach = legs[leg_idx].reach;
    leg_idx += 1u;

    var light = vec3<f32>(0.0);
    var throughput = vec3<f32>(1.0);
    var fill = vec3<f32>(0.0);
    var arrival = ARRIVAL_CAMERA;
    var arrival_from = vec3<f32>(0.0);
    var arrival_density = 0.0;
    var scattered = 0u;
    var interfaces = 0u;
    var primary = true;
    var transmitted = true;
    var travelled = 0.0;
    let max_iters = bounces + MAX_PATH_BOUNCES + 8u;

    for (var iter = 0u; iter < max_iters; iter++) {
        let pt = nearest_point(ray, near, reach, primary, state);
        let far = select(reach, pt.t, pt.valid);
        light += throughput * rect_lights(ray, near, far, arrival, arrival_from, arrival_density);
        if (!pt.valid) {
            if (primary) {
                while (leg_idx < 3u && !legs[leg_idx].valid) {
                    leg_idx += 1u;
                }
                if (leg_idx < 3u) {
                    ray = legs[leg_idx].ray;
                    near = legs[leg_idx].near;
                    reach = legs[leg_idx].reach;
                    leg_idx += 1u;
                    continue;
                }
            }
            if (transmitted && interfaces > 0u) {
                if (params.env_meta.w != 0u && params.env_meta.z != 0u) {
                    return vec4<f32>(light + throughput * bg_sky_radiance(ray.direction), 1.0);
                }
                if (params.has_background != 0u) {
                    return vec4<f32>(light + throughput * params.background.xyz, params.background.w);
                }
            }
            if (transmitted) {
                return select(vec4<f32>(0.0), vec4<f32>(light, 1.0), any(light != vec3<f32>(0.0)));
            }
            if (params.fog_color.w > 0.0) {
                let sky_far = ray.origin + ray.direction * params.spread_near_far.w;
                let ff = fog_amount(ray.origin, sky_far);
                let sky = sky_radiance(ray.direction);
                light += throughput * (sky * (1.0 - ff) + params.fog_color.xyz * ff);
                light += fill * matte_fill(ray.direction) * (1.0 - ff);
            } else {
                light += throughput * sky_radiance(ray.direction);
                light += fill * matte_fill(ray.direction);
            }
            return vec4<f32>(light, 1.0);
        }
        if (params.fog_color.w > 0.0) {
            let ff = fog_amount(ray.origin, pt.position);
            light += throughput * params.fog_color.xyz * ff;
            throughput *= (1.0 - ff);
            fill *= (1.0 - ff);
        }
        if (pt.back && pt.solid) {
            let absorbed = attenuation(materials[pt.mat_idx], pt.t);
            throughput *= absorbed;
            fill *= absorbed;
        }
        light += throughput * pt.emissive;
        if (pt.transmission > 0.0 && rng_next(state) < pt.transmission) {
            if (interfaces == MAX_PATH_BOUNCES) {
                return vec4<f32>(light, 1.0);
            }
            interfaces += 1u;
            let pr = refract_hit(pt, ray, state);
            throughput *= pr.tint;
            fill *= pr.tint;
            if (pr.kind == PASS_STRAIGHT) {
                near = pt.t;
                continue;
            }
            if (pr.kind == PASS_SCATTERED) {
                if (arrival == ARRIVAL_SCATTER) {
                    arrival = ARRIVAL_BENT;
                }
                travelled += pt.t;
                leg_idx = 3u;
                ray = pr.ray;
                near = 0.0;
                reach = 1e30;
                continue;
            }
            if (pr.crossed && (arrival == ARRIVAL_SCATTER || arrival == ARRIVAL_BENT)) {
                arrival = ARRIVAL_BENT;
            } else {
                arrival = ARRIVAL_MIRROR;
            }
            travelled += pt.t;
            ray = pr.ray;
            transmitted = transmitted && (pr.crossed || (pt.solid && pt.back));
        } else {
            if (scattered == 0u && (*guide).has_surface == 0.0) {
                let unlit = all(pt.diffuse == vec3<f32>(0.0)) && all(pt.f0 == vec3<f32>(0.0));
                (*guide).albedo = max(select(pt.diffuse + pt.f0, pt.tint, unlit), vec3<f32>(0.02));
                (*guide).depth = travelled + pt.t;
                (*guide).normal = pt.normal;
                (*guide).has_surface = 1.0;
            }
            if (scattered == bounces) {
                return vec4<f32>(light, 1.0);
            }
            scattered += 1u;
            transmitted = false;
            light += throughput * direct_lighting(pt, state);
            let b = eval_bounce(pt, state);
            if (!b.valid) {
                return vec4<f32>(light, 1.0);
            }
            fill = throughput * b.matte;
            throughput *= b.weight;
            arrival = ARRIVAL_SCATTER;
            arrival_from = pt.position;
            arrival_density = b.density;
            ray = b.ray;
        }
        near = 0.0;
        reach = 1e30;
        primary = false;
    }
    return vec4<f32>(light, 1.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_trace(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let local_y = gid.y;
    if (x >= params.width || local_y >= params.row_count) {
        return;
    }
    let y = params.row_offset + local_y;
    if (y >= params.height) {
        return;
    }
    let pixel_count = params.width * params.height;
    let pixel = y * params.width + x;
    let denoise = (params.flags & PARAM_FLAG_DENOISE) != 0u;
    var sum = select(vec4<f32>(0.0), accum[pixel], params.start_sample > 0u);
    var sum_albedo = select(vec3<f32>(0.0), accum[pixel_count + pixel].xyz, denoise && params.start_sample > 0u);
    var sum_depth = select(0.0, accum[pixel_count + pixel].w, denoise && params.start_sample > 0u);
    var sum_normal = select(vec3<f32>(0.0), accum[2u * pixel_count + pixel].xyz, denoise && params.start_sample > 0u);
    var sum_luma_sq = select(0.0, accum[2u * pixel_count + pixel].w, denoise && params.start_sample > 0u);
    var sum_guide_count = select(0.0, accum[3u * pixel_count + pixel].x, denoise && params.start_sample > 0u);
    let inv_w = 1.0 / f32(params.width);
    let inv_h = 1.0 / f32(params.height);
    for (var s = 0u; s < params.sample_count; s++) {
        let sample_idx = params.start_sample + s;
        var state = rng_new(params.seed, pixel, sample_idx);
        let at_x = f32(x) + rng_next(&state);
        let at_y = f32(y) + rng_next(&state);
        let ndc = vec2<f32>(at_x * inv_w * 2.0 - 1.0, 1.0 - at_y * inv_h * 2.0);
        let legs = lens_legs(ndc, &state);
        var guide = GuideSample(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0.0);
        let traced = trace_path(legs, params.bounces, &state, &guide);
        sum += traced;
        if (denoise) {
            if (traced.w > 0.0) {
                let lum = luminance(traced.xyz);
                sum_luma_sq += lum * lum / traced.w;
            }
            if (guide.has_surface > 0.0) {
                sum_albedo += guide.albedo;
                sum_depth += guide.depth;
                sum_normal += guide.normal;
                sum_guide_count += 1.0;
            }
        }
    }
    accum[pixel] = sum;
    if (denoise) {
        accum[pixel_count + pixel] = vec4<f32>(sum_albedo, sum_depth);
        accum[2u * pixel_count + pixel] = vec4<f32>(sum_normal, sum_luma_sq);
        accum[3u * pixel_count + pixel] = vec4<f32>(sum_guide_count, 0.0, 0.0, 0.0);
    }
}
