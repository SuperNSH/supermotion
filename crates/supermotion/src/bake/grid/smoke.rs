use std::{
    any::Any,
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{Arc, Condvar, Mutex, OnceLock, PoisonError},
    thread,
};

use serde_json::{Map, Value};

use super::{Rule, Scene, number, over_disc, whole};
use crate::Error;

pub(super) const FIELDS: &[&str] = &["buoyancy", "dissipation", "iterations"];

const LIFT: f32 = 0.1;
const PARALLEL_CELLS: usize = 131_072;
const MAX_WORKERS: usize = 8;

fn cached_parallelism() -> usize {
    static CORES: OnceLock<usize> = OnceLock::new();
    *CORES.get_or_init(|| thread::available_parallelism().map_or(1, std::num::NonZero::get))
}

pub(super) fn worker_count(width: usize, height: usize) -> usize {
    if width * height < PARALLEL_CELLS {
        return 1;
    }
    cached_parallelism().min(MAX_WORKERS).min(height)
}

struct Latch {
    remaining: Mutex<usize>,
    done: Condvar,
    panic: Mutex<Option<Box<dyn Any + Send>>>,
}

impl Latch {
    fn new(count: usize) -> Self {
        Self { remaining: Mutex::new(count), done: Condvar::new(), panic: Mutex::new(None) }
    }

    fn wait(&self) {
        let mut rem = self.remaining.lock().unwrap_or_else(PoisonError::into_inner);
        while *rem > 0 {
            rem = self.done.wait(rem).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn finish(&self, result: thread::Result<()>) {
        if let Err(payload) = result {
            let mut slot = self.panic.lock().unwrap_or_else(PoisonError::into_inner);
            if slot.is_none() {
                *slot = Some(payload);
            }
        }
        let mut rem = self.remaining.lock().unwrap_or_else(PoisonError::into_inner);
        *rem -= 1;
        if *rem == 0 {
            self.done.notify_one();
        }
    }
}

struct LatchGuard<'a>(&'a Latch);

impl Drop for LatchGuard<'_> {
    fn drop(&mut self) {
        self.0.wait();
    }
}

struct PoolJob {
    run: unsafe fn(*const (), usize),
    ctx: *const (),
    index: usize,
    latch: *const Latch,
}

// SAFETY: `ctx` points to a `Sync` closure alive until `latch` reaches 0, and `latch` outlives the job.
unsafe impl Send for PoolJob {}

struct PoolState {
    queue: Mutex<VecDeque<PoolJob>>,
    wake: Condvar,
}

struct GridPool {
    state: Arc<PoolState>,
    workers: usize,
}

impl GridPool {
    fn new(max_workers: usize) -> Self {
        let state = Arc::new(PoolState { queue: Mutex::new(VecDeque::new()), wake: Condvar::new() });
        let mut workers = 0;
        for id in 0..max_workers {
            let shared = Arc::clone(&state);
            let spawned = thread::Builder::new().name(format!("supermotion-grid-{id}")).spawn(move || {
                loop {
                    let job = {
                        let mut queue = shared.queue.lock().unwrap_or_else(PoisonError::into_inner);
                        while queue.is_empty() {
                            queue = shared.wake.wait(queue).unwrap_or_else(PoisonError::into_inner);
                        }
                        queue.pop_front()
                    };
                    let Some(job) = job else { continue };
                    // SAFETY: caller's `LatchGuard` keeps `job.ctx` alive until `finish` decrements `remaining`.
                    let result = catch_unwind(AssertUnwindSafe(|| unsafe { (job.run)(job.ctx, job.index) }));
                    // SAFETY: `job.latch` stays alive on the caller's stack until `finish` signals `remaining == 0`.
                    unsafe { (*job.latch).finish(result) };
                }
            });
            if spawned.is_ok() {
                workers += 1;
            }
        }
        Self { state, workers }
    }

