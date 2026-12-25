use std::sync::mpsc;

use rapier3d::{
    dynamics::{LockedAxes, MassProperties, RigidBodyBuilder, RigidBodyHandle, SoftBodyTearEvent},
    geometry::{ColliderBuilder, SharedShape},
    math::{Pose, Rotation, Vector},
    pipeline::{ChannelEventCollector, PhysicsWorld},
};

use super::{Body, Group, Scene, events::Contacts, refused, soft::Kind, tear::Pieces, wind::Air};
use crate::Error;

pub(super) struct Sim<'a> {
    scene: &'a Scene,
    fps: f64,
    pub(super) world: PhysicsWorld,
    pub(super) bodies: Vec<(&'a Group, usize, &'a Body)>,
    handles: Vec<Option<RigidBodyHandle>>,
    waiting: Vec<(u64, usize)>,
    joints: Vec<usize>,
    soft: Vec<Pieces>,
    attachments: Vec<(usize, u32, usize)>,
    pub(super) contacts: Contacts,
    pub(super) step: u64,
}

impl<'a> Sim<'a> {
    pub(super) fn new(scene: &'a Scene, fps: f64) -> Self {
        let mut world = PhysicsWorld::new();
        world.gravity = scene.gravity;
        world.integration_parameters.dt = 1.0 / scene.rate as f32;
        if scene.ground {
            world.insert_collider(ColliderBuilder::new(SharedShape::halfspace(Vector::Y)), None);
        }
        for wall in &scene.walls {
            world.insert_collider(wall.clone(), None);
        }
        let bodies: Vec<_> = scene
            .groups
            .iter()
            .flat_map(|group| group.bodies.iter().enumerate().map(move |(item, body)| (group, item, body)))
            .collect();
        let rate = f64::from(scene.rate);
        let mut waiting: Vec<(u64, usize)> = bodies
            .iter()
            .enumerate()
            .map(|(index, (_, _, body))| ((f64::from(body.start) * rate / fps).floor() as u64, index))
            .collect();
        waiting.sort_unstable_by(|a, b| b.cmp(a));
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
        Self {
            scene,
            fps,
            world,
            handles: vec![None; bodies.len()],
            bodies,
            waiting,
            joints: (0..scene.joints.len()).collect(),
            soft,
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
            let driven =
                self.scene.joints.iter().any(|joint| joint.motor.is_some() && (joint.a == index || joint.b == index));
            let mut builder = RigidBodyBuilder::new(group.kind)
                .pose(pose)
                .linvel(body.velocity)
                .angvel(body.spin)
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
                .user_data(index as u128 + 1);
            if let Some(radius) = group.disc {
                // why: rapier only has a ball for a round flat body, whose 3D mass is not a disc's.
                let mass = group.density * std::f32::consts::PI * radius * radius;
                let inertia = Vector::splat(0.5 * mass * radius * radius);
                collider = collider.mass_properties(MassProperties::new(Vector::ZERO, mass, inertia));
            }
            self.handles[index] = Some(self.world.insert(builder, collider).0);
        }
        let mut waiting = Vec::new();
        for &index in &self.joints {
            let joint = &self.scene.joints[index];
            let (Some(a), Some(b)) = (self.handles[joint.a], self.handles[joint.b]) else {
                waiting.push(index);
                continue;
            };
            let poses = [a, b].map(|handle| *self.world.bodies[handle].position());
            let data = joint.build([&poses[0], &poses[1]])?;
            self.world.insert_impulse_joint(a, b, data);
        }
        self.joints = waiting;
        let (handles, soft, world) = (&self.handles, &self.soft, &mut self.world);
        self.attachments.retain(|&(index, particle, body)| {
            let Some(body) = handles[body] else { return true };
            let (handle, particle) = soft[index].particle(particle as usize);
            if let Some(soft) = world.soft_bodies.get_mut(handle) {
                soft.attach_particle(particle as usize, body, &world.bodies);
            }
            false
        });
        Ok(())
    }

    pub(super) fn advance(&mut self) -> Result<(), Error> {
        self.insert_due()?;
        let next = self.frame_of(self.step + 1);
        for (index, handle) in self.handles.iter().enumerate() {
            if let (Some(path), Some(handle)) = (&self.bodies[index].0.path, handle) {
                self.world.bodies[*handle].set_next_kinematic_position(path.at(next).0);
            }
        }
        self.blow();
        self.contacts.before_step(&self.world);
        let tears = self.world_step();
        self.contacts.after_step(&self.world, self.step);
        self.record(tears);
        self.step += 1;
        if self.scene.space.plane.is_some() {
            self.flatten();
        }
        Ok(())
    }

    fn world_step(&mut self) -> Vec<SoftBodyTearEvent> {
        let (collisions, _) = mpsc::channel();
        let (forces, _) = mpsc::channel();
        let (tears, torn) = mpsc::channel();
        self.world.step_with_events(&(), &ChannelEventCollector::new(collisions, forces, tears));
        torn.try_iter().collect()
    }

    fn record(&mut self, tears: Vec<SoftBodyTearEvent>) {
        for tear in tears {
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
            if group.kind.is_dynamic() && group.drag > 0.0 {
                air.push(&mut self.world.bodies[*handle], group.drag);
            }
        }
        for (soft, pieces) in self.scene.soft.iter().zip(&self.soft) {
            for &handle in &pieces.handles {
                if soft.drag > 0.0
                    && let Some(body) = self.world.soft_bodies.get_mut(handle)
                {
                    air.push_soft(body, soft.kind, soft.drag);
                }
            }
        }
    }

    pub(super) fn faces(&self, index: usize) -> Vec<[u32; 3]> {
        let surface = self.soft[index].surface(&self.world);
        match self.scene.soft[index].kind {
            Kind::Cloth => surface.into_iter().map(|[a, b, c]| [a, c, b]).collect(),
            Kind::Jelly | Kind::Balloon => surface,
            Kind::Rope => Vec::new(),
        }
    }

    pub(super) fn source(&self, index: usize, particle: usize) -> usize {
        self.soft[index].source(particle)
    }

    pub(super) fn particles(&self, index: usize, into: &mut Vec<[f32; 3]>) -> Result<(), Error> {
        let soft = &self.scene.soft[index];
        let pieces = &self.soft[index];
        let lost = self.world.quarantine().soft_bodies();
        into.clear();
        for id in 0..pieces.len() {
            let (handle, particle) = pieces.particle(id);
            let body = self.world.soft_bodies.get(handle);
            let at = body.map(|body| body.particle_position(particle as usize));
            let at = at.filter(|at| at.is_finite() && !lost.contains(&handle)).ok_or_else(|| {
                refused(format!(
                    "{} {} left the finite range at {:.1} s; lower the speed or raise stepsPerSecond",
                    soft.kind.field(),
                    soft.name,
                    self.step as f64 / f64::from(self.scene.rate)
                ))
            })?;
            into.push(at.to_array());
        }
        Ok(())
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
        self.handles.iter().enumerate().filter_map(|(index, handle)| Some((index, (*handle)?))).map(
            move |(index, handle)| {
                let pose = *self.world.bodies[handle].position();
                let finite = pose.translation.is_finite() && pose.rotation.is_finite();
                if lost.contains(&handle) || !finite {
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
