use rapier3d::{
    dynamics::RigidBodyType,
    geometry::{ColliderBuilder, SharedShape},
    math::{Pose, Vector},
};
use serde_json::{Map, Value};
use supermotion_3d::{
    bake::{BakeData, MAX_BYTES, MAX_TRACKS, TrackData, Values, blend},
    noise::FieldSpec,
};

use super::{Job, Kind};
use crate::Error;

mod arm;
mod burst;
mod events;
#[cfg(test)]
mod flat_tests;
mod joints;
mod models;
mod path;
mod release;
mod rig;
mod sim;
mod soft;
#[cfg(test)]
mod soft_tests;
pub(super) mod space;
mod stand_in;
mod tear;
mod vehicle;
mod water;
pub(super) mod wind;
#[cfg(test)]
mod wind_tests;

use burst::Burst;
use joints::Joint;
use models::Models;
use path::Path;
use rig::{Clock, Fall, Rig};
use sim::Sim;
use soft::Soft;
use space::Space;
use vehicle::Vehicle;

pub(super) const KIND: Kind = Kind { name: "physics", version: 3, inputs: models::inputs, run };

const MAX_BODIES: usize = 10_000;
const SCENE_FIELDS: [&str; 17] = [
    "kind",
    "gravity",
    "stepsPerSecond",
    "ground",
    "walls",
    "wind",
    "plane",
    "bodies",
    "cloth",
    "softRope",
    "jelly",
    "balloon",
    "joints",
    "events",
    "vehicle",
    "burst",
    "water",
];
const BODY_FIELDS: [&str; 17] = [
    "shape",
    "type",
    "positions",
    "rotations",
    "velocity",
    "spin",
    "density",
    "friction",
    "restitution",
    "start",
    "ccd",
    "path",
    "drag",
    "release",
    "supports",
    "neighbors",
    "goal",
];
const PLACED_BY_PATH: [&str; 4] = ["positions", "rotations", "velocity", "spin"];

struct Scene {
    gravity: Vector,
    rate: u32,
    ground: bool,
    walls: Vec<ColliderBuilder>,
    wind: Option<Vec<FieldSpec>>,
    space: Space,
    joints: Vec<Joint>,
    groups: Vec<Group>,
    links: Vec<Vec<usize>>,
    bursts: Vec<Burst>,
    rigs: Vec<Rig>,
    soft: Vec<Soft>,
    water: Vec<water::Source>,
    events: events::Settings,
    vehicle: Option<Vehicle>,
}

struct Group {
    name: String,
    shape: SharedShape,
    scale: Option<[f32; 3]>,
    kind: RigidBodyType,
    density: f32,
    friction: f32,
    restitution: f32,
    ccd: bool,
    drag: f32,
    disc: Option<f32>,
    path: Option<Path>,
    goal: Option<arm::Goal>,
    hit: Option<release::Hit>,
    supports: bool,
    neighbors: Vec<String>,
    bodies: Vec<Body>,
}

impl Group {
    fn names(&self) -> impl Iterator<Item = String> {
        (0..self.bodies.len()).map(|item| format!("{}[{item}]", self.name))
    }

    fn holds(&self, body: &Body) -> bool {
        self.hit.is_some() || body.release.is_some_and(|release| release > body.start)
    }
}

struct Body {
    pose: Pose,
    degrees: Vector,
    velocity: Vector,
    spin: Vector,
    start: u32,
    release: Option<u32>,
}

fn refused(why: String) -> Error {
    Error::invalid(format!("physics: {why}"))
}

