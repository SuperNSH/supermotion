use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use glam::{Mat3, Mat4, Quat, Vec3, Vec4};

use crate::error::{Error, Result};
use crate::geometry::{SubdivisionPlan, Topology, topology};
use crate::ik::{LookAt, Reach, about, bend, check_chain, check_weight, turn, two_bone};
use crate::json::{ModelPart, PartNames};
use crate::scene::{Camera, Light, Material, Mesh};

pub struct ModelAsset {
    pub(crate) nodes: Vec<AssetNode>,
    pub(crate) order: Vec<usize>,
    pub(crate) parts: Vec<AssetPart>,
    pub(crate) skins: Vec<Skeleton>,
    pub(crate) clips: Vec<AnimationClip>,
    pub(crate) variants: Vec<String>,
    pub(crate) lights: Vec<AssetLight>,
    pub(crate) cameras: Vec<AssetCamera>,
    pub(crate) warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selector<'a> {
    Name(&'a str),
    Index(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipLayer<'a> {
    pub clip: Selector<'a>,
    pub seconds: f32,
    pub looping: bool,
    pub weight: f32,
    pub additive: bool,
}

impl<'a> ClipLayer<'a> {
    pub fn new(clip: Selector<'a>, seconds: f32, looping: bool) -> Self {
        Self { clip, seconds, looping, weight: 1.0, additive: false }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Posing<'a> {
    pub layers: &'a [ClipLayer<'a>],
    pub nodes: &'a [(String, Mat4)],
    pub morphs: &'a [(String, f32)],
    pub variant: Option<Selector<'a>>,
    pub reach: &'a [Reach],
    pub look_at: &'a [LookAt],
    pub floor: Option<f32>,
    pub placement: Mat4,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RigNode {
    pub name: String,
    pub parent: Option<String>,
    pub position: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipInfo {
    pub name: Option<String>,
    pub seconds: f32,
}

#[derive(Clone, Debug)]
pub struct ModelInfo {
    pub clips: Vec<ClipInfo>,
    pub variants: Vec<String>,
    pub cameras: Vec<(Option<String>, Camera)>,
    pub lights: Vec<Option<String>>,
    pub materials: Vec<String>,
    pub nodes: Vec<String>,
    pub morphs: Vec<String>,
    pub rig: Vec<RigNode>,
    pub parts: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub bounds: [Vec3; 2],
}

pub(crate) struct AssetLight {
    pub(crate) name: Option<String>,
    pub(crate) node: usize,
    pub(crate) light: Light,
}

pub(crate) struct AssetCamera {
    pub(crate) name: Option<String>,
    pub(crate) node: usize,
    pub(crate) lens: Camera,
}

pub(crate) struct AnimationClip {
    pub(crate) name: Option<String>,
    pub(crate) motion: Result<Motion>,
}

pub(crate) struct Motion {
    pub(crate) duration: f32,
    pub(crate) channels: Vec<Channel>,
}

pub(crate) struct AssetNode {
    pub(crate) name: Option<Arc<str>>,
    pub(crate) mesh: Option<Arc<str>>,
    pub(crate) parent: Option<usize>,
    pub(crate) rest: Pose,
    pub(crate) matrix: Mat4,
    pub(crate) decomposed: bool,
}

pub(crate) struct Pose {
    pub(crate) trs: Trs,
    pub(crate) weights: Vec<f32>,
}

#[derive(Clone, Copy)]
pub(crate) struct Trs {
    pub(crate) translation: Vec3,
    pub(crate) rotation: Quat,
    pub(crate) scale: Vec3,
}

impl Trs {
    pub(crate) fn matrix(self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

pub struct Bind {
    mesh: Arc<Mesh>,
    skin: Option<Arc<SkinWeights>>,
    morph: Option<Arc<MorphTargets>>,
    topology: OnceLock<Topology>,
    plans: [OnceLock<SubdivisionPlan>; 5],
}

impl Bind {
    pub(crate) fn topology(&self) -> &Topology {
        self.topology.get_or_init(|| {
            let count = self.mesh.positions.len();
            topology(&self.mesh, |a, b| {
                let skinned = self
                    .skin
                    .as_ref()
                    .is_none_or(|skin| skin.joints[a] == skin.joints[b] && skin.weights[a] == skin.weights[b]);
                skinned
                    && self
                        .morph
                        .as_ref()
                        .is_none_or(|morph| morph.positions.chunks_exact(count).all(|target| target[a] == target[b]))
            })
        })
    }

    pub(crate) fn subdivision_plan(&self, levels: u32) -> Option<&SubdivisionPlan> {
        let slot = self.plans.get(levels as usize)?;
        Some(slot.get_or_init(|| SubdivisionPlan::build(self.topology(), levels)))
    }
}

pub(crate) struct AssetPart {
    pub(crate) look: Look,
    pub(crate) variants: Vec<(Vec<usize>, Look)>,
    pub(crate) node: usize,
    pub(crate) skin: Option<Arc<SkinWeights>>,
    pub(crate) morph: Option<Arc<MorphTargets>>,
    pub(crate) bind: OnceLock<Arc<Bind>>,
}

#[derive(Clone)]
pub(crate) struct Look {
    pub(crate) mesh: Arc<Mesh>,
    pub(crate) material: Material,
    pub(crate) names: PartNames,
}

pub(crate) struct SkinWeights {
    pub(crate) skeleton: usize,
    pub(crate) joints: Vec<[u16; 4]>,
    pub(crate) weights: Vec<Vec4>,
}

pub(crate) struct Skeleton {
    pub(crate) joints: Vec<usize>,
    pub(crate) inverse_bind: Vec<Mat4>,
}

pub(crate) struct MorphTargets {
    pub(crate) names: Vec<String>,
    pub(crate) positions: Vec<Vec3>,
    pub(crate) normals: Vec<Vec3>,
    pub(crate) flat: bool,
}

pub(crate) enum Property {
    Translation,
    Rotation,
    Scale,
}

pub(crate) struct Channel {
    pub(crate) node: usize,
    pub(crate) times: Vec<f32>,
    pub(crate) keys: Keys,
}

pub(crate) enum Keys {
    Translation { step: bool, values: Vec<Vec3> },
    Rotation { step: bool, values: Vec<Quat> },
    Scale { step: bool, values: Vec<Vec3> },
    Spline { property: Property, values: Vec<Vec4> },
    Weights { step: bool, values: Vec<Vec<f32>> },
    WeightSpline { values: Vec<[Vec<f32>; 3]> },
}

type NodeWeights = Vec<Option<Vec<f32>>>;

#[cfg(test)]
impl ModelAsset {
    pub(crate) fn sliding(names: &[&str], seconds: f32) -> Self {
        let look = Look { mesh: Arc::new(Mesh::default()), material: Material::default(), names: PartNames::default() };
        let mut asset = Self::still(vec![look], Vec::new());
        asset.clips = names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let values = vec![Vec3::ZERO, Vec3::X * seconds * (index + 1) as f32];
                let keys = Keys::Translation { step: false, values };
                let channel = Channel { node: 0, times: vec![0.0, seconds], keys };
                let motion = Ok(Motion { duration: seconds, channels: vec![channel] });
                AnimationClip { name: Some((*name).to_owned()), motion }
            })
            .collect();
        asset
    }
}

#[derive(Clone, Default)]
struct NodeSample {
    translation: Option<Vec3>,
    rotation: Option<Quat>,
    scale: Option<Vec3>,
    weights: Option<Vec<f32>>,
}

#[derive(Clone, Default)]
struct NodeBlend {
    sample: NodeSample,
    translation_total: f32,
    rotation_total: f32,
    scale_total: f32,
    weights_total: f32,
}

fn accumulate<T>(
    held: &mut Option<T>,
    total: &mut f32,
    sample: Option<T>,
    weight: f32,
    mix: impl FnOnce(T, T, f32) -> T,
) {
    let Some(sample) = sample else { return };
    *total += weight;
    *held = Some(match held.take() {
        None => sample,
        Some(held) => mix(held, sample, weight / *total),
    });
}

fn over_rest<T: Clone>(held: &mut Option<T>, total: f32, rest: &T, mix: impl FnOnce(T, T, f32) -> T) {
    if total < 1.0
        && let Some(value) = held.take()
    {
        *held = Some(mix(rest.clone(), value, total));
    }
}

fn mix_weights(mut from: Vec<f32>, to: Vec<f32>, amount: f32) -> Vec<f32> {
    for (from, to) in from.iter_mut().zip(to) {
        *from += (to - *from) * amount;
    }
    from
}

impl NodeBlend {
    fn add(&mut self, sample: NodeSample, weight: f32) {
        let held = &mut self.sample;
        accumulate(&mut held.translation, &mut self.translation_total, sample.translation, weight, Vec3::lerp);
        accumulate(&mut held.rotation, &mut self.rotation_total, sample.rotation, weight, Quat::slerp);
        accumulate(&mut held.scale, &mut self.scale_total, sample.scale, weight, Vec3::lerp);
        accumulate(&mut held.weights, &mut self.weights_total, sample.weights, weight, mix_weights);
    }

    fn settle(&mut self, rest: &Pose) {
        let held = &mut self.sample;
        over_rest(&mut held.translation, self.translation_total, &rest.trs.translation, Vec3::lerp);
        over_rest(&mut held.rotation, self.rotation_total, &rest.trs.rotation, Quat::slerp);
        over_rest(&mut held.scale, self.scale_total, &rest.trs.scale, Vec3::lerp);
        over_rest(&mut held.weights, self.weights_total, &rest.weights, mix_weights);
    }

    fn add_difference(&mut self, reference: NodeSample, sample: NodeSample, weight: f32, rest: &Pose) {
        let held = &mut self.sample;
        if let (Some(from), Some(to)) = (reference.translation, sample.translation) {
            *held.translation.get_or_insert(rest.trs.translation) += (to - from) * weight;
        }
        if let (Some(from), Some(to)) = (reference.rotation, sample.rotation) {
            let turn = Quat::IDENTITY.slerp(from.inverse() * to, weight);
            let rotation = held.rotation.get_or_insert(rest.trs.rotation);
            *rotation = (*rotation * turn).normalize();
        }
        if let (Some(from), Some(to)) = (reference.scale, sample.scale) {
            *held.scale.get_or_insert(rest.trs.scale) += (to - from) * weight;
        }
        if let (Some(from), Some(to)) = (reference.weights, sample.weights) {
            let weights = held.weights.get_or_insert_with(|| rest.weights.clone());
            for (held, (from, to)) in weights.iter_mut().zip(from.into_iter().zip(to)) {
                *held += (to - from) * weight;
            }
        }
    }
}

impl Motion {
    fn time(&self, seconds: f32, looping: bool) -> f32 {
        if looping && self.duration > 0.0 {
            seconds.rem_euclid(self.duration)
        } else {
            seconds.clamp(0.0, self.duration)
        }
    }

    fn sample(&self, time: f32, nodes: &[AssetNode]) -> Vec<(usize, NodeSample)> {
        let mut samples: Vec<(usize, NodeSample)> = Vec::new();
        for channel in &self.channels {
            let index = samples.iter().position(|(node, _)| *node == channel.node).unwrap_or_else(|| {
                samples.push((channel.node, NodeSample::default()));
                samples.len() - 1
            });
            channel.sample(time, &mut samples[index].1, &nodes[channel.node].rest.weights);
        }
        samples
    }
}

impl ModelAsset {
    pub(crate) fn still(looks: Vec<Look>, warnings: Vec<String>) -> Self {
        let trs = Trs { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: Vec3::ONE };
        let node = |look: &Look| AssetNode {
            name: look.names.node.clone(),
            mesh: look.names.mesh.clone(),
            parent: None,
            rest: Pose { trs, weights: Vec::new() },
            matrix: Mat4::IDENTITY,
            decomposed: true,
        };
        let nodes: Vec<AssetNode> = looks.iter().map(node).collect();
        let part = |(node, look)| AssetPart {
            look,
            variants: Vec::new(),
            node,
            skin: None,
            morph: None,
            bind: OnceLock::new(),
        };
        Self {
            order: (0..nodes.len()).collect(),
            nodes,
            parts: looks.into_iter().enumerate().map(part).collect(),
            skins: Vec::new(),
            clips: Vec::new(),
            variants: Vec::new(),
            lights: Vec::new(),
            cameras: Vec::new(),
            warnings,
        }
    }

    pub fn evaluate(&self, clip: Option<Selector<'_>>, seconds: f32, looping: bool) -> Result<Vec<ModelPart>> {
        let layer = clip.map(|clip| ClipLayer::new(clip, seconds, looping));
        self.pose(&Posing { layers: layer.as_slice(), ..Posing::default() })
    }

    pub fn pose(&self, posing: &Posing<'_>) -> Result<Vec<ModelPart>> {
        let variant = posing.variant.map(|variant| self.variant(variant)).transpose()?;
        let (world, node_weights) = self.world(posing)?;
        let overrides = self.morph_overrides(posing.morphs)?;
        let mut parts = Vec::with_capacity(self.parts.len());
        for (index, part) in self.parts.iter().enumerate() {
            let matrix = world[part.node];
            let weights = node_weights[part.node].as_deref().unwrap_or(&self.nodes[part.node].rest.weights);
            let mut weights = Cow::Borrowed(weights);
            if let Some(overrides) = overrides.get(index) {
                for &(target, weight) in overrides {
                    if let Some(held) = weights.to_mut().get_mut(target) {
                        *held = weight;
                    }
                }
            }
            let weights = weights.as_ref();
            let varied = variant.and_then(|variant| part.variants.iter().find(|(names, _)| names.contains(&variant)));
            let Look { mesh, material, names } = varied.map_or(&part.look, |(_, look)| look);
            let morphed = match &part.morph {
                Some(morph) if active(weights) => Some(morph.apply(mesh, weights)),
                _ => None,
            };
            let mesh = match (&part.skin, morphed) {
                (None, Some(morphed)) => Arc::new(morphed),
                (None, None) => mesh.clone(),
                (Some(skin), Some(mut morphed)) => {
                    skin_mesh_into(&mut morphed, skin, &self.skins[skin.skeleton], &world, matrix);
                    Arc::new(morphed)
                }
                (Some(skin), None) => Arc::new(skin_mesh(mesh, skin, &self.skins[skin.skeleton], &world, matrix)),
            };
            let bind = (part.skin.is_some() || part.morph.is_some()).then(|| {
                let bind = || Bind {
                    mesh: part.look.mesh.clone(),
                    skin: part.skin.clone(),
                    morph: part.morph.clone(),
                    topology: OnceLock::new(),
                    plans: [const { OnceLock::new() }; 5],
                };
                part.bind.get_or_init(|| Arc::new(bind())).clone()
            });
            parts.push(ModelPart { mesh, material: material.clone(), matrix, names: names.clone(), bind });
        }
        Ok(parts)
    }

    fn morph_overrides(&self, given: &[(String, f32)]) -> Result<Vec<Vec<(usize, f32)>>> {
        if given.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = vec![Vec::new(); self.parts.len()];
        for (key, weight) in given {
            if !weight.is_finite() {
                return Err(Error::new(format!("a model morph weight must be finite, not {weight}")));
            }
            let named = self.morph_names().any(|(_, _, name)| name == Some(key));
            let index = key.parse::<usize>().ok();
            let mut found = false;
            for (part, target, name) in self.morph_names() {
                if if named { name == Some(key) } else { index == Some(target) } {
                    out[part].push((target, *weight));
                    found = true;
                }
            }
            if !found {
                let targets = self.morph_labels();
                let listed = if targets.is_empty() {
                    "it has none".to_owned()
                } else {
                    format!("its targets are {}", targets.join(", "))
                };
                return Err(Error::new(format!("the model has no morph target \"{key}\"; {listed}")));
            }
        }
        Ok(out)
    }

    fn morph_names(&self) -> impl Iterator<Item = (usize, usize, Option<&String>)> {
        self.parts.iter().enumerate().flat_map(|(part, held)| {
            let morph = held.morph.as_ref();
            let count = morph.map_or(0, |morph| morph.positions.len() / held.look.mesh.positions.len().max(1));
            (0..count).map(move |target| (part, target, morph.and_then(|morph| morph.names.get(target))))
        })
    }

    fn morph_labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = Vec::new();
        for (_, target, name) in self.morph_names() {
            let label = name.cloned().unwrap_or_else(|| target.to_string());
            if !labels.contains(&label) {
                labels.push(label);
            }
        }
        labels
    }

    pub fn posed_lights(&self, posing: &Posing<'_>, matrix: Mat4) -> Result<Vec<Light>> {
        if self.lights.is_empty() {
            return Ok(Vec::new());
        }
        let (world, _) = self.world(posing)?;
        let placed = |held: &AssetLight| {
            let placed = matrix * world[held.node];
            let position = placed.transform_point3(Vec3::ZERO);
            let target = position + placed.transform_vector3(Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
            Light { position, target, ..held.light }
        };
        Ok(self.lights.iter().map(placed).collect())
    }

    pub fn posed_camera(&self, camera: Selector<'_>, posing: &Posing<'_>, matrix: Mat4) -> Result<Camera> {
        let names = self.cameras.iter().map(|camera| camera.name.as_deref());
        let camera = &self.cameras[select("camera", camera, names)?];
        let (world, _) = self.world(posing)?;
        Ok(camera.placed(matrix * world[camera.node]))
    }

    pub fn info(&self) -> Result<ModelInfo> {
        let parts = self.evaluate(None, 0.0, false)?;
        let (world, _) = self.world(&Posing::default())?;
        let clips = self
            .clips
            .iter()
            .map(|clip| {
                let motion = clip.motion.as_ref().map_err(Clone::clone)?;
                Ok(ClipInfo { name: clip.name.clone(), seconds: motion.duration })
            })
            .collect::<Result<_>>()?;
        let mut bounds = [Vec3::INFINITY, Vec3::NEG_INFINITY];
        for part in &parts {
            for &position in &part.mesh.positions {
                let point = part.matrix.transform_point3(position);
                bounds = [bounds[0].min(point), bounds[1].max(point)];
            }
        }
        let unique = |names: &mut dyn Iterator<Item = Option<&Arc<str>>>| {
            let mut found: Vec<String> = Vec::new();
            for name in names.flatten() {
                if !found.iter().any(|found| **found == **name) {
                    found.push(name.to_string());
                }
            }
            found
        };
        Ok(ModelInfo {
            clips,
            variants: self.variants.clone(),
            cameras: self
                .cameras
                .iter()
                .map(|camera| (camera.name.clone(), camera.placed(world[camera.node])))
                .collect(),
            lights: self.lights.iter().map(|light| light.name.clone()).collect(),
            materials: unique(&mut parts.iter().map(|part| part.names.material.as_ref())),
            nodes: unique(&mut self.nodes.iter().map(|node| node.name.as_ref())),
            morphs: self.morph_labels(),
            rig: self.rig(&world),
            parts: parts.len(),
            vertices: parts.iter().map(|part| part.mesh.positions.len()).sum(),
            triangles: parts.iter().map(|part| part.mesh.indices.len() / 3).sum(),
            bounds,
        })
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    fn world(&self, posing: &Posing<'_>) -> Result<(Vec<Mat4>, NodeWeights)> {
        let mut local: Vec<Mat4> = self.nodes.iter().map(|node| node.matrix).collect();
        let mut node_weights: NodeWeights = vec![None; self.nodes.len()];
        if !posing.layers.is_empty() {
            for (index, blend) in self.blended(posing.layers)?.into_iter().enumerate() {
                let AssetNode { rest, decomposed, .. } = &self.nodes[index];
                let NodeSample { translation, rotation, scale, weights } = blend.sample;
                node_weights[index] = weights;
                if *decomposed || translation.is_some() || rotation.is_some() || scale.is_some() {
                    let trs = Trs {
                        translation: translation.unwrap_or(rest.trs.translation),
                        rotation: rotation.unwrap_or(rest.trs.rotation),
                        scale: scale.unwrap_or(rest.trs.scale),
                    };
                    local[index] = trs.matrix();
                }
            }
        }
        for (key, transform) in posing.nodes {
            for node in self.named_nodes("nodeOverrides", key)? {
                local[node] *= *transform;
            }
        }
        let mut world = self.compose(&local);
        self.look(posing, &mut local, &mut world)?;
        self.reach(posing, &mut local, &mut world)?;
        Ok((world, node_weights))
    }

    fn compose(&self, local: &[Mat4]) -> Vec<Mat4> {
        let mut world = vec![Mat4::ZERO; self.nodes.len()];
        for &node in &self.order {
            world[node] = self.parent_world(&world, node) * local[node];
        }
        world
    }

    fn parent_world(&self, world: &[Mat4], node: usize) -> Mat4 {
        self.nodes[node].parent.map_or(Mat4::IDENTITY, |parent| world[parent])
    }

    fn turn_node(&self, node: usize, rotation: Quat, local: &mut [Mat4], world: &mut Vec<Mat4>) -> Result<()> {
        let parent = self.parent_world(world, node);
        if parent.determinant() == 0.0 {
            return Err(Error::new("a model cannot reach or look under a node scaled to zero"));
        }
        let pivot = world[node].w_axis.truncate();
        local[node] = parent.inverse() * about(pivot, rotation) * world[node];
        *world = self.compose(local);
        Ok(())
    }

    fn look(&self, posing: &Posing<'_>, local: &mut [Mat4], world: &mut Vec<Mat4>) -> Result<()> {
        if posing.look_at.is_empty() {
            return Ok(());
        }
        let inward = inward(posing.placement)?;
        let rest = self.compose(&self.nodes.iter().map(|node| node.matrix).collect::<Vec<_>>());
        for look in posing.look_at {
            check_weight("a model lookAt", look.weight)?;
            let target = inward.transform_point3(look.target);
            for node in self.named_nodes("lookAt", &look.node)? {
                if look.weight == 0.0 {
                    continue;
                }
                let front = world[node].transform_vector3(rest[node].inverse().transform_vector3(Vec3::Z));
                let full = turn(front, target - world[node].w_axis.truncate());
                self.turn_node(node, Quat::IDENTITY.slerp(full, look.weight), local, world)?;
            }
        }
        Ok(())
    }

    fn reach(&self, posing: &Posing<'_>, local: &mut [Mat4], world: &mut Vec<Mat4>) -> Result<()> {
        if posing.reach.is_empty() {
            return Ok(());
        }
        let inward = inward(posing.placement)?;
        for reach in posing.reach {
            check_weight("a model reach", reach.weight)?;
            check_chain(reach)?;
            for end in self.named_nodes("reach", &reach.end)? {
                let chain = self.chain(end, reach)?;
                let at = |world: &[Mat4], node: usize| world[node].w_axis.truncate();
                let posed: Vec<Vec3> = chain.iter().map(|&node| at(world, node)).collect();
                let held = posing.placement.transform_point3(at(world, end));
                let mut goal = held.lerp(reach.target, reach.weight);
                let below = posing.floor.is_some_and(|floor| held.y.min(goal.y) < floor);
                if reach.weight == 0.0 && !below {
                    continue;
                }
                if let Some(floor) = posing.floor {
                    goal.y = goal.y.max(floor);
                }
                if posed.windows(2).any(|bone| bone[0].distance(bone[1]) == 0.0) {
                    return Err(Error::new(format!("a model reach end \"{}\" has a bone of zero length", reach.end)));
                }
                let pole = reach.pole.map(|pole| inward.transform_point3(pole));
                let goal = inward.transform_point3(goal);
                match posed[..] {
                    [root, joint, end] => {
                        let solved = two_bone([root, joint, end], goal, pole, reach.weight);
                        for (bone, place) in chain.windows(2).zip(solved) {
                            let from = at(world, bone[0]);
                            self.turn_node(bone[0], turn(at(world, bone[1]) - from, place - from), local, world)?;
                        }
                    }
                    _ => {
                        let mut done = Quat::IDENTITY;
                        for (&node, turned) in chain.iter().zip(bend(&posed, goal)) {
                            self.turn_node(node, turned * done.inverse(), local, world)?;
                            done = turned;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn chain(&self, end: usize, reach: &Reach) -> Result<Vec<usize>> {
        let parents = std::iter::successors(Some(end), |&node| self.nodes[node].parent);
        let mut chain: Vec<usize> = parents.take(reach.chain as usize + 1).collect();
        if chain.len() <= reach.chain as usize {
            let needed = if reach.chain == 2 { "two".to_owned() } else { reach.chain.to_string() };
            return Err(Error::new(format!("a model reach end \"{}\" needs {needed} parent nodes", reach.end)));
        }
        chain.reverse();
        Ok(chain)
    }

    fn rig(&self, world: &[Mat4]) -> Vec<RigNode> {
        let named = |mut node: Option<usize>| loop {
            let held = &self.nodes[node?];
            match &held.name {
                Some(name) => break Some(name.to_string()),
                None => node = held.parent,
            }
        };
        self.nodes
            .iter()
            .zip(world)
            .filter_map(|(node, world)| {
                let name = node.name.as_ref()?.to_string();
                Some(RigNode { name, parent: named(node.parent), position: world.w_axis.truncate() })
            })
            .collect()
    }

    fn blended(&self, layers: &[ClipLayer<'_>]) -> Result<Vec<NodeBlend>> {
        for ClipLayer { seconds, weight, .. } in layers {
            if !seconds.is_finite() {
                return Err(Error::new(format!("a model animation time must be finite, not {seconds}")));
            }
            if !(weight.is_finite() && *weight >= 0.0) {
                return Err(Error::new(format!("a model animation weight must be 0 or above, not {weight}")));
            }
        }
        let mut blends = vec![NodeBlend::default(); self.nodes.len()];
        for layer in layers.iter().filter(|layer| !layer.additive) {
            let motion = self.motion(layer.clip)?;
            if layer.weight > 0.0 {
                for (node, sample) in motion.sample(motion.time(layer.seconds, layer.looping), &self.nodes) {
                    blends[node].add(sample, layer.weight);
                }
            }
        }
        for (blend, node) in blends.iter_mut().zip(&self.nodes) {
            blend.settle(&node.rest);
        }
        for layer in layers.iter().filter(|layer| layer.additive) {
            let motion = self.motion(layer.clip)?;
            let reference = motion.sample(0.0, &self.nodes);
            let samples = motion.sample(motion.time(layer.seconds, layer.looping), &self.nodes);
            for ((node, from), (_, to)) in reference.into_iter().zip(samples) {
                blends[node].add_difference(from, to, layer.weight, &self.nodes[node].rest);
            }
        }
        Ok(blends)
    }

    fn variant(&self, variant: Selector<'_>) -> Result<usize> {
        select("variant", variant, self.variants.iter().map(|name| Some(name.as_str())))
    }

    fn named_nodes(&self, what: &str, key: &str) -> Result<Vec<usize>> {
        let names: [fn(&AssetNode) -> Option<&str>; 2] = [|node| node.name.as_deref(), |node| node.mesh.as_deref()];
        for name in names {
            let found: Vec<usize> =
                (0..self.nodes.len()).filter(|&node| name(&self.nodes[node]) == Some(key)).collect();
            if !found.is_empty() {
                return Ok(found);
            }
        }
        if let Some(part) = key.parse::<usize>().ok().and_then(|index| self.parts.get(index)) {
            return Ok(vec![part.node]);
        }
        let nodes = self.nodes.iter().filter_map(|node| node.name.as_deref());
        let meshes = self.nodes.iter().filter_map(|node| node.mesh.as_deref());
        Err(unknown_name(
            &format!("model {what}: the model has no node \"{key}\""),
            &[("nodes", nodes.collect()), ("meshes", meshes.collect())],
            self.parts.len(),
        ))
    }

    fn motion(&self, selector: Selector<'_>) -> Result<&Motion> {
        let index = select("animation", selector, self.clips.iter().map(|clip| clip.name.as_deref()))?;
        self.clips[index].motion.as_ref().map_err(Clone::clone)
    }
}

impl AssetCamera {
    fn placed(&self, matrix: Mat4) -> Camera {
        let position = matrix.transform_point3(Vec3::ZERO);
        let axis = |local: Vec3| matrix.transform_vector3(local).normalize_or(local);
        Camera { position, target: position + axis(Vec3::NEG_Z), up: axis(Vec3::Y), ..self.lens }
    }
}

fn inward(placement: Mat4) -> Result<Mat4> {
    if placement.determinant() == 0.0 {
        return Err(Error::new("a model cannot reach or look with a scale of zero"));
    }
    Ok(placement.inverse())
}

fn select<'n>(
    kind: &str,
    selector: Selector<'_>,
    names: impl ExactSizeIterator<Item = Option<&'n str>> + Clone,
) -> Result<usize> {
    let count = names.len();
    match selector {
        Selector::Index(index) if index < count => Ok(index),
        Selector::Index(index) => Err(Error::new(format!("a model has {count} {kind}s, not one at index {index}"))),
        Selector::Name(wanted) => names.clone().position(|name| name == Some(wanted)).ok_or_else(|| {
            let mut message = format!("a model has no {kind} named \"{wanted}\"");
            if count > 0 {
                let names: Vec<String> = names
                    .enumerate()
                    .map(|(index, name)| name.map_or_else(|| format!("#{index}"), str::to_owned))
                    .collect();
                message.push_str(&format!("; its {kind}s are {}", names.join(", ")));
            }
            Error::new(message)
        }),
    }
}

const LISTED_NAMES: usize = 40;

pub(crate) fn unknown_name(message: &str, kinds: &[(&str, Vec<&str>)], parts: usize) -> Error {
    let mut lists: Vec<String> = Vec::new();
    for (kind, names) in kinds {
        let mut unique: Vec<&str> = Vec::new();
        for name in names {
            if !unique.contains(name) {
                unique.push(name);
            }
        }
        if unique.is_empty() {
            continue;
        }
        let quoted: Vec<String> = unique.iter().take(LISTED_NAMES).map(|name| format!("\"{name}\"")).collect();
        let more = unique.len().saturating_sub(LISTED_NAMES);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        lists.push(format!("{kind} {}{more}", quoted.join(", ")));
    }
    lists.push(format!("part indexes 0 to {}", parts.saturating_sub(1)));
    Error::new(format!("{message}; it has {}", lists.join("; ")))
}

impl Channel {
    fn sample(&self, time: f32, node: &mut NodeSample, rest_weights: &[f32]) {
        let next = self.times.partition_point(|&key| key <= time);
        let (left, right, t) = match next {
            0 => (0, 0, 0.0),
            index if index >= self.times.len() => (self.times.len() - 1, self.times.len() - 1, 0.0),
            index => {
                let (left, right) = (index - 1, index);
                (left, right, (time - self.times[left]) / (self.times[right] - self.times[left]))
            }
        };
        match &self.keys {
            Keys::Translation { step, values } => {
                node.translation = Some(blend(*step, values[left], values[right], t));
            }
            Keys::Rotation { step, values } => {
                node.rotation = Some(if *step { values[left] } else { values[left].slerp(values[right], t) });
            }
            Keys::Scale { step, values } => {
                node.scale = Some(blend(*step, values[left], values[right], t));
            }
            Keys::Spline { property, values } => {
                let span = self.times[right] - self.times[left];
                let [h00, h10, h01, h11] = hermite(t);
                let value = h00 * values[3 * left + 1]
                    + h10 * (span * values[3 * left + 2])
                    + h01 * values[3 * right + 1]
                    + h11 * (span * values[3 * right]);
                match property {
                    Property::Translation => node.translation = Some(value.truncate()),
                    Property::Rotation => {
                        node.rotation = Some(value.try_normalize().map_or(Quat::IDENTITY, Quat::from_vec4));
                    }
                    Property::Scale => node.scale = Some(value.truncate()),
                }
            }
            Keys::Weights { step, values } => {
                let weights = node.weights.get_or_insert_with(|| rest_weights.to_vec());
                for (weight, (from, to)) in weights.iter_mut().zip(values[left].iter().zip(&values[right])) {
                    *weight = if *step { *from } else { from + (to - from) * t };
                }
            }
            Keys::WeightSpline { values } => {
                let weights = node.weights.get_or_insert_with(|| rest_weights.to_vec());
                let [_, from, out_from] = &values[left];
                let [in_to, to, _] = &values[right];
                let span = self.times[right] - self.times[left];
                let [h00, h10, h01, h11] = hermite(t);
                for (index, weight) in weights.iter_mut().enumerate() {
                    *weight = h00 * from[index]
                        + h10 * (span * out_from[index])
                        + h01 * to[index]
                        + h11 * (span * in_to[index]);
                }
            }
        }
    }
}

fn blend(step: bool, from: Vec3, to: Vec3, t: f32) -> Vec3 {
    if step { from } else { from.lerp(to, t) }
}

fn hermite(t: f32) -> [f32; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, -2.0 * t3 + 3.0 * t2, t3 - t2]
}

fn skin_joint_matrices(skeleton: &Skeleton, world: &[Mat4], mesh_world: Mat4) -> Vec<Mat4> {
    let inverse_mesh = mesh_world.inverse();
    skeleton
        .joints
        .iter()
        .zip(&skeleton.inverse_bind)
        .map(|(&joint, bind)| inverse_mesh * world[joint] * bind)
        .collect()
}

fn skin_matrix(joints: &[Mat4], indices: [u16; 4], weights: Vec4) -> Mat4 {
    let mut matrix = Mat4::ZERO;
    if weights.x != 0.0 {
        matrix += joints[indices[0] as usize] * weights.x;
    }
    if weights.y != 0.0 {
        matrix += joints[indices[1] as usize] * weights.y;
    }
    if weights.z != 0.0 {
        matrix += joints[indices[2] as usize] * weights.z;
    }
    if weights.w != 0.0 {
        matrix += joints[indices[3] as usize] * weights.w;
    }
    matrix
}

fn skin_mesh_into(mesh: &mut Mesh, skin: &SkinWeights, skeleton: &Skeleton, world: &[Mat4], mesh_world: Mat4) {
    let joints = skin_joint_matrices(skeleton, world, mesh_world);
    for (vertex, (position, normal)) in mesh.positions.iter_mut().zip(&mut mesh.normals).enumerate() {
        let matrix = skin_matrix(&joints, skin.joints[vertex], skin.weights[vertex]);
        *position = matrix.transform_point3(*position);
        *normal = (Mat3::from_mat4(matrix) * *normal).normalize_or(Vec3::Y);
    }
}

fn skin_mesh(source: &Mesh, skin: &SkinWeights, skeleton: &Skeleton, world: &[Mat4], mesh_world: Mat4) -> Mesh {
    let joints = skin_joint_matrices(skeleton, world, mesh_world);
    let mut skinned = Mesh {
        positions: Vec::with_capacity(source.positions.len()),
        normals: Vec::with_capacity(source.normals.len()),
        uvs: source.uvs.clone(),
        uvs1: source.uvs1.clone(),
        colors: source.colors.clone(),
        indices: source.indices.clone(),
        laid_on: Vec::new(),
    };
    for (vertex, (&position, &normal)) in source.positions.iter().zip(&source.normals).enumerate() {
        let matrix = skin_matrix(&joints, skin.joints[vertex], skin.weights[vertex]);
        skinned.positions.push(matrix.transform_point3(position));
        skinned.normals.push((Mat3::from_mat4(matrix) * normal).normalize_or(Vec3::Y));
    }
    skinned
}

impl MorphTargets {
    pub(crate) fn apply(&self, base: &Mesh, weights: &[f32]) -> Mesh {
        let vertices = base.positions.len();
        let mut mesh = Mesh {
            positions: base.positions.clone(),
            normals: base.normals.clone(),
            uvs: base.uvs.clone(),
            uvs1: base.uvs1.clone(),
            colors: base.colors.clone(),
            indices: base.indices.clone(),
            laid_on: Vec::new(),
        };
        for (target, &weight) in self.positions.chunks_exact(vertices).zip(weights) {
            if weight == 0.0 {
                continue;
            }
            for (position, &delta) in mesh.positions.iter_mut().zip(target) {
                *position += weight * delta;
            }
        }
        for (target, &weight) in self.normals.chunks_exact(vertices).zip(weights) {
            if weight == 0.0 {
                continue;
            }
            for (normal, &delta) in mesh.normals.iter_mut().zip(target) {
                *normal += weight * delta;
            }
        }
        if self.flat {
            for triangle in mesh.indices.as_chunks::<3>().0 {
                let normal = face_normal(triangle.map(|corner| mesh.positions[corner as usize]));
                for &corner in triangle {
                    mesh.normals[corner as usize] = normal;
                }
            }
        } else if !self.normals.is_empty() {
            for normal in &mut mesh.normals {
                *normal = normal.normalize_or(Vec3::Y);
            }
        }
        mesh
    }
}

fn active(weights: &[f32]) -> bool {
    weights.iter().any(|&weight| weight != 0.0)
}

pub(crate) fn hierarchy_order(parent: &[Option<usize>]) -> Result<Vec<usize>> {
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); parent.len()];
    for (node, parent) in parent.iter().enumerate() {
        if let Some(parent) = parent {
            children[*parent].push(node);
        }
    }
    let mut order = Vec::with_capacity(parent.len());
    let mut stack: Vec<usize> = (0..parent.len()).rev().filter(|&node| parent[node].is_none()).collect();
    while let Some(node) = stack.pop() {
        order.push(node);
        stack.extend(children[node].iter().rev());
    }
    if order.len() != parent.len() {
        return Err(Error::new("a model's node hierarchy has a cycle"));
    }
    Ok(order)
}

pub(crate) fn flat_shaded(source: &Mesh) -> Mesh {
    let count = source.indices.len();
    let mut mesh = Mesh {
        positions: Vec::with_capacity(count),
        normals: Vec::with_capacity(count),
        uvs: if source.uvs.is_empty() { Vec::new() } else { Vec::with_capacity(count) },
        uvs1: if source.uvs1.is_empty() { Vec::new() } else { Vec::with_capacity(count) },
        colors: if source.colors.is_empty() { Vec::new() } else { Vec::with_capacity(count) },
        indices: Vec::with_capacity(count),
        laid_on: Vec::new(),
    };
    for tri in source.indices.as_chunks::<3>().0 {
        let corners = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        let normal = face_normal(corners.map(|corner| source.positions[corner]));
        for corner in corners {
            mesh.positions.push(source.positions[corner]);
            mesh.normals.push(normal);
            if !source.uvs.is_empty() {
                mesh.uvs.push(source.uvs[corner]);
            }
            if !source.uvs1.is_empty() {
                mesh.uvs1.push(source.uvs1[corner]);
            }
            if !source.colors.is_empty() {
                mesh.colors.push(source.colors[corner]);
            }
            mesh.indices.push(mesh.positions.len() as u32 - 1);
        }
    }
    mesh
}

pub(crate) fn face_normal([a, b, c]: [Vec3; 3]) -> Vec3 {
    (b - a).cross(c - a).normalize_or(Vec3::Y)
}