    fn dispatch<F: Fn(usize) + Sync>(&self, count: usize, f: &F) {
        if count <= 1 || self.workers == 0 {
            for index in 0..count {
                f(index);
            }
            return;
        }
        unsafe fn run_fn<F: Fn(usize) + Sync>(ctx: *const (), index: usize) {
            // SAFETY: `ctx` was created from `f: &F` which outlives `LatchGuard`.
            let f = unsafe { &*ctx.cast::<F>() };
            f(index);
        }
        let latch = Latch::new(count - 1);
        let ctx = std::ptr::from_ref(f).cast::<()>();
        let latch_ptr = std::ptr::from_ref(&latch);
        {
            let mut queue = self.state.queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue.reserve(count - 1);
            for index in 1..count {
                queue.push_back(PoolJob { run: run_fn::<F>, ctx, index, latch: latch_ptr });
            }
            self.state.wake.notify_all();
        }
        let guard = LatchGuard(&latch);
        let local = catch_unwind(AssertUnwindSafe(|| f(0)));
        drop(guard);
        if let Err(payload) = local {
            resume_unwind(payload);
        }
        if let Some(payload) = latch.panic.into_inner().unwrap_or_else(PoisonError::into_inner) {
            resume_unwind(payload);
        }
    }
}

fn grid_pool() -> &'static GridPool {
    static POOL: OnceLock<GridPool> = OnceLock::new();
    POOL.get_or_init(|| GridPool::new(cached_parallelism().min(MAX_WORKERS).saturating_sub(1)))
}

struct SendMutPtr<T>(*mut T);

impl<T> SendMutPtr<T> {
    fn ptr(&self) -> *mut T {
        self.0
    }
}

// SAFETY: each worker operates on a strictly disjoint sub-slice.
unsafe impl<T: Send> Send for SendMutPtr<T> {}
// SAFETY: concurrent accesses are strictly to disjoint indices; no aliasing occurs.
unsafe impl<T: Send> Sync for SendMutPtr<T> {}

pub(super) fn parallel_chunks<T: Send>(out: &mut [T], chunk_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let total = out.len();
    if total == 0 || chunk_len == 0 || chunk_len >= total {
        f(0, out);
        return;
    }
    let count = total.div_ceil(chunk_len);
    let base = SendMutPtr(out.as_mut_ptr());
    grid_pool().dispatch(count, &|index| {
        let start = index * chunk_len;
        let len = (total - start).min(chunk_len);
        // SAFETY: each `index` in `0..count` produces a disjoint range within `0..total`.
        let slice = unsafe { std::slice::from_raw_parts_mut(base.ptr().add(start), len) };
        f(index, slice);
    });
}

pub(super) fn parallel_chunks2<T: Send>(
    out_a: &mut [T],
    out_b: &mut [T],
    chunk_len: usize,
    f: impl Fn(usize, &mut [T], &mut [T]) + Sync,
) {
    debug_assert_eq!(out_a.len(), out_b.len());
    let total = out_a.len().min(out_b.len());
    if total == 0 || chunk_len == 0 || chunk_len >= total {
        f(0, out_a, out_b);
        return;
    }
    let count = total.div_ceil(chunk_len);
    let base_a = SendMutPtr(out_a.as_mut_ptr());
    let base_b = SendMutPtr(out_b.as_mut_ptr());
    grid_pool().dispatch(count, &|index| {
        let start = index * chunk_len;
        let len = (total - start).min(chunk_len);
        // SAFETY: each `index` in `0..count` produces disjoint ranges within `out_a` and `out_b`.
        let (slice_a, slice_b) = unsafe {
            (
                std::slice::from_raw_parts_mut(base_a.ptr().add(start), len),
                std::slice::from_raw_parts_mut(base_b.ptr().add(start), len),
            )
        };
        f(index, slice_a, slice_b);
    });
}

#[inline(always)]
fn sample_bilinear(field: &[f32], top: usize, bot: usize, c0: usize, c1: usize, across: f32, down: f32) -> f32 {
    let top_left = field[top + c0];
    let top_mix = top_left + (field[top + c1] - top_left) * across;
    let bot_left = field[bot + c0];
    let bot_mix = bot_left + (field[bot + c1] - bot_left) * across;
    top_mix + (bot_mix - top_mix) * down
}

