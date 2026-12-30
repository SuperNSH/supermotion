use std::borrow::Cow;
use std::collections::BTreeMap;
use std::iter::repeat_n;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use glam::{Mat3, Mat4, Quat, Vec2, Vec3, Vec4};

use crate::error::{Error, Result};
use crate::geometry::{SubdivisionPlan, Topology, topology};
use crate::ik::{LookAt, Reach, about, bend, check_chain, check_weight, turn, two_bone};
use crate::json::{ModelPart, PartNames};
use crate::node_pick::NodeShare;
use crate::scene::{AlphaMode, Camera, Light, LightKind, Material, Mesh, Texture};
use crate::skeleton::{NodeLocal, NodePoses, with_pose};
use crate::surface_maps::SurfaceMap;

const STRIDE_SAMPLES: usize = 32;
const MIN_STRIDE: f32 = 1e-3;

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
    pub(crate) cuts: Mutex<BTreeMap<Cut, Arc<Vec<PartCut>>>>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cut {
    pub only: bool,
    pub nodes: Vec<String>,
}

pub(crate) enum PartCut {
    Kept,
    Gone,
    Faces { kept: Vec<bool>, bind: Arc<Bind> },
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
    pub baked: &'a [NodeLocal],
    pub nodes: &'a [(String, Mat4)],
    pub morphs: &'a [(String, f32)],
    pub variant: Option<Selector<'a>>,
    pub reach: &'a [Reach],
    pub look_at: &'a [LookAt],
    pub floor: Option<f32>,
    pub placement: Mat4,
    pub cut: Option<&'a Cut>,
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
    pub stride: Option<f32>,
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
    pub(crate) index: Option<usize>,
    pub(crate) name: Option<String>,
    pub(crate) node: usize,
    pub(crate) light: Light,
}

