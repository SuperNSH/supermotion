use std::num::NonZeroU64;
use std::sync::OnceLock;

use super::{Scene, reaction, ripple, smoke};
use crate::Error;

const WORKGROUP: u32 = 8;
const MAX_DISPATCHES_PER_SUBMIT: u32 = 512;
const MIN_STORAGE_BUFFERS: u32 = 6;
const EVENT_RIPPLE_DISP: u32 = 0;
const EVENT_RIPPLE_DROP: u32 = 1;
const EVENT_REACTION_STAMP: u32 = 2;
const EVENT_SMOKE_EMIT: u32 = 3;
const EVENT_SMOKE_SOLID: u32 = 4;

const SHADER_WGSL: &str = r#"
struct Params {
    width: u32,
    height: u32,
    cells: u32,
    event_count: u32,
    p0: f32,
    p1: f32,
    p2: f32,
    p3: f32,
    channels: u32,
    frame_word_offset: u32,
    phase: u32,
    event_offset: u32,
    low_color: vec4<f32>,
    diff_color: vec4<f32>,
}

struct GridEvent {
    kind: u32,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    cx: f32,
    cy: f32,
    radius: f32,
    amount: f32,
    vx: f32,
    vy: f32,
    emit: f32,
    pad3: f32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> events: array<GridEvent>;

@group(1) @binding(0) var<storage, read> f_in_a: array<f32>;
@group(1) @binding(1) var<storage, read_write> f_rw_a: array<f32>;
@group(1) @binding(2) var<storage, read> v_in: array<vec2<f32>>;
@group(1) @binding(3) var<storage, read_write> v_rw: array<vec2<f32>>;

@group(2) @binding(0) var<storage, read> f_in_b: array<f32>;
@group(2) @binding(1) var<storage, read_write> f_rw_b: array<f32>;

@group(3) @binding(0) var<storage, read> u_in: array<u32>;
@group(3) @binding(1) var<storage, read_write> u_rw: array<u32>;

@compute @workgroup_size(8, 8, 1)
fn cs_ripple_spread(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }
    let w = params.width;
    let h = params.height;
    let x = gid.x;
    let y = gid.y;
    let up = (max(y, 1u) - 1u) * w;
    let down = min(y + 1u, h - 1u) * w;
    let mid = y * w;
    let left = max(x, 1u) - 1u;
    let right = min(x + 1u, w - 1u);
    let at = mid + x;
    let sides = f_in_a[up + x] + f_in_a[down + x] + f_in_a[mid + left] + f_in_a[mid + right];
    let centre = f_in_a[at];
    f_rw_b[at] = (centre + (centre - f_rw_b[at]) + params.p0 * (sides - 4.0 * centre)) * params.p1;
}

@compute @workgroup_size(8, 8, 1)
fn cs_ripple_events(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }
    let col = i32(gid.x);
    let row = i32(gid.y);
    let at = gid.y * params.width + gid.x;
    var val = f_rw_a[at];
    for (var i = 0u; i < params.event_count; i++) {
        let ev = events[params.event_offset + i];
        if (col >= ev.x0 && col < ev.x1 && row >= ev.y0 && row < ev.y1) {
            let dx = f32(col) + 0.5 - ev.cx;
            let dy = f32(row) + 0.5 - ev.cy;
            let d2 = dx * dx + dy * dy;
            if (ev.kind == 0u) {
                val += ev.amount * clamp(ev.radius - sqrt(d2), 0.0, 1.0);
            } else if (ev.kind == 1u) {
                val += ev.amount * max(1.0 - d2 / (ev.radius * ev.radius), 0.0);
            }
        }
    }
    f_rw_a[at] = val;
}

@compute @workgroup_size(8, 8, 1)
fn cs_reaction_step(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }
    let w = params.width;
    let h = params.height;
    let x = gid.x;
    let y = gid.y;
    let up = (max(y, 1u) - 1u) * w;
    let down = min(y + 1u, h - 1u) * w;
    let mid = y * w;
    let left = max(x, 1u) - 1u;
    let right = min(x + 1u, w - 1u);
    let at = mid + x;
    let cu = f_in_a[at];
    let cv = f_in_b[at];
    let sides_u = f_in_a[up + x] + f_in_a[down + x] + f_in_a[mid + left] + f_in_a[mid + right];
    let corners_u = f_in_a[up + left] + f_in_a[up + right] + f_in_a[down + left] + f_in_a[down + right];
    let spread_u = 0.2 * sides_u + 0.05 * corners_u - cu;
    let sides_v = f_in_b[up + x] + f_in_b[down + x] + f_in_b[mid + left] + f_in_b[mid + right];
    let corners_v = f_in_b[up + left] + f_in_b[up + right] + f_in_b[down + left] + f_in_b[down + right];
    let spread_v = 0.2 * sides_v + 0.05 * corners_v - cv;
    let react = cu * cv * cv;
    let feed = params.p0;
    let kill = params.p1;
    f_rw_a[at] = clamp(cu + spread_u - react + feed * (1.0 - cu), 0.0, 1.0);
    f_rw_b[at] = clamp(cv + 0.5 * spread_v + react - (feed + kill) * cv, 0.0, 1.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_reaction_events(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }
    let col = i32(gid.x);
    let row = i32(gid.y);
    let at = gid.y * params.width + gid.x;
    var val = f_rw_b[at];
    for (var i = 0u; i < params.event_count; i++) {
        let ev = events[params.event_offset + i];
        if (col >= ev.x0 && col < ev.x1 && row >= ev.y0 && row < ev.y1) {
            let dx = f32(col) + 0.5 - ev.cx;
            let dy = f32(row) + 0.5 - ev.cy;
            if (dx * dx + dy * dy < ev.radius * ev.radius) {
                val = max(val, ev.amount);
            }
        }
    }
    f_rw_b[at] = val;
}

@compute @workgroup_size(8, 8, 1)
fn cs_smoke_obstacles_buoyancy(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }
    let col = i32(gid.x);
    let row = i32(gid.y);
    let at = gid.y * params.width + gid.x;
    var solid = 0u;
    var dens = f_rw_a[at];
    var vel = v_rw[at];
    for (var i = 0u; i < params.event_count; i++) {
        let ev = events[params.event_offset + i];
        if (col >= ev.x0 && col < ev.x1 && row >= ev.y0 && row < ev.y1) {
            let dx = f32(col) + 0.5 - ev.cx;
            let dy = f32(row) + 0.5 - ev.cy;
            if (dx * dx + dy * dy < ev.radius * ev.radius) {
                if (ev.kind == 3u) {
                    dens = max(dens, ev.emit);
                } else {
                    solid = 1u;
                    dens = 0.0;
                    vel = vec2<f32>(ev.vx, ev.vy);
                }
            }
        }
    }
    if (solid == 0u) {
        vel.y -= params.p0 * dens;
    }
    u_rw[at] = solid;
    f_rw_a[at] = dens;
    v_rw[at] = vel;
}

fn carried_vel(at_x: u32, at_y: u32, uv: vec2<f32>) -> vec2<f32> {
    let w = params.width;
    let h = params.height;
    let x = clamp(f32(at_x) - uv.x, 0.0, f32(w - 1u));
    let y = clamp(f32(at_y) - uv.y, 0.0, f32(h - 1u));
    let col = u32(x);
    let row = u32(y);
    let next = min(col + 1u, w - 1u);
    let below = min(row + 1u, h - 1u);
    let across = x - f32(col);
    let down = y - f32(row);
    let top = mix(v_in[row * w + col], v_in[row * w + next], across);
    let bot = mix(v_in[below * w + col], v_in[below * w + next], across);
    return mix(top, bot, down);
}

