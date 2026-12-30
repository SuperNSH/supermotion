use glam::DVec2;
use serde_json::{Map, Value};

use super::{FLEE_PACE, MARGIN, Mode, Person, refused};
use crate::{
    Error,
    bake::orca::{Disc, unit_or},
};

const MAX_PEOPLE: u64 = 1_000;
const MAX_EVENTS: usize = 64;
const MAX_AVOID: usize = 64;
const MAX_POINTS: usize = 1_000;
const START_TRIES: u64 = 2_000;
const GOAL_TRIES: u64 = 16;
const START_ROOM: f64 = 1.1;
const FAR: f64 = 100_000.0;
const FIELDS: [&str; 9] = ["kind", "people", "area", "speed", "seed", "radius", "goals", "avoid", "events"];
const EVENT_FIELDS: [&str; 8] = ["frame", "at", "react", "speed", "radius", "delay", "seconds", "then"];

pub(super) struct Plan {
    pub(super) people: usize,
    pub(super) low: DVec2,
    pub(super) high: DVec2,
    pub(super) speed: [f64; 2],
    pub(super) radius: f64,
    seed: u64,
    goals: Goals,
    pub(super) avoid: Vec<Obstacle>,
    pub(super) events: Vec<Shock>,
    pub(super) reactions: Vec<String>,
}

enum Goals {
    Wander,
    Points(Vec<DVec2>),
    Paths(Vec<Vec<DVec2>>),
}

pub(super) struct Obstacle {
    keys: Vec<(f64, DVec2)>,
    pub(super) radius: f64,
}

