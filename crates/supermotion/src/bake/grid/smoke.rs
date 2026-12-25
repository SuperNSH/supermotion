use serde_json::{Map, Value};

use super::{Rule, Scene, number, over_disc, whole};
use crate::Error;

pub(super) const FIELDS: &[&str] = &["buoyancy", "dissipation", "iterations"];

const LIFT: f32 = 0.1;

pub(super) struct Smoke {
    lift: f32,
    keep: f32,
    iterations: u32,
    density: Vec<f32>,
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

    fn open(&self, scene: &Scene, at: usize) -> [Option<usize>; 4] {
        let (column, row) = (at % scene.width, at / scene.width);
        [
            (column > 0).then(|| at - 1),
            (column + 1 < scene.width).then(|| at + 1),
            (row > 0).then(|| at - scene.width),
            (row + 1 < scene.height).then(|| at + scene.width),
        ]
        .map(|side| side.filter(|&side| !self.solid[side]))
    }

    fn project(&mut self, scene: &Scene) {
        let cells = scene.width * scene.height;
        for at in 0..cells {
            let (column, row) = (at % scene.width, at / scene.width);
            let [u, v] = &self.velocity;
            let left = if column > 0 { u[at - 1] } else { 0.0 };
            let right = if column + 1 < scene.width { u[at + 1] } else { 0.0 };
            let up = if row > 0 { v[at - scene.width] } else { 0.0 };
            let down = if row + 1 < scene.height { v[at + scene.width] } else { 0.0 };
            self.divergence[at] = 0.5 * (right - left + down - up);
        }
        for _ in 0..self.iterations {
            for at in 0..cells {
                if self.solid[at] {
                    continue;
                }
                let (mut sum, mut count) = (0.0, 0.0);
                for side in self.open(scene, at).into_iter().flatten() {
                    sum += self.pressure[side];
                    count += 1.0;
                }
                if count > 0.0 {
                    self.pressure[at] = (sum - self.divergence[at]) / count;
                }
            }
        }
        for at in 0..cells {
            if self.solid[at] {
                continue;
            }
            let [left, right, up, down] = self.open(scene, at).map(|side| self.pressure[side.unwrap_or(at)]);
            self.velocity[0][at] -= 0.5 * (right - left);
            self.velocity[1][at] -= 0.5 * (down - up);
        }
    }

    fn carried(&self, scene: &Scene, field: &[f32], at: usize, velocity: &[Vec<f32>; 2]) -> f32 {
        let (width, height) = (scene.width, scene.height);
        let x = ((at % width) as f32 - velocity[0][at]).clamp(0.0, (width - 1) as f32);
        let y = ((at / width) as f32 - velocity[1][at]).clamp(0.0, (height - 1) as f32);
        let (column, row) = (x as usize, y as usize);
        let (next, below) = ((column + 1).min(width - 1), (row + 1).min(height - 1));
        let (across, down) = (x - column as f32, y - row as f32);
        let mix = |row: usize| {
            let (left, right) = (field[row * width + column], field[row * width + next]);
            left + (right - left) * across
        };
        mix(row) + (mix(below) - mix(row)) * down
    }
}

impl Rule for Smoke {
    fn step(&mut self, scene: &Scene, frames: [f64; 2]) {
        self.obstacles(scene, frames);
        let cells = scene.width * scene.height;
        for at in 0..cells {
            if !self.solid[at] {
                self.velocity[1][at] -= self.lift * self.density[at];
            }
        }
        let mut old = std::mem::take(&mut self.old);
        for (old, now) in old.iter_mut().zip(&self.velocity) {
            old.copy_from_slice(now);
        }
        for at in 0..cells {
            if !self.solid[at] {
                for axis in 0..2 {
                    self.velocity[axis][at] = self.carried(scene, &old[axis], at, &old);
                }
            }
        }
        self.project(scene);
        old[0].copy_from_slice(&self.density);
        for at in 0..cells {
            if !self.solid[at] {
                self.density[at] = self.carried(scene, &old[0], at, &self.velocity) * self.keep;
            }
        }
        self.old = old;
    }

    fn level(&self, cell: usize) -> f32 {
        self.density[cell]
    }
}
