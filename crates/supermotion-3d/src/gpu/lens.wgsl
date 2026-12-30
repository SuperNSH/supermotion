struct Lens {
    params0: vec4f,
    params1: vec4f,
    info: vec4u,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> lens: Lens;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn texel(at: vec2i) -> vec4f {
    let color = textureLoad(picture, clamp(at, vec2i(0), vec2i(textureDimensions(picture)) - 1), 0);
    return vec4f(color.rgb * color.a, color.a);
}

fn source_point(at: vec2f) -> vec2f {
    if lens.info.x == 0u {
        let r2 = dot(at, at) / lens.params1.w;
        return at * (1.0 + r2 * (lens.params1.x + r2 * lens.params1.y));
    }
    let d = lens.params1.x;
    if d == 0.0 {
        return at;
    }
    let focal = lens.params1.z;
    let projected = at / focal;
    let k = projected.x * projected.x / ((d + 1.0) * (d + 1.0));
    let under = k * k * d * d - (k + 1.0) * (k * d * d - 1.0);
    let c = (-k * d + sqrt(max(under, 0.0))) / (k + 1.0);
    let stretch = (d + 1.0) / (d + c);
    let s = projected.x / stretch;
    return vec2f(s / c, projected.y / stretch / c) * focal;
}

@fragment
fn fs_main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let at = floor(position.xy) - lens.params0.xy;
    var from_point = source_point(at) + lens.params0.zw;
    if lens.info.y != 0u {
        from_point = sign(from_point) * floor(abs(from_point) + vec2f(0.5));
    }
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
