use std::{
    collections::{BTreeMap, VecDeque},
    sync::mpsc,
};

use rapier3d::{
    control::DynamicRayCastVehicleController,
    dynamics::{
        ImpulseJointHandle, ImpulseJointSet, IslandManager, LockedAxes, MassProperties, MultibodyJointHandle,
        MultibodyJointSet, RigidBodyBuilder, RigidBodyHandle, RigidBodySet, RigidBodyType, SoftBody, SoftBodyHandle,
        SoftBodySet, SoftBodyTearEvent,
    },
    geometry::{Aabb, ColliderBuilder, ColliderHandle, ColliderSet, DefaultBroadPhase, NarrowPhase, SharedShape},
    math::{Pose, Rotation, Vector},
    parry::bounding_volume::BoundingVolume,
    pipeline::{ChannelEventCollector, PhysicsPipeline, PhysicsWorld},
};

use super::{
    Body, Group, Job, Scene,
    arm::{self, ArmScratch, Goal, Reach},
    events::{Blow, Contacts, Mark, contacts},
    joints, refused,
    release::{self, Hit},
    rig::{Cast, Clock},
    soft::Kind,
    stand_in,
    tear::Pieces,
    water::Water,
    wind::{Air, WindScratch},
};
use crate::Error;

// why: rapier reports contacts up to 2 cm early, so the near box needs margin beyond step travel.
const NEAR_METRES: f32 = 0.05;

struct Freed<'a> {
    body: usize,
    by: usize,
    root: &'a str,
    strength: f32,
    least: f32,
    struck: bool,
}

struct Saved {
    islands: IslandManager,
    broad_phase: DefaultBroadPhase,
    narrow_phase: NarrowPhase,
    bodies: RigidBodySet,
    colliders: ColliderSet,
    impulse_joints: ImpulseJointSet,
    multibody_joints: MultibodyJointSet,
    soft_bodies: SoftBodySet,
}

impl Saved {
    fn of(world: &PhysicsWorld) -> Self {
        Self {
            islands: world.islands.clone(),
            broad_phase: world.broad_phase.clone(),
            narrow_phase: world.narrow_phase.clone(),
            bodies: world.bodies.clone(),
            colliders: world.colliders.clone(),
            impulse_joints: world.impulse_joints.clone(),
            multibody_joints: world.multibody_joints.clone(),
            soft_bodies: world.soft_bodies.clone(),
        }
    }

    fn restore(&self, world: &mut PhysicsWorld) {
        world.islands.clone_from(&self.islands);
        world.broad_phase.clone_from(&self.broad_phase);
        world.narrow_phase.clone_from(&self.narrow_phase);
        world.bodies.clone_from(&self.bodies);
        world.colliders.clone_from(&self.colliders);
        world.impulse_joints.clone_from(&self.impulse_joints);
        world.multibody_joints.clone_from(&self.multibody_joints);
        world.soft_bodies.clone_from(&self.soft_bodies);
        // why: the pipeline remembers which joints it picked for a world that is gone.
        world.physics_pipeline = PhysicsPipeline::new();
    }
}

fn held_mass(world: &PhysicsWorld, handle: RigidBodyHandle) -> f32 {
    stand_in::whole_mass(&world.bodies[handle])
}

fn harder(strength: f32, by: usize, old: &Freed) -> bool {
    strength.total_cmp(&old.strength).then_with(|| old.by.cmp(&by)).is_gt()
}

pub(super) struct Sim<'a> {
    scene: &'a Scene,
    fps: f64,
    pub(super) world: PhysicsWorld,
    pub(super) bodies: Vec<(&'a Group, usize, &'a Body)>,
    handles: Vec<Option<RigidBodyHandle>>,
    waiting: Vec<(u64, usize)>,
    held: Vec<(u64, usize)>,
    holding: Vec<bool>,
    freed_by: Vec<Option<&'a str>>,
    fixed: Vec<bool>,
    bursts: Vec<(u64, usize)>,
    shoved: Vec<RigidBodyHandle>,
    joints: Vec<usize>,
    chained: Vec<bool>,
    lines: Vec<ImpulseJointHandle>,
    stand_ins: Vec<Option<RigidBodyHandle>>,
    soft: Vec<Pieces>,
    pub(super) water: Water<'a>,
    attachments: Vec<(usize, u32, usize)>,
    hanging: Vec<Option<MultibodyJointHandle>>,
    car: Option<DynamicRayCastVehicleController>,
    events: ChannelEventCollector,
    torn: mpsc::Receiver<SoftBodyTearEvent>,
    wind_scratch: WindScratch,
    reaches: Vec<(Reach, &'a Goal)>,
    arm_scratch: ArmScratch,
    pub(super) cast: Cast<'a>,
    pub(super) contacts: Contacts,
    pub(super) step: u64,
}