fn carried_scalar(at_x: u32, at_y: u32, uv: vec2<f32>) -> f32 {
    let w = params.width;
    let h = params.height;
    let x = clamp(f32(at_x) - uv.x, 0.0, f32(w - 1u));
    let y = clamp(f32(at_y) - uv.y, 0.0, f32(h - 1u));
    let col = u32(x);
    let row = u32(y);
    let next = min(col + 1u, w - 1u);
    let below = min(row + 1u, h - 1u);
    let across = x - f32(col);
    let down = y - f32(row);
    let top = mix(f_in_a[row * w + col], f_in_a[row * w + next], across);
    let bot = mix(f_in_a[below * w + col], f_in_a[below * w + next], across);
    return mix(top, bot, down);
}

@compute @workgroup_size(8, 8, 1)
fn cs_smoke_advect_vel(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }
    let at = gid.y * params.width + gid.x;
    if (u_in[at] == 0u) {
        let old = v_in[at];
        v_rw[at] = carried_vel(gid.x, gid.y, old);
    }
}

@compute @workgroup_size(8, 8, 1)
fn cs_smoke_divergence(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }
    let w = params.width;
    let h = params.height;
    let x = gid.x;
    let y = gid.y;
    let at = y * w + x;
    var left = 0.0;
    if (x > 0u) {
        left = v_in[at - 1u].x;
    }
    var right = 0.0;
    if (x + 1u < w) {
        right = v_in[at + 1u].x;
    }
    var up = 0.0;
    if (y > 0u) {
        up = v_in[at - w].y;
    }
    var down = 0.0;
    if (y + 1u < h) {
        down = v_in[at + w].y;
    }
    f_rw_a[at] = 0.5 * (right - left + down - up);
}

@compute @workgroup_size(8, 8, 1)
fn cs_smoke_pressure_rb(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }
    if (((gid.x + gid.y) & 1u) != params.phase) {
        return;
    }
    let w = params.width;
    let h = params.height;
    let x = gid.x;
    let y = gid.y;
    let at = y * w + x;
    if (u_in[at] != 0u) {
        return;
    }
    var sum = 0.0;
    var count = 0.0;
    if (x > 0u && u_in[at - 1u] == 0u) {
        sum += f_rw_b[at - 1u];
        count += 1.0;
    }
    if (x + 1u < w && u_in[at + 1u] == 0u) {
        sum += f_rw_b[at + 1u];
        count += 1.0;
    }
    if (y > 0u && u_in[at - w] == 0u) {
        sum += f_rw_b[at - w];
        count += 1.0;
    }
    if (y + 1u < h && u_in[at + w] == 0u) {
        sum += f_rw_b[at + w];
        count += 1.0;
    }
    if (count > 0.0) {
        f_rw_b[at] = (sum - f_in_a[at]) / count;
    }
}

@compute @workgroup_size(8, 8, 1)
fn cs_smoke_vel_update(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }
    let w = params.width;
    let h = params.height;
    let x = gid.x;
    let y = gid.y;
    let at = y * w + x;
    if (u_in[at] != 0u) {
        return;
    }
    let center_p = f_in_b[at];
    var left_p = center_p;
    if (x > 0u && u_in[at - 1u] == 0u) {
        left_p = f_in_b[at - 1u];
    }
    var right_p = center_p;
    if (x + 1u < w && u_in[at + 1u] == 0u) {
        right_p = f_in_b[at + 1u];
    }
    var up_p = center_p;
    if (y > 0u && u_in[at - w] == 0u) {
        up_p = f_in_b[at - w];
    }
    var down_p = center_p;
    if (y + 1u < h && u_in[at + w] == 0u) {
        down_p = f_in_b[at + w];
    }
    var vel = v_rw[at];
    vel.x -= 0.5 * (right_p - left_p);
    vel.y -= 0.5 * (down_p - up_p);
    v_rw[at] = vel;
}

@compute @workgroup_size(8, 8, 1)
fn cs_smoke_advect_density(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }
    let at = gid.y * params.width + gid.x;
    if (u_in[at] == 0u) {
        f_rw_b[at] = carried_scalar(gid.x, gid.y, v_in[at]) * params.p1;
    }
}

fn pack_byte(v: f32) -> u32 {
    return u32(clamp(round(v * 255.0), 0.0, 255.0));
}

fn eval_level(cell: u32) -> f32 {
    if (params.phase == 0u) {
        return clamp(0.5 + f_in_a[cell] * 0.5, 0.0, 1.0);
    }
    if (params.phase == 1u) {
        return clamp(f_in_a[cell] * params.p2, 0.0, 1.0);
    }
    return clamp(f_in_a[cell], 0.0, 1.0);
}

@compute @workgroup_size(64, 1, 1)
fn cs_pack_output(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (params.channels == 4u) {
        let cell = gid.x;
        if (cell >= params.cells) {
            return;
        }
        let level = eval_level(cell);
        let c = params.low_color + params.diff_color * level;
        let packed = pack_byte(c.x) | (pack_byte(c.y) << 8u) | (pack_byte(c.z) << 16u) | (pack_byte(c.w) << 24u);
        u_rw[params.frame_word_offset + cell] = packed;
        return;
    }
    let word_idx = gid.x;
    let base = word_idx * 4u;
    if (base >= params.cells) {
        return;
    }
    var packed = 0u;
    for (var i = 0u; i < 4u; i++) {
        let cell = base + i;
        if (cell < params.cells) {
            packed |= pack_byte(eval_level(cell)) << (i * 8u);
        }
    }
    u_rw[params.frame_word_offset + word_idx] = packed;
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct GridParams {
    width: u32,
    height: u32,
    cells: u32,
    event_count: u32,
    p0: f32,
    p1: f32,
    p2: f32,
    p3: f32,
    channels: u32,
    frame_word_offset: u32,
    phase: u32,
    event_offset: u32,
    low_color: [f32; 4],
    diff_color: [f32; 4],
}

impl GridParams {
    fn to_bytes(self) -> [u8; 80] {
        let mut out = [0u8; 80];
        let words: [u32; 20] = [
            self.width,
            self.height,
            self.cells,
            self.event_count,
            self.p0.to_bits(),
            self.p1.to_bits(),
            self.p2.to_bits(),
            self.p3.to_bits(),
            self.channels,
            self.frame_word_offset,
            self.phase,
            self.event_offset,
            self.low_color[0].to_bits(),
            self.low_color[1].to_bits(),
            self.low_color[2].to_bits(),
            self.low_color[3].to_bits(),
            self.diff_color[0].to_bits(),
            self.diff_color[1].to_bits(),
            self.diff_color[2].to_bits(),
            self.diff_color[3].to_bits(),
        ];
        for (dst, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *dst = word.to_le_bytes();
        }
        out
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GridEvent {
    kind: u32,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    cx: f32,
    cy: f32,
    radius: f32,
    amount: f32,
    vx: f32,
    vy: f32,
    emit: f32,
    pad3: f32,
}

fn events_to_bytes(events: &[GridEvent]) -> Vec<u8> {
    let mut out = Vec::with_capacity(events.len() * 64);
    for ev in events {
        let words: [u32; 16] = [
            ev.kind,
            ev.x0 as u32,
            ev.y0 as u32,
            ev.x1 as u32,
            ev.y1 as u32,
            ev.pad0,
            ev.pad1,
            ev.pad2,
            ev.cx.to_bits(),
            ev.cy.to_bits(),
            ev.radius.to_bits(),
            ev.amount.to_bits(),
            ev.vx.to_bits(),
            ev.vy.to_bits(),
            ev.emit.to_bits(),
            ev.pad3.to_bits(),
        ];
        for w in words {
            out.extend_from_slice(&w.to_le_bytes());
        }
    }
    out
}

pub(crate) fn device_supports_compute(device: &wgpu::Device) -> bool {
    let limits = device.limits();
    limits.max_storage_buffers_per_shader_stage >= MIN_STORAGE_BUFFERS
        && limits.max_compute_invocations_per_workgroup >= WORKGROUP * WORKGROUP
        && limits.max_compute_workgroup_size_x >= WORKGROUP
        && limits.max_compute_workgroup_size_y >= WORKGROUP
        && limits.max_compute_workgroup_size_x >= 64
        && limits.max_storage_buffer_binding_size >= 64
}

pub(crate) fn backend_tag() -> Option<String> {
    let shared = nsh_render::SharedGpuContext::get().ok()?;
    if !device_supports_compute(shared.device()) {
        return None;
    }
    let info = shared.adapter_info();
    Some(format!("gpu:{}:{}:{}", info.backend, info.device_type, info.name))
}

struct GridPipelines {
    g0_layout: wgpu::BindGroupLayout,
    g1_layout: wgpu::BindGroupLayout,
    g2_layout: wgpu::BindGroupLayout,
    g3_layout: wgpu::BindGroupLayout,
    ripple_spread: wgpu::ComputePipeline,
    ripple_events: wgpu::ComputePipeline,
    reaction_step: wgpu::ComputePipeline,
    reaction_events: wgpu::ComputePipeline,
    smoke_obstacles_buoyancy: wgpu::ComputePipeline,
    smoke_advect_vel: wgpu::ComputePipeline,
    smoke_divergence: wgpu::ComputePipeline,
    smoke_pressure_rb: wgpu::ComputePipeline,
    smoke_vel_update: wgpu::ComputePipeline,
    smoke_advect_density: wgpu::ComputePipeline,
    pack_output: wgpu::ComputePipeline,
}

impl GridPipelines {
    fn new(device: &wgpu::Device, cache: Option<&wgpu::PipelineCache>) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion grid compute"),
            source: wgpu::ShaderSource::Wgsl(SHADER_WGSL.into()),
        });
        let params_size = NonZeroU64::new(std::mem::size_of::<GridParams>() as u64);
        let uniform = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: params_size,
            },
            count: None,
        };
        let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let g0_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gridSim g0"),
            entries: &[uniform(0), storage(1, true)],
        });
        let g1_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gridSim g1"),
            entries: &[storage(0, true), storage(1, false), storage(2, true), storage(3, false)],
        });
        let g2_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gridSim g2"),
            entries: &[storage(0, true), storage(1, false)],
        });
        let g3_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gridSim g3"),
            entries: &[storage(0, true), storage(1, false)],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gridSim layout"),
            bind_group_layouts: &[Some(&g0_layout), Some(&g1_layout), Some(&g2_layout), Some(&g3_layout)],
            immediate_size: 0,
        });
        let make = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache,
            })
        };
        Self {
            g0_layout,
            g1_layout,
            g2_layout,
            g3_layout,
            ripple_spread: make("cs_ripple_spread"),
            ripple_events: make("cs_ripple_events"),
            reaction_step: make("cs_reaction_step"),
            reaction_events: make("cs_reaction_events"),
            smoke_obstacles_buoyancy: make("cs_smoke_obstacles_buoyancy"),
            smoke_advect_vel: make("cs_smoke_advect_vel"),
            smoke_divergence: make("cs_smoke_divergence"),
            smoke_pressure_rb: make("cs_smoke_pressure_rb"),
            smoke_vel_update: make("cs_smoke_vel_update"),
            smoke_advect_density: make("cs_smoke_advect_density"),
            pack_output: make("cs_pack_output"),
        }
    }
}

