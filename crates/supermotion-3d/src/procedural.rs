use std::f64::consts::PI;

use glam::DVec3;

use crate::error::Result;
use crate::noise::{mulberry32, noise2d};
use crate::scene::Texture;

pub(crate) const MIN_SIZE: u32 = 16;
pub(crate) const MAX_SIZE: u32 = 2048;
pub(crate) const DEFAULT_SIZE: u32 = 512;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Kind {
    Wood,
    Marble,
    Brick,
    Concrete,
}

impl Kind {
    pub(crate) fn named(name: &str) -> Option<Self> {
        match name {
            "wood" => Some(Self::Wood),
            "marble" => Some(Self::Marble),
            "brick" => Some(Self::Brick),
            "concrete" => Some(Self::Concrete),
            _ => None,
        }
    }

    pub(crate) fn colors(self) -> [[f32; 3]; 2] {
        let rgb = |r: u8, g: u8, b: u8| [r, g, b].map(|channel| f32::from(channel) / 255.0);
        match self {
            Self::Wood => [rgb(176, 122, 72), rgb(96, 58, 32)],
            Self::Marble => [rgb(232, 230, 226), rgb(104, 110, 122)],
            Self::Brick => [rgb(158, 72, 52), rgb(196, 190, 180)],
            Self::Concrete => [rgb(166, 164, 160), rgb(118, 116, 112)],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Procedural {
    pub kind: Kind,
    pub seed: u32,
    pub size: u32,
    pub colors: [[f32; 3]; 2],
}

impl Procedural {
    pub(crate) fn key(&self, linear: bool) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"procedural");
        hasher.update(&[self.kind as u8, u8::from(linear)]);
        hasher.update(&self.seed.to_le_bytes());
        hasher.update(&self.size.to_le_bytes());
        for channel in self.colors.as_flattened() {
            hasher.update(&channel.to_bits().to_le_bytes());
        }
        *hasher.finalize().as_bytes()
    }

    pub(crate) fn texture(&self, linear: bool) -> Result<Texture> {
        let size = self.size;
        let [first, second] = self.colors.map(|color| DVec3::from_array(color.map(f64::from)));
        let mut rgba = Vec::with_capacity(size as usize * size as usize * 4);
        for row in 0..size {
            let v = (f64::from(row) + 0.5) / f64::from(size);
            for column in 0..size {
                let u = (f64::from(column) + 0.5) / f64::from(size);
                let (mix, shade) = self.at(u, v);
                let color = first.lerp(second, mix.clamp(0.0, 1.0)) * shade;
                rgba.extend(color.to_array().map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8));
                rgba.push(255);
            }
        }
        if linear { Texture::from_linear_rgba8(size, size, &rgba) } else { Texture::from_srgb_rgba8(size, size, &rgba) }
    }

    fn layer(&self, layer: u32) -> u32 {
        self.seed.wrapping_mul(0x9E37_79B1).wrapping_add(layer)
    }

    fn at(&self, u: f64, v: f64) -> (f64, f64) {
        match self.kind {
            Kind::Wood => {
                let warp = fbm(u, v, [2, 4], 3, self.layer(0));
                let ring = (v * 12.0 + warp * 2.5).rem_euclid(1.0);
                let fibre = fbm(u, v, [4, 96], 2, self.layer(8));
                (ring * ring * ring * 0.85 + fibre * 0.5, 1.0 + fibre * 0.15)
            }
            Kind::Marble => {
                let warp = fbm(u, v, [3, 3], 5, self.layer(0));
                let vein = 1.0 - (PI * (u * 2.0 + v * 3.0 + warp * 2.5)).sin().abs();
                let cloud = fbm(u, v, [5, 5], 3, self.layer(8));
                (vein.powi(5) * 0.9 + cloud.max(0.0) * 0.4, 1.0 + cloud * 0.08)
            }
            Kind::Brick => self.brick(u, v),
            Kind::Concrete => {
                let mottle = fbm(u, v, [4, 4], 5, self.layer(0));
                let grit = fbm(u, v, [96, 96], 2, self.layer(8));
                let pit = ((fbm(u, v, [48, 48], 1, self.layer(16)) - 0.35) * 6.0).clamp(0.0, 1.0);
                (0.4 + mottle * 0.9 + pit * 0.6, 1.0 + grit * 0.18 - pit * 0.12)
            }
        }
    }

    fn brick(&self, u: f64, v: f64) -> (f64, f64) {
        const ROWS: f64 = 8.0;
        const COLUMNS: f64 = 4.0;
        const MORTAR: f64 = 0.06;
        let ragged = fbm(u, v, [32, 32], 2, self.layer(0)) * 0.03;
        let along_rows = v * ROWS;
        let row = along_rows.floor();
        let along = u * COLUMNS + row.rem_euclid(2.0) * 0.5;
        let column = along.floor().rem_euclid(COLUMNS);
        let edge = |at: f64, width: f64| at.fract().min(1.0 - at.fract()) * width;
        let inside = edge(along_rows, 1.0).min(edge(along, ROWS / COLUMNS)) + ragged;
        let grain = fbm(u, v, [64, 64], 3, self.layer(8));
        if inside < MORTAR {
            return (1.0, 1.0 + grain * 0.2);
        }
        let brick = (row as u32) * COLUMNS as u32 + column as u32;
        let tone = mulberry32(self.layer(16).wrapping_add(brick))();
        (0.0, 0.82 + tone * 0.32 + grain * 0.25)
    }
}

fn periodic(u: f64, v: f64, [across, down]: [u32; 2], seed: u32) -> f64 {
    let (width, height) = (f64::from(across), f64::from(down));
    let (x, y) = (u * width, v * height);
    let corners = [
        ((1.0 - u) * (1.0 - v), noise2d(x, y, seed)),
        (u * (1.0 - v), noise2d(x - width, y, seed)),
        ((1.0 - u) * v, noise2d(x, y - height, seed)),
        (u * v, noise2d(x - width, y - height, seed)),
    ];
    let sum: f64 = corners.iter().map(|(weight, value)| weight * value).sum();
    let power: f64 = corners.iter().map(|(weight, _)| weight * weight).sum();
    sum / power.sqrt()
}

fn fbm(u: f64, v: f64, cells: [u32; 2], octaves: u32, seed: u32) -> f64 {
    let (mut sum, mut amplitude, mut total) = (0.0, 1.0, 0.0);
    for octave in 0..octaves {
        let cells = cells.map(|count| count << octave);
        sum += amplitude * periodic(u, v, cells, seed.wrapping_add(octave));
        total += amplitude;
        amplitude *= 0.5;
    }
    sum / total
}

#[cfg(test)]
mod tests {
    use super::{Kind, Procedural};

    #[test]
    fn every_kind_tiles_without_a_seam() {
        for kind in [Kind::Wood, Kind::Marble, Kind::Brick, Kind::Concrete] {
            let procedural = Procedural { kind, seed: 3, size: 128, colors: kind.colors() };
            for step in 0..64 {
                let along = (f64::from(step) + 0.5) / 64.0;
                for (near, far) in [
                    (procedural.at(0.0, along), procedural.at(1.0, along)),
                    (procedural.at(along, 0.0), procedural.at(along, 1.0)),
                ] {
                    assert!((near.0 - far.0).abs() < 1e-9 && (near.1 - far.1).abs() < 1e-9, "{kind:?} at {along}");
                }
            }
        }
    }
}