impl<'a> Sim<'a> {
    pub(super) fn new(scene: &'a Scene, fps: f64) -> Self {
        let mut world = PhysicsWorld::new();
        world.gravity = scene.gravity;
        world.integration_parameters.dt = 1.0 / scene.rate as f32;
        if scene.ground {
            let ground = ColliderBuilder::new(SharedShape::halfspace(Vector::Y));
            world.insert_collider(ground.collision_groups(stand_in::RIGID), None);
        }
        for wall in &scene.walls {
            world.insert_collider(wall.clone().collision_groups(stand_in::RIGID), None);
        }
        let bodies: Vec<_> = scene
            .groups
            .iter()
            .flat_map(|group| group.bodies.iter().enumerate().map(move |(item, body)| (group, item, body)))
            .collect();
        let rate = f64::from(scene.rate);
        let step_of = |frame: u32| (f64::from(frame) * rate / fps).floor() as u64;
        let mut waiting: Vec<(u64, usize)> =
            bodies.iter().enumerate().map(|(index, (_, _, body))| (step_of(body.start), index)).collect();
        waiting.sort_unstable_by(|a, b| b.cmp(a));
        let mut held: Vec<(u64, usize)> = bodies
            .iter()
            .enumerate()
            .filter_map(|(index, (_, _, body))| {
                let release = body.release.filter(|release| *release > body.start)?;
                Some((step_of(release), index))
            })
            .collect();
        held.sort_unstable_by(|a, b| b.cmp(a));
        let mut bursts: Vec<(u64, usize)> =
            scene.bursts.iter().enumerate().map(|(index, burst)| (step_of(burst.frame), index)).collect();
        bursts.sort_unstable_by(|a, b| b.cmp(a));
        let soft = scene
            .soft
            .iter()
            .map(|soft| Pieces::new(world.insert_soft_body(soft.builder.clone()), soft.particles()))
            .collect();
        let attachments = scene
            .soft
            .iter()
            .enumerate()
            .flat_map(|(index, soft)| soft.attached.iter().map(move |&(particle, body)| (index, particle, body)))
            .collect();
        let mut chained = vec![false; bodies.len()];
        for joint in scene.joints.iter().filter(|joint| joint.multibody) {
            (chained[joint.a], chained[joint.b]) = (true, true);
        }
        let (collisions, _) = mpsc::channel();
        let (forces, _) = mpsc::channel();
        let (tears, torn) = mpsc::channel();
        let events = ChannelEventCollector::new(collisions, forces, tears);
        Self {
            scene,
            fps,
            world,
            handles: vec![None; bodies.len()],
            stand_ins: vec![None; bodies.len()],
            hanging: vec![None; bodies.len()],
            car: None,
            events,
            torn,
            wind_scratch: WindScratch::default(),
            reaches: Vec::new(),
            arm_scratch: ArmScratch::default(),
            holding: bodies.iter().map(|(group, _, body)| group.holds(body)).collect(),
            freed_by: vec![None; bodies.len()],
            fixed: bodies.iter().map(|(group, ..)| group.kind == RigidBodyType::Fixed).collect(),
            bursts,
            shoved: Vec::new(),
            cast: Cast::new(&scene.rigs, Clock { rate, fps }),
            bodies,
            waiting,
            held,
            joints: (0..scene.joints.len()).collect(),
            chained,
            lines: Vec::new(),
            soft,
            water: Water::default(),
            attachments,
            contacts: Contacts::default(),
            step: 0,
        }
    }

    fn frame_of(&self, step: u64) -> f64 {
        step as f64 * self.fps / f64::from(self.scene.rate)
    }

