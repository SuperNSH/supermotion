use std::collections::BTreeMap;

use rapier3d::{
    dynamics::RigidBodyType,
    geometry::{Collider, ColliderHandle, ContactPair},
    math::{Pose, Vector},
    pipeline::PhysicsWorld,
};
use rustc_hash::FxHashSet;
use serde_json::Value;
use supermotion_3d::bake::Event;

use super::{number, refused, stand_in::whole_mass};
use crate::Error;

const MAX_LIMIT: u64 = 20_000;
const HIT: u32 = 0;
pub(super) const TEAR: u32 = 1;
pub(super) const RELEASE: u32 = 2;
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
    kind: u32,
    delay: f64,
    pair: [u32; 2],
    a: Option<u32>,
    b: Option<u32>,
    strength: f32,
    position: Vector,
}

impl Touch {
    fn event(&self, rate: u32, fps: f64, frames: u32) -> Option<Event> {
        let at = (self.step as f64 / f64::from(rate) + self.delay) * fps;
        let frame = at.floor() as u64;
        (frame < u64::from(frames)).then(|| Event {
            frame: frame as u32,
            sub: (at - at.floor()) as f32,
            kind: self.kind,
            a: self.a,
            b: self.b,
            strength: self.strength,
            position: self.position.to_array(),
        })
    }
}

pub(super) struct Blow {
    pub(super) struck: usize,
    pub(super) by: usize,
    pub(super) strength: f32,
}

pub(super) struct Mark {
    touches: usize,
    touching: FxHashSet<[u32; 2]>,
}

fn item(collider: &Collider) -> Option<u32> {
    u32::try_from(collider.user_data).ok()?.checked_sub(1)
}

pub(super) fn contacts(world: &PhysicsWorld) -> impl Iterator<Item = (usize, usize, f32)> {
    world.narrow_phase.contact_pairs().filter_map(|pair| {
        let push = pair.total_impulse_magnitude();
        if push <= 0.0 {
            return None;
        }
        let of = |handle| Some(item(&world.colliders[handle])? as usize);
        Some((of(pair.collider1)?, of(pair.collider2)?, push))
    })
}

#[derive(Clone, Copy, Default)]
struct Motion {
    linear: Vector,
    angular: Vector,
    centre: Vector,
    pose: Pose,
}

#[derive(Default)]
pub(super) struct Contacts {
    before: Vec<Motion>,
    touching: FxHashSet<[u32; 2]>,
    next_touching: FxHashSet<[u32; 2]>,
    touches: Vec<Touch>,
    releases: Vec<Touch>,
}

impl Contacts {
    pub(super) fn before_step(&mut self, world: &PhysicsWorld) {
        for (handle, body) in world.bodies.iter() {
            let index = handle.into_raw_parts().0 as usize;
            if index >= self.before.len() {
                self.before.resize(index + 1, Motion::default());
            }
            self.before[index] = Motion {
                linear: body.linvel(),
                angular: body.angvel(),
                centre: body.center_of_mass(),
                pose: *body.position(),
            };
        }
    }

    pub(super) fn mark(&self) -> Mark {
        Mark { touches: self.touches.len(), touching: self.touching.clone() }
    }

    pub(super) fn rewind(&mut self, mark: &Mark) {
        self.touches.truncate(mark.touches);
        self.touching.clone_from(&mark.touching);
    }

    pub(super) fn after_step(&mut self, world: &PhysicsWorld, step: u64) {
        let longest = f64::from(world.integration_parameters.dt);
        self.next_touching.clear();
        for pair in world.narrow_phase.contact_pairs() {
            // why: rapier reports a contact as started 2 cm early, so only its impulse says the two pushed.
            if pair.total_impulse_magnitude() <= 0.0 {
                continue;
            }
            let soft = |handle: ColliderHandle| {
                let body = world.colliders[handle].parent();
                body.is_some_and(|body| world.bodies[body].body_type() == RigidBodyType::SoftFrame)
            };
            if soft(pair.collider1) || soft(pair.collider2) {
                continue;
            }
            let raw = |handle: ColliderHandle| handle.into_raw_parts().0;
            let mut ids = [raw(pair.collider1), raw(pair.collider2)];
            ids.sort_unstable();
            self.next_touching.insert(ids);
            if !self.touching.contains(&ids) {
                self.touches.extend(self.touch(world, pair, ids, step, longest));
            }
        }
        std::mem::swap(&mut self.touching, &mut self.next_touching);
    }

