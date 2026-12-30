const BUILT_IN_TAPS: u32 = 32u;
const DOF_DISK: array<vec3f, 32> = array<vec3f, 32>(
    vec3f(0.12500000, 0.00000000, 0.12500000),
    vec3f(-0.15964504, 0.14624794, 0.21650635),
    vec3f(0.02443622, -0.27843827, 0.27950850),
    vec3f(0.20122226, 0.26245876, 0.33071891),
    vec3f(-0.36926756, -0.06531819, 0.37500000),
    vec3f(0.34980243, -0.22251575, 0.41457810),
    vec3f(-0.11700200, 0.43524192, 0.45069391),
    vec3f(-0.22313574, -0.42963408, 0.48412292),
    vec3f(0.48411516, 0.17679795, 0.51538820),
    vec3f(-0.50364105, 0.20789586, 0.54486237),
    vec3f(0.24278814, -0.51882456, 0.57282196),
    vec3f(0.17941456, 0.57200124, 0.59947894),
    vec3f(-0.54075712, -0.31337955, 0.62500000),
    vec3f(0.63436947, -0.13946461, 0.64951905),
    vec3f(-0.38714562, 0.55067529, 0.67314560),
    vec3f(-0.08943996, -0.69019960, 0.69597055),
    vec3f(0.54907198, 0.46275800, 0.71807033),
    vec3f(-0.73887846, 0.03055532, 0.73950997),
    vec3f(0.53895484, -0.53633262, 0.76034532),
    vec3f(-0.03605775, 0.77979154, 0.78062475),
    vec3f(-0.51281790, -0.61452649, 0.80039053),
    vec3f(0.81235966, 0.10930133, 0.81967982),
    vec3f(-0.68831033, 0.47890907, 0.83852549),
    vec3f(0.18808549, -0.83606151, 0.85695683),
    vec3f(0.43503381, 0.75919074, 0.87500000),
    vec3f(-0.85044861, -0.27131561, 0.89267855),
    vec3f(0.82610211, -0.38168090, 0.91001374),
    vec3f(-0.35788752, 0.85515585, 0.92702481),
    vec3f(-0.31940807, -0.88803349, 0.94372930),
    vec3f(0.84990902, 0.44668743, 0.96014322),
    vec3f(-0.94403442, 0.24884535, 0.97628121),
    vec3f(0.53659504, -0.83453027, 0.99215674),
);

struct DofParams {
    params0: vec4f,
    params1: vec4f,
    taps: array<vec4f, 128>,
}

@group(0) @binding(0) var<uniform> dof: DofParams;
@group(0) @binding(1) var radiance: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var depth_single: texture_depth_2d;
@group(0) @binding(4) var layers: texture_2d<f32>;
@group(0) @binding(5) var focus_map: texture_2d<f32>;
@group(0) @binding(6) var coarse_radiance: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn linearize_depth_pre(d_in: f32, near: f32, far: f32, span: f32, near_far: f32, is_ortho: bool) -> f32 {
    let d = clamp(d_in, 0.0, 1.0);
    if is_ortho {
        return near + d * span;
    }
    return near_far / max(far - d * span, 1e-6);
}

fn compute_coc_pre(linear_depth: f32, focus_distance: f32, aperture: f32, max_blur_px: f32) -> f32 {
    return clamp(abs(linear_depth - focus_distance) * aperture / max(linear_depth, 1e-4), 0.0, 1.0) * max_blur_px;
}

fn linearize_depth(d_in: f32) -> f32 {
    let near = dof.params0.w;
    let far = dof.params1.x;
    return linearize_depth_pre(d_in, near, far, far - near, near * far, dof.params1.y > 0.5);
}

fn compute_coc(linear_depth: f32) -> f32 {
    return compute_coc_pre(linear_depth, dof.params0.x, dof.params0.y, dof.params0.z);
}