fn run(job: &Job) -> Result<BakeData, Error> {
    let scene = scene(job.spec, &Models::new(job.spec, job.files)?)?;
    let wheels = scene.vehicle.as_ref().map_or(0, Vehicle::wheels);
    let count: usize = scene.groups.iter().map(|group| group.bodies.len()).sum::<usize>() + wheels;
    let channels = scene.space.channels();
    let particles: usize = scene.soft.iter().map(Soft::particles).sum();
    let turned: usize = scene.rigs.iter().map(|rig| rig.node_names().len()).sum();
    let numbers = count as u64 * u64::from(channels) + (particles * 3 + turned * 7) as u64;
    let bytes = numbers * u64::from(job.frames) * 4;
    if bytes > MAX_BYTES as u64 {
        let things = if particles == 0 { "bodies" } else { "bodies and particles" };
        return Err(refused(format!(
            "{} {things} over {} frames is over the {} MiB limit: lower the count or the duration",
            count + particles,
            job.frames,
            MAX_BYTES >> 20
        )));
    }
    let Motion { poses, soft, water, contacts, falls } = simulate(&scene, job, bytes)?;
    let mut events = contacts.events(&scene.events, scene.rate, job.fps, job.frames);
    for event in &mut events {
        event.position = scene.space.event_position(event.position);
    }
    let mut tracks = Vec::new();
    let mut first = 0;
    for group in &scene.groups {
        let items = group.bodies.len();
        if scene.rigs.iter().any(|rig| rig.bodies().contains(&first)) {
            first += items;
            continue;
        }
        let values = poses
            .chunks(count)
            .flat_map(|frame| &frame[first..first + items])
            .flat_map(|record| &record[..channels as usize])
            .copied()
            .collect();
        let late = group.bodies.iter().any(|body| body.start > 0);
        tracks.push(TrackData {
            name: group.name.clone(),
            items: items as u32,
            values: match scene.space.plane {
                Some(_) => Values::Scalar { channels, values },
                None => Values::Pose(values),
            },
            names: group.names().collect(),
            scale: group.scale.filter(|_| scene.space.plane.is_none()).map(|scale| vec![scale; items]),
            start: late.then(|| group.bodies.iter().map(|body| body.start).collect()),
        });
        first += items;
    }
    let clock = Clock { rate: f64::from(scene.rate), fps: job.fps };
    for (rig, fall) in scene.rigs.iter().zip(&falls) {
        let frames = || {
            let own = rig.bodies();
            poses.chunks(count).map(move |frame| &frame[own.clone()])
        };
        let mut nodes = Vec::with_capacity(rig.node_names().len() * job.frames as usize * 7);
        for (frame, bodies) in (0..job.frames).zip(frames()) {
            nodes.extend(rig.records(fall.as_ref(), frame, clock, bodies)?.into_iter().flatten());
        }
        let track = |name: String, names: Vec<String>, values| TrackData {
            name,
            items: names.len() as u32,
            values: Values::Pose(values),
            names,
            scale: None,
            start: None,
        };
        tracks.push(track(rig.name().to_owned(), rig.bone_names(), frames().flatten().flatten().copied().collect()));
        tracks.push(track(format!("{}.nodes", rig.name()), rig.node_names().to_vec(), nodes));
    }
    if let Some(vehicle) = &scene.vehicle {
        let start =
            scene.groups.iter().flat_map(|group| &group.bodies).nth(vehicle.chassis).map_or(0, |body| body.start);
        tracks.push(TrackData {
            name: vehicle.track.clone(),
            items: wheels as u32,
            values: Values::Pose(poses.chunks(count).flat_map(|frame| &frame[first..]).flatten().copied().collect()),
            names: vehicle.names().collect(),
            scale: None,
            start: (start > 0).then(|| vec![start; wheels]),
        });
    }
    for (soft, motion) in scene.soft.iter().zip(soft) {
        let track =
            |name, items, values| TrackData { name, items, values, names: Vec::new(), scale: None, start: None };
        let Surface { points, faces, .. } = motion;
        let items = points.len() / job.frames as usize;
        tracks.push(track(soft.name.clone(), items as u32, Values::Points(points.into_flattened())));
        if let Some(name) = soft.faces_name() {
            let held = if soft.tears { job.frames as usize } else { 1 };
            let items = faces.len() / held;
            tracks.push(track(name, items as u32, Values::Indices(faces.into_flattened())));
        }
    }
    tracks.extend(water);
    let any = |kind| events.iter().any(|event| event.kind == kind);
    let (tore, released) = (any(events::TEAR), any(events::RELEASE));
    let mut event_kinds = Vec::new();
    let mut event_names = Vec::new();
    if !events.is_empty() {
        event_kinds.push("hit".to_owned());
        event_names.extend(scene.groups.iter().flat_map(Group::names));
    }
    if tore {
        event_kinds.push("tear".to_owned());
        event_names.extend(scene.soft.iter().map(|soft| soft.name.clone()));
    }
    if released {
        let kind = event_kinds.len() as u32;
        events.iter_mut().filter(|event| event.kind == events::RELEASE).for_each(|event| event.kind = kind);
        event_kinds.push("release".to_owned());
    }
    Ok(BakeData {
        kind: KIND.name.to_owned(),
        frames: job.frames,
        fps: job.fps,
        tracks,
        event_kinds,
        event_names,
        events,
    })
}

