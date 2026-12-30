use std::{collections::BTreeSet, f32::consts::TAU};

use glam::{Mat4, Quat, Vec2, Vec3};
use serde_json::Value;
use supermotion_3d::{
    ModelAsset, NodePoses,
    bake::{BakeData, MAX_BYTES, TrackData, Values},
    noise::{FieldSpec, field},
};

use super::{
    Job, Kind, bones,
    physics::wind,
    puppet::{self, Fields, Moment, Puppet, children, known, number, number_or, record, vector, vector_or},
};
use crate::Error;

pub(super) const KIND: Kind = Kind {
    name: "springs",
    version: 2,
    inputs: |spec| spec["model"].as_str().map(str::to_owned).into_iter().collect(),
    run,
};

const FIELDS: [&str; 5] = ["kind", "model", "chains", "colliders", "wind"];
const CHAIN_FIELDS: [&str; 9] = ["from", "to", "tail", "stiffness", "damping", "gravity", "radius", "drag", "limit"];
const TICKS_PER_SECOND: f64 = 240.0;
const SETTLE_SECONDS: f64 = 2.0;
const PASSES: usize = 8;
const GRAVITY: f32 = 9.81;
const SHORTEST: f32 = 1e-6;

struct Springs {
    puppet: Puppet,
    chains: Vec<Chain>,
    colliders: Vec<Collider>,
    wind: Option<Vec<FieldSpec>>,
}

struct Chain {
    links: Vec<Link>,
    frequency: f32,
    damping: f32,
    gravity: f32,
    drag: f32,
    limit: Option<f32>,
}

struct Link {
    node: usize,
    next: Option<usize>,
    tail: Vec3,
    upright: Quat,
    keep: Vec<f32>,
    state: Option<State>,
}

#[derive(Clone, Copy)]
struct State {
    point: Vec3,
    velocity: Vec3,
    goal: Vec3,
}

enum Collider {
    Capsule { node: Option<usize>, ends: [Vec3; 2], radius: f32 },
    Plane { normal: Vec3, distance: f32 },
}

enum Solid {
    Capsule([Vec3; 2]),
    Plane { normal: Vec3, distance: f32 },
}

struct Tick<'a> {
    asset: &'a ModelAsset,
    placement: Mat4,
    solids: &'a [Solid],
    wind: Option<&'a [FieldSpec]>,
    time: f64,
    step: f32,
}

fn refused(why: String) -> Error {
    Error::invalid(format!("springs: {why}"))
}

fn run(job: &Job) -> Result<BakeData, Error> {
    let mut springs = read(job).map_err(refused)?;
    let nodes: Vec<usize> = springs.chains.iter().flat_map(|chain| &chain.links).map(|link| link.node).collect();
    if nodes.len() as u64 * u64::from(job.frames) * 28 > MAX_BYTES as u64 {
        return Err(refused(format!(
            "{} nodes over {} frames is over the {} MiB limit: lower the count or the duration",
            nodes.len(),
            job.frames,
            MAX_BYTES >> 20
        )));
    }
    let mut names = Vec::with_capacity(nodes.len());
    for &node in &nodes {
        names.push(springs.puppet.unique_name(node).map_err(refused)?.to_owned());
    }
    let ticks = (TICKS_PER_SECOND / job.fps).ceil().max(1.0) as u32;
    let step = 1.0 / (job.fps * f64::from(ticks));
    let mut local = Vec::new();
    for _ in 0..(SETTLE_SECONDS / step).ceil() as u32 {
        local = springs.advance(Moment::START, step as f32).map_err(refused)?;
    }
    let mut values = Vec::with_capacity(nodes.len() * job.frames as usize * 7);
    for frame in 0..job.frames {
        if (job.cancelled)() {
            return Err(Error::Cancelled);
        }
        if frame > 0 {
            for tick in 1..=ticks {
                let at = f64::from(frame - 1) + f64::from(tick) / f64::from(ticks);
                local = springs.advance(Moment::new(at, job.fps), step as f32).map_err(refused)?;
            }
        }
        values.extend(nodes.iter().flat_map(|&node| record(&local[node])));
        (job.progress)(frame + 1);
    }
    Ok(BakeData {
        kind: KIND.name.to_owned(),
        frames: job.frames,
        fps: job.fps,
        tracks: vec![TrackData {
            name: "nodes".to_owned(),
            items: nodes.len() as u32,
            values: Values::Pose(values),
            names,
            scale: None,
            start: None,
        }],
        events: Vec::new(),
        event_kinds: Vec::new(),
        event_names: Vec::new(),
    })
}

