struct PostParams {
    grades: vec4f,
    grain: f32,
    seed: u32,
    width: u32,
    height: u32,
    lut_min: vec4f,
    lut_inv_span: vec4f,
    halation: vec4f,
    fx_extra: vec4f,
    fx_halftone: vec4f,
    fx_glitch: vec4f,
    fx_outline: vec4f,
    fx_outline_cfg: vec4f,
    fx_anamorphic: vec4f,
}

@group(0) @binding(0) var<uniform> post: PostParams;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var lut_tex: texture_3d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn grain_hash(px: u32, py: u32, seed: u32) -> f32 {
    var h = (px * 0x9E3779B1u) ^ (py * 0x85EBCA77u) ^ (seed * 0xC2B2AE3Du);
    h ^= h >> 16u;
    h *= 0x7FEB352Du;
    h ^= h >> 15u;
    h *= 0x846CA68Bu;
    h ^= h >> 16u;
    return f32(h >> 8u) * (2.0 / 16777215.0) - 1.0;
}

fn sample_lut(rgb: vec3f) -> vec3f {
    let size = post.lut_inv_span.w;
    let max_base = i32(size) - 2i;
    let norm = clamp((rgb - post.lut_min.xyz) * post.lut_inv_span.xyz, vec3f(0.0), vec3f(1.0));
    let scaled = norm * (size - 1.0);
    let x0 = min(i32(floor(scaled.x)), max_base);
    let y0 = min(i32(floor(scaled.y)), max_base);
    let z0 = min(i32(floor(scaled.z)), max_base);
    let fr = scaled.x - f32(x0);
    let fg = scaled.y - f32(y0);
    let fb = scaled.z - f32(z0);
    let c000 = textureLoad(lut_tex, vec3i(x0, y0, z0), 0i).rgb;
    let c111 = textureLoad(lut_tex, vec3i(x0 + 1i, y0 + 1i, z0 + 1i), 0i).rgb;
    if fr > fg {
        if fg > fb {
            let c100 = textureLoad(lut_tex, vec3i(x0 + 1i, y0, z0), 0i).rgb;
            let c110 = textureLoad(lut_tex, vec3i(x0 + 1i, y0 + 1i, z0), 0i).rgb;
            return c000 + fr * (c100 - c000) + fg * (c110 - c100) + fb * (c111 - c110);
        } else if fr > fb {
            let c100 = textureLoad(lut_tex, vec3i(x0 + 1i, y0, z0), 0i).rgb;
            let c101 = textureLoad(lut_tex, vec3i(x0 + 1i, y0, z0 + 1i), 0i).rgb;
            return c000 + fr * (c100 - c000) + fb * (c101 - c100) + fg * (c111 - c101);
        } else {
            let c001 = textureLoad(lut_tex, vec3i(x0, y0, z0 + 1i), 0i).rgb;
            let c101 = textureLoad(lut_tex, vec3i(x0 + 1i, y0, z0 + 1i), 0i).rgb;
            return c000 + fb * (c001 - c000) + fr * (c101 - c001) + fg * (c111 - c101);
        }
    } else if fb > fg {
        let c001 = textureLoad(lut_tex, vec3i(x0, y0, z0 + 1i), 0i).rgb;
        let c011 = textureLoad(lut_tex, vec3i(x0, y0 + 1i, z0 + 1i), 0i).rgb;
        return c000 + fb * (c001 - c000) + fg * (c011 - c001) + fr * (c111 - c011);
    } else if fb > fr {
        let c010 = textureLoad(lut_tex, vec3i(x0, y0 + 1i, z0), 0i).rgb;
        let c011 = textureLoad(lut_tex, vec3i(x0, y0 + 1i, z0 + 1i), 0i).rgb;
        return c000 + fg * (c010 - c000) + fb * (c011 - c010) + fr * (c111 - c011);
    } else {
        let c010 = textureLoad(lut_tex, vec3i(x0, y0 + 1i, z0), 0i).rgb;
        let c110 = textureLoad(lut_tex, vec3i(x0 + 1i, y0 + 1i, z0), 0i).rgb;
        return c000 + fg * (c010 - c000) + fr * (c110 - c010) + fb * (c111 - c110);
    }
}

