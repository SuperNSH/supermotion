const PI: f32 = 3.14159265358979;

struct Tone {
    background: vec4f,
    info: vec4u,
    grade: vec4f,
    forward: vec4f,
    right: vec4f,
    up: vec4f,
    env: vec4f,
    space: vec4f,
}

@group(0) @binding(0) var<uniform> tone: Tone;
@group(0) @binding(1) var radiance: texture_2d<f32>;
@group(0) @binding(2) var glow: texture_2d<f32>;
@group(0) @binding(3) var linear_sampler: sampler;
@group(1) @binding(0) var env_map: texture_2d<f32>;
@group(1) @binding(1) var env_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn aces(color: vec3f) -> vec3f {
    let input = mat3x3f(
        vec3f(0.59719, 0.07600, 0.02840),
        vec3f(0.35458, 0.90834, 0.13383),
        vec3f(0.04823, 0.01566, 0.83777),
    );
    let output = mat3x3f(
        vec3f(1.60475, -0.10208, -0.00327),
        vec3f(-0.53108, 1.10813, -0.07276),
        vec3f(-0.07367, -0.00605, 1.07602),
    );
    let v = input * clamp(color, vec3f(0.0), vec3f(65504.0));
    let a = v * (v + 0.0245786) - 0.000090537;
    let b = v * (0.983729 * v + 0.432951) + 0.238081;
    return clamp(output * (a / b), vec3f(0.0), vec3f(1.0));
}

// why: Khronos PBR Neutral keeps hue and saturation below 0.76 so brand colours survive; constants are its spec's.
fn neutral(input: vec3f) -> vec3f {
    let start = 0.8 - 0.04;
    let desaturation = 0.15;
    let color_in = clamp(input, vec3f(0.0), vec3f(65504.0));
    let low = min(color_in.x, min(color_in.y, color_in.z));
    var offset = 0.04;
    if low < 0.08 {
        offset = low - 6.25 * low * low;
    }
    let color = color_in - vec3f(offset);
    let peak = max(color.x, max(color.y, color.z));
    if peak < start {
        return clamp(color, vec3f(0.0), vec3f(1.0));
    }
    let room = 1.0 - start;
    let new_peak = 1.0 - room * room / (peak + room - start);
    let scaled = color * (new_peak / peak);
    let fade = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return clamp(mix(scaled, vec3f(new_peak), fade), vec3f(0.0), vec3f(1.0));
}

// AgX tone mapping adapted from three.js r188, Copyright © 2010-2026 three.js authors, MIT License (see NOTICE.md).
fn agx(color: vec3f) -> vec3f {
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    let to_rec2020 = mat3x3f(
        vec3f(0.6274, 0.0691, 0.0164),
        vec3f(0.3293, 0.9195, 0.0880),
        vec3f(0.0433, 0.0113, 0.8956),
    );
    let from_rec2020 = mat3x3f(
        vec3f(1.6605, -0.1246, -0.0182),
        vec3f(-0.5876, 1.1329, -0.1006),
        vec3f(-0.0728, -0.0083, 1.1187),
    );
    let inset = mat3x3f(
        vec3f(0.85662715, 0.13731897, 0.11189821),
        vec3f(0.09512124, 0.761242, 0.07679942),
        vec3f(0.048251607, 0.10143904, 0.81130236),
    );
    let outset = mat3x3f(
        vec3f(1.1271006, -0.14132976, -0.14132976),
        vec3f(-0.11060664, 1.1578237, -0.11060664),
        vec3f(-0.01649394, -0.01649394, 1.2519364),
    );
    let linear = inset * (to_rec2020 * clamp(color, vec3f(0.0), vec3f(65504.0)));
    let x = clamp((log2(max(linear, vec3f(1e-10))) - vec3f(min_ev)) / (max_ev - min_ev), vec3f(0.0), vec3f(1.0));
    let x2 = x * x;
    let x4 = x2 * x2;
    let curved = 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x
        - vec3f(0.00232);
    let decoded = pow(max(outset * curved, vec3f(0.0)), vec3f(2.2));
    return clamp(from_rec2020 * decoded, vec3f(0.0), vec3f(1.0));
}

fn reinhard(color: vec3f) -> vec3f {
    let c = max(color, vec3f(0.0));
    return c / (vec3f(1.0) + c);
}