struct Motion {
    poses: Vec<[f32; 7]>,
    soft: Vec<Surface>,
    water: Vec<TrackData>,
    contacts: events::Contacts,
    falls: Vec<Option<Fall>>,
}

struct Surface {
    before: Vec<[f32; 3]>,
    now: Vec<[f32; 3]>,
    frames: Vec<Vec<[f32; 3]>>,
    points: Vec<[f32; 3]>,
    faces: Vec<[u32; 3]>,
}

fn simulate(scene: &Scene, job: &Job, bytes: u64) -> Result<Motion, Error> {
    let mut sim = Sim::new(scene, job.fps);
    sim.prepare_water(job, bytes)?;
    let space = scene.space;
    let mut now: Vec<[f32; 7]> =
        sim.bodies.iter().map(|(_, _, body)| space.first_record(&body.pose, body.degrees)).collect();
    if let Some(vehicle) = &scene.vehicle {
        let wheels = vehicle.wheel_poses(&sim.bodies[vehicle.chassis].2.pose, None);
        now.extend(wheels.map(|pose| space.record(&pose, &[0.0; 7])));
    }
    let mut before = now.clone();
    let mut soft = Vec::with_capacity(scene.soft.len());
    for (index, thing) in scene.soft.iter().enumerate() {
        let mut surface = Surface {
            now: Vec::with_capacity(thing.particles()),
            before: Vec::with_capacity(thing.particles()),
            frames: if thing.tears { Vec::with_capacity(job.frames as usize) } else { Vec::new() },
            points: if thing.tears { Vec::new() } else { Vec::with_capacity(thing.particles() * job.frames as usize) },
            faces: Vec::new(),
        };
        sim.particles(index, &mut surface.now)?;
        surface.before.clone_from(&surface.now);
        if !thing.tears {
            surface.faces = sim.faces(index).to_vec();
        }
        soft.push(surface);
    }
    let rate = f64::from(scene.rate);
    let mut records = Vec::with_capacity(now.len() * job.frames as usize);
    for frame in 0..job.frames {
        let at = f64::from(frame) * rate / job.fps;
        while sim.step < at.ceil() as u64 {
            if (job.cancelled)() {
                return Err(Error::Cancelled);
            }
            before.copy_from_slice(&now);
            soft.iter_mut().for_each(|surface| surface.before.clone_from(&surface.now));
            if at.fract() != 0.0 && sim.step + 1 == at.ceil() as u64 {
                sim.water.before_step();
            }
            sim.advance()?;
            for (index, surface) in soft.iter_mut().enumerate() {
                sim.particles(index, &mut surface.now)?;
                for particle in surface.before.len()..surface.now.len() {
                    surface.before.push(surface.before[sim.source(index, particle)]);
                }
            }
            for found in sim.poses() {
                let (index, pose) = found?;
                now[index] = space.record(&pose, &now[index]);
            }
            for (index, pose) in sim.wheels() {
                now[index] = space.record(&pose, &now[index]);
            }
        }
        let past = sim.step as f64 - at;
        let part = (past > 0.0 && sim.step > 0).then_some((1.0 - past) as f32);
        match part {
            Some(t) => records.extend(before.iter().zip(&now).map(|(a, b)| match space.plane {
                Some(_) => std::array::from_fn(|channel| a[channel] + (b[channel] - a[channel]) * t),
                None => blend(*a, *b, t),
            })),
            None => records.extend_from_slice(&now),
        }
        sim.water.record(part);
        (job.progress)(frame + 1);
        for (index, surface) in soft.iter_mut().enumerate() {
            if scene.soft[index].tears {
                surface.frames.push(match part {
                    Some(t) => surface
                        .before
                        .iter()
                        .zip(&surface.now)
                        .map(|(a, b)| std::array::from_fn(|axis| a[axis] + (b[axis] - a[axis]) * t))
                        .collect(),
                    None => surface.now.clone(),
                });
                let faces = sim.faces(index);
                if frame == 0 {
                    surface.faces.reserve(faces.len() * job.frames as usize);
                }
                surface.faces.extend_from_slice(faces);
            } else {
                match part {
                    Some(t) => surface.points.extend(
                        surface
                            .before
                            .iter()
                            .zip(&surface.now)
                            .map(|(a, b)| std::array::from_fn(|axis| a[axis] + (b[axis] - a[axis]) * t)),
                    ),
                    None => surface.points.extend_from_slice(&surface.now),
                }
            }
        }
    }
    for (index, surface) in soft.iter_mut().enumerate() {
        if !scene.soft[index].tears {
            continue;
        }
        let total = surface.now.len();
        surface.points.reserve(total * surface.frames.len());
        for row in std::mem::take(&mut surface.frames) {
            let base = surface.points.len();
            surface.points.extend_from_slice(&row);
            for particle in row.len()..total {
                let copy = surface.points[base + sim.source(index, particle)];
                surface.points.push(copy);
            }
        }
    }
    Ok(Motion { poses: records, soft, water: sim.water.tracks(), contacts: sim.contacts, falls: sim.cast.falls })
}

