use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::raster::DepthRange;
use crate::scene::{Camera, GodRays};

pub(crate) const GLOW_RADIUS: f32 = 0.5;
const FADE_DISTANCE: f32 = 0.5;
const DEFAULT_STEP: u32 = 2;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Beam {
    pub(crate) light: Vec2,
    pub(crate) strength: f32,
    pub(crate) decay: f32,
    pub(crate) samples: u32,
}

#[derive(Clone, Copy, Default)]
struct CoarseRay {
    beam: Vec3,
    z: f32,
    cov: f32,
}

fn coarse_axis(side: usize, step: usize) -> Vec<usize> {
    let mut coords: Vec<usize> = (0..side).step_by(step).collect();
    if coords.last().copied() != Some(side - 1) {
        coords.push(side - 1);
    }
    coords
}

fn edge_weight(center_z: f32, sample_z: f32, center_cov: f32, sample_cov: f32, has_depth: bool) -> f32 {
    let depth_w = if !has_depth {
        1.0
    } else if center_z.is_infinite() && sample_z.is_infinite() {
        1.0
    } else if center_z.is_infinite() || sample_z.is_infinite() {
        0.001
    } else {
        let rel = (center_z - sample_z).abs() / center_z.max(sample_z).max(1e-4);
        let scaled = rel * 20.0;
        (-(scaled * scaled)).exp()
    };
    let dc = (center_cov - sample_cov).abs() * 4.0;
    depth_w * (-(dc * dc)).exp()
}

fn composite_beam(pixel: [f32; 4], beam: Vec3, uv: Vec2, backdrop: &impl Fn(Vec2) -> Vec3, behind_is_baked: bool) -> [f32; 4] {
    let alpha = pixel[3];
    let mut out = Vec4::from_array(pixel) + beam.extend(0.0);
    if behind_is_baked {
        out += (backdrop(uv) * (1.0 - alpha)).extend(1.0 - alpha);
    } else {
        out.w = alpha + beam.max_element().clamp(0.0, 1.0) * (1.0 - alpha);
    }
    out.to_array()
}

impl Beam {
    pub(crate) fn new(rays: GodRays, camera: &Camera, view_projection: Mat4, aspect: f32) -> Self {
        let mut beam = Self { light: Vec2::ZERO, strength: 0.0, decay: rays.decay, samples: rays.samples };
        let ahead = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
        if ahead.dot(rays.position - camera.position) <= camera.near {
            return beam;
        }
        let clip = view_projection * rays.position.extend(1.0);
        let light = Vec2::new(clip.x / clip.w * 0.5 + 0.5, 0.5 - clip.y / clip.w * 0.5);
        if !light.is_finite() {
            return beam;
        }
        let outside = (light - light.clamp(Vec2::ZERO, Vec2::ONE)) * Vec2::new(aspect, 1.0);
        let far = (outside.length() / FADE_DISTANCE).clamp(0.0, 1.0);
        beam.light = light;
        beam.strength = rays.intensity * (1.0 - far * far * (3.0 - 2.0 * far));
        beam
    }

    pub(crate) fn add(
        &self,
        radiance: &mut [[f32; 4]],
        depth: Option<&[f32]>,
        range: Option<DepthRange>,
        size: (u32, u32),
        threads: usize,
        backdrop: impl Fn(Vec2) -> Vec3 + Sync,
        behind_is_baked: bool,
    ) {
        let step = if size.0 >= 4 && size.1 >= 4 { DEFAULT_STEP } else { 1 };
        self.add_with_step(radiance, depth, range, size, step, threads, backdrop, behind_is_baked);
    }

