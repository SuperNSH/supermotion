
struct Rays {
    light: vec4f,
    info: vec4u,
}

@group(0) @binding(4) var<uniform> rays: Rays;
@group(0) @binding(5) var beams: texture_2d<f32>;

@fragment
fn fs_rays(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let size = vec2f(textureDimensions(radiance));
    let inv_size = vec2f(1.0) / size;
    let light = rays.light.xy * size;
    let strength = rays.light.z;
    let decay = rays.light.w;
    let radius = bitcast<f32>(rays.info.y) * size.y;
    let samples = rays.info.x;
    var beam = vec3f(0.0);
    if strength > 0.0 && samples > 0u {
        let inv_samples = 1.0 / f32(samples);
        let to_light = light - position.xy;
        let dist0 = length(to_light) / radius;
        let is_sky = tone.info.x == 2u;
        let solid_bg = tone.background.xyz * tone.background.w * f32(tone.info.x);
        var sum = vec3f(0.0);
        var total = 0.0;
        var weight = 1.0;
        for (var i = 0u; i < samples; i++) {
            let frac = (f32(i) + 0.5) * inv_samples;
            let at = position.xy + to_light * frac;
            let glow = max(1.0 - dist0 * (1.0 - frac), 0.0);
            if glow > 0.0 && all(at >= vec2f(0.0)) && all(at <= size) {
                let uv = at * inv_size;
                let open = 1.0 - clamp(textureSampleLevel(radiance, linear_sampler, uv, 0.0).w, 0.0, 1.0);
                let factor = open * glow * glow * weight;
                if is_sky {
                    sum += sky_radiance(uv) * factor;
                } else {
                    sum.x += factor;
                }
            }
            total += weight;
            weight *= decay;
        }
        if !is_sky {
            sum = solid_bg * sum.x;
        }
        beam = sum / total * strength;
    }
    if tone.info.x == 2u {
        let behind = 1.0 - textureLoad(radiance, vec2i(position.xy), 0).w;
        return vec4f(beam + sky_radiance(position.xy * inv_size) * behind, 1.0);
    }
    return vec4f(beam, clamp(max(beam.x, max(beam.y, beam.z)), 0.0, 1.0));
}

@fragment
fn fs_rays_add(@builtin(position) position: vec4f) -> @location(0) vec4f {
    return textureLoad(beams, vec2i(position.xy), 0);
}