pub(super) struct Shock {
    pub(super) frame: f64,
    pub(super) at: DVec2,
    pub(super) kind: u32,
    pub(super) speed: f64,
    pub(super) radius: f64,
    pub(super) delay: f64,
    pub(super) seconds: f64,
    pub(super) away: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Draw {
    Start = 1,
    Pace,
    Goal,
    Pick,
    Rest,
    RestFor,
    Bias,
    Lane,
    Direction,
    Delay,
}

impl Obstacle {
    pub(super) fn at(&self, frame: f64) -> DVec2 {
        let next = self.keys.partition_point(|(key, _)| *key <= frame);
        let (from, start) = self.keys[next.saturating_sub(1)];
        let (to, end) = self.keys.get(next).copied().unwrap_or((from, start));
        let t = if to > from { ((frame - from) / (to - from)).clamp(0.0, 1.0) } else { 0.0 };
        start + (end - start) * t
    }
}

impl Plan {
    pub(super) fn read(spec: &Value) -> Result<Self, Error> {
        let fields = known("the spec", spec, &FIELDS)?;
        let people = whole("people", needed(fields, "", "people")?, 1, MAX_PEOPLE)? as usize;
        let area = needed(fields, "", "area")?;
        let corners = area
            .as_array()
            .filter(|corners| corners.len() == 2)
            .ok_or_else(|| refused(format!("area must be two corners, [[x, z], [x, z]], got {area}")))?;
        let (a, b) = (point("area[0]", &corners[0])?, point("area[1]", &corners[1])?);
        let (low, high) = (a.min(b), a.max(b));
        if low.x == high.x || low.y == high.y {
            return Err(refused(format!("area must have a width and a depth, got {area}")));
        }
        let speed = match given(fields, "speed") {
            None => [1.0, 1.6],
            Some(value @ Value::Array(ends)) => match ends.as_slice() {
                [slow, fast] => {
                    let ends = [number("speed[0]", slow, 0.01, 50.0)?, number("speed[1]", fast, 0.01, 50.0)?];
                    if ends[0] > ends[1] {
                        return Err(refused(format!("speed must go from slow to fast, got {value}")));
                    }
                    ends
                }
                _ => return Err(refused(format!("speed must be a number or [slow, fast], got {value}"))),
            },
            Some(value) => [number("speed", value, 0.01, 50.0)?; 2],
        };
        let radius = given(fields, "radius").map_or(Ok(0.35), |value| number("radius", value, 0.01, 10.0))?;
        let mut reactions: Vec<String> = Vec::new();
        let events = listed("events", given(fields, "events"), MAX_EVENTS)?
            .iter()
            .enumerate()
            .map(|(index, value)| Shock::read(&format!("events[{index}]"), value, &mut reactions))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            people,
            low,
            high,
            speed,
            radius,
            seed: given(fields, "seed").map_or(Ok(0), |value| whole("seed", value, 0, u64::from(u32::MAX)))?,
            goals: Goals::read(given(fields, "goals"))?,
            avoid: obstacles(given(fields, "avoid"), radius)?,
            events,
            reactions,
        })
    }

    pub(super) fn chance(&self, person: usize, draw: Draw, turn: u64) -> f64 {
        let mixed = [person as u64, draw as u64, turn].into_iter().fold(mix(self.seed), |hash, part| mix(hash ^ part));
        (mixed >> 11) as f64 / (1u64 << 53) as f64
    }

    fn pair(&self, person: usize, draw: Draw, turn: u64) -> DVec2 {
        DVec2::new(self.chance(person, draw, turn * 2), self.chance(person, draw, turn * 2 + 1))
    }

    fn spot(&self, person: usize, draw: Draw, turn: u64) -> DVec2 {
        self.low + (self.high - self.low) * self.pair(person, draw, turn)
    }

    fn clear(&self, at: DVec2, room: f64) -> bool {
        self.avoid.iter().all(|obstacle| obstacle.at(0.0).distance(at) > obstacle.radius + room)
    }

    pub(super) fn pace(&self, person: &Person) -> f64 {
        if person.mode == Mode::Away { self.speed[1] * FLEE_PACE } else { person.pace }
    }

    pub(super) fn wanted(&self, me: usize, person: &Person) -> DVec2 {
        let tie_break = (self.pair(me, Draw::Bias, 0) - 0.5) * 0.02;
        if person.mode == Mode::React || person.rest > 0.0 {
            return tie_break;
        }
        let way = person.goal - person.disc.at;
        let distance = way.length();
        tie_break + unit_or(way, DVec2::ZERO) * self.pace(person).min(distance * 2.0)
    }

    pub(super) fn start(&self) -> Result<Vec<Person>, Error> {
        let mut people: Vec<Person> = Vec::with_capacity(self.people);
        for me in 0..self.people {
            let free = |at: DVec2| {
                self.clear(at, self.radius * START_ROOM)
                    && people.iter().all(|other| other.disc.at.distance(at) > 2.0 * self.radius * START_ROOM)
            };
            let (at, piece) =
                (0..START_TRIES).map(|turn| self.start_at(me, turn)).find(|(at, _)| free(*at)).ok_or_else(|| {
                    refused(format!(
                        "{} people of radius {} do not fit where they start, only {me} do: make the area or the paths larger",
                        self.people, self.radius
                    ))
                })?;
            let forward = self.chance(me, Draw::Direction, 0) < 0.5;
            let mut person = Person {
                disc: Disc { at, velocity: DVec2::ZERO, radius: self.radius * MARGIN },
                face: DVec2::Y,
                walked: 0.0,
                speed: 0.0,
                pace: self.speed[0] + (self.speed[1] - self.speed[0]) * self.chance(me, Draw::Pace, 0),
                goal: at,
                patience: 0.0,
                rest: 0.0,
                leg: 0,
                waypoint: if forward { piece + 1 } else { piece },
                forward,
                mode: Mode::Walk,
                due: None,
                last: None,
                acting: 0.0,
            };
            person.aim(self.goal(me, &person), person.pace);
            person.face = unit_or(person.goal - at, DVec2::Y);
            person.disc.velocity = person.face * person.pace;
            person.speed = person.pace;
            people.push(person);
        }
        Ok(people)
    }

    fn start_at(&self, me: usize, turn: u64) -> (DVec2, usize) {
        let Goals::Paths(paths) = &self.goals else { return (self.spot(me, Draw::Start, turn), 0) };
        let path = &paths[me % paths.len()];
        let draw = self.pair(me, Draw::Start, turn);
        let mut left = draw.x * length(path);
        let last = path.len() - 2;
        let piece = path
            .windows(2)
            .take(last)
            .position(|ends| {
                let piece = ends[0].distance(ends[1]);
                let within = left <= piece;
                if !within {
                    left -= piece;
                }
                within
            })
            .unwrap_or(last);
        let way = unit_or(path[piece + 1] - path[piece], DVec2::ZERO);
        (path[piece] + way * left + self.lane(me, path), piece)
    }

    fn lane(&self, me: usize, path: &[DVec2]) -> DVec2 {
        let Goals::Paths(paths) = &self.goals else { return DVec2::ZERO };
        let sharing = self.people.div_ceil(paths.len()) as f64;
        let wide = sharing * (2.0 * self.radius * START_ROOM).powi(2) * 3.0 / length(path).max(self.radius);
        (self.pair(me, Draw::Lane, 0) - 0.5) * wide.max(6.0 * self.radius)
    }

    fn goal(&self, me: usize, person: &Person) -> DVec2 {
        match &self.goals {
            Goals::Wander => {
                let first = person.leg * GOAL_TRIES;
                (first..first + GOAL_TRIES)
                    .map(|turn| self.spot(me, Draw::Goal, turn))
                    .find(|at| self.clear(*at, 2.0 * self.radius))
                    .unwrap_or_else(|| self.spot(me, Draw::Goal, first))
            }
            Goals::Points(points) => {
                let pick = (self.chance(me, Draw::Pick, person.leg) * points.len() as f64) as usize;
                let wide = (self.people as f64 / points.len() as f64).sqrt() * self.radius * 4.0;
                points[pick.min(points.len() - 1)] + (self.pair(me, Draw::Goal, person.leg) - 0.5) * wide
            }
            Goals::Paths(paths) => {
                let path = &paths[me % paths.len()];
                path[person.waypoint] + self.lane(me, path)
            }
        }
    }

    pub(super) fn next(&self, me: usize, person: &mut Person) {
        person.leg += 1;
        if let Goals::Paths(paths) = &self.goals {
            person.follow(&paths[me % paths.len()]);
        } else if self.chance(me, Draw::Rest, person.leg) < 0.3 {
            person.rest = 1.0 + 3.0 * self.chance(me, Draw::RestFor, person.leg);
        }
        person.aim(self.goal(me, person), person.pace);
    }
}

