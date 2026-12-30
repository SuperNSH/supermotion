use std::num::NonZero;

use glam::{DMat4, DVec3, Mat4, Vec3};
use rustc_hash::FxHashMap;

use crate::cache::mesh_digest;
use crate::noise::noise3d;
use crate::parallel;
use crate::scene::Mesh;

const MAX_PASSES: usize = 4;
const MAX_SPLIT_TRIANGLES: usize = 2_000_000;
const VERTICES_PER_TASK: usize = 4096;
const SIDE_STEP: f64 = 1e-5;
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
                let (sin, cos) = turn.sin_cos();
                let rise = 2.0 * radius * (turn / 2.0).sin().powi(2);
                at + rest + along * ((radius - aside) * sin + past * cos) + toward * (rise + aside * cos + past * sin)
            }
            Self::Dent { at, radius, push } => {
                let share = (1.0 - point.distance_squared(*at) / (radius * radius)).max(0.0);
                point + push * (share * share)
            }
            Self::Squash { at, axis, amount } => {
                let local = point - at;
                let along = axis * local.dot(*axis);
                at + along * *amount + (local - along) / amount.sqrt()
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
                point + DVec3::Y * (height * (-away * away).exp())
            }
            Self::Twist { at, axis, radians_per_unit } => {
                let local = point - at;
                let ahead = local.dot(*axis);
                let (sin, cos) = (ahead * radians_per_unit).sin_cos();
                at + local * cos + axis.cross(local) * sin + axis * (ahead * (1.0 - cos))
            }
            Self::Lattice(lattice) => lattice.apply(point),
        }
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
}

impl<'a> Route<'a> {
    pub(crate) fn new(matrix: &Mat4, warps: &'a [Warp]) -> Self {
        let start = matrix.as_dmat4();
        let mut from = start;
        let mut hops = Vec::with_capacity(warps.len());
        for warp in warps {
            let to = warp.matrix.as_dmat4();
            hops.push((to.inverse() * from, warp.steps.as_slice()));
            from = to;
        }
        Self { hops, back: start.inverse() * from }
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
            slope(right).cross(slope(up.cross(right))).try_normalize()
        });
        (self.place(position), turned.map_or(normal, |normal| normal.as_vec3()))
    }

    fn curves(&self, from: Vec3, to: Vec3) -> bool {
        let ends = if from.to_array() > to.to_array() { [to, from] } else { [from, to] };
        let mut held = ends.map(|end| end.as_dvec3());
        for (into, steps) in &self.hops {
            held = held.map(|end| into.transform_point3(end));
            for step in *steps {
                if step.curves(held[0], held[1]) {
                    return true;
                }
                held = held.map(|end| step.apply(end));
            }
        }
        false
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

fn split_once(mesh: &mut Mesh, route: &Route<'_>) -> bool {
    let faces = std::mem::take(&mut mesh.indices);
    let anchors = std::mem::take(&mut mesh.laid_on);
    let mut middles: FxHashMap<(u32, u32), Option<u32>> = FxHashMap::default();
    let mut indices: Vec<u32> = Vec::with_capacity(faces.len());
    let mut laid_on = Vec::with_capacity(anchors.len());
    for (index, &[a, b, c]) in faces.as_chunks::<3>().0.iter().enumerate() {
        let found = [(a, b), (b, c), (c, a)].map(|(from, to)| {
            let key = (from.min(to), from.max(to));
            if let Some(held) = middles.get(&key) {
                return *held;
            }
            let long = route.curves(mesh.positions[from as usize], mesh.positions[to as usize]);
            let middle = long.then(|| add_middle(mesh, key.0, key.1));
            middles.insert(key, middle);
            middle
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
            [Some(m), Some(n), Some(o)] => add(&[[a, m, o], [m, b, n], [o, n, c], [m, n, o]]),
        }
    }
    let grew = indices.len() > faces.len();
    mesh.indices = indices;
    mesh.laid_on = laid_on;
    grew
}

pub(crate) fn moving(mut warps: Vec<Warp>) -> Vec<Warp> {
    warps.iter_mut().for_each(|warp| warp.steps.retain(|step| !step.is_still()));
    warps.retain(|warp| !warp.steps.is_empty());
    warps
}

pub(crate) fn digest(mesh: &Mesh, matrix: &Mat4, warps: &[Warp]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&mesh_digest(mesh));
    hasher.update(format!("{matrix:?}{warps:?}").as_bytes());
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
        if out.triangle_count() > MAX_SPLIT_TRIANGLES || !split_once(&mut out, &route) {
            break;
        }
    }
    let reach = out.positions.iter().fold(0.0f32, |most, at| most.max(at.abs().max_element()));
    let side = f64::from(reach.max(1e-6)) * SIDE_STEP;
    let vertices = out.positions.len();
    let moved = parallel::map(vertices.div_ceil(VERTICES_PER_TASK), threads, |task| {
        let first = task * VERTICES_PER_TASK;
        (first..(first + VERTICES_PER_TASK).min(vertices))
            .map(|index| route.vertex(out.positions[index], out.normals[index], side))
            .collect::<Vec<_>>()
    });
    (out.positions, out.normals) = moved.into_iter().flatten().unzip();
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
