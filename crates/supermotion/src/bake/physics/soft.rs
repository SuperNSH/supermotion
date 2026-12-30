use std::collections::BTreeSet;

use rapier3d::{
    dynamics::{SoftBodyBuilder, SoftBodyMaterial, SpringCoefficients},
    geometry::ColliderBuilder,
    math::{Rotation, Vector},
};
use serde_json::{Map, Value};

use super::{Group, above_zero, joints, refused, space, space::Space, stand_in, vector};
use crate::Error;

const KINDS: [Kind; 4] = [Kind::Cloth, Kind::Rope, Kind::Jelly, Kind::Balloon];
const MAX_PARTICLES: u64 = 10_000;
const MAX_SEGMENTS: u64 = 200;
const SHARED_FIELDS: [&str; 7] = ["density", "friction", "stiffness", "damping", "drag", "pins", "attach"];
const THICKNESS: f32 = 0.02;
const LINKS: u64 = 20;
const CELLS: u64 = 3;
const HALVINGS: u64 = 2;

struct Grid {
    turn: Rotation,
    finer: Vector,
    longest: u64,
}

impl Grid {
    fn even(finer: f32, longest: u64) -> Self {
        Self { turn: Rotation::IDENTITY, finer: Vector::splat(finer), longest }
    }

    fn cells(turn: Rotation, size: Vector, segments: [u64; 3], usual: u64) -> Self {
        let counts = Vector::from_array(segments.map(|count| count as f32));
        let finer = size.max_element() * counts / (size * usual as f32);
        Self { turn, finer, longest: segments.into_iter().fold(1, u64::max) }
    }
}

// why: rapier sizes a spring by the mass at its ends, so a shorter one must be quicker for the whole to stay as stiff.
fn firmer(along: Vector, finer: Vector) -> f32 {
    (along * finer).length() / along.length()
}

fn cell_edges(cells: &[[u32; 4]]) -> Vec<[u32; 2]> {
    let mut seen = BTreeSet::new();
    let corners = [[0, 1], [0, 2], [0, 3], [1, 2], [1, 3], [2, 3]];
    let edges = cells.iter().flat_map(|cell| corners.map(|[a, b]| [cell[a].min(cell[b]), cell[a].max(cell[b])]));
    edges.filter(|edge| seen.insert(*edge)).collect()
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Cloth,
    Rope,
    Jelly,
    Balloon,
}

impl Kind {
    pub(super) fn field(self) -> &'static str {
        match self {
            Self::Cloth => "cloth",
            Self::Rope => "softRope",
            Self::Jelly => "jelly",
            Self::Balloon => "balloon",
        }
    }

    fn own_fields(self) -> &'static [&'static str] {
        match self {
            Self::Cloth => &["size", "position", "rotation", "segments", "thickness", "tearStrain"],
            Self::Rope => &["from", "to", "segments", "radius"],
            Self::Jelly => &["size", "position", "rotation", "segments", "thickness"],
            Self::Balloon => &["radius", "position", "segments", "thickness", "pressure"],
        }
    }

    fn sides(self) -> &'static [(&'static str, [Option<bool>; 3])] {
        const LOW: Option<bool> = Some(false);
        const HIGH: Option<bool> = Some(true);
        match self {
            Self::Cloth => &[
                ("top", [None, LOW, None]),
                ("bottom", [None, HIGH, None]),
                ("left", [LOW, None, None]),
                ("right", [HIGH, None, None]),
                ("topLeft", [LOW, LOW, None]),
                ("topRight", [HIGH, LOW, None]),
                ("bottomLeft", [LOW, HIGH, None]),
                ("bottomRight", [HIGH, HIGH, None]),
            ],
            Self::Rope => &[("start", [LOW, None, None]), ("end", [HIGH, None, None])],
            Self::Jelly => &[
                ("top", [None, HIGH, None]),
                ("bottom", [None, LOW, None]),
                ("left", [LOW, None, None]),
                ("right", [HIGH, None, None]),
                ("front", [None, None, HIGH]),
                ("back", [None, None, LOW]),
            ],
            Self::Balloon => &[("top", [None, HIGH, None]), ("bottom", [None, LOW, None])],
        }
    }
}

pub(super) struct Soft {
    pub(super) kind: Kind,
    pub(super) name: String,
    pub(super) builder: SoftBodyBuilder,
    pub(super) attached: Vec<(u32, usize)>,
    pub(super) drag: f32,
    pub(super) tears: bool,
}

