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