    fn insert_due(&mut self) -> Result<(), Error> {
        while let Some((_, index)) = self.waiting.pop_if(|(due, _)| *due <= self.step) {
            let (group, _, body) = self.bodies[index];
            let pose = group.path.as_ref().map_or(body.pose, |path| path.at(self.frame_of(self.step)).0);
            let driven = self.scene.vehicle.as_ref().is_some_and(|vehicle| vehicle.chassis == index)
                || self
                    .scene
                    .joints
                    .iter()
                    .any(|joint| joint.motor.is_some() && (joint.a == index || joint.b == index));
            let held = self.holding[index];
            let (kind, velocity, spin) = if held {
                (RigidBodyType::Fixed, Vector::ZERO, Vector::ZERO)
            } else {
                (group.kind, body.velocity, body.spin)
            };
            let mut builder = RigidBodyBuilder::new(kind)
                .pose(pose)
                .linvel(velocity)
                .angvel(spin)
                .ccd_enabled(group.ccd)
                .can_sleep(!driven);
            if self.scene.space.plane.is_some() {
                // why: rapier 0.36.1 drives a jointed body wrongly when one of its translation axes is locked.
                builder = builder.locked_axes(LockedAxes::ROTATION_LOCKED_X | LockedAxes::ROTATION_LOCKED_Y);
            }
            let mut collider = ColliderBuilder::new(group.shape.clone())
                .density(group.density)
                .friction(group.friction)
                .restitution(group.restitution)
                .collision_groups(stand_in::RIGID)
                .user_data(index as u128 + 1);
            if let Some(radius) = group.disc {
                // why: rapier only has a ball for a round flat body, whose 3D mass is not a disc's.
                let mass = group.density * std::f32::consts::PI * radius * radius;
                let inertia = Vector::splat(0.5 * mass * radius * radius);
                collider = collider.mass_properties(MassProperties::new(Vector::ZERO, mass, inertia));
            }
            let collider = self.cast.filtered(index, collider);
            if self.chained[index] && group.kind.is_dynamic() && !self.scene.soft.is_empty() {
                let [link, stand_in] = stand_in::insert(&mut self.world, builder, collider, group.density);
                self.handles[index] = Some(link);
                self.stand_ins[index] = Some(stand_in);
            } else {
                self.handles[index] = Some(self.world.insert(builder, collider).0);
            }
            if !held && body.release.is_some() {
                self.contacts.release(self.step, 0.0, index, None, pose.translation);
            }
        }
        let mut waiting = Vec::new();
        let mut hung = Vec::new();
        for &index in &self.joints {
            let joint = &self.scene.joints[index];
            let (Some(a), Some(b)) = (self.handles[joint.a], self.handles[joint.b]) else {
                waiting.push(index);
                continue;
            };
            let poses = [a, b].map(|handle| *self.world.bodies[handle].position());
            let data = joint.build([&poses[0], &poses[1]])?;
            if joint.multibody {
                let handle = self.world.multibody_joints.insert(a, b, data, true).expect("a tree, checked");
                self.hanging[joint.b] = Some(handle);
                hung.push(handle);
            } else {
                let handle = self.world.insert_impulse_joint(a, b, data);
                if joint.is_line() && (self.chained[joint.a] || self.chained[joint.b]) {
                    self.lines.push(handle);
                }
            }
        }
        self.joints = waiting;
        let (handles, stand_ins, soft, world) = (&self.handles, &self.stand_ins, &self.soft, &mut self.world);
        self.attachments.retain(|&(index, particle, body)| {
            let Some(body) = stand_ins[body].or(handles[body]) else { return true };
            let (handle, particle) = soft[index].particle(particle as usize);
            if let Some(soft) = world.soft_bodies.get_mut(handle) {
                soft.attach_particle(particle as usize, body, &world.bodies);
            }
            false
        });
        for handle in hung {
            arm::launch(&mut self.world, handle);
        }
        Ok(())
    }

    fn release_due(&mut self) {
        let mut freed = false;
        while let Some((_, index)) = self.held.pop_if(|(due, _)| *due <= self.step) {
            freed |= self.free(index, 0.0);
        }
        if freed {
            self.free_unsupported(0.0, &[]);
        }
    }