    pub(crate) fn add_with_step(
        &self,
        radiance: &mut [[f32; 4]],
        depth: Option<&[f32]>,
        range: Option<DepthRange>,
        (width, height): (u32, u32),
        step: u32,
        threads: usize,
        backdrop: impl Fn(Vec2) -> Vec3 + Sync,
        behind_is_baked: bool,
    ) {
        let (width, height) = (width as usize, height as usize);
        if width == 0 || height == 0 {
            return;
        }
        let size = Vec2::new(width as f32, height as f32);
        let inv_size = Vec2::new(1.0 / size.x, 1.0 / size.y);
        let rows = height.div_ceil(threads.clamp(1, height));
        let backdrop = &backdrop;
        if self.strength <= 0.0 {
            if !behind_is_baked {
                return;
            }
            std::thread::scope(|scope| {
                for (band, chunk) in radiance.chunks_mut(rows * width).enumerate() {
                    scope.spawn(move || {
                        for (offset, pixel) in chunk.iter_mut().enumerate() {
                            let index = band * rows * width + offset;
                            let uv = Vec2::new((index % width) as f32 + 0.5, (index / width) as f32 + 0.5) * inv_size;
                            *pixel = composite_beam(*pixel, Vec3::ZERO, uv, backdrop, true);
                        }
                    });
                }
            });
            return;
        }
        let coverage: Vec<f32> = radiance.iter().map(|pixel| pixel[3]).collect();
        let coverage = &coverage;
        let light = self.light * size;
        let inv_radius = 1.0 / (GLOW_RADIUS * size.y);
        let inv_samples = 1.0 / self.samples as f32;
        let mut total = 0.0f32;
        let mut decay_weight = 1.0f32;
        for _ in 0..self.samples {
            total += decay_weight;
            decay_weight *= self.decay;
        }
        let scale = self.strength / total;
        let march_at = |centre: Vec2| -> Vec3 {
            let delta = light - centre;
            let dist_ratio = delta.length() * inv_radius;
            let step_vec = delta * inv_samples;
            let mut sum = Vec3::ZERO;
            let mut weight = 1.0f32;
            for sample in 0..self.samples {
                let offset = sample as f32 + 0.5;
                let t = offset * inv_samples;
                let glow = (1.0 - dist_ratio * (1.0 - t)).max(0.0);
                if glow > 0.0 {
                    let at = centre + step_vec * offset;
                    if at.cmpge(Vec2::ZERO).all() && at.cmple(size).all() {
                        let open = 1.0 - bilinear(coverage, width, at).clamp(0.0, 1.0);
                        sum += backdrop(at * inv_size) * (open * glow * glow * weight);
                    }
                }
                weight *= self.decay;
            }
            sum * scale
        };
        let step = step.max(1) as usize;
        if step == 1 {
            let march_ref = &march_at;
            std::thread::scope(|scope| {
                for (band, chunk) in radiance.chunks_mut(rows * width).enumerate() {
                    scope.spawn(move || {
                        for (offset, pixel) in chunk.iter_mut().enumerate() {
                            let index = band * rows * width + offset;
                            let centre = Vec2::new((index % width) as f32 + 0.5, (index / width) as f32 + 0.5);
                            let beam = march_ref(centre);
                            *pixel = composite_beam(*pixel, beam, centre * inv_size, backdrop, behind_is_baked);
                        }
                    });
                }
            });
            return;
        }
        let xs = coarse_axis(width, step);
        let ys = coarse_axis(height, step);
        let (gw, gh) = (xs.len(), ys.len());
        let linear_z = |d: f32| {
            if d >= 1.0 {
                f32::INFINITY
            } else {
                range.map_or(d, |r| r.distance(d))
            }
        };
        let mut coarse = vec![CoarseRay::default(); gw * gh];
        let coarse_rows = gh.div_ceil(threads.clamp(1, gh));
        let (xs_ref, ys_ref, march_ref, linear_ref) = (&xs, &ys, &march_at, &linear_z);
        std::thread::scope(|scope| {
            for (band, chunk) in coarse.chunks_mut(coarse_rows * gw).enumerate() {
                scope.spawn(move || {
                    let start_gy = band * coarse_rows;
                    for (offset, cell) in chunk.iter_mut().enumerate() {
                        let gy = start_gy + offset / gw;
                        let gx = offset % gw;
                        let (sx, sy) = (xs_ref[gx], ys_ref[gy]);
                        let idx = sy * width + sx;
                        let centre = Vec2::new(sx as f32 + 0.5, sy as f32 + 0.5);
                        *cell = CoarseRay {
                            beam: march_ref(centre),
                            z: depth.map_or(0.0, |buf| linear_ref(buf[idx])),
                            cov: coverage[idx],
                        };
                    }
                });
            }
        });
        let coarse_ref = &coarse;
        let has_depth = depth.is_some();
        std::thread::scope(|scope| {
            for (band, chunk) in radiance.chunks_mut(rows * width).enumerate() {
                scope.spawn(move || {
                    for (offset, pixel) in chunk.iter_mut().enumerate() {
                        let index = band * rows * width + offset;
                        let (x, y) = (index % width, index / width);
                        let g0x = x / step;
                        let g1x = (g0x + 1).min(gw - 1);
                        let g0y = y / step;
                        let g1y = (g0y + 1).min(gh - 1);
                        let (x0, x1) = (xs_ref[g0x], xs_ref[g1x]);
                        let (y0, y1) = (ys_ref[g0y], ys_ref[g1y]);
                        let beam = if (x == x0 || x == x1) && (y == y0 || y == y1) {
                            let gx = if x == x0 { g0x } else { g1x };
                            let gy = if y == y0 { g0y } else { g1y };
                            coarse_ref[gy * gw + gx].beam
                        } else {
                            let tx = if x1 > x0 { (x - x0) as f32 / (x1 - x0) as f32 } else { 0.0 };
                            let ty = if y1 > y0 { (y - y0) as f32 / (y1 - y0) as f32 } else { 0.0 };
                            let center_z = depth.map_or(0.0, |buf| linear_ref(buf[index]));
                            let center_cov = coverage[index];
                            let corners = [
                                (coarse_ref[g0y * gw + g0x], (1.0 - tx) * (1.0 - ty)),
                                (coarse_ref[g0y * gw + g1x], tx * (1.0 - ty)),
                                (coarse_ref[g1y * gw + g0x], (1.0 - tx) * ty),
                                (coarse_ref[g1y * gw + g1x], tx * ty),
                            ];
                            let mut weighted = Vec3::ZERO;
                            let mut wsum = 0.0f32;
                            let mut bilinear_sum = Vec3::ZERO;
                            for (sample, wb) in corners {
                                bilinear_sum += sample.beam * wb;
                                let w = wb * edge_weight(center_z, sample.z, center_cov, sample.cov, has_depth);
                                weighted += sample.beam * w;
                                wsum += w;
                            }
                            if wsum > 1e-6 { weighted / wsum } else { bilinear_sum }
                        };
                        let uv = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * inv_size;
                        *pixel = composite_beam(*pixel, beam, uv, backdrop, behind_is_baked);
                    }
                });
            }
        });
    }
}