fn divergence_band(u: &[f32], v: &[f32], out: &mut [f32], width: usize, height: usize, start_row: usize) {
    let rows = out.len() / width;
    for local_row in 0..rows {
        let row = start_row + local_row;
        let row_off = row * width;
        let u_row = &u[row_off..row_off + width];
        let dst = &mut out[local_row * width..(local_row + 1) * width];
        if row > 0 && row + 1 < height && width >= 2 {
            let v_up = &v[row_off - width..row_off];
            let v_dn = &v[row_off + width..row_off + 2 * width];
            dst[0] = 0.5 * (u_row[1] - 0.0 + v_dn[0] - v_up[0]);
            for col in 1..width - 1 {
                dst[col] = 0.5 * (u_row[col + 1] - u_row[col - 1] + v_dn[col] - v_up[col]);
            }
            let last = width - 1;
            dst[last] = 0.5 * (0.0 - u_row[last - 1] + v_dn[last] - v_up[last]);
        } else {
            let has_up = row > 0;
            let has_down = row + 1 < height;
            for (col, slot) in dst.iter_mut().enumerate() {
                let left = if col > 0 { u_row[col - 1] } else { 0.0 };
                let right = if col + 1 < width { u_row[col + 1] } else { 0.0 };
                let up = if has_up { v[row_off - width + col] } else { 0.0 };
                let down = if has_down { v[row_off + width + col] } else { 0.0 };
                *slot = 0.5 * (right - left + down - up);
            }
        }
    }
}

#[inline(always)]
fn solve_pressure_cell(
    solid: &[bool],
    divergence: &[f32],
    pressure: &mut [f32],
    width: usize,
    height: usize,
    row: usize,
    col: usize,
) {
    let at = row * width + col;
    if solid[at] {
        return;
    }
    let mut sum = 0.0f32;
    let mut count = 0.0f32;
    if col > 0 && !solid[at - 1] {
        sum += pressure[at - 1];
        count += 1.0;
    }
    if col + 1 < width && !solid[at + 1] {
        sum += pressure[at + 1];
        count += 1.0;
    }
    if row > 0 && !solid[at - width] {
        sum += pressure[at - width];
        count += 1.0;
    }
    if row + 1 < height && !solid[at + width] {
        sum += pressure[at + width];
        count += 1.0;
    }
    if count > 0.0 {
        pressure[at] = (sum - divergence[at]) / count;
    }
}

fn solve_pressure(
    solid: &[bool],
    any_solid: bool,
    divergence: &[f32],
    pressure: &mut [f32],
    width: usize,
    height: usize,
    iterations: u32,
) {
    // why: in-place Gauss-Seidel stays serial so .smbake outputs remain bit-identical across worker counts.
    if width < 2 || height < 2 {
        for _ in 0..iterations {
            for row in 0..height {
                for col in 0..width {
                    solve_pressure_cell(solid, divergence, pressure, width, height, row, col);
                }
            }
        }
        return;
    }
    let last_col = width - 1;
    let last_row = height - 1;
    if !any_solid {
        for _ in 0..iterations {
            pressure[0] = (((0.0 + pressure[1]) + pressure[width]) - divergence[0]) / 2.0;
            for col in 1..last_col {
                let sum = ((0.0 + pressure[col - 1]) + pressure[col + 1]) + pressure[width + col];
                pressure[col] = (sum - divergence[col]) / 3.0;
            }
            pressure[last_col] =
                (((0.0 + pressure[last_col - 1]) + pressure[width + last_col]) - divergence[last_col]) / 2.0;

            for row in 1..last_row {
                let base = row * width;
                let sum_first = ((0.0 + pressure[base + 1]) + pressure[base - width]) + pressure[base + width];
                pressure[base] = (sum_first - divergence[base]) / 3.0;
                for col in 1..last_col {
                    let at = base + col;
                    let sum =
                        (((0.0 + pressure[at - 1]) + pressure[at + 1]) + pressure[at - width]) + pressure[at + width];
                    pressure[at] = (sum - divergence[at]) / 4.0;
                }
                let at_last = base + last_col;
                let sum_last = ((0.0 + pressure[at_last - 1]) + pressure[at_last - width]) + pressure[at_last + width];
                pressure[at_last] = (sum_last - divergence[at_last]) / 3.0;
            }

            let base = last_row * width;
            pressure[base] = (((0.0 + pressure[base + 1]) + pressure[base - width]) - divergence[base]) / 2.0;
            for col in 1..last_col {
                let at = base + col;
                let sum = ((0.0 + pressure[at - 1]) + pressure[at + 1]) + pressure[at - width];
                pressure[at] = (sum - divergence[at]) / 3.0;
            }
            let at_last = base + last_col;
            pressure[at_last] =
                (((0.0 + pressure[at_last - 1]) + pressure[at_last - width]) - divergence[at_last]) / 2.0;
        }
        return;
    }
    for _ in 0..iterations {
        for col in 0..width {
            solve_pressure_cell(solid, divergence, pressure, width, height, 0, col);
        }
        for row in 1..last_row {
            let base = row * width;
            solve_pressure_cell(solid, divergence, pressure, width, height, row, 0);
            for col in 1..last_col {
                let at = base + col;
                if solid[at] {
                    continue;
                }
                if !(solid[at - 1] | solid[at + 1] | solid[at - width] | solid[at + width]) {
                    let sum =
                        (((0.0 + pressure[at - 1]) + pressure[at + 1]) + pressure[at - width]) + pressure[at + width];
                    pressure[at] = (sum - divergence[at]) / 4.0;
                } else {
                    let mut sum = 0.0f32;
                    let mut count = 0.0f32;
                    if !solid[at - 1] {
                        sum += pressure[at - 1];
                        count += 1.0;
                    }
                    if !solid[at + 1] {
                        sum += pressure[at + 1];
                        count += 1.0;
                    }
                    if !solid[at - width] {
                        sum += pressure[at - width];
                        count += 1.0;
                    }
                    if !solid[at + width] {
                        sum += pressure[at + width];
                        count += 1.0;
                    }
                    if count > 0.0 {
                        pressure[at] = (sum - divergence[at]) / count;
                    }
                }
            }
            solve_pressure_cell(solid, divergence, pressure, width, height, row, last_col);
        }
        for col in 0..width {
            solve_pressure_cell(solid, divergence, pressure, width, height, last_row, col);
        }
    }
}

