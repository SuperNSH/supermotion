use glam::Vec2;

use crate::error::Result;
use crate::noise::mulberry32;
use crate::scene::Texture;

const SIDE: u32 = 256;
const CELLS: i32 = 6;
const DRIFT: f32 = 0.35;
const DARK_WATER: f32 = 0.12;

struct Wobble {
    speed: Vec2,
    phase: Vec2,
}

pub(crate) fn texture(time: f32) -> Result<Texture> {
    let mut random = mulberry32(1);
    let mut next = move || random() as f32;
    let points: Vec<Vec2> = (0..CELLS * CELLS)
        .map(|index| {
            let wobble = Wobble {
                speed: Vec2::new(1.0 + next(), 1.0 + next()),
                phase: Vec2::new(next(), next()) * std::f32::consts::TAU,
            };
            let angle = wobble.speed * time + wobble.phase;
            let home = Vec2::new((index % CELLS) as f32, (index / CELLS) as f32) + 0.5;
            home + Vec2::new(angle.x.sin(), angle.y.sin()) * DRIFT
        })
        .collect();
    let pixels: Vec<u8> = (0..SIDE * SIDE)
        .flat_map(|index| {
            let pixel = Vec2::new((index % SIDE) as f32, (index / SIDE) as f32) + 0.5;
            let level = (brightness(&points, pixel / SIDE as f32 * CELLS as f32) * 255.0).round() as u8;
            [level, level, level, 255]
        })
        .collect();
    Texture::from_linear_rgba8(SIDE, SIDE, &pixels)
}

fn brightness(points: &[Vec2], at: Vec2) -> f32 {
    let cell = at.floor().as_ivec2();
    let (mut nearest, mut second) = (f32::MAX, f32::MAX);
    for y in cell.y - 1..=cell.y + 1 {
        for x in cell.x - 1..=cell.x + 1 {
            let wrapped = y.rem_euclid(CELLS) * CELLS + x.rem_euclid(CELLS);
            let shift = Vec2::new((x - x.rem_euclid(CELLS)) as f32, (y - y.rem_euclid(CELLS)) as f32);
            let distance = at.distance(points[wrapped as usize] + shift);
            if distance < nearest {
                (nearest, second) = (distance, nearest);
            } else if distance < second {
                second = distance;
            }
        }
    }
    let ridge = (1.0 - (second - nearest) * 2.0).max(0.0);
    DARK_WATER + (1.0 - DARK_WATER) * ridge * ridge * ridge
}
