use glam::{Mat4, Vec3};
use supermotion_3d::ModelAsset;

use super::puppet::{children, find, short};

const NOISE: [&str; 9] = ["mixamorig", "bip", "def", "j", "c", "jnt", "bone", "bind", "skel"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Limb {
    Hips,
    Spine,
    Head,
    UpperArm,
    LowerArm,
    Hand,
    UpperLeg,
    LowerLeg,
    Foot,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Left,
    Right,
    Middle,
}

pub(super) struct Bone {
    pub(super) node: usize,
    pub(super) limb: Limb,
    pub(super) parent: Option<usize>,
    pub(super) from: Vec3,
    pub(super) to: Vec3,
    pub(super) radius: f32,
}

pub(super) struct Fitted {
    pub(super) bones: Vec<Bone>,
    pub(super) front: Vec3,
}

fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut before = ' ';
    for letter in short(name).chars() {
        if !letter.is_alphabetic() || before.is_lowercase() && letter.is_uppercase() {
            words.push(String::new());
        }
        if letter.is_alphabetic()
            && let Some(word) = words.last_mut()
        {
            word.extend(letter.to_lowercase());
        }
        before = letter;
    }
    words
}

fn named(name: &str) -> (Limb, Side) {
    let mut side = Side::Middle;
    let mut stem = String::new();
    for word in words(name) {
        match word.as_str() {
            "left" | "l" => side = Side::Left,
            "right" | "r" => side = Side::Right,
            word if NOISE.contains(&word) => {}
            word => stem.push_str(word),
        }
    }
    let limb = match (stem.as_str(), side) {
        ("hips" | "hip" | "pelvis", Side::Middle) => Limb::Hips,
        ("spine" | "chest" | "upperchest" | "torso" | "abdomen", Side::Middle) => Limb::Spine,
        ("head", Side::Middle) => Limb::Head,
        (_, Side::Middle) => Limb::Other,
        ("arm" | "upperarm" | "uparm", _) => Limb::UpperArm,
        ("forearm" | "lowerarm" | "lowarm", _) => Limb::LowerArm,
        ("hand" | "wrist", _) => Limb::Hand,
        ("upleg" | "upperleg" | "thigh", _) => Limb::UpperLeg,
        ("leg" | "lowerleg" | "lowleg" | "calf" | "shin", _) => Limb::LowerLeg,
        ("foot" | "ankle", _) => Limb::Foot,
        _ => Limb::Other,
    };
    (limb, side)
}

fn kind(asset: &ModelAsset, node: usize) -> (Limb, Side) {
    asset.node_name(node).map_or((Limb::Other, Side::Middle), named)
}

fn above(asset: &ModelAsset, node: usize) -> impl Iterator<Item = usize> {
    std::iter::successors(asset.node_parent(node), |&up| asset.node_parent(up))
}

fn humanoid(asset: &ModelAsset) -> Vec<usize> {
    let listed = |node: &usize| !asset.has_skin() || asset.is_joint(*node);
    let nodes: Vec<usize> = asset.node_order().iter().copied().filter(listed).collect();
    let head = nodes.iter().copied().find(|&node| kind(asset, node).0 == Limb::Head);
    let under_head: Vec<usize> = head.into_iter().flat_map(|head| above(asset, head)).collect();
    let mut seen = Vec::new();
    nodes
        .into_iter()
        .filter(|&node| match kind(asset, node) {
            (Limb::Other, _) => false,
            (Limb::Spine, _) => head.is_none() || under_head.contains(&node),
            found if seen.contains(&found) => false,
            found => {
                seen.push(found);
                true
            }
        })
        .collect()
}

fn follows(limb: Limb, next: Limb) -> bool {
    matches!(
        (limb, next),
        (Limb::Hips, Limb::Spine)
            | (Limb::Spine, Limb::Spine | Limb::Head)
            | (Limb::UpperArm, Limb::LowerArm)
            | (Limb::LowerArm, Limb::Hand)
            | (Limb::UpperLeg, Limb::LowerLeg)
            | (Limb::LowerLeg, Limb::Foot)
            | (Limb::Other, _)
    )
}

fn thickness(limb: Limb, length: f32, torso: Option<f32>) -> f32 {
    let of_torso = |share: f32| torso.map_or(length * 0.4, |torso| torso * share);
    match limb {
        Limb::Hips => of_torso(0.22),
        Limb::Spine => of_torso(0.2),
        Limb::Head => of_torso(0.16),
        Limb::UpperArm => length * 0.18,
        Limb::LowerArm => length * 0.15,
        Limb::Hand => length * 0.3,
        Limb::UpperLeg => length * 0.19,
        Limb::LowerLeg => length * 0.14,
        Limb::Foot => length * 0.25,
        Limb::Other => length * 0.2,
    }
}

const REACH_PAST: f32 = 0.25;

