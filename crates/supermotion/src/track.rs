use std::path::Path;

use nsh_media::{DecoderKill, Decoders, VideoSource};
use serde_json::{Value, json};

use crate::Error;

const RADIUS: i32 = 7;
const LEVELS: usize = 4;
const SMALLEST_LEVEL: usize = 16;
const STEPS: usize = 30;
const SETTLED: f64 = 0.001;
const FLATTEST: f64 = 4.0;
const WORST_MISMATCH: f64 = 20.0;

struct Grey {
    width: usize,
    height: usize,
    values: Vec<f64>,
}

impl Grey {
    fn from_rgba(width: usize, height: usize, rgba: &[u8]) -> Self {
        let values = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| {
                let [red, green, blue] = [pixel[0], pixel[1], pixel[2]].map(u32::from);
                f64::from((77 * red + 150 * green + 29 * blue) >> 8)
            })
            .collect();
        Self { width, height, values }
    }

    fn halved(&self) -> Self {
        let (width, height) = (self.width / 2, self.height / 2);
        let mut values = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let row = |y: usize| self.values[y * self.width + 2 * x] + self.values[y * self.width + 2 * x + 1];
                values.push((row(2 * y) + row(2 * y + 1)) / 4.0);
            }
        }
        Self { width, height, values }
    }

    fn holds(&self, x: f64, y: f64) -> bool {
        x >= 0.0 && y >= 0.0 && x < self.width as f64 && y < self.height as f64
    }

    fn at(&self, x: f64, y: f64) -> f64 {
        let x = (x - 0.5).clamp(0.0, (self.width - 1) as f64);
        let y = (y - 0.5).clamp(0.0, (self.height - 1) as f64);
        let (left, top) = (x as usize, y as usize);
        let (right, bottom) = ((left + 1).min(self.width - 1), (top + 1).min(self.height - 1));
        let (across, down) = (x - left as f64, y - top as f64);
        let row = |y: usize| {
            self.values[y * self.width + left] * (1.0 - across) + self.values[y * self.width + right] * across
        };
        row(top) * (1.0 - down) + row(bottom) * down
    }
}

fn pyramid(base: Grey) -> Vec<Grey> {
    let mut levels = vec![base];
    while levels.len() < LEVELS {
        let top = &levels[levels.len() - 1];
        if top.width.min(top.height) / 2 < SMALLEST_LEVEL {
            break;
        }
        levels.push(top.halved());
    }
    levels
}

struct Patch {
    gradient: [f64; 3],
    pull: [f64; 2],
    mismatch: f64,
    pixels: usize,
}

impl Patch {
    fn new(previous: &Grey, next: &Grey, at: [f64; 2], moved: [f64; 2]) -> Self {
        let mut patch = Self { gradient: [0.0; 3], pull: [0.0; 2], mismatch: 0.0, pixels: 0 };
        for down in -RADIUS..=RADIUS {
            for across in -RADIUS..=RADIUS {
                let (x, y) = (at[0] + f64::from(across), at[1] + f64::from(down));
                let (new_x, new_y) = (x + moved[0], y + moved[1]);
                if !previous.holds(x, y) || !next.holds(new_x, new_y) {
                    continue;
                }
                let gradient_x = (previous.at(x + 1.0, y) - previous.at(x - 1.0, y)) / 2.0;
                let gradient_y = (previous.at(x, y + 1.0) - previous.at(x, y - 1.0)) / 2.0;
                let difference = previous.at(x, y) - next.at(new_x, new_y);
                patch.gradient[0] += gradient_x * gradient_x;
                patch.gradient[1] += gradient_x * gradient_y;
                patch.gradient[2] += gradient_y * gradient_y;
                patch.pull[0] += difference * gradient_x;
                patch.pull[1] += difference * gradient_y;
                patch.mismatch += difference.abs();
                patch.pixels += 1;
            }
        }
        patch
    }

    fn textured(&self) -> bool {
        let [xx, xy, yy] = self.gradient;
        let smallest = (xx + yy - ((xx - yy) * (xx - yy) + 4.0 * xy * xy).sqrt()) / 2.0;
        self.pixels > 0 && smallest / self.pixels as f64 >= FLATTEST
    }

    fn step(&self) -> [f64; 2] {
        let [xx, xy, yy] = self.gradient;
        let determinant = xx * yy - xy * xy;
        [(yy * self.pull[0] - xy * self.pull[1]) / determinant, (xx * self.pull[1] - xy * self.pull[0]) / determinant]
    }
}

fn follow(previous: &[Grey], next: &[Grey], point: [f64; 2]) -> Option<[f64; 2]> {
    let mut moved = [0.0; 2];
    for level in (0..previous.len()).rev() {
        let scale = f64::from(1_u32 << level);
        let at = point.map(|value| value / scale);
        let mut shift = moved.map(|value| value / scale);
        for _ in 0..STEPS {
            let patch = Patch::new(&previous[level], &next[level], at, shift);
            if !patch.textured() {
                if level == 0 {
                    return None;
                }
                break;
            }
            let step = patch.step();
            shift = [shift[0] + step[0], shift[1] + step[1]];
            if step[0].hypot(step[1]) < SETTLED {
                break;
            }
        }
        moved = shift.map(|value| value * scale);
    }
    let found = [point[0] + moved[0], point[1] + moved[1]];
    if !next[0].holds(found[0], found[1]) {
        return None;
    }
    let patch = Patch::new(&previous[0], &next[0], point, moved);
    (patch.pixels > 0 && patch.mismatch / patch.pixels as f64 <= WORST_MISMATCH).then_some(found)
}

struct Followed {
    start: [f64; 2],
    at: [f64; 2],
    lost_at: Option<usize>,
    path: Vec<[f64; 2]>,
}

pub(crate) fn track(
    input: &Path,
    frames: std::ops::Range<usize>,
    duration: f64,
    points: &[[f64; 2]],
) -> Result<Value, Error> {
    let killer = DecoderKill::default();
    let source = VideoSource::open(input, &killer)?;
    let mut decoders = Decoders::new(killer, 1);
    let mut followed: Vec<Followed> = points
        .iter()
        .map(|&start| Followed { start, at: start, lost_at: None, path: Vec::with_capacity(frames.len()) })
        .collect();
    let mut previous: Option<Vec<Grey>> = None;
    let mut times = Vec::with_capacity(frames.len());
    let (mut width, mut height) = (0, 0);
    for (index, frame) in frames.enumerate() {
        let picture = decoders.frame(&source, frame)?;
        (width, height) = (picture.width(), picture.height());
        let next = pyramid(Grey::from_rgba(width as usize, height as usize, picture.rgba()));
        for point in &mut followed {
            match &previous {
                None => {
                    let [x, y] = point.start;
                    if !next[0].holds(x, y) {
                        return Err(Error::invalid(format!("point {x},{y} is outside the {width}x{height} picture")));
                    }
                }
                Some(previous) if point.lost_at.is_none() => match follow(previous, &next, point.at) {
                    Some(found) => point.at = found,
                    None => point.lost_at = Some(index),
                },
                Some(_) => {}
            }
            point.path.push(point.at.map(|value| (value * 100.0).round() / 100.0));
        }
        times.push((source.info().shown_from(frame) * 1e6).round() / 1e6);
        previous = Some(next);
    }
    let points: Vec<Value> = followed
        .iter()
        .map(|point| json!({ "start": point.start, "lostAt": point.lost_at, "xy": point.path }))
        .collect();
    Ok(json!({
        "kind": "supermotion-track",
        "version": 1,
        "width": width,
        "height": height,
        "duration": duration,
        "times": times,
        "points": points,
    }))
}
