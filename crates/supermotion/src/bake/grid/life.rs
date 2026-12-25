use serde_json::{Map, Value};

use super::{Rule, Scene, list, over_disc, refused, whole};
use crate::Error;

pub(super) const FIELDS: &[&str] = &["birth", "survive", "wrap"];

pub(super) struct Life {
    birth: [bool; 9],
    survive: [bool; 9],
    wrap: bool,
    now: Vec<u8>,
    next: Vec<u8>,
}

fn counts(at: &str, value: Option<&Value>, unset: &[usize]) -> Result<[bool; 9], Error> {
    let mut counts = [false; 9];
    if value.is_none() {
        for &count in unset {
            counts[count] = true;
        }
    }
    for (index, value) in list(at, value, 9)?.iter().enumerate() {
        counts[whole(&format!("{at}[{index}]"), Some(value), None, [0, 8])? as usize] = true;
    }
    Ok(counts)
}

impl Life {
    pub(super) fn new(map: &Map<String, Value>, scene: &Scene) -> Result<Self, Error> {
        let wrap = match map.get("wrap") {
            None => true,
            Some(Value::Bool(wrap)) => *wrap,
            Some(other) => return Err(refused(format!("wrap must be true or false, got {other}"))),
        };
        let now: Vec<u8> = scene.marks().iter().map(|&mark| u8::from(mark > 0.5)).collect();
        Ok(Self {
            birth: counts("birth", map.get("birth"), &[3])?,
            survive: counts("survive", map.get("survive"), &[2, 3])?,
            wrap,
            next: now.clone(),
            now,
        })
    }

    fn around(&self, at: usize, side: usize) -> [Option<usize>; 3] {
        let before = at.checked_sub(1).or_else(|| self.wrap.then(|| side - 1));
        let after = Some(at + 1).filter(|&after| after < side).or_else(|| self.wrap.then_some(0));
        [before, Some(at), after]
    }
}

impl Rule for Life {
    fn step(&mut self, scene: &Scene, [_, to]: [f64; 2]) {
        let (width, height) = (scene.width, scene.height);
        for row in 0..height {
            let rows = self.around(row, height);
            for column in 0..width {
                let at = row * width + column;
                let mut around = 0;
                for row in rows.into_iter().flatten() {
                    for column in self.around(column, width).into_iter().flatten() {
                        around += self.now[row * width + column];
                    }
                }
                let alive = self.now[at];
                let rule = if alive == 1 { &self.survive } else { &self.birth };
                self.next[at] = u8::from(rule[usize::from(around - alive)]);
            }
        }
        std::mem::swap(&mut self.now, &mut self.next);
        for obstacle in &scene.obstacles {
            let radius = obstacle.radius;
            over_disc(scene, obstacle.at(to), radius, |cell, dx, dy| {
                if dx * dx + dy * dy < radius * radius {
                    self.now[cell] = 1;
                }
            });
        }
    }

    fn level(&self, cell: usize) -> f32 {
        f32::from(self.now[cell])
    }
}
