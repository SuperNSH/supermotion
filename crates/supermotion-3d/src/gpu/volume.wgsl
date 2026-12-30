struct Volume {
    inverse: mat4x4f,
    eye: vec4f,
    forward: vec4f,
    right: vec4f,
    up: vec4f,
    stretch: vec4f,
    offset: vec4f,
    to_light: vec4f,
    light: vec4f,
    ambient: vec4f,
    info: vec4u,
    albedo: vec4f,
    stops: array<vec4f, 4>,
}

@group(0) @binding(0) var<uniform> volume: Volume;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var noise: texture_3d<f32>;

const SIDE: i32 = 64;
const PERIOD: f32 = 8.0;
const LIGHT_STEPS: u32 = 4u;
const LIGHT_STEP: f32 = 0.2;
const CLOUD: u32 = 0u;
const SMOKE: u32 = 1u;
const FIRE: u32 = 2u;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn ramp(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = clamp((value - edge0) / (edge1 - edge0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn load(x: i32, y: i32, z: i32) -> f32 {
    return textureLoad(noise, vec3i(x, y, z), 0).x;
}

fn noise_at(point: vec3f) -> f32 {
    let at = point * (f32(SIDE) / PERIOD);
    let low = floor(at);
    let part = at - low;
    let mask = vec3i(SIDE - 1);
    let a = vec3i(low) & mask;
    let b = (a + vec3i(1)) & mask;
    let near = mix(mix(load(a.x, a.y, a.z), load(b.x, a.y, a.z), part.x), mix(load(a.x, b.y, a.z), load(b.x, b.y, a.z), part.x), part.y);
    let far = mix(mix(load(a.x, a.y, b.z), load(b.x, a.y, b.z), part.x), mix(load(a.x, b.y, b.z), load(b.x, b.y, b.z), part.x), part.y);
    return mix(near, far, part.z);
}

fn fbm(point: vec3f) -> f32 {
    return (noise_at(point)
        + 0.5 * noise_at(point * 2.0 + vec3f(1.7, 9.2, 5.3))
        + 0.25 * noise_at(point * 4.0 + vec3f(8.3, 2.8, 4.1))) / 1.75;
}

fn thickness(q: vec3f) -> f32 {
    if any(abs(q) > vec3f(1.0)) {
        return 0.0;
    }
    let point = q * volume.stretch.xyz * 2.0 + volume.offset.xyz;
    let time = volume.offset.w;
    if volume.info.x == CLOUD {
        let radius = length(q);
        let edge = 1.0 - ramp(0.75, 1.0, radius);
        if edge <= 0.0 {
            return 0.0;
        }
        let n = fbm(point - vec3f(time * 0.25, 0.0, 0.0));
        let body = 1.0 - ramp(0.3, 1.0, radius);
        return clamp(body * 1.4 + n * 2.0 - 0.5, 0.0, 1.0) * edge;
    }
    let sides = 1.0 - ramp(0.85, 1.0, max(abs(q.x), abs(q.z)));
    if sides <= 0.0 {
        return 0.0;
    }
    let height = q.y * 0.5 + 0.5;
    let across = length(q.xz);
    if volume.info.x == SMOKE {
        let ends = ramp(0.0, 0.08, height) * (1.0 - ramp(0.55, 1.0, height));
        if ends <= 0.0 {
            return 0.0;
        }
        let radius = across / (0.25 + 0.7 * height);
        if radius >= 4.6 {
            return 0.0;
        }
        let n = fbm(point - vec3f(0.0, time * 1.2, 0.0));
        let body = 1.0 - ramp(0.2, 1.2, radius + n * 1.2);
        return body * sides * ends * clamp(0.6 + n * 1.8, 0.0, 1.0);
    }
    let low_end = ramp(0.0, 0.06, height);
    let high_end = 1.0 - ramp(0.75, 1.0, height);
    if low_end <= 0.0 || high_end <= 0.0 {
        return 0.0;
    }
    let radius = across / (0.75 - 0.6 * height);
    if 1.1 - radius - height * 0.8 + 5.1 <= 0.0 {
        return 0.0;
    }
    let n = fbm(point - vec3f(0.0, time * 3.0, 0.0));
    let flame = clamp(1.1 - radius - height * 0.8 + n * 1.8, 0.0, 1.0);
    return flame * sides * low_end * high_end;
}

fn extinction() -> f32 {
    var per_kind = 3.0;
    if volume.info.x == CLOUD {
        per_kind = 5.0;
    } else if volume.info.x == SMOKE {
        per_kind = 4.0;
    }
    return volume.stretch.w * per_kind;
}

fn glow(q: vec3f, amount: f32) -> vec3f {
    if volume.info.x == FIRE {
        let heat = clamp(amount * (1.2 - 0.6 * (q.y * 0.5 + 0.5)), 0.0, 1.0);
        let brightness = volume.albedo.w;
        if volume.info.z > 0u {
            let last = volume.info.z - 1u;
            let along = heat * f32(last);
            let low = min(u32(along), last);
            let high = min(low + 1u, last);
            return mix(volume.stops[low].xyz, volume.stops[high].xyz, along - f32(low)) * (heat * brightness);
        }
        return vec3f(4.0 * heat, 1.6 * heat * heat, 0.5 * heat * heat * heat * heat) * brightness;
    }
    var shade = 0.0;
    if any(volume.light.xyz != vec3f(0.0)) {
        for (var i = 0u; i < LIGHT_STEPS; i++) {
            shade += thickness(q + volume.to_light.xyz * (LIGHT_STEP * (f32(i) + 0.5)));
        }
    }
    return volume.albedo.xyz * (volume.light.xyz * exp(-shade * extinction() * LIGHT_STEP) + volume.ambient.xyz);
}

@fragment
fn fs_volume(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let uv = position.xy / vec2f(textureDimensions(depth));
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let across = volume.right.xyz * ndc.x + volume.up.xyz * ndc.y;
    let near = volume.forward.w;
    let far = volume.right.w;
    let stored = clamp(textureLoad(depth, vec2i(position.xy), 0), 0.0, 1.0);
    var origin = volume.eye.xyz;
    var direction = volume.forward.xyz;
    var view_depth = (near * far) / max(far - stored * (far - near), 1e-6);
    if volume.eye.w > 0.5 {
        origin += across;
        view_depth = near + stored * (far - near);
    } else {
        direction = normalize(volume.forward.xyz + across);
    }
    let cosine = dot(direction, volume.forward.xyz);
    let start = (volume.inverse * vec4f(origin, 1.0)).xyz;
    let along = (volume.inverse * vec4f(direction, 0.0)).xyz;
    let safe = select(along, vec3f(1e-8), abs(along) < vec3f(1e-8));
    let first = (vec3f(-1.0) - start) / safe;
    let second = (vec3f(1.0) - start) / safe;
    let lows = min(first, second);
    let highs = max(first, second);
    let enter = max(lows.x, max(lows.y, lows.z));
    let leave = min(highs.x, min(highs.y, highs.z));
    let begin = max(enter, near / cosine);
    let end = min(leave, view_depth / cosine);
    if end <= begin {
        discard;
    }
    let steps = volume.info.y;
    let stride = (leave - enter) / f32(steps);
    let per_unit = extinction() * length(along);
    var color = vec3f(0.0);
    var through = 1.0;
    for (var i = 0u; i < steps; i++) {
        let low = begin + stride * f32(i);
        let high = min(low + stride, end);
        if high <= low || through < 0.005 {
            break;
        }
        let q = start + along * ((low + high) * 0.5);
        let amount = thickness(q);
        if amount <= 0.0 {
            continue;
        }
        let kept = exp(-amount * per_unit * (high - low));
        color += glow(q, amount) * (through * (1.0 - kept));
        through *= kept;
    }
    var alpha = 1.0 - through;
    if volume.info.x == FIRE {
        alpha = max(alpha, min(max(color.x, max(color.y, color.z)), 1.0));
    }
    return vec4f(color, alpha);
}