fn focus_at_layered(coord: vec2i) -> vec2f {
    let distance = linearize_depth(textureLoad(depth_single, coord, 0));
    let blur = compute_coc(distance);
    let layer = textureLoad(layers, coord, 0);
    if layer.w <= 0.0 || layer.w > layer.y * distance {
        return vec2f(distance, blur);
    }
    let covered = min(layer.z, 1.0);
    let behind = 1.0 - min(layer.w / covered, 1.0);
    return vec2f(
        1.0 / (layer.y / covered + behind / distance),
        layer.x / covered * dof.params0.z + behind * blur,
    );
}

fn nearer(a: vec2f, b: vec2f) -> vec2f {
    return select(a, b, b.x < a.x);
}

fn tap_weight_pre(center_z: f32, center_coc: f32, depth_edge: f32, r: f32, sample_z: f32, sample_coc: f32) -> f32 {
    if sample_z >= center_z {
        return 1.0;
    }
    let depth_blend = smoothstep(0.0, depth_edge, center_z - sample_z);
    let dist = r * center_coc;
    let fg_w = smoothstep(0.0, 1.0, sample_coc / max(dist, 1.0));
    return mix(1.0, fg_w, depth_blend);
}

fn dof_needs_full(a: vec4f, b: vec4f, c: vec4f, d: vec4f) -> bool {
    let low = min(min(a, b), min(c, d));
    let high = max(max(a, b), max(c, d));
    return any(high - low > low * 0.05 + vec4f(0.01));
}

fn bilateral_dof_weight(center_z: f32, center_coc: f32, cz: f32, ccoc: f32, wb: f32) -> f32 {
    let z_rel = abs(center_z - cz) / max(max(center_z, cz), 1e-4);
    let coc_rel = abs(center_coc - ccoc) / max(max(center_coc, ccoc), 1.0);
    let z_t = z_rel * 20.0;
    let c_t = coc_rel * 4.0;
    return wb * exp(-(z_t * z_t)) * exp(-(c_t * c_t));
}

fn gather_single(center_coord: vec2i) -> vec4f {
    let size_i = vec2i(textureDimensions(radiance));
    let max_coord = size_i - vec2i(1);
    let inv_size = vec2f(1.0) / vec2f(size_i);
    let center_px = vec2f(center_coord) + vec2f(0.5);
    let center_col = textureLoad(radiance, center_coord, 0);
    let near = dof.params0.w;
    let far = dof.params1.x;
    let span = far - near;
    let near_far = near * far;
    let is_ortho = dof.params1.y > 0.5;
    let focus_distance = dof.params0.x;
    let aperture = dof.params0.y;
    let max_blur_px = dof.params0.z;
    let center_z = linearize_depth_pre(textureLoad(depth_single, center_coord, 0), near, far, span, near_far, is_ortho);
    let center_coc = compute_coc_pre(center_z, focus_distance, aperture, max_blur_px);
    if center_coc <= 1e-4 {
        return center_col;
    }
    let depth_edge = 0.05 * max(center_z, 1e-4);
    let custom_taps = u32(dof.params1.z);
    let taps = select(BUILT_IN_TAPS, custom_taps, custom_taps > 0u);
    var acc = max(center_col, vec4f(0.0));
    var total_w = 1.0;
    for (var i = 0u; i < taps; i++) {
        var disk: vec3f;
        if custom_taps > 0u {
            disk = dof.taps[i].xyz;
        } else {
            disk = DOF_DISK[i];
        }
        let r = disk.z;
        let sample_px = center_px + disk.xy * center_coc;
        let sample_col = max(textureSampleLevel(radiance, linear_sampler, sample_px * inv_size, 0.0), vec4f(0.0));
        let p0 = clamp(vec2i(floor(sample_px - vec2f(0.5))), vec2i(0), max_coord);
        let p1 = clamp(p0 + vec2i(1, 1), vec2i(0), max_coord);
        let d00 = textureLoad(depth_single, p0, 0);
        let d10 = textureLoad(depth_single, vec2i(p1.x, p0.y), 0);
        let d01 = textureLoad(depth_single, vec2i(p0.x, p1.y), 0);
        let d11 = textureLoad(depth_single, p1, 0);
        let near_z = linearize_depth_pre(min(min(d00, d10), min(d01, d11)), near, far, span, near_far, is_ortho);
        var w = 1.0;
        if near_z < center_z {
            let near_coc = compute_coc_pre(near_z, focus_distance, aperture, max_blur_px);
            let depth_blend = smoothstep(0.0, depth_edge, center_z - near_z);
            let fg_w = smoothstep(0.0, 1.0, near_coc / max(r * center_coc, 1.0));
            w = mix(1.0, fg_w, depth_blend);
        }
        acc += sample_col * w;
        total_w += w;
    }
    return min(acc / total_w, vec4f(65504.0));
}

