use std::num::NonZero;

use glam::{DVec3, Mat4, Vec3, Vec4};

use crate::{
    error::{Error, Result},
    json::ModelPart,
    noise::{Seed, hash_seed, mulberry32},
    parallel,
    scatter::triangles,
    slice::{self, Fill, Tool},
};

const MAX_PIECES: usize = 200;
const TRIES: usize = 30;
const WAYS: usize = 32;
const GOLDEN_ANGLE: f64 = 2.399_963_229_728_653;
const MIN_WIDTH: f32 = 0.01;
const MIN_AREA: f64 = 1e-7;
const TOUCH: f32 = 1e-4;

#[derive(Clone, Debug)]
pub struct FractureOptions {
    pub pieces: usize,
    pub at: Option<Vec3>,
    pub spread: Option<Vec3>,
    pub size: Option<Vec3>,
    pub grain: Vec3,
    pub seed: Seed,
    pub thickness: f32,
    pub fill: bool,
}

impl Default for FractureOptions {
    fn default() -> Self {
        Self {
            pieces: 24,
            at: None,
            spread: None,
            size: None,
            grain: Vec3::ONE,
            seed: Seed::Number(1),
            thickness: 0.0,
            fill: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FracturePiece {
    pub center: Vec3,
    pub points: Vec<Vec3>,
    pub planes: Vec<Vec4>,
    pub volume: f32,
    pub neighbors: Vec<usize>,
}

struct Cell {
    planes: Vec<Vec4>,
    others: Vec<usize>,
}

struct Solid {
    center: Vec3,
    points: Vec<Vec3>,
    volume: f32,
    touches: Vec<usize>,
}

pub fn fracture(parts: &[ModelPart], options: &FractureOptions) -> Result<Vec<FracturePiece>> {
    check(options)?;
    let boxes: Vec<[Vec3; 2]> = parts.iter().map(|part| bounds(triangles(&part.mesh, part.matrix).flatten())).collect();
    let [low, high] = bounds(boxes.iter().filter(|[low, high]| low.cmple(*high).all()).flatten().copied());
    let reach = (high - low).length();
    if !(reach > 0.0 && reach.is_finite()) {
        return Err(Error::new("the model has no surface to break"));
    }
    let cells = cells(&seeds(low, high, options), low, high, options.grain);
    let threads = std::thread::available_parallelism().map_or(1, NonZero::get);
    let solids = parallel::map(cells.len(), threads, |index| solid(parts, &boxes, &cells[index], options, reach));
    let mut kept = 0;
    let places: Vec<Option<usize>> = solids
        .iter()
        .map(|solid| {
            solid.as_ref().map(|_| {
                kept += 1;
                kept - 1
            })
        })
        .collect();
    let meets = |index: usize, other: usize| solids[other].as_ref().is_some_and(|solid| solid.touches.contains(&index));
    Ok(solids
        .iter()
        .zip(&cells)
        .enumerate()
        .filter_map(|(index, (solid, cell))| {
            let Solid { center, points, volume, touches } = solid.as_ref()?;
            let neighbors = touches.iter().filter(|other| meets(index, **other)).filter_map(|other| places[*other]);
            Some(FracturePiece {
                center: *center,
                points: points.clone(),
                planes: cell.planes.iter().map(|plane| -*plane).collect(),
                volume: *volume,
                neighbors: neighbors.collect(),
            })
        })
        .collect())
}

fn check(options: &FractureOptions) -> Result<()> {
    let FractureOptions { pieces, at, spread, size, grain, thickness, .. } = options;
    if !(2..=MAX_PIECES).contains(pieces) {
        return Err(Error::new(format!("pieces must be a whole number from 2 to {MAX_PIECES}, got {pieces}")));
    }
    if at.is_some_and(|at| !at.is_finite()) {
        return Err(Error::new("at must be [x, y, z]"));
    }
    for (name, value) in [("spread", spread.as_ref()), ("size", size.as_ref()), ("grain", Some(grain))] {
        if let Some(value) = value.filter(|value| !(value.is_finite() && value.min_element() > 0.0)) {
            return Err(Error::new(format!("{name} must be above 0 on every side, got {value}")));
        }
    }
    if !(thickness.is_finite() && *thickness >= 0.0) {
        return Err(Error::new(format!("thickness must be 0 or more, got {thickness}")));
    }
    Ok(())
}

fn bounds(points: impl Iterator<Item = Vec3>) -> [Vec3; 2] {
    points.fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[low, high], at| [low.min(at), high.max(at)])
}

fn seeds(low: Vec3, high: Vec3, options: &FractureOptions) -> Vec<DVec3> {
    let middle = (low + high) * 0.5;
    let size = options.size.unwrap_or(high - low);
    let at = options.at.unwrap_or(middle).as_dvec3();
    let spread = options.spread.unwrap_or(size * 0.25).as_dvec3();
    let (middle, half) = (middle.as_dvec3(), size.as_dvec3() * 0.5);
    let (floor, roof) = (middle - half, middle + half);
    let mut next = mulberry32(hash_seed(&options.seed));
    let mut point = || DVec3::new(next(), next(), next()) * 2.0 - 1.0;
    let mut seeds: Vec<DVec3> = Vec::with_capacity(options.pieces);
    for index in 0..options.pieces {
        let mut seed = middle + point() * half;
        if index % 2 == 1 {
            for _ in 0..TRIES {
                let way = point();
                if way.length_squared() <= 1.0 {
                    seed = at + way * spread;
                    if seed.cmpge(floor).all() && seed.cmple(roof).all() {
                        break;
                    }
                }
            }
            seed = seed.clamp(floor, roof);
        }
        if !seeds.contains(&seed) {
            seeds.push(seed);
        }
    }
    seeds
}

fn cells(seeds: &[DVec3], low: Vec3, high: Vec3, grain: Vec3) -> Vec<Cell> {
    let reach = f64::from((high - low).length());
    let pad = DVec3::splat(reach * 0.01);
    let (low, high) = (low.as_dvec3() - pad, high.as_dvec3() + pad);
    let stretch = grain.as_dvec3() * grain.as_dvec3();
    let between = |one: usize, other: usize| {
        let (from, to) = (seeds[one.min(other)], seeds[one.max(other)]);
        let normal = ((to - from) / stretch).normalize();
        let offset = -normal.dot((from + to) * 0.5);
        if one < other { (normal, offset) } else { (-normal, -offset) }
    };
    let walls =
        [DVec3::X, DVec3::Y, DVec3::Z].into_iter().flat_map(|axis| [(axis, -axis.dot(high)), (-axis, axis.dot(low))]);
    let walls: Vec<(DVec3, f64)> = walls.collect();
    let square = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    (0..seeds.len())
        .map(|index| {
            let others = (0..seeds.len()).filter(|other| *other != index);
            let sides: Vec<(usize, (DVec3, f64))> = others.map(|other| (other, between(index, other))).collect();
            let mut cell = Cell { planes: Vec::new(), others: Vec::new() };
            for &(other, (normal, offset)) in &sides {
                let (right, up) = normal.any_orthonormal_pair();
                let middle = (seeds[index] + seeds[other]) * 0.5;
                let mut face = square.map(|(x, y)| middle + (right * x + up * y) * (reach * 4.0)).to_vec();
                let rest = sides.iter().filter(|(held, _)| *held != other).map(|(_, side)| side);
                for side in walls.iter().chain(rest) {
                    face = slice::below(face, *side, reach * 1e-9);
                    if face.len() < 3 {
                        break;
                    }
                }
                if face.len() > 2 {
                    cell.planes.push(normal.as_vec3().extend(offset as f32));
                    cell.others.push(other);
                }
            }
            cell
        })
        .collect()
}

fn solid(
    parts: &[ModelPart],
    boxes: &[[Vec3; 2]],
    cell: &Cell,
    options: &FractureOptions,
    reach: f32,
) -> Option<Solid> {
    let tool = Tool { planes: cell.planes.clone(), keep: true };
    let height = |plane: &Vec4, at: Vec3| plane.truncate().dot(at) + plane.w;
    let mut faces: Vec<[Vec3; 3]> = Vec::new();
    for (part, [low, high]) in parts.iter().zip(boxes) {
        let beyond = |plane: &Vec4| {
            let nearest = Vec3::select(plane.truncate().cmpge(Vec3::ZERO), *low, *high);
            height(plane, nearest) > reach * TOUCH
        };
        if !low.cmple(*high).all() || part.matrix.determinant() == 0.0 || cell.planes.iter().any(beyond) {
            continue;
        }
        let into_tool = slice::into_object(&Mat4::IDENTITY, &part.matrix, &part.mesh);
        let fill = (part.mesh.laid_on.is_empty() && !part.material.fur).then(|| Fill {
            thickness: options.thickness * 3.0 / slice::stretch(&into_tool).element_sum(),
            close: options.fill,
            repeats: Vec3::ONE,
        });
        let cut = slice::cut(&[part.mesh.as_ref()], &[tool.moved(&into_tool)], fill.as_ref());
        faces.extend(triangles(&cut.skins[0], part.matrix));
        faces.extend(triangles(&cut.caps, part.matrix));
    }
    let (mut area, mut middle) = (0.0, DVec3::ZERO);
    for face in &faces {
        let [a, b, c] = face.map(|at| at.as_dvec3());
        let held = (b - a).cross(c - a).length() * 0.5;
        area += held;
        middle += (a + b + c) * (held / 3.0);
    }
    if area <= f64::from(reach) * f64::from(reach) * MIN_AREA {
        return None;
    }
    let center = (middle / area).as_vec3();
    let volume: f64 = faces
        .iter()
        .map(|face| {
            let [a, b, c] = face.map(|at| (at - center).as_dvec3());
            a.dot(b.cross(c)) / 6.0
        })
        .sum();
    let on = |plane: &Vec4| faces.iter().flatten().any(|at| height(plane, *at).abs() < reach * TOUCH);
    let touches = cell.planes.iter().zip(&cell.others).filter(|(plane, _)| on(plane)).map(|(_, other)| *other);
    Some(Solid { center, points: outer(&faces, center), volume: volume.max(0.0) as f32, touches: touches.collect() })
}

fn outer(faces: &[[Vec3; 3]], center: Vec3) -> Vec<Vec3> {
    let ends = |way: Vec3| {
        let mut ends = [(f32::INFINITY, Vec3::ZERO), (f32::NEG_INFINITY, Vec3::ZERO)];
        for at in faces.iter().flatten() {
            let at = *at - center;
            let far = way.dot(at);
            if far < ends[0].0 {
                ends[0] = (far, at);
            }
            if far > ends[1].0 {
                ends[1] = (far, at);
            }
        }
        ends
    };
    let farthest = faces
        .iter()
        .flatten()
        .map(|at| *at - center)
        .fold(Vec3::ZERO, |far, at| if at.length_squared() > far.length_squared() { at } else { far });
    let largest = faces
        .iter()
        .map(|[a, b, c]| (b - a).cross(c - a))
        .fold(Vec3::ZERO, |most, normal| if normal.length_squared() > most.length_squared() { normal } else { most });
    let flat = largest.normalize_or(Vec3::Y);
    let least = farthest.length() * 2.0 * MIN_WIDTH;
    // why: rapier refuses a hull without a volume, and a cell of an open sheet gives one flat face.
    let pads: Vec<Vec3> = [flat, flat.cross(farthest).normalize_or(flat.any_orthonormal_vector())]
        .into_iter()
        .filter(|way| ends(*way)[1].0 - ends(*way)[0].0 < least)
        .map(|way| way * (least * 0.5))
        .collect();
    let ways = WAYS >> pads.len();
    let mut points: Vec<Vec3> = Vec::with_capacity(WAYS * 2);
    for index in 0..ways {
        let up = 1.0 - (2 * index + 1) as f64 / (2 * ways) as f64;
        let around = (1.0 - up * up).sqrt();
        let (sin, cos) = (index as f64 * GOLDEN_ANGLE).sin_cos();
        for (_, at) in ends(DVec3::new(around * cos, up, around * sin).as_vec3()) {
            if !points.contains(&at) {
                points.push(at);
            }
        }
    }
    for pad in pads {
        points = points.iter().flat_map(|at| [*at - pad, *at + pad]).collect();
    }
    points
}