fn bilinear(values: &[f32], width: usize, at: Vec2) -> f32 {
    let height = values.len() / width;
    let at = at - Vec2::splat(0.5);
    let low = at.floor();
    let part = at - low;
    let fetch = |x: f32, y: f32| {
        let x = (x.max(0.0) as usize).min(width - 1);
        let y = (y.max(0.0) as usize).min(height - 1);
        values[y * width + x]
    };
    let top = fetch(low.x, low.y) + (fetch(low.x + 1.0, low.y) - fetch(low.x, low.y)) * part.x;
    let bottom = fetch(low.x, low.y + 1.0) + (fetch(low.x + 1.0, low.y + 1.0) - fetch(low.x, low.y + 1.0)) * part.x;
    top + (bottom - top) * part.y
}

#[cfg(test)]
mod tests {
    use super::*;

    fn psnr_rgba(a: &[[f32; 4]], b: &[[f32; 4]]) -> f64 {
        let mut mse = 0.0f64;
        for (pa, pb) in a.iter().zip(b) {
            for c in 0..4 {
                let d = f64::from(pa[c].clamp(0.0, 1.0) - pb[c].clamp(0.0, 1.0));
                mse += d * d;
            }
        }
        mse /= (a.len() * 4) as f64;
        if mse <= 1e-15 { 120.0 } else { -10.0 * mse.log10() }
    }

