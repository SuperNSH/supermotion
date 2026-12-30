use serde_json::{Map, Value};

use super::{Rule, Scene, number, over_disc};
use crate::Error;

pub(super) const FIELDS: &[&str] = &["feed", "kill"];

pub(super) const SEEDED: f32 = 0.5;
pub(super) const SHOWN: f32 = 2.5;
const PARALLEL_CELLS: usize = 131_072;
const MAX_WORKERS: usize = 8;

fn worker_count(width: usize, height: usize) -> usize {
    if width * height < PARALLEL_CELLS {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, |count| count.get()).min(MAX_WORKERS).min(height)
}

fn step_band(
    u: &[f32],
    v: &[f32],
    next_u: &mut [f32],
    next_v: &mut [f32],
    width: usize,
    height: usize,
    start_row: usize,
    feed: f32,
    kill: f32,
) {
    let rows = next_u.len() / width;
    for local_row in 0..rows {
        let row = start_row + local_row;
        let (up, down) = (row.saturating_sub(1) * width, (row + 1).min(height - 1) * width);
        let middle = row * width;
        let dst = local_row * width;
        for column in 0..width {
            let (left, right) = (column.saturating_sub(1), (column + 1).min(width - 1));
            let at = middle + column;
            let spread = |field: &[f32]| {
                let sides = field[up + column] + field[down + column] + field[middle + left] + field[middle + right];
                let corners = field[up + left] + field[up + right] + field[down + left] + field[down + right];
                0.2 * sides + 0.05 * corners - field[at]
            };
            let react = u[at] * v[at] * v[at];
            next_u[dst + column] = (u[at] + spread(u) - react + feed * (1.0 - u[at])).clamp(0.0, 1.0);
            next_v[dst + column] = (v[at] + 0.5 * spread(v) + react - (feed + kill) * v[at]).clamp(0.0, 1.0);
        }
    }
}

pub(super) struct Reaction {
    pub(super) feed: f32,
    pub(super) kill: f32,
    pub(super) now: [Vec<f32>; 2],
    next: [Vec<f32>; 2],
}

impl Reaction {
    pub(super) fn new(map: &Map<String, Value>, scene: &Scene) -> Result<Self, Error> {
        let feed = number("feed", map.get("feed"), Some(0.0545), [0.0, 0.1])? as f32;
        let kill = number("kill", map.get("kill"), Some(0.062), [0.0, 0.1])? as f32;
        let marks = scene.marks();
        let now = [
            marks.iter().map(|mark| 1.0 - SEEDED * mark).collect::<Vec<f32>>(),
            marks.iter().map(|mark| SEEDED * mark).collect(),
        ];
        Ok(Self { feed, kill, next: now.clone(), now })
    }
}

impl Rule for Reaction {
    fn step(&mut self, scene: &Scene, [_, to]: [f64; 2]) {
        let (width, height) = (scene.width, scene.height);
        let [u, v] = &self.now;
        let [next_u, next_v] = &mut self.next;
        let workers = worker_count(width, height);
        let (feed, kill) = (self.feed, self.kill);
        if workers <= 1 {
            step_band(u, v, next_u, next_v, width, height, 0, feed, kill);
        } else {
            let band_rows = height.div_ceil(workers);
            let band_len = band_rows * width;
            std::thread::scope(|scope| {
                for (index, (dst_u, dst_v)) in next_u.chunks_mut(band_len).zip(next_v.chunks_mut(band_len)).enumerate()
                {
                    let start_row = index * band_rows;
                    scope.spawn(move || step_band(u, v, dst_u, dst_v, width, height, start_row, feed, kill));
                }
            });
        }
        std::mem::swap(&mut self.now, &mut self.next);
        for obstacle in &scene.obstacles {
            let radius = obstacle.radius;
            over_disc(scene, obstacle.at(to), radius, |cell, dx, dy| {
                if dx * dx + dy * dy < radius * radius {
                    self.now[1][cell] = self.now[1][cell].max(SEEDED);
                }
            });
        }
    }

    fn level(&self, cell: usize) -> f32 {
        self.now[1][cell] * SHOWN
    }
}