fn gather_layered(center_coord: vec2i) -> vec4f {
    let size_i = vec2i(textureDimensions(radiance));
    let max_coord = size_i - vec2i(1);
    let inv_size = vec2f(1.0) / vec2f(size_i);
    let center_px = vec2f(center_coord) + vec2f(0.5);
    let center_col = textureLoad(radiance, center_coord, 0);
    let center = textureLoad(focus_map, center_coord, 0).xy;
    let center_z = center.x;
    let center_coc = center.y;
    if center_coc <= 1e-4 {
        return center_col;
    }
    let depth_edge = 0.05 * max(center_z, 1e-4);
    let custom_taps = u32(dof.params1.z);
    let taps = select(BUILT_IN_TAPS, custom_taps, custom_taps > 0u);
    var acc = max(center_col, vec4f(0.0));
    var total_w = 1.0;
    for (var i = 0u; i < taps; i++) {
        var disk: vec3f;
        if custom_taps > 0u {
            disk = dof.taps[i].xyz;
        } else {
            disk = DOF_DISK[i];
        }
        let r = disk.z;
        let sample_px = center_px + disk.xy * center_coc;
        let sample_col = max(textureSampleLevel(radiance, linear_sampler, sample_px * inv_size, 0.0), vec4f(0.0));
        let p0 = clamp(vec2i(floor(sample_px - vec2f(0.5))), vec2i(0), max_coord);
        let p1 = clamp(p0 + vec2i(1, 1), vec2i(0), max_coord);
        let top = nearer(
            textureLoad(focus_map, p0, 0).xy,
            textureLoad(focus_map, vec2i(p1.x, p0.y), 0).xy,
        );
        let bottom = nearer(
            textureLoad(focus_map, vec2i(p0.x, p1.y), 0).xy,
            textureLoad(focus_map, p1, 0).xy,
        );
        let near_tap = nearer(top, bottom);
        let w = tap_weight_pre(center_z, center_coc, depth_edge, r, near_tap.x, near_tap.y);
        acc += sample_col * w;
        total_w += w;
    }
    return min(acc / total_w, vec4f(65504.0));
}

@fragment
fn fs_single(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let max_coord = vec2i(textureDimensions(radiance)) - vec2i(1);
    let center_coord = clamp(vec2i(floor(position.xy)), vec2i(0), max_coord);
    return gather_single(center_coord);
}

@fragment
fn fs_focus_map(@builtin(position) position: vec4f) -> @location(0) vec2f {
    let max_coord = vec2i(textureDimensions(depth_single)) - vec2i(1);
    let coord = clamp(vec2i(floor(position.xy)), vec2i(0), max_coord);
    return clamp(focus_at_layered(coord), vec2f(0.0), vec2f(65504.0));
}

@fragment
fn fs_single_layered(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let max_coord = vec2i(textureDimensions(radiance)) - vec2i(1);
    let center_coord = clamp(vec2i(floor(position.xy)), vec2i(0), max_coord);
    return gather_layered(center_coord);
}

