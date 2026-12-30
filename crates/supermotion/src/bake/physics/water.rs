use rapier3d::{dynamics::RigidBodySet, math::Vector, pipeline::PhysicsWorld};
use salva3d::{
    integrations::rapier::{ColliderSampling, FluidsPipeline},
    object::{Boundary, Fluid, FluidHandle, interaction_groups::InteractionGroups},
    solver::{ArtificialViscosity, XSPHViscosity},
};
use serde_json::{Map, Value};
use supermotion_3d::bake::{MAX_BYTES, MAX_FRAMES, MAX_TRACKS, TrackData, Values};

use super::{Job, Scene, above_zero, frame, number, refused, space, vector};
use crate::Error;

#[cfg(test)]
mod tests;

type Point = salva3d::math::Vector<f32>;
const MAX_PARTICLES: usize = 60_000;

pub(super) struct Source {
    name: String,
    drop: f32,
    thickness: f32,
    smooth: f32,
    start: u32,
    settle: u32,
    layer: Vec<Point>,
    spout: Option<Spout>,
}

struct Spout {
    velocity: Point,
    speed: f32,
    until: u32,
}

fn fields<'a>(at: &str, value: &'a Value, keys: &[&str]) -> Result<&'a Map<String, Value>, Error> {
    let object = value.as_object().ok_or_else(|| refused(format!("{at} must be an object")))?;
    if let Some(key) = object.keys().find(|key| !keys.contains(&key.as_str())) {
        return Err(refused(format!("{at}.{key} is not a field")));
    }
    Ok(object)
}

fn point(at: &str, name: &str, value: &Value) -> Result<Vector, Error> {
    vector(&value[name]).ok_or_else(|| refused(format!("{at}.{name} must be [x, y, z]")))
}

fn too_many() -> Error {
    refused(format!("water exceeds the {MAX_PARTICLES} particle limit per bake; raise drop or shorten the spout"))
}

pub(super) fn sources(value: Option<&Value>) -> Result<Vec<Source>, Error> {
    let Some(value) = value else { return Ok(Vec::new()) };
    let pools = value.as_object().ok_or_else(|| refused("water must be an object of named fills".to_owned()))?;
    if pools.len() > MAX_TRACKS {
        return Err(refused(format!("water has more than {MAX_TRACKS} tracks")));
    }
    let mut listed: Vec<_> = pools.iter().collect();
    listed.sort_unstable_by_key(|(name, _)| *name);
    let mut remaining = MAX_PARTICLES;
    let mut sources = Vec::new();
    for (name, value) in listed {
        let at = format!("water.{name}");
        let values = fields(&at, value, &["fill", "drop", "thickness", "start", "settle", "smooth"])?;
        let positive = |key: &str, default| match values.get(key) {
            Some(value) => above_zero(&format!("{at}.{key}"), Some(value)),
            None => Ok(default),
        };
        let timing = |key: &str, default| match values.get(key) {
            Some(value) => frame(value).ok_or_else(|| refused(format!("{at}.{key} must be a whole frame from 0"))),
            None => Ok(default),
        };
        let drop = positive("drop", 0.1)?;
        let smooth = positive("smooth", 1.0)?;
        if !(drop * drop * drop * 6400.0).is_normal() || !(4.0 * drop * smooth).is_normal() {
            return Err(refused(format!("{at}.drop or smooth is outside the finite range")));
        }
        let thickness = match values.get("thickness") {
            None => 0.5,
            Some(value) => number(value)
                .filter(|v| *v >= 0.0)
                .ok_or_else(|| refused(format!("{at}.thickness must be 0 or more")))?,
        };
        let start = timing("start", 0)?;
        let settle = timing("settle", 60)?;
        if settle > MAX_FRAMES {
            return Err(refused(format!("{at}.settle exceeds {MAX_FRAMES} frames")));
        }
        let (layer, spout) = fill(&format!("{at}.fill"), &value["fill"], drop, remaining)?;
        if spout.as_ref().is_some_and(|jet| jet.until <= start) {
            return Err(refused(format!("{at}.fill.spout.until must be after start")));
        }
        remaining -= layer.len();
        sources.push(Source { name: name.clone(), drop, thickness, smooth, start, settle, layer, spout });
    }
    Ok(sources)
}