fn read(job: &Job) -> Result<Springs, String> {
    let fields = known("spec", job.spec, &[&FIELDS[..], &puppet::FIELDS[..]].concat())?;
    let source = fields.get("model").and_then(Value::as_str).ok_or("model must be a model file")?;
    let [file] = job.files else {
        return Err(format!("the model {source} could not be read; it must be a file, not a data: URI"));
    };
    let asset = puppet::load(file).map_err(|why| format!("{source}: {why}"))?;
    let puppet = Puppet::read(asset, &fields)?;
    let rest = puppet.rest()?;
    let colliders = match fields.get("colliders") {
        Some(value) => puppet::listed("colliders", value, |at, value| collider(at, value, &puppet, &rest))?,
        None => Vec::new(),
    };
    let listed = fields.get("chains").and_then(Value::as_object).filter(|chains| !chains.is_empty());
    let listed = listed.ok_or("chains must be an object of chains, such as { tail: { from: \"Hair_01\" } }")?;
    let mut names: Vec<&String> = listed.keys().collect();
    names.sort();
    let mut chains = Vec::new();
    let mut taken = BTreeSet::new();
    for name in names {
        let at = format!("chains.{name}");
        let chain = chain(&at, &listed[name], &puppet, &rest, &colliders)?;
        if let Some(link) = chain.links.iter().find(|link| !taken.insert(link.node)) {
            let node = puppet.asset.node_name(link.node).unwrap_or_default();
            return Err(format!("{at} moves \"{node}\", which another chain already moves"));
        }
        chains.push(chain);
    }
    let depth = |chain: &Chain| puppet.asset.node_order().iter().position(|node| *node == chain.links[0].node);
    chains.sort_by_key(depth);
    Ok(Springs { chains, colliders, wind: wind::fields(fields.get("wind"))?, puppet })
}

fn path_down(at: &str, fields: &Fields, puppet: &Puppet) -> Result<Vec<usize>, String> {
    let name = |field: &str| match fields.get(field) {
        None => Ok(None),
        Some(value) => {
            let name = value.as_str().ok_or_else(|| format!("{at}.{field} must be a node name, got {value}"))?;
            puppet.node(name).map(Some).map_err(|why| format!("{at}.{field}: {why}"))
        }
    };
    let asset = &puppet.asset;
    let from = name("from")?.ok_or_else(|| format!("{at}.from is missing"))?;
    if let Some(to) = name("to")? {
        let mut nodes = vec![to];
        while let Some(&node) = nodes.last().filter(|node| **node != from) {
            let parent = asset.node_parent(node);
            nodes.push(parent.ok_or_else(|| format!("{at}.to is not under {at}.from in the model"))?);
        }
        nodes.reverse();
        return Ok(nodes);
    }
    let mut nodes = vec![from];
    let mut node = from;
    loop {
        let mut next = children(asset, node);
        match (next.next(), next.next()) {
            (None, _) => return Ok(nodes),
            (Some(only), None) => node = only,
            (Some(_), Some(_)) => {
                let name = asset.node_name(node).unwrap_or("a node");
                return Err(format!("{at} branches at \"{name}\"; name its last node with to"));
            }
        }
        nodes.push(node);
    }
}