impl Soft {
    pub(super) fn particles(&self) -> usize {
        self.builder.positions.len()
    }

    pub(super) fn faces_name(&self) -> Option<String> {
        (self.kind != Kind::Rope).then(|| format!("{}.faces", self.name))
    }
}

pub(super) fn declares(scene: &Map<String, Value>) -> bool {
    KINDS.iter().any(|kind| {
        scene.get(kind.field()).is_some_and(|value| value.as_object().is_none_or(|named| !named.is_empty()))
    })
}

pub(super) fn soft_bodies(scene: &Map<String, Value>, groups: &[Group], space: Space) -> Result<Vec<Soft>, Error> {
    let mut listed = Vec::new();
    for kind in KINDS {
        let field = kind.field();
        let Some(value) = scene.get(field) else { continue };
        if space.plane.is_some() {
            return Err(refused(format!("{field} needs a 3D scene; a flat scene has no soft bodies")));
        }
        let named =
            value.as_object().ok_or_else(|| refused(format!("{field} must be an object of named {}", plural(kind))))?;
        listed.extend(named.iter().map(|(name, value)| (name, kind, value)));
    }
    listed.sort_by_key(|(name, kind, _)| (*name, kind.field()));
    let mut taken: Vec<String> = groups.iter().map(|group| group.name.clone()).collect();
    let mut particles = 0;
    let mut soft = Vec::new();
    for (name, kind, value) in listed {
        let next = one(name, kind, value, groups, &mut particles)?;
        for name in std::iter::once(next.name.clone()).chain(next.faces_name()) {
            if taken.contains(&name) {
                return Err(refused(format!("two things are named \"{name}\"")));
            }
            taken.push(name);
        }
        soft.push(next);
    }
    Ok(soft)
}

fn plural(kind: Kind) -> &'static str {
    match kind {
        Kind::Cloth => "cloths",
        Kind::Rope => "ropes",
        Kind::Jelly => "jellies",
        Kind::Balloon => "balloons",
    }
}