    fn occluder_scene(size: (u32, u32), variant: usize) -> (Vec<[f32; 4]>, Vec<f32>, Beam) {
        let (w, h) = (size.0 as usize, size.1 as usize);
        let mut rad = vec![[0.0, 0.0, 0.0, 0.0]; w * h];
        let mut depth = vec![1.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                let u = (x as f32 + 0.5) / w as f32;
                let v = (y as f32 + 0.5) / h as f32;
                let blocked = match variant {
                    0 => (0.55..0.72).contains(&u) && (0.25..0.78).contains(&v),
                    1 => Vec2::new(u - 0.52, v - 0.48).length() < 0.16,
                    2 => ((0.22..0.30).contains(&u) || (0.62..0.70).contains(&u)) && (0.15..0.85).contains(&v),
                    3 => (0.35..0.55).contains(&u) && (0.30..0.70).contains(&v),
                    _ => Vec2::new(u - 0.4, v - 0.55).length() < 0.2 || ((0.65..0.78).contains(&u) && v > 0.3),
                };
                if blocked {
                    rad[idx] = [0.05, 0.06, 0.08, 1.0];
                    depth[idx] = if u < 0.5 { 0.85 } else { 0.92 };
                }
            }
        }
        let light = match variant {
            0 => Vec2::new(0.45, 0.45),
            1 => Vec2::new(0.60, 0.40),
            2 => Vec2::new(0.50, 0.35),
            3 => Vec2::new(0.20, 0.25),
            _ => Vec2::new(0.75, 0.30),
        };
        let beam = Beam { light, strength: 3.0, decay: 0.96, samples: 64 };
        (rad, depth, beam)
    }

    #[test]
    fn half_size_rays_match_full_size_above_50_db_and_are_thread_deterministic() {
        let range = Some(DepthRange { near: 0.1, far: 100.0, ortho: false });
        let sizes = [(160, 120), (160, 120), (160, 120), (161, 121), (192, 144)];
        for (variant, &size) in sizes.iter().enumerate() {
            let (base, depth, beam) = occluder_scene(size, variant);
            let backdrop = |uv: Vec2| Vec3::new(0.35 + 0.15 * uv.x, 0.28 + 0.12 * (1.0 - uv.y), 0.22);
            let mut full = base.clone();
            beam.add_with_step(&mut full, Some(&depth), range, size, 1, 1, backdrop, variant % 2 == 1);
            let mut half_1t = base.clone();
            beam.add_with_step(&mut half_1t, Some(&depth), range, size, 2, 1, backdrop, variant % 2 == 1);
            let mut half_4t = base.clone();
            beam.add_with_step(&mut half_4t, Some(&depth), range, size, 2, 4, backdrop, variant % 2 == 1);
            assert_eq!(half_1t, half_4t, "variant {variant}: 1T == 4T");
            let db = psnr_rgba(&full, &half_1t);
            assert!(db >= 50.0, "variant {variant} ({size:?}): half-size rays PSNR {db:.2} dB < 50 dB");
            let mut draft_1t = base.clone();
            let mut draft_4t = base;
            beam.add_with_step(&mut draft_1t, Some(&depth), range, size, 4, 1, backdrop, variant % 2 == 1);
            beam.add_with_step(&mut draft_4t, Some(&depth), range, size, 4, 4, backdrop, variant % 2 == 1);
            assert_eq!(draft_1t, draft_4t, "variant {variant}: draft step=4 1T == 4T");
            let draft_db = psnr_rgba(&full, &draft_1t);
            assert!(draft_db >= 44.0, "variant {variant}: draft step=4 PSNR {draft_db:.2} dB");
        }
    }

    #[test]
    fn zero_strength_rays_are_a_noop_when_unbaked() {
        let beam = Beam { light: Vec2::new(0.5, 0.5), strength: 0.0, decay: 0.97, samples: 64 };
        let base = vec![[0.2, 0.3, 0.4, 0.5]; 64 * 48];
        let mut out = base.clone();
        beam.add(&mut out, None, None, (64, 48), 4, |_| Vec3::ONE, false);
        assert_eq!(out, base);
    }
}
