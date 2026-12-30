const PI: f32 = 3.141592653589793;
const HALF_PI: f32 = 1.5707963267948966;
const TAU: f32 = 6.283185307179586;

const KERNEL: array<vec3f, 16> = array<vec3f, 16>(
    vec3f(0.0230965, 0.0000000, 0.0981993),
    vec3f(-0.0311263, 0.0285143, 0.0993111),
    vec3f(0.0053103, -0.0605076, 0.1057732),
    vec3f(0.0505550, 0.0659401, 0.1164650),
    vec3f(-0.1093754, -0.0193470, 0.1302660),
    vec3f(0.1229892, -0.0782357, 0.1460555),
    vec3f(-0.0487712, 0.1814266, 0.1627129),
    vec3f(-0.1096283, -0.2110827, 0.1791176),
    vec3f(0.2780533, 0.1015446, 0.1941490),
    vec3f(-0.3350769, 0.1383149, 0.2066866),
    vec3f(0.1853637, -0.3961114, 0.2156096),
    vec3f(0.1557564, 0.4965761, 0.2197975),
    vec3f(-0.5291467, -0.3066513, 0.2181297),
    vec3f(0.6939113, -0.1525545, 0.2094856),
    vec3f(-0.4697224, 0.6681318, 0.1927446),
    vec3f(-0.1194877, -0.9220786, 0.1667860),
);

struct SsaoParams {
    proj: vec4f,
    inv_proj: vec4f,
    settings: vec4f,
    size: vec4u,
}

@group(0) @binding(0) var<uniform> params: SsaoParams;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var occ_tex: texture_2d<f32>;
@group(0) @binding(3) var depth_ms: texture_depth_multisampled_2d;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_depth_resolve(@builtin(position) position: vec4f) -> @builtin(frag_depth) f32 {
    let coord = vec2i(position.xy);
    let d0 = textureLoad(depth_ms, coord, 0);
    let d1 = textureLoad(depth_ms, coord, 1);
    let d2 = textureLoad(depth_ms, coord, 2);
    let d3 = textureLoad(depth_ms, coord, 3);
    return min(min(d0, d1), min(d2, d3));
}

fn load_depth(px: i32, py: i32) -> f32 {
    let clamped = clamp(vec2i(px, py), vec2i(0), vec2i(i32(params.size.x) - 1, i32(params.size.y) - 1));
    return textureLoad(depth_tex, clamped, 0);
}

fn view_z(d: f32) -> f32 {
    if params.settings.w > 0.5 {
        return (d - params.proj.w) / params.proj.z;
    }
    return -params.proj.w / (d + params.proj.z);
}

fn view_pos(px: i32, py: i32, d: f32) -> vec3f {
    let uv = (vec2f(f32(px), f32(py)) + 0.5) / vec2f(f32(params.size.x), f32(params.size.y));
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let vz = view_z(d);
    if params.settings.w > 0.5 {
        return vec3f(ndc.x * params.inv_proj.x, ndc.y * params.inv_proj.y, vz);
    }
    return vec3f(ndc.x * params.inv_proj.x * (-vz), ndc.y * params.inv_proj.y * (-vz), vz);
}

