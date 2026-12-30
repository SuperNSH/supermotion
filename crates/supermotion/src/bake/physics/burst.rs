use rapier3d::{
    dynamics::RigidBodyHandle,
    geometry::{Collider, ColliderHandle, Ray},
    math::Vector,
    pipeline::{PhysicsWorld, QueryFilter},
};
use serde_json::{Map, Value};

use super::{above_zero, flag, frame, refused, space::Space, stand_in};
use crate::Error;

const MAX_BURSTS: usize = 1000;
const FIELDS: [&str; 5] = ["frame", "position", "strength", "radius", "lineOfSight"];

pub(super) struct Burst {
    pub(super) frame: u32,
    at: Vector,
    strength: f32,
    radius: f32,
    pub(super) line_of_sight: bool,
}

impl Burst {
    pub(super) fn push(&self, world: &PhysicsWorld, handle: RigidBodyHandle) -> Option<Vector> {
        let away = world.bodies[handle].center_of_mass() - self.at;
        let left = 1.0 - away.length() / self.radius;
        if left <= 0.0 || self.line_of_sight && hidden(world, handle, self.at, away) {
            return None;
        }
        away.try_normalize().map(|way| way * (self.strength * left))
    }
}

fn hidden(world: &PhysicsWorld, handle: RigidBodyHandle, from: Vector, away: Vector) -> bool {
    let of_a_body = |_: ColliderHandle, collider: &Collider| collider.parent().is_some();
    let filter =
        QueryFilter::new().exclude_rigid_body(handle).exclude_sensors().groups(stand_in::RIGID).predicate(&of_a_body);
    world.cast_ray(&Ray::new(from, away), 1.0, false, filter).is_some()
}

pub(super) fn bursts(value: Option<&Value>, space: Space) -> Result<Vec<Burst>, Error> {
    let Some(value) = value else { return Ok(Vec::new()) };
    let listed = value.as_array().ok_or_else(|| refused("burst must be a list".to_owned()))?;
    if listed.len() > MAX_BURSTS {
        return Err(refused(format!("{} bursts; the limit is {MAX_BURSTS}", listed.len())));
    }
    listed.iter().enumerate().map(|(index, value)| burst(&format!("burst[{index}]"), value, space)).collect()
}

fn burst(at: &str, value: &Value, space: Space) -> Result<Burst, Error> {
    let none = Map::new();
    let fields = value.as_object().unwrap_or(&none);
    if let Some(field) = fields.keys().find(|field| !FIELDS.contains(&field.as_str())) {
        return Err(refused(format!("{at}.{field} is not a field; it takes {}", FIELDS.join(", "))));
    }
    let given = |field: &str| fields.get(field).ok_or_else(|| refused(format!("{at}.{field} is missing")));
    let (when, place) = (given("frame")?, given("position")?);
    Ok(Burst {
        frame: frame(when).ok_or_else(|| refused(format!("{at}.frame must be a whole frame from 0, got {when}")))?,
        at: space
            .point(place)
            .ok_or_else(|| refused(format!("{at}.position must be {}, got {place}", space.shape_of_a_point())))?,
        strength: above_zero(&format!("{at}.strength"), fields.get("strength"))?,
        radius: space.length(above_zero(&format!("{at}.radius"), fields.get("radius"))?),
        line_of_sight: flag(fields, "lineOfSight", &format!("{at}.lineOfSight"))?,
    })
}
