use std::sync::mpsc;

use rapier3d::{
    control::DynamicRayCastVehicleController,
    dynamics::{
        ImpulseJointHandle, LockedAxes, MassProperties, MultibodyJointHandle, RigidBodyBuilder, RigidBodyHandle,
        RigidBodyType, SoftBody, SoftBodyHandle, SoftBodyTearEvent,
    },
    geometry::{ColliderBuilder, SharedShape},
    math::{Pose, Rotation, Vector},
    pipeline::{ChannelEventCollector, PhysicsWorld},
};

use super::{
    Body, Group, Job, Scene,
    arm::{self, ArmScratch, Goal, Reach},
    events::{Blow, Contacts},
    joints, refused, release,
    rig::{Cast, Clock},
    soft::Kind,
    stand_in,
    tear::Pieces,
    water::Water,
    wind::{Air, WindScratch},
};
use crate::Error;

pub(super) struct Sim<'a> {
    scene: &'a Scene,
    fps: f64,
    pub(super) world: PhysicsWorld,
    pub(super) bodies: Vec<(&'a Group, usize, &'a Body)>,
    handles: Vec<Option<RigidBodyHandle>>,
    waiting: Vec<(u64, usize)>,
    held: Vec<(u64, usize)>,
    holding: Vec<bool>,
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
            freed |= self.free(index, None, 0.0);
        }
        if freed {
            self.free_unsupported(0.0);
        }
    }

    fn free(&mut self, index: usize, blow: Option<&Blow>, delay: f64) -> bool {
        if !std::mem::replace(&mut self.holding[index], false) {
            return false;
        }
        if let Some(handle) = self.handles[index] {
            let body = self.bodies[index].2;
            let freed = &mut self.world.bodies[handle];
            freed.set_body_type(RigidBodyType::Dynamic, true);
            freed.set_linvel(body.velocity, true);
            freed.set_angvel(body.spin, true);
            self.contacts.release(self.step, delay, index, blow, freed.position().translation);
        }
        true
    }

    fn free_unsupported(&mut self, delay: f64) {
        if !self.scene.groups.iter().any(|group| group.supports) {
            return;
        }
        let standing = release::standing(&self.scene.links, &self.fixed, &self.holding);
        for (index, stands) in standing.into_iter().enumerate() {
            if !stands && self.bodies[index].0.supports {
                self.free(index, None, delay);
            }
        }
    }

    fn release_hit(&mut self) {
        let mut blows: Vec<Blow> = self.contacts.blows(self.step).collect();
        blows.retain(|blow| {
            let rule = self.bodies[blow.struck].0.hit.as_ref().filter(|_| self.holding[blow.struck]);
            rule.is_some_and(|hit| blow.strength >= hit.min_strength && self.bodies[blow.by].0.name == hit.by)
        });
        if blows.is_empty() {
            return;
        }
        blows.sort_by_key(|blow| (blow.struck, blow.by));
        let delay = f64::from(self.world.integration_parameters.dt);
        for blow in &blows {
            self.free(blow.struck, Some(blow), delay);
            let (Some(struck), Some(by)) = (self.handles[blow.struck], self.handles[blow.by]) else { continue };
            let mass = stand_in::whole_mass(&self.world.bodies[struck]);
            let given = blow.push.clamp_length_max(mass * blow.strength);
            self.world.bodies[struck].apply_impulse(given, true);
            self.world.bodies[by].apply_impulse(blow.push - given, true);
        }
        self.free_unsupported(delay);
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
        self.world.step_with_events(self.cast.hooks(), &self.events);
        for handle in self.shoved.drain(..) {
            self.world.bodies[handle].reset_forces(false);
        }
        if !self.scene.water.is_empty() {
            self.water.advance(&mut self.world, self.step + 1)?;
        }
        self.contacts.after_step(&self.world, self.step);
        self.release_hit();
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