fn fill(at: &str, value: &Value, drop: f32, remaining: usize) -> Result<(Vec<Point>, Option<Spout>), Error> {
    let shape = fields(at, value, &["position", "box", "ball", "cylinder", "spout"])?;
    let invalid = || refused(format!("{at} needs a box, ball or cylinder with position, or a spout"));
    let diameter = 2.0 * drop;
    let mut spout = None;
    let mut basis = [Vector::X, Vector::Y, Vector::Z];
    let (center, size, radius, sphere) = if let Some(jet) = shape.get("spout") {
        if shape.len() != 1 {
            return Err(invalid());
        }
        let site = format!("{at}.spout");
        let params = fields(&site, jet, &["at", "direction", "radius", "speed", "until"])?;
        let origin = point(&site, "at", jet)?;
        let axis = point(&site, "direction", jet)?
            .try_normalize()
            .ok_or_else(|| refused(format!("{site}.direction must have nonzero length")))?;
        let radius = above_zero(&format!("{site}.radius"), params.get("radius"))?;
        let speed = above_zero(&format!("{site}.speed"), params.get("speed"))?;
        let until = frame(&jet["until"]).ok_or_else(|| refused(format!("{site}.until must be a whole frame")))?;
        let tangent = axis.cross(if axis.y.abs() < 0.9 { Vector::Y } else { Vector::X }).normalize();
        basis = [tangent, axis, axis.cross(tangent)];
        spout = Some(Spout { velocity: Point::from((axis * speed).to_array()), speed, until });
        (origin, Vector::new(radius * 2.0, diameter, radius * 2.0), Some(radius), false)
    } else {
        if shape.len() != 2 {
            return Err(invalid());
        }
        let center = point(at, "position", value)?;
        if shape.contains_key("box") {
            (center, point(at, "box", value)?, None, false)
        } else if let Some(ball) = shape.get("ball") {
            let radius = above_zero(&format!("{at}.ball"), Some(ball))?;
            (center, Vector::splat(radius * 2.0), Some(radius), true)
        } else {
            let [radius, height] = space::range(&value["cylinder"])
                .ok_or_else(|| refused(format!("{at}.cylinder needs [radius, height]")))?;
            (center, Vector::new(radius * 2.0, height, radius * 2.0), Some(radius), false)
        }
    };
    let mut counts = size.to_array().map(|side| (side / diameter).floor() as usize);
    if counts.contains(&0) {
        return Err(refused(format!("{at} must fit at least one drop across each dimension")));
    }
    if let Some(r) = radius {
        let nearest = if sphere { 3.0 } else { 2.0 };
        if counts[0] == 2 && (r - drop) * (r - drop) < nearest * drop * drop {
            counts = [1, if sphere { 1 } else { counts[1] }, 1];
        }
    }
    if counts.into_iter().fold(1usize, usize::saturating_mul) > MAX_PARTICLES * 4 {
        return Err(too_many());
    }
    let offset = |axis: usize, i: usize| (2.0 * i as f32 + 1.0 - counts[axis] as f32) * drop;
    let mut layer = Vec::new();
    for i in 0..counts[0] {
        for j in 0..counts[1] {
            for k in 0..counts[2] {
                let (x, y, z) = (offset(0, i), offset(1, j), offset(2, k));
                let distance2 = x * x + z * z + if sphere { y * y } else { 0.0 };
                if radius.is_some_and(|r| distance2 > (r - drop) * (r - drop)) {
                    continue;
                }
                if layer.len() == remaining {
                    return Err(too_many());
                }
                let p = center + basis[0] * x + basis[1] * y + basis[2] * z;
                if !p.is_finite() || (p / diameter).abs().max_element() > 8_000_000.0 {
                    return Err(refused(format!("{at} is too far from the origin for this drop")));
                }
                layer.push(Point::from(p.to_array()));
            }
        }
    }
    if layer.is_empty() {
        return Err(invalid());
    }
    Ok((layer, spout))
}

