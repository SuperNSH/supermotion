const VERTEX_FLOATS: u32 = 17u;
const FLAG_SKIN: u32 = 1u;
const FLAG_MORPH_NORMALS: u32 = 2u;
const FLAG_FLAT: u32 = 4u;
const FOAM_RAMP: f32 = 0.4;
const FOAM_FADE: f32 = 0.25;

struct DeformParams {
    vertex_count: u32,
    joint_count: u32,
    morph_count: u32,
    flags: u32,
    triangle_count: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

struct GpuWave {
    dir_number_amp: vec4f,
    shift_pad: vec4f,
}

struct WaterParams {
    size: vec2f,
    segments: u32,
    wave_count: u32,
    pinch: f32,
    spread: f32,
    foam: f32,
    _pad0: f32,
    base_color: vec4f,
}

@group(0) @binding(0) var<uniform> deform_params: DeformParams;
@group(0) @binding(1) var<storage, read> rest_pos_norm: array<f32>;
@group(0) @binding(2) var<storage, read> skin_data: array<u32>;
@group(0) @binding(3) var<storage, read> joints: array<mat4x4f>;
@group(0) @binding(4) var<storage, read> morph_deltas: array<f32>;
@group(0) @binding(5) var<storage, read> morph_weights: array<f32>;
@group(0) @binding(6) var<storage, read_write> out_vertices: array<f32>;
@group(0) @binding(7) var<uniform> water_params: WaterParams;
@group(0) @binding(8) var<storage, read> water_waves: array<GpuWave>;

fn normalize_or_y(v: vec3f) -> vec3f {
    let len = sqrt(dot(v, v));
    if len > 0.0 && len < 3.4e38 {
        return v / len;
    }
    return vec3f(0.0, 1.0, 0.0);
}

fn load_joint_index(packed: vec2u, lane: u32) -> u32 {
    if lane == 0u {
        return packed.x & 0xffffu;
    }
    if lane == 1u {
        return packed.x >> 16u;
    }
    if lane == 2u {
        return packed.y & 0xffffu;
    }
    return packed.y >> 16u;
}

@compute @workgroup_size(64)
fn cs_skin_morph(@builtin(global_invocation_id) gid: vec3u) {
    let v = gid.x;
    if v >= deform_params.vertex_count {
        return;
    }

    let rest_base = v * 6u;
    var pos = vec3f(
        rest_pos_norm[rest_base + 0u],
        rest_pos_norm[rest_base + 1u],
        rest_pos_norm[rest_base + 2u],
    );
    var norm = vec3f(
        rest_pos_norm[rest_base + 3u],
        rest_pos_norm[rest_base + 4u],
        rest_pos_norm[rest_base + 5u],
    );

    let has_morph_normals = (deform_params.flags & FLAG_MORPH_NORMALS) != 0u;
    let is_flat = (deform_params.flags & FLAG_FLAT) != 0u;
    let target_stride = deform_params.vertex_count * 6u;
    for (var t = 0u; t < deform_params.morph_count; t = t + 1u) {
        let w = morph_weights[t];
        if w == 0.0 {
            continue;
        }
        let d_base = t * target_stride + rest_base;
        pos = pos + w * vec3f(
            morph_deltas[d_base + 0u],
            morph_deltas[d_base + 1u],
            morph_deltas[d_base + 2u],
        );
        if has_morph_normals {
            norm = norm + w * vec3f(
                morph_deltas[d_base + 3u],
                morph_deltas[d_base + 4u],
                morph_deltas[d_base + 5u],
            );
        }
    }

    if !is_flat && has_morph_normals {
        norm = normalize_or_y(norm);
    }

    if (deform_params.flags & FLAG_SKIN) != 0u {
        let s_base = v * 6u;
        let packed = vec2u(skin_data[s_base + 0u], skin_data[s_base + 1u]);
        let weights = vec4f(
            bitcast<f32>(skin_data[s_base + 2u]),
            bitcast<f32>(skin_data[s_base + 3u]),
            bitcast<f32>(skin_data[s_base + 4u]),
            bitcast<f32>(skin_data[s_base + 5u]),
        );

        var skin_mat = mat4x4f(
            vec4f(0.0),
            vec4f(0.0),
            vec4f(0.0),
            vec4f(0.0),
        );
        if weights.x != 0.0 {
            let j0 = min(load_joint_index(packed, 0u), deform_params.joint_count - 1u);
            skin_mat = skin_mat + joints[j0] * weights.x;
        }
        if weights.y != 0.0 {
            let j1 = min(load_joint_index(packed, 1u), deform_params.joint_count - 1u);
            skin_mat = skin_mat + joints[j1] * weights.y;
        }
        if weights.z != 0.0 {
            let j2 = min(load_joint_index(packed, 2u), deform_params.joint_count - 1u);
            skin_mat = skin_mat + joints[j2] * weights.z;
        }
        if weights.w != 0.0 {
            let j3 = min(load_joint_index(packed, 3u), deform_params.joint_count - 1u);
            skin_mat = skin_mat + joints[j3] * weights.w;
        }

        let transformed = skin_mat * vec4f(pos, 1.0);
        let inv_w = select(1.0, 1.0 / transformed.w, transformed.w != 0.0 && transformed.w != 1.0);
        pos = transformed.xyz * inv_w;

        let rot = mat3x3f(skin_mat[0].xyz, skin_mat[1].xyz, skin_mat[2].xyz);
        norm = normalize_or_y(rot * norm);
    }

    let out_base = v * VERTEX_FLOATS;
    out_vertices[out_base + 0u] = pos.x;
    out_vertices[out_base + 1u] = pos.y;
    out_vertices[out_base + 2u] = pos.z;
    out_vertices[out_base + 3u] = norm.x;
    out_vertices[out_base + 4u] = norm.y;
    out_vertices[out_base + 5u] = norm.z;
}

@compute @workgroup_size(64)
fn cs_flat_normals(@builtin(global_invocation_id) gid: vec3u) {
    let t = gid.x;
    if t >= deform_params.triangle_count {
        return;
    }

    let b0 = (t * 3u + 0u) * VERTEX_FLOATS;
    let b1 = (t * 3u + 1u) * VERTEX_FLOATS;
    let b2 = (t * 3u + 2u) * VERTEX_FLOATS;

    let p0 = vec3f(out_vertices[b0 + 0u], out_vertices[b0 + 1u], out_vertices[b0 + 2u]);
    let p1 = vec3f(out_vertices[b1 + 0u], out_vertices[b1 + 1u], out_vertices[b1 + 2u]);
    let p2 = vec3f(out_vertices[b2 + 0u], out_vertices[b2 + 1u], out_vertices[b2 + 2u]);

    let n = normalize_or_y(cross(p1 - p0, p2 - p0));

    out_vertices[b0 + 3u] = n.x;
    out_vertices[b0 + 4u] = n.y;
    out_vertices[b0 + 5u] = n.z;
    out_vertices[b1 + 3u] = n.x;
    out_vertices[b1 + 4u] = n.y;
    out_vertices[b1 + 5u] = n.z;
    out_vertices[b2 + 3u] = n.x;
    out_vertices[b2 + 4u] = n.y;
    out_vertices[b2 + 5u] = n.z;
}

@compute @workgroup_size(8, 8)
fn cs_water(@builtin(global_invocation_id) gid: vec3u) {
    let steps = water_params.segments;
    let columns = steps + 1u;
    if gid.x >= columns || gid.y >= columns {
        return;
    }

    let u = f32(gid.x) / f32(steps);
    let v = f32(gid.y) / f32(steps);
    let rest_x = water_params.size.x * (u - 0.5);
    let rest_z = water_params.size.y * (0.5 - v);

    var pos = vec3f(rest_x, 0.0, rest_z);
    var across = vec3f(1.0, 0.0, 0.0);
    var down = vec3f(0.0, 0.0, 1.0);
    let pinch = water_params.pinch;

    for (var i = 0u; i < water_params.wave_count; i = i + 1u) {
        let wave = water_waves[i];
        let wx = wave.dir_number_amp.x;
        let wz = wave.dir_number_amp.y;
        let number = wave.dir_number_amp.z;
        let amp = wave.dir_number_amp.w;
        let shift = wave.shift_pad.x;

        let phase = number * (wx * rest_x + wz * rest_z) + shift;
        let s = sin(phase);
        let c = cos(phase);
        let drift = pinch * amp * s;
        pos.x = pos.x - wx * drift;
        pos.y = pos.y + amp * c;
        pos.z = pos.z - wz * drift;

        let squeeze = pinch * amp * number * c;
        let rise = amp * number * s;
        across.x = across.x - wx * wx * squeeze;
        across.y = across.y - wx * rise;
        across.z = across.z - wx * wz * squeeze;
        down.x = down.x - wx * wz * squeeze;
        down.y = down.y - wz * rise;
        down.z = down.z - wz * wz * squeeze;
    }

    let norm = normalize_or_y(cross(down, across));
    var color = vec4f(1.0, 1.0, 1.0, 1.0);
    if water_params.foam > 0.0 && water_params.spread > 0.0 {
        let start = 2.0 * (1.0 - water_params.foam);
        let over = clamp((pos.y / water_params.spread - start) / FOAM_RAMP, 0.0, 1.0);
        let white = over * over * (3.0 - 2.0 * over) * min(water_params.foam / FOAM_FADE, 1.0);
        color = vec4f(mix(water_params.base_color.xyz, vec3f(1.0), white), 1.0);
    } else if water_params.foam > 0.0 {
        color = vec4f(water_params.base_color.xyz, 1.0);
    }

    let idx = gid.y * columns + gid.x;
    let out_base = idx * VERTEX_FLOATS;
    out_vertices[out_base + 0u] = pos.x;
    out_vertices[out_base + 1u] = pos.y;
    out_vertices[out_base + 2u] = pos.z;
    out_vertices[out_base + 3u] = norm.x;
    out_vertices[out_base + 4u] = norm.y;
    out_vertices[out_base + 5u] = norm.z;
    out_vertices[out_base + 6u] = u;
    out_vertices[out_base + 7u] = 1.0 - v;
    out_vertices[out_base + 8u] = color.x;
    out_vertices[out_base + 9u] = color.y;
    out_vertices[out_base + 10u] = color.z;
    out_vertices[out_base + 11u] = color.w;
    out_vertices[out_base + 12u] = 0.0;
    out_vertices[out_base + 13u] = 0.0;
    out_vertices[out_base + 14u] = 0.0;
    out_vertices[out_base + 15u] = 0.0;
    out_vertices[out_base + 16u] = 0.0;
}
