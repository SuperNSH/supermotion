use serde_json::{Map, Value};

use super::{Rule, Scene, number, over_disc};
use crate::Error;

pub(super) const FIELDS: &[&str] = &["feed", "kill"];

const SEEDED: f32 = 0.5;
const SHOWN: f32 = 2.5;

pub(super) struct Reaction {
    feed: f32,
    kill: f32,
    now: [Vec<f32>; 2],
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
        for row in 0..height {
            let (up, down) = (row.saturating_sub(1) * width, (row + 1).min(height - 1) * width);
            let middle = row * width;
            for column in 0..width {
                let (left, right) = (column.saturating_sub(1), (column + 1).min(width - 1));
                let at = middle + column;
                let spread = |field: &[f32]| {
                    let sides =
                        field[up + column] + field[down + column] + field[middle + left] + field[middle + right];
                    let corners = field[up + left] + field[up + right] + field[down + left] + field[down + right];
                    0.2 * sides + 0.05 * corners - field[at]
                };
                let react = u[at] * v[at] * v[at];
                next_u[at] = (u[at] + spread(u) - react + self.feed * (1.0 - u[at])).clamp(0.0, 1.0);
                next_v[at] = (v[at] + 0.5 * spread(v) + react - (self.feed + self.kill) * v[at]).clamp(0.0, 1.0);
            }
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
