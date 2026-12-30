use serde_json::{Map, Value};
use supermotion_3d::noise::{hash_seed, mulberry32};

use super::{Obstacle, Rule, Scene, number, object, over_disc};
use crate::Error;

pub(super) const FIELDS: &[&str] = &["speed", "damping", "drops"];

const DROP_RADIUS: f32 = 2.5;
pub(super) const PUSH: f32 = 0.25;
const PARALLEL_CELLS: usize = 131_072;
const MAX_WORKERS: usize = 8;

fn worker_count(width: usize, height: usize) -> usize {
    if width * height < PARALLEL_CELLS {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, |count| count.get()).min(MAX_WORKERS).min(height)
}

fn spread_band(now: &[f32], last: &mut [f32], width: usize, height: usize, start_row: usize, pull: f32, keep: f32) {
    let rows = last.len() / width;
    for local_row in 0..rows {
        let row = start_row + local_row;
        let (up, down) = (row.saturating_sub(1) * width, (row + 1).min(height - 1) * width);
        let middle = row * width;
        let dst = local_row * width;
        for column in 0..width {
            let at = middle + column;
            let sides = now[up + column]
                + now[down + column]
                + now[middle + column.saturating_sub(1)]
                + now[middle + (column + 1).min(width - 1)];
            let centre = now[at];
            last[dst + column] = (centre + (centre - last[dst + column]) + pull * (sides - 4.0 * centre)) * keep;
        }
    }
}

#[derive(Clone, Copy)]
struct Drops {
    rate: f64,
    strength: f32,
}

pub(super) struct Ripple {
    pub(super) pull: f32,
    pub(super) keep: f32,
    drops: Option<Drops>,
    pub(super) now: Vec<f32>,
    pub(super) last: Vec<f32>,
    random: Box<dyn FnMut() -> f64>,
    steps_per_second: f64,
    step: u64,
    dropped: u64,
}

impl Ripple {
    pub(super) fn new(map: &Map<String, Value>, scene: &Scene, fps: f64) -> Result<Self, Error> {
        let drops = match map.get("drops") {
            None => None,
            Some(value) => {
                let drops = object("drops", value, &["rate", "strength"])?;
                Some(Drops {
                    rate: number("drops.rate", drops.get("rate"), None, [0.0, 1000.0])?,
                    strength: number("drops.strength", drops.get("strength"), None, [-10.0, 10.0])? as f32,
                })
            }
        };
        let speed = number("speed", map.get("speed"), Some(0.5), [0.0, 0.7])? as f32;
        let mut now = vec![0.0; scene.width * scene.height];
        for &circle in &scene.circles {
            raise(scene, &mut now, circle, 1.0);
        }
        for (height, light) in now.iter_mut().zip(&scene.picture) {
            *height += light;
        }
        Ok(Self {
            pull: speed * speed,
            keep: 1.0 - number("damping", map.get("damping"), Some(0.01), [0.0, 1.0])? as f32,
            drops,
            last: now.clone(),
            now,
            random: Box::new(mulberry32(hash_seed(&scene.seed))),
            steps_per_second: fps * f64::from(scene.steps),
            step: 0,
            dropped: 0,
        })
    }

    fn spread(&mut self, scene: &Scene) {
        let (width, height) = (scene.width, scene.height);
        let now = &self.now;
        let last = &mut self.last;
        let workers = worker_count(width, height);
        let (pull, keep) = (self.pull, self.keep);
        if workers <= 1 {
            spread_band(now, last, width, height, 0, pull, keep);
        } else {
            let band_rows = height.div_ceil(workers);
            let band_len = band_rows * width;
            std::thread::scope(|scope| {
                for (index, dst) in last.chunks_mut(band_len).enumerate() {
                    let start_row = index * band_rows;
                    scope.spawn(move || spread_band(now, dst, width, height, start_row, pull, keep));
                }
            });
        }
        std::mem::swap(&mut self.now, &mut self.last);
    }

    pub(super) fn next_drops(&mut self, scene: &Scene) -> Vec<[f32; 4]> {
        self.step += 1;
        let Some(drops) = self.drops else { return Vec::new() };
        let mut out = Vec::new();
        while (self.dropped as f64) * self.steps_per_second < self.step as f64 * drops.rate {
            let x = ((self.random)() * scene.width as f64) as f32;
            let y = ((self.random)() * scene.height as f64) as f32;
            out.push([x, y, DROP_RADIUS, drops.strength]);
            self.dropped += 1;
        }
        out
    }
}

fn raise(scene: &Scene, heights: &mut [f32], [x, y, radius]: [f32; 3], by: f32) {
    over_disc(scene, [x, y], radius, |cell, dx, dy| {
        heights[cell] += by * (1.0 - (dx * dx + dy * dy) / (radius * radius)).max(0.0);
    });
}

fn displace(scene: &Scene, heights: &mut [f32], obstacle: &Obstacle, from: [f32; 2], to: [f32; 2]) {
    if from == to {
        return;
    }
    let reach = obstacle.radius + 0.5;
    for (at, sign) in [(to, -PUSH), (from, PUSH)] {
        over_disc(scene, at, reach, |cell, dx, dy| {
            heights[cell] += sign * (reach - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
        });
    }
}

impl Rule for Ripple {
    fn step(&mut self, scene: &Scene, [from, to]: [f64; 2]) {
        self.spread(scene);
        for obstacle in &scene.obstacles {
            displace(scene, &mut self.now, obstacle, obstacle.at(from), obstacle.at(to));
        }
        for drop in self.next_drops(scene) {
            raise(scene, &mut self.now, [drop[0], drop[1], drop[2]], drop[3]);
        }
    }

    fn level(&self, cell: usize) -> f32 {
        0.5 + self.now[cell] * 0.5
    }
}