fn project_uv(p: vec3f) -> vec2f {
    var ndc: vec2f;
    if params.settings.w > 0.5 {
        ndc = vec2f(p.x * params.proj.x, p.y * params.proj.y);
    } else {
        ndc = vec2f(p.x * params.proj.x / (-p.z), p.y * params.proj.y / (-p.z));
    }
    return vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

fn normalize_or(value: vec3f, fallback: vec3f) -> vec3f {
    let length_squared = dot(value, value);
    if length_squared > 1e-20 && length_squared < 3.0e38 {
        return value * inverseSqrt(length_squared);
    }
    return fallback;
}

@fragment
fn fs_ssao(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let w = i32(params.size.x);
    let h = i32(params.size.y);
    let is_half = params.size.w != 0u;
    let px = select(i32(position.x), min(i32(position.x) * 2, w - 1), is_half);
    let py = select(i32(position.y), min(i32(position.y) * 2, h - 1), is_half);
    let dc = load_depth(px, py);
    if dc >= 1.0 {
        return vec4f(0.0, 0.0, 0.0, 1.0);
    }
    let p = view_pos(px, py, dc);

    let valid_l = px >= 1;
    let valid_r = px + 1 < w;
    let dl = select(1.0, load_depth(px - 1, py), valid_l);
    let dr = select(1.0, load_depth(px + 1, py), valid_r);
    let ok_l = valid_l && dl < 1.0;
    let ok_r = valid_r && dr < 1.0;
    var dp_dx = vec3f(1e-4, 0.0, 0.0);
    if ok_l && ok_r {
        if abs(dr - dc) < abs(dc - dl) {
            dp_dx = view_pos(px + 1, py, dr) - p;
        } else {
            dp_dx = p - view_pos(px - 1, py, dl);
        }
    } else if ok_r {
        dp_dx = view_pos(px + 1, py, dr) - p;
    } else if ok_l {
        dp_dx = p - view_pos(px - 1, py, dl);
    }

    let valid_u = py >= 1;
    let valid_d = py + 1 < h;
    let du = select(1.0, load_depth(px, py - 1), valid_u);
    let dd = select(1.0, load_depth(px, py + 1), valid_d);
    let ok_u = valid_u && du < 1.0;
    let ok_d = valid_d && dd < 1.0;
    var dp_dy = vec3f(0.0, 1e-4, 0.0);
    if ok_u && ok_d {
        if abs(du - dc) < abs(dc - dd) {
            dp_dy = view_pos(px, py - 1, du) - p;
        } else {
            dp_dy = p - view_pos(px, py + 1, dd);
        }
    } else if ok_u {
        dp_dy = view_pos(px, py - 1, du) - p;
    } else if ok_d {
        dp_dy = p - view_pos(px, py + 1, dd);
    }

    let normal = normalize_or(cross(dp_dx, dp_dy), vec3f(0.0, 0.0, 1.0));
    let noise = fract(52.982918 * fract(0.06711056 * f32(px) + 0.00583715 * f32(py)));
    let radius = params.settings.x;
    let bias = params.settings.z;
    let is_ortho = params.settings.w > 0.5;
    if params.size.z != 0u {
        let view_dir = select(normalize_or(-p, vec3f(0.0, 0.0, 1.0)), vec3f(0.0, 0.0, 1.0), is_ortho);
        let proj_scale = select(params.proj.y * f32(h) * 0.5 / max(-p.z, 1e-4), params.proj.y * f32(h) * 0.5, is_ortho);
        let screen_radius = clamp(radius * proj_scale, 2.0, 64.0);
        let max_dist = max(radius * 2.0, 1e-4);
        var vis_sum = 0.0;
        for (var s = 0u; s < 4u; s++) {
            let phi = (noise + f32(s) * 0.25) * PI;
            let dir = vec2f(cos(phi), sin(phi));
            let slice_n = normalize_or(cross(vec3f(dir.x, -dir.y, 0.0), view_dir), vec3f(0.0, 1.0, 0.0));
            let proj_n = normal - slice_n * dot(normal, slice_n);
            let proj_n_len = length(proj_n);
            if proj_n_len < 1e-5 {
                vis_sum += 1.0;
                continue;
            }
            let ortho_dir = normalize_or(cross(view_dir, slice_n), vec3f(1.0, 0.0, 0.0));
            let cos_n = clamp(dot(proj_n, view_dir) / proj_n_len, -1.0, 1.0);
            let n_angle = select(-1.0, 1.0, dot(proj_n, ortho_dir) >= 0.0) * acos(cos_n);
            var h1 = -1.0;
            var h2 = -1.0;
            for (var step = 1u; step <= 4u; step++) {
                let step_px = max(f32(step) * (screen_radius * 0.25), 1.0);
                let ox = i32(round(dir.x * step_px));
                let oy = i32(round(dir.y * step_px));
                let sx1 = px + ox;
                let sy1 = py + oy;
                if sx1 >= 0 && sx1 < w && sy1 >= 0 && sy1 < h {
                    let sd = load_depth(sx1, sy1);
                    if sd < 1.0 {
                        let v = view_pos(sx1, sy1, sd) - p;
                        let dist = length(v);
                        if dist > 1e-4 && dist < max_dist {
                            let ratio = dist / max_dist;
                            let falloff = clamp(1.0 - ratio * ratio, 0.0, 1.0);
                            let hcos = dot(v / dist, view_dir) - bias;
                            h1 = max(h1, mix(-1.0, hcos, falloff));
                        }
                    }
                }
                let sx2 = px - ox;
                let sy2 = py - oy;
                if sx2 >= 0 && sx2 < w && sy2 >= 0 && sy2 < h {
                    let sd = load_depth(sx2, sy2);
                    if sd < 1.0 {
                        let v = view_pos(sx2, sy2, sd) - p;
                        let dist = length(v);
                        if dist > 1e-4 && dist < max_dist {
                            let ratio = dist / max_dist;
                            let falloff = clamp(1.0 - ratio * ratio, 0.0, 1.0);
                            let hcos = dot(v / dist, view_dir) - bias;
                            h2 = max(h2, mix(-1.0, hcos, falloff));
                        }
                    }
                }
            }
            let a1 = n_angle + max(-acos(clamp(h2, -1.0, 1.0)) - n_angle, -HALF_PI);
            let a2 = n_angle + min(acos(clamp(h1, -1.0, 1.0)) - n_angle, HALF_PI);
            let sin_n = sin(n_angle);
            let vis1 = 0.25 * (-cos(2.0 * a1 - n_angle) + cos_n + 2.0 * a1 * sin_n);
            let vis2 = 0.25 * (-cos(2.0 * a2 - n_angle) + cos_n + 2.0 * a2 * sin_n);
            vis_sum += proj_n_len * clamp(vis1 + vis2, 0.0, 1.0);
        }
        let visibility = clamp(vis_sum * 0.25, 0.0, 1.0);
        return vec4f(clamp(1.0 - visibility, 0.0, 1.0), 0.0, 0.0, 1.0);
    }

    let angle = noise * TAU;
    let rvec = vec3f(cos(angle), sin(angle), 0.0);
    var tangent = rvec - normal * dot(normal, rvec);
    if dot(tangent, tangent) < 1e-8 {
        let fallback = select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(normal.x) < 0.9);
        tangent = fallback - normal * dot(normal, fallback);
    }
    tangent = normalize_or(tangent, vec3f(1.0, 0.0, 0.0));
    let bitangent = cross(normal, tangent);

    var occlusion = 0.0;
    for (var i = 0u; i < 16u; i++) {
        let k = KERNEL[i];
        let sample_pos = p + (tangent * k.x + bitangent * k.y + normal * k.z) * radius;
        if !is_ortho && sample_pos.z >= -1e-4 {
            continue;
        }
        let suv = project_uv(sample_pos);
        if suv.x < 0.0 || suv.x >= 1.0 || suv.y < 0.0 || suv.y >= 1.0 {
            continue;
        }
        let sx = clamp(i32(floor(suv.x * f32(w))), 0, w - 1);
        let sy = clamp(i32(floor(suv.y * f32(h))), 0, h - 1);
        let sd = load_depth(sx, sy);
        if sd >= 1.0 {
            continue;
        }
        let sz = view_z(sd);
        if sz >= sample_pos.z + bias {
            let range_check = smoothstep(0.0, 1.0, radius / max(abs(p.z - sz), 1e-4));
            occlusion += range_check;
        }
    }
    return vec4f(clamp(occlusion / 16.0, 0.0, 1.0), 0.0, 0.0, 1.0);
}

