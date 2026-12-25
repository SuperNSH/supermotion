use serde_json::{Map, Value};
use supermotion_3d::noise::{hash_seed, mulberry32};

use super::{Obstacle, Rule, Scene, number, object, over_disc};
use crate::Error;

pub(super) const FIELDS: &[&str] = &["speed", "damping", "drops"];

const DROP_RADIUS: f32 = 2.5;
const PUSH: f32 = 0.25;

#[derive(Clone, Copy)]
struct Drops {
    rate: f64,
    strength: f32,
}

pub(super) struct Ripple {
    pull: f32,
    keep: f32,
    drops: Option<Drops>,
    now: Vec<f32>,
    last: Vec<f32>,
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
        for row in 0..height {
            let (up, down) = (row.saturating_sub(1) * width, (row + 1).min(height - 1) * width);
            for column in 0..width {
                let at = row * width + column;
                let sides = now[up + column]
                    + now[down + column]
                    + now[row * width + column.saturating_sub(1)]
                    + now[row * width + (column + 1).min(width - 1)];
                let centre = now[at];
                self.last[at] = (centre + (centre - self.last[at]) + self.pull * (sides - 4.0 * centre)) * self.keep;
            }
        }
        std::mem::swap(&mut self.now, &mut self.last);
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
        self.step += 1;
        let Some(drops) = self.drops else { return };
        while (self.dropped as f64) * self.steps_per_second < self.step as f64 * drops.rate {
            let x = ((self.random)() * scene.width as f64) as f32;
            let y = ((self.random)() * scene.height as f64) as f32;
            raise(scene, &mut self.now, [x, y, DROP_RADIUS], drops.strength);
            self.dropped += 1;
        }
    }

    fn level(&self, cell: usize) -> f32 {
        0.5 + self.now[cell] * 0.5
    }
}
