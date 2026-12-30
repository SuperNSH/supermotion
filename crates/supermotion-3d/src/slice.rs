use glam::{DVec3, Mat4, Vec2, Vec3, Vec4};
use i_triangle::float::triangulator::Triangulator;
use i_triangle::i_overlay::core::{fill_rule::FillRule, solver::Solver};
use i_triangle::int::validation::Validation;
use rustc_hash::FxHashMap;

use crate::cache::mesh_digest;
use crate::scene::Mesh;

const WELD: f32 = 1e-4;
const BALL_FACES: usize = 96;
const CYLINDER_SIDES: usize = 32;
const GOLDEN_ANGLE: f64 = 2.399_963_229_728_653;
const HULL_REACH: f64 = 1e4;
const HULL_SLACK: f64 = 1e-7;
const HULL_DEPTH: f64 = 1e-6;
const HULL_PAD: f64 = 1e-5;
const MIN_MITER: f32 = 0.3;
const SNAP_STEPS: f32 = 65536.0;
const SAME_PLANE_TURN: f32 = 2e-6;
const SAME_PLANE_GAP: f32 = 1e-5;
const SETTLED_GAP: f32 = 4e-5;

type PointKey = [u32; 3];

#[derive(Clone, Copy)]
struct Span {
    low: Vec3,
    high: Vec3,
}

impl Span {
    const EMPTY: Self = Self { low: Vec3::INFINITY, high: Vec3::NEG_INFINITY };
    const EVERYWHERE: Self = Self { low: Vec3::NEG_INFINITY, high: Vec3::INFINITY };

    fn of(points: impl Iterator<Item = Vec3>) -> Self {
        points.fold(Self::EMPTY, |held, at| Self { low: held.low.min(at), high: held.high.max(at) })
    }

    fn misses(&self, other: &Self) -> bool {
        self.high.cmplt(other.low).any() || self.low.cmpgt(other.high).any()
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Corner {
    at: Vec3,
    normal: Vec3,
    uv: Vec2,
    uv1: Vec2,
    color: Vec4,
}

impl Corner {
    fn mix(&self, other: &Self, share: f32) -> Self {
        Self {
            at: self.at.lerp(other.at, share),
            normal: self.normal.lerp(other.normal, share),
            uv: self.uv.lerp(other.uv, share),
            uv1: self.uv1.lerp(other.uv1, share),
            color: self.color.lerp(other.color, share),
        }
    }

    fn bits(&self) -> [u32; 14] {
        let (at, normal, uv, uv1, color) = (self.at, self.normal, self.uv, self.uv1, self.color);
        [at.x, at.y, at.z, normal.x, normal.y, normal.z, uv.x, uv.y, uv1.x, uv1.y, color.x, color.y, color.z, color.w]
            .map(|value| (value + 0.0).to_bits())
    }
}

pub(crate) struct Tool {
    pub(crate) planes: Vec<Vec4>,
    pub(crate) keep: bool,
}

impl Tool {
    pub(crate) fn moved(&self, into_tool: &Mat4) -> Self {
        let back = into_tool.transpose();
        let planes = self.planes.iter().map(|plane| {
            let plane = back * *plane;
            plane / plane.truncate().length()
        });
        Self { planes: planes.collect(), keep: self.keep }
    }
}

pub(crate) struct Fill {
    pub(crate) thickness: f32,
    pub(crate) close: bool,
    pub(crate) repeats: Vec3,
}

pub(crate) struct Cut {
    pub(crate) skin: Mesh,
    pub(crate) caps: Mesh,
}

fn facing(normal: Vec3, through: Vec3) -> Vec4 {
    normal.extend(-normal.dot(through))
}

pub(crate) fn ball(center: Vec3, radius: f32) -> Vec<Vec4> {
    (0..BALL_FACES)
        .map(|index| {
            let up = 1.0 - (2 * index + 1) as f64 / BALL_FACES as f64;
            let around = (1.0 - up * up).sqrt();
            let (sin, cos) = (index as f64 * GOLDEN_ANGLE).sin_cos();
            let normal = DVec3::new(around * cos, up, around * sin).as_vec3().normalize();
            facing(normal, center + normal * radius)
        })
        .collect()
}

pub(crate) fn cylinder(from: Vec3, to: Vec3, radius: f32) -> Option<Vec<Vec4>> {
    let axis = (to - from).try_normalize()?;
    let (right, up) = axis.any_orthonormal_pair();
    let sides = (0..CYLINDER_SIDES).map(|index| {
        let (sin, cos) = (index as f64 * std::f64::consts::TAU / CYLINDER_SIDES as f64).sin_cos();
        let normal = (right * cos as f32 + up * sin as f32).normalize();
        facing(normal, from + normal * radius)
    });
    Some(sides.chain([facing(axis, to), facing(-axis, from)]).collect())
}

pub(crate) fn block(size: Vec3, matrix: &Mat4) -> Vec<Vec4> {
    [Vec3::X, Vec3::Y, Vec3::Z]
        .into_iter()
        .flat_map(|axis| [axis, -axis])
        .map(|way| facing(matrix.transform_vector3(way).normalize(), matrix.transform_point3(way * size * 0.5)))
        .collect()
}

pub(crate) fn wedge(from_degrees: f64, to_degrees: f64, axis: usize, at: Vec3) -> Vec<Vec4> {
    let across = |degrees: f64| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let mut normal = Vec3::ZERO;
        normal[(axis + 1) % 3] = sin as f32;
        normal[(axis + 2) % 3] = -cos as f32;
        normal
    };
    let start = facing(across(from_degrees), at);
    if to_degrees - from_degrees == 180.0 { vec![start] } else { vec![start, facing(-across(to_degrees), at)] }
}

#[derive(Clone)]
struct Hull {
    bounds: Span,
    faces: Vec<Option<Span>>,
}

pub(crate) fn below(polygon: Vec<DVec3>, (normal, offset): (DVec3, f64), slack: f64) -> Vec<DVec3> {
    let height = |at: DVec3| normal.dot(at) + offset - slack;
    if polygon.iter().all(|at| height(*at) <= 0.0) {
        return polygon;
    }
    let mut out = Vec::with_capacity(polygon.len() + 1);
    for (index, &here) in polygon.iter().enumerate() {
        let there = polygon[(index + 1) % polygon.len()];
        let (from, to) = (height(here), height(there));
        if from <= 0.0 {
            out.push(here);
        }
        if (from <= 0.0) != (to <= 0.0) {
            out.push(here.lerp(there, from / (from - to)));
        }
    }
    out
}

impl Hull {
    fn unknown(planes: usize) -> Self {
        Self { bounds: Span::EVERYWHERE, faces: vec![Some(Span::EVERYWHERE); planes] }
    }