@fragment
fn fs_ssao_blur(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let px = i32(position.x);
    let py = i32(position.y);
    let w = i32(params.size.x);
    let h = i32(params.size.y);
    let dc = load_depth(px, py);
    if dc >= 1.0 {
        return vec4f(1.0);
    }
    let vzc = view_z(dc);
    let inv_scale = 1.0 / max(params.settings.x * 0.5, 1e-4);
    var sum = 0.0;
    var wsum = 0.0;
    var nearest = vec2f(1e30, 0.0);
    if params.size.w == 0u {
        for (var dy = -1; dy <= 1; dy++) {
            let ny = clamp(py + dy, 0, h - 1);
            for (var dx = -1; dx <= 1; dx++) {
                let nx = clamp(px + dx, 0, w - 1);
                let dn = load_depth(nx, ny);
                if dn < 1.0 {
                    let vzn = view_z(dn);
                    let diff = abs(vzc - vzn) * inv_scale;
                    let weight = exp(-2.0 * diff * diff);
                    sum += textureLoad(occ_tex, vec2i(nx, ny), 0).x * weight;
                    wsum += weight;
                }
            }
        }
    } else {
        let gw = w / 2 + 1;
        let gh = h / 2 + 1;
        let gx0 = px / 2;
        let gy0 = py / 2;
        let dx_hi = select(1, 2, (px & 1) != 0);
        let dy_hi = select(1, 2, (py & 1) != 0);
        for (var dy = -1; dy <= dy_hi; dy++) {
            let gy = gy0 + dy;
            if gy < 0 || gy >= gh {
                continue;
            }
            let sy = min(gy * 2, h - 1);
            let dpy = f32(sy - py);
            for (var dx = -1; dx <= dx_hi; dx++) {
                let gx = gx0 + dx;
                if gx < 0 || gx >= gw {
                    continue;
                }
                let sx = min(gx * 2, w - 1);
                let dn = load_depth(sx, sy);
                if dn < 1.0 {
                    let dpx = f32(sx - px);
                    let vzn = view_z(dn);
                    let diff = abs(vzc - vzn) * inv_scale;
                    let spatial = exp(-0.25 * (dpx * dpx + dpy * dpy));
                    let weight = exp(-2.0 * diff * diff) * spatial;
                    let occ_val = textureLoad(occ_tex, vec2i(gx, gy), 0).x;
                    sum += occ_val * weight;
                    wsum += weight;
                    if diff < nearest.x {
                        nearest = vec2f(diff, occ_val);
                    }
                }
            }
        }
    }
    let occ = select(sum / max(wsum, 1e-4), nearest.y, wsum < 1e-4);
    let ao = clamp(1.0 - occ * params.settings.y, 0.0, 1.0);
    return vec4f(ao, ao, ao, 1.0);
}