@fragment
fn fs_single_coarse(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let max_coord = vec2i(textureDimensions(radiance)) - vec2i(1);
    let coarse = vec2i(floor(position.xy));
    let center_coord = min(coarse * 2, max_coord);
    return gather_single(center_coord);
}

@fragment
fn fs_single_layered_coarse(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let max_coord = vec2i(textureDimensions(radiance)) - vec2i(1);
    let coarse = vec2i(floor(position.xy));
    let center_coord = min(coarse * 2, max_coord);
    return gather_layered(center_coord);
}

@fragment
fn fs_upsample_single(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let size_i = vec2i(textureDimensions(radiance));
    let max_coord = size_i - vec2i(1);
    let center_coord = clamp(vec2i(floor(position.xy)), vec2i(0), max_coord);
    let near = dof.params0.w;
    let far = dof.params1.x;
    let span = far - near;
    let near_far = near * far;
    let is_ortho = dof.params1.y > 0.5;
    let focus_distance = dof.params0.x;
    let aperture = dof.params0.y;
    let max_blur_px = dof.params0.z;
    let center_z = linearize_depth_pre(textureLoad(depth_single, center_coord, 0), near, far, span, near_far, is_ortho);
    let center_coc = compute_coc_pre(center_z, focus_distance, aperture, max_blur_px);
    if center_coc <= 1e-4 {
        return textureLoad(radiance, center_coord, 0);
    }
    let gw = size_i.x / 2 + 1;
    let gh = size_i.y / 2 + 1;
    let g0x = center_coord.x / 2;
    let g0y = center_coord.y / 2;
    let g1x = min(g0x + 1, gw - 1);
    let g1y = min(g0y + 1, gh - 1);
    let x0 = min(g0x * 2, max_coord.x);
    let x1 = min(g1x * 2, max_coord.x);
    let y0 = min(g0y * 2, max_coord.y);
    let y1 = min(g1y * 2, max_coord.y);
    if (center_coord.x == x0 || center_coord.x == x1) && (center_coord.y == y0 || center_coord.y == y1) {
        let gx = select(g1x, g0x, center_coord.x == x0);
        let gy = select(g1y, g0y, center_coord.y == y0);
        return textureLoad(coarse_radiance, vec2i(gx, gy), 0);
    }
    if center_coc <= 4.0 {
        return gather_single(center_coord);
    }
    let tx = f32(center_coord.x - x0) / f32(max(x1 - x0, 1));
    let ty = f32(center_coord.y - y0) / f32(max(y1 - y0, 1));
    let z00 = linearize_depth_pre(textureLoad(depth_single, vec2i(x0, y0), 0), near, far, span, near_far, is_ortho);
    let z10 = linearize_depth_pre(textureLoad(depth_single, vec2i(x1, y0), 0), near, far, span, near_far, is_ortho);
    let z01 = linearize_depth_pre(textureLoad(depth_single, vec2i(x0, y1), 0), near, far, span, near_far, is_ortho);
    let z11 = linearize_depth_pre(textureLoad(depth_single, vec2i(x1, y1), 0), near, far, span, near_far, is_ortho);
    let w00 = bilateral_dof_weight(center_z, center_coc, z00, compute_coc_pre(z00, focus_distance, aperture, max_blur_px), (1.0 - tx) * (1.0 - ty));
    let w10 = bilateral_dof_weight(center_z, center_coc, z10, compute_coc_pre(z10, focus_distance, aperture, max_blur_px), tx * (1.0 - ty));
    let w01 = bilateral_dof_weight(center_z, center_coc, z01, compute_coc_pre(z01, focus_distance, aperture, max_blur_px), (1.0 - tx) * ty);
    let w11 = bilateral_dof_weight(center_z, center_coc, z11, compute_coc_pre(z11, focus_distance, aperture, max_blur_px), tx * ty);
    let wsum = w00 + w10 + w01 + w11;
    let c00 = textureLoad(coarse_radiance, vec2i(g0x, g0y), 0);
    let c10 = textureLoad(coarse_radiance, vec2i(g1x, g0y), 0);
    let c01 = textureLoad(coarse_radiance, vec2i(g0x, g1y), 0);
    let c11 = textureLoad(coarse_radiance, vec2i(g1x, g1y), 0);
    if wsum < 0.05 || dof_needs_full(c00, c10, c01, c11) {
        return gather_single(center_coord);
    }
    let acc = c00 * w00 + c10 * w10 + c01 * w01 + c11 * w11;
    return min(acc / wsum, vec4f(65504.0));
}