fn one(name: &str, kind: Kind, value: &Value, groups: &[Group], particles: &mut u64) -> Result<Soft, Error> {
    let at = format!("{}.{name}", kind.field());
    let fields = value.as_object().ok_or_else(|| refused(format!("{at} must be an object")))?;
    if let Some(field) = fields
        .keys()
        .find(|field| !SHARED_FIELDS.contains(&field.as_str()) && !kind.own_fields().contains(&field.as_str()))
    {
        return Err(refused(format!("{at}.{field} is not a field of a {}", kind.field())));
    }
    let amount = |field: &str, default: f32| match fields.get(field) {
        None => Ok(default),
        Some(value) => above_zero(&format!("{at}.{field}"), Some(value)),
    };
    let from_zero = |field: &str, default: f32| match fields.get(field) {
        None => Ok(default),
        Some(value) => super::number(value)
            .filter(|amount| *amount >= 0.0)
            .ok_or_else(|| refused(format!("{at}.{field} must be 0 or more, got {value}"))),
    };
    let point = |field: &str| {
        let value = fields.get(field).unwrap_or(&Value::Null);
        vector(value).ok_or_else(|| refused(format!("{at}.{field} must be [x, y, z], got {value}")))
    };
    let turn = || match fields.get("rotation") {
        None => Ok(space::turn(Vector::ZERO)),
        Some(_) => point("rotation").map(space::turn),
    };
    let mut add = |dims: [u64; 3]| {
        *particles += dims.iter().product::<u64>();
        if *particles > MAX_PARTICLES {
            return Err(refused(format!("{particles} particles; the limit is {MAX_PARTICLES}")));
        }
        Ok(dims.map(|side| side as usize))
    };
    let (mut builder, dims, measure, grid) = match kind {
        Kind::Cloth => {
            let [width, height] = sides(&at, fields, "two")?;
            let [columns, rows] = segments(&at, fields, "two", [LINKS; 2])?;
            let (turn, centre) = (turn()?, point("position")?);
            let dims = add([columns + 1, rows + 1, 1])?;
            let builder = SoftBodyBuilder::cloth(
                centre + turn * Vector::new(-width / 2.0, height / 2.0, 0.0),
                turn * Vector::new(width / columns as f32, 0.0, 0.0),
                turn * Vector::new(0.0, -height / rows as f32, 0.0),
                dims[0],
                dims[1],
            )
            .particle_radius(amount("thickness", THICKNESS)?);
            let grid = Grid::cells(turn, Vector::new(width, height, width), [columns, rows, columns], LINKS);
            (builder, dims, width * height, grid)
        }
        Kind::Rope => {
            let (from, to) = (point("from")?, point("to")?);
            let length = (to - from).length();
            if length <= 0.0 {
                return Err(refused(format!("{at}.from and to are the same point")));
            }
            let links = match fields.get("segments") {
                None => LINKS,
                Some(value) => count(value).ok_or_else(|| {
                    refused(format!("{at}.segments must be a whole number from 1 to {MAX_SEGMENTS}, got {value}"))
                })?,
            };
            let dims = add([links + 1, 1, 1])?;
            let builder = SoftBodyBuilder::rope(from, to, dims[0]).particle_radius(amount("radius", THICKNESS)?);
            (builder, dims, length, Grid::even(links as f32 / LINKS as f32, links))
        }
        Kind::Jelly => {
            let size = Vector::from_array(sides(&at, fields, "three")?);
            let [x, y, z] = segments(&at, fields, "three", [CELLS; 3])?;
            let (turn, centre) = (turn()?, point("position")?);
            let dims = add([x + 1, y + 1, z + 1])?;
            let mut builder = SoftBodyBuilder::cuboid(Vector::ZERO, size / 2.0, dims[0], dims[1], dims[2])
                .particle_radius(amount("thickness", THICKNESS)?);
            builder.positions.iter_mut().for_each(|position| *position = centre + turn * *position);
            builder.edges = cell_edges(&builder.cells);
            (builder, dims, size.x * size.y * size.z, Grid::cells(turn, size, [x, y, z], CELLS))
        }
        Kind::Balloon => {
            let radius = above_zero(&format!("{at}.radius"), fields.get("radius"))?;
            let halvings = match fields.get("segments") {
                None => HALVINGS,
                Some(value) => value
                    .as_u64()
                    .filter(|halvings| (1..=4).contains(halvings))
                    .ok_or_else(|| refused(format!("{at}.segments must be a whole number from 1 to 4, got {value}")))?,
            };
            let dims = add([10 * 4u64.pow(halvings as u32) + 2, 1, 1])?;
            let builder = SoftBodyBuilder::sphere(point("position")?, radius, halvings as usize)
                .volume_factor(amount("pressure", 1.0)?)
                .particle_radius(amount("thickness", THICKNESS)?);
            let finer = 2.0f32.powi(halvings as i32 - HALVINGS as i32);
            let around = 5 << halvings;
            (builder, dims, 4.0 * std::f32::consts::PI * radius * radius, Grid::even(finer, around))
        }
    };
    let (stiffness, damping) = if kind == Kind::Jelly { (4.0, 0.2) } else { (30.0, 1.0) };
    let (stiffness, damping) = (amount("stiffness", stiffness)?, from_zero("damping", damping)?);
    let spring = |frequency: f32, scale: f32| SpringCoefficients::new(frequency * scale, damping * scale);
    let tear =
        fields.get("tearStrain").map(|value| above_zero(&format!("{at}.tearStrain"), Some(value))).transpose()?;
    let limp = stiffness / 3.0;
    let edges = builder.edges.iter().map(|edge| (stiffness, edge));
    let edges = edges.chain(builder.bend_edges.iter().map(|edge| (limp, edge)));
    let at_rest = |particle: u32| builder.positions[particle as usize];
    builder.edge_softness = (0..)
        .zip(edges)
        .map(|(index, (frequency, &[a, b]))| {
            let along = grid.turn.inverse() * (at_rest(b) - at_rest(a));
            (index, spring(frequency, firmer(along, grid.finer)))
        })
        .collect();
    let bulk = if kind == Kind::Jelly { firmer(Vector::ONE, grid.finer) } else { 1.0 };
    let mut builder = builder.mass(amount("density", 1.0)? * measure).material(SoftBodyMaterial {
        bend_softness: spring(limp, grid.finer.x),
        volume_softness: spring(stiffness, bulk),
        tear_strain: tear,
        ..SoftBodyMaterial::default()
    });
    let passes = &mut builder.particle_settings.additional_pgs_iterations;
    // why: a pull crosses one spring per solver pass, and rapier's few passes only settle about 20 in a row.
    *passes = (*passes * grid.longest as usize).div_ceil(LINKS as usize).max(*passes);
    builder.collider_template = Some(
        ColliderBuilder::ball(0.05).density(0.0).friction(from_zero("friction", 0.5)?).collision_groups(stand_in::SOFT),
    );
    let entries = |field: &str| match fields.get(field) {
        None => Ok(&[] as &[Value]),
        Some(value) => {
            value.as_array().map(Vec::as_slice).ok_or_else(|| refused(format!("{at}.{field} must be a list")))
        }
    };
    for (index, value) in entries("pins")?.iter().enumerate() {
        let pinned = picked(&format!("{at}.pins[{index}]"), kind, dims, &builder.positions, value)?;
        builder.pinned.extend(pinned);
    }
    let mut attached = Vec::new();
    for (index, value) in entries("attach")?.iter().enumerate() {
        let at = format!("{at}.attach[{index}]");
        let fields = value
            .as_object()
            .filter(|fields| fields.keys().all(|field| field == "point" || field == "to"))
            .ok_or_else(|| refused(format!("{at} must be {{ point, to }}, got {value}")))?;
        let value = fields.get("point").ok_or_else(|| refused(format!("{at}.point is missing")))?;
        let particles = picked(&format!("{at}.point"), kind, dims, &builder.positions, value)?;
        let (body, _) = joints::body(&at, "to", fields, groups)?;
        attached.extend(particles.into_iter().map(|particle| (particle, body)));
    }
    Ok(Soft { kind, name: name.to_owned(), builder, attached, drag: from_zero("drag", 1.0)?, tears: tear.is_some() })
}