fn ssr_normal(px: i32, py: i32, w: i32, h: i32, dc: f32, p: vec3f) -> vec3f {
    let valid_l = px >= 1;
    let valid_r = px + 1 < w;
    let dl = select(1.0, load_depth(px - 1, py), valid_l);
    let dr = select(1.0, load_depth(px + 1, py), valid_r);
    let ok_l = valid_l && dl < 1.0;
    let ok_r = valid_r && dr < 1.0;
    var dp_dx = vec3f(1e-4, 0.0, 0.0);
    if ok_l && ok_r {
        if abs(dr - dc) < abs(dc - dl) {
            dp_dx = view_pos(px + 1, py, dr) - p;
        } else {
            dp_dx = p - view_pos(px - 1, py, dl);
        }
    } else if ok_r {
        dp_dx = view_pos(px + 1, py, dr) - p;
    } else if ok_l {
        dp_dx = p - view_pos(px - 1, py, dl);
    }

    let valid_u = py >= 1;
    let valid_d = py + 1 < h;
    let du = select(1.0, load_depth(px, py - 1), valid_u);
    let dd = select(1.0, load_depth(px, py + 1), valid_d);
    let ok_u = valid_u && du < 1.0;
    let ok_d = valid_d && dd < 1.0;
    var dp_dy = vec3f(0.0, 1e-4, 0.0);
    if ok_u && ok_d {
        if abs(du - dc) < abs(dc - dd) {
            dp_dy = view_pos(px, py - 1, du) - p;
        } else {
            dp_dy = p - view_pos(px, py + 1, dd);
        }
    } else if ok_u {
        dp_dy = view_pos(px, py - 1, du) - p;
    } else if ok_d {
        dp_dy = p - view_pos(px, py + 1, dd);
    }
    return normalize_or(cross(dp_dx, dp_dy), vec3f(0.0, 0.0, 1.0));
}