fn shared_pipelines() -> Option<(&'static nsh_render::SharedGpuContext, &'static GridPipelines)> {
    static PIPELINES: OnceLock<Option<GridPipelines>> = OnceLock::new();
    let shared = nsh_render::SharedGpuContext::get().ok()?;
    if !device_supports_compute(shared.device()) {
        return None;
    }
    let pipelines = PIPELINES.get_or_init(|| Some(GridPipelines::new(shared.device(), shared.wgpu_pipeline_cache())));
    pipelines.as_ref().map(|p| (shared, p))
}

struct GpuTarget<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    shared: Option<&'a nsh_render::SharedGpuContext>,
    pipelines: &'a GridPipelines,
}

impl<'a> GpuTarget<'a> {
    fn submit(&self, commands: wgpu::CommandBuffer) -> wgpu::SubmissionIndex {
        if let Some(shared) = self.shared {
            let _lock = shared.lock_queue();
            self.queue.submit([commands])
        } else {
            self.queue.submit([commands])
        }
    }

    fn wait(&self, submission: wgpu::SubmissionIndex) -> Result<(), Error> {
        if let Some(shared) = self.shared {
            shared.wait_submission(submission).map_err(|e| Error::invalid(format!("gridSim GPU wait: {e}")))
        } else {
            self.device
                .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
                .map(|_| ())
                .map_err(|e| Error::invalid(format!("gridSim GPU wait: {e}")))
        }
    }
}

struct ChunkBuffers {
    uniform_stride: u32,
    max_buffer_size: u64,
    max_storage_bytes: u64,
    params_cap: u64,
    params_buf: wgpu::Buffer,
    events_cap: u64,
    events_buf: wgpu::Buffer,
    g0: wgpu::BindGroup,
    params_data: Vec<u8>,
    events: Vec<GridEvent>,
}

