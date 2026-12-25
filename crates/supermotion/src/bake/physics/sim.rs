use rapier3d::{
    control::DynamicRayCastVehicleController,
    dynamics::{LockedAxes, MassProperties, MultibodyJointHandle, RigidBodyBuilder, RigidBodyHandle, RigidBodyType},
    geometry::{ColliderBuilder, SharedShape},
    math::{Pose, Rotation, Vector},
    pipeline::PhysicsWorld,
};

use super::{
    Body, Group, Scene,
    arm::{self, Reach},
    events::Contacts,
    refused,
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
    joints: Vec<usize>,
    hanging: Vec<Option<MultibodyJointHandle>>,
    car: Option<DynamicRayCastVehicleController>,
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
        let step_of = |frame: u32| (f64::from(frame) * rate / fps).floor() as u64;
        let mut waiting: Vec<(u64, usize)> =
            bodies.iter().enumerate().map(|(index, (_, _, body))| (step_of(body.start), index)).collect();
        waiting.sort_unstable_by(|a, b| b.cmp(a));
        let mut held: Vec<(u64, usize)> = bodies
            .iter()
            .enumerate()
            .filter(|(_, (_, _, body))| body.release > body.start)
            .map(|(index, (_, _, body))| (step_of(body.release), index))
            .collect();
        held.sort_unstable_by(|a, b| b.cmp(a));
        Self {
            scene,
            fps,
            world,
            handles: vec![None; bodies.len()],
            hanging: vec![None; bodies.len()],
            car: None,
            bodies,
            waiting,
            held,
            joints: (0..scene.joints.len()).collect(),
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
            let held = body.release > body.start;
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
                self.world.insert_impulse_joint(a, b, data);
            }
        }
        self.joints = waiting;
        for handle in hung {
            arm::launch(&mut self.world, handle);
        }
        Ok(())
    }

    fn release_due(&mut self) {
        while let Some((_, index)) = self.held.pop_if(|(due, _)| *due <= self.step) {
            let Some(handle) = self.handles[index] else { continue };
            let body = self.bodies[index].2;
            let freed = &mut self.world.bodies[handle];
            freed.set_body_type(RigidBodyType::Dynamic, true);
            freed.set_linvel(body.velocity, true);
            freed.set_angvel(body.spin, true);
        }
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
        self.reach(next);
        self.drive();
        self.contacts.before_step(&self.world);
        self.world.step();
        self.contacts.after_step(&self.world, self.step);
        self.step += 1;
        if self.scene.space.plane.is_some() {
            self.flatten();
        }
        Ok(())
    }

    fn drive(&mut self) {
        let Some(vehicle) = &self.scene.vehicle else { return };
        let Some(chassis) = self.handles[vehicle.chassis] else { return };
        let frame = self.frame_of(self.step);
        let car = self.car.get_or_insert_with(|| vehicle.controller(chassis));
        vehicle.drive(car, &mut self.world, frame);
    }

    pub(super) fn wheels(&self) -> impl Iterator<Item = (usize, Pose)> {
        let driven = self.scene.vehicle.as_ref().and_then(|vehicle| {
            let chassis = self.world.bodies[self.handles[vehicle.chassis]?].position();
            Some(vehicle.wheel_poses(chassis, self.car.as_ref()))
        });
        driven.into_iter().flatten().enumerate().map(|(wheel, pose)| (self.bodies.len() + wheel, pose))
    }

    fn reach(&mut self, frame: f64) {
        let reaches: Vec<_> = self
            .bodies
            .iter()
            .enumerate()
            .filter_map(|(index, (group, _, _))| {
                let goal = group.goal.as_ref()?;
                let (joint, body) = (self.hanging[index]?, self.handles[index]?);
                let target = goal.path.at(frame).0.translation;
                Some((Reach { joint, body, target }, goal))
            })
            .collect();
        let step = self.world.integration_parameters.dt;
        arm::reach(&mut self.world, &reaches, step);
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
