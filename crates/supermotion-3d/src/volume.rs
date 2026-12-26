use glam::{Mat4, Vec2, Vec3};

use crate::error::{Error, Result};
use crate::noise::{self, Seed, TABLE_PERIOD, TABLE_SIDE};
use crate::render::camera_basis;
use crate::scene::{Object, Scene, check_transform};
use crate::shade::Lighting;

pub(crate) const MAX_STEPS: u32 = 256;
const LIGHT_STEPS: u32 = 4;
const LIGHT_STEP: f32 = 0.2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VolumeKind {
    #[default]
    Cloud,
    Smoke,
    Fire,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub kind: VolumeKind,
    pub matrix: Mat4,
    pub size: Vec3,
    pub density: f32,
    pub seed: u32,
    pub time: f32,
    pub steps: u32,
}

impl Default for Volume {
    fn default() -> Self {
        Self {
            kind: VolumeKind::Cloud,
            matrix: Mat4::IDENTITY,
            size: Vec3::splat(2.0),
            density: 1.0,
            seed: 0,
            time: 0.0,
            steps: 64,
        }
    }
}

impl Volume {
    pub(crate) fn check(&self) -> Result<()> {
        let fail = |message: String| Err(Error::new(format!("Volume3D: {message}")));
        check_transform(&self.matrix).or_else(|error| fail(error.message().to_owned()))?;
        if !(self.size.is_finite() && self.size.min_element() > 0.0) {
            return fail(format!("size must be above 0, not {}", self.size));
        }
        if !(self.density.is_finite() && self.density >= 0.0) {
            return fail(format!("density must be a finite number 0 or above, not {}", self.density));
        }
        if !self.time.is_finite() {
            return fail(format!("time must be a finite number, not {}", self.time));
        }
        if !(1..=MAX_STEPS).contains(&self.steps) {
            return fail(format!("steps must be a whole number from 1 to {MAX_STEPS}, not {}", self.steps));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rays {
    pub(crate) eye: Vec3,
    pub(crate) forward: Vec3,
    pub(crate) right: Vec3,
    pub(crate) up: Vec3,
    pub(crate) ortho: bool,
    pub(crate) near: f32,
    pub(crate) far: f32,
}

impl Rays {
    fn through(&self, uv: Vec2) -> (Vec3, Vec3) {
        let ndc = Vec2::new(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
        let across = self.right * ndc.x + self.up * ndc.y;
        if self.ortho { (self.eye + across, self.forward) } else { (self.eye, (self.forward + across).normalize()) }
    }

    fn view_depth(&self, depth: f32) -> f32 {
        let depth = depth.clamp(0.0, 1.0);
        if self.ortho {
            self.near + depth * (self.far - self.near)
        } else {
            (self.near * self.far) / (self.far - depth * (self.far - self.near)).max(1e-6)
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Marched {
    pub(crate) kind: VolumeKind,
    pub(crate) inverse: Mat4,
    pub(crate) stretch: Vec3,
    pub(crate) offset: Vec3,
    pub(crate) to_light: Vec3,
    pub(crate) light: Vec3,
    pub(crate) ambient: Vec3,
    pub(crate) density: f32,
    pub(crate) time: f32,
    pub(crate) steps: u32,
}

pub(crate) fn prepare(scene: &Scene, aspect: f32) -> Result<(Rays, Vec<Marched>)> {
    let camera = scene.camera;
    let (forward, right, up) = camera_basis(&camera);
    let half = camera.ortho_height.map_or_else(|| (camera.fov_y_degrees.to_radians() * 0.5).tan(), |tall| tall * 0.5);
    let rays = Rays {
        eye: camera.position,
        forward,
        right: right * (half * aspect),
        up: up * half,
        ortho: camera.ortho_height.is_some(),
        near: camera.near,
        far: camera.far,
    };
    let mut volumes: Vec<Volume> = scene
        .objects
        .iter()
        .filter_map(|object| match object {
            Object::Volume(volume) => Some(*volume),
            _ => None,
        })
        .collect();
    if volumes.is_empty() {
        return Ok((rays, Vec::new()));
    }
    volumes.iter().try_for_each(Volume::check)?;
    let distance = |volume: &Volume| volume.matrix.w_axis.truncate().distance_squared(camera.position);
    volumes.sort_by(|a, b| distance(b).total_cmp(&distance(a)));
    let lighting = Lighting::new(
        &scene.lights,
        scene.environment,
        scene.env_map.clone(),
        scene.env_intensity,
        scene.env_rotation,
        Vec::new(),
        Vec::new(),
    )?;
    let sun = lighting.sun();
    let ambient = lighting.fill();
    let marched = volumes
        .iter()
        .filter(|volume| volume.density > 0.0)
        .filter_map(|volume| {
            let inverse = (volume.matrix * Mat4::from_scale(volume.size * 0.5)).inverse();
            if !inverse.is_finite() {
                return None;
            }
            let mut next = noise::mulberry32(noise::hash_seed(&Seed::Number(volume.seed)));
            let offset = Vec3::from_array(std::array::from_fn(|_| (next() * TABLE_PERIOD) as f32));
            let (to_light, light) = sun.map_or((Vec3::Y, Vec3::ZERO), |(direction, radiance)| {
                (inverse.transform_vector3(direction).normalize_or(Vec3::Y), radiance / std::f32::consts::PI)
            });
            Some(Marched {
                kind: volume.kind,
                inverse,
                stretch: volume.size / volume.size.max_element(),
                offset,
                to_light,
                light,
                ambient,
                density: volume.density,
                time: volume.time,
                steps: volume.steps,
            })
        })
        .collect();
    Ok((rays, marched))
}

fn screen_bounds(rays: &Rays, volume: &Marched, width: usize, height: usize) -> Option<(usize, usize, usize, usize)> {
    let full = (0, 0, width - 1, height - 1);
    let to_world = volume.inverse.inverse();
    let right_len2 = rays.right.length_squared();
    let up_len2 = rays.up.length_squared();
    if !to_world.is_finite() || right_len2 <= 0.0 || up_len2 <= 0.0 {
        return Some(full);
    }
    let (mut min_x, mut min_y) = (f32::INFINITY, f32::INFINITY);
    let (mut max_x, mut max_y) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for sx in [-1.0f32, 1.0] {
        for sy in [-1.0f32, 1.0] {
            for sz in [-1.0f32, 1.0] {
                let offset = to_world.transform_point3(Vec3::new(sx, sy, sz)) - rays.eye;
                let z = offset.dot(rays.forward);
                let (ndc_x, ndc_y) = if rays.ortho {
                    (offset.dot(rays.right) / right_len2, offset.dot(rays.up) / up_len2)
                } else {
                    if z <= rays.near.max(1e-4) {
                        return Some(full);
                    }
                    (offset.dot(rays.right) / (right_len2 * z), offset.dot(rays.up) / (up_len2 * z))
                };
                if !ndc_x.is_finite() || !ndc_y.is_finite() {
                    return Some(full);
                }
                let px = (ndc_x * 0.5 + 0.5) * width as f32;
                let py = (0.5 - ndc_y * 0.5) * height as f32;
                min_x = min_x.min(px);
                max_x = max_x.max(px);
                min_y = min_y.min(py);
                max_y = max_y.max(py);
            }
        }
    }
    let pad = 2.0;
    let x0 = (min_x - pad).floor();
    let y0 = (min_y - pad).floor();
    let x1 = (max_x + pad).ceil();
    let y1 = (max_y + pad).ceil();
    if x1 < 0.0 || y1 < 0.0 || x0 >= width as f32 || y0 >= height as f32 {
        return None;
    }
    Some((
        x0.max(0.0) as usize,
        y0.max(0.0) as usize,
        (x1.min((width - 1) as f32)) as usize,
        (y1.min((height - 1) as f32)) as usize,
    ))
}

pub(crate) fn draw(
    radiance: &mut [[f32; 4]],
    depth: &[f32],
    (width, height): (u32, u32),
    (rays, volumes): &(Rays, Vec<Marched>),
    threads: usize,
) {
    let table = noise::table();
    let (width, height) = (width as usize, height as usize);
    if width == 0 || height == 0 {
        return;
    }
    let visible: Vec<(Marched, (usize, usize, usize, usize))> = volumes
        .iter()
        .filter_map(|&volume| screen_bounds(rays, &volume, width, height).map(|bounds| (volume, bounds)))
        .collect();
    if visible.is_empty() {
        return;
    }
    let visible = visible.as_slice();
    let rows = height.div_ceil(threads.clamp(1, height));
    std::thread::scope(|scope| {
        for (band, chunk) in radiance.chunks_mut(rows * width).enumerate() {
            let band_y0 = band * rows;
            let band_y1 = (band_y0 + chunk.len() / width).saturating_sub(1);
            if !visible.iter().any(|&(_, (_, y0, _, y1))| y0 <= band_y1 && y1 >= band_y0) {
                continue;
            }
            scope.spawn(move || {
                for (offset, pixel) in chunk.iter_mut().enumerate() {
                    let index = band_y0 * width + offset;
                    let (x, y) = (index % width, index / width);
                    if !visible.iter().any(|&(_, (x0, y0, x1, y1))| x >= x0 && x <= x1 && y >= y0 && y <= y1) {
                        continue;
                    }
                    let uv = Vec2::new((x as f32 + 0.5) / width as f32, (y as f32 + 0.5) / height as f32);
                    let (origin, direction) = rays.through(uv);
                    let cosine = direction.dot(rays.forward);
                    let span = (rays.near / cosine, rays.view_depth(depth[index]) / cosine);
                    for &(volume, (x0, y0, x1, y1)) in visible {
                        if x < x0 || x > x1 || y < y0 || y > y1 {
                            continue;
                        }
                        let [r, g, b, a] = volume.march(table, origin, direction, span);
                        let behind = 1.0 - a;
                        let under = *pixel;
                        *pixel = [
                            r + under[0] * behind,
                            g + under[1] * behind,
                            b + under[2] * behind,
                            a + under[3] * behind,
                        ];
                    }
                }
            });
        }
    });
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn sample(table: &[f32], point: Vec3) -> f32 {
    let at = point * (TABLE_SIDE as f64 / TABLE_PERIOD) as f32;
    let low = at.floor();
    let part = at - low;
    let wrap = |value: f32| (value as i32).rem_euclid(TABLE_SIDE as i32) as usize;
    let [x, y, z] = [wrap(low.x), wrap(low.y), wrap(low.z)];
    let [x1, y1, z1] = [x, y, z].map(|texel| (texel + 1) % TABLE_SIDE);
    let load = |x: usize, y: usize, z: usize| table[(z * TABLE_SIDE + y) * TABLE_SIDE + x];
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let near = mix(mix(load(x, y, z), load(x1, y, z), part.x), mix(load(x, y1, z), load(x1, y1, z), part.x), part.y);
    let far = mix(mix(load(x, y, z1), load(x1, y, z1), part.x), mix(load(x, y1, z1), load(x1, y1, z1), part.x), part.y);
    mix(near, far, part.z)
}

fn fbm(table: &[f32], point: Vec3) -> f32 {
    (sample(table, point)
        + 0.5 * sample(table, point * 2.0 + Vec3::new(1.7, 9.2, 5.3))
        + 0.25 * sample(table, point * 4.0 + Vec3::new(8.3, 2.8, 4.1)))
        / 1.75
}

impl Marched {
    fn thickness(&self, table: &[f32], q: Vec3) -> f32 {
        if q.abs().max_element() > 1.0 {
            return 0.0;
        }
        let point = q * self.stretch * 2.0 + self.offset;
        let height = q.y * 0.5 + 0.5;
        let across = Vec2::new(q.x, q.z).length();
        let sides = 1.0 - smoothstep(0.85, 1.0, q.x.abs().max(q.z.abs()));
        match self.kind {
            VolumeKind::Cloud => {
                let noise = fbm(table, point - Vec3::new(self.time * 0.25, 0.0, 0.0));
                let radius = q.length();
                let body = 1.0 - smoothstep(0.3, 1.0, radius);
                (body * 1.4 + noise * 2.0 - 0.5).clamp(0.0, 1.0) * (1.0 - smoothstep(0.75, 1.0, radius))
            }
            VolumeKind::Smoke => {
                let noise = fbm(table, point - Vec3::new(0.0, self.time * 1.2, 0.0));
                let radius = across / (0.25 + 0.7 * height);
                let body = 1.0 - smoothstep(0.2, 1.2, radius + noise * 1.2);
                let ends = smoothstep(0.0, 0.08, height) * (1.0 - smoothstep(0.55, 1.0, height));
                body * sides * ends * (0.6 + noise * 1.8).clamp(0.0, 1.0)
            }
            VolumeKind::Fire => {
                let noise = fbm(table, point - Vec3::new(0.0, self.time * 3.0, 0.0));
                let radius = across / (0.75 - 0.6 * height);
                let flame = (1.1 - radius - height * 0.8 + noise * 1.8).clamp(0.0, 1.0);
                flame * sides * smoothstep(0.0, 0.06, height) * (1.0 - smoothstep(0.75, 1.0, height))
            }
        }
    }

    fn extinction(&self) -> f32 {
        self.density
            * match self.kind {
                VolumeKind::Cloud => 5.0,
                VolumeKind::Smoke => 4.0,
                VolumeKind::Fire => 3.0,
            }
    }

    fn glow(&self, table: &[f32], q: Vec3, thickness: f32) -> Vec3 {
        let albedo = match self.kind {
            VolumeKind::Fire => {
                let heat = (thickness * (1.2 - 0.6 * (q.y * 0.5 + 0.5))).clamp(0.0, 1.0);
                return Vec3::new(4.0 * heat, 1.6 * heat * heat, 0.5 * heat * heat * heat * heat);
            }
            VolumeKind::Cloud => Vec3::new(0.9, 0.9, 0.92),
            VolumeKind::Smoke => Vec3::new(0.22, 0.22, 0.24),
        };
        let mut shade = 0.0;
        if self.light != Vec3::ZERO {
            for step in 0..LIGHT_STEPS {
                shade += self.thickness(table, q + self.to_light * (LIGHT_STEP * (step as f32 + 0.5)));
            }
        }
        albedo * (self.light * (-shade * self.extinction() * LIGHT_STEP).exp() + self.ambient)
    }

    fn march(&self, table: &[f32], origin: Vec3, direction: Vec3, (near, far): (f32, f32)) -> [f32; 4] {
        let start = self.inverse.transform_point3(origin);
        let along = self.inverse.transform_vector3(direction);
        let safe = Vec3::select(along.abs().cmplt(Vec3::splat(1e-8)), Vec3::splat(1e-8), along);
        let first = (Vec3::NEG_ONE - start) / safe;
        let second = (Vec3::ONE - start) / safe;
        let enter = first.min(second).max_element();
        let leave = first.max(second).min_element();
        let (from, to) = (enter.max(near), leave.min(far));
        if to <= from {
            return [0.0; 4];
        }
        let stride = (leave - enter) / self.steps as f32;
        let per_unit = self.extinction() * along.length();
        let (mut color, mut through) = (Vec3::ZERO, 1.0f32);
        for step in 0..self.steps {
            let low = from + stride * step as f32;
            let high = (low + stride).min(to);
            if high <= low || through < 0.005 {
                break;
            }
            let q = start + along * ((low + high) * 0.5);
            let thickness = self.thickness(table, q);
            if thickness <= 0.0 {
                continue;
            }
            let pass = (-thickness * per_unit * (high - low)).exp();
            color += self.glow(table, q, thickness) * (through * (1.0 - pass));
            through *= pass;
        }
        let mut alpha = 1.0 - through;
        if self.kind == VolumeKind::Fire {
            alpha = alpha.max(color.max_element().min(1.0));
        }
        [color.x, color.y, color.z, alpha]
    }
}