    fn of(planes: &[Vec4]) -> Option<Self> {
        let far = planes.iter().fold(1e-3f64, |most, plane| most.max(f64::from(plane.w).abs()));
        let reach = far * HULL_REACH;
        let walls = [DVec3::X, DVec3::Y, DVec3::Z].into_iter().flat_map(|axis| [(axis, -reach), (-axis, -reach)]);
        let tool = planes.iter().map(|plane| (plane.truncate().as_dvec3(), f64::from(plane.w)));
        let sides: Vec<(DVec3, f64)> = tool.chain(walls).collect();
        let mut corners: Vec<DVec3> = Vec::new();
        let mut faces = Vec::with_capacity(sides.len());
        for (index, &(normal, offset)) in sides.iter().enumerate() {
            let (right, up) = normal.any_orthonormal_pair();
            let square = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
            let mut face = square.map(|(x, y)| (right * x + up * y) * (reach * 4.0) - normal * offset).to_vec();
            for (other, side) in sides.iter().enumerate() {
                if other != index {
                    face = below(face, *side, far * HULL_SLACK);
                }
            }
            faces.push((!face.is_empty()).then(|| {
                let open = face.iter().any(|at| at.abs().max_element() > reach * 0.999);
                let pad = Vec3::splat((far * HULL_PAD) as f32);
                let span = Span::of(face.iter().map(|at| at.as_vec3()));
                if open { Span::EVERYWHERE } else { Span { low: span.low - pad, high: span.high + pad } }
            }));
            corners.append(&mut face);
        }
        if corners.is_empty() {
            return None;
        }
        let middle = corners.iter().sum::<DVec3>() / corners.len() as f64;
        if sides.iter().any(|(normal, offset)| normal.dot(middle) + offset > -far * HULL_DEPTH) {
            return None;
        }
        faces.truncate(planes.len());
        let bounds = Span::of(faces.iter().flatten().flat_map(|face| [face.low, face.high]));
        Some(Self { bounds, faces })
    }
}

pub(crate) fn has_volume(planes: &[Vec4]) -> bool {
    Hull::of(planes).is_some()
}

fn snapped(value: f32, largest: f32) -> f32 {
    let step = f32::from_bits(largest.to_bits() & 0x7f80_0000) / SNAP_STEPS;
    if step > 0.0 { (value / step).round() * step } else { value }
}

pub(crate) fn into_object(object: &Mat4, part: &Mat4, mesh: &Mesh) -> Mat4 {
    if object == part {
        return Mat4::IDENTITY;
    }
    let mut held = (object.as_dmat4().inverse() * part.as_dmat4()).as_mat4().to_cols_array();
    let largest = |values: &[f32]| values.iter().fold(0.0f32, |most, value| most.max(value.abs()));
    let turn = largest(&held[..12]);
    let reach = mesh.positions.iter().fold(0.0f32, |most, at| most.max(at.abs().max_element()));
    let far = largest(&held[12..15]).max(turn * reach);
    for (index, value) in held.iter_mut().enumerate() {
        if index % 4 != 3 {
            *value = snapped(*value, if index < 12 { turn } else { far });
        }
    }
    Mat4::from_cols_array(&held)
}

pub(crate) fn stretch(matrix: &Mat4) -> Vec3 {
    Vec3::from_array([matrix.x_axis, matrix.y_axis, matrix.z_axis].map(|axis| {
        let length = axis.truncate().length();
        snapped(length, length)
    }))
}

pub(crate) fn digest(mesh: &Mesh, tools: &[Tool], fill: Option<&Fill>) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&mesh_digest(mesh));
    for tool in tools {
        hasher.update(&[u8::from(tool.keep)]);
        hasher.update(&(tool.planes.len() as u64).to_le_bytes());
        for value in tool.planes.iter().flat_map(|plane| plane.to_array()) {
            hasher.update(&value.to_le_bytes());
        }
    }
    if let Some(fill) = fill {
        hasher.update(&[1 + u8::from(fill.close)]);
        for value in [fill.thickness, fill.repeats.x, fill.repeats.y, fill.repeats.z] {
            hasher.update(&value.to_le_bytes());
        }
    }
    *hasher.finalize().as_bytes()
}

fn height(plane: &Vec4, at: Vec3) -> f32 {
    plane.truncate().dot(at) + plane.w
}