fn chain(at: &str, value: &Value, puppet: &Puppet, rest: &NodePoses, colliders: &[Collider]) -> Result<Chain, String> {
    let fields = known(at, value, &CHAIN_FIELDS)?;
    let amount = |field: &str, default: f32, most: f32| {
        let amount = number_or(at, &fields, field, default)?;
        if (0.0..=most).contains(&amount) {
            return Ok(amount);
        }
        let most = if most == f32::MAX { "0 or more".to_owned() } else { format!("from 0 to {most}") };
        Err(format!("{at}.{field} must be {most}, got {amount}"))
    };
    let nodes = path_down(at, &fields, puppet)?;
    let tail = amount("tail", 0.0, f32::MAX)?;
    if nodes.len() < 2 && tail == 0.0 {
        return Err(format!("{at} is one node; give it a tail, its length in metres"));
    }
    let radius = amount("radius", 0.0, f32::MAX)?;
    let stiffness = amount("stiffness", 0.3, 1.0)?;
    let limit = match fields.get("limit") {
        Some(_) => Some(Vec2::from_angle(amount("limit", 180.0, 180.0)?.to_radians()).x),
        None => None,
    };
    let placement = puppet.placement(Moment::START);
    let mut links = Vec::new();
    for (index, &node) in nodes.iter().enumerate() {
        let next = nodes.get(index + 1).copied();
        if next.is_none() && tail == 0.0 {
            break;
        }
        let (_, upright, _) = rest.world[node].to_scale_rotation_translation();
        let (_, turn, along) = rest.local[node].to_scale_rotation_translation();
        let end = turn.inverse() * along.normalize_or(Vec3::NEG_Y) * tail;
        let world = placement * rest.world[node];
        let goal = match next {
            Some(next) => world.transform_point3(rest.local[next].w_axis.truncate()),
            None => world.w_axis.truncate() + world.to_scale_rotation_translation().1 * end,
        };
        let name = puppet.unique_name(node)?;
        if (goal - world.w_axis.truncate()).length() <= SHORTEST {
            return Err(format!("{at}: \"{name}\" and the node after it are at the same place"));
        }
        let keep = colliders
            .iter()
            .map(|collider| match collider {
                Collider::Capsule { node: Some(on), ends, radius: own } => {
                    let ends = ends.map(|end| (placement * rest.world[*on]).transform_point3(end));
                    (own + radius).min(goal.distance(nearest(ends, goal)))
                }
                Collider::Capsule { radius: own, .. } => own + radius,
                Collider::Plane { .. } => radius,
            })
            .collect();
        links.push(Link { node, next, tail: end, upright, keep, state: None });
    }
    Ok(Chain {
        links,
        frequency: TAU * (0.5 + 7.5 * stiffness * stiffness),
        damping: amount("damping", 0.5, f32::MAX)?,
        gravity: number_or(at, &fields, "gravity", 0.0)? * GRAVITY,
        drag: amount("drag", 1.0, f32::MAX)?,
        limit,
    })
}

fn collider(at: &str, value: &Value, puppet: &Puppet, rest: &NodePoses) -> Result<Collider, String> {
    let on_node = |name: &str, radius: Option<f32>| {
        let node = puppet.node(name).map_err(|why| format!("{at}: {why}"))?;
        let whole = bones::fit(&puppet.asset, &rest.world, None).ok();
        let whole = whole.and_then(|fitted| fitted.bones.into_iter().find(|bone| bone.node == node));
        let bone = match whole {
            Some(bone) => bone,
            None => bones::fit(&puppet.asset, &rest.world, Some(&[name.to_owned()]))
                .map_err(|why| format!("{at}: {why}"))?
                .bones
                .swap_remove(0),
        };
        let inward = rest.world[node].inverse();
        let (scale, _, _) = puppet.placement(Moment::START).to_scale_rotation_translation();
        Ok(Collider::Capsule {
            node: Some(node),
            ends: [bone.from, bone.to].map(|end| inward.transform_point3(end)),
            radius: radius.unwrap_or(bone.radius * scale.x),
        })
    };
    if let Some(name) = value.as_str() {
        return on_node(name, None);
    }
    let fields = known(at, value, &["node", "radius", "position", "from", "to", "normal", "distance"])?;
    let only = |own: &[&str]| match fields.keys().find(|field| !own.contains(&field.as_str())) {
        Some(field) => Err(format!("{at}.{field} cannot be used with {}", own[0])),
        None => Ok(()),
    };
    if let Some(normal) = fields.get("normal") {
        only(&["normal", "distance"])?;
        let normal = vector(normal).and_then(Vec3::try_normalize);
        return Ok(Collider::Plane {
            normal: normal.ok_or_else(|| format!("{at}.normal must be a direction"))?,
            distance: number_or(at, &fields, "distance", 0.0)?,
        });
    }
    let radius = match fields.get("radius") {
        Some(value) => {
            let radius = number(value).filter(|radius| *radius > 0.0);
            Some(radius.ok_or_else(|| format!("{at}.radius must be above 0, got {value}"))?)
        }
        None => None,
    };
    if let Some(node) = fields.get("node") {
        only(&["node", "radius"])?;
        return on_node(node.as_str().ok_or_else(|| format!("{at}.node must be a node name, got {node}"))?, radius);
    }
    let radius = radius.ok_or_else(|| format!("{at}.radius is missing"))?;
    let ends = if fields.contains_key("position") {
        only(&["position", "radius"])?;
        [vector_or(at, &fields, "position", Vec3::ZERO)?; 2]
    } else if fields.contains_key("from") && fields.contains_key("to") {
        [vector_or(at, &fields, "from", Vec3::ZERO)?, vector_or(at, &fields, "to", Vec3::ZERO)?]
    } else {
        return Err(format!("{at} needs a node, a position, from and to, or a normal"));
    };
    Ok(Collider::Capsule { node: None, ends, radius })
}

