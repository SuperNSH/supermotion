use glam::{Mat4, Vec2, Vec3};

use crate::error::{Error, Result};
use crate::noise::{self, Seed, TABLE_PERIOD, TABLE_SIDE};
use crate::render::camera_basis;
use crate::scene::{Light, LightKind, Object, Scene, check_transform};
use crate::shade::Lighting;

pub(crate) const MAX_STEPS: u32 = 256;
const LIGHT_STEPS: u32 = 4;
const LIGHT_STEP: f32 = 0.2;
pub(crate) const MAX_FIRE_COLORS: usize = 4;
pub(crate) const DEFAULT_FIRE_GLOW: f32 = 4.0;
const LAMP_CELLS: usize = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VolumeKind {
    #[default]
    Cloud,
    Smoke,
    Fire,
}

impl VolumeKind {
    pub(crate) fn albedo(self) -> Vec3 {
        match self {
            VolumeKind::Cloud => Vec3::new(0.9, 0.9, 0.92),
            VolumeKind::Smoke | VolumeKind::Fire => Vec3::new(0.22, 0.22, 0.24),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ramp {
    stops: [Vec3; MAX_FIRE_COLORS],
    count: u32,
}

impl Ramp {
    pub fn new(colors: &[Vec3]) -> Result<Self> {
        if !(1..=MAX_FIRE_COLORS).contains(&colors.len()) {
            return Err(Error::new(format!("colors takes 1 to {MAX_FIRE_COLORS} colors, not {}", colors.len())));
        }
        let mut stops = [Vec3::ZERO; MAX_FIRE_COLORS];
        stops[..colors.len()].copy_from_slice(colors);
        Ok(Self { stops, count: colors.len() as u32 })
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn stops(&self) -> [Vec3; MAX_FIRE_COLORS] {
        self.stops
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn count(&self) -> u32 {
        self.count
    }

    fn at(&self, heat: f32) -> Vec3 {
        let last = self.count - 1;
        let along = heat * last as f32;
        let low = (along as u32).min(last);
        let high = (low + 1).min(last);
        self.stops[low as usize].lerp(self.stops[high as usize], along - low as f32)
    }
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
    pub albedo: Vec3,
    pub ramp: Option<Ramp>,
    pub glow: f32,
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
            albedo: VolumeKind::Cloud.albedo(),
            ramp: None,
            glow: DEFAULT_FIRE_GLOW,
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
        if !(self.glow.is_finite() && self.glow >= 0.0) {
            return fail(format!("glow must be a finite number 0 or above, not {}", self.glow));
        }
        if !self.albedo.is_finite() || self.ramp.is_some_and(|ramp| !ramp.stops.iter().all(|stop| stop.is_finite())) {
            return fail("a color must be finite".to_owned());
        }
        Ok(())
    }

    fn to_world(self) -> Mat4 {
        self.matrix * Mat4::from_scale(self.size * 0.5)
    }

    fn marched(&self, inverse: Mat4, (to_light, light): (Vec3, Vec3), ambient: Vec3) -> Marched {
        let mut next = noise::mulberry32(noise::hash_seed(&Seed::Number(self.seed)));
        Marched {
            kind: self.kind,
            inverse,
            stretch: self.size / self.size.max_element(),
            offset: Vec3::from_array(std::array::from_fn(|_| (next() * TABLE_PERIOD) as f32)),
            to_light,
            light,
            ambient,
            density: self.density,
            time: self.time,
            steps: self.steps,
            albedo: self.albedo,
            ramp: self.ramp,
            glow: self.glow,
        }
    }

    pub(crate) fn lamp(&self) -> Option<Light> {
        let to_world = self.to_world();
        let inverse = to_world.inverse();
        if self.kind != VolumeKind::Fire || self.density <= 0.0 || !inverse.is_finite() {
            return None;
        }
        let fire = self.marched(inverse, (Vec3::Y, Vec3::ZERO), Vec3::ZERO);
        let table = noise::table();
        let grid = LampGrid::new(|q| fire.thickness(table, q));
        let half_sizes = [to_world.x_axis, to_world.y_axis, to_world.z_axis].map(|axis| axis.truncate().length());
        let q_per_world_unit = half_sizes.iter().map(|half| half.recip()).sum::<f32>() / 3.0;
        let cell_volume = to_world.determinant().abs() * LampGrid::CELL.powi(3);
        let depth_per_thickness = fire.extinction() * LampGrid::CELL;
        let (mut power, mut place, mut weight) = (Vec3::ZERO, Vec3::ZERO, 0.0);
        for cell in LampGrid::cells() {
            let thickness = grid.at(cell);
            if thickness <= 0.0 {
                continue;
            }
            let q = LampGrid::center(cell);
            let emitted = fire.glow(table, q, thickness) * (thickness * fire.extinction() * q_per_world_unit);
            let light = emitted * (grid.escape(cell, depth_per_thickness) * cell_volume);
            let bright = light.element_sum();
            power += light;
            place += q * bright;
            weight += bright;
        }
        let intensity = power.max_element();
        (intensity > 0.0 && intensity.is_finite() && weight.is_finite()).then(|| Light {
            kind: LightKind::Point,
            color: power / intensity,
            intensity,
            position: to_world.transform_point3(place / weight),
            cast_shadow: false,
            ..Light::default()
        })
    }
}

struct LampGrid {
    thickness: Vec<f32>,
}

impl LampGrid {
    const CELL: f32 = 2.0 / LAMP_CELLS as f32;

    fn new(thickness: impl Fn(Vec3) -> f32) -> Self {
        Self { thickness: Self::cells().map(|cell| thickness(Self::center(cell))).collect() }
    }

    fn cells() -> impl Iterator<Item = [usize; 3]> {
        (0..LAMP_CELLS.pow(3))
            .map(|index| [index % LAMP_CELLS, index / LAMP_CELLS % LAMP_CELLS, index / (LAMP_CELLS * LAMP_CELLS)])
    }

    fn center(cell: [usize; 3]) -> Vec3 {
        Vec3::from_array(cell.map(|at| (at as f32 + 0.5) * Self::CELL - 1.0))
    }

    fn at(&self, [x, y, z]: [usize; 3]) -> f32 {
        self.thickness[(z * LAMP_CELLS + y) * LAMP_CELLS + x]
    }

    fn escape(&self, cell: [usize; 3], depth_per_thickness: f32) -> f32 {
        let beside = |axis: usize, at: usize| {
            let mut other = cell;
            other[axis] = at;
            self.at(other)
        };
        let own = 0.5 * self.at(cell);
        let out = |covering: f32| (-(own + covering) * depth_per_thickness).exp();
        (0..3)
            .map(|axis| {
                let below: f32 = (0..cell[axis]).map(|at| beside(axis, at)).sum();
                let above: f32 = (cell[axis] + 1..LAMP_CELLS).map(|at| beside(axis, at)).sum();
                out(below) + out(above)
            })
            .sum::<f32>()
            / 6.0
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
    pub(crate) albedo: Vec3,
    pub(crate) ramp: Option<Ramp>,
    pub(crate) glow: f32,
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
            let inverse = volume.to_world().inverse();
            if !inverse.is_finite() {
                return None;
            }
            let sunlight = sun.map_or((Vec3::Y, Vec3::ZERO), |(direction, radiance)| {
                (inverse.transform_vector3(direction).normalize_or(Vec3::Y), radiance / std::f32::consts::PI)
            });
            Some(volume.marched(inverse, sunlight, ambient))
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
    let inv_width = 1.0 / width as f32;
    let inv_height = 1.0 / height as f32;
    let rows = height.div_ceil(threads.clamp(1, height));
    std::thread::scope(|scope| {
        for (band, chunk) in radiance.chunks_mut(rows * width).enumerate() {
            let band_y0 = band * rows;
            let band_rows = chunk.len() / width;
            let band_y1 = (band_y0 + band_rows).saturating_sub(1);
            if !visible.iter().any(|&(_, (_, y0, _, y1))| y0 <= band_y1 && y1 >= band_y0) {
                continue;
            }
            scope.spawn(move || {
                for row_offset in 0..band_rows {
                    let y = band_y0 + row_offset;
                    let mut row_x0 = width;
                    let mut row_x1 = 0usize;
                    let mut row_active = false;
                    for &(_, (x0, y0, x1, y1)) in visible {
                        if y >= y0 && y <= y1 {
                            row_x0 = row_x0.min(x0);
                            row_x1 = row_x1.max(x1);
                            row_active = true;
                        }
                    }
                    if !row_active {
                        continue;
                    }
                    let row_start = row_offset * width;
                    let depth_row = y * width;
                    let v = (y as f32 + 0.5) * inv_height;
                    for x in row_x0..=row_x1 {
                        if !visible.iter().any(|&(_, (x0, y0, x1, y1))| x >= x0 && x <= x1 && y >= y0 && y <= y1) {
                            continue;
                        }
                        let uv = Vec2::new((x as f32 + 0.5) * inv_width, v);
                        let (origin, direction) = rays.through(uv);
                        let cosine = direction.dot(rays.forward);
                        let span = (rays.near / cosine, rays.view_depth(depth[depth_row + x]) / cosine);
                        let pixel = &mut chunk[row_start + x];
                        for &(volume, (x0, y0, x1, y1)) in visible {
                            if x < x0 || x > x1 || y < y0 || y > y1 {
                                continue;
                            }
                            let [r, g, b, a] = volume.march(table, origin, direction, span);
                            if a == 0.0 && r == 0.0 && g == 0.0 && b == 0.0 {
                                continue;
                            }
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
                }
            });
        }
    });
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

const _: () = assert!(TABLE_SIDE.is_power_of_two());
const TABLE_MASK: usize = TABLE_SIDE - 1;
const TABLE_SHIFT: u32 = TABLE_SIDE.trailing_zeros();

fn sample(table: &[f32], point: Vec3) -> f32 {
    let at = point * (TABLE_SIDE as f64 / TABLE_PERIOD) as f32;
    let low = at.floor();
    let part = at - low;
    let x = (low.x as i32 as usize) & TABLE_MASK;
    let y = (low.y as i32 as usize) & TABLE_MASK;
    let z = (low.z as i32 as usize) & TABLE_MASK;
    let x1 = (x + 1) & TABLE_MASK;
    let y1 = (y + 1) & TABLE_MASK;
    let z1 = (z + 1) & TABLE_MASK;
    let z_off = z << (TABLE_SHIFT * 2);
    let z1_off = z1 << (TABLE_SHIFT * 2);
    let y_off = y << TABLE_SHIFT;
    let y1_off = y1 << TABLE_SHIFT;
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let near = mix(
        mix(table[z_off | y_off | x], table[z_off | y_off | x1], part.x),
        mix(table[z_off | y1_off | x], table[z_off | y1_off | x1], part.x),
        part.y,
    );
    let far = mix(
        mix(table[z1_off | y_off | x], table[z1_off | y_off | x1], part.x),
        mix(table[z1_off | y1_off | x], table[z1_off | y1_off | x1], part.x),
        part.y,
    );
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
        match self.kind {
            VolumeKind::Cloud => {
                let radius_sq = q.length_squared();
                if radius_sq >= 1.0 {
                    return 0.0;
                }
                let point = q * self.stretch * 2.0 + self.offset;
                let noise = fbm(table, point - Vec3::new(self.time * 0.25, 0.0, 0.0));
                let radius = radius_sq.sqrt();
                let body = 1.0 - smoothstep(0.3, 1.0, radius);
                (body * 1.4 + noise * 2.0 - 0.5).clamp(0.0, 1.0) * (1.0 - smoothstep(0.75, 1.0, radius))
            }
            VolumeKind::Smoke => {
                let max_xz = q.x.abs().max(q.z.abs());
                let height = q.y * 0.5 + 0.5;
                if max_xz >= 1.0 || height <= 0.0 || height >= 1.0 {
                    return 0.0;
                }
                let sides = 1.0 - smoothstep(0.85, 1.0, max_xz);
                let ends = smoothstep(0.0, 0.08, height) * (1.0 - smoothstep(0.55, 1.0, height));
                let point = q * self.stretch * 2.0 + self.offset;
                let noise = fbm(table, point - Vec3::new(0.0, self.time * 1.2, 0.0));
                let across = Vec2::new(q.x, q.z).length();
                let radius = across / (0.25 + 0.7 * height);
                let body = 1.0 - smoothstep(0.2, 1.2, radius + noise * 1.2);
                body * sides * ends * (0.6 + noise * 1.8).clamp(0.0, 1.0)
            }
            VolumeKind::Fire => {
                let max_xz = q.x.abs().max(q.z.abs());
                let height = q.y * 0.5 + 0.5;
                if max_xz >= 1.0 || height <= 0.0 || height >= 1.0 {
                    return 0.0;
                }
                let sides = 1.0 - smoothstep(0.85, 1.0, max_xz);
                let point = q * self.stretch * 2.0 + self.offset;
                let noise = fbm(table, point - Vec3::new(0.0, self.time * 3.0, 0.0));
                let across = Vec2::new(q.x, q.z).length();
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
        if self.kind == VolumeKind::Fire {
            let heat = (thickness * (1.2 - 0.6 * (q.y * 0.5 + 0.5))).clamp(0.0, 1.0);
            return match self.ramp {
                Some(ramp) => ramp.at(heat) * (heat * self.glow),
                None => {
                    let orange = Vec3::new(4.0 * heat, 1.6 * heat * heat, 0.5 * heat * heat * heat * heat);
                    orange * (self.glow / DEFAULT_FIRE_GLOW)
                }
            };
        }
        let mut shade = 0.0;
        if self.light != Vec3::ZERO {
            for step in 0..LIGHT_STEPS {
                shade += self.thickness(table, q + self.to_light * (LIGHT_STEP * (step as f32 + 0.5)));
            }
        }
        self.albedo * (self.light * (-shade * self.extinction() * LIGHT_STEP).exp() + self.ambient)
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
        let (step_start, step_end_t) = if self.kind == VolumeKind::Cloud {
            let a = along.length_squared();
            let p0 = start + along * from;
            let t_mid = -p0.dot(along) / a;
            let closest = p0 + along * t_mid;
            let d2 = closest.length_squared();
            if d2 >= 1.0 + 1e-5 {
                return [0.0; 4];
            }
            let half_t = ((1.0 + 1e-5 - d2) / a).sqrt();
            let s_enter = from + t_mid - half_t;
            let s_leave = from + t_mid + half_t;
            if s_leave <= from || s_enter >= to {
                return [0.0; 4];
            }
            let first_step = if s_enter > from {
                (((s_enter - from) / stride).floor() as u32).saturating_sub(1)
            } else {
                0
            };
            (first_step, s_leave)
        } else {
            (0, to)
        };
        let per_unit = self.extinction() * along.length();
        let (mut color, mut through) = (Vec3::ZERO, 1.0f32);
        for step in step_start..self.steps {
            let low = from + stride * step as f32;
            let high = (low + stride).min(to);
            if high <= low || low > step_end_t || through < 0.005 {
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

#[cfg(test)]
mod tests {
    use super::*;

    const STEPS: u32 = 64;

    fn flame(size: f32, density: f32, time: f32) -> Volume {
        Volume { kind: VolumeKind::Fire, size: Vec3::splat(size), density, time, steps: STEPS, ..Volume::default() }
    }

    fn lamp_power(volume: &Volume) -> Vec3 {
        let lamp = volume.lamp().expect("a burning fire is a lamp");
        lamp.color * lamp.intensity
    }

    fn pictured_power(volume: &Volume) -> Vec3 {
        const SIDE: usize = 48;
        let fire = volume.marched(volume.to_world().inverse(), (Vec3::Y, Vec3::ZERO), Vec3::ZERO);
        let table = noise::table();
        let across = |at: usize| ((at as f32 + 0.5) / SIDE as f32 - 0.5) * volume.size.x;
        let pixel_area = (volume.size.x / SIDE as f32).powi(2);
        let mut power = Vec3::ZERO;
        for (forward, right, up) in
            [(Vec3::X, Vec3::Y, Vec3::Z), (Vec3::Y, Vec3::Z, Vec3::X), (Vec3::Z, Vec3::X, Vec3::Y)]
        {
            for direction in [forward, -forward] {
                for index in 0..SIDE * SIDE {
                    let beside = right * across(index % SIDE) + up * across(index / SIDE);
                    let origin = beside - direction * volume.size.x;
                    let [r, g, b, _] = fire.march(table, origin, direction, (0.0, volume.size.x * 2.0));
                    power += Vec3::new(r, g, b) * pixel_area / 6.0;
                }
            }
        }
        power
    }

    #[test]
    fn a_fire_lamp_is_as_strong_as_the_picture_of_the_fire() {
        for density in [0.5, 1.0, 3.0] {
            for time in [0.0, 0.4, 1.3] {
                let fire = flame(2.0, density, time);
                let ratio = lamp_power(&fire) / pictured_power(&fire);
                assert!(
                    (ratio - Vec3::ONE).abs().max_element() < 0.25,
                    "density {density}, time {time}: lamp over picture is {ratio}"
                );
            }
        }
    }

    #[test]
    fn a_fire_lamp_grows_with_the_square_of_its_size() {
        let ratio = lamp_power(&flame(2.0, 1.0, 0.0)).x / lamp_power(&flame(0.4, 1.0, 0.0)).x;
        assert!((ratio / 25.0 - 1.0).abs() < 0.01, "{ratio}");
    }

    #[test]
    fn only_a_burning_fire_is_a_lamp() {
        assert!(Volume::default().lamp().is_none());
        assert!(flame(2.0, 0.0, 0.0).lamp().is_none());
        assert!(Volume { glow: 0.0, ..flame(2.0, 1.0, 0.0) }.lamp().is_none());
    }
}