fn cineon(color: vec3f) -> vec3f {
    let x = max(color - vec3f(0.004), vec3f(0.0));
    let mapped = (x * (6.2 * x + vec3f(0.5))) / (x * (6.2 * x + vec3f(1.7)) + vec3f(0.06));
    return pow(clamp(mapped, vec3f(0.0), vec3f(1.0)), vec3f(2.2));
}

fn apply_space(color: vec3f) -> vec3f {
    if tone.space.x > 1.5 {
        let to_rec2020 = mat3x3f(
            vec3f(0.6274, 0.0691, 0.0164),
            vec3f(0.3293, 0.9195, 0.0880),
            vec3f(0.0433, 0.0113, 0.8956),
        );
        return clamp(to_rec2020 * color, vec3f(0.0), vec3f(1.0));
    }
    if tone.space.x > 0.5 {
        let to_p3 = mat3x3f(
            vec3f(0.8224621, 0.0331941, 0.0170827),
            vec3f(0.1775380, 0.9668058, 0.0723974),
            vec3f(0.0000000, 0.0000000, 0.9105199),
        );
        return clamp(to_p3 * color, vec3f(0.0), vec3f(1.0));
    }
    return color;
}

fn tone_map(color: vec3f) -> vec3f {
    switch tone.info.z {
        case 1u: {
            return neutral(color);
        }
        case 2u: {
            return clamp(color, vec3f(0.0), vec3f(1.0));
        }
        case 3u: {
            return agx(color);
        }
        case 4u: {
            return reinhard(color);
        }
        case 5u: {
            return cineon(color);
        }
        default: {
            return aces(color);
        }
    }
}

fn normalize_or(value: vec3f, fallback: vec3f) -> vec3f {
    let length_squared = dot(value, value);
    if length_squared > 1e-20 && length_squared < 3.0e38 {
        return value * inverseSqrt(length_squared);
    }
    return fallback;
}

fn to_srgb3(value: vec3f) -> vec3f {
    let linear = clamp(value, vec3f(0.0), vec3f(1.0));
    let high = 1.055 * pow(linear, vec3f(1.0 / 2.4)) - vec3f(0.055);
    let encoded = select(linear * 12.92, high, linear > vec3f(0.0031308));
    return round(encoded * 255.0) / 255.0;
}

fn resolved_pixel(position: vec4f) -> vec4f {
    if tone.info.y == 1u {
        return textureLoad(radiance, vec2i(position.xy), 0);
    }
    let uv = position.xy * f32(tone.info.y) / vec2f(textureDimensions(radiance));
    return textureSampleLevel(radiance, linear_sampler, uv, 0.0);
}

const SUN_DISC_INNER_COS: f32 = 0.99965732;
const SUN_DISC_OUTER_COS: f32 = 0.99904822;

fn unpack_rgb9e5(packed: f32) -> vec3f {
    let u = bitcast<u32>(packed);
    if u == 0u {
        return vec3f(0.0);
    }
    let e = i32(u >> 27u) - 24;
    let scale = ldexp(1.0, e);
    return vec3f(f32(u & 0x1ffu), f32((u >> 9u) & 0x1ffu), f32((u >> 18u) & 0x1ffu)) * scale;
}

fn sun_disc_radiance(direction: vec3f) -> vec3f {
    let sun_dir = vec3f(tone.grade.w, tone.space.y, tone.space.z);
    if dot(sun_dir, sun_dir) <= 0.25 {
        return vec3f(0.0);
    }
    let sun_rad = unpack_rgb9e5(tone.space.w);
    let r = clamp(tone.env.w / 9.0, 0.0, 1.0);
    let r2 = r * r;
    if r2 <= 1.0e-4 {
        let t = clamp(
            (dot(direction, sun_dir) - SUN_DISC_OUTER_COS) / (SUN_DISC_INNER_COS - SUN_DISC_OUTER_COS),
            0.0,
            1.0,
        );
        return sun_rad * (t * t * (3.0 - 2.0 * t));
    }
    let outer_angle = acos(SUN_DISC_OUTER_COS);
    let inner_angle = acos(SUN_DISC_INNER_COS);
    let spread = r2 * 0.65;
    let wide_outer = min(outer_angle + spread, PI);
    let wide_inner = max(inner_angle - spread * 0.25, 0.0);
    let e0 = cos(wide_outer);
    let e1 = cos(wide_inner);
    let t = clamp((dot(direction, sun_dir) - e0) / max(e1 - e0, 1.0e-6), 0.0, 1.0);
    let lobe = t * t * (3.0 - 2.0 * t);
    let energy = (1.0 - SUN_DISC_OUTER_COS) / max(1.0 - e0, 1.0e-6);
    return sun_rad * lobe * min(energy, 1.0);
}