fn scene(spec: &Value, models: &Models) -> Result<Scene, Error> {
    let fields = spec.as_object().ok_or_else(|| refused("its spec must be an object".to_owned()))?;
    if let Some(field) = fields.keys().find(|field| !SCENE_FIELDS.contains(&field.as_str())) {
        return Err(refused(format!("{field} is not a field; it takes {}", SCENE_FIELDS[1..].join(", "))));
    }
    let gravity = match fields.get("gravity") {
        Some(value) => vector(value).ok_or_else(|| refused(format!("gravity must be [x, y, z], got {value}")))?,
        None => Vector::new(0.0, -9.81, 0.0),
    };
    let rate = match fields.get("stepsPerSecond") {
        Some(value) => value
            .as_u64()
            .filter(|rate| (60..=960).contains(rate))
            .ok_or_else(|| refused(format!("stepsPerSecond must be a whole number from 60 to 960, got {value}")))?
            as u32,
        None => 240,
    };
    let ground = flag(fields, "ground", "ground")?;
    let space = Space::new(fields.get("plane"))?;
    if ground && space.plane.is_some() {
        return Err(refused("ground is at y = 0, the top of a flat scene; give walls a y instead".to_owned()));
    }
    let walls = space.walls(fields.get("walls"))?;
    let wind = wind::fields(fields.get("wind")).map_err(refused)?;
    let none = Map::new();
    let water = water::sources(fields.get("water"))?;
    if !water.is_empty() && space.plane.is_some() {
        return Err(refused("water needs a 3D scene without plane".to_owned()));
    }
    let without_bodies = soft::declares(fields) || !water.is_empty();
    let listed = match fields.get("bodies") {
        Some(Value::Object(listed)) => listed,
        Some(_) => return Err(refused("bodies must be an object of body groups".to_owned())),
        None if without_bodies => &none,
        None => return Err(refused("bodies is missing".to_owned())),
    };
    if listed.is_empty() && !without_bodies {
        return Err(refused("bodies is empty".to_owned()));
    }
    if listed.len() > MAX_TRACKS {
        return Err(refused(format!("{} body groups; the limit is {MAX_TRACKS}", listed.len())));
    }
    let mut names: Vec<&String> = listed.keys().collect();
    names.sort();
    let mut groups = Vec::new();
    let mut rigs = Vec::new();
    let mut count = 0;
    for name in names {
        if listed[name].get("rig").is_some() {
            let (rig, mut bones) = rig::rig(name, &listed[name], count, space, models)?;
            count += bones.len();
            groups.append(&mut bones);
            rigs.push(rig);
            continue;
        }
        let group = group(name, &listed[name], space, models)?;
        count += group.bodies.len();
        groups.push(group);
    }
    if count > MAX_BODIES {
        return Err(refused(format!("{count} bodies; the limit is {MAX_BODIES}")));
    }
    rig::find_hitters(&mut rigs, &groups)?;
    let events = events::settings(fields.get("events"))?;
    let joints = joints::joints(fields.get("joints"), &groups, space)?;
    let soft = soft::soft_bodies(fields, &groups, space)?;
    arm::check(&groups, &joints)?;
    let vehicle = vehicle::vehicle(fields.get("vehicle"), &groups, space)?;
    let tracks = listed.len() + rigs.len();
    if vehicle.is_some() && tracks >= MAX_TRACKS {
        return Err(refused(format!("{tracks} body groups and a vehicle; the limit is {}", MAX_TRACKS - 1)));
    }
    let soft_tracks: usize = soft.iter().map(|soft| 1 + usize::from(soft.faces_name().is_some())).sum();
    let tracks = listed.len() + rigs.len() + soft_tracks + water.len() + usize::from(vehicle.is_some());
    if tracks > MAX_TRACKS {
        return Err(refused(format!(
            "{tracks} tracks; the limit is {MAX_TRACKS}: a rig, cloth, jelly or balloon takes two, all else one"
        )));
    }
    release::check(&groups)?;
    let links = release::links(&groups)?;
    let bursts = burst::bursts(fields.get("burst"), space)?;
    Ok(Scene {
        gravity,
        rate,
        ground,
        walls,
        wind,
        space,
        joints,
        groups,
        links,
        bursts,
        rigs,
        soft,
        water,
        events,
        vehicle,
    })
}