@fragment
fn fs_upsample_layered(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let size_i = vec2i(textureDimensions(radiance));
    let max_coord = size_i - vec2i(1);
    let center_coord = clamp(vec2i(floor(position.xy)), vec2i(0), max_coord);
    let center = textureLoad(focus_map, center_coord, 0).xy;
    let center_z = center.x;
    let center_coc = center.y;
    if center_coc <= 1e-4 {
        return textureLoad(radiance, center_coord, 0);
    }
    let gw = size_i.x / 2 + 1;
    let gh = size_i.y / 2 + 1;
    let g0x = center_coord.x / 2;
    let g0y = center_coord.y / 2;
    let g1x = min(g0x + 1, gw - 1);
    let g1y = min(g0y + 1, gh - 1);
    let x0 = min(g0x * 2, max_coord.x);
    let x1 = min(g1x * 2, max_coord.x);
    let y0 = min(g0y * 2, max_coord.y);
    let y1 = min(g1y * 2, max_coord.y);
    if (center_coord.x == x0 || center_coord.x == x1) && (center_coord.y == y0 || center_coord.y == y1) {
        let gx = select(g1x, g0x, center_coord.x == x0);
        let gy = select(g1y, g0y, center_coord.y == y0);
        return textureLoad(coarse_radiance, vec2i(gx, gy), 0);
    }
    if center_coc <= 4.0 {
        return gather_layered(center_coord);
    }
    let tx = f32(center_coord.x - x0) / f32(max(x1 - x0, 1));
    let ty = f32(center_coord.y - y0) / f32(max(y1 - y0, 1));
    let f00 = textureLoad(focus_map, vec2i(x0, y0), 0).xy;
    let f10 = textureLoad(focus_map, vec2i(x1, y0), 0).xy;
    let f01 = textureLoad(focus_map, vec2i(x0, y1), 0).xy;
    let f11 = textureLoad(focus_map, vec2i(x1, y1), 0).xy;
    let w00 = bilateral_dof_weight(center_z, center_coc, f00.x, f00.y, (1.0 - tx) * (1.0 - ty));
    let w10 = bilateral_dof_weight(center_z, center_coc, f10.x, f10.y, tx * (1.0 - ty));
    let w01 = bilateral_dof_weight(center_z, center_coc, f01.x, f01.y, (1.0 - tx) * ty);
    let w11 = bilateral_dof_weight(center_z, center_coc, f11.x, f11.y, tx * ty);
    let wsum = w00 + w10 + w01 + w11;
    let c00 = textureLoad(coarse_radiance, vec2i(g0x, g0y), 0);
    let c10 = textureLoad(coarse_radiance, vec2i(g1x, g0y), 0);
    let c01 = textureLoad(coarse_radiance, vec2i(g0x, g1y), 0);
    let c11 = textureLoad(coarse_radiance, vec2i(g1x, g1y), 0);
    if wsum < 0.05 || dof_needs_full(c00, c10, c01, c11) {
        return gather_layered(center_coord);
    }
    let acc = c00 * w00 + c10 * w10 + c01 * w01 + c11 * w11;
    return min(acc / wsum, vec4f(65504.0));
}