    fn loosen(&mut self, index: usize) -> Option<RigidBodyHandle> {
        let handle = self.handles[index]?;
        let body = self.bodies[index].2;
        let freed = &mut self.world.bodies[handle];
        freed.set_body_type(RigidBodyType::Dynamic, true);
        freed.set_linvel(body.velocity, true);
        freed.set_angvel(body.spin, true);
        self.holding[index] = false;
        Some(handle)
    }

    fn free(&mut self, index: usize, delay: f64) -> bool {
        if !std::mem::replace(&mut self.holding[index], false) {
            return false;
        }
        if let Some(handle) = self.loosen(index) {
            let position = self.world.bodies[handle].position().translation;
            self.contacts.release(self.step, delay, index, None, position);
        }
        true
    }

    fn free_unsupported(&mut self, delay: f64, freed: &[Freed<'a>]) {
        if !self.scene.groups.iter().any(|group| group.supports) {
            return;
        }
        let standing = release::standing(&self.scene.links, &self.fixed, &self.holding);
        let mut falling = Vec::new();
        for (index, &stands) in standing.iter().enumerate() {
            if !stands && self.bodies[index].0.supports && self.free(index, delay) {
                falling.push(index);
            }
        }
        if falling.is_empty() || freed.is_empty() {
            return;
        }
        let first = freed[0].root;
        if freed.iter().all(|one| one.root == first) {
            for index in falling {
                self.freed_by[index] = Some(first);
            }
            return;
        }
        let roots = self.propagate_roots(freed, &standing, &falling);
        for index in falling {
            self.freed_by[index] = roots[index];
        }
    }

    fn propagate_roots(&self, freed: &[Freed<'a>], standing: &[bool], falling: &[usize]) -> Vec<Option<&'a str>> {
        let mut is_falling = vec![false; self.bodies.len()];
        for &index in falling {
            is_falling[index] = true;
        }
        let mut roots: Vec<Option<&'a str>> = vec![None; self.bodies.len()];
        let mut queue = VecDeque::with_capacity(freed.len() + falling.len());
        for one in freed {
            if roots[one.body].is_none() {
                roots[one.body] = Some(one.root);
                queue.push_back(one.body);
            }
        }
        while let Some(index) = queue.pop_front() {
            let root = roots[index];
            for &other in &self.scene.links[index] {
                if !standing[other] && (self.holding[other] || is_falling[other]) && roots[other].is_none() {
                    roots[other] = root;
                    queue.push_back(other);
                }
            }
        }
        roots
    }

    fn solve(&mut self) {
        let saved = self.strike_is_near().then(|| (Saved::of(&self.world), self.contacts.mark()));
        self.solve_once();
        let Some((saved, mark)) = saved else { return };
        let mut freed: Vec<Freed<'a>> = Vec::new();
        loop {
            let found = self.found(&freed);
            if found.is_empty() {
                break;
            }
            freed.extend(found);
            self.solve_again(&saved, &mark, &freed);
        }
        loop {
            let count = freed.len();
            let mut weak = Vec::new();
            freed.retain(|one| {
                let stays = one.struck || self.gain(one.body) >= one.least;
                if !stays {
                    weak.push(one.body);
                }
                stays
            });
            if freed.len() == count {
                break;
            }
            for body in weak {
                self.holding[body] = true;
            }
            self.solve_again(&saved, &mark, &freed);
        }
        if freed.is_empty() {
            return;
        }
        freed.sort_by_key(|one| one.body);
        let delay = f64::from(self.world.integration_parameters.dt);
        for one in &freed {
            let strength = if one.struck { one.strength } else { self.gain(one.body) };
            self.freed_by[one.body] = Some(one.root);
            let position =
                self.handles[one.body].map_or(Vector::ZERO, |handle| self.world.bodies[handle].position().translation);
            self.contacts.release(self.step, delay, one.body, Some((one.by, strength)), position);
        }
        self.free_unsupported(delay, &freed);
    }

    fn solve_once(&mut self) {
        self.world.step_with_events(self.cast.hooks(), &self.events);
        self.contacts.after_step(&self.world, self.step);
    }

    fn solve_again(&mut self, saved: &Saved, mark: &Mark, freed: &[Freed]) {
        saved.restore(&mut self.world);
        self.contacts.rewind(mark);
        while self.torn.try_recv().is_ok() {}
        for one in freed {
            self.loosen(one.body);
        }
        self.solve_once();
    }

    fn waits_for(&self, body: usize) -> Option<&'a Hit> {
        let group: &'a Group = self.bodies[body].0;
        group.hit.as_ref().filter(|_| self.holding[body])
    }

    fn carries(&self, by: usize, root: &str, freed: &[Freed]) -> bool {
        self.bodies[by].0.name == root
            || self.freed_by[by] == Some(root)
            || freed.iter().any(|one| one.body == by && one.root == root)
    }

    fn gain(&self, body: usize) -> f32 {
        let fall = self.world.gravity * self.world.integration_parameters.dt;
        let start = self.bodies[body].2.velocity + fall;
        self.handles[body].map_or(0.0, |handle| (self.world.bodies[handle].linvel() - start).length())
    }

    fn found(&self, freed: &[Freed<'a>]) -> Vec<Freed<'a>> {
        let mut found: BTreeMap<usize, Freed<'a>> = BTreeMap::new();
        for Blow { struck, by, strength } in self.contacts.blows(self.step) {
            let Some(hit) = self.waits_for(struck) else { continue };
            if strength >= hit.min_strength
                && self.bodies[by].0.name == hit.by
                && found.get(&struck).is_none_or(|old| harder(strength, by, old))
            {
                found.insert(
                    struck,
                    Freed { body: struck, by, root: &hit.by, strength, least: hit.min_strength, struck: true },
                );
            }
        }
        for (one, two, push) in contacts(&self.world) {
            for (body, by) in [(one, two), (two, one)] {
                let Some(hit) = self.waits_for(body) else { continue };
                let Some(handle) = self.handles[body] else { continue };
                if !self.carries(by, &hit.by, freed) {
                    continue;
                }
                let strength = push / held_mass(&self.world, handle);
                if strength >= hit.min_strength
                    && found.get(&body).is_none_or(|old| !old.struck && harder(strength, by, old))
                {
                    found.insert(
                        body,
                        Freed { body, by, root: &hit.by, strength, least: hit.min_strength, struck: false },
                    );
                }
            }
        }
        found.into_values().collect()
    }

    fn strike_is_near(&self) -> bool {
        let dt = self.world.integration_parameters.dt;
        let next = self.frame_of(self.step + 1);
        let boxes = |index: usize, margin: f32| {
            let body = &self.world.bodies[self.handles[index]?];
            let around = |handle: &ColliderHandle| self.world.colliders[*handle].compute_aabb();
            body.colliders().iter().map(around).reduce(|all, one| all.merged(&one)).map(|all| all.loosened(margin))
        };
        let waiting: Vec<(&Hit, Aabb)> =
            (0..self.bodies.len()).filter_map(|body| Some((self.waits_for(body)?, boxes(body, 0.0)?))).collect();
        !waiting.is_empty()
            && (0..self.bodies.len()).any(|by| {
                let Some(body) = self.handles[by].map(|handle| &self.world.bodies[handle]) else { return false };
                let travel = if body.is_dynamic() {
                    if body.is_sleeping() {
                        return false;
                    }
                    dt * body.linvel().length()
                } else if body.is_kinematic() {
                    let step = self.bodies[by]
                        .0
                        .path
                        .as_ref()
                        .map_or(0.0, |path| (path.at(next).0.translation - body.position().translation).length());
                    step.max(dt * body.linvel().length())
                } else {
                    return false;
                };
                let mut reach = None;
                waiting.iter().any(|(hit, held)| {
                    self.carries(by, &hit.by, &[])
                        && reach
                            .get_or_insert_with(|| boxes(by, NEAR_METRES + 2.0 * travel))
                            .is_some_and(|reach| reach.intersects(held))
                })
            })
    }

    fn burst(&mut self) {
        while let Some((_, index)) = self.bursts.pop_if(|(due, _)| *due <= self.step) {
            let burst = &self.scene.bursts[index];
            if burst.line_of_sight {
                self.world.detect_collisions(&(), &self.events);
            }
            for (index, handle) in self.handles.iter().enumerate() {
                let Some(handle) = *handle else { continue };
                if !self.world.bodies[handle].is_dynamic() {
                    continue;
                }
                let Some(push) = burst.push(&self.world, handle) else { continue };
                let body = &mut self.world.bodies[handle];
                if self.chained[index] {
                    body.add_force(push / self.world.integration_parameters.dt, true);
                    self.shoved.push(handle);
                } else {
                    body.apply_impulse(push, true);
                }
            }
        }
    }

    pub(super) fn prepare_water(&mut self, job: &Job, bytes: u64) -> Result<(), Error> {
        if !self.scene.water.is_empty() {
            self.water = Water::new(self.scene, job, bytes)?;
            self.insert_due()?;
            self.water.settle(&self.world, job)?;
        }
        Ok(())
    }

    pub(super) fn advance(&mut self) -> Result<(), Error> {
        self.insert_due()?;
        self.release_due();
        let next = self.frame_of(self.step + 1);
        for (index, handle) in self.handles.iter().enumerate() {
            if let (Some(path), Some(handle)) = (&self.bodies[index].0.path, handle) {
                self.world.bodies[*handle].set_next_kinematic_position(path.at(next).0);
            }
        }
        self.cast.before_step(&mut self.world, &self.handles, self.step)?;
        self.blow();
        self.reach(next);
        self.drive();
        self.burst();
        self.aim();
        self.contacts.before_step(&self.world);
        self.solve();
        for handle in self.shoved.drain(..) {
            self.world.bodies[handle].reset_forces(false);
        }
        if !self.scene.water.is_empty() {
            self.water.advance(&mut self.world, self.step + 1)?;
        }
        self.cast.after_step(&mut self.world, &self.handles, self.step)?;
        self.record_tears();
        self.step += 1;
        if self.scene.space.plane.is_some() {
            self.flatten();
        }
        Ok(())
    }

    fn record_tears(&mut self) {
        while let Ok(tear) = self.torn.try_recv() {
            let Some(index) = self.soft.iter().position(|pieces| pieces.handles.contains(&tear.soft_body)) else {
                continue;
            };
            if let Some(crack) = self.soft[index].torn(&tear, &self.world) {
                let item = (self.bodies.len() + index) as u32;
                self.contacts.tear(
                    self.step,
                    self.world.integration_parameters.dt,
                    item,
                    crack.strength,
                    crack.position,
                );
            }
        }
    }

    fn blow(&mut self) {
        let Some(fields) = &self.scene.wind else { return };
        let rate = f64::from(self.scene.rate);
        let air = Air {
            fields,
            plane: self.scene.space.plane,
            time: self.step as f64 / rate,
            step: self.world.integration_parameters.dt,
        };
        for (&(group, ..), handle) in self.bodies.iter().zip(&self.handles) {
            let Some(handle) = handle else { continue };
            let body = &mut self.world.bodies[*handle];
            if body.is_dynamic() && group.drag > 0.0 {
                air.push(body, group.drag);
            }
        }
        for (soft, pieces) in self.scene.soft.iter().zip(&self.soft) {
            for &handle in &pieces.handles {
                if soft.drag > 0.0
                    && let Some(body) = self.world.soft_bodies.get_mut(handle)
                {
                    air.push_soft(body, soft.kind, soft.drag, &mut self.wind_scratch);
                }
            }
        }
    }

    pub(super) fn faces(&mut self, index: usize) -> &[[u32; 3]] {
        match self.scene.soft[index].kind {
            Kind::Cloth => self.soft[index].surface(&self.world, true),
            Kind::Jelly | Kind::Balloon => self.soft[index].surface(&self.world, false),
            Kind::Rope => &[],
        }
    }

    pub(super) fn source(&self, index: usize, particle: usize) -> usize {
        self.soft[index].source(particle)
    }

    pub(super) fn particles(&self, index: usize, into: &mut Vec<[f32; 3]>) -> Result<(), Error> {
        let soft = &self.scene.soft[index];
        let pieces = &self.soft[index];
        let lost = self.world.quarantine().soft_bodies();
        let particles = pieces.particles();
        let fail = || {
            refused(format!(
                "{} {} left the finite range at {:.1} s; lower the speed or raise stepsPerSecond",
                soft.kind.field(),
                soft.name,
                self.step as f64 / f64::from(self.scene.rate)
            ))
        };
        into.clear();
        into.reserve(particles.len());
        let mut current: Option<(SoftBodyHandle, &SoftBody)> = None;
        for &(handle, particle) in particles {
            let body = match current {
                Some((cached, body)) if cached == handle => body,
                _ => {
                    if !lost.is_empty() && lost.contains(&handle) {
                        return Err(fail());
                    }
                    let body = self.world.soft_bodies.get(handle).ok_or_else(fail)?;
                    current = Some((handle, body));
                    body
                }
            };
            let at = body.particle_position(particle as usize);
            if !at.is_finite() {
                return Err(fail());
            }
            into.push(at.to_array());
        }
        Ok(())
    }

    fn drive(&mut self) {
        let Some(vehicle) = &self.scene.vehicle else { return };
        let Some(chassis) = self.handles[vehicle.chassis] else { return };
        let frame = self.frame_of(self.step);
        let car = self.car.get_or_insert_with(|| vehicle.controller(chassis, &self.world.bodies[chassis]));
        vehicle.drive(car, &mut self.world, frame);
    }

    pub(super) fn wheels(&self) -> impl Iterator<Item = (usize, Pose)> {
        let driven = self.scene.vehicle.as_ref().and_then(|vehicle| {
            let chassis = self.world.bodies[self.handles[vehicle.chassis]?].position();
            Some(vehicle.wheel_poses(chassis, self.car.as_ref()))
        });
        driven.into_iter().flatten().enumerate().map(|(wheel, pose)| (self.bodies.len() + wheel, pose))
    }

    fn aim(&mut self) {
        let PhysicsWorld { bodies, impulse_joints, .. } = &mut self.world;
        for &handle in &self.lines {
            if let Some(joint) = impulse_joints.get_mut(handle, false) {
                let poses = [joint.body1(), joint.body2()].map(|body| bodies[body].position());
                joints::aim(&mut joint.data, poses);
            }
        }
    }

    fn reach(&mut self, frame: f64) {
        self.reaches.clear();
        for (index, &(group, _, _)) in self.bodies.iter().enumerate() {
            let Some(goal) = group.goal.as_ref() else { continue };
            let (Some(joint), Some(body)) = (self.hanging[index], self.handles[index]) else { continue };
            let target = goal.path.at(frame).0.translation;
            self.reaches.push((Reach { joint, body, target }, goal));
        }
        if !self.reaches.is_empty() {
            let step = self.world.integration_parameters.dt;
            arm::reach(&mut self.world, &self.reaches, step, &mut self.arm_scratch);
        }
    }

    fn flatten(&mut self) {
        for handle in self.handles.iter().flatten() {
            let body = &mut self.world.bodies[*handle];
            let (at, velocity) = (body.position().translation, body.linvel());
            if at.z != 0.0 {
                body.set_translation(Vector::new(at.x, at.y, 0.0), false);
            }
            let turn = body.position().rotation;
            if turn.x != 0.0 || turn.y != 0.0 {
                body.set_rotation(Rotation::from_xyzw(0.0, 0.0, turn.z, turn.w).normalize(), false);
            }
            if velocity.z != 0.0 {
                body.set_linvel(Vector::new(velocity.x, velocity.y, 0.0), false);
            }
        }
    }

    pub(super) fn poses(&self) -> impl Iterator<Item = Result<(usize, Pose), Error>> {
        let lost = self.world.quarantine().bodies();
        let any_lost = !lost.is_empty();
        self.handles.iter().enumerate().filter_map(|(index, handle)| Some((index, (*handle)?))).map(
            move |(index, handle)| {
                let pose = *self.world.bodies[handle].position();
                let finite = pose.translation.is_finite() && pose.rotation.is_finite();
                let quarantined = any_lost
                    && (lost.contains(&handle)
                        || self.stand_ins[index].is_some_and(|stand_in| lost.contains(&stand_in)));
                if quarantined || !finite {
                    let (group, item, _) = self.bodies[index];
                    return Err(refused(format!(
                        "body {}[{item}] left the finite range at {:.1} s; lower the speed or raise stepsPerSecond",
                        group.name,
                        self.step as f64 / f64::from(self.scene.rate)
                    )));
                }
                Ok((index, pose))
            },
        )
    }
}
