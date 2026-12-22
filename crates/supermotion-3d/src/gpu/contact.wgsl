struct Blur {
    sigma: f32,
    reach: i32,
    sink: f32,
}

@group(0) @binding(0) var<uniform> blur: Blur;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var across: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(f32(index & 1u) * 4.0 - 1.0, f32(index >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn weight(tap: i32) -> f32 {
    let x = f32(tap) / max(blur.sigma, 1e-6);
    return exp(-0.5 * x * x);
}

fn darkness(at: vec2i) -> f32 {
    return 1.0 - clamp(textureLoad(depth, at, 0) * (blur.sink + 1.0) - blur.sink, 0.0, 1.0);
}

@fragment
fn fs_across(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let at = vec2i(position.xy);
    let side = vec2i(textureDimensions(depth)).x;
    var sum = 0.0;
    var total = 0.0;
    for (var tap = -blur.reach; tap <= blur.reach; tap++) {
        let w = weight(tap);
        total += w;
        let x = at.x + tap;
        if x >= 0 && x < side {
            sum += darkness(vec2i(x, at.y)) * w;
        }
    }
    return vec4f(sum / total, 0.0, 0.0, 1.0);
}

@fragment
fn fs_along(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let at = vec2i(position.xy);
    let side = vec2i(textureDimensions(across)).y;
    var sum = 0.0;
    var total = 0.0;
    for (var tap = -blur.reach; tap <= blur.reach; tap++) {
        let w = weight(tap);
        total += w;
        let y = at.y + tap;
        if y >= 0 && y < side {
            sum += textureLoad(across, vec2i(at.x, y), 0).x * w;
        }
    }
    return vec4f(sum / total, 0.0, 0.0, 1.0);
}
