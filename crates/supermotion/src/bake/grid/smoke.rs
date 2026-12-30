use serde_json::{Map, Value};

use super::{Rule, Scene, number, over_disc, whole};
use crate::Error;

pub(super) const FIELDS: &[&str] = &["buoyancy", "dissipation", "iterations"];

const LIFT: f32 = 0.1;
const PARALLEL_CELLS: usize = 131_072;
const MAX_WORKERS: usize = 8;

fn worker_count(width: usize, height: usize) -> usize {
    if width * height < PARALLEL_CELLS {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, |count| count.get()).min(MAX_WORKERS).min(height)
}

fn carried_at(width: usize, height: usize, field: &[f32], at: usize, u: &[f32], v: &[f32]) -> f32 {
    let x = ((at % width) as f32 - u[at]).clamp(0.0, (width - 1) as f32);
    let y = ((at / width) as f32 - v[at]).clamp(0.0, (height - 1) as f32);
    let (column, row) = (x as usize, y as usize);
    let (next, below) = ((column + 1).min(width - 1), (row + 1).min(height - 1));
    let (across, down) = (x - column as f32, y - row as f32);
    let mix = |row: usize| {
        let (left, right) = (field[row * width + column], field[row * width + next]);
        left + (right - left) * across
    };
    mix(row) + (mix(below) - mix(row)) * down
}

fn open_sides(solid: &[bool], width: usize, height: usize, at: usize) -> [Option<usize>; 4] {
    let (column, row) = (at % width, at / width);
    [
        (column > 0).then(|| at - 1),
        (column + 1 < width).then(|| at + 1),
        (row > 0).then(|| at - width),
        (row + 1 < height).then(|| at + width),
    ]
    .map(|side| side.filter(|&side| !solid[side]))
}

fn divergence_band(u: &[f32], v: &[f32], out: &mut [f32], width: usize, height: usize, start_at: usize) {
    for (offset, slot) in out.iter_mut().enumerate() {
        let at = start_at + offset;
        let (column, row) = (at % width, at / width);
        let left = if column > 0 { u[at - 1] } else { 0.0 };
        let right = if column + 1 < width { u[at + 1] } else { 0.0 };
        let up = if row > 0 { v[at - width] } else { 0.0 };
        let down = if row + 1 < height { v[at + width] } else { 0.0 };
        *slot = 0.5 * (right - left + down - up);
    }
}

fn velocity_update_band(
    solid: &[bool],
    pressure: &[f32],
    u: &mut [f32],
    v: &mut [f32],
    width: usize,
    height: usize,
    start_at: usize,
) {
    for offset in 0..u.len() {
        let at = start_at + offset;
        if solid[at] {
            continue;
        }
        let [left, right, up, down] = open_sides(solid, width, height, at).map(|side| pressure[side.unwrap_or(at)]);
        u[offset] -= 0.5 * (right - left);
        v[offset] -= 0.5 * (down - up);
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
    start_at: usize,
) {
    for offset in 0..out_u.len() {
        let at = start_at + offset;
        if !solid[at] {
            out_u[offset] = carried_at(width, height, old_u, at, old_u, old_v);
            out_v[offset] = carried_at(width, height, old_v, at, old_u, old_v);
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
    start_at: usize,
    keep: f32,
) {
    for (offset, slot) in out.iter_mut().enumerate() {
        let at = start_at + offset;
        if !solid[at] {
            *slot = carried_at(width, height, old_density, at, u, v) * keep;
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
        })
    }

    fn obstacles(&mut self, scene: &Scene, [from, to]: [f64; 2]) {
        self.solid.fill(false);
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
        let cells = width * height;
        let workers = worker_count(width, height);
        let band_len = height.div_ceil(workers) * width;
        {
            let [u, v] = &self.velocity;
            let divergence = &mut self.divergence;
            if workers <= 1 {
                divergence_band(u, v, divergence, width, height, 0);
            } else {
                std::thread::scope(|scope| {
                    for (index, out) in divergence.chunks_mut(band_len).enumerate() {
                        let start_at = index * band_len;
                        scope.spawn(move || divergence_band(u, v, out, width, height, start_at));
                    }
                });
            }
        }
        // why: in-place Gauss-Seidel stays serial so .smbake outputs remain bit-identical across worker counts.
        for _ in 0..self.iterations {
            for at in 0..cells {
                if self.solid[at] {
                    continue;
                }
                let (mut sum, mut count) = (0.0, 0.0);
                for side in open_sides(&self.solid, width, height, at).into_iter().flatten() {
                    sum += self.pressure[side];
                    count += 1.0;
                }
                if count > 0.0 {
                    self.pressure[at] = (sum - self.divergence[at]) / count;
                }
            }
        }
        let solid = &self.solid;
        let pressure = &self.pressure;
        let [u, v] = &mut self.velocity;
        if workers <= 1 {
            velocity_update_band(solid, pressure, u, v, width, height, 0);
        } else {
            std::thread::scope(|scope| {
                for (index, (dst_u, dst_v)) in u.chunks_mut(band_len).zip(v.chunks_mut(band_len)).enumerate() {
                    let start_at = index * band_len;
                    scope.spawn(move || velocity_update_band(solid, pressure, dst_u, dst_v, width, height, start_at));
                }
            });
        }
    }
}

impl Rule for Smoke {
    fn step(&mut self, scene: &Scene, frames: [f64; 2]) {
        self.obstacles(scene, frames);
        let (width, height) = (scene.width, scene.height);
        let cells = width * height;
        let workers = worker_count(width, height);
        let band_len = height.div_ceil(workers) * width;
        for at in 0..cells {
            if !self.solid[at] {
                self.velocity[1][at] -= self.lift * self.density[at];
            }
        }
        let mut old = std::mem::take(&mut self.old);
        for (old, now) in old.iter_mut().zip(&self.velocity) {
            old.copy_from_slice(now);
        }
        {
            let solid = &self.solid;
            let [old_u, old_v] = &old;
            let [u, v] = &mut self.velocity;
            if workers <= 1 {
                advect_velocity_band(solid, old_u, old_v, u, v, width, height, 0);
            } else {
                std::thread::scope(|scope| {
                    for (index, (dst_u, dst_v)) in u.chunks_mut(band_len).zip(v.chunks_mut(band_len)).enumerate() {
                        let start_at = index * band_len;
                        scope.spawn(move || {
                            advect_velocity_band(solid, old_u, old_v, dst_u, dst_v, width, height, start_at)
                        });
                    }
                });
            }
        }
        self.project(scene);
        old[0].copy_from_slice(&self.density);
        {
            let solid = &self.solid;
            let old_density = &old[0];
            let [u, v] = &self.velocity;
            let density = &mut self.density;
            let keep = self.keep;
            if workers <= 1 {
                advect_density_band(solid, old_density, u, v, density, width, height, 0, keep);
            } else {
                std::thread::scope(|scope| {
                    for (index, dst) in density.chunks_mut(band_len).enumerate() {
                        let start_at = index * band_len;
                        scope.spawn(move || {
                            advect_density_band(solid, old_density, u, v, dst, width, height, start_at, keep)
                        });
                    }
                });
            }
        }
        self.old = old;
    }

    fn level(&self, cell: usize) -> f32 {
        self.density[cell]
    }
}