fn meeting(from: Vec3, to: Vec3, plane: &Vec4) -> (bool, f32) {
    let swapped = from.to_array() > to.to_array();
    let (from, to) = if swapped { (to, from) } else { (from, to) };
    let (start, end) = (height(plane, from), height(plane, to));
    (swapped, start / (start - end))
}

fn split(polygon: &[Corner], plane: &Vec4) -> (Vec<Corner>, Vec<Corner>) {
    let (mut below, mut above) = (Vec::with_capacity(polygon.len() + 1), Vec::new());
    for (index, corner) in polygon.iter().enumerate() {
        let next = &polygon[(index + 1) % polygon.len()];
        let (here, there) = (height(plane, corner.at) <= 0.0, height(plane, next.at) <= 0.0);
        if here {
            below.push(*corner);
        } else {
            above.push(*corner);
        }
        if here != there {
            let (swapped, share) = meeting(corner.at, next.at, plane);
            let point = if swapped { next.mix(corner, share) } else { corner.mix(next, share) };
            below.push(point);
            above.push(point);
        }
    }
    (below, above)
}

fn inside<'a>(polygon: Vec<Corner>, planes: impl Iterator<Item = &'a Vec4>) -> Vec<Corner> {
    let mut left = polygon;
    for plane in planes {
        if left.iter().any(|corner| height(plane, corner.at) > 0.0) {
            left = split(&left, plane).0;
        }
        if left.len() < 3 {
            return Vec::new();
        }
    }
    left
}