pub(crate) struct AssetCamera {
    pub(crate) index: Option<usize>,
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
    pub(crate) pointers: Vec<PointerChannel>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TextureSlot {
    BaseColor,
    MetallicRoughness,
    Normal,
    Emissive,
    Occlusion,
    Surface(SurfaceMap),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PointerTarget {
    MaterialBaseColor(usize),
    MaterialMetallic(usize),
    MaterialRoughness(usize),
    MaterialEmissive(usize),
    MaterialEmissiveStrength(usize),
    MaterialNormalScale(usize),
    MaterialOcclusionStrength(usize),
    MaterialAlphaCutoff(usize),
    MaterialIor(usize),
    MaterialTransmission(usize),
    MaterialClearcoat(usize),
    MaterialClearcoatRoughness(usize),
    MaterialSheenColor(usize),
    MaterialSheenRoughness(usize),
    MaterialSpecular(usize),
    MaterialSpecularColor(usize),
    MaterialAnisotropy(usize),
    MaterialAnisotropyRotation(usize),
    MaterialIridescence(usize),
    MaterialDispersion(usize),
    MaterialThickness(usize),
    MaterialAttenuationColor(usize),
    MaterialAttenuationDistance(usize),
    TextureOffset(usize, TextureSlot),
    TextureScale(usize, TextureSlot),
    TextureRotation(usize, TextureSlot),
    LightColor(usize),
    LightIntensity(usize),
    LightRange(usize),
    LightInnerCone(usize),
    LightOuterCone(usize),
    CameraFov(usize),
    CameraAspectRatio(usize),
    CameraNear(usize),
    CameraFar(usize),
    CameraOrthoXmag(usize),
    CameraOrthoYmag(usize),
}

pub(crate) struct PointerChannel {
    pub(crate) target: PointerTarget,
    pub(crate) times: Vec<f32>,
    pub(crate) keys: PointerKeys,
}

pub(crate) enum PointerKeys {
    Scalar { step: bool, values: Vec<f32> },
    Vec2 { step: bool, values: Vec<Vec2> },
    Vec3 { step: bool, values: Vec<Vec3> },
    Vec4 { step: bool, values: Vec<Vec4> },
    Spline { components: usize, values: Vec<f32> },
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
    fn new(part: &AssetPart, mesh: Arc<Mesh>) -> Self {
        Self {
            mesh,
            skin: part.skin.clone(),
            morph: part.morph.clone(),
            topology: OnceLock::new(),
            plans: [const { OnceLock::new() }; 5],
        }
    }

    pub(crate) fn topology(&self) -> &Topology {
        self.topology.get_or_init(|| {
            let count = self.mesh.positions.len();
            topology(&self.mesh, |a, b| {
                let skinned = self
                    .skin
                    .as_ref()
                    .is_none_or(|skin| skin.joints[a] == skin.joints[b] && skin.weights[a] == skin.weights[b]);
                skinned
                    && self.morph.as_ref().is_none_or(|morph| {
                        morph.positions.chunks_exact(count).all(|target| target[a] == target[b])
                            && morph.tangents.chunks_exact(count).all(|target| target[a] == target[b])
                    })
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
    pub(crate) instances: Vec<Mat4>,
    pub(crate) material_index: Option<usize>,
    pub(crate) variant_material_indices: Vec<Option<usize>>,
    pub(crate) emissive_base: (Vec3, f32),
    pub(crate) variant_emissive_bases: Vec<(Vec3, f32)>,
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
    pub(crate) tangents: Vec<Vec3>,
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

pub(crate) type NodeWeights = Vec<Option<Vec<f32>>>;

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
                let motion = Ok(Motion { duration: seconds, channels: vec![channel], pointers: Vec::new() });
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
            instances: Vec::new(),
            material_index: None,
            variant_material_indices: Vec::new(),
            emissive_base: (Vec3::ZERO, 1.0),
            variant_emissive_bases: Vec::new(),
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
            cuts: Mutex::default(),
        }
    }

    pub fn evaluate(&self, clip: Option<Selector<'_>>, seconds: f32, looping: bool) -> Result<Vec<ModelPart>> {
        let layer = clip.map(|clip| ClipLayer::new(clip, seconds, looping));
        self.pose(&Posing { layers: layer.as_slice(), ..Posing::default() })
    }

    pub fn pose(&self, posing: &Posing<'_>) -> Result<Vec<ModelPart>> {
        let variant = posing.variant.map(|variant| self.variant(variant)).transpose()?;
        let (world, node_weights) = self.world(posing)?;
        let pointers = self.pointer_samples(posing.layers)?;
        let overrides = self.morph_overrides(posing.morphs)?;
        let cuts = posing.cut.map(|cut| self.cut(cut)).transpose()?;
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
            let varied_index =
                variant.and_then(|variant| part.variants.iter().position(|(names, _)| names.contains(&variant)));
            let Look { mesh, material, names } = varied_index.map_or(&part.look, |idx| &part.variants[idx].1);
            let cut = cuts.as_ref().map(|cuts| &cuts[index]);
            if let Some(PartCut::Gone) = cut {
                let gone = ModelPart { matrix, names: names.clone(), ..ModelPart::default() };
                parts.extend(repeat_n(gone, part.instances.len().max(1)));
                continue;
            }
            let mut material = material.clone();
            let material_idx = varied_index
                .and_then(|idx| part.variant_material_indices.get(idx).copied().flatten())
                .or(part.material_index);
            let emissive_base = varied_index
                .and_then(|idx| part.variant_emissive_bases.get(idx).copied())
                .unwrap_or(part.emissive_base);
            if let Some(mat_idx) = material_idx
                && !pointers.is_empty()
            {
                apply_material_pointers(&mut material, mat_idx, emissive_base, &pointers);
            }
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
            let (mesh, bind) = match cut {
                Some(PartCut::Faces { bind, .. }) => (with_indices(mesh, &bind.mesh.indices), Some(bind.clone())),
                _ => {
                    let whole = || Arc::new(Bind::new(part, part.look.mesh.clone()));
                    let bends = part.skin.is_some() || part.morph.is_some();
                    (mesh, bends.then(|| part.bind.get_or_init(whole).clone()))
                }
            };
            if part.instances.is_empty() {
                parts.push(ModelPart { mesh, material, matrix, names: names.clone(), bind });
            } else {
                for &instance_matrix in &part.instances {
                    parts.push(ModelPart {
                        mesh: mesh.clone(),
                        material: material.clone(),
                        matrix: matrix * instance_matrix,
                        names: names.clone(),
                        bind: bind.clone(),
                    });
                }
            }
        }
        Ok(parts)
    }

    pub(crate) fn cut(&self, cut: &Cut) -> Result<Arc<Vec<PartCut>>> {
        if let Some(found) = self.cuts.lock().unwrap_or_else(PoisonError::into_inner).get(cut) {
            return Ok(found.clone());
        }
        let under = self.under(if cut.only { "only" } else { "hide" }, &cut.nodes)?;
        let parts: Vec<PartCut> = self.parts.iter().map(|part| self.cut_part(part, &under, cut.only)).collect();
        let parts = Arc::new(parts);
        self.cuts.lock().unwrap_or_else(PoisonError::into_inner).insert(cut.clone(), parts.clone());
        Ok(parts)
    }

    fn cut_part(&self, part: &AssetPart, under: &[bool], only: bool) -> PartCut {
        let source = &part.look.mesh;
        if source.indices.is_empty() {
            return PartCut::Gone;
        }
        let faces = match self.share_under(part, under) {
            NodeShare::Faces(faces) => faces,
            share if (share == NodeShare::Whole) == only => return PartCut::Kept,
            _ => return PartCut::Gone,
        };
        let kept: Vec<bool> = faces.into_iter().map(|picked| picked == only).collect();
        let corners = source.indices.as_chunks::<3>().0.iter().zip(&kept);
        let indices: Vec<u32> = corners.filter(|(_, kept)| **kept).flat_map(|(corners, _)| *corners).collect();
        let bind = Arc::new(Bind::new(part, with_indices(source.clone(), &indices)));
        PartCut::Faces { kept, bind }
    }

    pub(crate) fn world_matrices(&self, posing: &Posing<'_>) -> Result<Vec<Mat4>> {
        self.world(posing).map(|(world, _)| world)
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

    #[cfg(test)]
    pub(crate) fn morphed_tangents(&self, part_index: usize, base: &[Vec3], posing: &Posing<'_>) -> Result<Vec<Vec3>> {
        let part = self.parts.get(part_index).ok_or_else(|| {
            Error::new(format!("model has {} parts, not one at index {part_index}", self.parts.len()))
        })?;
        let vertices = part.look.mesh.positions.len();
        if base.len() != vertices {
            return Err(Error::new(format!(
                "model part {part_index} has {vertices} vertices, not {} base tangents",
                base.len()
            )));
        }
        let Some(morph) = &part.morph else {
            return Ok(base.to_vec());
        };
        let (_, node_weights) = self.world(posing)?;
        let overrides = self.morph_overrides(posing.morphs)?;
        let weights = node_weights[part.node].as_deref().unwrap_or(&self.nodes[part.node].rest.weights);
        let mut weights = Cow::Borrowed(weights);
        if let Some(overrides) = overrides.get(part_index) {
            for &(target, weight) in overrides {
                if let Some(held) = weights.to_mut().get_mut(target) {
                    *held = weight;
                }
            }
        }
        Ok(morph.apply_tangents(base, weights.as_ref()))
    }

    pub fn posed_lights(&self, posing: &Posing<'_>, matrix: Mat4) -> Result<Vec<Light>> {
        if self.lights.is_empty() {
            return Ok(Vec::new());
        }
        let (world, _) = self.world(posing)?;
        let pointers = self.pointer_samples(posing.layers)?;
        let placed = |held: &AssetLight| {
            let placed = matrix * world[held.node];
            let position = placed.transform_point3(Vec3::ZERO);
            let target = position + placed.transform_vector3(Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
            let mut light = Light { position, target, ..held.light };
            if let Some(light_idx) = held.index
                && !pointers.is_empty()
            {
                apply_light_pointers(&mut light, light_idx, &pointers);
            }
            light
        };
        Ok(self.lights.iter().map(placed).collect())
    }

    pub fn posed_camera(&self, camera: Selector<'_>, posing: &Posing<'_>, matrix: Mat4) -> Result<Camera> {
        let names = self.cameras.iter().map(|camera| camera.name.as_deref());
        let camera = &self.cameras[select("camera", camera, names)?];
        let (world, _) = self.world(posing)?;
        let mut placed = camera.placed(matrix * world[camera.node]);
        let pointers = self.pointer_samples(posing.layers)?;
        if let Some(cam_idx) = camera.index
            && !pointers.is_empty()
        {
            apply_camera_pointers(&mut placed, cam_idx, &pointers);
        }
        Ok(placed)
    }

    fn pointer_samples(&self, layers: &[ClipLayer<'_>]) -> Result<Vec<(PointerTarget, Vec4)>> {
        if layers.is_empty() {
            return Ok(Vec::new());
        }
        let mut out: Vec<(PointerTarget, Vec4, f32)> = Vec::new();
        for layer in layers.iter().filter(|layer| !layer.additive && layer.weight > 0.0) {
            let motion = self.motion(layer.clip)?;
            if motion.pointers.is_empty() {
                continue;
            }
            let time = motion.time(layer.seconds, layer.looping);
            for channel in &motion.pointers {
                let value = channel.sample(time);
                if let Some((_, held, total)) = out.iter_mut().find(|(target, _, _)| *target == channel.target) {
                    *total += layer.weight;
                    *held = held.lerp(value, layer.weight / *total);
                } else {
                    out.push((channel.target, value, layer.weight));
                }
            }
        }
        for layer in layers.iter().filter(|layer| layer.additive && layer.weight > 0.0) {
            let motion = self.motion(layer.clip)?;
            if motion.pointers.is_empty() {
                continue;
            }
            let time = motion.time(layer.seconds, layer.looping);
            for channel in &motion.pointers {
                let reference = channel.sample(0.0);
                let delta = (channel.sample(time) - reference) * layer.weight;
                if let Some((_, held, _)) = out.iter_mut().find(|(target, _, _)| *target == channel.target) {
                    *held += delta;
                } else {
                    out.push((channel.target, reference + delta, layer.weight));
                }
            }
        }
        Ok(out.into_iter().map(|(target, value, _)| (target, value)).collect())
    }

    pub fn info(&self) -> Result<ModelInfo> {
        let parts = self.evaluate(None, 0.0, false)?;
        let (world, _) = self.world(&Posing::default())?;
        let clips = self
            .clips
            .iter()
            .enumerate()
            .map(|(index, clip)| {
                let seconds = clip.motion.as_ref().map_err(Clone::clone)?.duration;
                Ok(ClipInfo { name: clip.name.clone(), seconds, stride: self.stride(index, seconds)? })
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

    fn stride(&self, clip: usize, seconds: f32) -> Result<Option<f32>> {
        let named = |word: &str| -> Vec<usize> {
            let matches = |node: &AssetNode| node.name.as_ref().is_some_and(|name| name.to_lowercase().contains(word));
            (0..self.nodes.len()).filter(|&node| matches(&self.nodes[node])).collect()
        };
        let Some(feet) = ["foot", "ankle"].into_iter().map(named).find(|feet| !feet.is_empty()) else {
            return Ok(None);
        };
        let mut seen: Vec<Vec<Vec3>> = Vec::with_capacity(STRIDE_SAMPLES);
        for sample in 0..STRIDE_SAMPLES {
            let time = seconds * sample as f32 / STRIDE_SAMPLES as f32;
            let layer = ClipLayer::new(Selector::Index(clip), time, true);
            let (world, _) = self.world(&Posing { layers: &[layer], ..Posing::default() })?;
            seen.push(feet.iter().map(|&node| world[node].w_axis.truncate()).collect());
        }
        let mut travel = Vec3::ZERO;
        for (before, after) in seen.iter().zip(seen.iter().cycle().skip(1)) {
            let steps = before.iter().zip(after);
            if let Some((from, to)) = steps.min_by(|a, b| (a.0.y + a.1.y).total_cmp(&(b.0.y + b.1.y))) {
                travel += from - to;
            }
        }
        let stride = Vec3::new(travel.x, 0.0, travel.z).length();
        Ok((stride > MIN_STRIDE).then_some(stride))
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    fn world(&self, posing: &Posing<'_>) -> Result<(Vec<Mat4>, NodeWeights)> {
        self.placed(posing).map(|(poses, weights)| (poses.world, weights))
    }

    pub(crate) fn placed(&self, posing: &Posing<'_>) -> Result<(NodePoses, NodeWeights)> {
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
        for pose in posing.baked {
            for node in self.named_nodes("nodes", &pose.name)? {
                local[node] = with_pose(local[node], pose);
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
        Ok((NodePoses { local, world }, node_weights))
    }

    pub(crate) fn compose(&self, local: &[Mat4]) -> Vec<Mat4> {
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

    pub(crate) fn named_nodes(&self, what: &str, key: &str) -> Result<Vec<usize>> {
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

impl PointerChannel {
    fn sample(&self, time: f32) -> Vec4 {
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
            PointerKeys::Scalar { step, values } => {
                let v = if *step { values[left] } else { values[left] + (values[right] - values[left]) * t };
                Vec4::new(v, 0.0, 0.0, 0.0)
            }
            PointerKeys::Vec2 { step, values } => {
                let v = if *step { values[left] } else { values[left].lerp(values[right], t) };
                v.extend(0.0).extend(0.0)
            }
            PointerKeys::Vec3 { step, values } => blend(*step, values[left], values[right], t).extend(0.0),
            PointerKeys::Vec4 { step, values } => {
                if *step {
                    values[left]
                } else {
                    values[left].lerp(values[right], t)
                }
            }
            PointerKeys::Spline { components, values } => {
                let n = *components;
                let stride = 3 * n;
                let span = self.times[right] - self.times[left];
                let [h00, h10, h01, h11] = hermite(t);
                let mut out = [0.0f32; 4];
                for c in 0..n {
                    let v0 = values[left * stride + n + c];
                    let out0 = values[left * stride + 2 * n + c];
                    let in1 = values[right * stride + c];
                    let v1 = values[right * stride + n + c];
                    out[c] = h00 * v0 + h10 * (span * out0) + h01 * v1 + h11 * (span * in1);
                }
                Vec4::from_array(out)
            }
        }
    }
}

fn texture_slot_mut(material: &mut Material, slot: TextureSlot) -> Option<&mut Texture> {
    match slot {
        TextureSlot::BaseColor => material.texture.as_mut().map(Arc::make_mut),
        TextureSlot::MetallicRoughness => material.roughness_map.as_mut().map(Arc::make_mut),
        TextureSlot::Normal => material.normal_map.as_mut().map(Arc::make_mut),
        TextureSlot::Emissive => material.emissive_map.as_mut().map(Arc::make_mut),
        TextureSlot::Occlusion => material.ao_map.as_mut().map(Arc::make_mut),
        TextureSlot::Surface(map) => material.surface_maps.as_mut().map(Arc::make_mut)?.get_mut(map).map(Arc::make_mut),
    }
}

fn apply_material_pointers(
    material: &mut Material,
    material_idx: usize,
    (mut emissive_factor, mut emissive_strength): (Vec3, f32),
    pointers: &[(PointerTarget, Vec4)],
) {
    let mut touched_emissive = false;
    for &(target, value) in pointers {
        match target {
            PointerTarget::MaterialBaseColor(idx) if idx == material_idx => {
                material.color = value;
            }
            PointerTarget::MaterialMetallic(idx) if idx == material_idx => {
                material.metalness = value.x.clamp(0.0, 1.0);
            }
            PointerTarget::MaterialRoughness(idx) if idx == material_idx => {
                material.roughness = value.x.max(0.04);
            }
            PointerTarget::MaterialEmissive(idx) if idx == material_idx => {
                emissive_factor = value.truncate();
                touched_emissive = true;
            }
            PointerTarget::MaterialEmissiveStrength(idx) if idx == material_idx => {
                emissive_strength = value.x.max(0.0);
                touched_emissive = true;
            }
            PointerTarget::MaterialNormalScale(idx) if idx == material_idx => {
                material.normal_scale = value.x;
            }
            PointerTarget::MaterialOcclusionStrength(idx) if idx == material_idx => {
                material.ao_strength = value.x.clamp(0.0, 1.0);
            }
            PointerTarget::MaterialAlphaCutoff(idx) if idx == material_idx => {
                if matches!(material.alpha_mode, AlphaMode::Mask { .. }) {
                    material.alpha_mode = AlphaMode::Mask { cutoff: value.x };
                }
            }
            PointerTarget::MaterialIor(idx) if idx == material_idx => {
                material.ior = value.x.max(1.0);
            }
            PointerTarget::MaterialTransmission(idx) if idx == material_idx => {
                material.transmission = value.x.clamp(0.0, 1.0);
            }
            PointerTarget::MaterialClearcoat(idx) if idx == material_idx => {
                material.clearcoat = value.x.clamp(0.0, 1.0);
            }
            PointerTarget::MaterialClearcoatRoughness(idx) if idx == material_idx => {
                material.clearcoat_roughness = value.x.clamp(0.0, 1.0);
            }
            PointerTarget::MaterialSheenColor(idx) if idx == material_idx => {
                material.sheen_color = value.truncate().max(Vec3::ZERO);
                material.sheen = if material.sheen_color.max_element() > 0.0 { 1.0 } else { 0.0 };
            }
            PointerTarget::MaterialSheenRoughness(idx) if idx == material_idx => {
                material.sheen_roughness = value.x.clamp(0.0, 1.0);
            }
            PointerTarget::MaterialSpecular(idx) if idx == material_idx => {
                material.specular = value.x.clamp(0.0, 1.0);
            }
            PointerTarget::MaterialSpecularColor(idx) if idx == material_idx => {
                material.specular_color = value.truncate().max(Vec3::ZERO);
            }
            PointerTarget::MaterialAnisotropy(idx) if idx == material_idx => {
                material.anisotropy = value.x.clamp(0.0, 1.0);
                material.uv_anisotropy = material.anisotropy > 0.0;
            }
            PointerTarget::MaterialAnisotropyRotation(idx) if idx == material_idx => {
                material.anisotropy_rotation = value.x;
            }
            PointerTarget::MaterialIridescence(idx) if idx == material_idx => {
                material.iridescence = value.x.clamp(0.0, 1.0);
            }
            PointerTarget::MaterialDispersion(idx) if idx == material_idx => {
                material.dispersion = value.x.max(0.0);
            }
            PointerTarget::MaterialThickness(idx) if idx == material_idx => {
                material.thickness = value.x.max(0.0);
            }
            PointerTarget::MaterialAttenuationColor(idx) if idx == material_idx => {
                material.attenuation_color = value.truncate().max(Vec3::ZERO);
            }
            PointerTarget::MaterialAttenuationDistance(idx) if idx == material_idx => {
                material.attenuation_distance = if value.x > 0.0 { value.x } else { f32::INFINITY };
            }
            PointerTarget::TextureOffset(idx, slot) if idx == material_idx => {
                if let Some(tex) = texture_slot_mut(material, slot) {
                    tex.offset = Vec2::new(value.x, value.y);
                }
            }
            PointerTarget::TextureScale(idx, slot) if idx == material_idx => {
                if let Some(tex) = texture_slot_mut(material, slot) {
                    tex.repeat = Vec2::new(value.x, value.y);
                }
            }
            PointerTarget::TextureRotation(idx, slot) if idx == material_idx => {
                if let Some(tex) = texture_slot_mut(material, slot) {
                    tex.rotation = value.x;
                }
            }
            _ => {}
        }
    }
    if touched_emissive {
        material.emissive = emissive_factor * emissive_strength;
    }
}

fn apply_light_pointers(light: &mut Light, light_idx: usize, pointers: &[(PointerTarget, Vec4)]) {
    let mut inner: Option<f32> = None;
    let mut outer: Option<f32> = match light.kind {
        LightKind::Spot { cone_degrees } => Some(cone_degrees.to_radians()),
        _ => None,
    };
    if let Some(outer_rad) = outer {
        let penumbra = light.penumbra.unwrap_or(0.0);
        inner = Some(outer_rad * (1.0 - penumbra));
    }
    let mut spot_changed = false;
    for &(target, value) in pointers {
        match target {
            PointerTarget::LightColor(idx) if idx == light_idx => {
                light.color = value.truncate().max(Vec3::ZERO);
            }
            PointerTarget::LightIntensity(idx) if idx == light_idx => {
                light.intensity = value.x.max(0.0);
            }
            PointerTarget::LightRange(idx) if idx == light_idx => {
                light.distance = (value.x > 0.0 && light.kind != LightKind::Directional).then_some(value.x);
            }
            PointerTarget::LightInnerCone(idx) if idx == light_idx => {
                inner = Some(value.x.max(0.0));
                spot_changed = true;
            }
            PointerTarget::LightOuterCone(idx) if idx == light_idx => {
                outer = Some(value.x.max(0.0));
                spot_changed = true;
            }
            _ => {}
        }
    }
    if spot_changed && matches!(light.kind, LightKind::Spot { .. }) {
        let outer_rad = outer.unwrap_or(std::f32::consts::FRAC_PI_4);
        let inner_rad = inner.unwrap_or(0.0);
        light.penumbra = Some(if outer_rad > 0.0 { (1.0 - inner_rad / outer_rad).clamp(0.0, 1.0) } else { 0.0 });
        light.kind = LightKind::Spot { cone_degrees: outer_rad.to_degrees().clamp(1.0, 89.0) };
    }
}

fn apply_camera_pointers(camera: &mut Camera, cam_idx: usize, pointers: &[(PointerTarget, Vec4)]) {
    let mut new_near: Option<f32> = None;
    let mut new_far: Option<f32> = None;
    for &(target, value) in pointers {
        match target {
            PointerTarget::CameraFov(idx) if idx == cam_idx => {
                let deg = value.x.to_degrees();
                if deg.is_finite() && deg > 0.0 && deg < 180.0 {
                    camera.fov_y_degrees = deg;
                }
            }
            PointerTarget::CameraAspectRatio(idx) if idx == cam_idx => {
                if value.x.is_finite() && value.x > 0.0 {
                    camera.aspect_ratio = Some(value.x);
                }
            }
            PointerTarget::CameraNear(idx) if idx == cam_idx => {
                new_near = Some(value.x);
            }
            PointerTarget::CameraFar(idx) if idx == cam_idx => {
                new_far = Some(value.x);
            }
            PointerTarget::CameraOrthoXmag(idx) if idx == cam_idx => {
                let width = 2.0 * value.x.abs();
                if width.is_finite() && width > 0.0 {
                    camera.ortho_width = Some(width);
                }
            }
            PointerTarget::CameraOrthoYmag(idx) if idx == cam_idx => {
                let height = 2.0 * value.x.abs();
                if height.is_finite() && height > 0.0 {
                    camera.ortho_height = Some(height);
                }
            }
            _ => {}
        }
    }
    if new_near.is_some() || new_far.is_some() {
        let near = new_near.unwrap_or(camera.near);
        let far = new_far.unwrap_or(camera.far);
        let near_valid = if camera.ortho_height.is_some() {
            near.is_finite() && near >= 0.0
        } else {
            near.is_finite() && near > 0.0
        };
        if near_valid && far.is_finite() && far > near {
            camera.near = near;
            camera.far = far;
        }
    }
}

impl MorphTargets {
    #[cfg(test)]
    pub(crate) fn apply_tangents(&self, base: &[Vec3], weights: &[f32]) -> Vec<Vec3> {
        let vertices = base.len();
        let mut out = base.to_vec();
        if self.tangents.is_empty() || vertices == 0 {
            return out;
        }
        for (target, &weight) in self.tangents.chunks_exact(vertices).zip(weights) {
            if weight == 0.0 {
                continue;
            }
            for (tangent, &delta) in out.iter_mut().zip(target) {
                *tangent += weight * delta;
            }
        }
        for tangent in &mut out {
            *tangent = tangent.normalize_or(Vec3::X);
        }
        out
    }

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

fn with_indices(mesh: Arc<Mesh>, indices: &[u32]) -> Arc<Mesh> {
    let mut mesh = Arc::unwrap_or_clone(mesh);
    indices.clone_into(&mut mesh.indices);
    Arc::new(mesh)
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