fn velocity_update_band(
    solid: &[bool],
    any_solid: bool,
    pressure: &[f32],
    u: &mut [f32],
    v: &mut [f32],
    width: usize,
    height: usize,
    start_row: usize,
) {
    let rows = u.len() / width;
    for local_row in 0..rows {
        let row = start_row + local_row;
        let row_off = row * width;
        let dst_off = local_row * width;
        let u_row = &mut u[dst_off..dst_off + width];
        let v_row = &mut v[dst_off..dst_off + width];
        if !any_solid && row > 0 && row + 1 < height && width >= 2 {
            let p_row = &pressure[row_off..row_off + width];
            let p_up = &pressure[row_off - width..row_off];
            let p_dn = &pressure[row_off + width..row_off + 2 * width];
            u_row[0] -= 0.5 * (p_row[1] - p_row[0]);
            v_row[0] -= 0.5 * (p_dn[0] - p_up[0]);
            for col in 1..width - 1 {
                u_row[col] -= 0.5 * (p_row[col + 1] - p_row[col - 1]);
                v_row[col] -= 0.5 * (p_dn[col] - p_up[col]);
            }
            let last = width - 1;
            u_row[last] -= 0.5 * (p_row[last] - p_row[last - 1]);
            v_row[last] -= 0.5 * (p_dn[last] - p_up[last]);
            continue;
        }
        let interior_row = row > 0 && row + 1 < height && width >= 2;
        if interior_row {
            let update_edge = |col: usize, u_slot: &mut f32, v_slot: &mut f32| {
                let at = row_off + col;
                if solid[at] {
                    return;
                }
                let center = pressure[at];
                let left = if col > 0 && !solid[at - 1] { pressure[at - 1] } else { center };
                let right = if col + 1 < width && !solid[at + 1] { pressure[at + 1] } else { center };
                let up = if !solid[at - width] { pressure[at - width] } else { center };
                let down = if !solid[at + width] { pressure[at + width] } else { center };
                *u_slot -= 0.5 * (right - left);
                *v_slot -= 0.5 * (down - up);
            };
            update_edge(0, &mut u_row[0], &mut v_row[0]);
            for col in 1..width - 1 {
                let at = row_off + col;
                if solid[at] {
                    continue;
                }
                if !(solid[at - 1] | solid[at + 1] | solid[at - width] | solid[at + width]) {
                    u_row[col] -= 0.5 * (pressure[at + 1] - pressure[at - 1]);
                    v_row[col] -= 0.5 * (pressure[at + width] - pressure[at - width]);
                } else {
                    let center = pressure[at];
                    let left = if !solid[at - 1] { pressure[at - 1] } else { center };
                    let right = if !solid[at + 1] { pressure[at + 1] } else { center };
                    let up = if !solid[at - width] { pressure[at - width] } else { center };
                    let down = if !solid[at + width] { pressure[at + width] } else { center };
                    u_row[col] -= 0.5 * (right - left);
                    v_row[col] -= 0.5 * (down - up);
                }
            }
            let last = width - 1;
            update_edge(last, &mut u_row[last], &mut v_row[last]);
        } else {
            let has_up = row > 0;
            let has_down = row + 1 < height;
            for col in 0..width {
                let at = row_off + col;
                if solid[at] {
                    continue;
                }
                let center = pressure[at];
                let left = if col > 0 && !solid[at - 1] { pressure[at - 1] } else { center };
                let right = if col + 1 < width && !solid[at + 1] { pressure[at + 1] } else { center };
                let up = if has_up && !solid[at - width] { pressure[at - width] } else { center };
                let down = if has_down && !solid[at + width] { pressure[at + width] } else { center };
                u_row[col] -= 0.5 * (right - left);
                v_row[col] -= 0.5 * (down - up);
            }
        }
    }
}