fn around(points: &[Vec3], from: Vec3, to: Vec3) -> Option<(Vec3, Vec3, f32)> {
    let axis = (to - from).normalize();
    let (side, front) = axis.any_orthonormal_pair();
    let turned = points.iter().map(|point| Vec3::new(point.dot(side), point.dot(axis), point.dot(front)));
    let (low, high) = turned.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| (low.min(at), high.max(at)));
    let (half, middle) = ((high - low) / 2.0, (high + low) / 2.0);
    let radius = half.x.min(half.z);
    if !(radius.is_finite() && radius > 1e-6) {
        return None;
    }
    let past = (from.dot(axis) - low.y).max(high.y - to.dot(axis));
    if past <= from.distance(to) * REACH_PAST {
        return None;
    }
    let centre = side * middle.x + axis * middle.y + front * middle.z;
    let reach = axis * (half.y - radius).max(radius * 1e-2);
    Some((centre - reach, centre + reach, radius))
}

pub(super) fn fit(asset: &ModelAsset, world: &[Mat4], names: Option<&[String]>) -> Result<Fitted, String> {
    let nodes = match names {
        None => humanoid(asset),
        Some(names) => {
            let wanted = names.iter().map(|name| find(asset, name)).collect::<Result<Vec<_>, _>>()?;
            asset.node_order().iter().copied().filter(|node| wanted.contains(node)).collect()
        }
    };
    if nodes.is_empty() {
        return Err("no bones are named like Hips, LeftArm or thigh_l; list the bones to use in bones".to_owned());
    }
    let at = |node: usize| world[node].w_axis.truncate();
    let kinds: Vec<(Limb, Side)> = nodes.iter().map(|&node| kind(asset, node)).collect();
    let parents: Vec<Option<usize>> = nodes
        .iter()
        .map(|&node| above(asset, node).find_map(|up| nodes.iter().position(|&other| other == up)))
        .collect();
    let joint = |wanted: (Limb, Side)| kinds.iter().position(|kind| *kind == wanted).map(|index| at(nodes[index]));
    let trunk = [Limb::Hips, Limb::Spine].into_iter().find_map(|limb| joint((limb, Side::Middle)));
    let spine = trunk.zip(joint((Limb::Head, Side::Middle))).map(|(low, high)| high - low);
    let spine = spine.filter(|spine| spine.length() > 0.0);
    let up = spine.map_or(Vec3::Y, Vec3::normalize);
    let torso = spine.map(Vec3::length);
    let across = [Limb::UpperLeg, Limb::UpperArm]
        .into_iter()
        .find_map(|limb| joint((limb, Side::Left)).zip(joint((limb, Side::Right))))
        .map_or(Vec3::X, |(left, right)| left - right);
    let end = |index: usize| {
        let (node, limb) = (nodes[index], kinds[index].0);
        let from = at(node);
        let next = (0..nodes.len()).find(|&next| parents[next] == Some(index) && follows(limb, kinds[next].0));
        if let Some(next) = next {
            return at(nodes[next]);
        }
        if let (Limb::Head, Some(torso)) = (limb, torso) {
            return from + up * (torso * 0.4);
        }
        let (count, sum) =
            children(asset, node).fold((0.0_f32, Vec3::ZERO), |(count, sum), next| (count + 1.0, sum + at(next)));
        let reach = if limb == Limb::Hand { 1.6 } else { 1.0 };
        let middle = if count > 0.0 { sum / count } else { from };
        if (middle - from).length() > 1e-6 {
            return from + (middle - from) * reach;
        }
        asset.node_parent(node).map_or(from, |parent| from + (from - at(parent)) * 0.5)
    };
    let mut bones = Vec::with_capacity(nodes.len());
    for (index, &node) in nodes.iter().enumerate() {
        let (from, to, limb) = (at(node), end(index), kinds[index].0);
        let length = (to - from).length();
        if !length.is_finite() || length <= 1e-6 {
            let name = asset.node_name(node).unwrap_or_default();
            return Err(format!("the bone \"{name}\" has no length"));
        }
        let points = asset.rigid_points(node, &nodes, world);
        let (from, to, radius) = around(&points, from, to).unwrap_or((from, to, thickness(limb, length, torso)));
        bones.push(Bone { node, limb, parent: parents[index], from, to, radius });
    }
    Ok(Fitted { bones, front: across.cross(up).normalize_or(Vec3::Z) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bones_are_known_by_the_names_common_tools_give_them() {
        for (name, limb, side) in [
            ("mixamorig:Hips", Limb::Hips, Side::Middle),
            ("mixamorigSpine2", Limb::Spine, Side::Middle),
            ("mixamorig:LeftArm", Limb::UpperArm, Side::Left),
            ("mixamorig:RightForeArm", Limb::LowerArm, Side::Right),
            ("mixamorig:LeftUpLeg", Limb::UpperLeg, Side::Left),
            ("mixamorig:LeftLeg", Limb::LowerLeg, Side::Left),
            ("spine_03", Limb::Spine, Side::Middle),
            ("thigh_l", Limb::UpperLeg, Side::Left),
            ("calf_r", Limb::LowerLeg, Side::Right),
            ("J_Bip_L_UpperArm", Limb::UpperArm, Side::Left),
            ("J_Bip_C_UpperChest", Limb::Spine, Side::Middle),
            ("DEF-forearm.R", Limb::LowerArm, Side::Right),
            ("upperarm_twist_01_l", Limb::Other, Side::Left),
            ("mixamorig:LeftHandIndex1", Limb::Other, Side::Left),
            ("HeadTop_End", Limb::Other, Side::Middle),
        ] {
            assert_eq!(named(name), (limb, side), "{name}");
        }
    }
}
