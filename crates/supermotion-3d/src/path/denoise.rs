use std::sync::OnceLock;

use glam::Vec3;

use super::{Point, luminance};

const PASSES: usize = 5;
pub(super) const REACH: u32 = 2 * ((1 << PASSES) - 1) + 2;
const KERNEL: [f32; 3] = [3.0 / 8.0, 1.0 / 4.0, 1.0 / 16.0];
const NORMAL_DOT_MIN: f32 = 0.75;

#[inline(always)]
fn pow64(x: f32) -> f32 {
    let x2 = x * x;
    let x4 = x2 * x2;
    let x8 = x4 * x4;
    let x16 = x8 * x8;
    let x32 = x16 * x16;
    x32 * x32
}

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

#[derive(Clone, Copy, Default)]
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

#[derive(Clone, Copy, Default)]
struct Value {
    light: Vec3,
    luma: f32,
    light_variance: f32,
    alpha: f32,
    alpha_variance: f32,
}

fn fill_bands<T: Send, R: Send>(
    rows: &mut [T],
    width: usize,
    rows_per_band: usize,
    workers: usize,
    work: impl Fn(usize, &mut [T]) -> R + Sync,
) -> Vec<R> {
    if workers == 1 {
        return vec![work(0, rows)];
    }
    std::thread::scope(|scope| {
        let handles: Vec<_> = rows
            .chunks_mut(rows_per_band * width)
            .enumerate()
            .map(|(band, chunk)| {
                let y_start = band * rows_per_band;
                let work = &work;
                scope.spawn(move || work(y_start, chunk))
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
            .collect()
    })
}

pub(super) fn filter(pixels: &[Pixel], size: (u32, u32), samples: u32, threads: usize) -> Vec<[f32; 4]> {
    let (width, height) = (size.0 as usize, size.1 as usize);
    if width == 0 || height == 0 {
        return pixels.iter().map(|pixel| pixel.color).collect();
    }
    let total = width * height;
    let workers = threads.clamp(1, height);
    let rows_per_band = height.div_ceil(workers);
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
    let mut seen = vec![Seen::default(); total];
    let mut albedo = vec![Vec3::ZERO; total];
    let mut values = vec![Value::default(); total];
    let samples_f32 = samples as f32;
    let setup_band = |y_start: usize, seen_chunk: &mut [Seen], albedo_chunk: &mut [Vec3], value_chunk: &mut [Value]| {
        let mut band_opaque = true;
        for (local_y, ((seen_row, albedo_row), value_row)) in seen_chunk
            .chunks_exact_mut(width)
            .zip(albedo_chunk.chunks_exact_mut(width))
            .zip(value_chunk.chunks_exact_mut(width))
            .enumerate()
        {
            let row_base = (y_start + local_y) * width;
            for x in 0..width {
                let index = row_base + x;
                let pixel = &pixels[index];
                let guide = &pixel.guide;
                let chosen = match (guide.veil.count, guide.solid.count) {
                    (0, _) => guide.solid,
                    (_, 0) => guide.veil,
                    _ if veiled(index) => guide.veil,
                    _ => guide.solid,
                };
                let color = (chosen.albedo / chosen.count.max(1) as f32).max(Vec3::splat(0.02));
                let [red, green, blue, alpha] = pixel.color;
                let shade = luminance(color);
                seen_row[x] = chosen;
                albedo_row[x] = color;
                let light = if alpha > 0.0 { Vec3::new(red, green, blue) / (color * alpha) } else { Vec3::ZERO };
                value_row[x] = Value {
                    light,
                    luma: luminance(light),
                    light_variance: guide.light_variance() / (shade * shade),
                    alpha,
                    alpha_variance: guide.alpha_variance(samples_f32),
                };
                band_opaque &= alpha == 1.0;
            }
        }
        band_opaque
    };
    let opaque = if workers == 1 {
        setup_band(0, &mut seen, &mut albedo, &mut values)
    } else {
        let band_len = rows_per_band * width;
        std::thread::scope(|scope| {
            let handles: Vec<_> = seen
                .chunks_mut(band_len)
                .zip(albedo.chunks_mut(band_len))
                .zip(values.chunks_mut(band_len))
                .enumerate()
                .map(|(band, ((seen_chunk, albedo_chunk), value_chunk))| {
                    let y_start = band * rows_per_band;
                    let setup_band = &setup_band;
                    scope.spawn(move || setup_band(y_start, seen_chunk, albedo_chunk, value_chunk))
                })
                .collect();
            let mut ok = true;
            for handle in handles {
                ok &= handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            }
            ok
        })
    };
    let seen_ref = seen.as_slice();
    let depth_at = |near: usize| (seen_ref[near].count > 0).then(|| seen_ref[near].depth / seen_ref[near].count as f32);
    let mut surfaces: Vec<Option<Surface>> = vec![None; total];
    fill_bands(&mut surfaces, width, rows_per_band, workers, |y_start, chunk| {
        for (local_y, row) in chunk.chunks_exact_mut(width).enumerate() {
            let y_usize = y_start + local_y;
            let y = y_usize as isize;
            let row_base = y_usize * width;
            for (x_usize, slot) in row.iter_mut().enumerate() {
                let entry = seen_ref[row_base + x_usize];
                if entry.count == 0 {
                    continue;
                }
                let depth = entry.depth / entry.count as f32;
                let x = x_usize as isize;
                let step =
                    |dx: isize, dy: isize| inside(x + dx, y + dy).and_then(depth_at).map(|other| (other - depth).abs());
                let smallest = |a: Option<f32>, b: Option<f32>| match (a, b) {
                    (Some(a), Some(b)) => a.min(b),
                    (a, b) => a.or(b).unwrap_or(0.0),
                };
                *slot = Some(Surface {
                    normal: unpack_normal(entry.normal),
                    depth,
                    slope: smallest(step(-1, 0), step(1, 0)).max(smallest(step(0, -1), step(0, 1))),
                });
            }
        }
    });
    drop(seen);
    let dist = distances();
    let mut next = vec![Value::default(); total];
    for pass in 0..PASSES {
        let reach_u = 1usize << pass;
        let reach = reach_u as isize;
        let reach_f = reach_u as f32;
        let scaled_dist = dist.map(|row| row.map(|d| d * reach_f));
        let margin = 2 * reach_u;
        let current = values.as_slice();
        let surfaces = surfaces.as_slice();
        fill_bands(&mut next, width, rows_per_band, workers, |y_start, chunk| {
            for (local_y, row) in chunk.chunks_exact_mut(width).enumerate() {
                let y_usize = y_start + local_y;
                let y = y_usize as isize;
                let row_base = y_usize * width;
                let y_interior = y_usize >= margin && y_usize + margin < height;
                for (x_usize, slot) in row.iter_mut().enumerate() {
                    let index = row_base + x_usize;
                    let center = current[index];
                    let Some(surface) = surfaces[index] else {
                        *slot = center;
                        continue;
                    };
                    let interior = y_interior && x_usize >= margin && x_usize + margin < width;
                    let (light_noise, alpha_noise, inv_around) = if interior {
                        let r0 = (y_usize - 1) * width + (x_usize - 1);
                        let r1 = row_base + (x_usize - 1);
                        let r2 = (y_usize + 1) * width + (x_usize - 1);
                        let ln = (current[r0].light_variance
                            + 2.0 * current[r0 + 1].light_variance
                            + current[r0 + 2].light_variance)
                            + 2.0
                                * (current[r1].light_variance
                                    + 2.0 * current[r1 + 1].light_variance
                                    + current[r1 + 2].light_variance)
                            + (current[r2].light_variance
                                + 2.0 * current[r2 + 1].light_variance
                                + current[r2 + 2].light_variance);
                        let an = if opaque {
                            0.0
                        } else {
                            (current[r0].alpha_variance
                                + 2.0 * current[r0 + 1].alpha_variance
                                + current[r0 + 2].alpha_variance)
                                + 2.0
                                    * (current[r1].alpha_variance
                                        + 2.0 * current[r1 + 1].alpha_variance
                                        + current[r1 + 2].alpha_variance)
                                + (current[r2].alpha_variance
                                    + 2.0 * current[r2 + 1].alpha_variance
                                    + current[r2 + 2].alpha_variance)
                        };
                        (ln, an, 1.0 / 16.0)
                    } else {
                        let x = x_usize as isize;
                        let (mut ln, mut an, mut around) = (0.0, 0.0, 0.0);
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
                                ln += sample.light_variance * weight;
                                if !opaque {
                                    an += sample.alpha_variance * weight;
                                }
                                around += weight;
                            }
                        }
                        (ln, an, 1.0 / around)
                    };
                    let inv_light_tol = 1.0 / (4.0 * (light_noise * inv_around).sqrt() + 1e-4);
                    let center_luma = center.luma;
                    let depth_base = 0.005 * surface.depth + 1e-6;
                    let (mut light, mut light_variance, mut light_total) = (Vec3::ZERO, 0.0, 0.0);
                    if opaque {
                        if interior {
                            for dy in -2isize..=2 {
                                let dy_abs = dy.unsigned_abs();
                                let ky = KERNEL[dy_abs];
                                let nrow = (y + dy * reach) as usize * width;
                                let dist_row = &scaled_dist[dy_abs];
                                for dx in -2isize..=2 {
                                    let near = nrow + (x_usize as isize + dx * reach) as usize;
                                    let Some(other) = surfaces[near] else { continue };
                                    let ndot = surface.normal.dot(other.normal);
                                    if ndot < NORMAL_DOT_MIN {
                                        continue;
                                    }
                                    let dx_abs = dx.unsigned_abs();
                                    let nearness = ky * KERNEL[dx_abs] * pow64(ndot);
                                    if nearness < 1e-7 {
                                        continue;
                                    }
                                    let step = (other.depth - surface.depth).abs()
                                        / (surface.slope * dist_row[dx_abs] + depth_base);
                                    let value = current[near];
                                    let shade = (value.luma - center_luma).abs() * inv_light_tol;
                                    let light_weight = nearness * (-step - shade).exp();
                                    light += value.light * light_weight;
                                    light_variance += value.light_variance * light_weight * light_weight;
                                    light_total += light_weight;
                                }
                            }
                        } else {
                            let x = x_usize as isize;
                            for dy in -2..=2 {
                                let ny = y + dy * reach;
                                if ny < 0 || ny as usize >= height {
                                    continue;
                                }
                                let dy_abs = dy.unsigned_abs();
                                let ky = KERNEL[dy_abs];
                                let nrow = ny as usize * width;
                                let dist_row = &scaled_dist[dy_abs];
                                for dx in -2..=2 {
                                    let nx = x + dx * reach;
                                    if nx < 0 || nx as usize >= width {
                                        continue;
                                    }
                                    let near = nrow + nx as usize;
                                    let Some(other) = surfaces[near] else { continue };
                                    let ndot = surface.normal.dot(other.normal);
                                    if ndot < NORMAL_DOT_MIN {
                                        continue;
                                    }
                                    let dx_abs = dx.unsigned_abs();
                                    let nearness = ky * KERNEL[dx_abs] * pow64(ndot);
                                    if nearness < 1e-7 {
                                        continue;
                                    }
                                    let step = (other.depth - surface.depth).abs()
                                        / (surface.slope * dist_row[dx_abs] + depth_base);
                                    let value = current[near];
                                    let shade = (value.luma - center_luma).abs() * inv_light_tol;
                                    let light_weight = nearness * (-step - shade).exp();
                                    light += value.light * light_weight;
                                    light_variance += value.light_variance * light_weight * light_weight;
                                    light_total += light_weight;
                                }
                            }
                        }
                        let mut value = center;
                        if light_total > 0.0 {
                            let inv_total = 1.0 / light_total;
                            value.light = light * inv_total;
                            value.luma = luminance(value.light);
                            value.light_variance = light_variance * (inv_total * inv_total);
                        }
                        *slot = value;
                    } else {
                        let inv_alpha_tol = 1.0 / (4.0 * (alpha_noise * inv_around).sqrt() + 1e-4);
                        let (mut alpha, mut alpha_variance, mut alpha_total) = (0.0, 0.0, 0.0);
                        let has_alpha = center.alpha > 0.0;
                        let x = x_usize as isize;
                        for dy in -2..=2 {
                            let ny = y + dy * reach;
                            if !interior && (ny < 0 || ny as usize >= height) {
                                continue;
                            }
                            let dy_abs = dy.unsigned_abs();
                            let ky = KERNEL[dy_abs];
                            let nrow = ny as usize * width;
                            let dist_row = &scaled_dist[dy_abs];
                            for dx in -2..=2 {
                                let nx = x + dx * reach;
                                if !interior && (nx < 0 || nx as usize >= width) {
                                    continue;
                                }
                                let near = nrow + nx as usize;
                                let Some(other) = surfaces[near] else { continue };
                                let ndot = surface.normal.dot(other.normal);
                                if ndot < NORMAL_DOT_MIN {
                                    continue;
                                }
                                let dx_abs = dx.unsigned_abs();
                                let nearness = ky * KERNEL[dx_abs] * pow64(ndot);
                                if nearness < 1e-7 {
                                    continue;
                                }
                                let step = (other.depth - surface.depth).abs()
                                    / (surface.slope * dist_row[dx_abs] + depth_base);
                                let value = current[near];
                                let shade =
                                    if has_alpha { (value.luma - center_luma).abs() * inv_light_tol } else { 0.0 };
                                let fade = (value.alpha - center.alpha).abs() * inv_alpha_tol;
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
                            let inv_total = 1.0 / light_total;
                            value.light = light * inv_total;
                            value.luma = luminance(value.light);
                            value.light_variance = light_variance * (inv_total * inv_total);
                        }
                        if alpha_total > 0.0 {
                            let inv_alpha_total = 1.0 / alpha_total;
                            value.alpha = alpha / alpha_total;
                            value.alpha_variance = alpha_variance * (inv_alpha_total * inv_alpha_total);
                        }
                        *slot = value;
                    }
                }
            }
        });
        std::mem::swap(&mut values, &mut next);
    }
    drop(next);
    let mut output = vec![[0.0f32; 4]; total];
    fill_bands(&mut output, width, rows_per_band, workers, |y_start, chunk| {
        for (local_y, row) in chunk.chunks_exact_mut(width).enumerate() {
            let row_base = (y_start + local_y) * width;
            for (x, slot) in row.iter_mut().enumerate() {
                let index = row_base + x;
                if surfaces[index].is_none() {
                    *slot = pixels[index].color;
                    continue;
                }
                let value = values[index];
                let light = value.light * albedo[index] * value.alpha;
                *slot = [light.x, light.y, light.z, value.alpha];
            }
        }
    });
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_pixels(width: usize, height: usize, opaque: bool) -> Vec<Pixel> {
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let idx = y * width + x;
                let mut guide = Guide::default();
                let normal = Vec3::new((x as f32 - 5.0) * 0.1, (y as f32 - 5.0) * 0.1, 1.0).normalize();
                let albedo = Vec3::new(0.2 + (x % 5) as f32 * 0.15, 0.3 + (y % 4) as f32 * 0.15, 0.4);
                let depth = 1.0 + (x as f32 * 0.05) + (y as f32 * 0.03);
                let seen = Seen { normal: pack_normal(normal), albedo, depth, count: 1 };
                if !idx.is_multiple_of(13) {
                    if idx.is_multiple_of(5) {
                        guide.veil = seen;
                    } else {
                        guide.solid = seen;
                    }
                    if idx.is_multiple_of(7) {
                        guide.veil = Seen { depth: depth + 0.2, ..seen };
                        guide.solid = seen;
                    }
                }
                let alpha = if opaque {
                    1.0
                } else if idx.is_multiple_of(11) {
                    0.0
                } else if idx.is_multiple_of(3) {
                    0.6
                } else {
                    1.0
                };
                let color = [albedo.x * alpha * 1.3, albedo.y * alpha * 1.1, albedo.z * alpha * 0.9, alpha];
                guide.observe(Vec3::new(color[0], color[1], color[2]), alpha);
                pixels.push(Pixel { color, guide });
            }
        }
        pixels
    }

    fn assert_bit_identical(a: &[[f32; 4]], b: &[[f32; 4]]) {
        assert_eq!(a.len(), b.len());
        for (i, (pa, pb)) in a.iter().zip(b).enumerate() {
            let ba = pa.map(f32::to_bits);
            let bb = pb.map(f32::to_bits);
            assert_eq!(ba, bb, "mismatch at pixel {i}: {pa:?} vs {pb:?}");
        }
    }

    #[test]
    fn filter_is_bit_identical_across_thread_counts() {
        let (width, height) = (17, 19);
        let pixels = sample_pixels(width, height, false);
        let reference = filter(&pixels, (width as u32, height as u32), 8, 1);
        for threads in [2, 3, 4, 8] {
            let result = filter(&pixels, (width as u32, height as u32), 8, threads);
            assert_bit_identical(&reference, &result);
        }
    }

    #[test]
    fn filter_opaque_is_bit_identical_across_thread_counts() {
        let (width, height) = (17, 19);
        let pixels = sample_pixels(width, height, true);
        let reference = filter(&pixels, (width as u32, height as u32), 8, 1);
        for threads in [2, 3, 4, 8] {
            let result = filter(&pixels, (width as u32, height as u32), 8, threads);
            assert_bit_identical(&reference, &result);
        }
    }

    #[test]
    fn a_see_through_pixel_out_of_reach_changes_nothing() {
        let (width, height) = (140, 12);
        let solid = sample_pixels(width, height, true);
        let mut open = solid.clone();
        open[width - 1].color = [0.0; 4];
        let size = (width as u32, height as u32);
        let (solid, open) = (filter(&solid, size, 8, 2), filter(&open, size, 8, 2));
        let near = width - 1 - REACH as usize;
        for (a, b) in solid.chunks_exact(width).zip(open.chunks_exact(width)) {
            assert_bit_identical(&a[..near], &b[..near]);
        }
    }

    #[test]
    fn filter_empty_dimensions_returns_input_colors() {
        let pixels = sample_pixels(3, 1, true);
        let expected: Vec<[f32; 4]> = pixels.iter().map(|pixel| pixel.color).collect();
        assert_eq!(filter(&pixels, (0, 3), 4, 4), expected);
        assert_eq!(filter(&pixels, (3, 0), 4, 4), expected);
    }
}