impl Person {
    fn follow(&mut self, path: &[DVec2]) {
        let last = path.len() - 1;
        let at_end = if self.forward { self.waypoint == last } else { self.waypoint == 0 };
        if at_end && last > 1 && path[0] == path[last] {
            self.waypoint = if self.forward { 0 } else { last };
        } else if at_end {
            self.forward = !self.forward;
        }
        self.waypoint = if self.forward { self.waypoint + 1 } else { self.waypoint - 1 };
    }
}

impl Goals {
    fn read(value: Option<&Value>) -> Result<Self, Error> {
        let list = match value {
            None => return Ok(Self::Wander),
            Some(Value::String(word)) if word == "wander" => return Ok(Self::Wander),
            Some(Value::Array(list)) if !list.is_empty() => list,
            Some(value) => {
                return Err(refused(format!(
                    "goals must be \"wander\", a list of points or a list of paths, got {value}"
                )));
            }
        };
        if !list[0][0].is_array() {
            return points("goals", list).map(Self::Points);
        }
        let mut paths = Vec::with_capacity(list.len());
        for (index, path) in list.iter().enumerate() {
            let at = format!("goals[{index}]");
            let path = points(&at, listed(&at, Some(path), MAX_POINTS)?)?;
            if path.len() < 2 || length(&path) == 0.0 {
                return Err(refused(format!("{at} needs at least 2 different points")));
            }
            paths.push(path);
        }
        Ok(Self::Paths(paths))
    }
}

impl Shock {
    fn read(at: &str, value: &Value, reactions: &mut Vec<String>) -> Result<Self, Error> {
        let fields = known(at, value, &EVENT_FIELDS)?;
        let within = |name: &str, fallback: f64, low: f64, high: f64| {
            given(fields, name).map_or(Ok(fallback), |value| number(&format!("{at}.{name}"), value, low, high))
        };
        let react = needed(fields, at, "react")?;
        let react = react
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| refused(format!("{at}.react must be the name of a clip, got {react}")))?;
        let kind = reactions.iter().position(|name| name == react).unwrap_or_else(|| {
            reactions.push(react.to_owned());
            reactions.len() - 1
        });
        let away = match given(fields, "then") {
            None => false,
            Some(Value::String(word)) if word == "back" => false,
            Some(Value::String(word)) if word == "away" => true,
            Some(value) => return Err(refused(format!("{at}.then must be \"back\" or \"away\", got {value}"))),
        };
        Ok(Self {
            frame: whole(&format!("{at}.frame"), needed(fields, at, "frame")?, 0, u64::from(u32::MAX))? as f64,
            at: point(&format!("{at}.at"), needed(fields, at, "at")?)?,
            kind: kind as u32,
            speed: within("speed", 20.0, 0.01, FAR)?,
            radius: within("radius", f64::INFINITY, 0.0, FAR)?,
            delay: within("delay", 0.25, 0.0, 60.0)?,
            seconds: within("seconds", 1.5, 0.0, 600.0)?,
            away,
        })
    }
}

fn obstacles(value: Option<&Value>, person: f64) -> Result<Vec<Obstacle>, Error> {
    let Some(value) = value else { return Ok(Vec::new()) };
    let named = value.as_object().filter(|named| named.len() <= MAX_AVOID);
    let named = named.ok_or_else(|| {
        refused(format!("avoid must be an object of up to {MAX_AVOID} circles and paths, got {value}"))
    })?;
    let mut names: Vec<&String> = named.keys().collect();
    names.sort();
    names.into_iter().map(|name| obstacle(&format!("avoid.{name}"), &named[name], person)).collect()
}

