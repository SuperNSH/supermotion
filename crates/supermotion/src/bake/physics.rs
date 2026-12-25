use rapier3d::{
    dynamics::{RigidBodyBuilder, RigidBodyHandle, RigidBodyType},
    geometry::{ColliderBuilder, SharedShape},
    math::{Pose, Rotation, Vector},
    pipeline::{ActiveEvents, PhysicsWorld},
};
use serde_json::{Map, Value};
use supermotion_3d::bake::{BakeData, MAX_BYTES, TrackData, Values, blend};

use super::{Job, Kind};
use crate::Error;

mod events;

pub(super) const KIND: Kind = Kind { name: "physics", version: 1, inputs: |_| Vec::new(), run };

const MAX_BODIES: usize = 10_000;
const SCENE_FIELDS: [&str; 6] = ["kind", "gravity", "stepsPerSecond", "ground", "bodies", "events"];
const BODY_FIELDS: [&str; 11] = [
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
];

struct Scene {
    gravity: Vector,
    rate: u32,
    ground: bool,
    groups: Vec<Group>,
    events: events::Settings,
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
    bodies: Vec<Body>,
}

impl Group {
    fn names(&self) -> impl Iterator<Item = String> {
        (0..self.bodies.len()).map(|item| format!("{}[{item}]", self.name))
    }
}

struct Body {
    pose: Pose,
    velocity: Vector,
    spin: Vector,
    start: u32,
}

fn refused(why: String) -> Error {
    Error::invalid(format!("physics: {why}"))
}

fn run(job: &Job) -> Result<BakeData, Error> {
    let scene = scene(job.spec)?;
    let count: usize = scene.groups.iter().map(|group| group.bodies.len()).sum();
    if count as u64 * u64::from(job.frames) * 7 * 4 > MAX_BYTES as u64 {
        return Err(refused(format!(
            "{count} bodies over {} frames is over the {} MiB limit: lower the count or the duration",
            job.frames,
            MAX_BYTES >> 20
        )));
    }
    let (poses, contacts) = simulate(&scene, job)?;
    let events = contacts.events(&scene.events, scene.rate, job.fps, job.frames);
    let mut tracks = Vec::new();
    let mut first = 0;
    for group in &scene.groups {
        let items = group.bodies.len();
        let values = poses.chunks(count).flat_map(|frame| &frame[first..first + items]).flatten().copied().collect();
        let late = group.bodies.iter().any(|body| body.start > 0);
        tracks.push(TrackData {
            name: group.name.clone(),
            items: items as u32,
            values: Values::Pose(values),
            names: group.names().collect(),
            scale: group.scale.map(|scale| vec![scale; items]),
            start: late.then(|| group.bodies.iter().map(|body| body.start).collect()),
        });
        first += items;
    }
    Ok(BakeData {
        kind: KIND.name.to_owned(),
        frames: job.frames,
        fps: job.fps,
        tracks,
        event_kinds: if events.is_empty() { Vec::new() } else { vec!["hit".to_owned()] },
        event_names: if events.is_empty() { Vec::new() } else { scene.groups.iter().flat_map(Group::names).collect() },
        events,
    })
}

fn values_of(pose: &Pose) -> [f32; 7] {
    let (at, turn) = (pose.translation, pose.rotation);
    [at.x, at.y, at.z, turn.x, turn.y, turn.z, turn.w]
}

fn simulate(scene: &Scene, job: &Job) -> Result<(Vec<[f32; 7]>, events::Contacts), Error> {
    let mut contacts = events::Contacts::default();
    let mut world = PhysicsWorld::new();
    world.gravity = scene.gravity;
    world.integration_parameters.dt = 1.0 / scene.rate as f32;
    if scene.ground {
        world.insert_collider(ColliderBuilder::new(SharedShape::halfspace(Vector::Y)), None);
    }
    let bodies: Vec<(&Group, usize, &Body)> = scene
        .groups
        .iter()
        .flat_map(|group| group.bodies.iter().enumerate().map(move |(item, body)| (group, item, body)))
        .collect();
    let rate = f64::from(scene.rate);
    let mut waiting: Vec<(u64, usize)> = bodies
        .iter()
        .enumerate()
        .map(|(index, (_, _, body))| ((f64::from(body.start) * rate / job.fps).floor() as u64, index))
        .collect();
    waiting.sort_unstable();
    let mut waiting = waiting.into_iter().peekable();
    let mut live: Vec<(usize, RigidBodyHandle)> = Vec::new();
    let mut now: Vec<[f32; 7]> = bodies.iter().map(|(_, _, body)| values_of(&body.pose)).collect();
    let mut before = now.clone();
    let mut step = 0u64;
    let mut poses = Vec::with_capacity(bodies.len() * job.frames as usize);
    for frame in 0..job.frames {
        let at = f64::from(frame) * rate / job.fps;
        while step < at.ceil() as u64 {
            if (job.cancelled)() {
                return Err(Error::Cancelled);
            }
            while let Some((_, index)) = waiting.next_if(|(due, _)| *due <= step) {
                let (group, _, body) = bodies[index];
                let builder = RigidBodyBuilder::new(group.kind)
                    .pose(body.pose)
                    .linvel(body.velocity)
                    .angvel(body.spin)
                    .ccd_enabled(group.ccd);
                let collider = ColliderBuilder::new(group.shape.clone())
                    .density(group.density)
                    .friction(group.friction)
                    .restitution(group.restitution)
                    .user_data(index as u128 + 1)
                    .active_events(ActiveEvents::COLLISION_EVENTS);
                live.push((index, world.insert(builder, collider).0));
            }
            before.copy_from_slice(&now);
            contacts.at_step(step);
            world.step_with_events(&(), &contacts);
            step += 1;
            let lost = world.quarantine().bodies();
            for &(index, handle) in &live {
                let values = values_of(world.bodies[handle].position());
                if lost.contains(&handle) || !values.iter().all(|value| value.is_finite()) {
                    let (group, item, _) = bodies[index];
                    return Err(refused(format!(
                        "body {}[{item}] left the finite range at {:.1} s; lower the speed or raise stepsPerSecond",
                        group.name,
                        step as f64 / rate
                    )));
                }
                now[index] = values;
            }
        }
        let past = step as f64 - at;
        if past > 0.0 && step > 0 {
            let t = (1.0 - past) as f32;
            poses.extend(before.iter().zip(&now).map(|(a, b)| blend(*a, *b, t)));
        } else {
            poses.extend_from_slice(&now);
        }
    }
    Ok((poses, contacts))
}

