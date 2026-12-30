use glam::Vec2;

use crate::error::{Error, Result};
use crate::parallel;
use crate::render::{Image, MAX_SIDE};
use crate::scene::{LensBend, Output, Scene};

const MAX_GROWTH: u32 = 3;
const EDGE_SLACK: f32 = 1e-3;

pub(crate) struct Bent {
    pub wide: (u32, u32),
    pub map: Vec<[f32; 2]>,
}

struct Curve {
    bend: LensBend,
    focal: f32,
    corner_squared: f32,
}

impl Curve {
    fn source(&self, at: Vec2) -> Vec2 {
        match self.bend {
            LensBend::Radial { k1, k2 } => {
                let r2 = at.length_squared() / self.corner_squared;
                at * (1.0 + r2 * (k1 + r2 * k2))
            }
            LensBend::Panini { amount: 0.0 } => at,
            LensBend::Panini { amount } => {
                let flat = at / self.focal;
                let d = amount;
                let k = flat.x * flat.x / ((d + 1.0) * (d + 1.0));
                let under = k * k * d * d - (k + 1.0) * (k * d * d - 1.0);
                let cos = (-k * d + under.max(0.0).sqrt()) / (k + 1.0);
                let stretch = (d + 1.0) / (d + cos);
                let sin = flat.x / stretch;
                Vec2::new(sin / cos, flat.y / stretch / cos) * self.focal
            }
        }
    }
}

impl Bent {
    pub(crate) fn new(scene: &Scene, bend: LensBend, (width, height): (u32, u32)) -> Result<Self> {
        bend.check()?;
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(Error::new(format!(
                "Scene3D: the image is {width}x{height}: each side must be from 1 to {MAX_SIDE}"
            )));
        }
        if matches!(bend, LensBend::Panini { .. }) && scene.camera.ortho_height.is_some() {
            return Err(Error::new("Scene3D: lens panini needs a perspective camera, not orthoHeight"));
        }
        let half = Vec2::new(width as f32, height as f32) * 0.5;
        let curve = Curve {
            bend,
            focal: half.y / (scene.camera.fov_y_degrees.to_radians() * 0.5).tan(),
            corner_squared: half.length_squared(),
        };
        let reach = half - 0.5;
        let across = (0..width).flat_map(|x| {
            let x = x as f32 - reach.x;
            [Vec2::new(x, -reach.y), Vec2::new(x, reach.y)]
        });
        let down = (0..height).flat_map(|y| {
            let y = y as f32 - reach.y;
            [Vec2::new(-reach.x, y), Vec2::new(reach.x, y)]
        });
        let extent = across.chain(down).fold(Vec2::ZERO, |most, at| most.max(curve.source(at).abs()));
        let grown = |side: u32, extent: f32, reach: f32| -> Result<u32> {
            let margin = (extent - reach - EDGE_SLACK).max(0.0).ceil();
            let grown = f64::from(side) + 2.0 * f64::from(margin);
            if grown > f64::from(side.saturating_mul(MAX_GROWTH).min(MAX_SIDE)) {
                return Err(Error::new(
                    "Scene3D: lens bends too far to draw in one picture; lower k1, k2, amount or the camera fov",
                ));
            }
            Ok(grown as u32)
        };
        let wide = (grown(width, extent.x, reach.x)?, grown(height, extent.y, reach.y)?);
        let middle = Vec2::new(wide.0 as f32, wide.1 as f32) * 0.5 - 0.5;
        let nearest = scene.output == Output::ObjectId;
        let mut map = Vec::with_capacity(width as usize * height as usize);
        for y in 0..height {
            let fy = y as f32 - reach.y;
            for x in 0..width {
                let from = curve.source(Vec2::new(x as f32 - reach.x, fy)) + middle;
                map.push((if nearest { from.round() } else { from }).to_array());
            }
        }
        Ok(Self { wide, map })
    }

    pub(crate) fn nearest(&self) -> Self {
        Self { wide: self.wide, map: self.map.iter().map(|at| at.map(f32::round)).collect() }
    }

    pub(crate) fn widen(&self, scene: &Scene, height: u32) -> Scene {
        let grown = self.wide.1 as f32 / height as f32;
        let mut wide = scene.clone();
        wide.lens = None;
        wide.post = None;
        wide.layout_height = scene.layout_height_drawn_at(self.wide.1, height);
        let camera = &mut wide.camera;
        if let Some(ortho) = camera.ortho_height.as_mut() {
            *ortho *= grown;
        } else if grown != 1.0 {
            let half = (camera.fov_y_degrees.to_radians() * 0.5).tan() * grown;
            camera.fov_y_degrees = (half.atan() * 2.0).to_degrees();
        }
        if let Some(bloom) = wide.bloom.as_mut() {
            bloom.radius /= grown;
        }
        if let Some(dof) = wide.dof.as_mut() {
            dof.max_blur /= grown;
        }
        wide
    }

    pub(crate) fn remap(&self, wide: &Image, (width, height): (u32, u32), threads: usize) -> Image {
        let mut rgba = vec![0u8; width as usize * height as usize * 4];
        let wide_width = wide.width as usize;
        let width_usize = width as usize;
        let last_x = wide.width as f32 - 1.0;
        let last_y = wide.height as f32 - 1.0;
        let texel = |x: f32, y: f32| -> [f32; 4] {
            let at = (y.clamp(0.0, last_y) as usize * wide_width + x.clamp(0.0, last_x) as usize) * 4;
            let [r, g, b, a] = [0, 1, 2, 3].map(|channel| f32::from(wide.rgba[at + channel]) / 255.0);
            [r * a, g * a, b * a, a]
        };
        let rows: Vec<_> = rgba.chunks_mut(width_usize * 4).enumerate().collect();
        parallel::for_each(rows, threads, |(y, row)| {
            let from = &self.map[y * width_usize..][..width_usize];
            for (out, &[x, y]) in row.as_chunks_mut::<4>().0.iter_mut().zip(from) {
                let (left, top) = (x.floor(), y.floor());
                let (tx, ty) = (x - left, y - top);
                let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
                let [a, b] = [texel(left, top), texel(left + 1.0, top)];
                let [c, d] = [texel(left, top + 1.0), texel(left + 1.0, top + 1.0)];
                let [r, g, blue, alpha] = [0, 1, 2, 3].map(|i| mix(mix(a[i], b[i], tx), mix(c[i], d[i], tx), ty));
                if alpha > 0.0 {
                    *out = [r / alpha, g / alpha, blue / alpha, alpha]
                        .map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            }
        });
        Image { width, height, rgba }
    }
}