fn nearest([from, to]: [Vec3; 2], point: Vec3) -> Vec3 {
    let along = to - from;
    let length = along.length_squared();
    let share = if length > 0.0 { ((point - from).dot(along) / length).clamp(0.0, 1.0) } else { 0.0 };
    from + along * share
}

fn within(way: Vec3, axis: Vec3, most: f32) -> Vec3 {
    let most = most.clamp(-1.0, 1.0);
    let along = way.dot(axis);
    if along <= most {
        return way;
    }
    let aside = (way - axis * along).try_normalize().unwrap_or_else(|| axis.any_orthonormal_vector());
    (axis * most + aside * (1.0 - most * most).sqrt()).normalize()
}

fn clear(way: Vec3, joint: Vec3, length: f32, solid: &Solid, keep: f32) -> Vec3 {
    match solid {
        Solid::Plane { normal, distance } => within(way, -*normal, (normal.dot(joint) - distance - keep) / length),
        Solid::Capsule(ends) => {
            let toward = nearest(*ends, joint + way * length) - joint;
            let apart = toward.length();
            if apart <= SHORTEST {
                return way;
            }
            let most = (length * length + apart * apart - keep * keep) / (2.0 * length * apart);
            within(way, toward / apart, most)
        }
    }
}

impl Springs {
    fn advance(&mut self, at: Moment, step: f32) -> Result<Vec<Mat4>, String> {
        let NodePoses { mut local, world } = self.puppet.poses(at)?;
        let placement = self.puppet.placement(at);
        let solids: Vec<Solid> = self
            .colliders
            .iter()
            .map(|collider| match *collider {
                Collider::Plane { normal, distance } => Solid::Plane { normal, distance },
                Collider::Capsule { node: None, ends, .. } => Solid::Capsule(ends),
                Collider::Capsule { node: Some(node), ends, .. } => {
                    Solid::Capsule(ends.map(|end| (placement * world[node]).transform_point3(end)))
                }
            })
            .collect();
        let wind = self.wind.as_deref();
        let tick = Tick { asset: &self.puppet.asset, placement, solids: &solids, wind, time: at.seconds(), step };
        for chain in &mut self.chains {
            chain.advance(&tick, &mut local);
        }
        Ok(local)
    }
}

