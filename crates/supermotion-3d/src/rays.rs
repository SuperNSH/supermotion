use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::scene::{Camera, GodRays};

pub(crate) const GLOW_RADIUS: f32 = 0.5;
const FADE_DISTANCE: f32 = 0.5;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Beam {
    pub(crate) light: Vec2,
    pub(crate) strength: f32,
    pub(crate) decay: f32,
    pub(crate) samples: u32,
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
        (width, height): (u32, u32),
        threads: usize,
        backdrop: impl Fn(Vec2) -> Vec3 + Sync,
        behind_is_baked: bool,
    ) {
        let coverage: Vec<f32> = radiance.iter().map(|pixel| pixel[3]).collect();
        let size = Vec2::new(width as f32, height as f32);
        let light = self.light * size;
        let radius = GLOW_RADIUS * size.y;
        let width = width as usize;
        let rows = (height as usize).div_ceil(threads.clamp(1, height as usize));
        let (coverage, backdrop) = (&coverage, &backdrop);
        std::thread::scope(|scope| {
            for (band, chunk) in radiance.chunks_mut(rows * width).enumerate() {
                scope.spawn(move || {
                    for (offset, pixel) in chunk.iter_mut().enumerate() {
                        let index = band * rows * width + offset;
                        let centre = Vec2::new((index % width) as f32 + 0.5, (index / width) as f32 + 0.5);
                        let step = (light - centre) / self.samples as f32;
                        let (mut sum, mut total, mut weight) = (Vec3::ZERO, 0.0f32, 1.0f32);
                        for sample in 0..self.samples {
                            let at = centre + step * (sample as f32 + 0.5);
                            let glow = (1.0 - (at - light).length() / radius).max(0.0);
                            if self.strength > 0.0 && glow > 0.0 && at.cmpge(Vec2::ZERO).all() && at.cmple(size).all() {
                                let open = 1.0 - bilinear(coverage, width, at).clamp(0.0, 1.0);
                                sum += backdrop(at / size) * (open * glow * glow * weight);
                            }
                            total += weight;
                            weight *= self.decay;
                        }
                        let beam = sum / total * self.strength;
                        let alpha = pixel[3];
                        let mut out = Vec4::from_array(*pixel) + beam.extend(0.0);
                        if behind_is_baked {
                            out += (backdrop(centre / size) * (1.0 - alpha)).extend(1.0 - alpha);
                        } else {
                            out.w = alpha + beam.max_element().clamp(0.0, 1.0) * (1.0 - alpha);
                        }
                        *pixel = out.to_array();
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