fn obstacle(at: &str, value: &Value, person: f64) -> Result<Obstacle, Error> {
    if value.is_array() {
        return Ok(Obstacle { keys: keys(at, value)?, radius: person });
    }
    let fields = known(at, value, &["circle", "path", "radius"])?;
    let radius = given(fields, "radius").map(|value| number(&format!("{at}.radius"), value, 0.0, FAR)).transpose()?;
    match (given(fields, "circle"), given(fields, "path")) {
        (Some(circle), None) => {
            let radius = radius.ok_or_else(|| refused(format!("{at}.radius is missing")))?;
            Ok(Obstacle { keys: vec![(0.0, point(&format!("{at}.circle"), circle)?)], radius })
        }
        (None, Some(path)) => {
            Ok(Obstacle { keys: keys(&format!("{at}.path"), path)?, radius: radius.unwrap_or(person) })
        }
        _ => Err(refused(format!("{at} needs a circle or a path"))),
    }
}

fn keys(at: &str, value: &Value) -> Result<Vec<(f64, DVec2)>, Error> {
    let list = listed(at, Some(value), MAX_POINTS)?;
    if list.is_empty() {
        return Err(refused(format!("{at} is empty")));
    }
    let mut keys: Vec<(f64, DVec2)> = Vec::with_capacity(list.len());
    for (index, value) in list.iter().enumerate() {
        let at = format!("{at}[{index}]");
        let fields = known(&at, value, &["frame", "position"])?;
        let frame = number(&format!("{at}.frame"), needed(fields, &at, "frame")?, 0.0, f64::from(u32::MAX))?;
        if keys.last().is_some_and(|(before, _)| frame <= *before) {
            return Err(refused(format!("{at}.frame must be above the one before, got {frame}")));
        }
        keys.push((frame, point(&format!("{at}.position"), needed(fields, &at, "position")?)?));
    }
    Ok(keys)
}

fn mix(value: u64) -> u64 {
    let value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

fn length(path: &[DVec2]) -> f64 {
    path.windows(2).map(|ends| ends[0].distance(ends[1])).sum()
}

fn known<'a>(at: &str, value: &'a Value, names: &[&str]) -> Result<&'a Map<String, Value>, Error> {
    let fields = value.as_object().ok_or_else(|| refused(format!("{at} must be an object, got {value}")))?;
    match fields.keys().find(|name| !names.contains(&name.as_str())) {
        Some(name) => Err(refused(format!("{at} has no field \"{name}\"; it takes {}", names.join(", ")))),
        None => Ok(fields),
    }
}

fn given<'a>(fields: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    fields.get(name).filter(|value| !value.is_null())
}

fn needed<'a>(fields: &'a Map<String, Value>, at: &str, name: &str) -> Result<&'a Value, Error> {
    let dot = if at.is_empty() { "" } else { "." };
    given(fields, name).ok_or_else(|| refused(format!("{at}{dot}{name} is missing")))
}

fn listed<'a>(at: &str, value: Option<&'a Value>, limit: usize) -> Result<&'a [Value], Error> {
    let Some(value) = value else { return Ok(&[]) };
    let list = value.as_array().ok_or_else(|| refused(format!("{at} must be a list, got {value}")))?;
    if list.len() > limit {
        return Err(refused(format!("{at} has {} entries; the limit is {limit}", list.len())));
    }
    Ok(list)
}

fn points(at: &str, list: &[Value]) -> Result<Vec<DVec2>, Error> {
    list.iter().enumerate().map(|(index, value)| point(&format!("{at}[{index}]"), value)).collect()
}

fn number(at: &str, value: &Value, low: f64, high: f64) -> Result<f64, Error> {
    value
        .as_f64()
        .filter(|number| (low..=high).contains(number))
        .ok_or_else(|| refused(format!("{at} must be a number from {low} to {high}, got {value}")))
}

fn whole(at: &str, value: &Value, low: u64, high: u64) -> Result<u64, Error> {
    value
        .as_f64()
        .filter(|number| number.fract() == 0.0 && (low as f64..=high as f64).contains(number))
        .map(|number| number as u64)
        .ok_or_else(|| refused(format!("{at} must be a whole number from {low} to {high}, got {value}")))
}

fn point(at: &str, value: &Value) -> Result<DVec2, Error> {
    let numbers: Option<Vec<f64>> =
        value.as_array().and_then(|list| list.iter().map(|value| value.as_f64().filter(|n| n.abs() <= FAR)).collect());
    match numbers.as_deref() {
        Some([x, z] | [x, _, z]) => Ok(DVec2::new(*x, *z)),
        _ => Err(refused(format!("{at} must be [x, z] or [x, y, z], got {value}"))),
    }
}
