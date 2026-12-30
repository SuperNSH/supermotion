struct Frame {
    width: u32,
    height: u32,
    planar: u32,
    pitch: u32,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> planes: array<u32>;
@group(0) @binding(2) var<uniform> frame: Frame;
@group(0) @binding(3) var plane_y: texture_storage_2d<r8unorm, write>;
@group(0) @binding(4) var plane_uv: texture_storage_2d<rg8unorm, write>;

fn rgb(x: i32, y: i32) -> vec3<i32> {
    let texel = textureLoad(picture, vec2<i32>(x, y), 0);
    return vec3<i32>(round(texel.rgb * 255.0));
}

fn luma(c: vec3<i32>) -> u32 {
    return u32(16 + ((187 * c.r + 629 * c.g + 63 * c.b + 512) >> 10u));
}

fn blue(c: vec3<i32>) -> i32 {
    return 128 + ((-103 * c.r - 347 * c.g + 450 * c.b + 512) >> 10u);
}

fn red(c: vec3<i32>) -> i32 {
    return 128 + ((450 * c.r - 409 * c.g - 41 * c.b + 512) >> 10u);
}

fn pack(a: u32, b: u32, c: u32, d: u32) -> u32 {
    return a | (b << 8u) | (c << 16u) | (d << 24u);
}

@compute @workgroup_size(16, 4)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let x = id.x * 8u;
    let y = id.y * 2u;
    if (x >= frame.width || y >= frame.height) {
        return;
    }
    let stride = select(frame.width, frame.pitch, frame.pitch > 0u);
    let ix = i32(x);
    let iy0 = i32(y);
    let iy1 = iy0 + 1;

    let c0 = rgb(ix, iy0);
    let c1 = rgb(ix + 1, iy0);
    let c2 = rgb(ix + 2, iy0);
    let c3 = rgb(ix + 3, iy0);
    let c4 = rgb(ix + 4, iy0);
    let c5 = rgb(ix + 5, iy0);
    let c6 = rgb(ix + 6, iy0);
    let c7 = rgb(ix + 7, iy0);

    let word0 = (y * stride + x) >> 2u;
    planes[word0] = pack(luma(c0), luma(c1), luma(c2), luma(c3));
    planes[word0 + 1u] = pack(luma(c4), luma(c5), luma(c6), luma(c7));

    var sb0 = blue(c0) + blue(c1);
    var sb1 = blue(c2) + blue(c3);
    var sb2 = blue(c4) + blue(c5);
    var sb3 = blue(c6) + blue(c7);
    var sr0 = red(c0) + red(c1);
    var sr1 = red(c2) + red(c3);
    var sr2 = red(c4) + red(c5);
    var sr3 = red(c6) + red(c7);

    let d0 = rgb(ix, iy1);
    let d1 = rgb(ix + 1, iy1);
    let d2 = rgb(ix + 2, iy1);
    let d3 = rgb(ix + 3, iy1);
    let d4 = rgb(ix + 4, iy1);
    let d5 = rgb(ix + 5, iy1);
    let d6 = rgb(ix + 6, iy1);
    let d7 = rgb(ix + 7, iy1);

    let word1 = ((y + 1u) * stride + x) >> 2u;
    planes[word1] = pack(luma(d0), luma(d1), luma(d2), luma(d3));
    planes[word1 + 1u] = pack(luma(d4), luma(d5), luma(d6), luma(d7));

    sb0 += blue(d0) + blue(d1);
    sb1 += blue(d2) + blue(d3);
    sb2 += blue(d4) + blue(d5);
    sb3 += blue(d6) + blue(d7);
    sr0 += red(d0) + red(d1);
    sr1 += red(d2) + red(d3);
    sr2 += red(d4) + red(d5);
    sr3 += red(d6) + red(d7);

    let b0 = u32((sb0 + 2) / 4);
    let b1 = u32((sb1 + 2) / 4);
    let b2 = u32((sb2 + 2) / 4);
    let b3 = u32((sb3 + 2) / 4);
    let r0 = u32((sr0 + 2) / 4);
    let r1 = u32((sr1 + 2) / 4);
    let r2 = u32((sr2 + 2) / 4);
    let r3 = u32((sr3 + 2) / 4);

    let luma_bytes = stride * frame.height;
    if (frame.planar == 1u) {
        let at = (y >> 1u) * (stride >> 1u) + (x >> 1u);
        planes[(luma_bytes + at) >> 2u] = pack(b0, b1, b2, b3);
        planes[(luma_bytes + (luma_bytes >> 2u) + at) >> 2u] = pack(r0, r1, r2, r3);
    } else {
        let at = (luma_bytes + (y >> 1u) * stride + x) >> 2u;
        planes[at] = pack(b0, r0, b1, r1);
        planes[at + 1u] = pack(b2, r2, b3, r3);
    }
}

