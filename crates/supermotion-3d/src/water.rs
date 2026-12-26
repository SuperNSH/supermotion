use std::f64::consts::TAU;

use glam::{Vec2, Vec3, Vec4};

use crate::geometry::push_quad;
use crate::noise::{Seed, hash_seed, mulberry32};
use crate::scene::Mesh;

const GRAVITY: f64 = 9.81;
const STEEPEST: f64 = 0.9;
const SPREAD_RADIANS: f64 = TAU / 4.0;
const FOAM_RAMP: f64 = 0.4;
const FOAM_FADE: f64 = 0.25;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Water {
    pub size: [f32; 2],
    pub segments: u32,
    pub waves: u32,
    pub height: f32,
    pub wavelength: f32,
    pub direction: f32,
    pub foam: f32,
    pub seed: u32,
    pub time: f32,
}

struct Wave {
    x: f64,
    z: f64,
    number: f64,
    amplitude: f64,
    shift: f64,
}

impl Water {
    pub(crate) fn digest(&self, colour: Vec3) -> [u8; 32] {
        let [width, depth] = self.size;
        let mut hasher = blake3::Hasher::new();
        for value in [width, depth, self.height, self.wavelength, self.direction, self.foam, self.time] {
            hasher.update(&value.to_bits().to_le_bytes());
        }
        for value in [self.segments, self.waves, self.seed] {
            hasher.update(&value.to_le_bytes());
        }
        if self.foam > 0.0 {
            for value in colour.to_array() {
                hasher.update(&value.to_bits().to_le_bytes());
            }
        }
        *hasher.finalize().as_bytes()
    }

    fn train(&self) -> Vec<Wave> {
        let mut next = mulberry32(hash_seed(&Seed::Number(self.seed)));
        let shapes: Vec<(f64, f64, f64)> = (0..self.waves)
            .map(|index| {
                let lead = (f64::from(self.wavelength), 0.0, 0.0);
                if index == 0 {
                    return lead;
                }
                let length = f64::from(self.wavelength) * (0.25 + 0.75 * next());
                let turn = (next() - 0.5) * SPREAD_RADIANS;
                (length, turn, next() * TAU)
            })
            .collect();
        let total: f64 = shapes.iter().map(|(length, ..)| length).sum();
        shapes
            .into_iter()
            .map(|(length, turn, phase)| {
                let (z, x) = (f64::from(self.direction).to_radians() + turn).sin_cos();
                let number = TAU / length;
                let amplitude = f64::from(self.height) * length / total;
                let shift = phase - (GRAVITY * number).sqrt() * f64::from(self.time);
                Wave { x, z, number, amplitude, shift }
            })
            .collect()
    }

    pub(crate) fn mesh(&self, colour: Vec3) -> Mesh {
        let waves = self.train();
        let steepness: f64 = waves.iter().map(|wave| wave.amplitude * wave.number).sum();
        let pinch = if steepness > STEEPEST { STEEPEST / steepness } else { 1.0 };
        let spread = (waves.iter().map(|wave| wave.amplitude * wave.amplitude).sum::<f64>() / 2.0).sqrt();
        let foam = f64::from(self.foam);
        let steps = self.segments;
        let [width, depth] = self.size.map(f64::from);
        let wave_count = waves.len();
        let steps_len = (steps + 1) as usize;
        let mut x_trig = Vec::with_capacity(steps_len * wave_count);
        for column in 0..=steps {
            let u = f64::from(column) / f64::from(steps);
            let rest_x = width * (u - 0.5);
            for wave in &waves {
                x_trig.push((wave.number * wave.x * rest_x).sin_cos());
            }
        }
        let mut z_trig = Vec::with_capacity(wave_count);
        let mut mesh = Mesh::default();
        for row in 0..=steps {
            let v = f64::from(row) / f64::from(steps);
            let rest_z = depth * (0.5 - v);
            z_trig.clear();
            for wave in &waves {
                z_trig.push((wave.number * wave.z * rest_z + wave.shift).sin_cos());
            }
            for column in 0..=steps {
                let u = f64::from(column) / f64::from(steps);
                let rest_x = width * (u - 0.5);
                let mut position = [rest_x, 0.0, rest_z];
                let mut across = [1.0, 0.0, 0.0];
                let mut down = [0.0, 0.0, 1.0];
                let col_trig = &x_trig[column as usize * wave_count..][..wave_count];
                for ((wave, &(sx, cx)), &(sz, cz)) in waves.iter().zip(col_trig).zip(&z_trig) {
                    let sin = sx * cz + cx * sz;
                    let cos = cx * cz - sx * sz;
                    let drift = pinch * wave.amplitude * sin;
                    position[0] -= wave.x * drift;
                    position[1] += wave.amplitude * cos;
                    position[2] -= wave.z * drift;
                    let squeeze = pinch * wave.amplitude * wave.number * cos;
                    let rise = wave.amplitude * wave.number * sin;
                    across[0] -= wave.x * wave.x * squeeze;
                    across[1] -= wave.x * rise;
                    across[2] -= wave.x * wave.z * squeeze;
                    down[0] -= wave.x * wave.z * squeeze;
                    down[1] -= wave.z * rise;
                    down[2] -= wave.z * wave.z * squeeze;
                }
                let vector = |[x, y, z]: [f64; 3]| Vec3::new(x as f32, y as f32, z as f32);
                mesh.positions.push(vector(position));
                mesh.normals.push(vector(down).cross(vector(across)).try_normalize().unwrap_or(Vec3::Y));
                mesh.uvs.push(Vec2::new(u as f32, 1.0 - v as f32));
                if foam > 0.0 && spread > 0.0 {
                    let start = 2.0 * (1.0 - foam);
                    let over = ((position[1] / spread - start) / FOAM_RAMP).clamp(0.0, 1.0);
                    let white = (over * over * (3.0 - 2.0 * over) * (foam / FOAM_FADE).min(1.0)) as f32;
                    mesh.colors.push(colour.lerp(Vec3::ONE, white).extend(1.0));
                } else if foam > 0.0 {
                    mesh.colors.push(Vec4::from((colour, 1.0)));
                }
            }
        }
        let columns = steps + 1;
        for row in 0..steps {
            for column in 0..steps {
                let a = row * columns + column;
                push_quad(&mut mesh, a, a + 1, a + columns + 1, a + columns);
            }
        }
        mesh
    }
}
