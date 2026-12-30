use std::num::NonZero;

use glam::{DMat4, DVec3, Mat4, Vec3};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::cache::mesh_digest;
use crate::noise::noise3d;
use crate::parallel;
use crate::scene::Mesh;

const MAX_PASSES: usize = 4;
const MAX_SPLIT_TRIANGLES: usize = 2_000_000;
const VERTICES_PER_TASK: usize = 4096;
const SIDE_STEP: f64 = 1e-5;
const MIN_SIDE_RATIO: f64 = 1e-9;
const MAX_TWIST_PER_EDGE: f64 = 0.2;
const RING_REACH: f64 = 2.5;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Streaks {
    pub(crate) width: f64,
    pub(crate) seed: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Lattice {
    pub(crate) low: DVec3,
    pub(crate) high: DVec3,
    pub(crate) sides: [usize; 3],
    pub(crate) points: Vec<DVec3>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Deform {
    Bend { at: DVec3, along: DVec3, toward: DVec3, radians: f64, length: f64 },
    Dent { at: DVec3, radius: f64, push: DVec3 },
    Squash { at: DVec3, axis: DVec3, amount: f64 },
    Smear { at: DVec3, along: DVec3, amount: f64, streaks: Option<Streaks> },
    Wave { at: DVec3, radius: f64, width: f64, height: f64 },
    Twist { at: DVec3, axis: DVec3, radians_per_unit: f64 },
    Lattice(Lattice),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Warp {
    pub(crate) matrix: Mat4,
    pub(crate) steps: Vec<Deform>,
}

fn segment_distance(from: DVec3, to: DVec3, point: DVec3) -> f64 {
    let along = to - from;
    let share = ((point - from).dot(along) / along.length_squared().max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
    (from + along * share).distance(point)
}

fn flat(at: DVec3) -> DVec3 {
    DVec3::new(at.x, 0.0, at.z)
}

fn shares(at: f64, cells: usize) -> [(usize, f64); 4] {
    let low = (at.max(0.0) as usize).min(cells - 1);
    let t = at - low as f64;
    let (square, cube) = (t * t, t * t * t);
    let mut shares = if (0.0..=1.0).contains(&t) {
        [
            (2.0 * square - t - cube) / 2.0,
            (2.0 - 5.0 * square + 3.0 * cube) / 2.0,
            (t + 4.0 * square - 3.0 * cube) / 2.0,
            (cube - square) / 2.0,
        ]
    } else {
        [0.0, 1.0 - t, t, 0.0]
    };
    if low == 0 {
        shares[1] += 2.0 * shares[0];
        shares[2] -= shares[0];
        shares[0] = 0.0;
    }
    if low + 1 == cells {
        shares[2] += 2.0 * shares[3];
        shares[1] -= shares[3];
        shares[3] = 0.0;
    }
    let places = [low.saturating_sub(1), low, low + 1, (low + 2).min(cells)];
    std::array::from_fn(|index| (places[index], shares[index]))
}

impl Lattice {
    fn cell(&self) -> DVec3 {
        (self.high - self.low) / DVec3::from_array(self.sides.map(|side| (side - 1) as f64))
    }

    fn apply(&self, point: DVec3) -> DVec3 {
        let cell = self.cell();
        let local = point - self.low;
        let [across, up, deep] = std::array::from_fn(|axis| {
            let cells = self.sides[axis] - 1;
            shares(if cell[axis] > 0.0 { local[axis] / cell[axis] } else { cells as f64 / 2.0 }, cells)
        });
        let [_, rows, layers] = self.sides;
        let mut sum = DVec3::ZERO;
        for (x, x_share) in across {
            for (y, y_share) in up {
                for (z, z_share) in deep {
                    sum += self.points[(x * rows + y) * layers + z] * (x_share * y_share * z_share);
                }
            }
        }
        sum
    }
}

impl Deform {
    fn hash_into(&self, hasher: &mut blake3::Hasher) {
        let mut fields = |tag: u8, vectors: &[DVec3], scalars: &[f64]| {
            hasher.update(&[tag]);
            for value in vectors.iter().flat_map(|v| v.to_array()).chain(scalars.iter().copied()) {
                hasher.update(&value.to_le_bytes());
            }
        };
        match self {
            Self::Bend { at, along, toward, radians, length } => {
                fields(0, &[*at, *along, *toward], &[*radians, *length])
            }
            Self::Dent { at, radius, push } => fields(1, &[*at, *push], &[*radius]),
            Self::Squash { at, axis, amount } => fields(2, &[*at, *axis], &[*amount]),
            Self::Smear { at, along, amount, streaks: None } => fields(3, &[*at, *along], &[*amount]),
            Self::Smear { at, along, amount, streaks: Some(streaks) } => {
                fields(4, &[*at, *along], &[*amount, streaks.width, f64::from(streaks.seed)])
            }
            Self::Wave { at, radius, width, height } => fields(5, &[*at], &[*radius, *width, *height]),
            Self::Twist { at, axis, radians_per_unit } => fields(6, &[*at, *axis], &[*radians_per_unit]),
            Self::Lattice(grid) => {
                fields(7, &[grid.low, grid.high], &grid.sides.map(|n| n as f64));
                for value in grid.points.iter().flat_map(|point| point.to_array()) {
                    hasher.update(&value.to_le_bytes());
                }
            }
        }
    }

    fn is_still(&self) -> bool {
        match self {
            Self::Bend { radians, .. } => *radians == 0.0,
            Self::Dent { push, .. } => *push == DVec3::ZERO,
            Self::Squash { amount, .. } => *amount == 1.0,
            Self::Smear { amount, .. } => *amount == 0.0,
            Self::Wave { height, .. } => *height == 0.0,
            Self::Twist { radians_per_unit, .. } => *radians_per_unit == 0.0,
            Self::Lattice(_) => false,
        }
    }

    fn apply(&self, point: DVec3) -> DVec3 {
        match self {
            Self::Bend { at, along, toward, radians, length } => {
                let local = point - at;
                let (ahead, aside) = (local.dot(*along), local.dot(*toward));
                if ahead <= 0.0 {
                    return point;
                }
                let rest = local - along * ahead - toward * aside;
                let radius = length / radians;
                let turn = ahead.min(*length) / radius;
                let past = (ahead - length).max(0.0);
                let (sin, cos) = libm::sincos(turn);
                let half = libm::sin(turn / 2.0);
                let rise = 2.0 * radius * (half * half);
                at + rest + along * ((radius - aside) * sin + past * cos) + toward * (rise + aside * cos + past * sin)
            }
            Self::Dent { at, radius, push } => {
                let share = (1.0 - point.distance_squared(*at) / (radius * radius)).max(0.0);
                point + push * (share * share)
            }
            Self::Squash { at, axis, amount } => {
                let local = point - at;
                let along = axis * local.dot(*axis);
                at + along * *amount + (local - along) / libm::sqrt(*amount)
            }
            Self::Smear { at, along, amount, streaks } => {
                let local = point - at;
                let ahead = local.dot(*along);
                let pull = streaks.as_ref().map_or(1.0, |streaks| {
                    let across = (local - along * ahead) / streaks.width;
                    (0.5 + noise3d(across.x, across.y, across.z, streaks.seed)).clamp(0.0, 1.0)
                });
                point + along * (ahead.min(0.0) * amount * pull)
            }
            Self::Wave { at, radius, width, height } => {
                let away = (flat(point - at).length() - radius) / width;
                point + DVec3::Y * (height * libm::exp(-away * away))
            }
            Self::Twist { at, axis, radians_per_unit } => {
                let local = point - at;
                let ahead = local.dot(*axis);
                let (sin, cos) = libm::sincos(ahead * radians_per_unit);
                at + local * cos + axis.cross(local) * sin + axis * (ahead * (1.0 - cos))
            }
            Self::Lattice(lattice) => lattice.apply(point),
        }
    }

    fn interior_sample(&self, triangle: [DVec3; 3]) -> Option<DVec3> {
        let (relative, radius, crest) = match self {
            Self::Dent { at, radius, .. } => (triangle.map(|p| p - at), *radius, 0.0),
            Self::Wave { at, radius, width, .. } => {
                (triangle.map(|p| flat(p - at)), radius + width * RING_REACH, *radius)
            }
            _ => return None,
        };
        let [a, b, c] = relative;
        let normal = (b - a).cross(c - a);
        let areas = DVec3::new(b.cross(c).dot(normal), c.cross(a).dot(normal), a.cross(b).dot(normal));
        if areas.min_element() <= 0.0 {
            return None;
        }
        let weights = areas / areas.element_sum();
        let nearest = a * weights.x + b * weights.y + c * weights.z;
        if nearest.length() >= radius || relative.iter().any(|p| p.length() < radius) {
            return None;
        }
        let lengths = DVec3::from_array(relative.map(DVec3::length));
        let far = lengths.max_position();
        let mut end = DVec3::ZERO;
        end[far] = 1.0;
        Some(weights.lerp(end, crest / lengths[far]))
    }

    fn curves(&self, from: DVec3, to: DVec3) -> bool {
        match self {
            Self::Bend { at, along, length, .. } => {
                let ends = [from, to].map(|end| (end - at).dot(*along));
                let outside = ends.iter().all(|end| *end <= 0.0) || ends.iter().all(|end| end >= length);
                !outside && (ends[0] - ends[1]).abs() > length / 16.0
            }
            Self::Dent { at, radius, .. } => {
                from.distance(to) > radius / 6.0 && segment_distance(from, to, *at) < *radius
            }
            Self::Wave { at, radius, width, .. } => {
                let [from, to] = [from, to].map(|end| flat(end - at));
                let reach = width * RING_REACH;
                from.distance(to) > width / 2.0
                    && segment_distance(from, to, DVec3::ZERO) < radius + reach
                    && from.length().max(to.length()) > radius - reach
            }
            Self::Smear { at, along, streaks, .. } => streaks.as_ref().is_some_and(|streaks| {
                let step = to - from;
                let behind = [from, to].iter().any(|end| (end - at).dot(*along) < 0.0);
                behind && (step - along * step.dot(*along)).length() > streaks.width / 2.0
            }),
            Self::Twist { axis, radians_per_unit, .. } => {
                ((to - from).dot(*axis) * radians_per_unit).abs() > MAX_TWIST_PER_EDGE
            }
            Self::Lattice(lattice) => ((to - from).abs() * 2.0).cmpgt(lattice.cell()).any(),
            Self::Squash { .. } => false,
        }
    }
}

pub(crate) struct Route<'a> {
    hops: Vec<(DMat4, &'a [Deform])>,
    back: DMat4,
    feature: f64,
}

impl<'a> Route<'a> {
    pub(crate) fn new(matrix: &Mat4, warps: &'a [Warp]) -> Self {
        let start = matrix.as_dmat4();
        let mut from = start;
        let mut feature = f64::INFINITY;
        let mut hops = Vec::with_capacity(warps.len());
        for warp in warps {
            let to = warp.matrix.as_dmat4();
            let local = to.inverse() * start;
            let stretch =
                [local.x_axis, local.y_axis, local.z_axis].into_iter().map(|v| v.length()).fold(0.0, f64::max);
            for step in &warp.steps {
                let scale = match step {
                    Deform::Bend { length, radians, .. } => length / radians.abs().max(1.0),
                    Deform::Dent { radius, .. } => *radius,
                    Deform::Wave { width, .. } | Deform::Smear { streaks: Some(Streaks { width, .. }), .. } => *width,
                    Deform::Twist { radians_per_unit, .. } => radians_per_unit.abs().recip(),
                    Deform::Lattice(grid) => {
                        grid.cell().to_array().into_iter().filter(|&v| v > 0.0).fold(f64::INFINITY, f64::min)
                    }
                    _ => continue,
                };
                feature = feature.min(scale / stretch);
            }
            hops.push((to.inverse() * from, warp.steps.as_slice()));
            from = to;
        }
        Self { hops, back: start.inverse() * from, feature }
    }

    fn run(&self, point: DVec3) -> DVec3 {
        let mut held = point;
        for (into, steps) in &self.hops {
            held = steps.iter().fold(into.transform_point3(held), |at, step| step.apply(at));
        }
        self.back.transform_point3(held)
    }

    pub(crate) fn place(&self, point: Vec3) -> Vec3 {
        self.run(point.as_dvec3()).as_vec3()
    }

    fn vertex(&self, position: Vec3, normal: Vec3, side: f64) -> (Vec3, Vec3) {
        let at = position.as_dvec3();
        let turned = normal.as_dvec3().try_normalize().and_then(|up| {
            let right = up.any_orthonormal_vector();
            let slope = |way: DVec3| (self.run(at + way * side) - self.run(at - way * side)) / side;
            let (a, b) = (slope(right), slope(up.cross(right)));
            let area = a.cross(b);
            let scale = a.length_squared().max(b.length_squared());
            if area.length() > 1e-8 * scale.max(1.0) { area.try_normalize() } else { None }
        });
        (self.place(position), turned.unwrap_or_default().as_vec3())
    }

    fn refinement(&self, face: [Vec3; 3]) -> ([bool; 3], Option<Vec3>) {
        let mut held = face.map(|p| p.as_dvec3());
        let mut marked = [false; 3];
        for (into, steps) in &self.hops {
            held = held.map(|p| into.transform_point3(p));
            for step in *steps {
                if let Some(weights) = step.interior_sample(held) {
                    return ([true; 3], Some(weights.as_vec3()));
                }
                for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                    marked[i] = marked[i] || step.curves(held[i], held[j]);
                }
                held = held.map(|p| step.apply(p));
            }
        }
        (marked, None)
    }
}

fn add_middle(mesh: &mut Mesh, from: u32, to: u32) -> u32 {
    let (from, to) = (from as usize, to as usize);
    let made = mesh.positions.len() as u32;
    mesh.positions.push((mesh.positions[from] + mesh.positions[to]) * 0.5);
    mesh.normals.push((mesh.normals[from] + mesh.normals[to]).normalize_or(mesh.normals[from]));
    for uvs in [&mut mesh.uvs, &mut mesh.uvs1] {
        if !uvs.is_empty() {
            uvs.push((uvs[from] + uvs[to]) * 0.5);
        }
    }
    if !mesh.colors.is_empty() {
        mesh.colors.push((mesh.colors[from] + mesh.colors[to]) * 0.5);
    }
    made
}

fn add_sample(mesh: &mut Mesh, face: [u32; 3], weights: Vec3) -> u32 {
    let [a, b, c] = face.map(|index| index as usize);
    let Vec3 { x, y, z } = weights;
    let made = mesh.positions.len() as u32;
    let blend = |values: &[Vec3]| values[a] * x + values[b] * y + values[c] * z;
    mesh.positions.push(blend(&mesh.positions));
    mesh.normals.push(blend(&mesh.normals).normalize_or(mesh.normals[a]));
    for uvs in [&mut mesh.uvs, &mut mesh.uvs1] {
        if !uvs.is_empty() {
            uvs.push(uvs[a] * x + uvs[b] * y + uvs[c] * z);
        }
    }
    if !mesh.colors.is_empty() {
        let colors = &mut mesh.colors;
        colors.push(colors[a] * x + colors[b] * y + colors[c] * z);
    }
    made
}

fn split_once(mesh: &mut Mesh, route: &Route<'_>, limit: usize) -> bool {
    let faces = mesh.indices.as_chunks::<3>().0;
    if faces.len() >= limit {
        return false;
    }
    let edges = |[a, b, c]: [u32; 3]| [(a, b), (b, c), (c, a)];
    let position = |index: u32| mesh.positions[index as usize];
    let key = |(a, b)| {
        let [a, b] = [a, b].map(|i| (position(i) + 0.0).to_array().map(f32::to_bits));
        (a.min(b), a.max(b))
    };
    let mut marked = FxHashSet::default();
    let mut samples = FxHashMap::default();
    for (index, &face) in faces.iter().enumerate() {
        let (split, sample) = route.refinement(face.map(position));
        if let Some(weights) = sample {
            samples.insert(index, weights);
        }
        for (edge, split) in edges(face).into_iter().zip(split) {
            if split {
                marked.insert(key(edge));
            }
        }
        if faces.len() + marked.len() + samples.len() * 2 > limit {
            return false;
        }
    }
    if marked.is_empty() {
        return false;
    }
    let mut count = faces.len() + samples.len() * 2;
    let mut masks = Vec::with_capacity(faces.len());
    for &face in faces {
        let mask = edges(face).map(|edge| marked.contains(&key(edge)));
        count += mask.iter().filter(|&&split| split).count();
        if count > limit {
            return false;
        }
        masks.push(mask);
    }
    drop(marked);
    let faces = std::mem::take(&mut mesh.indices);
    let anchors = std::mem::take(&mut mesh.laid_on);
    let mut middles = FxHashMap::default();
    let mut indices: Vec<u32> = Vec::with_capacity(count * 3);
    let mut laid_on = Vec::with_capacity(if anchors.is_empty() { 0 } else { count });
    for (index, &face) in faces.as_chunks::<3>().0.iter().enumerate() {
        let [a, b, c] = face;
        let found: [Option<u32>; 3] = std::array::from_fn(|side| {
            let (from, to) = edges(face)[side];
            let key = (from.min(to), from.max(to));
            masks[index][side].then(|| *middles.entry(key).or_insert_with(|| add_middle(mesh, key.0, key.1)))
        });
        let mut add = |triangles: &[[u32; 3]]| {
            indices.extend(triangles.iter().flatten());
            if let Some(anchor) = anchors.get(index) {
                laid_on.extend(std::iter::repeat_n(*anchor, triangles.len()));
            }
        };
        match found {
            [None, None, None] => add(&[[a, b, c]]),
            [Some(m), None, None] => add(&[[a, m, c], [m, b, c]]),
            [None, Some(m), None] => add(&[[a, b, m], [a, m, c]]),
            [None, None, Some(m)] => add(&[[a, b, m], [m, b, c]]),
            [Some(m), Some(n), None] => add(&[[m, b, n], [a, m, n], [a, n, c]]),
            [None, Some(m), Some(n)] => add(&[[m, c, n], [a, b, m], [a, m, n]]),
            [Some(m), None, Some(n)] => add(&[[a, m, n], [m, b, c], [m, c, n]]),
            [Some(m), Some(n), Some(o)] if samples.contains_key(&index) => {
                let p = add_sample(mesh, face, samples[&index]);
                add(&[[a, m, p], [m, b, p], [b, n, p], [n, c, p], [c, o, p], [o, a, p]]);
            }
            [Some(m), Some(n), Some(o)] => add(&[[a, m, o], [m, b, n], [o, n, c], [m, n, o]]),
        }
    }
    debug_assert_eq!(indices.len(), count * 3);
    mesh.indices = indices;
    mesh.laid_on = laid_on;
    true
}

pub(crate) fn moving(mut warps: Vec<Warp>) -> Vec<Warp> {
    warps.iter_mut().for_each(|warp| warp.steps.retain(|step| !step.is_still()));
    warps.retain(|warp| !warp.steps.is_empty());
    warps
}

pub(crate) fn digest(mesh: &Mesh, matrix: &Mat4, warps: &[Warp]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&mesh_digest(mesh));
    for value in matrix.to_cols_array() {
        hasher.update(&value.to_le_bytes());
    }
    for warp in warps {
        for value in warp.matrix.to_cols_array() {
            hasher.update(&value.to_le_bytes());
        }
        hasher.update(&(warp.steps.len() as u64).to_le_bytes());
        for step in &warp.steps {
            step.hash_into(&mut hasher);
        }
    }
    *hasher.finalize().as_bytes()
}

pub(crate) fn deform(mesh: &Mesh, matrix: &Mat4, warps: &[Warp]) -> Mesh {
    let threads = std::thread::available_parallelism().map_or(1, NonZero::get);
    deform_on(mesh, matrix, warps, threads)
}

fn deform_on(mesh: &Mesh, matrix: &Mat4, warps: &[Warp], threads: usize) -> Mesh {
    let route = Route::new(matrix, warps);
    let mut out = mesh.clone();
    for _ in 0..MAX_PASSES {
        if !split_once(&mut out, &route, MAX_SPLIT_TRIANGLES) {
            break;
        }
    }
    let vertices = out.positions.len();
    let mut steps = vec![route.feature; vertices];
    for &[a, b, c] in out.indices.as_chunks::<3>().0 {
        for (i, j) in [(a, b), (b, c), (c, a)] {
            let [i, j] = [i, j].map(|id| id as usize);
            let length = out.positions[i].as_dvec3().distance(out.positions[j].as_dvec3());
            if length > 0.0 {
                steps[i] = steps[i].min(length);
                steps[j] = steps[j].min(length);
            }
        }
    }
    let moved = parallel::map(vertices.div_ceil(VERTICES_PER_TASK), threads, |task| {
        let first = task * VERTICES_PER_TASK;
        (first..(first + VERTICES_PER_TASK).min(vertices))
            .map(|index| {
                let position = out.positions[index];
                let scale = position.as_dvec3().abs().max_element().max(1.0);
                let step = if steps[index].is_finite() { steps[index] * SIDE_STEP } else { SIDE_STEP };
                route.vertex(position, out.normals[index], step.max(scale * MIN_SIDE_RATIO))
            })
            .collect::<Vec<_>>()
    });
    (out.positions, out.normals) = moved.into_iter().flatten().unzip();
    if out.normals.contains(&Vec3::ZERO) {
        let mut sums = vec![DVec3::ZERO; vertices];
        for face in out.indices.as_chunks::<3>().0 {
            let [a, b, c] = face.map(|i| out.positions[i as usize].as_dvec3());
            let area = (b - a).cross(c - a);
            for &i in face {
                sums[i as usize] += area;
            }
        }
        for (normal, sum) in out.normals.iter_mut().zip(sums) {
            if *normal == Vec3::ZERO {
                *normal = sum.normalize_or(DVec3::Y).as_vec3();
            }
        }
    }
    out.laid_on.iter_mut().for_each(|anchor| *anchor = route.place(*anchor));
    out
}

pub(crate) fn grid_sides(rest: &[Vec3]) -> Option<[usize; 3]> {
    let straight = |stride: usize| {
        let step = *rest.get(stride)? - rest[0];
        let slack = step.length() * 0.01;
        let on_line = |count: usize| {
            let expected = rest[0] + step * count as f32;
            rest.get(count * stride).is_some_and(|at| at.distance(expected) <= slack)
        };
        Some((1..).take_while(|count| on_line(*count)).count() + 1)
    };
    let layers = straight(1)?;
    let rows = straight(layers)?;
    let columns = straight(layers * rows)?;
    (layers.min(rows).min(columns) > 1 && layers * rows * columns == rest.len()).then_some([columns, rows, layers])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::primitive;

    fn even_points(low: DVec3, high: DVec3, sides: [usize; 3]) -> Vec<DVec3> {
        let cells = DVec3::from_array(sides.map(|side| (side - 1) as f64));
        let mut points = Vec::new();
        for x in 0..sides[0] {
            for y in 0..sides[1] {
                for z in 0..sides[2] {
                    points.push(low + (high - low) * DVec3::new(x as f64, y as f64, z as f64) / cells);
                }
            }
        }
        points
    }

    fn one(step: Deform) -> Vec<Warp> {
        vec![Warp { matrix: Mat4::IDENTITY, steps: vec![step] }]
    }

    #[test]
    fn an_even_lattice_moves_no_point_inside_or_outside_its_box() {
        let (low, high) = (DVec3::new(-1.0, 0.0, -2.0), DVec3::new(1.0, 5.0, 3.0));
        for sides in [[2, 2, 2], [3, 4, 5], [4, 6, 4]] {
            let lattice = Lattice { low, high, sides, points: even_points(low, high, sides) };
            for at in even_points(low * 1.5 - 1.0, high * 1.5 + 1.0, [7, 8, 9]) {
                assert!(lattice.apply(at).distance(at) < 1e-9, "{sides:?} moves {at}");
            }
        }
    }

    #[test]
    fn a_lattice_passes_through_its_points_without_a_fold() {
        let (low, high, sides) = (DVec3::ZERO, DVec3::splat(3.0), [4, 4, 4]);
        let mut points = even_points(low, high, sides);
        let lifted = (4 + 1) * 4 + 1;
        points[lifted] += DVec3::Y;
        let lattice = Lattice { low, high, sides, points };
        assert!(lattice.apply(DVec3::ONE).distance(DVec3::new(1.0, 2.0, 1.0)) < 1e-9);
        let step = DVec3::X * 1e-5;
        let slope = |at: DVec3| (lattice.apply(at + step) - lattice.apply(at)) / 1e-5;
        for x in [1.0, 2.0, 3.0] {
            let seam = DVec3::new(x, 1.0, 1.0);
            assert!(slope(seam).distance(slope(seam - step)) < 1e-3, "a fold at {seam}");
        }
    }

    #[test]
    fn the_sides_of_a_turned_grid_are_read_from_its_points() {
        let turn = Mat4::from_rotation_z(0.3) * Mat4::from_rotation_x(-0.8);
        for sides in [[4, 6, 4], [2, 2, 2], [3, 2, 7]] {
            let rest: Vec<Vec3> = even_points(DVec3::ZERO, DVec3::new(12.0, 23.0, 5.0), sides)
                .into_iter()
                .map(|at| turn.transform_point3(at.as_vec3()))
                .collect();
            assert_eq!(grid_sides(&rest), Some(sides));
            assert_eq!(grid_sides(&rest[1..]), None);
        }
        let rope: Vec<Vec3> = (0..8).map(|index| Vec3::X * index as f32).collect();
        assert_eq!(grid_sides(&rope), None);
        assert_eq!(grid_sides(&[]), None);
    }

    #[test]
    fn deformation_keys_include_parameters_and_transforms() {
        let mesh = primitive("plane", &[2.0, 2.0]).unwrap();
        let warp = one(Deform::Dent { at: DVec3::ZERO, radius: 1.0, push: DVec3::Z });
        let key = |steps: &[Warp]| digest(&mesh, &Mat4::IDENTITY, steps);
        let mut moved = warp.clone();
        moved[0].matrix = Mat4::from_translation(Vec3::Y);
        assert_ne!(key(&warp), key(&moved));
        assert_ne!(key(&warp), digest(&mesh, &moved[0].matrix, &warp));
        assert_ne!(key(&warp), key(&one(Deform::Dent { at: DVec3::ZERO, radius: 1.0 + f64::EPSILON, push: DVec3::Z })));
    }

    #[test]
    fn an_interior_ring_samples_its_crest() {
        let mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::Z * 100.0, Vec3::X * 100.0],
            normals: vec![Vec3::Y; 3],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let wave = one(Deform::Wave { at: DVec3::new(17.0, 0.0, 23.0), radius: 1.0, width: 0.01, height: 2.0 });
        let bent = deform_on(&mesh, &Mat4::IDENTITY, &wave, 1);
        assert!(bent.positions.iter().any(|at| at.y > 1.9));
    }

    #[test]
    fn a_split_that_would_exceed_the_budget_changes_nothing() {
        let mesh = primitive("plane", &[4.0, 1.0]).unwrap();
        let twist = one(Deform::Twist { at: DVec3::ZERO, axis: DVec3::X, radians_per_unit: 2.0 });
        let mut held = mesh.clone();
        assert!(!split_once(&mut held, &Route::new(&Mat4::IDENTITY, &twist), 3));
        assert_eq!(held, mesh);
    }

    #[test]
    fn normals_follow_local_detail_far_from_the_origin() {
        let normal = |x: f32| {
            let mut mesh = primitive("plane", &[2.0, 2.0]).unwrap();
            mesh.positions.iter_mut().for_each(|at| at.x += x);
            let at = DVec3::new(f64::from(x) - 0.75, -1.0, 0.0);
            let dent = one(Deform::Dent { at, radius: 0.5, push: DVec3::Z });
            deform_on(&mesh, &Mat4::IDENTITY, &dent, 1).normals[0]
        };
        assert!(normal(0.0).dot(normal(100_000.0)) > 0.9999);
    }

    #[test]
    fn a_singular_derivative_uses_the_deformed_face() {
        let mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::Y, Vec3::new(-0.1, 1.0, 0.0)],
            normals: vec![Vec3::Z; 3],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let bend = one(Deform::Bend {
            at: DVec3::new(-1.0, -1.0, 0.0),
            along: DVec3::X,
            toward: DVec3::Y,
            radians: 2.0,
            length: 2.0,
        });
        let bent = deform_on(&mesh, &Mat4::IDENTITY, &bend, 1);
        assert!(bent.normals[0].dot(Vec3::NEG_Z) > 0.999);
    }

    #[test]
    fn any_number_of_workers_gives_the_same_bytes() {
        let sphere = primitive("sphere", &[1.0]).expect("a sphere");
        let streaks = Some(Streaks { width: 0.05, seed: 7 });
        let smear = one(Deform::Smear { at: DVec3::ZERO, along: DVec3::X, amount: 0.6, streaks });
        let bend = one(Deform::Bend { at: DVec3::NEG_Y, along: DVec3::Y, toward: DVec3::X, radians: 1.2, length: 2.0 });
        let smeared = deform_on(&sphere, &Mat4::IDENTITY, &smear, 1);
        assert!(smeared.positions.len() > VERTICES_PER_TASK, "{} vertices", smeared.positions.len());
        assert_eq!(smeared, deform_on(&sphere, &Mat4::IDENTITY, &smear, 8));
        let bent = deform_on(&smeared, &Mat4::IDENTITY, &bend, 1);
        assert_eq!(bent, deform_on(&smeared, &Mat4::IDENTITY, &bend, 8));
    }

    #[test]
    fn a_step_that_changes_nothing_is_dropped() {
        let (at, axis) = (DVec3::ZERO, DVec3::Y);
        let still = vec![
            Deform::Bend { at, along: axis, toward: DVec3::X, radians: 0.0, length: 1.0 },
            Deform::Dent { at, radius: 1.0, push: DVec3::ZERO },
            Deform::Squash { at, axis, amount: 1.0 },
            Deform::Smear { at, along: axis, amount: 0.0, streaks: None },
            Deform::Wave { at, radius: 1.0, width: 1.0, height: 0.0 },
            Deform::Twist { at, axis, radians_per_unit: 0.0 },
        ];
        assert!(moving(vec![Warp { matrix: Mat4::IDENTITY, steps: still }]).is_empty());
        assert_eq!(moving(one(Deform::Squash { at, axis, amount: 0.5 })).len(), 1);
    }
}
