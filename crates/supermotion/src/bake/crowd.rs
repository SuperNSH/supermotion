use glam::DVec2;
use supermotion_3d::bake::{BakeData, Event, MAX_BYTES, TrackData, Values};

use self::plan::{Draw, Plan};
use super::{
    Job, Kind,
    orca::{self, Disc, Timing, unit_or},
};
use crate::Error;

mod plan;
#[cfg(test)]
mod tests;

pub(super) const KIND: Kind = Kind { name: "crowd", version: 1, inputs: |_| Vec::new(), run };

const MARGIN: f64 = 1.05;
const HORIZON: f64 = 2.0;
const NEIGHBOURS: usize = 12;
const STEPS_PER_SECOND: f64 = 30.0;
const FLEE_PACE: f64 = 1.5;
const FLEE_DISTANCE: f64 = 12.0;
const FADE_SECONDS: f64 = 0.2;
const MOTION_CHANNELS: u32 = 5;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Walk,
    React,
    Away,
}

#[derive(Clone, Copy)]
struct Reaction {
    event: usize,
    frame: f64,
    distance: f64,
}

struct Person {
    disc: Disc,
    face: DVec2,
    walked: f64,
    speed: f64,
    pace: f64,
    goal: DVec2,
    patience: f64,
    rest: f64,
    leg: u64,
    waypoint: usize,
    forward: bool,
    mode: Mode,
    due: Option<Reaction>,
    last: Option<Reaction>,
    acting: f64,
}

impl Person {
    fn aim(&mut self, goal: DVec2, pace: f64) {
        self.goal = goal;
        self.patience = 2.0 * goal.distance(self.disc.at) / pace + 4.0;
    }

    fn rotation(&self) -> [f32; 4] {
        let half = |cosine: f64| ((1.0 + cosine) * 0.5).max(0.0).sqrt();
        [0.0, half(-self.face.y).copysign(self.face.x) as f32, 0.0, half(self.face.y) as f32]
    }
}

struct Grid {
    cell: f64,
    order: Vec<(i64, i64, usize)>,
}

impl Grid {
    fn new(people: &[Person], cell: f64) -> Self {
        let mut order: Vec<(i64, i64, usize)> = people
            .iter()
            .enumerate()
            .map(|(index, person)| {
                let (row, column) = Self::place(person.disc.at, cell);
                (row, column, index)
            })
            .collect();
        order.sort_unstable();
        Self { cell, order }
    }

    fn place(at: DVec2, cell: f64) -> (i64, i64) {
        ((at.y / cell).floor() as i64, (at.x / cell).floor() as i64)
    }

    fn near(&self, people: &[Person], me: usize) -> Vec<(f64, usize)> {
        let at = people[me].disc.at;
        let (row, column) = Self::place(at, self.cell);
        let mut found = Vec::new();
        for row in row - 1..=row + 1 {
            let first = self.order.partition_point(|entry| *entry < (row, column - 1, 0));
            for &(_, _, index) in self.order[first..].iter().take_while(|entry| (entry.0, entry.1) <= (row, column + 1))
            {
                let distance = at.distance(people[index].disc.at);
                if index != me && distance < self.cell {
                    found.push((distance, index));
                }
            }
        }
        found.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        found
    }
}

fn refused(why: String) -> Error {
    Error::invalid(format!("crowd: {why}"))
}

fn run(job: &Job) -> Result<BakeData, Error> {
    let plan = Plan::read(job.spec)?;
    let numbers = plan.people as u64 * u64::from(7 + MOTION_CHANNELS);
    if numbers * u64::from(job.frames) * 4 > MAX_BYTES as u64 {
        return Err(refused(format!(
            "{} people over {} frames is over the {} MiB limit: lower the count or the duration",
            plan.people,
            job.frames,
            MAX_BYTES >> 20
        )));
    }
    let mut people = plan.start()?;
    let steps = (STEPS_PER_SECOND / job.fps).ceil().max(1.0) as u32;
    let mut poses = Vec::new();
    let mut motion = Vec::new();
    let mut events = Vec::new();
    for frame in 0..job.frames {
        if (job.cancelled)() {
            return Err(Error::Cancelled);
        }
        react(&plan, &mut people, f64::from(frame), job.fps, &mut events);
        for person in &people {
            poses.extend([person.disc.at.x as f32, 0.0, person.disc.at.y as f32]);
            poses.extend(person.rotation());
            motion.extend([
                person.walked as f32,
                person.speed as f32,
                plan.pace(person) as f32,
                person.acting as f32,
                person.last.map_or(0.0, |reaction| reaction.frame as f32),
            ]);
        }
        for step in 0..steps {
            let part = 1.0 / f64::from(steps);
            advance(&plan, &mut people, f64::from(frame) + f64::from(step) * part, part, job.fps);
        }
        (job.progress)(frame + 1);
    }
    events.sort_by(|a: &Event, b: &Event| a.frame.cmp(&b.frame).then(a.sub.total_cmp(&b.sub)).then(a.a.cmp(&b.a)));
    let track = |name: &str, values| TrackData {
        name: name.to_owned(),
        items: plan.people as u32,
        values,
        names: Vec::new(),
        scale: None,
        start: None,
    };
    Ok(BakeData {
        kind: KIND.name.to_owned(),
        frames: job.frames,
        fps: job.fps,
        tracks: vec![
            track("people", Values::Pose(poses)),
            track("motion", Values::Scalar { channels: MOTION_CHANNELS, values: motion }),
        ],
        events,
        event_kinds: plan.reactions.clone(),
        event_names: (0..plan.people).map(|person| format!("people[{person}]")).collect(),
    })
}

