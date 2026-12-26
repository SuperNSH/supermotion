use std::sync::OnceLock;

use glam::Vec3;

use super::{Point, luminance};

const PASSES: usize = 5;
pub(super) const REACH: u32 = 2 * ((1 << PASSES) - 1) + 2;
const KERNEL: [f32; 3] = [3.0 / 8.0, 1.0 / 4.0, 1.0 / 16.0];

fn distances() -> &'static [[f32; 3]; 3] {
    static TABLE: OnceLock<[[f32; 3]; 3]> = OnceLock::new();
    TABLE.get_or_init(|| std::array::from_fn(|dy| std::array::from_fn(|dx| ((dx * dx + dy * dy) as f32).sqrt())))
}

fn pack_normal(normal: Vec3) -> u32 {
    let n = normal.normalize_or(Vec3::Z);
    let inv_l1 = 1.0 / (n.x.abs() + n.y.abs() + n.z.abs());
    let (mut x, mut y) = (n.x * inv_l1, n.y * inv_l1);
    if n.z < 0.0 {
        let (ox, oy) = (x, y);
        x = (1.0 - oy.abs()) * if ox >= 0.0 { 1.0 } else { -1.0 };
        y = (1.0 - ox.abs()) * if oy >= 0.0 { 1.0 } else { -1.0 };
    }
    let qx = (x.clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16;
    let qy = (y.clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16;
    u32::from(qx) | (u32::from(qy) << 16)
}

fn unpack_normal(packed: u32) -> Vec3 {
    let qx = (packed & 0xffff) as u16 as i16;
    let qy = (packed >> 16) as u16 as i16;
    let mut x = f32::from(qx) / 32767.0;
    let mut y = f32::from(qy) / 32767.0;
    let z = 1.0 - x.abs() - y.abs();
    if z < 0.0 {
        let (ox, oy) = (x, y);
        x = (1.0 - oy.abs()) * if ox >= 0.0 { 1.0 } else { -1.0 };
        y = (1.0 - ox.abs()) * if oy >= 0.0 { 1.0 } else { -1.0 };
    }
    Vec3::new(x, y, z).normalize_or(Vec3::Z)
}

#[derive(Clone, Copy, Default)]
pub(super) struct Seen {
    normal: u32,
    albedo: Vec3,
    depth: f32,
    count: u32,
}

impl Seen {
    pub(super) fn new(point: &Point, depth: f32) -> Self {
        let unlit = point.diffuse == Vec3::ZERO && point.f0 == Vec3::ZERO;
        let albedo = if unlit { point.tint } else { point.diffuse + point.f0 };
        Self { normal: pack_normal(point.normal), albedo, depth, count: 1 }
    }

    fn add(&mut self, other: Self) {
        if other.count == 0 {
            return;
        }
        if self.count == 0 {
            *self = other;
            return;
        }
        let sum = unpack_normal(self.normal) * self.count as f32 + unpack_normal(other.normal) * other.count as f32;
        self.normal = pack_normal(sum);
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
    if width == 0 || height == 0 {
        return pixels.iter().map(|pixel| pixel.color).collect();
    }
    let inside = |x: isize, y: isize| {
        (x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height).then(|| y as usize * width + x as usize)
    };
    let veiled = |index: usize| {
        let (x, y) = (index % width, index / width);
        let mut balance = 0i64;
        for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
            let row = ny * width;
            for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                let guide = &pixels[row + nx].guide;
                balance += i64::from(guide.veil.count) - i64::from(guide.solid.count);
            }
        }
        balance > 0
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
    let depth_at = |near: usize| (seen[near].count > 0).then(|| seen[near].depth / seen[near].count as f32);
    let surfaces: Vec<Option<Surface>> = seen
        .iter()
        .enumerate()
        .map(|(index, seen)| {
            if seen.count == 0 {
                return None;
            }
            let depth = seen.depth / seen.count as f32;
            let (x, y) = ((index % width) as isize, (index / width) as isize);
            let step =
                |dx: isize, dy: isize| inside(x + dx, y + dy).and_then(depth_at).map(|other| (other - depth).abs());
            let smallest = |a: Option<f32>, b: Option<f32>| match (a, b) {
                (Some(a), Some(b)) => a.min(b),
                (a, b) => a.or(b).unwrap_or(0.0),
            };
            Some(Surface {
                normal: unpack_normal(seen.normal),
                depth,
                slope: smallest(step(-1, 0), step(1, 0)).max(smallest(step(0, -1), step(0, 1))),
            })
        })
        .collect();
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
    let opaque = pixels.iter().all(|pixel| pixel.color[3] == 1.0);
    let dist = distances();
    let mut next = values.clone();
    let rows_per_band = height.div_ceil(threads.clamp(1, height));
    for pass in 0..PASSES {
        let reach = 1isize << pass;
        let current = values.as_slice();
        let surfaces = surfaces.as_slice();
        std::thread::scope(|scope| {
            for (band, chunk) in next.chunks_mut(rows_per_band * width).enumerate() {
                let y_start = band * rows_per_band;
                scope.spawn(move || {
                    for (local_y, row) in chunk.chunks_exact_mut(width).enumerate() {
                        let y = (y_start + local_y) as isize;
                        let row_base = (y_start + local_y) * width;
                        for (x_usize, slot) in row.iter_mut().enumerate() {
                            let index = row_base + x_usize;
                            let center = current[index];
                            let Some(surface) = surfaces[index] else {
                                *slot = center;
                                continue;
                            };
                            let x = x_usize as isize;
                            let (mut light_noise, mut alpha_noise, mut around) = (0.0, 0.0, 0.0);
                            for dy in -1..=1 {
                                let ny = y + dy;
                                if ny < 0 || ny as usize >= height {
                                    continue;
                                }
                                let wy = (2 - dy.abs()) as f32;
                                let nrow = ny as usize * width;
                                for dx in -1..=1 {
                                    let nx = x + dx;
                                    if nx < 0 || nx as usize >= width {
                                        continue;
                                    }
                                    let weight = (2 - dx.abs()) as f32 * wy;
                                    let sample = current[nrow + nx as usize];
                                    light_noise += sample.light_variance * weight;
                                    if !opaque {
                                        alpha_noise += sample.alpha_variance * weight;
                                    }
                                    around += weight;
                                }
                            }
                            let light_tolerance = 4.0 * (light_noise / around).sqrt() + 1e-4;
                            let center_luma = luminance(center.light);
                            let (mut light, mut light_variance, mut light_total) = (Vec3::ZERO, 0.0, 0.0);
                            if opaque {
                                for dy in -2..=2 {
                                    let ny = y + dy * reach;
                                    if ny < 0 || ny as usize >= height {
                                        continue;
                                    }
                                    let ky = KERNEL[dy.unsigned_abs()];
                                    let nrow = ny as usize * width;
                                    for dx in -2..=2 {
                                        let nx = x + dx * reach;
                                        if nx < 0 || nx as usize >= width {
                                            continue;
                                        }
                                        let near = nrow + nx as usize;
                                        let Some(other) = surfaces[near] else { continue };
                                        let nearness = ky
                                            * KERNEL[dx.unsigned_abs()]
                                            * surface.normal.dot(other.normal).max(0.0).powi(64);
                                        if nearness < 1e-7 {
                                            continue;
                                        }
                                        let distance = dist[dy.unsigned_abs()][dx.unsigned_abs()] * reach as f32;
                                        let step = (other.depth - surface.depth).abs()
                                            / (surface.slope * distance + 0.005 * surface.depth + 1e-6);
                                        let value = current[near];
                                        let shade = (luminance(value.light) - center_luma).abs() / light_tolerance;
                                        let light_weight = nearness * (-step - shade).exp();
                                        light += value.light * light_weight;
                                        light_variance += value.light_variance * light_weight * light_weight;
                                        light_total += light_weight;
                                    }
                                }
                                let mut value = center;
                                if light_total > 0.0 {
                                    value.light = light / light_total;
                                    value.light_variance = light_variance / (light_total * light_total);
                                }
                                *slot = value;
                            } else {
                                let alpha_tolerance = 4.0 * (alpha_noise / around).sqrt() + 1e-4;
                                let (mut alpha, mut alpha_variance, mut alpha_total) = (0.0, 0.0, 0.0);
                                for dy in -2..=2 {
                                    let ny = y + dy * reach;
                                    if ny < 0 || ny as usize >= height {
                                        continue;
                                    }
                                    let ky = KERNEL[dy.unsigned_abs()];
                                    let nrow = ny as usize * width;
                                    for dx in -2..=2 {
                                        let nx = x + dx * reach;
                                        if nx < 0 || nx as usize >= width {
                                            continue;
                                        }
                                        let near = nrow + nx as usize;
                                        let Some(other) = surfaces[near] else { continue };
                                        let nearness = ky
                                            * KERNEL[dx.unsigned_abs()]
                                            * surface.normal.dot(other.normal).max(0.0).powi(64);
                                        if nearness < 1e-7 {
                                            continue;
                                        }
                                        let distance = dist[dy.unsigned_abs()][dx.unsigned_abs()] * reach as f32;
                                        let step = (other.depth - surface.depth).abs()
                                            / (surface.slope * distance + 0.005 * surface.depth + 1e-6);
                                        let value = current[near];
                                        let shade = if center.alpha > 0.0 {
                                            (luminance(value.light) - center_luma).abs() / light_tolerance
                                        } else {
                                            0.0
                                        };
                                        let fade = (value.alpha - center.alpha).abs() / alpha_tolerance;
                                        let light_weight = nearness * (-step - shade).exp() * value.alpha;
                                        light += value.light * light_weight;
                                        light_variance += value.light_variance * light_weight * light_weight;
                                        light_total += light_weight;
                                        let alpha_weight = nearness * (-step - fade).exp();
                                        alpha += value.alpha * alpha_weight;
                                        alpha_variance += value.alpha_variance * alpha_weight * alpha_weight;
                                        alpha_total += alpha_weight;
                                    }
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
                                *slot = value;
                            }
                        }
                    }
                });
            }
        });
        std::mem::swap(&mut values, &mut next);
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