impl Chain {
    fn advance(&mut self, tick: &Tick, local: &mut [Mat4]) {
        let first = tick.asset.node_parent(self.links[0].node);
        let above: Vec<usize> = std::iter::successors(first, |&node| tick.asset.node_parent(node)).collect();
        let mut parent = above.iter().rev().fold(tick.placement, |world, &node| world * local[node]);
        let Self { links, frequency, damping, gravity, drag, limit } = self;
        for link in links {
            let posed = parent * local[link.node];
            let (_, turn, joint) = posed.to_scale_rotation_translation();
            let goal = match link.next {
                Some(next) => posed.transform_point3(local[next].w_axis.truncate()),
                None => joint + turn * link.tail,
            };
            let length = (goal - joint).length();
            if length <= SHORTEST {
                parent = posed;
                continue;
            }
            let rest = (goal - joint) / length;
            let kept_out = |mut way: Vec3| {
                for _ in 0..PASSES {
                    for (solid, keep) in tick.solids.iter().zip(&link.keep) {
                        way = clear(way, joint, length, solid, *keep);
                    }
                }
                joint + way * length
            };
            let held = link.state.unwrap_or_else(|| State { point: kept_out(rest), velocity: Vec3::ZERO, goal });
            let carried = (goal - held.goal) / tick.step;
            let hang = turn * (link.upright.inverse() * Vec3::NEG_Y);
            let pull = (Vec3::NEG_Y - hang) * *gravity;
            let (air, drag) = match tick.wind {
                Some(fields) => {
                    let [x, y, z] = held.point.to_array().map(f64::from);
                    (Vec3::from_array(field(fields, x, y, z, tick.time).map(|part| part as f32)), *drag)
                }
                None => (Vec3::ZERO, 0.0),
            };
            let (stiff, damp) = (*frequency * *frequency, 2.0 * *damping * *frequency);
            let push = (goal - held.point) * stiff + carried * damp + pull + air * drag;
            let slowed = 1.0 + tick.step * (damp + drag) + tick.step * tick.step * stiff;
            let velocity = (held.velocity + push * tick.step) / slowed;
            let moved = held.point + velocity * tick.step;
            let mut way = (moved - joint).try_normalize().unwrap_or(rest);
            if let Some(limit) = *limit {
                way = within(way, -rest, -limit);
            }
            let free = joint + way * length;
            let point = kept_out(way);
            // why: a collider only takes speed away; the way it moved a joint out is not a speed.
            let out = (point - free).normalize_or_zero();
            let velocity = (free - held.point) / tick.step;
            link.state = Some(State { point, velocity: velocity - out * velocity.dot(out).min(0.0), goal });
            way = (point - joint) / length;
            let (_, outer, _) = parent.to_scale_rotation_translation();
            let (scale, _, at) = local[link.node].to_scale_rotation_translation();
            let own = (outer.inverse() * Quat::from_rotation_arc(rest, way) * turn).normalize();
            local[link.node] = Mat4::from_scale_rotation_translation(scale, own, at);
            parent *= local[link.node];
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn rest_pose_below_a_floor_clears_without_folding_above_the_root() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let model = dir.path().join("puppet.gltf");
        std::fs::write(&model, include_str!("../../tests/fixtures/bake/puppet.gltf")).expect("writes the model");
        let floor = 1.68_f32;
        let radius = 0.02_f32;
        let keep = floor + radius;
        let spec = json!({
            "kind": "springs",
            "model": "puppet.gltf",
            "colliders": [{ "normal": [0, 1, 0], "distance": floor }],
            "chains": {
                "tail": {
                    "from": "Hair_01",
                    "to": "Hair_04",
                    "stiffness": 0.35,
                    "damping": 0.5,
                    "gravity": 0.3,
                    "radius": radius,
                }
            },
        });
        let files = [model];
        let job = Job { spec: &spec, fps: 30.0, frames: 1, files: &files, cancelled: &|| false, progress: &|_| {} };
        let mut springs = read(&job).expect("reads springs");
        let rest = springs.puppet.rest().expect("rest poses");
        let root_node = springs.puppet.node("Hair_01").expect("Hair_01");
        let root_y = rest.world[root_node].w_axis.y;
        let hair = ["Hair_02", "Hair_03", "Hair_04"].map(|name| springs.puppet.node(name).expect(name));
        assert!(hair.iter().all(|&node| rest.world[node].w_axis.y < keep));
        let step = (1.0 / TICKS_PER_SECOND) as f32;
        for tick in 0..240 {
            let local = springs.advance(Moment::START, step).expect("advances");
            let world_y = |node: usize| {
                let chain: Vec<usize> =
                    std::iter::successors(Some(node), |&node| springs.puppet.asset.node_parent(node)).collect();
                chain.iter().rev().fold(Mat4::IDENTITY, |world, &node| world * local[node]).w_axis.y
            };
            for &node in &hair {
                let y = world_y(node);
                assert!(y >= keep - 1e-4, "tick {tick}: node {node} dropped below floor to {y}");
                assert!(y <= root_y + 1e-4, "tick {tick}: node {node} folded above root {root_y} to {y}");
            }
            if tick == 0 {
                for link in &springs.chains[0].links {
                    let velocity = link.state.expect("link state").velocity;
                    assert!(velocity.y <= 1e-3, "initial clearance gave upward velocity {velocity:?}");
                }
            }
        }
    }
}