fn outside(polygon: Vec<Corner>, planes: &[Vec4]) -> Vec<Vec<Corner>> {
    let mut out = Vec::new();
    let mut left = polygon.clone();
    for plane in planes {
        if left.iter().any(|corner| height(plane, corner.at) > 0.0) {
            let (below, above) = split(&left, plane);
            if above.len() > 2 {
                out.push(above);
            }
            left = below;
        }
        if left.len() < 3 {
            return vec![polygon];
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Within,
    Beyond,
    Across,
}

#[derive(Clone)]
struct Blade {
    planes: Vec<Vec4>,
    keep: bool,
    hull: Hull,
}

impl Blade {
    fn of(tool: &Tool) -> Self {
        let hull = Hull::of(&tool.planes).unwrap_or_else(|| Hull::unknown(tool.planes.len()));
        Self { planes: tool.planes.clone(), keep: tool.keep, hull }
    }

    fn settled(&self, cap: &Vec4, later: bool, reach: f32) -> Self {
        let mut blade = self.clone();
        for plane in &mut blade.planes {
            let turn = plane.truncate().dot(cap.truncate()).signum();
            let apart = *plane - *cap * turn;
            if apart.truncate().length() < SAME_PLANE_TURN && apart.w.abs() < SAME_PLANE_GAP * reach {
                let beyond = turn > 0.0 && (self.keep || later);
                plane.w += if beyond { SETTLED_GAP } else { -SETTLED_GAP } * reach;
            }
        }
        blade
    }

    fn side(&self, polygon: &[Corner]) -> Side {
        if self.hull.bounds.misses(&Span::of(polygon.iter().map(|corner| corner.at))) {
            return Side::Beyond;
        }
        let mut side = Side::Within;
        for plane in &self.planes {
            let past = polygon.iter().filter(|corner| height(plane, corner.at) > 0.0).count();
            if past == polygon.len() {
                return Side::Beyond;
            }
            if past > 0 {
                side = Side::Across;
            }
        }
        side
    }

    fn leaves_whole(&self, polygon: &[Corner]) -> bool {
        self.side(polygon) == if self.keep { Side::Within } else { Side::Beyond }
    }

    fn apply(&self, polygon: Vec<Corner>) -> Vec<Vec<Corner>> {
        match (self.side(&polygon), self.keep) {
            (Side::Within, true) | (Side::Beyond, false) => vec![polygon],
            (Side::Beyond, true) | (Side::Within, false) => Vec::new(),
            (Side::Across, true) => {
                Some(inside(polygon, self.planes.iter())).filter(|left| left.len() > 2).into_iter().collect()
            }
            (Side::Across, false) => outside(polygon, &self.planes),
        }
    }
}

fn trimmed(polygon: Vec<Corner>, blades: &[Blade]) -> Vec<Vec<Corner>> {
    blades.iter().fold(vec![polygon], |held, blade| held.into_iter().flat_map(|polygon| blade.apply(polygon)).collect())
}

#[derive(Default)]
struct Builder {
    mesh: Mesh,
    welded: FxHashMap<[u32; 14], u32>,
    kept: FxHashMap<u32, u32>,
}

impl Builder {
    fn push(&mut self, corner: &Corner) -> u32 {
        self.mesh.positions.push(corner.at);
        self.mesh.normals.push(corner.normal);
        self.mesh.uvs.push(corner.uv);
        self.mesh.uvs1.push(corner.uv1);
        self.mesh.colors.push(corner.color);
        self.mesh.positions.len() as u32 - 1
    }

    fn keep(&mut self, face: [u32; 3], corners: &[Corner; 3], anchor: Option<Vec3>) {
        for (index, corner) in face.iter().zip(corners) {
            let id = match self.kept.get(index) {
                Some(id) => *id,
                None => {
                    let id = self.push(corner);
                    self.kept.insert(*index, id);
                    id
                }
            };
            self.mesh.indices.push(id);
        }
        self.mesh.laid_on.extend(anchor);
    }

    fn add(&mut self, polygon: &[Corner], anchor: Option<Vec3>) {
        let mut ids: Vec<u32> = Vec::with_capacity(polygon.len());
        for corner in polygon {
            let corner = Corner { normal: corner.normal.normalize_or(Vec3::Y), ..*corner };
            let key = corner.bits();
            let id = match self.welded.get(&key) {
                Some(id) => *id,
                None => {
                    let id = self.push(&corner);
                    self.welded.insert(key, id);
                    id
                }
            };
            if ids.last() != Some(&id) {
                ids.push(id);
            }
        }
        if ids.len() > 1 && ids.first() == ids.last() {
            ids.pop();
        }
        for index in 1..ids.len().saturating_sub(1) {
            self.mesh.indices.extend([ids[0], ids[index], ids[index + 1]]);
            self.mesh.laid_on.extend(anchor);
        }
    }

    fn done(self, like: &Mesh) -> Mesh {
        let mut mesh = self.mesh;
        if like.uvs.is_empty() {
            mesh.uvs.clear();
        }
        if like.uvs1.is_empty() {
            mesh.uvs1.clear();
        }
        if like.colors.is_empty() {
            mesh.colors.clear();
        }
        mesh
    }
}

fn root_of(roots: &mut [u32], mut at: u32) -> u32 {
    while roots[at as usize] != at {
        let above = roots[roots[at as usize] as usize];
        roots[at as usize] = above;
        at = above;
    }
    at
}

struct Shells {
    places: Vec<Vec3>,
    faces: Vec<[u32; 3]>,
    open: Vec<bool>,
}

impl Shells {
    fn of(mesh: &Mesh) -> Self {
        let (welded, places) = weld(&mesh.positions);
        let faces: Vec<[u32; 3]> =
            mesh.indices.as_chunks::<3>().0.iter().map(|face| face.map(|index| welded[index as usize])).collect();
        let mut roots: Vec<u32> = (0..places.len() as u32).collect();
        let mut edges: FxHashMap<(u32, u32), i32> = FxHashMap::default();
        for &[a, b, c] in faces.iter().filter(|face| !is_line(face)) {
            for (from, to) in [(a, b), (b, c), (c, a)] {
                let (one, other) = (root_of(&mut roots, from), root_of(&mut roots, to));
                roots[one.max(other) as usize] = one.min(other);
                *edges.entry((from.min(to), from.max(to))).or_default() += if from < to { 1 } else { -1 };
            }
        }
        let mut loose = vec![false; places.len()];
        for (&(from, _), &sum) in &edges {
            if sum != 0 {
                loose[root_of(&mut roots, from) as usize] = true;
            }
        }
        let open = faces.iter().map(|face| loose[root_of(&mut roots, face[0]) as usize]).collect();
        Self { places, faces, open }
    }

    fn corners(&self, face: &[u32; 3]) -> [Vec3; 3] {
        face.map(|index| self.places[index as usize])
    }
}

fn is_line(face: &[u32; 3]) -> bool {
    face[0] == face[1] || face[1] == face[2] || face[2] == face[0]
}

fn weld(positions: &[Vec3]) -> (Vec<u32>, Vec<Vec3>) {
    let span = Span::of(positions.iter().copied());
    let near = f64::from((span.high - span.low).length() * WELD).clamp(1e-12, f64::from(WELD));
    let mut places: Vec<Vec3> = Vec::new();
    let mut earlier: Vec<Option<u32>> = Vec::new();
    let mut cells: FxHashMap<[i64; 3], u32> = FxHashMap::default();
    let welded = positions.iter().map(|&at| {
        let cell = at.to_array().map(|value| f64::from(value) / (near * 2.0));
        let first = cell.map(|value| (value - 0.5).floor() as i64);
        for corner in 0..8i64 {
            let place = [first[0] + (corner >> 2), first[1] + ((corner >> 1) & 1), first[2] + (corner & 1)];
            let mut found = cells.get(&place).copied();
            while let Some(id) = found {
                if f64::from(places[id as usize].distance(at)) <= near {
                    return id;
                }
                found = earlier[id as usize];
            }
        }
        let id = places.len() as u32;
        places.push(at);
        earlier.push(cells.insert(cell.map(|value| value.floor() as i64), id));
        id
    });
    let welded: Vec<u32> = welded.collect();
    (welded, places)
}

fn backing(shells: &Shells, fill: &Fill) -> Vec<[Corner; 3]> {
    let faces: Vec<[u32; 3]> = shells
        .faces
        .iter()
        .zip(&shells.open)
        .filter(|(face, open)| **open && !is_line(face))
        .map(|(face, _)| *face)
        .collect();
    let normals: Vec<Vec3> = faces
        .iter()
        .map(|face| {
            let [a, b, c] = shells.corners(face);
            (b - a).cross(c - a).normalize_or_zero()
        })
        .collect();
    let mut inward = vec![Vec3::ZERO; shells.places.len()];
    let mut edges: FxHashMap<(u32, u32), i32> = FxHashMap::default();
    for (&[a, b, c], normal) in faces.iter().zip(&normals) {
        for (from, to) in [(a, b), (b, c), (c, a)] {
            let sum = &mut inward[from as usize];
            if *sum == Vec3::ZERO || sum.dot(*normal) < 0.999 * sum.length().min(1.0) {
                *sum += *normal;
            }
            *edges.entry((from, to)).or_default() += 1;
            *edges.entry((to, from)).or_default() -= 1;
        }
    }
    inward.iter_mut().for_each(|sum| *sum = sum.normalize_or_zero());
    let mut slant = vec![1.0f32; shells.places.len()];
    for (face, normal) in faces.iter().zip(&normals) {
        for &index in face {
            let held = &mut slant[index as usize];
            *held = held.min(inward[index as usize].dot(*normal));
        }
    }
    let deep: Vec<Vec3> = (shells.places.iter().zip(&inward).zip(&slant))
        .map(|((&at, &way), &slant)| at - way * (fill.thickness / slant.max(MIN_MITER)))
        .collect();
    let mut out = Vec::with_capacity(faces.len());
    let mut add = |corners: [Vec3; 3]| {
        let [a, b, c] = corners;
        let normal = (b - a).cross(c - a).normalize_or(Vec3::Y);
        let away = normal.abs();
        out.push(corners.map(|at| {
            let local = at * fill.repeats;
            let uv = if away.x > away.y && away.x > away.z {
                Vec2::new(local.z, local.y)
            } else if away.y > away.z {
                Vec2::new(local.x, local.z)
            } else {
                Vec2::new(local.x, local.y)
            };
            Corner { at, normal, uv, uv1: Vec2::ZERO, color: Vec4::ONE }
        }));
    };
    for &[a, b, c] in &faces {
        let behind = [c, b, a].map(|index| deep[index as usize]);
        add(behind);
        for (from, to) in [(a, b), (b, c), (c, a)] {
            if edges[&(from, to)] > 0 {
                let [start, end] = [from, to].map(|index| shells.places[index as usize]);
                add([end, start, deep[from as usize]]);
                add([end, deep[from as usize], deep[to as usize]]);
            }
        }
    }
    out
}

fn key_of(at: Vec3) -> PointKey {
    (at + 0.0).to_array().map(f32::to_bits)
}

fn section(solid: &[[Vec3; 3]], plane: &Vec4, [right, up]: [Vec3; 2], close: bool) -> Vec<Vec<[f32; 2]>> {
    let mut next: FxHashMap<PointKey, Vec<Vec3>> = FxHashMap::default();
    let mut surplus: FxHashMap<PointKey, i32> = FxHashMap::default();
    let mut starts = Vec::new();
    for triangle in solid {
        let below = triangle.map(|at| height(plane, at) <= 0.0);
        if below == [true; 3] || below == [false; 3] {
            continue;
        }
        let (mut leave, mut enter) = (None, None);
        for index in 0..3 {
            let other = (index + 1) % 3;
            if below[index] == below[other] {
                continue;
            }
            let (from, to) = (triangle[index], triangle[other]);
            let (swapped, share) = meeting(from, to, plane);
            let point = if swapped { to.lerp(from, share) } else { from.lerp(to, share) };
            if below[index] {
                leave = Some(point);
            } else {
                enter = Some(point);
            }
        }
        if let (Some(from), Some(to)) = (leave, enter)
            && key_of(from) != key_of(to)
        {
            next.entry(key_of(from)).or_default().push(to);
            *surplus.entry(key_of(from)).or_default() += 1;
            *surplus.entry(key_of(to)).or_default() -= 1;
            starts.push(from);
        }
    }
    let on_plane = |at: Vec3| Vec2::new(at.dot(right), at.dot(up));
    let (loose_starts, inner_starts): (Vec<Vec3>, Vec<Vec3>) =
        starts.into_iter().partition(|start| surplus[&key_of(*start)] > 0);
    let (mut out, mut loose) = (Vec::new(), Vec::new());
    for start in loose_starts.into_iter().chain(inner_starts) {
        let mut contour = Vec::new();
        let mut at = start;
        while let Some(to) = next.get_mut(&key_of(at)).and_then(Vec::pop) {
            contour.push(on_plane(at));
            at = to;
        }
        if contour.is_empty() {
            continue;
        }
        if key_of(at) == key_of(start) {
            out.push(contour);
        } else if close {
            contour.push(on_plane(at));
            loose.push(contour);
        }
    }
    while let Some(contour) = loose.pop() {
        out.push(joined(contour, &mut loose));
    }
    out.retain(|contour| contour.len() > 2);
    out.into_iter().map(|contour| contour.into_iter().map(|at| at.to_array()).collect()).collect()
}

fn joined(mut contour: Vec<Vec2>, loose: &mut Vec<Vec<Vec2>>) -> Vec<Vec2> {
    loop {
        let end = contour[contour.len() - 1];
        let gap = |index: usize| loose[index][0].distance_squared(end);
        let near = (0..loose.len()).min_by(|a, b| gap(*a).total_cmp(&gap(*b)));
        match near.filter(|index| gap(*index) < contour[0].distance_squared(end)) {
            Some(index) => contour.extend(loose.swap_remove(index)),
            None => return contour,
        }
    }
}

pub(crate) fn cut(mesh: &Mesh, tools: &[Tool], fill: Option<&Fill>) -> Cut {
    let shells = Shells::of(mesh);
    let blades: Vec<Blade> = tools.iter().map(Blade::of).collect();
    let mut skin = Builder::default();
    for (index, (face, places)) in mesh.indices.as_chunks::<3>().0.iter().zip(&shells.faces).enumerate() {
        if is_line(places) {
            continue;
        }
        let at = shells.corners(places);
        let corners: [Corner; 3] = std::array::from_fn(|side| {
            let vertex = face[side] as usize;
            Corner {
                at: at[side],
                normal: mesh.normals[vertex],
                uv: mesh.uvs.get(vertex).copied().unwrap_or_default(),
                uv1: mesh.uvs1.get(vertex).copied().unwrap_or_default(),
                color: mesh.colors.get(vertex).copied().unwrap_or(Vec4::ONE),
            }
        });
        let anchor = mesh.laid_on.get(index).copied();
        if blades.iter().all(|blade| blade.leaves_whole(&corners)) {
            skin.keep(*face, &corners, anchor);
            continue;
        }
        for polygon in trimmed(corners.to_vec(), &blades) {
            skin.add(&polygon, anchor);
        }
    }
    let caps = fill.map(|fill| caps(&shells, &blades, fill)).unwrap_or_default();
    Cut { skin: skin.done(mesh), caps }
}

fn caps(shells: &Shells, blades: &[Blade], fill: &Fill) -> Mesh {
    let mut out = Builder::default();
    let thick = fill.thickness > 0.0;
    let mut solid: Vec<[Vec3; 3]> = (shells.faces.iter().zip(&shells.open))
        .filter(|(face, open)| !is_line(face) && (!**open || thick || fill.close))
        .map(|(face, _)| shells.corners(face))
        .collect();
    if thick {
        for face in backing(shells, fill) {
            solid.push(face.map(|corner| corner.at));
            for polygon in trimmed(face.to_vec(), blades) {
                out.add(&polygon, None);
            }
        }
    }
    let body = Span::of(solid.iter().flatten().copied());
    let reach = body.low.abs().max(body.high.abs()).max_element();
    let mut triangulator =
        Triangulator::<u32>::new(256, Validation::with_fill_rule(FillRule::NonZero), Solver::default());
    for (index, blade) in blades.iter().enumerate() {
        for (at, (plane, face)) in blade.planes.iter().zip(&blade.hull.faces).enumerate() {
            if blade.planes[..at].contains(plane) {
                continue;
            }
            let Some(face) = face.filter(|face| !face.misses(&body)) else { continue };
            let outward = plane.truncate();
            let (right, up) = outward.any_orthonormal_pair();
            let contours = section(&solid, plane, [right, up], fill.close);
            if contours.is_empty() {
                continue;
            }
            let others: Vec<Blade> = (blades.iter().enumerate())
                .filter(|(other, _)| *other != index)
                .map(|(other, blade)| blade.settled(plane, other > index, reach))
                .collect();
            let normal = if blade.keep { outward } else { -outward };
            let origin = outward * -plane.w;
            let repeats = Vec2::new((right * fill.repeats).length(), (up * fill.repeats).length());
            let flat = triangulator.triangulate(&contours);
            for triangle in flat.indices.as_chunks::<3>().0 {
                let mut corners = triangle.map(|id| {
                    let [x, y] = flat.points[id as usize];
                    let (uv, at) = (Vec2::new(x, y) * repeats, origin + right * x + up * y);
                    Corner { at, normal, uv, uv1: Vec2::ZERO, color: Vec4::ONE }
                });
                if face.misses(&Span::of(corners.iter().map(|corner| corner.at))) {
                    continue;
                }
                let [a, b, c] = corners.map(|corner| corner.at);
                if (b - a).cross(c - a).dot(normal) < 0.0 {
                    corners.reverse();
                }
                let sides = blade.planes.iter().enumerate().filter(|(side, _)| *side != at);
                let polygon = inside(corners.to_vec(), sides.map(|(_, plane)| plane));
                if polygon.len() < 3 {
                    continue;
                }
                for polygon in trimmed(polygon, &others) {
                    out.add(&polygon, None);
                }
            }
        }
    }
    let like = Mesh { uvs: vec![Vec2::ZERO], ..Mesh::default() };
    out.done(&like)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::primitive;
    use crate::parallel;

    const PLAIN: Fill = Fill { thickness: 0.0, close: false, repeats: Vec3::ONE };

    fn cube(side: f32, center: Vec3) -> Mesh {
        let mut mesh = primitive("box", &[side; 3]).expect("a box");
        mesh.positions.iter_mut().for_each(|at| *at += center);
        mesh
    }

    fn cup() -> Mesh {
        let mut mesh = cube(2.0, Vec3::ZERO);
        let faces = mesh.indices.as_chunks::<3>().0.to_vec();
        let walls = faces.iter().filter(|face| face.iter().any(|&index| mesh.normals[index as usize].y < 0.5));
        mesh.indices = walls.flatten().copied().collect();
        assert_eq!(mesh.triangle_count(), 10);
        mesh
    }

    fn joined_meshes(mut one: Mesh, other: &Mesh) -> Mesh {
        let first = one.positions.len() as u32;
        one.positions.extend(&other.positions);
        one.normals.extend(&other.normals);
        one.uvs.extend(&other.uvs);
        one.indices.extend(other.indices.iter().map(|index| index + first));
        one
    }

    fn turned_inside_out(mut mesh: Mesh) -> Mesh {
        mesh.indices.as_chunks_mut::<3>().0.iter_mut().for_each(|face| face.swap(1, 2));
        mesh
    }

    fn triangles(mesh: &Mesh) -> impl Iterator<Item = [DVec3; 3]> {
        mesh.indices.as_chunks::<3>().0.iter().map(|face| face.map(|index| mesh.positions[index as usize].as_dvec3()))
    }

    fn area(mesh: &Mesh) -> f64 {
        triangles(mesh).map(|[a, b, c]| (b - a).cross(c - a).length() / 2.0).sum()
    }

    fn closed_volume(cut: &Cut) -> f64 {
        let all = || triangles(&cut.skin).chain(triangles(&cut.caps));
        let leak: DVec3 = all().map(|[a, b, c]| (b - a).cross(c - a)).sum();
        assert!(leak.length() < 1e-4, "the shell is open: {leak}");
        all().map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum()
    }

    fn half(normal: Vec3, keep: bool) -> Tool {
        Tool { planes: vec![normal.extend(0.0)], keep }
    }

    #[test]
    fn cut_box_volume() {
        for normal in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(1.0, 2.0, -0.5).normalize()] {
            for way in [normal, -normal] {
                for keep in [true, false] {
                    let cut = cut(&cube(2.0, Vec3::ZERO), &[half(way, keep)], Some(&PLAIN));
                    let volume = closed_volume(&cut);
                    assert!((volume - 4.0).abs() < 1e-5, "{way} {keep}: {volume}");
                    let outward = if keep { way } else { -way };
                    assert!(cut.caps.normals.iter().all(|normal| normal.dot(outward) > 0.999));
                }
            }
        }
    }

    #[test]
    fn cut_nested() {
        let hollow = joined_meshes(cube(2.0, Vec3::ZERO), &turned_inside_out(cube(1.0, Vec3::ZERO)));
        let cut = cut(&hollow, &[half(Vec3::Z, true)], Some(&PLAIN));
        assert!((area(&cut.caps) - 3.0).abs() < 1e-5, "{}", area(&cut.caps));
        assert!((closed_volume(&cut) - 3.5).abs() < 1e-5);
    }

    #[test]
    fn cut_overlap() {
        let both = joined_meshes(cube(2.0, Vec3::ZERO), &cube(2.0, Vec3::new(1.0, 0.5, 0.0)));
        let cut = cut(&both, &[half(Vec3::Z, true)], Some(&PLAIN));
        assert!((area(&cut.caps) - 6.5).abs() < 1e-5, "{}", area(&cut.caps));
    }

    #[test]
    fn cut_open_thickness() {
        let tool = [half(Vec3::X, true)];
        assert_eq!(cut(&cup(), &tool, Some(&PLAIN)).caps.triangle_count(), 0);
        let walls = cut(&cup(), &tool, Some(&Fill { thickness: 0.1, ..PLAIN }));
        let mut rim = walls.caps.clone();
        let faces = rim.indices.as_chunks::<3>().0.to_vec();
        let on_plane =
            faces.iter().filter(|face| face.iter().all(|&index| rim.positions[index as usize].x.abs() < 1e-5));
        rim.indices = on_plane.flatten().copied().collect();
        assert!((area(&rim) - (4.0 - 1.8 * 1.9)).abs() < 1e-4, "{}", area(&rim));
        let solid = closed_volume(&walls);
        assert!((solid - (8.0 - 1.8 * 1.8 * 1.9) / 2.0).abs() < 1e-4, "{solid}");
    }

    #[test]
    fn cut_fill() {
        let cut = cut(&cup(), &[half(Vec3::X, true)], Some(&Fill { close: true, ..PLAIN }));
        assert!((area(&cut.caps) - 4.0).abs() < 1e-5, "{}", area(&cut.caps));
    }

    #[test]
    fn cut_keeps_values() {
        let positions = vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0)];
        let mesh = Mesh {
            normals: vec![Vec3::Z; 3],
            uvs: positions.iter().map(|at| at.truncate() / 2.0).collect(),
            uvs1: positions.iter().map(|at| at.truncate() * 3.0).collect(),
            colors: positions.iter().map(|at| Vec4::new(at.x / 2.0, at.y / 2.0, 0.25, 1.0)).collect(),
            indices: vec![0, 1, 2],
            laid_on: vec![Vec3::Y],
            positions,
        };
        let tool = Tool { planes: block(Vec3::splat(1.0), &Mat4::from_rotation_z(0.4)), keep: false };
        let skin = cut(&mesh, &[tool], None).skin;
        skin.check().expect("a sound mesh");
        assert!(skin.triangle_count() > 2);
        assert_eq!(skin.laid_on, vec![Vec3::Y; skin.triangle_count()]);
        for (index, at) in skin.positions.iter().enumerate() {
            assert!(skin.uvs[index].distance(at.truncate() / 2.0) < 1e-6);
            assert!(skin.uvs1[index].distance(at.truncate() * 3.0) < 1e-5);
            assert!(skin.colors[index].distance(Vec4::new(at.x / 2.0, at.y / 2.0, 0.25, 1.0)) < 1e-6);
            assert!(skin.normals[index].distance(Vec3::Z) < 1e-6);
        }
    }

    #[test]
    fn cut_no_gaps() {
        let turn = Mat4::from_rotation_y(0.5) * Mat4::from_rotation_x(0.3);
        let edges = [-2.0, -0.35, 0.4, 2.0];
        let mut total = 0.0;
        for cell in 0..27 {
            let [low, high] =
                [0, 1].map(|end| Vec3::new(edges[cell / 9 + end], edges[cell / 3 % 3 + end], edges[cell % 3 + end]));
            let place = turn * Mat4::from_translation((low + high) / 2.0);
            let tool = Tool { planes: block(high - low, &place), keep: true };
            total += closed_volume(&cut(&cube(2.0, Vec3::ZERO), &[tool], Some(&PLAIN)));
        }
        assert!((total - 8.0).abs() < 1e-4, "{total}");
    }

    #[test]
    fn overlapping_bites_leave_one_hole() {
        let block_at = |x: f32| block(Vec3::ONE, &Mat4::from_translation(Vec3::new(x, 0.0, 0.0)));
        let tools = [-0.25, 0.25].map(|x| Tool { planes: block_at(x), keep: false });
        let cut = cut(&cube(4.0, Vec3::ZERO), &tools, Some(&PLAIN));
        let left = closed_volume(&cut);
        assert!((left - 62.5).abs() < 1e-4, "{left}");
        assert!((area(&cut.caps) - 8.0).abs() < 1e-4, "{}", area(&cut.caps));
    }

    #[test]
    fn touching_bites_leave_no_wall_between_them() {
        let block_at = |x: f32| block(Vec3::ONE, &Mat4::from_translation(Vec3::new(x, 0.0, 0.0)));
        let tools = [-0.5, 0.5].map(|x| Tool { planes: block_at(x), keep: false });
        let cut = cut(&cube(4.0, Vec3::ZERO), &tools, Some(&PLAIN));
        assert!((area(&cut.caps) - 10.0).abs() < 1e-4, "{}", area(&cut.caps));
        assert!((closed_volume(&cut) - 62.0).abs() < 1e-4);
    }

    #[test]
    fn a_tool_that_misses_leaves_every_triangle_as_it_was() {
        let ball = Tool { planes: ball(Vec3::new(5.0, 0.0, 0.0), 1.0), keep: false };
        let mesh = primitive("sphere", &[1.0]).expect("a sphere");
        let cut = cut(&mesh, &[ball], Some(&PLAIN));
        assert_eq!(cut.caps.triangle_count(), 0);
        assert_eq!(cut.skin.triangle_count(), mesh.triangle_count());
    }

    #[test]
    fn points_a_hair_apart_are_one_place() {
        let near = [0.49999, 0.50001, 1.0, 1.00004, 1.0003].map(|x| Vec3::new(x, 2.0, -3.0));
        let (welded, places) = weld(&near);
        assert_eq!(welded, [0, 0, 1, 1, 2]);
        assert_eq!(places, [near[0], near[2], near[4]]);
    }

    #[test]
    fn a_tool_needs_a_volume() {
        let facing_away = [Vec4::new(1.0, 0.0, 0.0, 1.0), Vec4::new(-1.0, 0.0, 0.0, 1.0)];
        let sheet = [Vec4::new(1.0, 0.0, 0.0, -1.0), Vec4::new(-1.0, 0.0, 0.0, 1.0)];
        assert!(!has_volume(&facing_away) && !has_volume(&sheet));
        let wedges = [(0.0, 90.0), (35.0, 95.0), (10.0, 190.0)].map(|(from, to)| wedge(from, to, 1, Vec3::ONE));
        let far_block = block(Vec3::splat(0.1), &Mat4::from_translation(Vec3::splat(90.0)));
        for planes in wedges.iter().chain([&far_block, &ball(Vec3::Y, 0.5), &vec![Vec4::X]]) {
            assert!(has_volume(planes), "{planes:?}");
        }
    }

    #[test]
    fn a_wedge_opens_between_its_angles() {
        let planes = wedge(35.0, 95.0, 1, Vec3::ZERO);
        for (degrees, held) in [(20.0f32, false), (40.0, true), (90.0, true), (110.0, false), (245.0, false)] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let at = Vec3::new(sin, 7.0, cos);
            assert_eq!(planes.iter().all(|plane| height(plane, at) <= 0.0), held, "{degrees}");
        }
    }

    #[test]
    fn a_part_keeps_its_place_in_the_object_wherever_the_object_stands() {
        let part = Mat4::from_translation(Vec3::new(1.5, 0.25, 0.0)) * Mat4::from_rotation_y(0.7);
        let mesh = cube(2.0, Vec3::ZERO);
        let here = into_object(&Mat4::IDENTITY, &part, &mesh);
        let places = [(0.0, 0.0), (3.7, 1.1), (-81.3, 2.9)];
        for (x, turn) in places {
            let object = Mat4::from_translation(Vec3::new(x, 1.0, 0.0)) * Mat4::from_rotation_z(turn);
            assert!(into_object(&object, &(object * part), &mesh).abs_diff_eq(here, 1e-3));
            assert_eq!(into_object(&object, &object, &mesh), Mat4::IDENTITY);
        }
    }

    #[test]
    fn five_hundred_cuts_are_the_same_on_any_number_of_workers() {
        let sphere = primitive("sphere", &[1.0]).expect("a sphere");
        let cup = cup();
        let one = |seed: usize| {
            let mut state = seed as u32;
            let mut next = || {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
            };
            let mut point = || Vec3::new(next(), next(), next());
            let (center, size, turn) = (point(), point().abs() + 0.2, point());
            let place = Mat4::from_translation(center) * Mat4::from_rotation_x(turn.x) * Mat4::from_rotation_y(turn.y);
            let planes = match seed % 3 {
                0 => block(size, &place),
                1 => ball(center, size.x),
                _ => vec![Vec4::from((turn.normalize_or(Vec3::Y), center.x * 0.5))],
            };
            let fill = Fill { thickness: if seed.is_multiple_of(2) { 0.1 } else { 0.0 }, ..PLAIN };
            let mesh = if seed.is_multiple_of(5) { &cup } else { &sphere };
            let cut = cut(mesh, &[Tool { planes, keep: seed.is_multiple_of(4) }], Some(&fill));
            cut.skin.check().expect("a sound skin");
            cut.caps.check().expect("sound caps");
            [mesh_digest(&cut.skin), mesh_digest(&cut.caps)]
        };
        assert_eq!(parallel::map(500, 1, one), parallel::map(500, 8, one));
    }
}