impl ChunkBuffers {
    fn new(device: &wgpu::Device, pipelines: &GridPipelines, initial_slots: usize, initial_events: usize) -> Self {
        let limits = device.limits();
        let align = limits.min_uniform_buffer_offset_alignment.max(32);
        let raw_size = std::mem::size_of::<GridParams>() as u32;
        let uniform_stride = raw_size.div_ceil(align) * align;
        let params_cap = (initial_slots.max(4) as u64 * u64::from(uniform_stride)).max(u64::from(uniform_stride));
        let events_cap = (initial_events.max(64) * std::mem::size_of::<GridEvent>()) as u64;
        let params_buf =
            make_buffer(device, "grid params", params_cap, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        let events_buf =
            make_buffer(device, "grid events", events_cap, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let g0 = make_g0(device, pipelines, &params_buf, &events_buf);
        Self {
            uniform_stride,
            max_buffer_size: limits.max_buffer_size,
            max_storage_bytes: limits.max_storage_buffer_binding_size,
            params_cap,
            params_buf,
            events_cap,
            events_buf,
            g0,
            params_data: Vec::with_capacity(params_cap as usize),
            events: Vec::with_capacity(initial_events.max(64)),
        }
    }

    fn clear(&mut self) {
        self.params_data.clear();
        self.events.clear();
    }

    fn push_params(&mut self, params: GridParams) -> Result<u32, Error> {
        let offset = self.params_data.len();
        let next = offset + self.uniform_stride as usize;
        if next as u64 > self.max_buffer_size || offset > u32::MAX as usize {
            return Err(Error::invalid("gridSim GPU: uniform batch exceeds device buffer limit"));
        }
        self.params_data.extend_from_slice(&params.to_bytes());
        self.params_data.resize(next, 0);
        Ok(offset as u32)
    }

    fn push_events(&mut self, step_events: &[GridEvent]) -> Result<(u32, u32), Error> {
        let start = self.events.len();
        let next_bytes = ((start + step_events.len()) * std::mem::size_of::<GridEvent>()) as u64;
        if next_bytes > self.max_storage_bytes || start + step_events.len() > u32::MAX as usize {
            return Err(Error::invalid("gridSim GPU: event batch exceeds device storage limit"));
        }
        self.events.extend_from_slice(step_events);
        Ok((start as u32, step_events.len() as u32))
    }

    fn events_would_fit(&self, additional: usize) -> bool {
        let next_bytes = ((self.events.len() + additional) * std::mem::size_of::<GridEvent>()) as u64;
        next_bytes <= self.max_storage_bytes
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, pipelines: &GridPipelines) -> Result<(), Error> {
        let mut rebind = false;
        let params_needed = self.params_data.len() as u64;
        if params_needed > self.params_cap {
            if params_needed > self.max_buffer_size {
                return Err(Error::invalid("gridSim GPU: uniform buffer exceeds device limit"));
            }
            let new_cap = (self.params_cap * 2).max(params_needed).min(self.max_buffer_size);
            self.params_buf =
                make_buffer(device, "grid params", new_cap, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
            self.params_cap = new_cap;
            rebind = true;
        }
        let events_needed = (self.events.len() * std::mem::size_of::<GridEvent>()) as u64;
        if events_needed > self.events_cap {
            if events_needed > self.max_storage_bytes {
                return Err(Error::invalid("gridSim GPU: event buffer exceeds device limit"));
            }
            let new_cap = (self.events_cap * 2).max(events_needed).min(self.max_storage_bytes);
            self.events_buf =
                make_buffer(device, "grid events", new_cap, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
            self.events_cap = new_cap;
            rebind = true;
        }
        if rebind {
            self.g0 = make_g0(device, pipelines, &self.params_buf, &self.events_buf);
        }
        if !self.params_data.is_empty() {
            queue.write_buffer(&self.params_buf, 0, &self.params_data);
        }
        if !self.events.is_empty() {
            queue.write_buffer(&self.events_buf, 0, &events_to_bytes(&self.events));
        }
        Ok(())
    }
}

struct DummyBuffers {
    f_ro: wgpu::Buffer,
    f_rw: wgpu::Buffer,
    f2_ro: wgpu::Buffer,
    f2_rw: wgpu::Buffer,
    v_ro: wgpu::Buffer,
    v_rw: wgpu::Buffer,
    u_ro: wgpu::Buffer,
    u_rw: wgpu::Buffer,
}

impl DummyBuffers {
    fn new(device: &wgpu::Device) -> Self {
        let s = wgpu::BufferUsages::STORAGE;
        Self {
            f_ro: make_buffer(device, "grid dummy f_ro", 16, s),
            f_rw: make_buffer(device, "grid dummy f_rw", 16, s),
            f2_ro: make_buffer(device, "grid dummy f2_ro", 16, s),
            f2_rw: make_buffer(device, "grid dummy f2_rw", 16, s),
            v_ro: make_buffer(device, "grid dummy v_ro", 16, s),
            v_rw: make_buffer(device, "grid dummy v_rw", 16, s),
            u_ro: make_buffer(device, "grid dummy u_ro", 16, s),
            u_rw: make_buffer(device, "grid dummy u_rw", 16, s),
        }
    }
}

fn disc_bounds(scene: &Scene, [x, y]: [f32; 2], reach: f32) -> [i32; 4] {
    let span = |at: f32, side: usize| -> (i32, i32) {
        let first = (at - reach).floor().max(0.0) as i32;
        let last = ((at + reach).ceil().max(0.0) as i32).min(side as i32);
        (first, last)
    };
    let (x0, x1) = span(x, scene.width);
    let (y0, y1) = span(y, scene.height);
    [x0, y0, x1, y1]
}

fn make_event(
    kind: u32,
    scene: &Scene,
    [cx, cy]: [f32; 2],
    reach: f32,
    radius: f32,
    amount: f32,
    vel: [f32; 2],
    emit: f32,
) -> GridEvent {
    let [x0, y0, x1, y1] = disc_bounds(scene, [cx, cy], reach);
    GridEvent {
        kind,
        x0,
        y0,
        x1,
        y1,
        pad0: 0,
        pad1: 0,
        pad2: 0,
        cx,
        cy,
        radius,
        amount,
        vx: vel[0],
        vy: vel[1],
        emit,
        pad3: 0.0,
    }
}

fn color_params(scene: &Scene) -> (u32, [f32; 4], [f32; 4]) {
    match scene.colors {
        None => (1, [0.0; 4], [0.0; 4]),
        Some([low, high]) => (4, low, [high[0] - low[0], high[1] - low[1], high[2] - low[2], high[3] - low[3]]),
    }
}

fn make_buffer(device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage,
        mapped_at_creation: false,
    })
}

fn init_f32_buffer(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, data: &[f32]) -> wgpu::Buffer {
    let mut bytes = Vec::with_capacity(data.len() * 4);
    for &v in data {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let buf = make_buffer(
        device,
        label,
        bytes.len() as u64,
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
    );
    if !bytes.is_empty() {
        queue.write_buffer(&buf, 0, &bytes);
    }
    buf
}

fn make_g0(
    device: &wgpu::Device,
    pipelines: &GridPipelines,
    params_buf: &wgpu::Buffer,
    events_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    let params_size = NonZeroU64::new(std::mem::size_of::<GridParams>() as u64);
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gridSim g0"),
        layout: &pipelines.g0_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: params_buf,
                    offset: 0,
                    size: params_size,
                }),
            },
            wgpu::BindGroupEntry { binding: 1, resource: events_buf.as_entire_binding() },
        ],
    })
}

fn make_g1(
    device: &wgpu::Device,
    pipelines: &GridPipelines,
    f_in_a: &wgpu::Buffer,
    f_rw_a: &wgpu::Buffer,
    v_in: &wgpu::Buffer,
    v_rw: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gridSim g1"),
        layout: &pipelines.g1_layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: f_in_a.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: f_rw_a.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: v_in.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 3, resource: v_rw.as_entire_binding() },
        ],
    })
}

fn make_g2(
    device: &wgpu::Device,
    pipelines: &GridPipelines,
    f_in_b: &wgpu::Buffer,
    f_rw_b: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gridSim g2"),
        layout: &pipelines.g2_layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: f_in_b.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: f_rw_b.as_entire_binding() },
        ],
    })
}

fn make_g3(
    device: &wgpu::Device,
    pipelines: &GridPipelines,
    u_in: &wgpu::Buffer,
    u_rw: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gridSim g3"),
        layout: &pipelines.g3_layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: u_in.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: u_rw.as_entire_binding() },
        ],
    })
}

fn pack_into_slice(
    target: &GpuTarget<'_>,
    encoder: &mut wgpu::CommandEncoder,
    g0: &wgpu::BindGroup,
    param_offset: u32,
    g1: &wgpu::BindGroup,
    g2: &wgpu::BindGroup,
    g3: &wgpu::BindGroup,
    workgroups: u32,
) {
    let mut pass = encoder
        .begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("gridSim pack"), timestamp_writes: None });
    pass.set_pipeline(&target.pipelines.pack_output);
    pass.set_bind_group(0, g0, &[param_offset]);
    pass.set_bind_group(1, g1, &[]);
    pass.set_bind_group(2, g2, &[]);
    pass.set_bind_group(3, g3, &[]);
    pass.dispatch_workgroups(workgroups.div_ceil(64), 1, 1);
}

fn submit_and_readback_chunk(
    target: &GpuTarget<'_>,
    mut encoder: wgpu::CommandEncoder,
    src: &wgpu::Buffer,
    staging: &wgpu::Buffer,
    byte_len: u64,
) -> Result<Vec<u8>, Error> {
    encoder.copy_buffer_to_buffer(src, 0, staging, 0, byte_len);
    let sub = target.submit(encoder.finish());
    let slice = staging.slice(..byte_len);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    target.wait(sub)?;
    rx.recv()
        .map_err(|_| Error::invalid("gridSim GPU readback channel closed"))?
        .map_err(|e| Error::invalid(format!("gridSim GPU readback failed: {e}")))?;
    let view = slice.get_mapped_range().map_err(|e| Error::invalid(format!("gridSim GPU map failed: {e}")))?;
    let out = view.to_vec();
    drop(view);
    staging.unmap();
    Ok(out)
}

fn decode_frames(raw_words: &[u8], frames: usize, words_per_frame: usize, bytes_per_frame: usize, out: &mut Vec<u8>) {
    let stride = words_per_frame * 4;
    for frame in 0..frames {
        let slice = &raw_words[frame * stride..frame * stride + bytes_per_frame];
        out.extend_from_slice(slice);
    }
}

