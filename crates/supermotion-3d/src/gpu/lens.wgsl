@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var source: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn texel(at: vec2i) -> vec4f {
    let color = textureLoad(picture, clamp(at, vec2i(0), vec2i(textureDimensions(picture)) - 1), 0);
    return vec4f(color.rgb * color.a, color.a);
}

@fragment
fn fs_main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let from_point = textureLoad(source, vec2i(position.xy), 0).xy;
    let base = floor(from_point);
    let t = from_point - base;
    let corner = vec2i(base);
    let top = mix(texel(corner), texel(corner + vec2i(1, 0)), t.x);
    let bottom = mix(texel(corner + vec2i(0, 1)), texel(corner + vec2i(1, 1)), t.x);
    let color = mix(top, bottom, t.y);
    if color.a <= 0.0 {
        return vec4f(0.0);
    }
    return round(clamp(vec4f(color.rgb / color.a, color.a), vec4f(0.0), vec4f(1.0)) * 255.0) / 255.0;
}
