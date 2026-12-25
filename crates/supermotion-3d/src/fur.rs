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
        let size = self.density * TEXELS_PER_HAIR;
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            for x in 0..size {
                let texel = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let mut alpha = 0.0f32;
                for (step_x, step_y) in (-1..=1).flat_map(|row| (-1..=1).map(move |column| (column, row))) {
                    let cell_x = (x / TEXELS_PER_HAIR) as i32 + step_x;
                    let cell_y = (y / TEXELS_PER_HAIR) as i32 + step_y;
                    let (wrapped_x, wrapped_y) = (cell_x.rem_euclid(density), cell_y.rem_euclid(density));
                    let hair = &hairs[(wrapped_y * density + wrapped_x) as usize];
                    let turns = Vec2::new((cell_x - wrapped_x) as f32, (cell_y - wrapped_y) as f32);
                    let root = hair.root + turns * TEXELS_PER_HAIR as f32;
                    alpha = alpha.max(hair.height * (1.0 - texel.distance(root) / HAIR_RADIUS));
                }
                let colour = map.map_or([255; 3], |map| {
                    let linear = sample_texture(map, texel / size as f32);
                    [linear.x, linear.y, linear.z]
                        .map(|value| (linear_to_srgb(value.clamp(0.0, 1.0)) * 255.0).round() as u8)
                });
                rgba.extend(colour);
                rgba.push((alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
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
