struct Blend {
    width: u32,
    height: u32,
    count: u32,
    flags: u32,
    total: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    weights: array<vec4<u32>, 4>,
}

const CLEAR: u32 = 1u;
const TO_PIXELS: u32 = 2u;
const TO_TARGET: u32 = 4u;
const TO_YUV: u32 = 8u;
const YUV_PLANAR: u32 = 16u;
const RESOLVE: u32 = 14u;

@group(0) @binding(0) var frame0: texture_2d<f32>;
@group(0) @binding(1) var frame1: texture_2d<f32>;
@group(0) @binding(2) var frame2: texture_2d<f32>;
@group(0) @binding(3) var frame3: texture_2d<f32>;
@group(0) @binding(4) var frame4: texture_2d<f32>;
@group(0) @binding(5) var frame5: texture_2d<f32>;
@group(0) @binding(6) var frame6: texture_2d<f32>;
@group(0) @binding(7) var frame7: texture_2d<f32>;
@group(0) @binding(8) var frame8: texture_2d<f32>;
@group(0) @binding(9) var frame9: texture_2d<f32>;
@group(0) @binding(10) var frame10: texture_2d<f32>;
@group(0) @binding(11) var frame11: texture_2d<f32>;
@group(0) @binding(12) var frame12: texture_2d<f32>;
@group(0) @binding(13) var frame13: texture_2d<f32>;
@group(0) @binding(14) var frame14: texture_2d<f32>;
@group(0) @binding(15) var frame15: texture_2d<f32>;
@group(0) @binding(16) var<storage, read_write> sums: array<vec4<u32>>;
@group(0) @binding(17) var<uniform> blend: Blend;
@group(0) @binding(18) var<uniform> srgb_to_linear: array<vec4<u32>, 64>;
@group(0) @binding(19) var<storage, read> linear_to_srgb: array<u32>;
@group(0) @binding(20) var<storage, read_write> pixels: array<u32>;
@group(0) @binding(21) var picture: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(22) var<storage, read_write> yuv: array<u32>;

var<workgroup> sh_y: array<u32, 64>;
var<workgroup> sh_u: array<i32, 64>;
var<workgroup> sh_v: array<i32, 64>;

fn to_linear(level: u32) -> u32 {
    return srgb_to_linear[level >> 2u][level & 3u];
}

fn to_srgb(linear: u32) -> u32 {
    return (linear_to_srgb[linear >> 2u] >> ((linear & 3u) * 8u)) & 255u;
}

fn accum(tex: texture_2d<f32>, at: vec2<i32>, weight: u32) -> vec4<u32> {
    let p = vec4<u32>(round(textureLoad(tex, at, 0) * 255.0));
    let alpha = p.a;
    if (alpha == 255u) {
        return weight * vec4<u32>(to_linear(p.r), to_linear(p.g), to_linear(p.b), 255u);
    }
    if (alpha == 0u) {
        return vec4<u32>(0u);
    }
    let straight = min((p.rgb * 255u + (alpha >> 1u)) / alpha, vec3<u32>(255u));
    let linear = vec3<u32>(to_linear(straight.r), to_linear(straight.g), to_linear(straight.b));
    return weight * vec4<u32>((linear * alpha + 127u) / 255u, alpha);
}

fn resolved(sum: vec4<u32>) -> vec4<u32> {
    let half = blend.total >> 1u;
    let alpha = (sum.a + half) / blend.total;
    if (alpha == 0u) {
        return vec4<u32>(0u);
    }
    let premultiplied = (sum.rgb + half) / blend.total;
    if (alpha == 255u) {
        let linear = min(premultiplied, vec3<u32>(65535u));
        return vec4<u32>(to_srgb(linear.r), to_srgb(linear.g), to_srgb(linear.b), 255u);
    }
    let linear = min((premultiplied * 255u + (alpha >> 1u)) / alpha, vec3<u32>(65535u));
    return vec4<u32>(to_srgb(linear.r), to_srgb(linear.g), to_srgb(linear.b), alpha);
}