struct Pool<'a> {
    source: &'a Source,
    pipeline: usize,
    fluid: FluidHandle,
    emissions: Vec<i64>,
    next: usize,
    starts: Vec<u32>,
    before: Vec<Point>,
    values: Vec<f32>,
}

#[derive(Default)]
pub(super) struct Water<'a> {
    pipelines: Vec<FluidsPipeline>,
    pools: Vec<Pool<'a>>,
    coupled: usize,
}

impl<'a> Water<'a> {
    pub(super) fn new(scene: &'a Scene, job: &Job, other_bytes: u64) -> Result<Self, Error> {
        let mut names: Vec<_> = scene.groups.iter().map(|g| g.name.clone()).collect();
        names.extend(scene.soft.iter().flat_map(|s| std::iter::once(s.name.clone()).chain(s.faces_name())));
        names.extend(scene.vehicle.iter().map(|v| v.track.clone()));
        if names.len() + scene.water.len() > MAX_TRACKS {
            return Err(refused(format!("a bake holds at most {MAX_TRACKS} tracks")));
        }
        let mut water = Self::default();
        let mut count = 0;
        let steps = |frame: f64| (frame * f64::from(scene.rate) / job.fps).floor() as i64;
        for source in &scene.water {
            if names.contains(&source.name) {
                return Err(refused(format!("two things are named \"{}\"", source.name)));
            }
            let mut emissions = Vec::new();
            let mut starts = Vec::new();
            let mut at = f64::from(source.start);
            while at <= f64::from(job.frames - 1) {
                count += source.layer.len();
                if count > MAX_PARTICLES {
                    return Err(too_many());
                }
                let settle = if source.start == 0 && source.spout.is_none() { source.settle } else { 0 };
                emissions.push(steps(at) - steps(f64::from(settle)));
                starts.extend(std::iter::repeat_n(at.ceil() as u32, source.layer.len()));
                let Some(jet) = &source.spout else { break };
                let elapsed = emissions.len() as f64 * f64::from(source.drop) * 2.0 * job.fps / f64::from(jet.speed);
                at = f64::from(source.start) + f64::from(elapsed as f32);
                if at >= f64::from(jet.until) {
                    break;
                }
            }
            if other_bytes + count as u64 * 12 * u64::from(job.frames) > MAX_BYTES as u64 {
                return Err(refused(format!("water and other tracks exceed the {} MiB limit", MAX_BYTES >> 20)));
            }
            let pipeline = water
                .pipelines
                .iter()
                .position(|pipeline| pipeline.liquid_world.particle_radius() == source.drop)
                .unwrap_or_else(|| {
                    water.pipelines.push(FluidsPipeline::new(source.drop, 2.0));
                    water.pipelines.len() - 1
                });
            let mut fluid = Fluid::new(Vec::new(), source.drop, 1000.0, InteractionGroups::default());
            if source.thickness > 0.0 {
                let viscosity = source.thickness.min(0.5);
                fluid.nonpressure_forces.push(Box::new(ArtificialViscosity::new(viscosity, 0.0)));
                let excess = source.thickness - viscosity;
                if excess > 0.0 {
                    let blend = excess / (excess + 10.0);
                    fluid.nonpressure_forces.push(Box::new(XSPHViscosity::new(blend, blend)));
                }
            }
            let fluid = water.pipelines[pipeline].liquid_world.add_fluid(fluid);
            water.pools.push(Pool {
                source,
                pipeline,
                fluid,
                emissions,
                next: 0,
                starts,
                before: Vec::new(),
                values: Vec::new(),
            });
        }
        Ok(water)
    }