fn sides<const N: usize>(at: &str, fields: &Map<String, Value>, many: &str) -> Result<[f32; N], Error> {
    let value = fields.get("size").unwrap_or(&Value::Null);
    value
        .as_array()
        .and_then(|sides| sides.iter().map(super::number).collect::<Option<Vec<_>>>())
        .and_then(|sides| <[f32; N]>::try_from(sides).ok())
        .filter(|sides| sides.iter().all(|side| *side > 0.0))
        .ok_or_else(|| refused(format!("{at}.size must be {many} numbers above 0, got {value}")))
}

fn count(value: &Value) -> Option<u64> {
    value.as_u64().filter(|count| (1..=MAX_SEGMENTS).contains(count))
}

fn segments<const N: usize>(
    at: &str,
    fields: &Map<String, Value>,
    many: &str,
    default: [u64; N],
) -> Result<[u64; N], Error> {
    let Some(value) = fields.get("segments") else { return Ok(default) };
    value
        .as_array()
        .and_then(|sides| sides.iter().map(count).collect::<Option<Vec<_>>>())
        .and_then(|sides| <[u64; N]>::try_from(sides).ok())
        .ok_or_else(|| {
            refused(format!("{at}.segments must be {many} whole numbers from 1 to {MAX_SEGMENTS}, got {value}"))
        })
}

fn picked(at: &str, kind: Kind, dims: [usize; 3], rest: &[Vector], value: &Value) -> Result<Vec<u32>, Error> {
    let total: usize = dims.iter().product();
    if let Some(particle) = value.as_u64().filter(|particle| *particle < total as u64) {
        return Ok(vec![particle as u32]);
    }
    let side = value.as_str().and_then(|wanted| kind.sides().iter().find(|(name, _)| *name == wanted));
    let Some((_, side)) = side else {
        let names: Vec<&str> = kind.sides().iter().map(|(name, _)| *name).collect();
        return Err(refused(format!(
            "{at} must be a particle from 0 to {} or one of {}, got {value}",
            total - 1,
            names.join(", ")
        )));
    };
    if kind == Kind::Balloon {
        let heights = rest.iter().map(|position| position.y);
        let end =
            if side[1] == Some(true) { heights.fold(f32::MIN, f32::max) } else { heights.fold(f32::MAX, f32::min) };
        return Ok((0..).zip(rest).filter(|(_, position)| position.y == end).map(|(particle, _)| particle).collect());
    }
    Ok((0..total)
        .filter(|particle| {
            let place = [particle / dims[2] / dims[1], particle / dims[2] % dims[1], particle % dims[2]];
            (0..3).all(|axis| side[axis].is_none_or(|high| place[axis] == if high { dims[axis] - 1 } else { 0 }))
        })
        .map(|particle| particle as u32)
        .collect())
}
