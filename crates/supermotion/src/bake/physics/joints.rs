use rapier3d::{
    dynamics::{GenericJoint, JointAxesMask, JointAxis, RopeJoint, SpringJoint},
    math::{Pose, Rotation, Vector},
};
use serde_json::{Map, Value};

use super::{Group, above_zero, flag, number, refused, space, space::Space};
use crate::Error;

const MAX_JOINTS: usize = 10_000;
const MOTOR_DAMPING: f32 = 1000.0;

#[derive(Clone, Copy, PartialEq)]
enum Type {
    Hinge,
    Ball,
    Fixed,
    Slider,
    Rope,
    Spring,
}

pub(super) struct Joint {
    index: usize,
    kind: Type,
    pub(super) a: usize,
    pub(super) b: usize,
    pub(super) multibody: bool,
    anchors: [Vector; 2],
    axis: Vector,
    limits: Option<[f32; 2]>,
    pub(super) motor: Option<Motor>,
    length: Option<f32>,
    stiffness: f32,
    damping: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Motor {
    speed: f32,
    max_force: Option<f32>,
}

impl Joint {
    pub(super) fn is_line(&self) -> bool {
        matches!(self.kind, Type::Rope | Type::Spring)
    }

    pub(super) fn build(&self, poses: [&Pose; 2]) -> Result<GenericJoint, Error> {
        let apart = || {
            let [a, b] = [0, 1].map(|end| poses[end].transform_point(self.anchors[end]));
            (a - b).length()
        };
        let length = || self.length.unwrap_or_else(apart);
        let mut joint = match self.kind {
            Type::Hinge => GenericJoint::new(JointAxesMask::LOCKED_REVOLUTE_AXES),
            Type::Ball => GenericJoint::new(JointAxesMask::LOCKED_SPHERICAL_AXES),
            Type::Fixed => GenericJoint::new(JointAxesMask::LOCKED_FIXED_AXES),
            Type::Slider => GenericJoint::new(JointAxesMask::LOCKED_PRISMATIC_AXES),
            Type::Rope => {
                if length() <= 0.0 {
                    return Err(refused(format!("joint {}: a rope needs a length above 0", self.index)));
                }
                RopeJoint::new(length()).data
            }
            Type::Spring => SpringJoint::new(length(), self.stiffness, self.damping).data,
        };
        let basis = Rotation::from_rotation_arc(Vector::X, self.axis);
        let [one, two] = [0, 1].map(|end| Pose::from_parts(self.anchors[end], poses[end].rotation.inverse() * basis));
        joint.set_local_frame1(one).set_local_frame2(two);
        joint.set_contacts_enabled(self.is_line());
        let turning = if self.kind == Type::Hinge { JointAxis::AngX } else { JointAxis::LinX };
        if let Some(limits) = self.limits {
            joint.set_limits(turning, limits);
        }
        if let Some(motor) = self.motor {
            joint.set_motor_velocity(turning, motor.speed, MOTOR_DAMPING);
            if let Some(force) = motor.max_force {
                joint.set_motor_max_force(turning, force);
            }
        }
        Ok(joint)
    }
}

// why: for a link of a multibody rapier reads the length of a rope or spring along one axis only, not as a distance.
pub(super) fn aim(line: &mut GenericJoint, poses: [&Pose; 2]) {
    line.coupled_axes = JointAxesMask::empty();
    line.limits[0].min = -line.limits[0].max;
    let from = poses[0].transform_point(line.local_frame1.translation);
    let to = poses[1].transform_point(line.local_frame2.translation);
    if let Some(direction) = (to - from).try_normalize() {
        line.local_frame1.rotation = poses[0].rotation.inverse() * Rotation::from_rotation_arc(Vector::X, direction);
    }
}

pub(super) fn joints(value: Option<&Value>, groups: &[Group], space: Space) -> Result<Vec<Joint>, Error> {
    let Some(value) = value else { return Ok(Vec::new()) };
    let listed = value.as_array().ok_or_else(|| refused("joints must be a list".to_owned()))?;
    if listed.len() > MAX_JOINTS {
        return Err(refused(format!("{} joints; the limit is {MAX_JOINTS}", listed.len())));
    }
    listed.iter().enumerate().map(|(index, value)| joint(index, value, groups, space)).collect()
}

fn joint(index: usize, value: &Value, groups: &[Group], space: Space) -> Result<Joint, Error> {
    let at = format!("joint {index}");
    let fields = value.as_object().ok_or_else(|| refused(format!("{at} must be an object")))?;
    let kind_name = fields.get("type").unwrap_or(&Value::Null);
    let flat = space.plane.is_some();
    let (kind, own): (Type, &[&str]) = match kind_name.as_str() {
        Some("hinge") if flat => (Type::Hinge, &["limits", "motor", "multibody"]),
        Some("hinge") => (Type::Hinge, &["axis", "limits", "motor", "multibody"]),
        Some("ball") => (Type::Ball, &["multibody"]),
        Some("fixed") => (Type::Fixed, &["multibody"]),
        Some("slider") => (Type::Slider, &["axis", "limits", "motor", "multibody"]),
        Some("rope") => (Type::Rope, &["length"]),
        Some("spring") => (Type::Spring, &["length", "stiffness", "damping"]),
        _ => {
            return Err(refused(format!(
                "{at}.type must be hinge, ball, fixed, slider, rope or spring, got {kind_name}"
            )));
        }
    };
    let shared = ["type", "a", "b", "anchorA", "anchorB"];
    if let Some(field) = fields.keys().find(|field| !shared.contains(&field.as_str()) && !own.contains(&field.as_str()))
    {
        let kind = kind_name.as_str().unwrap_or_default();
        return Err(refused(format!("{at}.{field} is not a field of a {kind}")));
    }
    let (a, name) = body(&at, "a", fields, groups)?;
    let (b, _) = body(&at, "b", fields, groups)?;
    if a == b {
        return Err(refused(format!("{at} joins {name} to itself")));
    }
    let anchor = |field: &str| match fields.get(field) {
        None => Ok(Vector::ZERO),
        Some(value) => space
            .point(value)
            .ok_or_else(|| refused(format!("{at}.{field} must be {}, got {value}", space.shape_of_a_point()))),
    };
    let measured = |length: f32| if kind == Type::Hinge { length.to_radians() } else { space.length(length) };
    let axis = match fields.get("axis") {
        None if kind == Type::Hinge => {
            if flat {
                Vector::NEG_Z
            } else {
                Vector::Z
            }
        }
        None => Vector::X,
        Some(value) => space
            .point(value)
            .and_then(Vector::try_normalize)
            .ok_or_else(|| refused(format!("{at}.axis must be a direction, got {value}")))?,
    };
    let limits = match fields.get("limits") {
        None => None,
        Some(value) => Some(
            space::range(value)
                .filter(|[min, max]| min <= max)
                .ok_or_else(|| refused(format!("{at}.limits must be [min, max], got {value}")))?
                .map(measured),
        ),
    };
    let motor = match fields.get("motor") {
        None => None,
        Some(value) => Some(motor(&format!("{at}.motor"), value, measured)?),
    };
    let amount = |field: &str, default: f32| match fields.get(field) {
        None => Ok(default),
        Some(value) => number(value)
            .filter(|amount| *amount >= 0.0)
            .ok_or_else(|| refused(format!("{at}.{field} must be 0 or more, got {value}"))),
    };
    let length = match fields.get("length") {
        None => None,
        Some(value) => Some(space.length(above_zero(&format!("{at}.length"), Some(value))?)),
    };
    Ok(Joint {
        index,
        kind,
        a,
        b,
        multibody: flag(fields, "multibody", &format!("{at}.multibody"))?,
        anchors: [anchor("anchorA")?, anchor("anchorB")?],
        axis,
        limits,
        motor,
        length,
        stiffness: amount("stiffness", 100.0)?,
        damping: amount("damping", 1.0)?,
    })
}

fn motor(at: &str, value: &Value, measured: impl Fn(f32) -> f32) -> Result<Motor, Error> {
    let fields = value
        .as_object()
        .filter(|fields| fields.keys().all(|field| field == "speed" || field == "maxForce"))
        .ok_or_else(|| refused(format!("{at} must be {{ speed, maxForce }}, got {value}")))?;
    let speed = fields.get("speed").ok_or_else(|| refused(format!("{at}.speed is missing")))?;
    let speed = number(speed).ok_or_else(|| refused(format!("{at}.speed must be a number, got {speed}")))?;
    let max_force = match fields.get("maxForce") {
        None => None,
        Some(value) => Some(above_zero(&format!("{at}.maxForce"), Some(value))?),
    };
    Ok(Motor { speed: measured(speed), max_force })
}

pub(super) fn body(
    at: &str,
    end: &str,
    fields: &Map<String, Value>,
    groups: &[Group],
) -> Result<(usize, String), Error> {
    let value = fields.get(end).ok_or_else(|| refused(format!("{at}.{end} is missing")))?;
    let wanted = value.as_str().ok_or_else(|| refused(format!("{at}.{end} must be a body name, got {value}")))?;
    named(at, wanted, groups)
}

pub(super) fn named(at: &str, wanted: &str, groups: &[Group]) -> Result<(usize, String), Error> {
    let mut first = 0;
    for group in groups {
        let count = group.bodies.len();
        if group.name == wanted {
            if count > 1 {
                return Err(refused(format!(
                    "{at} names \"{wanted}\", which is {count} bodies; name one, such as {wanted}[0]"
                )));
            }
            return Ok((first, format!("{wanted}[0]")));
        }
        if let Some(item) = group.names().position(|name| name == wanted) {
            return Ok((first + item, wanted.to_owned()));
        }
        first += count;
    }
    Err(refused(format!("{at} names body \"{wanted}\", which does not exist")))
}
