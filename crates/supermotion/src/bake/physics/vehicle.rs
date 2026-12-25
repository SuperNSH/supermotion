use rapier3d::{
    control::{DynamicRayCastVehicleController, WheelTuning},
    dynamics::{RigidBody, RigidBodyHandle, RigidBodyType},
    math::{Pose, Rotation, Vector},
    pipeline::{PhysicsWorld, QueryFilter},
};
use serde_json::Value;

use super::{
    Group, above_zero, number, refused,
    space::Space,
    stand_in::{self, whole_mass},
    vector,
};
use crate::Error;

const MAX_WHEELS: usize = 16;
const FIELDS: [&str; 3] = ["chassis", "wheels", "throttle"];

pub(super) struct Vehicle {
    pub(super) chassis: usize,
    pub(super) track: String,
    wheels: Vec<(Vector, f32)>,
    throttle: Vec<(f64, f32)>,
}

impl Vehicle {
    pub(super) fn wheels(&self) -> usize {
        self.wheels.len()
    }

    pub(super) fn names(&self) -> impl Iterator<Item = String> {
        (0..self.wheels.len()).map(|wheel| format!("{}[{wheel}]", self.track))
    }

    fn throttle(&self, frame: f64) -> f32 {
        let next = self.throttle.partition_point(|key| key.0 <= frame);
        let from = self.throttle[next.saturating_sub(1)];
        let to = self.throttle.get(next).copied().unwrap_or(from);
        let span = to.0 - from.0;
        let t = if span > 0.0 { ((frame - from.0) / span).clamp(0.0, 1.0) as f32 } else { 0.0 };
        from.1 + (to.1 - from.1) * t
    }

    pub(super) fn controller(&self, chassis: RigidBodyHandle, body: &RigidBody) -> DynamicRayCastVehicleController {
        let mut controller = DynamicRayCastVehicleController::new(chassis);
        let load = whole_mass(body) / body.mass();
        for &(position, radius) in &self.wheels {
            let tuning = WheelTuning {
                suspension_stiffness: 40.0 * load,
                suspension_compression: 4.0 * load,
                suspension_damping: 6.0 * load,
                max_suspension_travel: radius,
                max_suspension_force: f32::MAX,
                ..WheelTuning::default()
            };
            controller.add_wheel(position, Vector::NEG_Y, Vector::Z, radius, radius, &tuning);
        }
        controller
    }

    pub(super) fn drive(&self, controller: &mut DynamicRayCastVehicleController, world: &mut PhysicsWorld, frame: f64) {
        let chassis = controller.chassis;
        let force = self.throttle(frame) * whole_mass(&world.bodies[chassis]) / self.wheels.len() as f32;
        for wheel in controller.wheels_mut() {
            wheel.engine_force = force;
        }
        let filter = QueryFilter::new().exclude_rigid_body(chassis).exclude_sensors().groups(stand_in::RIGID);
        let linked = world.multibody_joints.rigid_body_link(chassis).is_some();
        let body = &mut world.bodies[chassis];
        let (linear, angular) = (body.linvel(), body.angvel());
        if linked {
            body.reset_forces(false);
            body.reset_torques(false);
        }
        let queries = world.broad_phase.as_query_pipeline_mut(
            world.narrow_phase.query_dispatcher(),
            &mut world.bodies,
            &mut world.colliders,
            filter,
        );
        let dt = world.integration_parameters.dt;
        controller.update_vehicle(dt, queries);
        if linked {
            // why: a multibody overwrites its links' velocities each step, and keeps only forces.
            let body = &mut world.bodies[chassis];
            let push = (body.linvel() - linear) * body.mass() / dt;
            let twist = body.mass_properties().effective_angular_inertia() * (body.angvel() - angular) / dt;
            body.set_linvel(linear, false);
            body.set_angvel(angular, false);
            body.add_force(push, true);
            body.add_torque(twist, true);
        }
    }

    pub(super) fn wheel_poses(
        &self,
        chassis: &Pose,
        controller: Option<&DynamicRayCastVehicleController>,
    ) -> impl Iterator<Item = Pose> {
        self.wheels.iter().enumerate().map(move |(index, &(position, radius))| {
            let (length, spin) = controller.map_or((radius, 0.0), |controller| {
                let wheel = &controller.wheels()[index];
                (wheel.raycast_info().suspension_length, wheel.rotation)
            });
            let centre = chassis.transform_point(position + Vector::NEG_Y * length);
            // why: a cylinder mesh stands along y, and a wheel's axle lies along z.
            let lying = Rotation::from_rotation_x(std::f32::consts::FRAC_PI_2);
            Pose::from_parts(centre, chassis.rotation * Rotation::from_rotation_z(-spin) * lying)
        })
    }
}

