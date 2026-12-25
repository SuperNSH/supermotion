
struct Rays {
    light: vec4f,
    info: vec4u,
}

@group(0) @binding(4) var<uniform> rays: Rays;
@group(0) @binding(5) var beams: texture_2d<f32>;

fn backdrop_at(uv: vec2f) -> vec3f {
    if tone.info.x == 2u {
        return sky_radiance(uv);
    }
    return tone.background.xyz * tone.background.w * f32(tone.info.x);
}

fn coverage_at(at: vec2f, size: vec2i) -> f32 {
    let low = floor(at - vec2f(0.5));
    let part = at - vec2f(0.5) - low;
    let first = clamp(vec2i(low), vec2i(0), size - vec2i(1));
    let second = clamp(vec2i(low) + vec2i(1), vec2i(0), size - vec2i(1));
    let top = mix(textureLoad(radiance, first, 0).w, textureLoad(radiance, vec2i(second.x, first.y), 0).w, part.x);
    let bottom = mix(textureLoad(radiance, vec2i(first.x, second.y), 0).w, textureLoad(radiance, second, 0).w, part.x);
    return mix(top, bottom, part.y);
}

@fragment
fn fs_rays(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let dims = vec2i(textureDimensions(radiance));
    let size = vec2f(dims);
    let light = rays.light.xy * size;
    let strength = rays.light.z;
    let decay = rays.light.w;
    let radius = bitcast<f32>(rays.info.y) * size.y;
    let samples = rays.info.x;
    let step = (light - position.xy) / f32(samples);
    var sum = vec3f(0.0);
    var total = 0.0;
    var weight = 1.0;
    for (var i = 0u; i < samples; i++) {
        let at = position.xy + step * (f32(i) + 0.5);
        let glow = max(1.0 - length(at - light) / radius, 0.0);
        if strength > 0.0 && glow > 0.0 && all(at >= vec2f(0.0)) && all(at <= size) {
            let open = 1.0 - clamp(coverage_at(at, dims), 0.0, 1.0);
            sum += backdrop_at(at / size) * (open * glow * glow * weight);
        }
        total += weight;
        weight *= decay;
    }
    let beam = sum / total * strength;
    if tone.info.x == 2u {
        let behind = 1.0 - textureLoad(radiance, vec2i(position.xy), 0).w;
        return vec4f(beam + sky_radiance(position.xy / size) * behind, 1.0);
    }
    return vec4f(beam, clamp(max(beam.x, max(beam.y, beam.z)), 0.0, 1.0));
}

@fragment
fn fs_rays_add(@builtin(position) position: vec4f) -> @location(0) vec4f {
    return textureLoad(beams, vec2i(position.xy), 0);
}