fn sky_radiance(uv: vec2f) -> vec3f {
    let ndc = vec2f(uv.x, 1.0 - uv.y) * 2.0 - 1.0;
    var direction = tone.forward.xyz;
    if tone.up.w == 0.0 {
        let side = tone.right.xyz * (ndc.x * tone.forward.w) + tone.up.xyz * (ndc.y * tone.right.w);
        direction = normalize_or(tone.forward.xyz + side, tone.forward.xyz);
    }
    let rotated = vec3f(
        direction.x * tone.env.x - direction.z * tone.env.y,
        direction.y,
        direction.x * tone.env.y + direction.z * tone.env.x,
    );
    let sky_uv = vec2f(
        atan2(rotated.z, rotated.x) * (1.0 / (2.0 * PI)) + 0.5,
        acos(clamp(rotated.y, -1.0, 1.0)) * (1.0 / PI),
    );
    return (textureSampleLevel(env_map, env_sampler, sky_uv, tone.env.w).xyz + sun_disc_radiance(rotated)) * tone.env.z;
}

fn backdrop_pixel(position: vec4f) -> vec4f {
    let average = resolved_pixel(position);
    var rgb = average.xyz;
    var alpha = average.w;
    if tone.info.x == 1u {
        let behind = 1.0 - alpha;
        rgb += tone.background.xyz * tone.background.w * behind;
        alpha += tone.background.w * behind;
    } else if tone.info.x == 2u {
        if alpha < 1.0 {
            rgb += sky_radiance(position.xy * f32(tone.info.y) / vec2f(textureDimensions(radiance))) * (1.0 - alpha);
        }
        alpha = 1.0;
    }
    return vec4f(rgb, alpha);
}

@fragment
fn fs_backdrop(@builtin(position) position: vec4f) -> @location(0) vec4f {
    return backdrop_pixel(position);
}

@fragment
fn fs_accum(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = select(resolved_pixel(position), backdrop_pixel(position), tone.info.x == 2u);
    return pixel * tone.grade.z;
}

fn data_bytes(average: vec4f) -> vec4f {
    var out = vec4f(average.xyz, 1.0);
    if tone.info.z == 8u {
        out = vec4f(vec3f(average.x + (1.0 - average.w)), 1.0);
    } else if tone.info.z == 9u {
        out = vec4f(0.0);
        if average.w > 0.0 {
            out = vec4f(average.xyz / average.w, average.w);
        }
    } else if tone.info.z == 11u {
        out = vec4f(1.0, 1.0, 1.0, average.x);
    }
    return round(clamp(out, vec4f(0.0), vec4f(1.0)) * 255.0) / 255.0;
}

@fragment
fn fs_main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let factor = tone.info.y;
    let rad_size = vec2f(textureDimensions(radiance));
    let uv = position.xy * f32(factor) / rad_size;
    let average = resolved_pixel(position);
    if tone.info.z >= 8u {
        return data_bytes(average);
    }
    var light = average.xyz * tone.grade.x;
    var alpha = average.w;
    if tone.info.w != 0u {
        let bloom = textureSampleLevel(glow, linear_sampler, uv, 0.0).xyz * tone.grade.y;
        light += bloom;
        alpha = clamp(alpha + max(bloom.x, max(bloom.y, bloom.z)) * (1.0 - alpha), 0.0, 1.0);
    }
    if alpha <= 0.0 && tone.info.x == 0u {
        return vec4f(0.0);
    }
    var rgb = vec3f(0.0);
    if alpha > 0.0 {
        rgb = tone_map(light / alpha) * alpha;
    }
    if tone.info.x == 1u {
        let behind = 1.0 - alpha;
        rgb += tone.background.xyz * tone.background.w * behind;
        alpha += tone.background.w * behind;
    } else if tone.info.x == 2u {
        if alpha < 1.0 {
            rgb += tone_map(sky_radiance(uv) * tone.grade.x) * (1.0 - alpha);
        }
        alpha = 1.0;
    }
    var straight = vec3f(0.0);
    if alpha > 0.0 {
        straight = apply_space(rgb / alpha);
    }
    return vec4f(to_srgb3(straight), round(clamp(alpha, 0.0, 1.0) * 255.0) / 255.0);
}