pub(super) enum GpuSimInput<'a> {
    Ripple(&'a mut ripple::Ripple),
    Reaction(&'a reaction::Reaction),
    Smoke(&'a smoke::Smoke),
}

#[cfg(test)]
thread_local! {
    static INJECTED_FAILURE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(super) fn with_injected_failure<R>(message: &'static str, f: impl FnOnce() -> R) -> R {
    let prev = INJECTED_FAILURE.with(|slot| slot.replace(Some(message)));
    struct Guard(Option<&'static str>);
    impl Drop for Guard {
        fn drop(&mut self) {
            INJECTED_FAILURE.with(|slot| slot.set(self.0));
        }
    }
    let _guard = Guard(prev);
    f()
}

pub(super) fn run_shared(
    scene: &Scene,
    mut sim: GpuSimInput<'_>,
    frames: u32,
    cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(u32),
) -> Option<Result<Vec<u8>, Error>> {
    let Some((shared, pipelines)) = shared_pipelines() else {
        #[cfg(test)]
        if let Some(message) = INJECTED_FAILURE.with(std::cell::Cell::get) {
            if let GpuSimInput::Ripple(r) = &mut sim {
                let _ = r.next_drops(scene);
            }
            return Some(Err(Error::invalid(message)));
        }
        let _ = &mut sim;
        return None;
    };
    let target = GpuTarget { device: shared.device(), queue: shared.queue(), shared: Some(shared), pipelines };
    Some(run_with_target(&target, scene, sim, frames, cancelled, progress))
}

#[cfg(test)]
pub(crate) fn run_with_device(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene: &Scene,
    sim: GpuSimInput<'_>,
    frames: u32,
    cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(u32),
) -> Result<Vec<u8>, Error> {
    if !device_supports_compute(device) {
        return Err(Error::invalid("gridSim GPU: device lacks compute shader limits"));
    }
    let pipelines = GridPipelines::new(device, None);
    let target = GpuTarget { device, queue, shared: None, pipelines: &pipelines };
    run_with_target(&target, scene, sim, frames, cancelled, progress)
}

fn run_with_target(
    target: &GpuTarget<'_>,
    scene: &Scene,
    sim: GpuSimInput<'_>,
    frames: u32,
    cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(u32),
) -> Result<Vec<u8>, Error> {
    match sim {
        GpuSimInput::Ripple(sim_ripple) => run_ripple(target, scene, sim_ripple, frames, cancelled, progress),
        GpuSimInput::Reaction(sim_reaction) => run_reaction(target, scene, sim_reaction, frames, cancelled, progress),
        GpuSimInput::Smoke(sim_smoke) => run_smoke(target, scene, sim_smoke, frames, cancelled, progress),
    }
}

enum RippleOp {
    Step { param_offset: u32, read_a: bool, has_events: bool },
    Pack { param_offset: u32, read_a: bool },
}

fn run_ripple(
    target: &GpuTarget<'_>,
    scene: &Scene,
    sim: &mut ripple::Ripple,
    frames: u32,
    cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(u32),
) -> Result<Vec<u8>, Error> {
    let device = target.device;
    let queue = target.queue;
    let (w, h) = (scene.width as u32, scene.height as u32);
    let cells = w * h;
    let (channels, low_color, diff_color) = color_params(scene);
    let bytes_per_frame = cells as usize * channels as usize;
    let words_per_frame = if channels == 4 { cells as usize } else { (cells as usize).div_ceil(4) };
    let chunk_frames = (MAX_DISPATCHES_PER_SUBMIT / (scene.steps * 2 + 1).max(1)).clamp(1, 16);
    let out_bytes = (chunk_frames as usize * words_per_frame * 4) as u64;

    let buf_a = init_f32_buffer(device, queue, "ripple a", &sim.now);
    let buf_b = init_f32_buffer(device, queue, "ripple b", &sim.last);
    let d = DummyBuffers::new(device);
    let out_buf =
        make_buffer(device, "grid out", out_bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let staging =
        make_buffer(device, "grid staging", out_bytes, wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);

    let initial_slots = (chunk_frames * (scene.steps + 1) + 1) as usize;
    let initial_events = (scene.obstacles.len() * 2 + 64).max(128);
    let mut chunk = ChunkBuffers::new(device, target.pipelines, initial_slots, initial_events);

    let g1_spread_a = make_g1(device, target.pipelines, &buf_a, &d.f_rw, &d.v_ro, &d.v_rw);
    let g2_spread_b = make_g2(device, target.pipelines, &d.f2_ro, &buf_b);
    let g1_spread_b = make_g1(device, target.pipelines, &buf_b, &d.f_rw, &d.v_ro, &d.v_rw);
    let g2_spread_a = make_g2(device, target.pipelines, &d.f2_ro, &buf_a);

    let g1_ev_a = make_g1(device, target.pipelines, &d.f_ro, &buf_a, &d.v_ro, &d.v_rw);
    let g1_ev_b = make_g1(device, target.pipelines, &d.f_ro, &buf_b, &d.v_ro, &d.v_rw);
    let g2_dummy = make_g2(device, target.pipelines, &d.f2_ro, &d.f2_rw);
    let g3_dummy = make_g3(device, target.pipelines, &d.u_ro, &d.u_rw);
    let g3_out = make_g3(device, target.pipelines, &d.u_ro, &out_buf);

    let mut out = Vec::with_capacity(frames as usize * bytes_per_frame);
    let wg_x = w.div_ceil(WORKGROUP);
    let wg_y = h.div_ceil(WORKGROUP);
    let pack_count = if channels == 4 { cells } else { cells.div_ceil(4) };

    let mut now_is_a = true;
    let base_params = GridParams {
        width: w,
        height: h,
        cells,
        event_count: 0,
        p0: sim.pull,
        p1: sim.keep,
        p2: 0.0,
        p3: 0.0,
        channels,
        frame_word_offset: 0,
        phase: 0,
        event_offset: 0,
        low_color,
        diff_color,
    };

    let mut ops = Vec::with_capacity(initial_slots);
    let mut frames_in_chunk = 0u32;
    let mut progress_frames = Vec::with_capacity(chunk_frames as usize);
    let mut step_events = Vec::new();

    let flush = |chunk: &mut ChunkBuffers,
                 ops: &mut Vec<RippleOp>,
                 frames_in_chunk: &mut u32,
                 progress_frames: &mut Vec<u32>,
                 out: &mut Vec<u8>|
     -> Result<(), Error> {
        if *frames_in_chunk == 0 {
            return Ok(());
        }
        chunk.upload(device, queue, target.pipelines)?;
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ripple chunk") });
        for op in ops.drain(..) {
            match op {
                RippleOp::Step { param_offset, read_a, has_events } => {
                    {
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("ripple spread"),
                            timestamp_writes: None,
                        });
                        pass.set_pipeline(&target.pipelines.ripple_spread);
                        pass.set_bind_group(0, &chunk.g0, &[param_offset]);
                        pass.set_bind_group(1, if read_a { &g1_spread_a } else { &g1_spread_b }, &[]);
                        pass.set_bind_group(2, if read_a { &g2_spread_b } else { &g2_spread_a }, &[]);
                        pass.set_bind_group(3, &g3_dummy, &[]);
                        pass.dispatch_workgroups(wg_x, wg_y, 1);
                    }
                    if has_events {
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("ripple events"),
                            timestamp_writes: None,
                        });
                        pass.set_pipeline(&target.pipelines.ripple_events);
                        pass.set_bind_group(0, &chunk.g0, &[param_offset]);
                        pass.set_bind_group(1, if read_a { &g1_ev_b } else { &g1_ev_a }, &[]);
                        pass.set_bind_group(2, &g2_dummy, &[]);
                        pass.set_bind_group(3, &g3_dummy, &[]);
                        pass.dispatch_workgroups(wg_x, wg_y, 1);
                    }
                }
                RippleOp::Pack { param_offset, read_a } => {
                    pack_into_slice(
                        target,
                        &mut encoder,
                        &chunk.g0,
                        param_offset,
                        if read_a { &g1_spread_a } else { &g1_spread_b },
                        &g2_dummy,
                        &g3_out,
                        pack_count,
                    );
                }
            }
        }
        let copy_bytes = (*frames_in_chunk as usize * words_per_frame * 4) as u64;
        let raw = submit_and_readback_chunk(target, encoder, &out_buf, &staging, copy_bytes)?;
        decode_frames(&raw, *frames_in_chunk as usize, words_per_frame, bytes_per_frame, out);
        chunk.clear();
        *frames_in_chunk = 0;
        for done in progress_frames.drain(..) {
            progress(done);
        }
        Ok(())
    };

    if frames > 0 {
        let off = chunk.push_params(base_params)?;
        ops.push(RippleOp::Pack { param_offset: off, read_a: true });
        frames_in_chunk = 1;
    }

    for frame in 1..frames {
        if frames_in_chunk >= chunk_frames {
            flush(&mut chunk, &mut ops, &mut frames_in_chunk, &mut progress_frames, &mut out)?;
        }
        for part in 0..scene.steps {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let time = |p: u32| f64::from(frame - 1) + f64::from(p) / f64::from(scene.steps);
            let [from_t, to_t] = [time(part), time(part + 1)];
            step_events.clear();
            for obstacle in &scene.obstacles {
                let (from, to) = (obstacle.at(from_t), obstacle.at(to_t));
                if from != to {
                    let reach = obstacle.radius + 0.5;
                    step_events.push(make_event(
                        EVENT_RIPPLE_DISP,
                        scene,
                        to,
                        reach,
                        reach,
                        -ripple::PUSH,
                        [0.0; 2],
                        0.0,
                    ));
                    step_events.push(make_event(
                        EVENT_RIPPLE_DISP,
                        scene,
                        from,
                        reach,
                        reach,
                        ripple::PUSH,
                        [0.0; 2],
                        0.0,
                    ));
                }
            }
            for drop in sim.next_drops(scene) {
                step_events.push(make_event(
                    EVENT_RIPPLE_DROP,
                    scene,
                    [drop[0], drop[1]],
                    drop[2],
                    drop[2],
                    drop[3],
                    [0.0; 2],
                    0.0,
                ));
            }
            #[cfg(test)]
            if let Some(message) = INJECTED_FAILURE.with(std::cell::Cell::get) {
                return Err(Error::invalid(message));
            }
            if !chunk.events_would_fit(step_events.len()) && frames_in_chunk > 0 {
                flush(&mut chunk, &mut ops, &mut frames_in_chunk, &mut progress_frames, &mut out)?;
            }
            let (event_offset, event_count) = chunk.push_events(&step_events)?;
            let step_params = GridParams { event_count, event_offset, ..base_params };
            let param_offset = chunk.push_params(step_params)?;
            let read_a = now_is_a;
            now_is_a = !now_is_a;
            ops.push(RippleOp::Step { param_offset, read_a, has_events: event_count > 0 });
        }
        let pack_params = GridParams {
            frame_word_offset: frames_in_chunk * words_per_frame as u32,
            event_count: 0,
            event_offset: 0,
            phase: 0,
            ..base_params
        };
        let pack_offset = chunk.push_params(pack_params)?;
        ops.push(RippleOp::Pack { param_offset: pack_offset, read_a: now_is_a });
        frames_in_chunk += 1;
        progress_frames.push(frame + 1);
    }
    flush(&mut chunk, &mut ops, &mut frames_in_chunk, &mut progress_frames, &mut out)?;
    Ok(out)
}

enum ReactionOp {
    Step { param_offset: u32, cur_is_0: bool, has_events: bool },
    Pack { param_offset: u32, cur_is_0: bool },
}

fn run_reaction(
    target: &GpuTarget<'_>,
    scene: &Scene,
    sim: &reaction::Reaction,
    frames: u32,
    cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(u32),
) -> Result<Vec<u8>, Error> {
    let device = target.device;
    let queue = target.queue;
    let (w, h) = (scene.width as u32, scene.height as u32);
    let cells = w * h;
    let (channels, low_color, diff_color) = color_params(scene);
    let bytes_per_frame = cells as usize * channels as usize;
    let words_per_frame = if channels == 4 { cells as usize } else { (cells as usize).div_ceil(4) };
    let chunk_frames = (MAX_DISPATCHES_PER_SUBMIT / (scene.steps * 2 + 1).max(1)).clamp(1, 16);
    let out_bytes = (chunk_frames as usize * words_per_frame * 4) as u64;

    let u0 = init_f32_buffer(device, queue, "rx u0", &sim.now[0]);
    let v0 = init_f32_buffer(device, queue, "rx v0", &sim.now[1]);
    let u1 = make_buffer(device, "rx u1", (cells as usize * 4) as u64, wgpu::BufferUsages::STORAGE);
    let v1 = make_buffer(device, "rx v1", (cells as usize * 4) as u64, wgpu::BufferUsages::STORAGE);
    let d = DummyBuffers::new(device);
    let out_buf =
        make_buffer(device, "grid out", out_bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let staging =
        make_buffer(device, "grid staging", out_bytes, wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);

    let initial_slots = (chunk_frames * (scene.steps + 1) + 1) as usize;
    let initial_events = scene.obstacles.len().max(64);
    let mut chunk = ChunkBuffers::new(device, target.pipelines, initial_slots, initial_events);

    let g1_01 = make_g1(device, target.pipelines, &u0, &u1, &d.v_ro, &d.v_rw);
    let g2_01 = make_g2(device, target.pipelines, &v0, &v1);
    let g1_10 = make_g1(device, target.pipelines, &u1, &u0, &d.v_ro, &d.v_rw);
    let g2_10 = make_g2(device, target.pipelines, &v1, &v0);

    let g1_ev = make_g1(device, target.pipelines, &d.f_ro, &d.f_rw, &d.v_ro, &d.v_rw);
    let g2_ev_0 = make_g2(device, target.pipelines, &d.f2_ro, &v0);
    let g2_ev_1 = make_g2(device, target.pipelines, &d.f2_ro, &v1);

    let g1_pack_0 = make_g1(device, target.pipelines, &v0, &d.f_rw, &d.v_ro, &d.v_rw);
    let g1_pack_1 = make_g1(device, target.pipelines, &v1, &d.f_rw, &d.v_ro, &d.v_rw);
    let g2_dummy = make_g2(device, target.pipelines, &d.f2_ro, &d.f2_rw);
    let g3_dummy = make_g3(device, target.pipelines, &d.u_ro, &d.u_rw);
    let g3_out = make_g3(device, target.pipelines, &d.u_ro, &out_buf);

    let mut out = Vec::with_capacity(frames as usize * bytes_per_frame);
    let wg_x = w.div_ceil(WORKGROUP);
    let wg_y = h.div_ceil(WORKGROUP);
    let pack_count = if channels == 4 { cells } else { cells.div_ceil(4) };

    let mut cur_is_0 = true;
    let base_params = GridParams {
        width: w,
        height: h,
        cells,
        event_count: 0,
        p0: sim.feed,
        p1: sim.kill,
        p2: reaction::SHOWN,
        p3: 0.0,
        channels,
        frame_word_offset: 0,
        phase: 1,
        event_offset: 0,
        low_color,
        diff_color,
    };

    let mut ops = Vec::with_capacity(initial_slots);
    let mut frames_in_chunk = 0u32;
    let mut progress_frames = Vec::with_capacity(chunk_frames as usize);
    let mut step_events = Vec::new();

    let flush = |chunk: &mut ChunkBuffers,
                 ops: &mut Vec<ReactionOp>,
                 frames_in_chunk: &mut u32,
                 progress_frames: &mut Vec<u32>,
                 out: &mut Vec<u8>|
     -> Result<(), Error> {
        if *frames_in_chunk == 0 {
            return Ok(());
        }
        chunk.upload(device, queue, target.pipelines)?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rx chunk") });
        for op in ops.drain(..) {
            match op {
                ReactionOp::Step { param_offset, cur_is_0, has_events } => {
                    {
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("rx step"),
                            timestamp_writes: None,
                        });
                        pass.set_pipeline(&target.pipelines.reaction_step);
                        pass.set_bind_group(0, &chunk.g0, &[param_offset]);
                        pass.set_bind_group(1, if cur_is_0 { &g1_01 } else { &g1_10 }, &[]);
                        pass.set_bind_group(2, if cur_is_0 { &g2_01 } else { &g2_10 }, &[]);
                        pass.set_bind_group(3, &g3_dummy, &[]);
                        pass.dispatch_workgroups(wg_x, wg_y, 1);
                    }
                    if has_events {
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("rx events"),
                            timestamp_writes: None,
                        });
                        pass.set_pipeline(&target.pipelines.reaction_events);
                        pass.set_bind_group(0, &chunk.g0, &[param_offset]);
                        pass.set_bind_group(1, &g1_ev, &[]);
                        pass.set_bind_group(2, if cur_is_0 { &g2_ev_1 } else { &g2_ev_0 }, &[]);
                        pass.set_bind_group(3, &g3_dummy, &[]);
                        pass.dispatch_workgroups(wg_x, wg_y, 1);
                    }
                }
                ReactionOp::Pack { param_offset, cur_is_0 } => {
                    pack_into_slice(
                        target,
                        &mut encoder,
                        &chunk.g0,
                        param_offset,
                        if cur_is_0 { &g1_pack_0 } else { &g1_pack_1 },
                        &g2_dummy,
                        &g3_out,
                        pack_count,
                    );
                }
            }
        }
        let copy_bytes = (*frames_in_chunk as usize * words_per_frame * 4) as u64;
        let raw = submit_and_readback_chunk(target, encoder, &out_buf, &staging, copy_bytes)?;
        decode_frames(&raw, *frames_in_chunk as usize, words_per_frame, bytes_per_frame, out);
        chunk.clear();
        *frames_in_chunk = 0;
        for done in progress_frames.drain(..) {
            progress(done);
        }
        Ok(())
    };

    if frames > 0 {
        let off = chunk.push_params(base_params)?;
        ops.push(ReactionOp::Pack { param_offset: off, cur_is_0: true });
        frames_in_chunk = 1;
    }

    for frame in 1..frames {
        if frames_in_chunk >= chunk_frames {
            flush(&mut chunk, &mut ops, &mut frames_in_chunk, &mut progress_frames, &mut out)?;
        }
        for part in 0..scene.steps {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let to_t = f64::from(frame - 1) + f64::from(part + 1) / f64::from(scene.steps);
            step_events.clear();
            for obstacle in &scene.obstacles {
                step_events.push(make_event(
                    EVENT_REACTION_STAMP,
                    scene,
                    obstacle.at(to_t),
                    obstacle.radius,
                    obstacle.radius,
                    reaction::SEEDED,
                    [0.0; 2],
                    0.0,
                ));
            }
            if !chunk.events_would_fit(step_events.len()) && frames_in_chunk > 0 {
                flush(&mut chunk, &mut ops, &mut frames_in_chunk, &mut progress_frames, &mut out)?;
            }
            let (event_offset, event_count) = chunk.push_events(&step_events)?;
            let step_params = GridParams { event_count, event_offset, ..base_params };
            let param_offset = chunk.push_params(step_params)?;
            let prev_is_0 = cur_is_0;
            cur_is_0 = !cur_is_0;
            ops.push(ReactionOp::Step { param_offset, cur_is_0: prev_is_0, has_events: event_count > 0 });
        }
        let pack_params = GridParams {
            frame_word_offset: frames_in_chunk * words_per_frame as u32,
            event_count: 0,
            event_offset: 0,
            phase: 1,
            ..base_params
        };
        let pack_offset = chunk.push_params(pack_params)?;
        ops.push(ReactionOp::Pack { param_offset: pack_offset, cur_is_0 });
        frames_in_chunk += 1;
        progress_frames.push(frame + 1);
    }
    flush(&mut chunk, &mut ops, &mut frames_in_chunk, &mut progress_frames, &mut out)?;
    Ok(out)
}