fn group(name: &str, value: &Value, space: Space, models: &Models) -> Result<Group, Error> {
    let at = format!("bodies.{name}");
    let fields = value.as_object().ok_or_else(|| refused(format!("{at} must be an object")))?;
    let shape_name = fields.get("shape").unwrap_or(&Value::Null);
    let (shape, scale, own) = match space.plane {
        Some(_) => flat_shape(&at, shape_name, fields, space)?,
        None => {
            match shape_name.as_object().filter(|shape| shape.len() == 1).and_then(|shape| shape["hull"].as_str()) {
                Some(source) => (models.hull(&at, source)?, None, &[][..]),
                None => shape(&at, shape_name, fields)?,
            }
        }
    };
    if let Some(field) =
        fields.keys().find(|field| !BODY_FIELDS.contains(&field.as_str()) && !own.contains(&field.as_str()))
    {
        let shape = shape_name.as_str().unwrap_or("model");
        return Err(refused(format!("{at}.{field} is not a field of a {shape}")));
    }
    let kind = match fields.get("type") {
        None => RigidBodyType::Dynamic,
        Some(value) => match value.as_str() {
            Some("dynamic") => RigidBodyType::Dynamic,
            Some("fixed") => RigidBodyType::Fixed,
            Some("kinematic") => RigidBodyType::KinematicPositionBased,
            _ => return Err(refused(format!("{at}.type must be dynamic, fixed or kinematic, got {value}"))),
        },
    };
    if kind != RigidBodyType::Dynamic && fields.contains_key("release") {
        return Err(refused(format!("{at}.release is only for a dynamic body")));
    }
    if kind != RigidBodyType::Dynamic && fields.contains_key("supports") {
        return Err(refused(format!("{at}.supports is only for a dynamic body")));
    }
    let path = if kind == RigidBodyType::KinematicPositionBased {
        if let Some(field) = PLACED_BY_PATH.iter().find(|field| fields.contains_key(**field)) {
            return Err(refused(format!("{at}.{field} is not a field of a kinematic body; its path places it")));
        }
        Some(Path::new(&format!("{at}.path"), fields.get("path"), space)?)
    } else if fields.contains_key("path") {
        return Err(refused(format!("{at}.path is only for a kinematic body")));
    } else {
        None
    };
    let amount = |field: &str, default: f32| match fields.get(field) {
        None => Ok(default),
        Some(value) => number(value)
            .filter(|amount| *amount >= 0.0)
            .ok_or_else(|| refused(format!("{at}.{field} must be 0 or more, got {value}"))),
    };
    Ok(Group {
        name: name.to_owned(),
        shape,
        scale,
        kind,
        density: match fields.get("density") {
            Some(value) => above_zero(&format!("{at}.density"), Some(value))?,
            None => 1.0,
        },
        friction: amount("friction", 0.5)?,
        restitution: amount("restitution", 0.0)?,
        ccd: flag(fields, "ccd", &format!("{at}.ccd"))?,
        drag: amount("drag", 1.0)?,
        disc: match (space.plane, shape_name.as_str()) {
            (Some(_), Some("sphere")) => Some(space.length(above_zero(&format!("{at}.radius"), fields.get("radius"))?)),
            _ => None,
        },
        bodies: match &path {
            Some(path) => vec![driven(&at, path, fields)?],
            None => bodies(&at, fields, space)?,
        },
        path,
        goal: arm::goal(&at, fields.get("goal"), space)?,
        hit: release::hit(&at, fields.get("release"))?,
        supports: flag(fields, "supports", &format!("{at}.supports"))?,
        neighbors: release::neighbors(&at, fields)?,
    })
}

