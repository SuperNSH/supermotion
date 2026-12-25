use glam::Vec3;

use super::{Point, luminance};
use crate::parallel;

const PASSES: usize = 5;
pub(super) const REACH: u32 = 2 * ((1 << PASSES) - 1) + 2;
const KERNEL: [f32; 3] = [3.0 / 8.0, 1.0 / 4.0, 1.0 / 16.0];

#[derive(Clone, Copy, Default)]
pub(super) struct Seen {
    normal: Vec3,
    albedo: Vec3,
    depth: f32,
    count: u32,
}

impl Seen {
    pub(super) fn new(point: &Point, depth: f32) -> Self {
        let unlit = point.diffuse == Vec3::ZERO && point.f0 == Vec3::ZERO;
        let albedo = if unlit { point.tint } else { point.diffuse + point.f0 };
        Self { normal: point.normal, albedo, depth, count: 1 }
    }

    fn add(&mut self, other: Self) {
        self.normal += other.normal;
        self.albedo += other.albedo;
        self.depth += other.depth;
        self.count += other.count;
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Guide {
    solid: Seen,
    veil: Seen,
    uncovered: f32,
    covered: f32,
    light: f32,
    light_squared: f32,
}

impl Guide {
    pub(super) fn solid(&mut self, seen: Seen) {
        self.solid.add(seen);
    }

    pub(super) fn veil(&mut self, seen: Seen, behind: Option<(Vec3, f32)>, frosted: bool) {
        let albedo = behind.filter(|_| !frosted).map_or(seen.albedo, |(color, _)| color);
        self.veil.add(Seen { albedo, ..seen });
        self.uncovered += 1.0 - behind.map_or(0.0, |(_, coverage)| coverage);
    }

    pub(super) fn observe(&mut self, light: Vec3, coverage: f32) {
        if coverage > 0.0 {
            let value = luminance(light);
            self.covered += coverage;
            self.light += value;
            self.light_squared += value * value / coverage;
        }
    }

    fn light_variance(&self) -> f32 {
        if self.covered <= 0.0 {
            return 0.0;
        }
        let mean = self.light / self.covered;
        if self.covered < 2.0 {
            return mean * mean;
        }
        (self.light_squared / self.covered - mean * mean).max(0.0) / (self.covered - 1.0)
    }

    fn alpha_variance(&self, samples: f32) -> f32 {
        let share = self.uncovered / samples;
        (share * (1.0 - share)).max(0.0) / (samples - 1.0).max(1.0)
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
    light_variance: f32,
    alpha: f32,
    alpha_variance: f32,
}

pub(super) fn filter(pixels: &[Pixel], size: (u32, u32), samples: u32, threads: usize) -> Vec<[f32; 4]> {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let inside = |x: isize, y: isize| {
        (x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height).then(|| y as usize * width + x as usize)
    };
    let veiled = |index: usize| {
        let (x, y) = ((index % width) as isize, (index / width) as isize);
        let near = (-1..=1).flat_map(|dy| (-1..=1).filter_map(move |dx| inside(x + dx, y + dy)));
        near.map(|near| i64::from(pixels[near].guide.veil.count) - i64::from(pixels[near].guide.solid.count))
            .sum::<i64>()
            > 0
    };
    let seen: Vec<Seen> = (pixels.iter().enumerate())
        .map(|(index, Pixel { guide, .. })| match (guide.veil.count, guide.solid.count) {
            (0, _) => guide.solid,
            (_, 0) => guide.veil,
            _ if veiled(index) => guide.veil,
            _ => guide.solid,
        })
        .collect();
    let albedo: Vec<Vec3> =
        seen.iter().map(|seen| (seen.albedo / seen.count.max(1) as f32).max(Vec3::splat(0.02))).collect();
    let mut surfaces: Vec<Option<Surface>> = seen
        .iter()
        .map(|seen| {
            (seen.count > 0).then(|| Surface {
                normal: seen.normal.normalize_or(Vec3::Z),
                depth: seen.depth / seen.count as f32,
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
            let [red, green, blue, alpha] = pixel.color;
            let shade = luminance(albedo);
            Value {
                light: if alpha > 0.0 { Vec3::new(red, green, blue) / (albedo * alpha) } else { Vec3::ZERO },
                light_variance: pixel.guide.light_variance() / (shade * shade),
                alpha,
                alpha_variance: pixel.guide.alpha_variance(samples as f32),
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
                    let (mut light_noise, mut alpha_noise, mut around) = (0.0, 0.0, 0.0);
                    for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                        if let Some(near) = inside(x + dx, y + dy) {
                            let weight = (2 - isize::abs(dx)) as f32 * (2 - isize::abs(dy)) as f32;
                            light_noise += values[near].light_variance * weight;
                            alpha_noise += values[near].alpha_variance * weight;
                            around += weight;
                        }
                    }
                    let tolerance = |noise: f32| 4.0 * (noise / around).sqrt() + 1e-4;
                    let (light_tolerance, alpha_tolerance) = (tolerance(light_noise), tolerance(alpha_noise));
                    let (mut light, mut light_variance, mut light_total) = (Vec3::ZERO, 0.0, 0.0);
                    let (mut alpha, mut alpha_variance, mut alpha_total) = (0.0, 0.0, 0.0);
                    for (dx, dy) in (-2..=2).flat_map(|dy| (-2..=2).map(move |dx| (dx, dy))) {
                        let Some(near) = inside(x + dx * reach, y + dy * reach) else { continue };
                        let Some(other) = surfaces[near] else { continue };
                        let distance = ((dx * dx + dy * dy) as f32).sqrt() * reach as f32;
                        let step = (other.depth - surface.depth).abs()
                            / (surface.slope * distance + 0.005 * surface.depth + 1e-6);
                        let value = values[near];
                        let shade = if center.alpha > 0.0 {
                            (luminance(value.light) - luminance(center.light)).abs() / light_tolerance
                        } else {
                            0.0
                        };
                        let fade = (value.alpha - center.alpha).abs() / alpha_tolerance;
                        let nearness = KERNEL[dx.unsigned_abs()]
                            * KERNEL[dy.unsigned_abs()]
                            * surface.normal.dot(other.normal).max(0.0).powi(64);
                        let light_weight = nearness * (-step - shade).exp() * value.alpha;
                        light += value.light * light_weight;
                        light_variance += value.light_variance * light_weight * light_weight;
                        light_total += light_weight;
                        let alpha_weight = nearness * (-step - fade).exp();
                        alpha += value.alpha * alpha_weight;
                        alpha_variance += value.alpha_variance * alpha_weight * alpha_weight;
                        alpha_total += alpha_weight;
                    }
                    let mut value = center;
                    if light_total > 0.0 {
                        value.light = light / light_total;
                        value.light_variance = light_variance / (light_total * light_total);
                    }
                    if alpha_total > 0.0 {
                        value.alpha = alpha / alpha_total;
                        value.alpha_variance = alpha_variance / (alpha_total * alpha_total);
                    }
                    value
                })
                .collect::<Vec<_>>()
        });
        values = rows.concat();
    }
    pixels
        .iter()
        .zip(values)
        .zip(surfaces.iter().zip(albedo))
        .map(|((pixel, value), (surface, albedo))| {
            if surface.is_none() {
                return pixel.color;
            }
            let light = value.light * albedo * value.alpha;
            [light.x, light.y, light.z, value.alpha]
        })
        .collect()
}