@compute @workgroup_size(16, 4)
fn main_biplanar(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(picture);
    let x = id.x * 2u;
    let y = id.y * 2u;
    if (x >= dims.x || y >= dims.y) {
        return;
    }
    let ix = i32(x);
    let iy = i32(y);

    let c00 = rgb(ix, iy);
    let c10 = rgb(ix + 1, iy);
    let c01 = rgb(ix, iy + 1);
    let c11 = rgb(ix + 1, iy + 1);

    textureStore(plane_y, vec2<i32>(ix, iy), vec4<f32>(f32(luma(c00)) / 255.0, 0.0, 0.0, 1.0));
    textureStore(plane_y, vec2<i32>(ix + 1, iy), vec4<f32>(f32(luma(c10)) / 255.0, 0.0, 0.0, 1.0));
    textureStore(plane_y, vec2<i32>(ix, iy + 1), vec4<f32>(f32(luma(c01)) / 255.0, 0.0, 0.0, 1.0));
    textureStore(plane_y, vec2<i32>(ix + 1, iy + 1), vec4<f32>(f32(luma(c11)) / 255.0, 0.0, 0.0, 1.0));

    let sb = blue(c00) + blue(c10) + blue(c01) + blue(c11);
    let sr = red(c00) + red(c10) + red(c01) + red(c11);
    let u = u32((sb + 2) / 4);
    let v = u32((sr + 2) / 4);
    textureStore(plane_uv, vec2<i32>(i32(id.x), i32(id.y)), vec4<f32>(f32(u) / 255.0, f32(v) / 255.0, 0.0, 1.0));
}

struct DecodeParams {
    width: u32,
    height: u32,
    format: u32,
    matrix: u32,
    full_range: u32,
    transfer: u32,
    tone_mapping: u32,
    wide_gamut: u32,
    siting_left: u32,
    siting_top: u32,
    peak_nits: f32,
    _pad: u32,
}

@group(0) @binding(5) var<storage, read> src_planes: array<u32>;
@group(0) @binding(6) var<uniform> decode_params: DecodeParams;
@group(0) @binding(7) var dst_rgba: texture_storage_2d<rgba8unorm, write>;

fn read_u8(byte_off: u32) -> u32 {
    return (src_planes[byte_off >> 2u] >> ((byte_off & 3u) * 8u)) & 0xFFu;
}

fn read_u16_le(byte_off: u32) -> u32 {
    return read_u8(byte_off) | (read_u8(byte_off + 1u) << 8u);
}

fn read_luma(x: u32, y: u32, w: u32, fmt: u32) -> f32 {
    let idx = y * w + x;
    if (fmt == 1u) {
        return f32(read_u16_le(idx * 2u) >> 6u);
    }
    if (fmt == 3u) {
        return f32(read_u16_le(idx * 2u) & 1023u);
    }
    return f32(read_u8(idx));
}

fn read_chroma(cx: u32, cy: u32, w: u32, h: u32, fmt: u32) -> vec2<f32> {
    let cw = (w + 1u) >> 1u;
    let ch = (h + 1u) >> 1u;
    let y_count = w * h;
    let c_count = cw * ch;
    let c_idx = cy * cw + cx;
    if (fmt == 0u) {
        let base = y_count + c_idx * 2u;
        return vec2<f32>(f32(read_u8(base)), f32(read_u8(base + 1u)));
    }
    if (fmt == 1u) {
        let base = (y_count + c_idx * 2u) * 2u;
        return vec2<f32>(f32(read_u16_le(base) >> 6u), f32(read_u16_le(base + 2u) >> 6u));
    }
    if (fmt == 2u) {
        return vec2<f32>(f32(read_u8(y_count + c_idx)), f32(read_u8(y_count + c_count + c_idx)));
    }
    let u_base = (y_count + c_idx) * 2u;
    let v_base = (y_count + c_count + c_idx) * 2u;
    return vec2<f32>(f32(read_u16_le(u_base) & 1023u), f32(read_u16_le(v_base) & 1023u));
}