fn over_black(color: vec4<u32>) -> vec3<i32> {
    if (color.a == 255u) {
        return vec3<i32>(color.rgb);
    }
    let scaled = color.rgb * color.a + 128u;
    let eight = vec3<u32>(8u);
    return vec3<i32>((scaled + (scaled >> eight)) >> eight);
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
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    let in_bounds = id.x < blend.width && id.y < blend.height;
    var yuv_luma: u32 = 0u;
    var yuv_u: i32 = 0;
    var yuv_v: i32 = 0;
    if (in_bounds) {
        let at = vec2<i32>(id.xy);
        let index = id.y * blend.width + id.x;
        var sum = vec4<u32>(0u);
        if ((blend.flags & CLEAR) == 0u) {
            sum = sums[index];
        }
        let count = blend.count;
        let w0 = blend.weights[0];
        if (count > 0u) { sum += accum(frame0, at, w0.x); }
        if (count > 1u) { sum += accum(frame1, at, w0.y); }
        if (count > 2u) { sum += accum(frame2, at, w0.z); }
        if (count > 3u) { sum += accum(frame3, at, w0.w); }
        if (count > 4u) {
            let w1 = blend.weights[1];
            sum += accum(frame4, at, w1.x);
            if (count > 5u) { sum += accum(frame5, at, w1.y); }
            if (count > 6u) { sum += accum(frame6, at, w1.z); }
            if (count > 7u) { sum += accum(frame7, at, w1.w); }
        }
        if (count > 8u) {
            let w2 = blend.weights[2];
            sum += accum(frame8, at, w2.x);
            if (count > 9u) { sum += accum(frame9, at, w2.y); }
            if (count > 10u) { sum += accum(frame10, at, w2.z); }
            if (count > 11u) { sum += accum(frame11, at, w2.w); }
        }
        if (count > 12u) {
            let w3 = blend.weights[3];
            sum += accum(frame12, at, w3.x);
            if (count > 13u) { sum += accum(frame13, at, w3.y); }
            if (count > 14u) { sum += accum(frame14, at, w3.z); }
            if (count > 15u) { sum += accum(frame15, at, w3.w); }
        }
        if ((blend.flags & RESOLVE) == 0u) {
            sums[index] = sum;
        } else {
            let color = resolved(sum);
            if ((blend.flags & TO_PIXELS) != 0u) {
                pixels[index] = color.r | (color.g << 8u) | (color.b << 16u) | (color.a << 24u);
            }
            if ((blend.flags & TO_TARGET) != 0u) {
                let rgb = over_black(color);
                textureStore(picture, at, vec4<f32>(vec3<f32>(rgb), f32(color.a)) / 255.0);
            }
            if ((blend.flags & TO_YUV) != 0u) {
                let rgb = over_black(color);
                yuv_luma = luma(rgb);
                yuv_u = blue(rgb);
                yuv_v = red(rgb);
            }
        }
    }
    if ((blend.flags & TO_YUV) != 0u) {
        let li = local.y * 16u + local.x;
        sh_y[li] = yuv_luma;
        sh_u[li] = yuv_u;
        sh_v[li] = yuv_v;
        workgroupBarrier();
        if (in_bounds && (local.x & 3u) == 0u) {
            let word = (id.y * blend.width + id.x) >> 2u;
            yuv[word] = pack(sh_y[li], sh_y[li + 1u], sh_y[li + 2u], sh_y[li + 3u]);
        }
        if (in_bounds && (local.x & 7u) == 0u && (local.y & 1u) == 0u) {
            let row1 = li + 16u;
            let b0 = u32((sh_u[li] + sh_u[li + 1u] + sh_u[row1] + sh_u[row1 + 1u] + 2) / 4);
            let b1 = u32((sh_u[li + 2u] + sh_u[li + 3u] + sh_u[row1 + 2u] + sh_u[row1 + 3u] + 2) / 4);
            let b2 = u32((sh_u[li + 4u] + sh_u[li + 5u] + sh_u[row1 + 4u] + sh_u[row1 + 5u] + 2) / 4);
            let b3 = u32((sh_u[li + 6u] + sh_u[li + 7u] + sh_u[row1 + 6u] + sh_u[row1 + 7u] + 2) / 4);
            let r0 = u32((sh_v[li] + sh_v[li + 1u] + sh_v[row1] + sh_v[row1 + 1u] + 2) / 4);
            let r1 = u32((sh_v[li + 2u] + sh_v[li + 3u] + sh_v[row1 + 2u] + sh_v[row1 + 3u] + 2) / 4);
            let r2 = u32((sh_v[li + 4u] + sh_v[li + 5u] + sh_v[row1 + 4u] + sh_v[row1 + 5u] + 2) / 4);
            let r3 = u32((sh_v[li + 6u] + sh_v[li + 7u] + sh_v[row1 + 6u] + sh_v[row1 + 7u] + 2) / 4);
            let luma_bytes = blend.width * blend.height;
            if ((blend.flags & YUV_PLANAR) != 0u) {
                let at = (id.y >> 1u) * (blend.width >> 1u) + (id.x >> 1u);
                yuv[(luma_bytes + at) >> 2u] = pack(b0, b1, b2, b3);
                yuv[(luma_bytes + (luma_bytes >> 2u) + at) >> 2u] = pack(r0, r1, r2, r3);
            } else {
                let at = (luma_bytes + (id.y >> 1u) * blend.width + id.x) >> 2u;
                yuv[at] = pack(b0, r0, b1, r1);
                yuv[at + 1u] = pack(b2, r2, b3, r3);
            }
        }
    }
}