@fragment
fn fs_ssr(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let px = i32(position.x);
    let py = i32(position.y);
    let w = i32(params.size.x);
    let h = i32(params.size.y);
    let center = textureLoad(occ_tex, vec2i(px, py), 0);
    let strength = clamp(params.settings.x, 0.0, 1.0);
    let dc = load_depth(px, py);
    if dc >= 1.0 || center.w <= 0.0 || strength <= 0.0 {
        return center;
    }
    let is_ortho = params.settings.w > 0.5;
    let p = view_pos(px, py, dc);
    let view_dir = select(normalize_or(-p, vec3f(0.0, 0.0, 1.0)), vec3f(0.0, 0.0, 1.0), is_ortho);
    let raw_n = ssr_normal(px, py, w, h, dc, p);
    let n = select(raw_n, -raw_n, dot(raw_n, view_dir) < 0.0);
    let refl = normalize_or(reflect(-view_dir, n), n);
    let max_dist = max(params.settings.y, 0.1);
    let step_len = max_dist / 32.0;
    let thickness = max(step_len * 1.5, abs(p.z) * 0.03);
    let origin = p + n * max(abs(p.z) * 0.01, 0.01);
    let jitter = fract(52.982918 * fract(0.06711056 * f32(px) + 0.00583715 * f32(py)));
    var prev_p = origin;
    var hit = false;
    var hit_x = px;
    var hit_y = py;
    var hit_uv = vec2f(0.5);
    var hit_dist = max_dist;
    for (var i = 1u; i <= 32u; i++) {
        let dist = step_len * (f32(i) - 0.5 + 0.5 * jitter);
        let ray_p = origin + refl * dist;
        if !is_ortho && ray_p.z >= -0.01 {
            break;
        }
        let suv = project_uv(ray_p);
        if suv.x < 0.0 || suv.x >= 1.0 || suv.y < 0.0 || suv.y >= 1.0 {
            break;
        }
        let sx = clamp(i32(floor(suv.x * f32(w))), 0, w - 1);
        let sy = clamp(i32(floor(suv.y * f32(h))), 0, h - 1);
        if sx != px || sy != py {
            let sd = load_depth(sx, sy);
            if sd < 1.0 {
                let scene_z = view_z(sd);
                let diff = scene_z - ray_p.z;
                if diff > 0.0 && diff < thickness {
                    var lo = prev_p;
                    var hi = ray_p;
                    hit_x = sx;
                    hit_y = sy;
                    hit_uv = suv;
                    hit_dist = dist;
                    for (var b = 0u; b < 4u; b++) {
                        let mid = (lo + hi) * 0.5;
                        let muv = project_uv(mid);
                        if muv.x >= 0.0 && muv.x < 1.0 && muv.y >= 0.0 && muv.y < 1.0 {
                            let mx = clamp(i32(floor(muv.x * f32(w))), 0, w - 1);
                            let my = clamp(i32(floor(muv.y * f32(h))), 0, h - 1);
                            let md = load_depth(mx, my);
                            if md < 1.0 && view_z(md) > mid.z {
                                hi = mid;
                                hit_x = mx;
                                hit_y = my;
                                hit_uv = muv;
                                hit_dist = length(mid - origin);
                            } else {
                                lo = mid;
                            }
                        } else {
                            lo = mid;
                        }
                    }
                    hit = true;
                    break;
                }
            }
        }
        prev_p = ray_p;
    }
    if !hit {
        return center;
    }
    let hit_rad = textureLoad(occ_tex, vec2i(hit_x, hit_y), 0);
    if hit_rad.w <= 0.0 {
        return center;
    }
    let edge = min(min(hit_uv.x, 1.0 - hit_uv.x), min(hit_uv.y, 1.0 - hit_uv.y));
    let edge_fade = smoothstep(0.0, 0.1, edge);
    let dist_fade = 1.0 - clamp(hit_dist / max_dist, 0.0, 1.0);
    let fresnel = mix(0.35, 1.0, pow(1.0 - clamp(dot(n, view_dir), 0.0, 1.0), 3.0));
    let weight = clamp(strength * fresnel * edge_fade * dist_fade, 0.0, 1.0);
    let base_col = center.xyz / center.w;
    let hit_col = hit_rad.xyz / hit_rad.w;
    let blended = mix(base_col, hit_col, weight);
    return vec4f(blended * center.w, center.w);
}
