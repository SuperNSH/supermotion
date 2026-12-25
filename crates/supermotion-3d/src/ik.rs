use glam::{Mat4, Quat, Vec3};

use crate::error::{Error, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct Reach {
    pub end: String,
    pub target: Vec3,
    pub pole: Option<Vec3>,
    pub weight: f32,
    pub chain: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LookAt {
    pub node: String,
    pub target: Vec3,
    pub weight: f32,
}

pub(crate) fn check_weight(what: &str, weight: f32) -> Result<()> {
    if (0.0..=1.0).contains(&weight) {
        Ok(())
    } else {
        Err(Error::new(format!("{what} weight must be within 0..1, not {weight}")))
    }
}

const MAX_CHAIN: u32 = 32;
const CCD_PASSES: usize = 64;

pub(crate) fn check_chain(&Reach { chain, pole, .. }: &Reach) -> Result<()> {
    if !(2..=MAX_CHAIN).contains(&chain) {
        return Err(Error::new(format!("a model reach chain must be from 2 to {MAX_CHAIN}, not {chain}")));
    }
    if chain > 2 && pole.is_some() {
        return Err(Error::new(format!("a model reach pole needs a chain of 2, not {chain}")));
    }
    Ok(())
}

pub(crate) fn about(pivot: Vec3, rotation: Quat) -> Mat4 {
    Mat4::from_translation(pivot) * Mat4::from_quat(rotation) * Mat4::from_translation(-pivot)
}

pub(crate) fn turn(from: Vec3, to: Vec3) -> Quat {
    match (from.try_normalize(), to.try_normalize()) {
        (Some(from), Some(to)) => Quat::from_rotation_arc(from, to),
        _ => Quat::IDENTITY,
    }
}

/// New places for the joint and the end of the chain `root`, `joint`, `end`.
pub(crate) fn two_bone([root, joint, end]: [Vec3; 3], goal: Vec3, pole: Option<Vec3>, weight: f32) -> [Vec3; 2] {
    let (upper, lower) = (root.distance(joint), joint.distance(end));
    let span = upper + lower;
    let dir = (goal - root).try_normalize().or_else(|| (end - root).try_normalize()).unwrap_or(Vec3::X);
    let distance = goal.distance(root).clamp((upper - lower).abs().max(span * 1e-6), span);
    let across = |v: Vec3| {
        let side = v - dir * v.dot(dir);
        (side.length() > span * 1e-5).then(|| side.normalize())
    };
    let held = across(turn(end - root, dir) * (joint - root));
    let wanted = pole.and_then(|pole| across(pole - root));
    let side = match (held, wanted) {
        (Some(held), Some(wanted)) => across(held.lerp(wanted, weight)).unwrap_or(wanted),
        (Some(side), None) | (None, Some(side)) => side,
        (None, None) => across(Vec3::Z).or_else(|| across(Vec3::X)).unwrap_or(Vec3::Y),
    };
    let cos = ((upper * upper + distance * distance - lower * lower) / (2.0 * upper * distance)).clamp(-1.0, 1.0);
    let bent = root + (dir * cos + side * (1.0 - cos * cos).sqrt()) * upper;
    [bent, root + dir * distance]
}

// why: glam's from_rotation_arc returns identity below an angle of about 7e-4 radians.
pub(crate) fn nudge(from: Vec3, to: Vec3) -> Quat {
    let (a, b) = (from.normalize_or_zero(), to.normalize_or_zero());
    let w = 1.0 + a.dot(b);
    if w > 1e-6 { Quat::from_vec4(a.cross(b).extend(w)).normalize() } else { turn(from, to) }
}

pub(crate) fn ccd(mut points: Vec<Vec3>, goal: Vec3) -> Vec<Vec3> {
    let (root, end) = (points[0], points.len() - 1);
    let lengths: Vec<f32> = points.windows(2).map(|bone| bone[0].distance(bone[1])).collect();
    if goal.distance(root) >= lengths.iter().sum::<f32>()
        && let Some(straight) = (goal - root).try_normalize()
    {
        for (at, length) in lengths.into_iter().enumerate() {
            points[at + 1] = points[at] + straight * length;
        }
        return points;
    }
    for _ in 0..CCD_PASSES {
        for pivot in (0..end).rev() {
            let at = points[pivot];
            let swing = nudge(points[end] - at, goal - at);
            for point in &mut points[pivot + 1..] {
                *point = at + swing * (*point - at);
            }
        }
    }
    points
}