    fn couple(&mut self, world: &PhysicsWorld) {
        if self.coupled == world.colliders.len() {
            return;
        }
        self.coupled = world.colliders.len();
        for (handle, collider) in world.colliders.iter() {
            if collider.collision_groups().filter == super::stand_in::SOFT.memberships
                || collider.collision_groups().memberships == super::stand_in::SOFT.memberships
            {
                continue;
            }
            for pipeline in &mut self.pipelines {
                if !pipeline.coupling.entries.contains_key(&handle) {
                    let boundary =
                        pipeline.liquid_world.add_boundary(Boundary::new(Vec::new(), InteractionGroups::default()));
                    pipeline.coupling.register_coupling(boundary, handle, ColliderSampling::DynamicContactSampling);
                }
            }
        }
    }

    fn emit(&mut self, step: i64) {
        for pool in &mut self.pools {
            while pool.emissions.get(pool.next).is_some_and(|due| *due <= step) {
                let fluid = self.pipelines[pool.pipeline].liquid_world.fluids_mut().get_mut(pool.fluid).unwrap();
                let first = fluid.num_particles();
                fluid.add_particles(&pool.source.layer, None);
                if let Some(jet) = &pool.source.spout {
                    fluid.velocities[first..].fill(jet.velocity);
                }
                pool.next += 1;
            }
        }
    }

    pub(super) fn settle(&mut self, world: &PhysicsWorld, job: &Job) -> Result<(), Error> {
        self.couple(world);
        let first = self.pools.iter().filter_map(|pool| pool.emissions.first()).copied().min().unwrap_or(0);
        let mut frozen = RigidBodySet::new();
        for step in first..0 {
            if (job.cancelled)() {
                return Err(Error::Cancelled);
            }
            self.emit(step);
            for pipeline in &mut self.pipelines {
                pipeline.step(&world.gravity, world.integration_parameters.dt, &world.colliders, &mut frozen);
            }
            self.check()?;
        }
        self.emit(0);
        Ok(())
    }

    pub(super) fn advance(&mut self, world: &mut PhysicsWorld, step: u64) -> Result<(), Error> {
        self.couple(world);
        for pipeline in &mut self.pipelines {
            pipeline.step(&world.gravity, world.integration_parameters.dt, &world.colliders, &mut world.bodies);
        }
        self.emit(step as i64);
        self.check()
    }

    fn check(&self) -> Result<(), Error> {
        for pool in &self.pools {
            let fluid = self.pipelines[pool.pipeline].liquid_world.fluids().get(pool.fluid).unwrap();
            if fluid.positions.iter().chain(&fluid.velocities).any(|p| !p.iter().all(|v| v.is_finite())) {
                return Err(refused(format!("water.{} left the finite range; raise stepsPerSecond", pool.source.name)));
            }
        }
        Ok(())
    }

    pub(super) fn before_step(&mut self) {
        for pool in &mut self.pools {
            let fluid = self.pipelines[pool.pipeline].liquid_world.fluids().get(pool.fluid).unwrap();
            pool.before.clone_from(&fluid.positions);
        }
    }

    pub(super) fn record(&mut self, part: Option<f32>) {
        for pool in &mut self.pools {
            let fluid = self.pipelines[pool.pipeline].liquid_world.fluids().get(pool.fluid).unwrap();
            let end = pool.values.len() + pool.starts.len() * 3;
            for (index, &p) in fluid.positions.iter().enumerate() {
                let point = match (part, pool.before.get(index)) {
                    (Some(t), Some(before)) => *before + (p - *before) * t,
                    _ => p,
                };
                pool.values.extend_from_slice(point.as_slice());
            }
            pool.values.resize(end, 0.0);
        }
    }

    pub(super) fn tracks(self) -> Vec<TrackData> {
        self.pools
            .into_iter()
            .map(|pool| TrackData {
                name: pool.source.name.clone(),
                items: pool.starts.len() as u32,
                values: Values::Fluid { drop: pool.source.drop, smooth: pool.source.smooth, values: pool.values },
                names: Vec::new(),
                scale: None,
                start: pool.starts.iter().any(|&start| start > 0).then_some(pool.starts),
            })
            .collect()
    }
}