fn scene(spec: &Value) -> Result<Scene, Error> {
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
    let listed = match fields.get("bodies") {
        Some(Value::Object(listed)) => listed,
        Some(_) => return Err(refused("bodies must be an object of body groups".to_owned())),
        None => return Err(refused("bodies is missing".to_owned())),
    };
    if listed.is_empty() {
        return Err(refused("bodies is empty".to_owned()));
    }
    let mut names: Vec<&String> = listed.keys().collect();
    names.sort();
    let mut groups = Vec::new();
    let mut count = 0;
    for name in names {
        let group = group(name, &listed[name])?;
        count += group.bodies.len();
        groups.push(group);
    }
    if count > MAX_BODIES {
        return Err(refused(format!("{count} bodies; the limit is {MAX_BODIES}")));
    }
    let events = events::settings(fields.get("events"))?;
    Ok(Scene { gravity, rate, ground, groups, events })
}

fn group(name: &str, value: &Value) -> Result<Group, Error> {
    let at = format!("bodies.{name}");
    let fields = value.as_object().ok_or_else(|| refused(format!("{at} must be an object")))?;
    let shape_name = fields.get("shape").unwrap_or(&Value::Null);
    let (shape, scale, own) = shape(&at, shape_name, fields)?;
    if let Some(field) =
        fields.keys().find(|field| !BODY_FIELDS.contains(&field.as_str()) && !own.contains(&field.as_str()))
    {
        let shape = shape_name.as_str().unwrap_or_default();
        return Err(refused(format!("{at}.{field} is not a field of a {shape}")));
    }
    let kind = match fields.get("type") {
        None => RigidBodyType::Dynamic,
        Some(value) => match value.as_str() {
            Some("dynamic") => RigidBodyType::Dynamic,
            Some("fixed") => RigidBodyType::Fixed,
            _ => return Err(refused(format!("{at}.type must be dynamic or fixed, got {value}"))),
        },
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
        bodies: bodies(&at, fields)?,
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
            let hull = (points.len() >= 4)
                .then(|| SharedShape::convex_hull(&points))
                .flatten()
                .filter(|hull| hull.mass_properties(1.0).mass() > 0.0)
                .ok_or_else(|| refused(format!("{at}.points do not enclose a volume")))?;
            (hull, None, &["points"])
        }
        _ => {
            return Err(refused(format!(
                "{at}.shape must be box, sphere, capsule, cylinder, cone or hull, got {name}"
            )));
        }
    })
}

fn bodies(at: &str, fields: &Map<String, Value>) -> Result<Vec<Body>, Error> {
    let at_field = |field: &str| format!("{at}.{field}");
    let value = fields.get("positions").filter(|value| !value.is_null());
    let value = value.ok_or_else(|| refused(format!("{} is missing", at_field("positions"))))?;
    let count = if is_list(value, true) { value.as_array().map_or(1, Vec::len) } else { 1 };
    if count == 0 {
        return Err(refused(format!("{} is empty", at_field("positions"))));
    }
    let triples = |field: &str| per_body(at_field(field), fields.get(field), count, true, "be [x, y, z]", vector);
    let positions = per_body(at_field("positions"), Some(value), count, true, "be [x, y, z]", vector)?;
    let rotations = triples("rotations")?;
    let velocities = triples("velocity")?;
    let spins = triples("spin")?;
    let starts = per_body(at_field("start"), fields.get("start"), count, false, "be a whole frame from 0", |value| {
        value.as_u64().and_then(|frame| u32::try_from(frame).ok())
    })?;
    Ok((0..count)
        .map(|item| {
            let [x, y, z] = rotations[item].to_array().map(f32::to_radians);
            // why: the order Mesh's rotation prop uses, so a baked body and a placed mesh turn alike.
            let turn = Rotation::from_rotation_y(y) * Rotation::from_rotation_x(x) * Rotation::from_rotation_z(z);
            Body {
                pose: Pose::from_parts(positions[item], turn),
                velocity: velocities[item],
                spin: Vector::from_array(spins[item].to_array().map(f32::to_radians)),
                start: starts[item],
            }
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
