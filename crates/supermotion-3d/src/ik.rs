use std::f32::consts::{PI, TAU};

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
const SEARCH_STEPS: usize = 32;
const MAX_CURL: f32 = 0.999;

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

fn aim(axis: Vec3, side: Vec3, yaw: f32, pitch: f32) -> Quat {
    Quat::from_axis_angle(axis, yaw) * Quat::from_axis_angle(side, -pitch)
}

pub(crate) fn bend(points: &[Vec3], goal: Vec3) -> Vec<Quat> {
    let bones: Vec<Vec3> = points.windows(2).map(|bone| bone[1] - bone[0]).collect();
    let lengths: Vec<f32> = bones.iter().map(|bone| bone.length()).collect();
    let count = bones.len();
    let (root, end) = (points[0], points[count]);
    let ahead = (end - root).try_normalize().unwrap_or_else(|| bones[0].normalize_or(Vec3::X));
    let across = |v: Vec3| (v - ahead * v.dot(ahead)).try_normalize();
    let folds: Vec3 = bones.windows(2).map(|pair| pair[0].normalize_or_zero().cross(pair[1].normalize_or_zero())).sum();
    let held = (folds.length() > 1e-3).then(|| across(folds)).flatten();
    let axis = held.or_else(|| across(Vec3::Z)).or_else(|| across(Vec3::Y)).unwrap_or(Vec3::X);
    let side = axis.cross(ahead);
    let angles = |v: Vec3| {
        let v = v.normalize_or(ahead);
        (v.dot(side).atan2(v.dot(ahead)), v.dot(axis).clamp(-1.0, 1.0).asin())
    };
    let mut posed: Vec<(f32, f32)> = bones.iter().map(|&bone| angles(bone)).collect();
    for at in 1..count {
        let before = posed[at - 1].0;
        posed[at].0 = before + (posed[at].0 - before + PI).rem_euclid(TAU) - PI;
    }
    let turns = (posed.iter().map(|held| held.0).sum::<f32>() / count as f32 / TAU).round();
    posed.iter_mut().for_each(|held| held.0 -= turns * TAU);
    let shaped_angles = |curl: f32, at: usize| {
        let (yaw, pitch) = posed[at];
        let arc = (at as f32 - (count - 1) as f32 * 0.5) * TAU / count as f32;
        let yaw = if curl < 0.0 { yaw * (1.0 + curl) } else { yaw + (arc - yaw) * curl };
        (yaw, pitch * (1.0 - curl.abs()))
    };
    let chord_components = |curl: f32| {
        let (mut sa, mut ss, mut sz) = (0.0f32, 0.0f32, 0.0f32);
        for (at, &len) in lengths.iter().enumerate().take(count) {
            let (yaw, pitch) = shaped_angles(curl, at);
            let (sin_p, cos_p) = pitch.sin_cos();
            let (sin_y, cos_y) = yaw.sin_cos();
            sa += (cos_p * cos_y) * len;
            ss += (cos_p * sin_y) * len;
            sz += sin_p * len;
        }
        (sa, ss, sz)
    };
    let chord_len_sq = |curl: f32| {
        let (sa, ss, sz) = chord_components(curl);
        sa * sa + ss * ss + sz * sz
    };
    let distance = goal.distance(root);
    let distance_sq = distance * distance;
    let (mut low, mut high) = if distance_sq < chord_len_sq(0.0) { (0.0, MAX_CURL) } else { (-1.0, 0.0) };
    for _ in 0..SEARCH_STEPS {
        let middle = (low + high) * 0.5;
        if chord_len_sq(middle) > distance_sq {
            low = middle;
        } else {
            high = middle;
        }
    }
    let curl = (low + high) * 0.5;
    let (sa, ss, sz) = chord_components(curl);
    let final_chord = ahead * sa + side * ss + axis * sz;
    let toward = |v: Vec3| {
        let (yaw, pitch) = angles(v);
        aim(axis, side, yaw, pitch)
    };
    let swing = toward(goal - root) * toward(final_chord).inverse();
    let rest = |at: usize| aim(axis, side, posed[at].0, posed[at].1);
    (0..count)
        .map(|at| {
            let (yaw, pitch) = shaped_angles(curl, at);
            (swing * aim(axis, side, yaw, pitch) * rest(at).inverse()).normalize()
        })
        .collect()
}
