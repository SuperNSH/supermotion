use std::f64::consts::TAU;

use glam::{DVec3, Vec3, Vec4};

use crate::error::{Error, Result};
use crate::noise::{self, Seed};

pub(crate) const MAX_EMITTED: u32 = 5000;
const MAX_ORIGIN_FRAMES: usize = 600;
const MAX_BOUNCES: u32 = 8;
const MAX_NEWTON_STEPS: u32 = 32;
const REST_SECONDS: f64 = 1.0 / 60.0;
const STREAK_SECONDS: f64 = 0.05;
const SMALL_DRAG: f64 = 1e-4;
const FAR: f64 = 1e6;
const FAST: f64 = 1e5;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Turbulence {
    pub(crate) scale: f64,
    pub(crate) strength: f64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Toward {
    pub(crate) position: DVec3,
    pub(crate) strength: f64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Floor {
    pub(crate) y: f64,
    pub(crate) bounce: f64,
    pub(crate) friction: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct Origin {
    pub(crate) from: f64,
    pub(crate) step: f64,
    pub(crate) points: Vec<DVec3>,
}

impl Origin {
    pub(crate) fn still(point: DVec3) -> Self {
        Self { from: 0.0, step: 1.0, points: vec![point] }
    }

    fn at(&self, time: f64) -> DVec3 {
        let last = self.points.len() - 1;
        let along = ((time - self.from) / self.step).clamp(0.0, last as f64);
        let low = along as usize;
        self.points[low].lerp(self.points[(low + 1).min(last)], along - low as f64)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Emitter {
    pub(crate) rate: f64,
    pub(crate) burst: u32,
    pub(crate) duration: Option<f64>,
    pub(crate) life: f64,
    pub(crate) time: f64,
    pub(crate) origin: Origin,
    pub(crate) direction: DVec3,
    pub(crate) spread_degrees: f64,
    pub(crate) speed: [f64; 2],
    pub(crate) gravity: DVec3,
    pub(crate) drag: f64,
    pub(crate) turbulence: Option<Turbulence>,
    pub(crate) toward: Option<Toward>,
    pub(crate) floor: Option<Floor>,
    pub(crate) size: [f64; 2],
    pub(crate) opacity: [f64; 2],
    pub(crate) colors: Vec<Vec4>,
    pub(crate) color_over_life: Vec<Vec4>,
    pub(crate) streak: bool,
    pub(crate) seed: u32,
}

impl Default for Emitter {
    fn default() -> Self {
        Self {
            rate: 60.0,
            burst: 0,
            duration: None,
            life: 2.0,
            time: 0.0,
            origin: Origin::still(DVec3::ZERO),
            direction: DVec3::Y,
            spread_degrees: 40.0,
            speed: [1.0, 3.0],
            gravity: DVec3::ZERO,
            drag: 0.0,
            turbulence: None,
            toward: None,
            floor: None,
            size: [0.1, 0.0],
            opacity: [1.0, 0.0],
            colors: vec![Vec4::ONE],
            color_over_life: Vec::new(),
            streak: false,
            seed: 1,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Emitted {
    pub(crate) positions: Vec<Vec3>,
    pub(crate) tails: Vec<Vec3>,
    pub(crate) colors: Vec<Vec4>,
    pub(crate) sizes: Vec<f32>,
}

#[derive(Clone, Copy)]
enum Salt {
    Heading = 1,
    Speed = 2,
    Color = 3,
    Turn = 4,
}

fn unit(seed: u32, index: u32, salt: Salt) -> f64 {
    let salt = salt as u32;
    let mut h = seed.wrapping_mul(0x9e37_79b1) ^ index.wrapping_mul(0x85eb_ca77) ^ salt.wrapping_mul(0xc2b2_ae3d);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    f64::from(h) / 4_294_967_296.0
}

fn mix([from, to]: [f64; 2], along: f64) -> f64 {
    from + (to - from) * along
}

fn carry_and_fall(drag: f64, age: f64) -> (f64, f64) {
    let lost = drag * age;
    if lost < SMALL_DRAG {
        return (age * (1.0 - 0.5 * lost), 0.5 * age * age * (1.0 - lost / 3.0));
    }
    let carry = -(-lost).exp_m1() / drag;
    (carry, (age - carry) / drag)
}

fn color_along(colors: &[Vec4], along: f64) -> Vec4 {
    let Some(last) = colors.len().checked_sub(1) else { return Vec4::ONE };
    let at = along * last as f64;
    let low = (at as usize).min(last);
    colors[low].lerp(colors[(low + 1).min(last)], (at - low as f64) as f32)
}

#[derive(Clone, Copy)]
struct Flight {
    from: DVec3,
    velocity: DVec3,
    gravity: DVec3,
    drag: f64,
}

impl Flight {
    fn place(&self, age: f64) -> DVec3 {
        let (carry, fall) = carry_and_fall(self.drag, age);
        self.from + self.velocity * carry + self.gravity * fall
    }

    fn velocity(&self, age: f64) -> DVec3 {
        let (carry, _) = carry_and_fall(self.drag, age);
        self.velocity * (-self.drag * age).exp() + self.gravity * carry
    }

    fn crossing(&self, floor: f64, end: f64) -> f64 {
        let bends_down = self.gravity.y < self.drag * self.velocity.y;
        let mut age = if bends_down { end } else { 0.0 };
        for _ in 0..MAX_NEWTON_STEPS {
            let step = (self.place(age).y - floor) / self.velocity(age).y;
            age = (age - step).clamp(0.0, end);
            if step.abs() < 1e-9 {
                break;
            }
        }
        age
    }
}

struct Cone {
    axis: DVec3,
    side: DVec3,
    up: DVec3,
    edge_cosine: f64,
}

impl Emitter {
    pub(crate) fn check(&self) -> Result<()> {
        let fail = |message: String| Err(Error::new(format!("Emitter3D: {message}")));
        let ranges = [
            ("rate", self.rate, 0.0, FAST),
            ("life", self.life, 0.01, 600.0),
            ("duration", self.duration.unwrap_or(0.0), 0.0, f64::MAX),
            ("spread", self.spread_degrees, 0.0, 360.0),
            ("speed", self.speed[0], 0.0, FAST),
            ("speed", self.speed[1], 0.0, FAST),
            ("drag", self.drag, 0.0, 100.0),
            ("size", self.size[0], 0.0, 1e4),
            ("size", self.size[1], 0.0, 1e4),
            ("opacity", self.opacity[0], 0.0, 1.0),
            ("opacity", self.opacity[1], 0.0, 1.0),
            ("turbulence scale", self.turbulence.map_or(0.0, |swirl| swirl.scale), 0.0, 1000.0),
            ("turbulence strength", self.turbulence.map_or(0.0, |swirl| swirl.strength), -FAST, FAST),
            ("toward strength", self.toward.map_or(0.0, |toward| toward.strength), 0.0, 1.0),
            ("floor y", self.floor.map_or(0.0, |floor| floor.y), -FAR, FAR),
            ("floor bounce", self.floor.map_or(0.0, |floor| floor.bounce), 0.0, 1.0),
            ("floor friction", self.floor.map_or(0.0, |floor| floor.friction), 0.0, 1.0),
        ];
        for (name, value, low, high) in ranges {
            if (low..=high).contains(&value) {
                continue;
            }
            return fail(if high == f64::MAX {
                format!("{name} must be a finite number 0 or above, not {value}")
            } else {
                format!("{name} must be from {low} to {high}, not {value}")
            });
        }
        if !self.time.is_finite() {
            return fail(format!("time must be a finite number, not {}", self.time));
        }
        let toward = self.toward.map_or(DVec3::ZERO, |toward| toward.position);
        for (name, vector, most) in
            [("direction", self.direction, FAR), ("gravity", self.gravity, FAST), ("toward position", toward, FAR)]
        {
            if !(vector.is_finite() && vector.abs().max_element() <= most) {
                return fail(format!("{name} must hold numbers from -{most} to {most}, not {vector}"));
            }
        }
        if self.direction.try_normalize().is_none() {
            return fail("direction must not be zero".to_owned());
        }
        if self.origin.points.is_empty() || !(self.origin.step > 0.0 && self.origin.from.is_finite()) {
            return fail("origin needs a point and a step above 0".to_owned());
        }
        if self.origin.points.len() > MAX_ORIGIN_FRAMES + 1 {
            return fail(format!(
                "life spans {} frames of a moving origin, at most {MAX_ORIGIN_FRAMES}",
                self.origin.points.len() - 1
            ));
        }
        if let Some(point) =
            self.origin.points.iter().find(|point| !(point.is_finite() && point.abs().max_element() <= FAR))
        {
            return fail(format!("origin must hold numbers from -{FAR} to {FAR}, not {point}"));
        }
        if self.colors.is_empty() {
            return fail("colors must not be empty".to_owned());
        }
        if !self.colors.iter().chain(&self.color_over_life).all(|color| color.is_finite()) {
            return fail("a color must be finite".to_owned());
        }
        if self.floor.is_some() && self.gravity.y > 0.0 {
            return fail("floor needs gravity that points down".to_owned());
        }
        let births = self.duration.map_or(self.life, |duration| duration.min(self.life));
        let living = self.rate * births + f64::from(self.burst);
        if living > f64::from(MAX_EMITTED) {
            return fail(format!("rate x life plus burst must be at most {MAX_EMITTED} particles, got {living}"));
        }
        Ok(())
    }

    fn living(&self) -> impl Iterator<Item = (u32, f64)> + '_ {
        let ends = self.duration.unwrap_or(f64::INFINITY);
        let first = ((self.time - self.life) * self.rate).floor().max(0.0) as u64;
        let end = if self.rate > 0.0 && self.time >= 0.0 {
            ((self.time.min(ends) * self.rate) as u64).saturating_add(2)
        } else {
            0
        };
        let steady = (first..end)
            .map(move |index| (index.wrapping_add(u64::from(self.burst)) as u32, index as f64 / self.rate))
            .filter(move |&(_, born)| born < ends);
        (0..self.burst)
            .map(|index| (index, 0.0))
            .chain(steady)
            .map(move |(index, born)| (index, self.time - born))
            .filter(move |(_, age)| (0.0..self.life).contains(age))
    }

    fn cone(&self) -> Cone {
        let axis = self.direction.normalize();
        let (side, up) = axis.any_orthonormal_pair();
        Cone { axis, side, up, edge_cosine: (self.spread_degrees.to_radians() * 0.5).cos() }
    }

    fn launch(&self, cone: &Cone, index: u32) -> DVec3 {
        let cosine = mix([1.0, cone.edge_cosine], unit(self.seed, index, Salt::Heading));
        let sine = (1.0 - cosine * cosine).max(0.0).sqrt();
        let (turn_sine, turn_cosine) = (unit(self.seed, index, Salt::Turn) * TAU).sin_cos();
        let heading = cone.axis * cosine + (cone.side * turn_cosine + cone.up * turn_sine) * sine;
        heading * mix(self.speed, unit(self.seed, index, Salt::Speed))
    }

    fn fly(&self, start: DVec3, launch: DVec3, age: f64) -> DVec3 {
        let mut flight = Flight { from: start, velocity: launch, gravity: self.gravity, drag: self.drag };
        let Some(floor) = self.floor else { return flight.place(age) };
        flight.from.y = flight.from.y.max(floor.y);
        let mut left = age;
        for _ in 0..MAX_BOUNCES {
            let end = flight.place(left);
            if end.y >= floor.y {
                return end;
            }
            let hit = flight.crossing(floor.y, left);
            let speed = flight.velocity(hit);
            let kept = 1.0 - floor.friction;
            flight.from = flight.place(hit).with_y(floor.y);
            flight.velocity = DVec3::new(speed.x * kept, -speed.y * floor.bounce, speed.z * kept);
            left -= hit;
            if flight.velocity.y <= self.gravity.y.abs() * REST_SECONDS {
                break;
            }
        }
        flight.from
    }

    fn place(&self, start: DVec3, launch: DVec3, age: f64, swirl_seeds: [u32; 3]) -> DVec3 {
        let mut place = self.fly(start, launch, age);
        let lived = age / self.life;
        if let Some(Turbulence { scale, strength }) = self.turbulence {
            let at = place * scale;
            let swirl = noise::seeded_curl3d(at.x, at.y, at.z + age, swirl_seeds);
            place += DVec3::from_array(swirl) * (strength * lived);
        }
        if let Some(Toward { position, strength }) = self.toward {
            place += (position - place) * (strength * lived * lived * (3.0 - 2.0 * lived));
        }
        if let Some(floor) = self.floor {
            place.y = place.y.max(floor.y);
        }
        place
    }

    pub(crate) fn emit(&self) -> Emitted {
        let mut out = Emitted::default();
        let cone = self.cone();
        let swirl_seeds = noise::curl_seeds(&Seed::Number(self.seed));
        for (index, age) in self.living() {
            let lived = age / self.life;
            let size = mix(self.size, lived) as f32;
            let opacity = mix(self.opacity, lived) as f32;
            if size <= 0.0 || opacity <= 0.0 {
                continue;
            }
            let start = self.origin.at(self.time - age);
            let launch = self.launch(&cone, index);
            let place = |age: f64| self.place(start, launch, age, swirl_seeds).as_vec3();
            let picked = (unit(self.seed, index, Salt::Color) * self.colors.len() as f64) as usize;
            let color = self.colors[picked] * color_along(&self.color_over_life, lived);
            out.positions.push(place(age));
            if self.streak {
                out.tails.push(place((age - STREAK_SECONDS).max(0.0)));
            }
            out.colors.push(color * Vec4::new(1.0, 1.0, 1.0, opacity));
            out.sizes.push(size);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAUNCHES: u32 = 300;

    fn sparks(time: f64) -> Emitter {
        Emitter {
            rate: 500.0,
            burst: 500,
            life: 3.0,
            time,
            origin: Origin::still(DVec3::Y),
            spread_degrees: 90.0,
            speed: [2.0, 6.0],
            gravity: DVec3::new(0.0, -9.81, 0.0),
            drag: 0.4,
            floor: Some(Floor { y: 0.0, bounce: 0.5, friction: 0.3 }),
            size: [0.05, 0.05],
            opacity: [1.0, 1.0],
            seed: 7,
            ..Emitter::default()
        }
    }

    fn steady(time: f64) -> Emitter {
        Emitter { time, size: [0.1, 0.1], opacity: [1.0, 1.0], ..Emitter::default() }
    }

    fn message(emitter: Emitter) -> String {
        emitter.check().expect_err("the emitter must be refused").message().to_owned()
    }

    #[test]
    fn particles_stay_above_the_floor_and_never_jump() {
        for drag in [0.0, 1e-5, 0.4, 3.0] {
            let emitter = Emitter { drag, ..sparks(0.0) };
            for index in 0..LAUNCHES {
                let launch = DVec3::new(
                    unit(1, index, Salt::Heading) * 4.0 - 2.0,
                    unit(1, index, Salt::Speed) * 8.0 - 2.0,
                    unit(1, index, Salt::Turn) * 4.0 - 2.0,
                );
                let top_speed = 12.0 + 9.81 * 3.0;
                let mut before = DVec3::Y;
                for step in 1..=1500 {
                    let age = f64::from(step) * 0.002;
                    let now = emitter.fly(DVec3::Y, launch, age);
                    assert!(now.y >= 0.0, "{now} is below the floor at {age}, drag {drag}, launch {index}");
                    let moved = now.distance(before);
                    assert!(moved <= top_speed * 0.002 + 1e-9, "moved {moved} at {age}, drag {drag}, launch {index}");
                    before = now;
                }
            }
        }
    }

    #[test]
    fn the_flight_matches_small_steps() {
        let emitter = Emitter { drag: 0.7, ..sparks(0.0) };
        let start = DVec3::Y;
        let launch = DVec3::new(1.5, 5.0, -0.5);
        let (mut place, mut velocity) = (start, launch);
        let step = 1e-5;
        let mut worst = 0.0f64;
        for count in 1..=290_000 {
            velocity += (emitter.gravity - velocity * 0.7) * step;
            place += velocity * step;
            if place.y < 0.0 && velocity.y < 0.0 {
                place.y = 0.0;
                velocity = DVec3::new(velocity.x * 0.7, -velocity.y * 0.5, velocity.z * 0.7);
            }
            if count % 10_000 == 0 {
                let exact = emitter.fly(start, launch, f64::from(count) * step);
                worst = worst.max((exact - place).abs().max_element());
            }
        }
        assert!(worst < 0.01, "{worst}");
    }

    #[test]
    fn a_particle_that_starts_under_the_floor_is_lifted_onto_it() {
        let emitter = sparks(0.0);
        for age in [0.0, 0.01, 0.5, 2.9] {
            let place = emitter.fly(DVec3::new(0.0, -2.0, 0.0), DVec3::new(1.0, -3.0, 0.0), age);
            assert!(place.y >= 0.0, "{place} at {age}");
        }
    }

    #[test]
    fn a_frame_does_not_depend_on_the_frames_before_it() {
        let at = |frame: u32| {
            Emitter {
                turbulence: Some(Turbulence { scale: 0.5, strength: 0.4 }),
                streak: true,
                ..sparks(f64::from(frame) / 30.0)
            }
            .emit()
        };
        let alone = std::thread::spawn(move || at(90)).join().expect("a frame");
        for frame in 0..90 {
            at(frame);
        }
        assert!(!alone.positions.is_empty());
        assert_eq!(at(90), alone);
    }

    #[test]
    fn births_run_from_zero_to_now_and_none_outlives_its_life() {
        let born = |emitter: &Emitter| emitter.living().map(|(index, _)| index).collect::<Vec<_>>();
        let emitter = steady(1.0);
        assert_eq!(born(&emitter), (0..=60).collect::<Vec<_>>());
        let later = steady(5.0);
        assert!(later.living().all(|(_, age)| (0.0..later.life).contains(&age)));
        assert_eq!(born(&later), (181..=300).collect::<Vec<_>>());
        assert_eq!(born(&steady(-0.1)), Vec::<u32>::new());
    }

    #[test]
    fn duration_stops_births_and_the_living_finish() {
        let emitter = |time: f64| Emitter { duration: Some(0.5), burst: 3, ..steady(time) };
        assert_eq!(emitter(1.0).living().count(), 3 + 30);
        assert_eq!(emitter(2.25).living().count(), 14);
        assert_eq!(emitter(2.5).living().count(), 0);
    }

    #[test]
    fn directions_fill_the_cone_evenly() {
        let emitter = Emitter { spread_degrees: 360.0, speed: [1.0, 1.0], ..Emitter::default() };
        let cone = emitter.cone();
        let mean = (0..5000).map(|index| emitter.launch(&cone, index)).sum::<DVec3>() / 5000.0;
        assert!(mean.length() < 0.05, "{mean}");
        let narrow = Emitter { spread_degrees: 40.0, direction: DVec3::new(1.0, 2.0, 0.0), ..emitter };
        let cone = narrow.cone();
        let edge = 20f64.to_radians().cos() - 1e-9;
        assert!((0..5000).all(|index| narrow.launch(&cone, index).dot(cone.axis) >= edge));
    }

    #[test]
    fn toward_ends_at_its_point() {
        let position = DVec3::new(3.0, 1.0, -2.0);
        let emitter = Emitter { toward: Some(Toward { position, strength: 1.0 }), ..steady(0.0) };
        let place = |age: f64| emitter.place(DVec3::ZERO, DVec3::Y, age, [0; 3]);
        assert!(place(0.0).distance(DVec3::ZERO) < 1e-9);
        assert!(place(emitter.life).distance(position) < 1e-9);
    }

    #[test]
    fn a_moving_origin_leaves_a_trail() {
        let points = vec![DVec3::ZERO, DVec3::X, DVec3::new(3.0, 0.0, 0.0)];
        let origin = Origin { from: 1.0, step: 0.5, points };
        for (time, x) in [(0.0, 0.0), (1.0, 0.0), (1.25, 0.5), (1.75, 2.0), (9.0, 3.0)] {
            assert_eq!(origin.at(time), DVec3::new(x, 0.0, 0.0), "at {time}");
        }
    }

    #[test]
    fn colors_are_picked_per_particle_and_tinted_over_the_life() {
        let (red, green) = (Vec4::new(1.0, 0.0, 0.0, 1.0), Vec4::new(0.0, 1.0, 0.0, 1.0));
        let emitter = Emitter { colors: vec![red, green], ..steady(2.0) };
        let colors = emitter.emit().colors;
        assert!(colors.contains(&red) && colors.contains(&green));
        assert!(colors.iter().all(|color| *color == red || *color == green));
        let tints = [Vec4::ONE, Vec4::new(0.0, 0.5, 0.0, 1.0)];
        assert_eq!(color_along(&tints, 0.0), Vec4::ONE);
        assert_eq!(color_along(&tints, 0.5), Vec4::new(0.5, 0.75, 0.5, 1.0));
        assert_eq!(color_along(&tints, 1.0), tints[1]);
        assert_eq!(color_along(&[], 0.3), Vec4::ONE);
    }

    #[test]
    fn bad_settings_are_named() {
        assert_eq!(
            message(Emitter { rate: 4000.0, burst: 1000, ..Emitter::default() }),
            "Emitter3D: rate x life plus burst must be at most 5000 particles, got 9000"
        );
        let short = Emitter { rate: 4000.0, duration: Some(1.0), ..Emitter::default() };
        assert!(short.check().is_ok());
        assert_eq!(
            message(Emitter { gravity: DVec3::Y, ..sparks(0.0) }),
            "Emitter3D: floor needs gravity that points down"
        );
        for (emitter, name) in [
            (Emitter { rate: -1.0, ..Emitter::default() }, "rate"),
            (Emitter { life: 0.0, ..Emitter::default() }, "life"),
            (Emitter { time: f64::NAN, ..Emitter::default() }, "time"),
            (Emitter { spread_degrees: 361.0, ..Emitter::default() }, "spread"),
            (Emitter { speed: [1.0, -1.0], ..Emitter::default() }, "speed"),
            (Emitter { drag: -0.1, ..Emitter::default() }, "drag"),
            (Emitter { size: [-1.0, 0.0], ..Emitter::default() }, "size"),
            (Emitter { opacity: [2.0, 0.0], ..Emitter::default() }, "opacity"),
            (Emitter { direction: DVec3::ZERO, ..Emitter::default() }, "direction"),
            (
                Emitter { floor: Some(Floor { y: 0.0, bounce: 1.5, friction: 0.0 }), ..Emitter::default() },
                "floor bounce",
            ),
            (Emitter { colors: Vec::new(), ..Emitter::default() }, "colors"),
            (
                Emitter {
                    origin: Origin { from: 0.0, step: 1.0 / 30.0, points: vec![DVec3::ZERO; 602] },
                    ..Emitter::default()
                },
                "life",
            ),
        ] {
            let text = message(emitter);
            assert!(text.starts_with(&format!("Emitter3D: {name} ")), "{text}");
        }
        assert!(Emitter::default().check().is_ok());
    }
}