    fn touch(&self, world: &PhysicsWorld, pair: &ContactPair, ids: [u32; 2], step: u64, longest: f64) -> Option<Touch> {
        let (manifold, contact) = pair.find_deepest_contact()?;
        let (one, two) = (&world.colliders[pair.collider1], &world.colliders[pair.collider2]);
        let normal = manifold.data.normal;
        let motion = |collider: &Collider| {
            let handle = collider.parent()?;
            let mut motion = self.before[handle.into_raw_parts().0 as usize];
            let body = &world.bodies[handle];
            // why: rapier sets a kinematic body's velocity inside the step, from where its path sends it.
            if body.is_kinematic() {
                (motion.linear, motion.angular) = (body.linvel(), body.angvel());
            }
            Some(motion)
        };
        let (first, second) = (motion(one), motion(two));
        let pose = first.map_or(*one.position(), |motion| match one.position_wrt_parent() {
            Some(local) => motion.pose * *local,
            None => motion.pose,
        });
        let point = pose.transform_point(contact.local_p1);
        let velocity = |motion: Option<Motion>| {
            motion.map_or(Vector::ZERO, |motion| motion.linear + motion.angular.cross(point - motion.centre))
        };
        let inverse_mass = |collider: &Collider| {
            let body = &world.bodies[collider.parent()?];
            body.is_dynamic().then(|| whole_mass(body).recip())
        };
        let pushed = pair.total_impulse_magnitude()
            * (inverse_mass(one).unwrap_or_default() + inverse_mass(two).unwrap_or_default());
        let closing = (velocity(first) - velocity(second)).dot(normal);
        // why: in a row struck within one step the next pair is not closing yet; two bodies alone push under 2x their speed.
        let strength = if closing < pushed / 4.0 { pushed / 2.0 } else { closing };
        if strength <= 0.0 {
            return None;
        }
        let (mut a, mut b) = (item(one), item(two));
        if a.is_none() || b.is_some_and(|b| a.is_some_and(|a| b < a)) {
            std::mem::swap(&mut a, &mut b);
        }
        Some(Touch {
            step,
            kind: HIT,
            delay: (f64::from(contact.dist.max(0.0)) / f64::from(strength)).min(longest),
            pair: ids,
            a,
            b,
            strength,
            position: point + normal * (contact.dist * 0.5),
        })
    }

    pub(super) fn blows(&self, step: u64) -> impl Iterator<Item = Blow> {
        let latest = self.touches.iter().rev().take_while(move |touch| touch.step == step);
        latest.filter_map(|touch| Some((touch.a? as usize, touch.b? as usize, touch))).flat_map(|(a, b, touch)| {
            let strength = touch.strength;
            [Blow { struck: a, by: b, strength }, Blow { struck: b, by: a, strength }]
        })
    }

    pub(super) fn release(&mut self, step: u64, delay: f64, item: usize, by: Option<(usize, f32)>, position: Vector) {
        self.releases.push(Touch {
            step,
            kind: RELEASE,
            delay,
            pair: [u32::MAX; 2],
            a: Some(item as u32),
            b: by.map(|(by, _)| by as u32),
            strength: by.map_or(0.0, |(_, strength)| strength),
            position,
        });
    }

    pub(super) fn tear(&mut self, step: u64, dt: f32, item: u32, strength: f32, position: Vector) {
        let delay = f64::from(dt);
        self.touches.push(Touch {
            step,
            kind: TEAR,
            delay,
            pair: [u32::MAX, item],
            a: Some(item),
            b: None,
            strength,
            position,
        });
    }

    pub(super) fn events(self, settings: &Settings, rate: u32, fps: f64, frames: u32) -> Vec<Event> {
        let mut touches = self.touches;
        touches.sort_by_key(|touch| {
            (touch.step, touch.kind, touch.a.is_none(), touch.a, touch.b.is_none(), touch.b, touch.pair)
        });
        let mut last = BTreeMap::new();
        let mut events = Vec::new();
        for touch in touches {
            if touch.kind == HIT && touch.strength < settings.min_strength {
                continue;
            }
            let Some(event) = touch.event(rate, fps, frames) else { continue };
            let frame = u64::from(event.frame);
            if last.get(&touch.pair).is_some_and(|last| frame < last + settings.cooldown) {
                continue;
            }
            last.insert(touch.pair, frame);
            events.push(event);
        }
        if events.len() > settings.limit {
            events.sort_by(|a, b| b.strength.total_cmp(&a.strength));
            events.truncate(settings.limit);
        }
        events.extend(self.releases.iter().filter_map(|touch| touch.event(rate, fps, frames)));
        events
    }
}
