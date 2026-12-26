use glam::Vec2;

use crate::error::{Error, Result};
use crate::noise::mulberry32;
use crate::raster::sample_texture;
use crate::scene::{Mesh, Texture, TextureFilter, TextureWrap, linear_to_srgb};

pub(crate) const MAX_SHELLS: u32 = 64;
pub(crate) const MAX_DENSITY: u32 = 256;
const TEXELS_PER_HAIR: u32 = 8;
const HAIR_RADIUS: f32 = 6.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Fur {
    pub length: f32,
    pub density: u32,
    pub shells: u32,
    pub seed: u32,
}

struct Hair {
    root: Vec2,
    height: f32,
}

impl Fur {
    fn hairs(&self) -> Vec<Hair> {
        let mut next = mulberry32(self.seed);
        let mut unit = move || next() as f32;
        (0..self.density * self.density)
            .map(|at| {
                let cell = Vec2::new((at % self.density) as f32, (at / self.density) as f32);
                let jitter = Vec2::new(unit(), unit()) * 0.5 + 0.25;
                Hair { root: (cell + jitter) * TEXELS_PER_HAIR as f32, height: 0.4 + 0.6 * unit() }
            })
            .collect()
    }

    pub(crate) fn coat(&self, map: Option<&Texture>) -> Result<Texture> {
        let hairs = self.hairs();
        let density = self.density as i32;
        let density_u = self.density as usize;
        let size = self.density * TEXELS_PER_HAIR;
        let size_u = size as usize;
        let mut rgba = vec![0u8; size_u * size_u * 4];
        let mut neighbors = [0usize; 9];
        let mut roots = [Vec2::ZERO; 9];
        for cell_y in 0..density {
            let y_base = (cell_y * TEXELS_PER_HAIR as i32) as usize;
            let row_wraps = [-1i32, 0, 1].map(|step_y| {
                let ny = cell_y + step_y;
                let wy = ny.rem_euclid(density);
                (wy as usize * density_u, (ny - wy) as f32)
            });
            for cell_x in 0..density {
                let x_base = (cell_x * TEXELS_PER_HAIR as i32) as usize;
                let mut k = 0;
                for &(row_off, turn_y) in &row_wraps {
                    for step_x in -1i32..=1 {
                        let nx = cell_x + step_x;
                        let wx = nx.rem_euclid(density);
                        let idx = row_off + wx as usize;
                        neighbors[k] = idx;
                        roots[k] = hairs[idx].root + Vec2::new((nx - wx) as f32, turn_y) * TEXELS_PER_HAIR as f32;
                        k += 1;
                    }
                }
                for local_y in 0..TEXELS_PER_HAIR as usize {
                    let y = y_base + local_y;
                    let row_start = y * size_u * 4;
                    let ty = y as f32 + 0.5;
                    for local_x in 0..TEXELS_PER_HAIR as usize {
                        let x = x_base + local_x;
                        let texel = Vec2::new(x as f32 + 0.5, ty);
                        let mut alpha = 0.0f32;
                        for idx in 0..9 {
                            let hair = &hairs[neighbors[idx]];
                            alpha = alpha.max(hair.height * (1.0 - texel.distance(roots[idx]) / HAIR_RADIUS));
                        }
                        let colour = map.map_or([255; 3], |map| {
                            let linear = sample_texture(map, texel / size as f32);
                            [linear.x, linear.y, linear.z]
                                .map(|value| (linear_to_srgb(value.clamp(0.0, 1.0)) * 255.0).round() as u8)
                        });
                        let out = row_start + x * 4;
                        rgba[out] = colour[0];
                        rgba[out + 1] = colour[1];
                        rgba[out + 2] = colour[2];
                        rgba[out + 3] = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
            }
        }
        let repeat = TextureWrap::Repeat;
        Ok(Texture::from_srgb_rgba8(size, size, &rgba)?.with_sampler(repeat, repeat, TextureFilter::Linear))
    }

    pub(crate) fn shell(&self, mesh: &Mesh, level: u32) -> Result<Mesh> {
        if mesh.uvs.windows(2).all(|pair| pair[0] == pair[1]) {
            return Err(Error::new("fur needs a mesh with UVs"));
        }
        let out = self.length * level as f32 / self.shells as f32;
        let mut shell = mesh.clone();
        for (position, normal) in shell.positions.iter_mut().zip(&mesh.normals) {
            *position += *normal * out;
        }
        Ok(shell)
    }
}