enum SmokeOp {
    Step { param_offset: u32 },
    Pack { param_offset: u32 },
}

fn run_smoke(
    target: &GpuTarget<'_>,
    scene: &Scene,
    sim: &smoke::Smoke,
    frames: u32,
    cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(u32),
) -> Result<Vec<u8>, Error> {
    let device = target.device;
    let queue = target.queue;
    let (w, h) = (scene.width as u32, scene.height as u32);
    let cells = w * h;
    let (channels, low_color, diff_color) = color_params(scene);
    let bytes_per_frame = cells as usize * channels as usize;
    let words_per_frame = if channels == 4 { cells as usize } else { (cells as usize).div_ceil(4) };
    let dispatches_per_step = 5 + sim.iterations * 2;
    let chunk_frames = (MAX_DISPATCHES_PER_SUBMIT / (scene.steps * dispatches_per_step + 1).max(1)).clamp(1, 8);
    let out_bytes = (chunk_frames as usize * words_per_frame * 4) as u64;

    let f_bytes = (cells as usize * 4) as u64;
    let v_bytes = (cells as usize * 8) as u64;
    let density = init_f32_buffer(device, queue, "smoke density", &sim.density);
    let old_density =
        make_buffer(device, "smoke old density", f_bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
    let pressure = make_buffer(device, "smoke pressure", f_bytes, wgpu::BufferUsages::STORAGE);
    let divergence = make_buffer(device, "smoke divergence", f_bytes, wgpu::BufferUsages::STORAGE);
    let vel = make_buffer(device, "smoke vel", v_bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let old_vel =
        make_buffer(device, "smoke old vel", v_bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
    let solid = make_buffer(device, "smoke solid", f_bytes, wgpu::BufferUsages::STORAGE);
    let d = DummyBuffers::new(device);
    let out_buf =
        make_buffer(device, "grid out", out_bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let staging =
        make_buffer(device, "grid staging", out_bytes, wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);

    let initial_slots = (chunk_frames * (scene.steps + 1) + 3) as usize;
    let initial_events = scene.obstacles.len().max(64);
    let mut chunk = ChunkBuffers::new(device, target.pipelines, initial_slots, initial_events);

    let base_params = GridParams {
        width: w,
        height: h,
        cells,
        event_count: 0,
        p0: sim.lift,
        p1: sim.keep,
        p2: 0.0,
        p3: 0.0,
        channels,
        frame_word_offset: 0,
        phase: 2,
        event_offset: 0,
        low_color,
        diff_color,
    };
    let rb0_params = GridParams { phase: 0, ..base_params };
    let rb1_params = GridParams { phase: 1, ..base_params };

    let g2_dummy = make_g2(device, target.pipelines, &d.f2_ro, &d.f2_rw);
    let g1_obs = make_g1(device, target.pipelines, &d.f_ro, &density, &d.v_ro, &vel);
    let g3_solid_rw = make_g3(device, target.pipelines, &d.u_ro, &solid);
    let g1_adv_v = make_g1(device, target.pipelines, &d.f_ro, &d.f_rw, &old_vel, &vel);
    let g3_solid_ro = make_g3(device, target.pipelines, &solid, &d.u_rw);
    let g1_div = make_g1(device, target.pipelines, &d.f_ro, &divergence, &vel, &d.v_rw);
    let g1_rb = make_g1(device, target.pipelines, &divergence, &d.f_rw, &d.v_ro, &d.v_rw);
    let g2_rb = make_g2(device, target.pipelines, &d.f2_ro, &pressure);
    let g1_vup = make_g1(device, target.pipelines, &d.f_ro, &d.f_rw, &d.v_ro, &vel);
    let g2_vup = make_g2(device, target.pipelines, &pressure, &d.f2_rw);
    let g1_adv_d = make_g1(device, target.pipelines, &old_density, &d.f_rw, &vel, &d.v_rw);
    let g2_adv_d = make_g2(device, target.pipelines, &d.f2_ro, &density);
    let g1_pack = make_g1(device, target.pipelines, &density, &d.f_rw, &d.v_ro, &d.v_rw);
    let g3_out = make_g3(device, target.pipelines, &d.u_ro, &out_buf);

    let mut out = Vec::with_capacity(frames as usize * bytes_per_frame);
    let wg_x = w.div_ceil(WORKGROUP);
    let wg_y = h.div_ceil(WORKGROUP);
    let pack_count = if channels == 4 { cells } else { cells.div_ceil(4) };

    let mut ops = Vec::with_capacity(initial_slots);
    let mut frames_in_chunk = 0u32;
    let mut progress_frames = Vec::with_capacity(chunk_frames as usize);
    let mut step_events = Vec::new();
    let mut rb_offsets = (chunk.push_params(rb0_params)?, chunk.push_params(rb1_params)?);

    let flush = |chunk: &mut ChunkBuffers,
                 ops: &mut Vec<SmokeOp>,
                 frames_in_chunk: &mut u32,
                 progress_frames: &mut Vec<u32>,
                 rb_offsets: &mut (u32, u32),
                 out: &mut Vec<u8>|
     -> Result<(), Error> {
        if *frames_in_chunk == 0 {
            return Ok(());
        }
        chunk.upload(device, queue, target.pipelines)?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("smoke chunk") });
        let (rb0_off, rb1_off) = *rb_offsets;
        for op in ops.drain(..) {
            match op {
                SmokeOp::Step { param_offset } => {
                    {
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("smoke obs"),
                            timestamp_writes: None,
                        });
                        pass.set_pipeline(&target.pipelines.smoke_obstacles_buoyancy);
                        pass.set_bind_group(0, &chunk.g0, &[param_offset]);
                        pass.set_bind_group(1, &g1_obs, &[]);
                        pass.set_bind_group(2, &g2_dummy, &[]);
                        pass.set_bind_group(3, &g3_solid_rw, &[]);
                        pass.dispatch_workgroups(wg_x, wg_y, 1);
                    }
                    encoder.copy_buffer_to_buffer(&vel, 0, &old_vel, 0, v_bytes);
                    {
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("smoke advect vel"),
                            timestamp_writes: None,
                        });
                        pass.set_pipeline(&target.pipelines.smoke_advect_vel);
                        pass.set_bind_group(0, &chunk.g0, &[param_offset]);
                        pass.set_bind_group(1, &g1_adv_v, &[]);
                        pass.set_bind_group(2, &g2_dummy, &[]);
                        pass.set_bind_group(3, &g3_solid_ro, &[]);
                        pass.dispatch_workgroups(wg_x, wg_y, 1);
                    }
                    {
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("smoke div"),
                            timestamp_writes: None,
                        });
                        pass.set_pipeline(&target.pipelines.smoke_divergence);
                        pass.set_bind_group(0, &chunk.g0, &[param_offset]);
                        pass.set_bind_group(1, &g1_div, &[]);
                        pass.set_bind_group(2, &g2_dummy, &[]);
                        pass.set_bind_group(3, &g3_solid_ro, &[]);
                        pass.dispatch_workgroups(wg_x, wg_y, 1);
                    }
                    for _ in 0..sim.iterations {
                        for rb_off in [rb0_off, rb1_off] {
                            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                                label: Some("smoke rb"),
                                timestamp_writes: None,
                            });
                            pass.set_pipeline(&target.pipelines.smoke_pressure_rb);
                            pass.set_bind_group(0, &chunk.g0, &[rb_off]);
                            pass.set_bind_group(1, &g1_rb, &[]);
                            pass.set_bind_group(2, &g2_rb, &[]);
                            pass.set_bind_group(3, &g3_solid_ro, &[]);
                            pass.dispatch_workgroups(wg_x, wg_y, 1);
                        }
                    }
                    {
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("smoke vel up"),
                            timestamp_writes: None,
                        });
                        pass.set_pipeline(&target.pipelines.smoke_vel_update);
                        pass.set_bind_group(0, &chunk.g0, &[param_offset]);
                        pass.set_bind_group(1, &g1_vup, &[]);
                        pass.set_bind_group(2, &g2_vup, &[]);
                        pass.set_bind_group(3, &g3_solid_ro, &[]);
                        pass.dispatch_workgroups(wg_x, wg_y, 1);
                    }
                    encoder.copy_buffer_to_buffer(&density, 0, &old_density, 0, f_bytes);
                    {
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("smoke advect dens"),
                            timestamp_writes: None,
                        });
                        pass.set_pipeline(&target.pipelines.smoke_advect_density);
                        pass.set_bind_group(0, &chunk.g0, &[param_offset]);
                        pass.set_bind_group(1, &g1_adv_d, &[]);
                        pass.set_bind_group(2, &g2_adv_d, &[]);
                        pass.set_bind_group(3, &g3_solid_ro, &[]);
                        pass.dispatch_workgroups(wg_x, wg_y, 1);
                    }
                }
                SmokeOp::Pack { param_offset } => {
                    pack_into_slice(
                        target,
                        &mut encoder,
                        &chunk.g0,
                        param_offset,
                        &g1_pack,
                        &g2_dummy,
                        &g3_out,
                        pack_count,
                    );
                }
            }
        }
        let copy_bytes = (*frames_in_chunk as usize * words_per_frame * 4) as u64;
        let raw = submit_and_readback_chunk(target, encoder, &out_buf, &staging, copy_bytes)?;
        decode_frames(&raw, *frames_in_chunk as usize, words_per_frame, bytes_per_frame, out);
        chunk.clear();
        *rb_offsets = (chunk.push_params(rb0_params)?, chunk.push_params(rb1_params)?);
        *frames_in_chunk = 0;
        for done in progress_frames.drain(..) {
            progress(done);
        }
        Ok(())
    };

    if frames > 0 {
        let off = chunk.push_params(base_params)?;
        ops.push(SmokeOp::Pack { param_offset: off });
        frames_in_chunk = 1;
    }

    for frame in 1..frames {
        if frames_in_chunk >= chunk_frames {
            flush(&mut chunk, &mut ops, &mut frames_in_chunk, &mut progress_frames, &mut rb_offsets, &mut out)?;
        }
        for part in 0..scene.steps {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let time = |p: u32| f64::from(frame - 1) + f64::from(p) / f64::from(scene.steps);
            let [from_t, to_t] = [time(part), time(part + 1)];
            step_events.clear();
            for obstacle in &scene.obstacles {
                let (start, end) = (obstacle.at(from_t), obstacle.at(to_t));
                let kind = if obstacle.emit > 0.0 { EVENT_SMOKE_EMIT } else { EVENT_SMOKE_SOLID };
                step_events.push(make_event(
                    kind,
                    scene,
                    end,
                    obstacle.radius,
                    obstacle.radius,
                    0.0,
                    [end[0] - start[0], end[1] - start[1]],
                    obstacle.emit,
                ));
            }
            if !chunk.events_would_fit(step_events.len()) && frames_in_chunk > 0 {
                flush(&mut chunk, &mut ops, &mut frames_in_chunk, &mut progress_frames, &mut rb_offsets, &mut out)?;
            }
            let (event_offset, event_count) = chunk.push_events(&step_events)?;
            let step_params = GridParams { event_count, event_offset, phase: 0, ..base_params };
            let param_offset = chunk.push_params(step_params)?;
            ops.push(SmokeOp::Step { param_offset });
        }
        let pack_params = GridParams {
            frame_word_offset: frames_in_chunk * words_per_frame as u32,
            event_count: 0,
            event_offset: 0,
            phase: 2,
            ..base_params
        };
        let pack_offset = chunk.push_params(pack_params)?;
        ops.push(SmokeOp::Pack { param_offset: pack_offset });
        frames_in_chunk += 1;
        progress_frames.push(frame + 1);
    }
    flush(&mut chunk, &mut ops, &mut frames_in_chunk, &mut progress_frames, &mut rb_offsets, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_wgsl_validates_in_naga_without_oob_select_reads() {
        assert!(!SHADER_WGSL.contains("select(0.0, v_in[at - 1u]"));
        assert!(!SHADER_WGSL.contains("select(center_p, f_in_b[at - 1u]"));
        let module = wgpu::naga::front::wgsl::parse_str(SHADER_WGSL).expect("parse grid wgsl");
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        );
        validator.validate(&module).expect("validate grid wgsl");
    }
}
