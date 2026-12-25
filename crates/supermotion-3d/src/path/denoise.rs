use glam::Vec3;

use super::{Point, luminance};
use crate::parallel;

const PASSES: usize = 5;
const KERNEL: [f32; 3] = [3.0 / 8.0, 1.0 / 4.0, 1.0 / 16.0];

#[derive(Clone, Copy, Default)]
pub(super) struct Guide {
    normal: Vec3,
    albedo: Vec3,
    depth: f32,
    hits: u32,
    light: f32,
    light_squared: f32,
}

impl Guide {
    pub(super) fn surface(&mut self, point: &Point, depth: f32) {
        let unlit = point.diffuse == Vec3::ZERO && point.f0 == Vec3::ZERO;
        self.normal += point.normal;
        self.albedo += if unlit { point.tint } else { point.diffuse + point.f0 };
        self.depth += depth;
        self.hits += 1;
    }

    pub(super) fn observe(&mut self, light: Vec3) {
        let value = luminance(light);
        self.light += value;
        self.light_squared += value * value;
    }
}

#[derive(Clone, Copy)]
pub(super) struct Pixel {
    pub(super) color: [f32; 4],
    pub(super) guide: Guide,
}

#[derive(Clone, Copy)]
struct Surface {
    normal: Vec3,
    depth: f32,
    slope: f32,
}

#[derive(Clone, Copy)]
struct Value {
    light: Vec3,
    variance: f32,
}

pub(super) fn filter(pixels: &[Pixel], size: (u32, u32), samples: u32, threads: usize) -> Vec<[f32; 4]> {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let inside = |x: isize, y: isize| {
        (x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height).then(|| y as usize * width + x as usize)
    };
    let albedo: Vec<Vec3> = pixels
        .iter()
        .map(|pixel| (pixel.guide.albedo / pixel.guide.hits.max(1) as f32).max(Vec3::splat(0.02)))
        .collect();
    let mut surfaces: Vec<Option<Surface>> = pixels
        .iter()
        .map(|pixel| {
            (pixel.guide.hits > 0).then(|| Surface {
                normal: pixel.guide.normal.normalize_or(Vec3::Z),
                depth: pixel.guide.depth / pixel.guide.hits as f32,
                slope: 0.0,
            })
        })
        .collect();
    let depths: Vec<Option<f32>> = surfaces.iter().map(|surface| surface.map(|surface| surface.depth)).collect();
    for (index, surface) in surfaces.iter_mut().enumerate() {
        let Some(surface) = surface else { continue };
        let (x, y) = ((index % width) as isize, (index / width) as isize);
        let step = |dx: isize, dy: isize| {
            inside(x + dx, y + dy).and_then(|near| depths[near]).map(|depth| (depth - surface.depth).abs())
        };
        let smallest = |a: Option<f32>, b: Option<f32>| match (a, b) {
            (Some(a), Some(b)) => a.min(b),
            (a, b) => a.or(b).unwrap_or(0.0),
        };
        surface.slope = smallest(step(-1, 0), step(1, 0)).max(smallest(step(0, -1), step(0, 1)));
    }
    let mut values: Vec<Value> = pixels
        .iter()
        .zip(&albedo)
        .map(|(pixel, &albedo)| {
            let count = samples as f32;
            let mean = pixel.guide.light / count;
            let spread = (pixel.guide.light_squared / count - mean * mean).max(0.0);
            let shade = luminance(albedo);
            Value {
                light: Vec3::new(pixel.color[0], pixel.color[1], pixel.color[2]) / albedo,
                variance: spread / (count - 1.0).max(1.0) / (shade * shade),
            }
        })
        .collect();
    for pass in 0..PASSES {
        let reach = 1isize << pass;
        let rows = parallel::map(height, threads, |y| {
            (0..width)
                .map(|x| {
                    let index = y * width + x;
                    let (center, x, y) = (values[index], x as isize, y as isize);
                    let Some(surface) = surfaces[index] else { return center };
                    let (mut noise, mut around) = (0.0, 0.0);
                    for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                        if let Some(near) = inside(x + dx, y + dy) {
                            let weight = (2 - isize::abs(dx)) as f32 * (2 - isize::abs(dy)) as f32;
                            noise += values[near].variance * weight;
                            around += weight;
                        }
                    }
                    let tolerance = 4.0 * (noise / around).sqrt() + 1e-4;
                    let (mut light, mut variance, mut total) = (Vec3::ZERO, 0.0, 0.0);
                    for (dx, dy) in (-2..=2).flat_map(|dy| (-2..=2).map(move |dx| (dx, dy))) {
                        let Some(near) = inside(x + dx * reach, y + dy * reach) else { continue };
                        let Some(other) = surfaces[near] else { continue };
                        let distance = ((dx * dx + dy * dy) as f32).sqrt() * reach as f32;
                        let step = (other.depth - surface.depth).abs()
                            / (surface.slope * distance + 0.005 * surface.depth + 1e-6);
                        let shade = (luminance(values[near].light) - luminance(center.light)).abs() / tolerance;
                        let weight = KERNEL[dx.unsigned_abs()]
                            * KERNEL[dy.unsigned_abs()]
                            * surface.normal.dot(other.normal).max(0.0).powi(64)
                            * (-step - shade).exp();
                        light += values[near].light * weight;
                        variance += values[near].variance * weight * weight;
                        total += weight;
                    }
                    if total > 0.0 {
                        Value { light: light / total, variance: variance / (total * total) }
                    } else {
                        center
                    }
                })
                .collect::<Vec<_>>()
        });
        values = rows.concat();
    }
    pixels
        .iter()
        .zip(values)
        .zip(albedo)
        .map(|((pixel, value), albedo)| {
            if pixel.guide.hits == 0 {
                return pixel.color;
            }
            let light = value.light * albedo;
            [light.x, light.y, light.z, pixel.color[3]]
        })
        .collect()
}