fn luma709(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn srgb_to_linear(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

fn load_clamped(c: vec2i, last: vec2i) -> vec3f {
    return textureLoad(src, clamp(c, vec2i(0), last), 0).rgb;
}

fn glitch_hash(n: f32) -> f32 {
    return fract(sin(n * 127.1 + 311.7) * 43758.5453123);
}

fn smaa_blend(coord: vec2i, last: vec2i, rgb: vec3f) -> vec3f {
    let threshold = 0.05;
    let n = load_clamped(coord + vec2i(0, -1), last);
    let s = load_clamped(coord + vec2i(0, 1), last);
    let e = load_clamped(coord + vec2i(1, 0), last);
    let w = load_clamped(coord + vec2i(-1, 0), last);
    let lc = luma709(rgb);
    let ln = luma709(n);
    let ls = luma709(s);
    let le = luma709(e);
    let lw = luma709(w);
    let top = abs(lc - ln);
    let bottom = abs(lc - ls);
    let left = abs(lc - lw);
    let right = abs(lc - le);
    let max_h = max(top, bottom);
    let max_v = max(left, right);
    if max(max_h, max_v) < threshold {
        return rgb;
    }
    let horiz = max_h >= max_v;
    var step_along = vec2i(0, 1);
    var step_across = vec2i(1, 0);
    var neighbor = e;
    if horiz {
        step_along = vec2i(1, 0);
        let use_top = top >= bottom;
        step_across = select(vec2i(0, 1), vec2i(0, -1), use_top);
        neighbor = select(s, n, use_top);
    } else {
        let use_left = left >= right;
        step_across = select(vec2i(1, 0), vec2i(-1, 0), use_left);
        neighbor = select(e, w, use_left);
    }
    var d_neg = 0.0;
    var end_neg = 0.0;
    for (var i = 1; i <= 8; i++) {
        let p = coord - step_along * i;
        let la = luma709(load_clamped(p, last));
        let lb = luma709(load_clamped(p + step_across, last));
        if abs(la - lb) < threshold {
            let lc_end = luma709(load_clamped(p + step_along, last));
            end_neg = select(0.0, 1.0, abs(lc_end - la) >= threshold);
            break;
        }
        d_neg = f32(i);
    }
    var d_pos = 0.0;
    var end_pos = 0.0;
    for (var i = 1; i <= 8; i++) {
        let p = coord + step_along * i;
        let la = luma709(load_clamped(p, last));
        let lb = luma709(load_clamped(p + step_across, last));
        if abs(la - lb) < threshold {
            let lc_end = luma709(load_clamped(p - step_along, last));
            end_pos = select(0.0, 1.0, abs(lc_end - la) >= threshold);
            break;
        }
        d_pos = f32(i);
    }
    let span = d_neg + d_pos + 1.0;
    let dist_nearest = min(d_neg, d_pos);
    let near_cross = select(end_pos, end_neg, d_neg <= d_pos);
    let area = clamp(0.5 - (dist_nearest + 0.5) / max(span, 1.0), 0.0, 0.5);
    let weight = area * mix(0.5, 1.0, near_cross);
    return mix(rgb, neighbor, weight);
}

@fragment
fn fs_pre(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let size = vec2f(f32(post.width), f32(post.height));
    let px = min(u32(floor(position.x)), post.width - 1u);
    let py = min(u32(floor(position.y)), post.height - 1u);
    let coord = vec2i(i32(px), i32(py));
    let last = vec2i(i32(post.width) - 1, i32(post.height) - 1);
    let center = textureLoad(src, coord, 0);
    let uv = (vec2f(f32(px), f32(py)) + 0.5) / size;

    var rgb = center.rgb;
    let glitch_amount = post.fx_halftone.w;
    if glitch_amount > 0.0 {
        let slice = floor(uv.y * 24.0);
        let h = glitch_hash(slice + post.fx_glitch.x * 17.0);
        let shift = select(0.0, (h - 0.5) * 0.08 * glitch_amount, abs(h - 0.5) > (0.5 - 0.35 * min(glitch_amount, 1.0)));
        let split = glitch_amount * 0.015;
        let uv_r = clamp(vec2f(uv.x + shift + split, uv.y), vec2f(0.0), vec2f(1.0));
        let uv_g = clamp(vec2f(uv.x + shift, uv.y), vec2f(0.0), vec2f(1.0));
        let uv_b = clamp(vec2f(uv.x + shift - split, uv.y), vec2f(0.0), vec2f(1.0));
        rgb = vec3f(
            textureSampleLevel(src, linear_sampler, uv_r, 0.0).r,
            textureSampleLevel(src, linear_sampler, uv_g, 0.0).g,
            textureSampleLevel(src, linear_sampler, uv_b, 0.0).b,
        );
    }

    if post.fx_extra.y > 0.5 {
        let n = load_clamped(coord + vec2i(0, -1), last);
        let s = load_clamped(coord + vec2i(0, 1), last);
        let e = load_clamped(coord + vec2i(1, 0), last);
        let w = load_clamped(coord + vec2i(-1, 0), last);
        let lc = luma709(rgb);
        let ln = luma709(n);
        let ls = luma709(s);
        let le = luma709(e);
        let lw = luma709(w);
        let l_min = min(lc, min(min(ln, ls), min(le, lw)));
        let l_max = max(lc, max(max(ln, ls), max(le, lw)));
        let l_range = l_max - l_min;
        if l_range > max(0.0312, l_max * 0.125) {
            let dir = vec2f(-(ln - ls), le - lw);
            let dir_len = max(abs(dir.x) + abs(dir.y), 1e-4);
            let offset = clamp(dir / dir_len, vec2f(-1.0), vec2f(1.0)) / size;
            let a = textureSampleLevel(src, linear_sampler, clamp(uv - offset * 0.5, vec2f(0.0), vec2f(1.0)), 0.0).rgb;
            let b = textureSampleLevel(src, linear_sampler, clamp(uv + offset * 0.5, vec2f(0.0), vec2f(1.0)), 0.0).rgb;
            rgb = mix(rgb, (a + b) * 0.5, 0.75);
        }
    }

    if post.fx_extra.z > 0.5 {
        rgb = smaa_blend(coord, last, rgb);
    }

    let sharpen = post.fx_extra.x;
    if sharpen > 0.0 {
        let n = load_clamped(coord + vec2i(0, -1), last);
        let s = load_clamped(coord + vec2i(0, 1), last);
        let e = load_clamped(coord + vec2i(1, 0), last);
        let w = load_clamped(coord + vec2i(-1, 0), last);
        let blur = (n + s + e + w) * 0.25;
        rgb = clamp(rgb + (rgb - blur) * sharpen, vec3f(0.0), vec3f(1.0));
    }

    return vec4f(rgb, center.a);
}

@fragment
fn fs_main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let size = vec2f(f32(post.width), f32(post.height));
    let px = min(u32(floor(position.x)), post.width - 1u);
    let py = min(u32(floor(position.y)), post.height - 1u);
    let coord = vec2i(i32(px), i32(py));
    let last = vec2i(i32(post.width) - 1, i32(post.height) - 1);
    let center = textureLoad(src, coord, 0);
    let uv = (vec2f(f32(px), f32(py)) + 0.5) / size;

    var rgb = center.rgb;
    let ca = post.grades.y;
    if ca > 0.0 {
        let dir = uv - 0.5;
        let uv_r = clamp(uv + dir * ca, vec2f(0.0), vec2f(1.0));
        let uv_b = clamp(uv - dir * ca, vec2f(0.0), vec2f(1.0));
        let r = textureSampleLevel(src, linear_sampler, uv_r, 0.0).r;
        let b = textureSampleLevel(src, linear_sampler, uv_b, 0.0).b;
        rgb = vec3f(r, rgb.g, b);
    }

    let halation = post.halation.x;
    if halation > 0.0 {
        let threshold = post.halation.y;
        let straight = i32(post.halation.z);
        let d = i32(post.halation.w);
        let taps = array<vec2i, 8>(
            vec2i(straight, 0),
            vec2i(d, d),
            vec2i(0, straight),
            vec2i(-d, d),
            vec2i(-straight, 0),
            vec2i(-d, -d),
            vec2i(0, -straight),
            vec2i(d, -d),
        );
        var halo = 0.0;
        for (var i = 0u; i < 8u; i++) {
            let s = load_clamped(coord + taps[i], last);
            let lum = luma709(srgb_to_linear(s));
            halo += max(lum - threshold, 0.0);
        }
        halo *= 0.125;
        rgb = clamp(rgb + vec3f(1.0, 0.35, 0.12) * (halo * halation), vec3f(0.0), vec3f(1.0));
    }

    let anamorphic_intensity = post.fx_outline_cfg.z;
    let anamorphic_length = post.fx_outline_cfg.w;
    if anamorphic_intensity > 0.0 && anamorphic_length > 0.0 {
        let raw_threshold = max(post.fx_outline_cfg.y, 0.0);
        let ldr_threshold = raw_threshold / (1.0 + raw_threshold);
        let inv_headroom = 1.0 / max(1.0 - ldr_threshold, 0.1);
        var streak = 0.0;
        var weight_sum = 0.0;
        for (var i = -8; i <= 8; i++) {
            let t = f32(i) * 0.125;
            let w = 1.0 - abs(t) * 0.75;
            let sx = uv.x + t * anamorphic_length;
            let s = textureSampleLevel(src, linear_sampler, clamp(vec2f(sx, uv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb;
            let lum = luma709(srgb_to_linear(s));
            streak += max(lum - ldr_threshold, 0.0) * inv_headroom * w;
            weight_sum += w;
        }
        streak /= max(weight_sum, 1e-4);
        rgb = clamp(rgb + post.fx_anamorphic.xyz * (streak * anamorphic_intensity), vec3f(0.0), vec3f(1.0));
    }

    let tilt_blur = post.fx_glitch.w;
    if tilt_blur > 0.0 {
        let focus = post.fx_glitch.y;
        let range = post.fx_glitch.z;
        let blur_w = smoothstep(range * 0.5, range + 0.001, abs(uv.y - focus));
        if blur_w > 0.0 {
            let radius = tilt_blur * blur_w;
            let off = vec2f(radius) / size;
            let b0 = textureSampleLevel(src, linear_sampler, clamp(uv + vec2f(off.x, 0.0), vec2f(0.0), vec2f(1.0)), 0.0).rgb;
            let b1 = textureSampleLevel(src, linear_sampler, clamp(uv - vec2f(off.x, 0.0), vec2f(0.0), vec2f(1.0)), 0.0).rgb;
            let b2 = textureSampleLevel(src, linear_sampler, clamp(uv + vec2f(0.0, off.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb;
            let b3 = textureSampleLevel(src, linear_sampler, clamp(uv - vec2f(0.0, off.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb;
            let blurred = (rgb + b0 + b1 + b2 + b3) * 0.2;
            rgb = mix(rgb, blurred, blur_w);
        }
    }

    let contrast = post.grades.w;
    if contrast != 1.0 {
        rgb = clamp((rgb - 0.5) * contrast + 0.5, vec3f(0.0), vec3f(1.0));
    }

    let saturation = post.grades.z;
    if saturation != 1.0 {
        let luma = luma709(rgb);
        rgb = clamp(vec3f(luma) + (rgb - vec3f(luma)) * saturation, vec3f(0.0), vec3f(1.0));
    }

    if post.lut_inv_span.w > 0.0 && post.lut_min.w > 0.0 {
        let graded = clamp(sample_lut(rgb), vec3f(0.0), vec3f(1.0));
        rgb = mix(rgb, graded, post.lut_min.w);
    }

    let outline_thickness = post.fx_outline.w;
    if outline_thickness > 0.0 {
        let step_px = max(i32(round(outline_thickness)), 1);
        let tl = luma709(load_clamped(coord + vec2i(-step_px, -step_px), last));
        let tc = luma709(load_clamped(coord + vec2i(0, -step_px), last));
        let tr = luma709(load_clamped(coord + vec2i(step_px, -step_px), last));
        let ml = luma709(load_clamped(coord + vec2i(-step_px, 0), last));
        let mr = luma709(load_clamped(coord + vec2i(step_px, 0), last));
        let bl = luma709(load_clamped(coord + vec2i(-step_px, step_px), last));
        let bc = luma709(load_clamped(coord + vec2i(0, step_px), last));
        let br = luma709(load_clamped(coord + vec2i(step_px, step_px), last));
        let gx = -tl - 2.0 * ml - bl + tr + 2.0 * mr + br;
        let gy = -tl - 2.0 * tc - tr + bl + 2.0 * bc + br;
        let edge = sqrt(gx * gx + gy * gy);
        let threshold = post.fx_outline_cfg.x;
        if edge > threshold {
            rgb = mix(rgb, post.fx_outline.xyz, clamp((edge - threshold) * 4.0, 0.0, 1.0));
        }
    }

    let halftone_scale = post.fx_halftone.x;
    if halftone_scale > 0.0 {
        let angle = post.fx_halftone.y;
        let c = cos(angle);
        let s = sin(angle);
        let centered = vec2f(f32(px), f32(py)) - size * 0.5;
        let rotated = vec2f(centered.x * c - centered.y * s, centered.x * s + centered.y * c);
        let cell = fract(rotated / halftone_scale) - vec2f(0.5);
        let dist = length(cell) * 2.0;
        let dot_r = sqrt(clamp(1.0 - luma709(rgb), 0.0, 1.0)) * post.fx_halftone.z;
        let ink = 1.0 - smoothstep(dot_r - 0.1, dot_r + 0.1, dist);
        rgb = rgb * (1.0 - ink * 0.85);
    }

    let vignette = post.grades.x;
    if vignette > 0.0 {
        let radius = length(uv * 2.0 - 1.0) / sqrt(2.0);
        let factor = 1.0 - vignette * smoothstep(0.35, 1.0, radius);
        rgb *= factor;
    }

    if post.grain > 0.0 {
        let noise = grain_hash(px, py, post.seed) * post.grain;
        rgb = clamp(rgb + vec3f(noise), vec3f(0.0), vec3f(1.0));
    }

    if post.fx_extra.w > 0.5 {
        let dither = (fract(52.9829189 * fract(dot(position.xy, vec2f(0.06711056, 0.00583715)))) - 0.5) / 255.0;
        rgb = clamp(rgb + vec3f(dither), vec3f(0.0), vec3f(1.0));
    }

    return vec4f(round(rgb * 255.0) / 255.0, center.a);
}