fn advect_velocity_band(
    solid: &[bool],
    old_u: &[f32],
    old_v: &[f32],
    out_u: &mut [f32],
    out_v: &mut [f32],
    width: usize,
    height: usize,
    start_row: usize,
) {
    let max_col = width - 1;
    let max_row = height - 1;
    let max_x = max_col as f32;
    let max_y = max_row as f32;
    let rows = out_u.len() / width;
    for local_row in 0..rows {
        let row = start_row + local_row;
        let row_f = row as f32;
        let row_off = row * width;
        let dst_off = local_row * width;
        let dst_u = &mut out_u[dst_off..dst_off + width];
        let dst_v = &mut out_v[dst_off..dst_off + width];
        for col in 0..width {
            let at = row_off + col;
            if solid[at] {
                dst_u[col] = old_u[at];
                dst_v[col] = old_v[at];
                continue;
            }
            let x = (col as f32 - old_u[at]).clamp(0.0, max_x);
            let y = (row_f - old_v[at]).clamp(0.0, max_y);
            let (c0, r0) = (x as usize, y as usize);
            let (c1, r1) = ((c0 + 1).min(max_col), (r0 + 1).min(max_row));
            let (across, down) = (x - c0 as f32, y - r0 as f32);
            let top = r0 * width;
            let bot = r1 * width;
            dst_u[col] = sample_bilinear(old_u, top, bot, c0, c1, across, down);
            dst_v[col] = sample_bilinear(old_v, top, bot, c0, c1, across, down);
        }
    }
}

fn advect_density_band(
    solid: &[bool],
    old_density: &[f32],
    u: &[f32],
    v: &[f32],
    out: &mut [f32],
    width: usize,
    height: usize,
    start_row: usize,
    keep: f32,
) {
    let max_col = width - 1;
    let max_row = height - 1;
    let max_x = max_col as f32;
    let max_y = max_row as f32;
    let rows = out.len() / width;
    for local_row in 0..rows {
        let row = start_row + local_row;
        let row_f = row as f32;
        let row_off = row * width;
        let dst = &mut out[local_row * width..(local_row + 1) * width];
        for (col, slot) in dst.iter_mut().enumerate() {
            let at = row_off + col;
            if solid[at] {
                *slot = old_density[at];
                continue;
            }
            let x = (col as f32 - u[at]).clamp(0.0, max_x);
            let y = (row_f - v[at]).clamp(0.0, max_y);
            let (c0, r0) = (x as usize, y as usize);
            let (c1, r1) = ((c0 + 1).min(max_col), (r0 + 1).min(max_row));
            let (across, down) = (x - c0 as f32, y - r0 as f32);
            *slot = sample_bilinear(old_density, r0 * width, r1 * width, c0, c1, across, down) * keep;
        }
    }
}

pub(super) struct Smoke {
    pub(super) lift: f32,
    pub(super) keep: f32,
    pub(super) iterations: u32,
    pub(super) density: Vec<f32>,
    velocity: [Vec<f32>; 2],
    old: [Vec<f32>; 2],
    pressure: Vec<f32>,
    divergence: Vec<f32>,
    solid: Vec<bool>,
    any_solid: bool,
}