pub(super) fn vehicle(value: Option<&Value>, groups: &[Group], space: Space) -> Result<Option<Vehicle>, Error> {
    let Some(value) = value else { return Ok(None) };
    if space.plane.is_some() {
        return Err(refused("vehicle is not for a flat scene".to_owned()));
    }
    let fields = value.as_object().ok_or_else(|| refused("vehicle must be an object".to_owned()))?;
    if let Some(field) = fields.keys().find(|field| !FIELDS.contains(&field.as_str())) {
        return Err(refused(format!("vehicle.{field} is not a field; it takes {}", FIELDS.join(", "))));
    }
    let field = |name: &str| fields.get(name).ok_or_else(|| refused(format!("vehicle.{name} is missing")));
    let wanted = field("chassis")?;
    let mut first = 0;
    let mut found = None;
    for group in groups {
        if wanted.as_str() == Some(&group.name) {
            found = Some((first, group));
        }
        first += group.bodies.len();
    }
    let (chassis, group) =
        found.ok_or_else(|| refused(format!("vehicle.chassis names body {wanted}, which does not exist")))?;
    if group.bodies.len() != 1 || group.kind != RigidBodyType::Dynamic {
        return Err(refused("vehicle.chassis must be a group of one dynamic body".to_owned()));
    }
    let track = format!("{}.wheels", group.name);
    if groups.iter().any(|group| group.name == track) {
        return Err(refused(format!("a vehicle names its wheel track {track}; rename that body group")));
    }
    let wheels = field("wheels")?
        .as_array()
        .filter(|wheels| (1..=MAX_WHEELS).contains(&wheels.len()))
        .ok_or_else(|| refused(format!("vehicle.wheels must be a list of 1 to {MAX_WHEELS} wheels")))?;
    let wheels = wheels.iter().enumerate().map(|(index, value)| wheel(index, value)).collect::<Result<_, _>>()?;
    Ok(Some(Vehicle { chassis, track, wheels, throttle: throttle(field("throttle")?)? }))
}

fn wheel(index: usize, value: &Value) -> Result<(Vector, f32), Error> {
    let at = format!("vehicle.wheels[{index}]");
    let fields = value
        .as_object()
        .filter(|fields| fields.keys().all(|field| field == "position" || field == "radius"))
        .ok_or_else(|| refused(format!("{at} must be {{ position, radius }}, got {value}")))?;
    let position = fields.get("position").ok_or_else(|| refused(format!("{at}.position is missing")))?;
    let position =
        vector(position).ok_or_else(|| refused(format!("{at}.position must be [x, y, z], got {position}")))?;
    Ok((position, above_zero(&format!("{at}.radius"), fields.get("radius"))?))
}

fn throttle(value: &Value) -> Result<Vec<(f64, f32)>, Error> {
    let listed = value.as_array().ok_or_else(|| refused("vehicle.throttle must be a list of keys".to_owned()))?;
    if listed.is_empty() {
        return Err(refused("vehicle.throttle is empty".to_owned()));
    }
    let mut keys: Vec<(f64, f32)> = Vec::new();
    for (index, value) in listed.iter().enumerate() {
        let at = format!("vehicle.throttle[{index}]");
        let fields = value
            .as_object()
            .filter(|fields| fields.keys().all(|field| field == "frame" || field == "value"))
            .ok_or_else(|| refused(format!("{at} must be {{ frame, value }}, got {value}")))?;
        let field = |name: &str| fields.get(name).ok_or_else(|| refused(format!("{at}.{name} is missing")));
        let frame = field("frame")?;
        let frame = frame
            .as_f64()
            .filter(|frame| keys.last().map_or(*frame >= 0.0, |last| *frame > last.0))
            .ok_or_else(|| refused(format!("{at}.frame must be above the one before, got {frame}")))?;
        let amount = field("value")?;
        let amount = number(amount).ok_or_else(|| refused(format!("{at}.value must be a number, got {amount}")))?;
        keys.push((frame, amount));
    }
    Ok(keys)
}