type Shaped = (SharedShape, Option<[f32; 3]>, &'static [&'static str]);

fn shape(at: &str, name: &Value, fields: &Map<String, Value>) -> Result<Shaped, Error> {
    let length = |field: &str| above_zero(&format!("{at}.{field}"), fields.get(field));
    Ok(match name.as_str() {
        Some("box") => {
            let value = fields.get("size").ok_or_else(|| refused(format!("{at}.size is missing")))?;
            let size = vector(value)
                .filter(|size| size.x > 0.0 && size.y > 0.0 && size.z > 0.0)
                .ok_or_else(|| refused(format!("{at}.size must be three numbers above 0, got {value}")))?;
            (SharedShape::cuboid(size.x / 2.0, size.y / 2.0, size.z / 2.0), Some(size.to_array()), &["size"])
        }
        Some("sphere") => {
            let radius = length("radius")?;
            (SharedShape::ball(radius), Some([radius; 3]), &["radius"])
        }
        Some("capsule") => {
            (SharedShape::capsule_y(length("height")? / 2.0, length("radius")?), None, &["radius", "height"])
        }
        Some("cylinder") => {
            (SharedShape::cylinder(length("height")? / 2.0, length("radius")?), None, &["radius", "height"])
        }
        Some("cone") => (SharedShape::cone(length("height")? / 2.0, length("radius")?), None, &["radius", "height"]),
        Some("hull") => {
            let value = fields.get("points").ok_or_else(|| refused(format!("{at}.points is missing")))?;
            let points: Option<Vec<Vector>> = value.as_array().and_then(|points| points.iter().map(vector).collect());
            let points = points.ok_or_else(|| refused(format!("{at}.points must be a list of [x, y, z]")))?;
            let hull = solid(&points).ok_or_else(|| refused(format!("{at}.points do not enclose a volume")))?;
            (hull, None, &["points"])
        }
        _ => {
            return Err(refused(format!(
                "{at}.shape must be box, sphere, capsule, cylinder, cone or hull, got {name}"
            )));
        }
    })
}

fn solid(points: &[Vector]) -> Option<SharedShape> {
    (points.len() >= 4)
        .then(|| SharedShape::convex_hull(points))
        .flatten()
        .filter(|hull| hull.mass_properties(1.0).mass() > 0.0)
}

fn flat_shape(at: &str, name: &Value, fields: &Map<String, Value>, space: Space) -> Result<Shaped, Error> {
    let length =
        |field: &str| above_zero(&format!("{at}.{field}"), fields.get(field)).map(|length| space.length(length));
    Ok(match name.as_str() {
        Some("box") => {
            let value = fields.get("size").ok_or_else(|| refused(format!("{at}.size is missing")))?;
            let [width, height] = space::range(value)
                .filter(|size| size.iter().all(|side| *side > 0.0))
                .ok_or_else(|| refused(format!("{at}.size must be two numbers above 0, got {value}")))?
                .map(|side| space.length(side));
            (SharedShape::cuboid(width / 2.0, height / 2.0, space::HALF_DEPTH), None, &["size"])
        }
        Some("sphere") => (SharedShape::ball(length("radius")?), None, &["radius"]),
        Some("capsule") => {
            (SharedShape::capsule_y(length("height")? / 2.0, length("radius")?), None, &["radius", "height"])
        }
        Some("hull") => {
            let value = fields.get("points").ok_or_else(|| refused(format!("{at}.points is missing")))?;
            let points: Option<Vec<Vector>> =
                value.as_array().and_then(|points| points.iter().map(|point| space.point(point)).collect());
            let points = points.ok_or_else(|| refused(format!("{at}.points must be a list of [x, y]")))?;
            let extruded: Vec<Vector> = [-space::HALF_DEPTH, space::HALF_DEPTH]
                .into_iter()
                .flat_map(|z| points.iter().map(move |point| Vector::new(point.x, point.y, z)))
                .collect();
            let hull = (points.len() >= 3)
                .then(|| SharedShape::convex_hull(&extruded))
                .flatten()
                .filter(|hull| hull.mass_properties(1.0).mass() > 0.0)
                .ok_or_else(|| refused(format!("{at}.points do not enclose an area")))?;
            (hull, None, &["points"])
        }
        _ => {
            return Err(refused(format!(
                "{at}.shape must be box, sphere, capsule or hull in a flat scene, got {name}"
            )));
        }
    })
}