impl Smoke {
    pub(super) fn new(map: &Map<String, Value>, scene: &Scene) -> Result<Self, Error> {
        let buoyancy = number("buoyancy", map.get("buoyancy"), Some(1.0), [-10.0, 10.0])? as f32;
        let density = scene.marks();
        let still = vec![0.0; density.len()];
        Ok(Self {
            lift: LIFT * buoyancy,
            keep: number("dissipation", map.get("dissipation"), Some(0.99), [0.0, 1.0])? as f32,
            iterations: match map.get("iterations") {
                None => 20,
                value => whole("iterations", value, None, [1, 80])? as u32,
            },
            density,
            velocity: [still.clone(), still.clone()],
            old: [still.clone(), still.clone()],
            pressure: still.clone(),
            divergence: still,
            solid: vec![false; scene.width * scene.height],
            any_solid: false,
        })
    }

    fn obstacles(&mut self, scene: &Scene, [from, to]: [f64; 2]) {
        if self.any_solid {
            self.solid.fill(false);
            self.any_solid = false;
        }
        for obstacle in &scene.obstacles {
            let radius = obstacle.radius;
            let (start, end) = (obstacle.at(from), obstacle.at(to));
            over_disc(scene, end, radius, |cell, dx, dy| {
                if dx * dx + dy * dy >= radius * radius {
                    return;
                }
                if obstacle.emit > 0.0 {
                    self.density[cell] = self.density[cell].max(obstacle.emit);
                } else {
                    self.solid[cell] = true;
                    self.any_solid = true;
                    self.density[cell] = 0.0;
                    for axis in 0..2 {
                        self.velocity[axis][cell] = end[axis] - start[axis];
                    }
                }
            });
        }
    }

    fn project(&mut self, scene: &Scene) {
        let (width, height) = (scene.width, scene.height);
        let workers = worker_count(width, height);
        let band_rows = height.div_ceil(workers);
        let band_len = band_rows * width;
        {
            let [u, v] = &self.velocity;
            let divergence = &mut self.divergence;
            if workers <= 1 {
                divergence_band(u, v, divergence, width, height, 0);
            } else {
                parallel_chunks(divergence, band_len, |index, out| {
                    divergence_band(u, v, out, width, height, index * band_rows);
                });
            }
        }
        solve_pressure(
            &self.solid,
            self.any_solid,
            &self.divergence,
            &mut self.pressure,
            width,
            height,
            self.iterations,
        );
        let solid = &self.solid;
        let any_solid = self.any_solid;
        let pressure = &self.pressure;
        let [u, v] = &mut self.velocity;
        if workers <= 1 {
            velocity_update_band(solid, any_solid, pressure, u, v, width, height, 0);
        } else {
            parallel_chunks2(u, v, band_len, |index, dst_u, dst_v| {
                velocity_update_band(solid, any_solid, pressure, dst_u, dst_v, width, height, index * band_rows);
            });
        }
    }
}

impl Rule for Smoke {
    fn step(&mut self, scene: &Scene, frames: [f64; 2]) {
        self.obstacles(scene, frames);
        let (width, height) = (scene.width, scene.height);
        let workers = worker_count(width, height);
        let band_rows = height.div_ceil(workers);
        let band_len = band_rows * width;
        if !self.any_solid {
            for (v, &d) in self.velocity[1].iter_mut().zip(&self.density) {
                *v -= self.lift * d;
            }
        } else {
            for ((v, &d), &solid) in self.velocity[1].iter_mut().zip(&self.density).zip(&self.solid) {
                if !solid {
                    *v -= self.lift * d;
                }
            }
        }
        std::mem::swap(&mut self.velocity, &mut self.old);
        {
            let solid = &self.solid;
            let [old_u, old_v] = &self.old;
            let [u, v] = &mut self.velocity;
            if workers <= 1 {
                advect_velocity_band(solid, old_u, old_v, u, v, width, height, 0);
            } else {
                parallel_chunks2(u, v, band_len, |index, dst_u, dst_v| {
                    advect_velocity_band(solid, old_u, old_v, dst_u, dst_v, width, height, index * band_rows);
                });
            }
        }
        self.project(scene);
        std::mem::swap(&mut self.density, &mut self.old[0]);
        {
            let solid = &self.solid;
            let old_density = &self.old[0];
            let [u, v] = &self.velocity;
            let density = &mut self.density;
            let keep = self.keep;
            if workers <= 1 {
                advect_density_band(solid, old_density, u, v, density, width, height, 0, keep);
            } else {
                parallel_chunks(density, band_len, |index, dst| {
                    advect_density_band(solid, old_density, u, v, dst, width, height, index * band_rows, keep);
                });
            }
        }
    }

