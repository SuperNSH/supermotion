use std::collections::VecDeque;

use rapier3d::dynamics::RigidBodyType;
use serde_json::{Map, Value};

use super::{Group, joints, number, refused};
use crate::Error;

const MIN_STRENGTH: f32 = 2.0;

pub(super) struct Hit {
    pub(super) by: String,
    pub(super) min_strength: f32,
}

pub(super) fn hit(at: &str, value: Option<&Value>) -> Result<Option<Hit>, Error> {
    let Some(fields) = value.and_then(Value::as_object) else { return Ok(None) };
    if let Some(field) = fields.keys().find(|field| *field != "hit" && *field != "minStrength") {
        return Err(refused(format!("{at}.release.{field} is not a field; it takes hit, minStrength")));
    }
    let by = fields
        .get("hit")
        .and_then(Value::as_str)
        .ok_or_else(|| refused(format!("{at}.release.hit must be the name of a body group")))?;
    let min_strength = match fields.get("minStrength") {
        None => MIN_STRENGTH,
        Some(value) => number(value)
            .filter(|strength| *strength >= 0.0)
            .ok_or_else(|| refused(format!("{at}.release.minStrength must be 0 or more, got {value}")))?,
    };
    Ok(Some(Hit { by: by.to_owned(), min_strength }))
}

pub(super) fn neighbors(at: &str, fields: &Map<String, Value>) -> Result<Vec<String>, Error> {
    let Some(value) = fields.get("neighbors") else { return Ok(Vec::new()) };
    let names = value
        .as_array()
        .and_then(|names| names.iter().map(|name| name.as_str().map(str::to_owned)).collect::<Option<Vec<String>>>());
    names.ok_or_else(|| refused(format!("{at}.neighbors must be a list of body names")))
}

pub(super) fn check(groups: &[Group]) -> Result<(), Error> {
    for group in groups {
        let at = format!("bodies.{}", group.name);
        if let Some(Hit { by, .. }) = &group.hit
            && !groups
                .iter()
                .any(|other| other.name == *by && other.name != group.name && other.kind == RigidBodyType::Dynamic)
        {
            return Err(refused(format!(
                "{at}.release.hit names \"{by}\", which is not another group of dynamic bodies"
            )));
        }
        if group.supports && !group.bodies.iter().any(|body| group.holds(body)) {
            return Err(refused(format!("{at}.supports is only for bodies held by a release")));
        }
        if !group.neighbors.is_empty() && group.bodies.len() > 1 {
            return Err(refused(format!("{at}.neighbors is only for a group of one body")));
        }
    }
    Ok(())
}

pub(super) fn links(groups: &[Group]) -> Result<Vec<Vec<usize>>, Error> {
    let mut links = vec![Vec::new(); groups.iter().map(|group| group.bodies.len()).sum()];
    let mut first = 0;
    for group in groups {
        for name in &group.neighbors {
            let (other, _) = joints::named(&format!("bodies.{}.neighbors", group.name), name, groups)?;
            links[first].push(other);
            links[other].push(first);
        }
        first += group.bodies.len();
    }
    Ok(links)
}

pub(super) fn standing(links: &[Vec<usize>], fixed: &[bool], held: &[bool]) -> Vec<bool> {
    let mut reached = fixed.to_vec();
    let mut next: VecDeque<usize> = (0..fixed.len()).filter(|&index| fixed[index]).collect();
    while let Some(index) = next.pop_front() {
        for &other in &links[index] {
            if held[other] && !reached[other] {
                reached[other] = true;
                next.push_back(other);
            }
        }
    }
    reached
}