fn react(plan: &Plan, people: &mut [Person], frame: f64, fps: f64, out: &mut Vec<Event>) {
    for (index, event) in plan.events.iter().enumerate().filter(|(_, event)| event.frame == frame) {
        for (who, person) in people.iter_mut().enumerate() {
            let distance = person.disc.at.distance(event.at);
            if distance <= event.radius {
                let seconds = distance / event.speed + event.delay * plan.chance(who, Draw::Delay, index as u64);
                person.due = Some(Reaction { event: index, frame: frame + seconds * fps, distance });
            }
        }
    }
    for (who, person) in people.iter_mut().enumerate() {
        if let Some(reaction) = person.due.take_if(|due| due.frame <= frame) {
            person.mode = Mode::React;
            person.last = Some(reaction);
            out.push(Event {
                frame: reaction.frame as u32,
                sub: reaction.frame.fract() as f32,
                kind: plan.events[reaction.event].kind,
                a: Some(who as u32),
                b: None,
                strength: reaction.distance as f32,
                position: [person.disc.at.x as f32, 0.0, person.disc.at.y as f32],
            });
            continue;
        }
        let Some(reaction) = person.last.filter(|_| person.mode == Mode::React) else { continue };
        let event = &plan.events[reaction.event];
        if frame < reaction.frame + event.seconds * fps {
            continue;
        }
        person.mode = Mode::Walk;
        if event.away {
            person.mode = Mode::Away;
            person.rest = 0.0;
            let outward = unit_or(person.disc.at - event.at, person.face) * FLEE_DISTANCE;
            let goal = (person.disc.at + outward).max(plan.low).min(plan.high);
            person.aim(goal, plan.pace(person));
        }
    }
}

fn advance(plan: &Plan, people: &mut [Person], now: f64, part: f64, fps: f64) {
    let step = part / fps;
    let timing = Timing { horizon: HORIZON, step };
    let moving: Vec<Disc> = plan
        .avoid
        .iter()
        .map(|obstacle| {
            let at = obstacle.at(now);
            Disc { at, velocity: (obstacle.at(now + part) - at) / step, radius: obstacle.radius }
        })
        .collect();
    let grid = Grid::new(people, 2.0 * plan.radius * MARGIN + HORIZON * 2.0 * plan.speed[1] * FLEE_PACE);
    let velocities: Vec<DVec2> = (0..people.len())
        .map(|me| {
            let person = &people[me];
            let mut lines: Vec<_> =
                moving.iter().map(|other| orca::line(&person.disc, other, timing, 1.0, DVec2::X)).collect();
            for (_, other) in grid.near(people, me).into_iter().take(NEIGHBOURS) {
                let apart = if me < other { DVec2::X } else { DVec2::NEG_X };
                lines.push(orca::line(&person.disc, &people[other].disc, timing, 0.5, apart));
            }
            orca::velocity(&lines, moving.len(), plan.pace(person), plan.wanted(me, person))
        })
        .collect();
    for (person, velocity) in people.iter_mut().zip(velocities) {
        person.disc.velocity = velocity;
        person.disc.at += velocity * step;
    }
    separate(people, 2.0 * plan.radius);
    for (me, person) in people.iter_mut().enumerate() {
        settle(plan, me, person, step);
    }
}

fn separate(people: &mut [Person], contact: f64) {
    for _ in 0..8 {
        let grid = Grid::new(people, contact);
        let mut moved = false;
        for me in 0..people.len() {
            for (_, other) in grid.near(people, me).into_iter().filter(|(_, other)| *other > me) {
                let gap = people[other].disc.at - people[me].disc.at;
                let distance = gap.length();
                if distance < contact {
                    let push = unit_or(gap, DVec2::X) * ((contact - distance) * 0.5);
                    people[me].disc.at -= push;
                    people[other].disc.at += push;
                    moved = true;
                }
            }
        }
        if !moved {
            return;
        }
    }
}

fn settle(plan: &Plan, me: usize, person: &mut Person, step: f64) {
    let speed = person.disc.velocity.length();
    person.walked += speed * step;
    person.speed += (speed - person.speed) * (step * 6.0).min(1.0);
    let reacting = person.last.filter(|_| person.mode == Mode::React);
    let fade = if reacting.is_some() { step } else { -step } / FADE_SECONDS;
    person.acting = (person.acting + fade).clamp(0.0, 1.0);
    let mut toward = match reacting {
        Some(reaction) => unit_or(plan.events[reaction.event].at - person.disc.at, person.face),
        None if speed > 0.2 => person.disc.velocity / speed,
        None => person.face,
    };
    if toward.dot(person.face) < -0.99 {
        toward = person.face.perp();
    }
    person.face = unit_or(person.face + (toward - person.face) * (step * 8.0).min(1.0), person.face);
    if reacting.is_some() {
        return;
    }
    if person.rest > 0.0 {
        person.rest -= step;
        return;
    }
    person.patience -= step;
    if person.goal.distance(person.disc.at) < plan.radius + 0.3 || person.patience <= 0.0 {
        person.mode = Mode::Walk;
        plan.next(me, person);
    }
}
