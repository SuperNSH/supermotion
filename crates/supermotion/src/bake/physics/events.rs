use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use rapier3d::{
    dynamics::{RigidBodySet, SoftBodySet, SoftBodyTearEvent},
    geometry::{ColliderHandle, ColliderSet, CollisionEvent, ContactPair},
    math::Vector,
    pipeline::EventHandler,
};
use serde_json::Value;
use supermotion_3d::bake::Event;

use super::{number, refused};
use crate::Error;

const MAX_LIMIT: u64 = 20_000;
const FIELDS: [&str; 3] = ["minStrength", "limit", "cooldownFrames"];

pub(super) struct Settings {
    min_strength: f32,
    limit: usize,
    cooldown: u64,
}

pub(super) fn settings(value: Option<&Value>) -> Result<Settings, Error> {
    let mut settings = Settings { min_strength: 0.5, limit: 500, cooldown: 6 };
    let Some(value) = value else { return Ok(settings) };
    let fields = value.as_object().ok_or_else(|| refused("events must be an object".to_owned()))?;
    if let Some(field) = fields.keys().find(|field| !FIELDS.contains(&field.as_str())) {
        return Err(refused(format!("events.{field} is not a field; it takes {}", FIELDS.join(", "))));
    }
    if let Some(value) = fields.get("minStrength") {
        settings.min_strength = number(value)
            .filter(|strength| *strength >= 0.0)
            .ok_or_else(|| refused(format!("events.minStrength must be 0 or more, got {value}")))?;
    }
    if let Some(value) = fields.get("limit") {
        settings.limit =
            value.as_u64().filter(|limit| *limit <= MAX_LIMIT).ok_or_else(|| {
                refused(format!("events.limit must be a whole number from 0 to {MAX_LIMIT}, got {value}"))
            })? as usize;
    }
    if let Some(value) = fields.get("cooldownFrames") {
        settings.cooldown = value
            .as_u64()
            .ok_or_else(|| refused(format!("events.cooldownFrames must be a whole number of frames, got {value}")))?;
    }
    Ok(settings)
}

struct Touch {
    step: u64,
    delay: f64,
    pair: [u32; 2],
    a: Option<u32>,
    b: Option<u32>,
    strength: f32,
    position: Vector,
}

#[derive(Default)]
pub(super) struct Contacts {
    step: u64,
    touches: Mutex<Vec<Touch>>,
}

impl Contacts {
    pub(super) fn at_step(&mut self, step: u64) {
        self.step = step;
    }

    pub(super) fn events(self, settings: &Settings, rate: u32, fps: f64, frames: u32) -> Vec<Event> {
        let mut touches = self.touches.into_inner().unwrap_or_else(PoisonError::into_inner);
        touches.sort_by_key(|touch| (touch.step, touch.a.is_none(), touch.a, touch.b.is_none(), touch.b, touch.pair));
        let mut last = BTreeMap::new();
        let mut events = Vec::new();
        for touch in touches {
            let at = (touch.step as f64 / f64::from(rate) + touch.delay) * fps;
            let frame = at.floor() as u64;
            if touch.strength < settings.min_strength || frame >= u64::from(frames) {
                continue;
            }
            if last.get(&touch.pair).is_some_and(|last| frame < last + settings.cooldown) {
                continue;
            }
            last.insert(touch.pair, frame);
            events.push(Event {
                frame: frame as u32,
                sub: (at - at.floor()) as f32,
                kind: 0,
                a: touch.a,
                b: touch.b,
                strength: touch.strength,
                position: touch.position.to_array(),
            });
        }
        if events.len() > settings.limit {
            events.sort_by(|a, b| b.strength.total_cmp(&a.strength));
            events.truncate(settings.limit);
        }
        events
    }
}

impl EventHandler for Contacts {
    fn handle_collision_event(
        &self,
        bodies: &RigidBodySet,
        colliders: &ColliderSet,
        event: CollisionEvent,
        pair: Option<&ContactPair>,
    ) {
        let (true, Some(pair)) = (event.started(), pair) else { return };
        let Some((manifold, contact)) = pair.find_deepest_contact() else { return };
        let (one, two) = (&colliders[pair.collider1], &colliders[pair.collider2]);
        let normal = manifold.data.normal;
        let point = one.position().transform_point(contact.local_p1);
        let velocity = |collider: &rapier3d::geometry::Collider| {
            collider.parent().map_or(Vector::ZERO, |body| bodies[body].velocity_at_point(point))
        };
        let strength = (velocity(one) - velocity(two)).dot(normal);
        if strength <= 0.0 {
            return;
        }
        let item = |data: u128| u32::try_from(data).ok().and_then(|data| data.checked_sub(1));
        let (mut a, mut b) = (item(one.user_data), item(two.user_data));
        if a.is_none() || b.is_some_and(|b| a.is_some_and(|a| b < a)) {
            std::mem::swap(&mut a, &mut b);
        }
        let raw = |handle: ColliderHandle| handle.into_raw_parts().0;
        let mut ids = [raw(pair.collider1), raw(pair.collider2)];
        ids.sort_unstable();
        let touch = Touch {
            step: self.step,
            delay: f64::from(contact.dist.max(0.0)) / f64::from(strength),
            pair: ids,
            a,
            b,
            strength,
            position: point + normal * (contact.dist * 0.5),
        };
        self.touches.lock().unwrap_or_else(PoisonError::into_inner).push(touch);
    }

    fn handle_contact_force_event(
        &self,
        _dt: f32,
        _bodies: &RigidBodySet,
        _colliders: &ColliderSet,
        _pair: &ContactPair,
        _force: f32,
    ) {
    }

    fn handle_soft_body_tear_event(&self, _soft_bodies: &SoftBodySet, _event: &SoftBodyTearEvent) {}
}