fn driven(at: &str, path: &Path, fields: &Map<String, Value>) -> Result<Body, Error> {
    let start = match fields.get("start") {
        None => 0,
        Some(value) => {
            frame(value).ok_or_else(|| refused(format!("{at}.start must be a whole frame from 0, got {value}")))?
        }
    };
    let (pose, degrees) = path.at(f64::from(start));
    Ok(Body { pose, degrees, velocity: Vector::ZERO, spin: Vector::ZERO, start, release: None })
}

fn frame(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|frame| u32::try_from(frame).ok())
}

fn bodies(at: &str, fields: &Map<String, Value>, space: Space) -> Result<Vec<Body>, Error> {
    let at_field = |field: &str| format!("{at}.{field}");
    let value = fields.get("positions").filter(|value| !value.is_null());
    let value = value.ok_or_else(|| refused(format!("{} is missing", at_field("positions"))))?;
    let count = if is_list(value, true) { value.as_array().map_or(1, Vec::len) } else { 1 };
    if count == 0 {
        return Err(refused(format!("{} is empty", at_field("positions"))));
    }
    let point = space.shape_of_a_point();
    let points = |field: &str| {
        per_body(at_field(field), fields.get(field), count, true, &format!("be {point}"), |value| space.point(value))
    };
    let angles = |field: &str| {
        let must = if space.plane.is_some() { "be degrees" } else { "be [x, y, z]" };
        let read = |value: &Value| space.angles(value);
        per_body(at_field(field), fields.get(field), count, space.angles_are_lists(), must, read)
    };
    let positions = points("positions")?;
    let rotations = angles("rotations")?;
    let velocities = points("velocity")?;
    let spins = angles("spin")?;
    let starts = per_body(at_field("start"), fields.get("start"), count, false, "be a whole frame from 0", frame)?;
    let release = fields.get("release").filter(|value| !value.is_object());
    let releases = per_body(at_field("release"), release, count, false, "be a whole frame from 0", |value| {
        frame(value).map(Some)
    })?;
    Ok((0..count)
        .map(|item| Body {
            pose: Pose::from_parts(positions[item], space::turn(rotations[item])),
            degrees: rotations[item],
            velocity: velocities[item],
            spin: Vector::from_array(spins[item].to_array().map(f32::to_radians)),
            start: starts[item],
            release: releases[item],
        })
        .collect())
}

fn is_list(value: &Value, triple: bool) -> bool {
    value.as_array().is_some_and(|items| !triple || items.first().is_none_or(Value::is_array))
}

fn per_body<T: Copy + Default>(
    at: String,
    value: Option<&Value>,
    count: usize,
    triple: bool,
    must: &str,
    read: impl Fn(&Value) -> Option<T>,
) -> Result<Vec<T>, Error> {
    let Some(value) = value else { return Ok(vec![T::default(); count]) };
    let one = |at: &str, value: &Value| read(value).ok_or_else(|| refused(format!("{at} must {must}, got {value}")));
    if !is_list(value, triple) {
        return Ok(vec![one(&at, value)?; count]);
    }
    let items = value.as_array().map(Vec::as_slice).unwrap_or_default();
    if items.len() != count {
        return Err(refused(format!("{at} has {} values for {count} bodies", items.len())));
    }
    items.iter().enumerate().map(|(item, value)| one(&format!("{at}[{item}]"), value)).collect()
}

fn number(value: &Value) -> Option<f32> {
    value.as_f64().map(|number| number as f32).filter(|number| number.is_finite())
}

fn vector(value: &Value) -> Option<Vector> {
    match value.as_array()?.as_slice() {
        [x, y, z] => Some(Vector::new(number(x)?, number(y)?, number(z)?)),
        _ => None,
    }
}

fn above_zero(at: &str, value: Option<&Value>) -> Result<f32, Error> {
    let value = value.ok_or_else(|| refused(format!("{at} is missing")))?;
    number(value).filter(|number| *number > 0.0).ok_or_else(|| refused(format!("{at} must be above 0, got {value}")))
}

fn flag(fields: &Map<String, Value>, field: &str, at: &str) -> Result<bool, Error> {
    match fields.get(field) {
        None => Ok(false),
        Some(value) => value.as_bool().ok_or_else(|| refused(format!("{at} must be true or false, got {value}"))),
    }
}