fn luma_weights(matrix: u32) -> vec2<f32> {
    if (matrix == 1u) {
        return vec2<f32>(0.2126, 0.0722);
    }
    if (matrix == 2u) {
        return vec2<f32>(0.2627, 0.0593);
    }
    if (matrix == 3u) {
        return vec2<f32>(0.212, 0.087);
    }
    if (matrix == 4u) {
        return vec2<f32>(0.30, 0.11);
    }
    return vec2<f32>(0.299, 0.114);
}

fn srgb_to_linear_scalar(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn linear_to_srgb_scalar(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.0031308) {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

fn pq_to_nits(code: f32) -> f32 {
    let m1 = 2610.0 / 16384.0;
    let m2 = 2523.0 / 4096.0 * 128.0;
    let c1 = 3424.0 / 4096.0;
    let c2 = 2413.0 / 4096.0 * 32.0;
    let c3 = 2392.0 / 4096.0 * 32.0;
    let p = pow(max(code, 0.0), 1.0 / m2);
    let num = max(p - c1, 0.0);
    let den = max(c2 - c3 * p, 1e-6);
    return 10000.0 * pow(num / den, 1.0 / m1);
}

fn nits_to_pq(nits: f32) -> f32 {
    let m1 = 2610.0 / 16384.0;
    let m2 = 2523.0 / 4096.0 * 128.0;
    let c1 = 3424.0 / 4096.0;
    let c2 = 2413.0 / 4096.0 * 32.0;
    let c3 = 2392.0 / 4096.0 * 32.0;
    let p = pow(max(nits, 0.0) / 10000.0, m1);
    return pow((c1 + c2 * p) / (1.0 + c3 * p), m2);
}

fn hlg_to_scene_scalar(code: f32) -> f32 {
    let a = 0.17883277;
    let b = 1.0 - 4.0 * a;
    let c = 0.5 - a * log(4.0 * a);
    let x = max(code, 0.0);
    if (x <= 0.5) {
        return x * x / 3.0;
    }
    return (exp((x - c) / a) + b) / 12.0;
}

fn bt2020_to_bt709(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        1.660491 * c.r - 0.5876411 * c.g - 0.0728499 * c.b,
        -0.1245505 * c.r + 1.1328999 * c.g - 0.0083494 * c.b,
        -0.0181508 * c.r - 0.1005789 * c.g + 1.1187297 * c.b,
    );
}

fn into_gamut(c: vec3<f32>) -> vec3<f32> {
    let lowest = min(c.r, min(c.g, c.b));
    if (lowest >= 0.0) {
        return c;
    }
    let lum = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    if (lum <= 0.0) {
        return vec3<f32>(0.0);
    }
    let keep = lum / (lum - lowest);
    return vec3<f32>(lum) + (c - vec3<f32>(lum)) * keep;
}

fn bt2390(nits: f32, source_peak: f32, target_peak: f32) -> f32 {
    if (source_peak <= target_peak) {
        return nits;
    }
    let source = nits_to_pq(source_peak);
    let target_norm = nits_to_pq(target_peak) / source;
    let level = min(nits_to_pq(nits) / source, 1.0);
    let knee = 1.5 * target_norm - 0.5;
    if (level <= knee) {
        return nits;
    }
    let t = (level - knee) / max(1.0 - knee, 1e-6);
    let t2 = t * t;
    let t3 = t2 * t;
    let rolled = (2.0 * t3 - 3.0 * t2 + 1.0) * knee
        + (t3 - 2.0 * t2 + t) * (1.0 - knee)
        + (-2.0 * t3 + 3.0 * t2) * target_norm;
    return pq_to_nits(rolled * source);
}

fn aces_tonemap(color: vec3<f32>) -> vec3<f32> {
    let c = max(color, vec3<f32>(0.0));
    let v = vec3<f32>(
        0.59719 * c.r + 0.35458 * c.g + 0.04823 * c.b,
        0.07600 * c.r + 0.90834 * c.g + 0.01566 * c.b,
        0.02840 * c.r + 0.13383 * c.g + 0.83777 * c.b,
    );
    let a = v * (v + vec3<f32>(0.0245786)) - vec3<f32>(0.000090537);
    let b = v * (0.983729 * v + vec3<f32>(0.432951)) + vec3<f32>(0.238081);
    let r = a / b;
    let mapped_rgb = vec3<f32>(
        1.60475 * r.r - 0.53108 * r.g - 0.07367 * r.b,
        -0.10208 * r.r + 1.10813 * r.g - 0.00605 * r.b,
        -0.00327 * r.r - 0.07276 * r.g + 1.07602 * r.b,
    );
    return clamp(mapped_rgb, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn neutral_tonemap(color_in: vec3<f32>) -> vec3<f32> {
    let c0 = max(color_in, vec3<f32>(0.0));
    let start = 0.8 - 0.04;
    let desat = 0.15;
    let low = min(c0.r, min(c0.g, c0.b));
    let offset = select(0.04, low - 6.25 * low * low, low < 0.08);
    let c = c0 - vec3<f32>(offset);
    let peak = max(c.r, max(c.g, c.b));
    if (peak < start) {
        return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let room = 1.0 - start;
    let new_peak = 1.0 - room * room / (peak + room - start);
    let scaled = c * (new_peak / peak);
    let fade = 1.0 - 1.0 / (desat * (peak - new_peak) + 1.0);
    return clamp(mix(scaled, vec3<f32>(new_peak), fade), vec3<f32>(0.0), vec3<f32>(1.0));
}

@compute @workgroup_size(16, 4)
fn decode_yuv_to_rgba(@builtin(global_invocation_id) id: vec3<u32>) {
    let x = id.x;
    let y = id.y;
    if (x >= decode_params.width || y >= decode_params.height) {
        return;
    }
    let w = decode_params.width;
    let h = decode_params.height;
    let fmt = decode_params.format;
    let cw = (w + 1u) >> 1u;
    let ch = (h + 1u) >> 1u;

    let y_even = (y & 1u) == 0u;
    let cy = y >> 1u;
    var cy0 = cy;
    var cy1 = cy;
    var w_v = 1.0;
    if (decode_params.siting_top != 0u) {
        if (!y_even) {
            cy1 = min(cy + 1u, ch - 1u);
            w_v = 0.5;
        }
    } else {
        w_v = 0.75;
        if (y_even) {
            cy1 = select(0u, cy - 1u, cy > 0u);
        } else {
            cy1 = min(cy + 1u, ch - 1u);
        }
    }

    let x_even = (x & 1u) == 0u;
    let cx = x >> 1u;
    var cx0 = cx;
    var cx1 = cx;
    var w_h = 1.0;
    if (decode_params.siting_left != 0u) {
        if (!x_even) {
            cx1 = min(cx + 1u, cw - 1u);
            w_h = 0.5;
        }
    } else {
        w_h = 0.75;
        if (x_even) {
            cx1 = select(0u, cx - 1u, cx > 0u);
        } else {
            cx1 = min(cx + 1u, cw - 1u);
        }
    }

    let c00 = read_chroma(cx0, cy0, w, h, fmt);
    let c10 = read_chroma(cx1, cy0, w, h, fmt);
    let c01 = read_chroma(cx0, cy1, w, h, fmt);
    let c11 = read_chroma(cx1, cy1, w, h, fmt);
    let uv_row0 = c00 * w_h + c10 * (1.0 - w_h);
    let uv_row1 = c01 * w_h + c11 * (1.0 - w_h);
    let uv = uv_row0 * w_v + uv_row1 * (1.0 - w_v);

    let y_sample = read_luma(x, y, w, fmt);
    let is_10bit = fmt == 1u || fmt == 3u;
    let step = select(1.0, 4.0, is_10bit);
    let full = select(255.0, 1023.0, is_10bit);
    let luma_range = select(219.0 * step, full, decode_params.full_range != 0u);
    let chroma_range = select(224.0 * step, full, decode_params.full_range != 0u);
    let luma_zero = select(16.0 * step, 0.0, decode_params.full_range != 0u);
    let chroma_zero = 128.0 * step;

    let luma_norm = (y_sample - luma_zero) / luma_range;
    let cb_norm = (uv.x - chroma_zero) / chroma_range;
    let cr_norm = (uv.y - chroma_zero) / chroma_range;

    let wts = luma_weights(decode_params.matrix);
    let kr = wts.x;
    let kb = wts.y;
    let kg = 1.0 - kr - kb;

    let r_code = luma_norm + 2.0 * (1.0 - kr) * cr_norm;
    let g_code = luma_norm - 2.0 * kb * (1.0 - kb) / kg * cb_norm - 2.0 * kr * (1.0 - kr) / kg * cr_norm;
    let b_code = luma_norm + 2.0 * (1.0 - kb) * cb_norm;
    let code = vec3<f32>(r_code, g_code, b_code);

    let is_hdr = decode_params.transfer != 0u || decode_params.wide_gamut != 0u;
    if (!is_hdr || decode_params.tone_mapping == 1u) {
        let sdr = clamp(code, vec3<f32>(0.0), vec3<f32>(1.0));
        textureStore(dst_rgba, vec2<i32>(i32(x), i32(y)), vec4<f32>(sdr, 1.0));
        return;
    }

    let c_clamped = clamp(code, vec3<f32>(0.0), vec3<f32>(1.0));
    var light: vec3<f32>;
    if (decode_params.transfer == 1u) {
        light = vec3<f32>(
            pq_to_nits(c_clamped.r) / 203.0,
            pq_to_nits(c_clamped.g) / 203.0,
            pq_to_nits(c_clamped.b) / 203.0,
        );
    } else if (decode_params.transfer == 2u) {
        let scene = vec3<f32>(
            hlg_to_scene_scalar(c_clamped.r),
            hlg_to_scene_scalar(c_clamped.g),
            hlg_to_scene_scalar(c_clamped.b),
        );
        let scene_y = max(0.2627 * scene.r + 0.678 * scene.g + 0.0593 * scene.b, 1e-6);
        let gain = pow(scene_y, 0.2) * 1000.0 / 203.0;
        light = scene * gain;
    } else {
        light = vec3<f32>(
            srgb_to_linear_scalar(c_clamped.r),
            srgb_to_linear_scalar(c_clamped.g),
            srgb_to_linear_scalar(c_clamped.b),
        );
    }

    if (decode_params.wide_gamut != 0u) {
        light = into_gamut(bt2020_to_bt709(light));
    }

    var mapped: vec3<f32>;
    if (decode_params.tone_mapping == 2u) {
        mapped = aces_tonemap(light);
    } else if (decode_params.tone_mapping == 3u) {
        mapped = neutral_tonemap(light);
    } else {
        var source_peak_nits = 203.0;
        if (decode_params.transfer == 1u) {
            source_peak_nits = clamp(decode_params.peak_nits, 203.0, 10000.0);
        } else if (decode_params.transfer == 2u) {
            source_peak_nits = 1000.0;
        }
        let peak = source_peak_nits / 203.0;
        let brightest = max(light.r, max(light.g, light.b));
        var gain = 1.0;
        if (brightest >= peak) {
            gain = 1.0 / brightest;
        } else if (brightest > 0.0) {
            let nits = max(brightest * 203.0, 1e-6);
            gain = bt2390(nits, source_peak_nits, 203.0) / nits;
        }
        mapped = light * gain;
    }

    let out_rgb = vec3<f32>(
        linear_to_srgb_scalar(mapped.r),
        linear_to_srgb_scalar(mapped.g),
        linear_to_srgb_scalar(mapped.b),
    );
    textureStore(dst_rgba, vec2<i32>(i32(x), i32(y)), vec4<f32>(out_rgb, 1.0));
}