    fn level(&self, cell: usize) -> f32 {
        self.density[cell]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive_open_sides(solid: &[bool], width: usize, height: usize, at: usize) -> [Option<usize>; 4] {
        let (column, row) = (at % width, at / width);
        [
            (column > 0).then(|| at - 1),
            (column + 1 < width).then(|| at + 1),
            (row > 0).then(|| at - width),
            (row + 1 < height).then(|| at + width),
        ]
        .map(|side| side.filter(|&side| !solid[side]))
    }

    #[test]
    fn fast_pressure_divergence_and_velocity_match_naive_bit_for_bit() {
        let (width, height) = (23usize, 19usize);
        let cells = width * height;
        let u: Vec<f32> = (0..cells).map(|i| ((i * 37 % 101) as f32 - 50.0) * 0.03).collect();
        let v: Vec<f32> = (0..cells).map(|i| ((i * 53 % 97) as f32 - 48.0) * 0.03).collect();

        for any_solid in [false, true] {
            let mut solid = vec![false; cells];
            if any_solid {
                for row in 0..height {
                    for col in 0..width {
                        if (row == 0 && col == 4)
                            || (row == height - 1 && col == 7)
                            || (col == 0 && row == 5)
                            || (col == width - 1 && row == 8)
                            || ((row as isize - 9).pow(2) + (col as isize - 11).pow(2) <= 9)
                        {
                            solid[row * width + col] = true;
                        }
                    }
                }
            }

            let mut div_fast = vec![0.0f32; cells];
            let mut div_ref = vec![0.0f32; cells];
            divergence_band(&u, &v, &mut div_fast, width, height, 0);
            for (at, slot) in div_ref.iter_mut().enumerate() {
                let (column, row) = (at % width, at / width);
                let left = if column > 0 { u[at - 1] } else { 0.0 };
                let right = if column + 1 < width { u[at + 1] } else { 0.0 };
                let up = if row > 0 { v[at - width] } else { 0.0 };
                let down = if row + 1 < height { v[at + width] } else { 0.0 };
                *slot = 0.5 * (right - left + down - up);
            }
            for i in 0..cells {
                assert_eq!(div_fast[i].to_bits(), div_ref[i].to_bits(), "div cell {i} any_solid={any_solid}");
            }

            let mut p_fast = vec![0.0f32; cells];
            let mut p_ref = vec![0.0f32; cells];
            solve_pressure(&solid, any_solid, &div_fast, &mut p_fast, width, height, 12);
            for _ in 0..12 {
                for at in 0..cells {
                    if solid[at] {
                        continue;
                    }
                    let (mut sum, mut count) = (0.0, 0.0);
                    for side in naive_open_sides(&solid, width, height, at).into_iter().flatten() {
                        sum += p_ref[side];
                        count += 1.0;
                    }
                    if count > 0.0 {
                        p_ref[at] = (sum - div_ref[at]) / count;
                    }
                }
            }
            for i in 0..cells {
                assert_eq!(p_fast[i].to_bits(), p_ref[i].to_bits(), "pressure cell {i} any_solid={any_solid}");
            }

            let (mut u_fast, mut v_fast) = (u.clone(), v.clone());
            let (mut u_ref, mut v_ref) = (u.clone(), v.clone());
            velocity_update_band(&solid, any_solid, &p_fast, &mut u_fast, &mut v_fast, width, height, 0);
            for at in 0..cells {
                if solid[at] {
                    continue;
                }
                let [left, right, up, down] =
                    naive_open_sides(&solid, width, height, at).map(|side| p_ref[side.unwrap_or(at)]);
                u_ref[at] -= 0.5 * (right - left);
                v_ref[at] -= 0.5 * (down - up);
            }
            for i in 0..cells {
                assert_eq!(u_fast[i].to_bits(), u_ref[i].to_bits(), "u cell {i} any_solid={any_solid}");
                assert_eq!(v_fast[i].to_bits(), v_ref[i].to_bits(), "v cell {i} any_solid={any_solid}");
            }
        }
    }
}
