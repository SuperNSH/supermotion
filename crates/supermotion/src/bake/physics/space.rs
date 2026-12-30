use rapier3d::{
    geometry::{ColliderBuilder, SharedShape},
    math::{Pose, Rotation, Vector, glamx::Vec2},
};
use serde_json::Value;

use super::{above_zero, number, refused, vector};
use crate::Error;

pub(super) const HALF_DEPTH: f32 = 0.5;

#[derive(Clone, Copy)]
pub(super) struct Space {
    pub(super) plane: Option<f32>,
}

impl Space {
    pub(super) fn new(plane: Option<&Value>) -> Result<Self, Error> {
        let Some(value) = plane else { return Ok(Self { plane: None }) };
        let fields = value.as_object().filter(|fields| fields.keys().all(|field| field == "pixelsPerMetre"));
        let fields = fields.ok_or_else(|| refused(format!("plane must be {{ pixelsPerMetre }}, got {value}")))?;
        let scale = above_zero("plane.pixelsPerMetre", fields.get("pixelsPerMetre"))?;
        Ok(Self { plane: Some(scale) })
    }

    pub(super) fn channels(self) -> u32 {
        if self.plane.is_some() { 3 } else { 7 }
    }

    pub(super) fn shape_of_a_point(self) -> &'static str {
        if self.plane.is_some() { "[x, y]" } else { "[x, y, z]" }
    }

    pub(super) fn length(self, length: f32) -> f32 {
        self.plane.map_or(length, |scale| length / scale)
    }

    pub(super) fn point(self, value: &Value) -> Option<Vector> {
        let Some(scale) = self.plane else { return vector(value) };
        match value.as_array()?.as_slice() {
            [x, y] => Some(Vector::new(number(x)? / scale, -number(y)? / scale, 0.0)),
            _ => None,
        }
    }

    pub(super) fn angles(self, value: &Value) -> Option<Vector> {
        match self.plane {
            Some(_) => number(value).map(|degrees| Vector::new(0.0, 0.0, -degrees)),
            None => vector(value),
        }
    }

    pub(super) fn angles_are_lists(self) -> bool {
        self.plane.is_none()
    }

    pub(super) fn record(self, pose: &Pose, last: &[f32; 7]) -> [f32; 7] {
        let (at, turn) = (pose.translation, pose.rotation);
        let Some(scale) = self.plane else { return [at.x, at.y, at.z, turn.x, turn.y, turn.z, turn.w] };
        let angle = -(2.0 * Vec2::new(turn.w, turn.z).to_angle()).to_degrees();
        let by = angle - last[2];
        [at.x * scale, -at.y * scale, last[2] + by - 360.0 * (by / 360.0).round(), 0.0, 0.0, 0.0, 0.0]
    }

    pub(super) fn first_record(self, pose: &Pose, degrees: Vector) -> [f32; 7] {
        self.record(pose, &[0.0, 0.0, -degrees.z, 0.0, 0.0, 0.0, 0.0])
    }

    pub(super) fn event_position(self, at: [f32; 3]) -> [f32; 3] {
        self.plane.map_or(at, |scale| [at[0] * scale, -at[1] * scale, 0.0])
    }

    pub(super) fn walls(self, value: Option<&Value>) -> Result<Vec<ColliderBuilder>, Error> {
        let Some(value) = value.filter(|value| **value != Value::Bool(false)) else { return Ok(Vec::new()) };
        let sides = if self.plane.is_some() { ["x", "y"] } else { ["x", "z"] };
        let fields = value.as_object().ok_or_else(|| {
            refused(format!(
                "walls must be false or an object with {} and {} as [min, max], got {value}",
                sides[0], sides[1]
            ))
        })?;
        if let Some(field) = fields.keys().find(|field| !sides.contains(&field.as_str())) {
            return Err(refused(format!("walls.{field} is not a field; it takes {}", sides.join(", "))));
        }
        let mut walls = Vec::new();
        for (side, axis) in
            sides.into_iter().zip([Vector::X, if self.plane.is_some() { Vector::NEG_Y } else { Vector::Z }])
        {
            let Some(value) = fields.get(side) else { continue };
            let [min, max] = range(value)
                .filter(|[min, max]| min < max)
                .ok_or_else(|| refused(format!("walls.{side} must be [min, max], got {value}")))?;
            for (at, normal) in [(min, axis), (max, -axis)] {
                let halfspace = ColliderBuilder::new(SharedShape::halfspace(normal));
                walls.push(halfspace.translation(axis * self.length(at)));
            }
        }
        Ok(walls)
    }
}

pub(super) fn range(value: &Value) -> Option<[f32; 2]> {
    match value.as_array()?.as_slice() {
        [min, max] => Some([number(min)?, number(max)?]),
        _ => None,
    }
}

pub(in crate::bake) fn turn(degrees: Vector) -> Rotation {
    let [x, y, z] = degrees.to_array().map(f32::to_radians);
    // why: the order Mesh's rotation prop uses, so a baked body and a placed mesh turn alike.
    Rotation::from_rotation_y(y) * Rotation::from_rotation_x(x) * Rotation::from_rotation_z(z)
}
