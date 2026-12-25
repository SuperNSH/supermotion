use rapier3d::math::{Pose, Vector};
use serde_json::Value;

use super::{refused, space, space::Space};
use crate::Error;

pub(super) struct Path(Vec<Key>);

struct Key {
    frame: f64,
    position: Vector,
    degrees: Vector,
}

impl Path {
    pub(super) fn new(at: &str, value: Option<&Value>, space: Space) -> Result<Self, Error> {
        let value = value.ok_or_else(|| refused(format!("{at} is missing")))?;
        let listed = value.as_array().ok_or_else(|| refused(format!("{at} must be a list of keys")))?;
        if listed.is_empty() {
            return Err(refused(format!("{at} is empty")));
        }
        let mut keys: Vec<Key> = Vec::new();
        for (index, value) in listed.iter().enumerate() {
            let at = format!("{at}[{index}]");
            let fields = value
                .as_object()
                .filter(|fields| fields.keys().all(|field| ["frame", "position", "rotation"].contains(&field.as_str())))
                .ok_or_else(|| refused(format!("{at} must be {{ frame, position, rotation }}, got {value}")))?;
            let field = |name: &str| fields.get(name).ok_or_else(|| refused(format!("{at}.{name} is missing")));
            let frame = field("frame")?;
            let frame = frame
                .as_f64()
                .filter(|frame| keys.last().map_or(*frame >= 0.0, |last| *frame > last.frame))
                .ok_or_else(|| refused(format!("{at}.frame must be above the one before, got {frame}")))?;
            let position = field("position")?;
            let position = space.point(position).ok_or_else(|| {
                refused(format!("{at}.position must be {}, got {position}", space.shape_of_a_point()))
            })?;
            let degrees = match fields.get("rotation") {
                None => Vector::ZERO,
                Some(value) => {
                    space.angles(value).ok_or_else(|| refused(format!("{at}.rotation is not an angle: {value}")))?
                }
            };
            keys.push(Key { frame, position, degrees });
        }
        Ok(Self(keys))
    }

    pub(super) fn at(&self, frame: f64) -> (Pose, Vector) {
        let next = self.0.partition_point(|key| key.frame <= frame);
        let from = &self.0[next.saturating_sub(1)];
        let to = self.0.get(next).unwrap_or(from);
        let span = to.frame - from.frame;
        let t = if span > 0.0 { ((frame - from.frame) / span).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let degrees = from.degrees + (to.degrees - from.degrees) * t;
        (Pose::from_parts(from.position + (to.position - from.position) * t, space::turn(degrees)), degrees)
    }
}
