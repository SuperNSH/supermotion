use std::borrow::Cow;
use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::sync::Arc;

use base64::Engine as _;
use glam::{DVec3, EulerRot, Mat4, Quat, Vec2, Vec3, Vec4};
use serde_json::{Map, Value};

use crate::attach::flatten_children;
use crate::bake::{Bake, Track, TrackKind};
use crate::cache::{MeshKey, mesh_digest};
use crate::decal::Decal;
use crate::deform::{self, Deform, Lattice, Route, Streaks, Warp};
use crate::emitter::{Emitted, Emitter, Floor, MAX_EMITTED, Origin, Toward, Turbulence};
use crate::env_map::{EnvMap, MAX_PANELS, Panel};
use crate::error::{Error, Result};
use crate::extrude;
use crate::fur::{self, Fur};
use crate::geometry;
use crate::ik::{LookAt, Reach};
use crate::lut::Lut3D;
use crate::model::{Bind, ClipLayer, Cut, ModelAsset, Posing, Selector, unknown_name};
use crate::path;
use crate::procedural::{self, Kind, Procedural};
use crate::scene::{
    AlphaMode, Blending, Bloom, Camera, Dof, Environment, Fog, GodRays, Instance, LensBend, Light, LightKind,
    MAX_CLIP_PLANES, MAX_DOF_SAMPLES, MAX_GOBOS, MAX_IOR, MAX_PATH_BOUNCES, MAX_PATH_SAMPLES, MAX_POINT_ATTRIBUTES,
    MAX_SHADER_MAPS, MAX_SHADER_UNIFORMS, MIN_DOF_SAMPLES, MIN_IOR, Material, Mesh, MotionBlur, Object, Output,
    OutputColorSpace, PathTrace, PostFx, Scene, ShaderMaterial, ShaderUniformKind, ShadowMapType, Ssao, StencilFunc,
    StencilOp, StencilState, Texture, TextureFilter, TextureWrap, ToneMapping, check_clip_plane, check_contact_shadows,
    check_points, check_reflector, check_sprite, check_transform, rect_area_basis, srgb_color,
};
use crate::sdf::{
    self, DEFAULT_SDF_RESOLUTION, MAX_SDF_RESOLUTION, MIN_SDF_RESOLUTION, SdfColor, SdfColorZone, SdfNode, SdfOptions,
    TwistAxis,
};
use crate::skeleton::NodeLocal;
use crate::sky::Sky;
use crate::slice::{self, Fill, Tool};
use crate::surface_maps::{SurfaceMap, normal_from_height, texture_digest, variant_key};
use crate::text3d::{self, FontBook, Text3DOptions, TextAlign};
use crate::volume::{MAX_STEPS, Ramp, Volume, VolumeKind};
use crate::water::Water;

mod copies;

#[derive(Clone, Default)]
pub struct ModelPart {
    pub mesh: Arc<Mesh>,
    pub material: Material,
    pub matrix: Mat4,
    pub names: PartNames,
    pub bind: Option<Arc<Bind>>,
}

#[derive(Clone, Debug, Default)]
pub struct PartNames {
    pub material: Option<Arc<str>>,
    pub mesh: Option<Arc<str>>,
    pub node: Option<Arc<str>>,
}

impl PartNames {
    fn by_kind(&self) -> [(&'static str, Option<&str>); 3] {
        [("materials", self.material.as_deref()), ("meshes", self.mesh.as_deref()), ("nodes", self.node.as_deref())]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SvgEmbed {
    Scene { scene_json: String, width: u32, height: u32 },
    Image(String),
}

pub type KeyedOutline = (Arc<[Vec<Vec2>]>, Option<[u8; 32]>);

pub trait Assets {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>>;
    fn model_asset(&mut self, src: &str) -> Result<Option<Arc<ModelAsset>>> {
        let _ = src;
        Ok(None)
    }
    fn texture(&mut self, src: &str) -> Result<Arc<Texture>>;
    fn derived_texture(&mut self, _key: [u8; 32], build: &mut dyn FnMut() -> Result<Texture>) -> Result<Arc<Texture>> {
        build().map(Arc::new)
    }
    fn variant_texture(&mut self, _key: [u8; 32], build: &mut dyn FnMut() -> Result<Texture>) -> Result<Arc<Texture>> {
        build().map(Arc::new)
    }
    fn env_map(&mut self, src: &str) -> Result<Arc<EnvMap>> {
        let bytes =
            std::fs::read(src).map_err(|error| Error::new(format!("reading environment map {src}: {error}")))?;
        EnvMap::load(&bytes).map(Arc::new)
    }
    fn generated_env_map(&mut self, _key: &str, build: &mut dyn FnMut() -> Result<EnvMap>) -> Result<Arc<EnvMap>> {
        build().map(Arc::new)
    }
    fn lut(&mut self, src: &str) -> Result<Arc<Lut3D>> {
        let bytes = std::fs::read(src).map_err(|error| Error::new(format!("post lut: reading {src}: {error}")))?;
        Lut3D::from_bytes(&bytes).map(Arc::new)
    }
    fn font(&mut self, src: &str) -> Result<Vec<u8>> {
        std::fs::read(src).map_err(|error| Error::new(format!("reading font {src}: {error}")))
    }
    fn outline(&mut self, id: &str) -> Result<Arc<[Vec<Vec2>]>> {
        Err(Error::new(format!("the outline {id} was not stored")))
    }
    fn outline_with_key(&mut self, id: &str) -> Result<KeyedOutline> {
        self.outline(id).map(|contours| (contours, None))
    }
    fn stored(&mut self, id: &str) -> Result<Arc<[f64]>> {
        Err(Error::new(format!("the list {id} was not stored")))
    }
    fn stored_digest(&mut self, _id: &str) -> Option<[u8; 32]> {
        None
    }
    fn cached_mesh(&mut self, _key: &MeshKey) -> Option<Arc<Mesh>> {
        None
    }
    fn mesh(&mut self, _key: MeshKey, build: &mut dyn FnMut() -> Result<Mesh>) -> Result<Arc<Mesh>> {
        build().map(Arc::new)
    }
    fn svg_texture(
        &mut self,
        _svg: &str,
        _width: u32,
        _height: u32,
        _embeds: &[(String, SvgEmbed)],
    ) -> Result<Arc<Texture>> {
        Err(Error::new("SVG textures require a rasterizer"))
    }
    fn scene_texture(&mut self, _scene_json: &str, _width: u32, _height: u32) -> Result<Arc<Texture>> {
        Err(Error::new("nested 3D scene textures require a scene renderer"))
    }
    fn canvas_texture(&mut self, _name: &str, _width: u32, _height: u32, _linear: bool) -> Result<Arc<Texture>> {
        Err(Error::new("canvasTexture requires the Super Motion renderer"))
    }
    fn bake(&mut self, key: &str) -> Result<Arc<Bake>> {
        Err(Error::new(format!("the bake {key} was not stored")))
    }
}

pub fn parse_scene(json: &str, assets: &mut dyn Assets) -> Result<Scene> {
    let mut root: Value =
        serde_json::from_str(json).map_err(|error| Error::new(format!("a scene is not JSON: {error}")))?;
    flatten_children(&mut root, assets)?;
    let root = object(&root, "scene").map_err(scene_error)?;
    let camera = field(root, "camera", "scene").and_then(|value| camera(value, assets)).map_err(scene_error)?;
    let background = background(root.get("background")).map_err(scene_error)?;
    let (environment, env_map) = environment(root.get("environment"), assets).map_err(scene_error)?;
    if background.environment && env_map.is_none() {
        return Err(scene_error(Error::new(
            "background \"environment\" needs environment: { src }, { sky } or { panels }",
        )));
    }
    let mut scene = Scene {
        camera,
        layout_height: match root.get("layoutHeight") {
            None | Some(Value::Null) => None,
            value => Some(positive(value, "layoutHeight").map_err(scene_error)?),
        },
        background: background.color,
        environment,
        env_map,
        background_environment: background.environment,
        env_intensity: match root.get("envIntensity") {
            None | Some(Value::Null) => 1.0,
            value => positive_or_zero(value, "envIntensity").map_err(scene_error)?,
        },
        env_rotation: match root.get("envRotation") {
            None | Some(Value::Null) => 0.0,
            value => number(value, "envRotation").map_err(scene_error)?,
        },
        background_rotation: match root.get("backgroundRotation") {
            None | Some(Value::Null) => None,
            value => Some(number(value, "backgroundRotation").map_err(scene_error)?),
        },
        background_blurriness: unit_or(root.get("backgroundBlurriness"), "backgroundBlurriness", 0.0)
            .map_err(scene_error)?,
        shadows: flag(root.get("shadows"), "shadows", false).map_err(scene_error)?,
        shadow_map_type: shadow_map_type(root.get("shadowMapType")).map_err(scene_error)?,
        antialias: antialias(root.get("antialias")).map_err(scene_error)?,
        tone_mapping: tone_mapping(root.get("toneMapping")).map_err(scene_error)?,
        output_color_space: output_color_space(root.get("outputColorSpace")).map_err(scene_error)?,
        clip_planes: clip_planes(root.get("clipPlanes"), "scene clipPlanes").map_err(scene_error)?,
        exposure: match root.get("exposure") {
            None | Some(Value::Null) => 1.0,
            value => positive(value, "exposure").map_err(scene_error)?,
        },
        fog: fog(root.get("fog")).map_err(scene_error)?,
        bloom: bloom(root.get("bloom")).map_err(scene_error)?,
        ssao: ssao(root.get("ssao")).map_err(scene_error)?,
        dof: dof(root.get("dof")).map_err(scene_error)?,
        god_rays: god_rays(root.get("godRays")).map_err(scene_error)?,
        lens: lens(root.get("lens")).map_err(scene_error)?,
        post: post(root.get("post"), assets).map_err(scene_error)?,
        motion_blur: motion_blur(root.get("motionBlur")).map_err(scene_error)?,
        output: output(root.get("output")).map_err(scene_error)?,
        outputs: outputs(root.get("outputs")).map_err(scene_error)?,
        path: quality(root.get("quality")).map_err(scene_error)?,
        ..Scene::default()
    };
    scene.check_sky()?;
    if let Some(dof) = &scene.dof {
        dof.check()?;
    }
    if let Some(lens) = &scene.lens {
        lens.check()?;
    }
    let mut audiences = Vec::new();
    if let Some(lights) = root.get("lights").and_then(Value::as_array) {
        for value in lights {
            let light_error = |error: Error| Error::new(format!("Light: {}", error.message()));
            let mut parsed = light(value)
                .and_then(|light| with_gobo(light, value, assets, &mut scene.gobos))
                .map_err(light_error)?;
            let audience = light_audience(value).map_err(light_error)?;
            if audience.is_some() && parsed.kind == LightKind::Ambient {
                parsed.kind = LightKind::Hemisphere { ground_color: parsed.color };
            }
            scene.lights.push(parsed);
            audiences.push(audience);
        }
    }
    if audiences.iter().any(Option::is_some) && scene.traced_path().is_some_and(|path| path.caustics) {
        return Err(path::caustics_with_masked_light());
    }
    let mut grouped = Vec::new();
    bend_lights(root, &mut scene.lights, assets).map_err(|error| Error::new(format!("Light: {}", error.message())))?;
    if let Some(objects) = root.get("objects").and_then(Value::as_array) {
        scene.objects.reserve(objects.len());
        for (index, value) in objects.iter().enumerate() {
            let fields = object(value, "object")?;
            if fields.get("kind").and_then(Value::as_str) == Some("lightProbe") {
                let (sh, intensity) =
                    light_probe(fields).map_err(|error| Error::new(format!("LightProbe: {}", error.message())))?;
                let dst = scene.light_probe_sh.get_or_insert([Vec3::ZERO; 9]);
                for (acc, coeff) in dst.iter_mut().zip(sh) {
                    *acc += coeff * intensity;
                }
                scene.light_probe_intensity = 1.0;
                continue;
            }
            let start = scene.objects.len();
            match copies::of(fields) {
                Some(instances) => {
                    let id = object_id(value).map_err(scene_error)?;
                    copies::draw(fields, instances, id, assets, &mut scene.objects, &mut scene.object_ids)
                        .map_err(|error| Error::new(format!("{}: {}", component_of(fields), error.message())))?;
                }
                None => drawables(value, index, assets, &mut scene.objects)?,
            }
            if scene.traced_path().is_some() {
                path::check_objects(&scene.objects[start..], Some(component_of(fields)))?;
            }
            let id = object_id(value).map_err(scene_error)?;
            scene.object_ids.resize(scene.objects.len(), id);
            let groups = group_names(fields.get("lightGroup"), "lightGroup")
                .map_err(|error| Error::new(format!("{}: {}", component_of(fields), error.message())))?;
            grouped.push((start..scene.objects.len(), groups.unwrap_or_default()));
            if let Some(Object::Volume(volume)) = scene.objects.get(start)
                && let Some((light, audience)) = fire_light(fields, volume)
                    .map_err(|error| Error::new(format!("{}: {}", component_of(fields), error.message())))?
            {
                audiences.resize_with(scene.lights.len(), || None);
                scene.lights.push(light);
                audiences.push(audience);
            }
            model_lights(value, assets, &mut scene.lights)
                .map_err(|error| Error::new(format!("Mesh: {}", error.message())))?;
        }
    }
    if audiences.iter().any(Option::is_some) {
        for (drawn, groups) in grouped {
            let mask = light_mask(&scene.lights, &audiences, &groups);
            for object in &mut scene.objects[drawn] {
                if let Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } = object {
                    material.set_light_mask(mask);
                }
            }
        }
    }
    Ok(scene)
}

struct Audience<'a> {
    names: Vec<&'a str>,
    except: bool,
}

fn group_names<'a>(value: Option<&'a Value>, what: &str) -> Result<Option<Vec<&'a str>>> {
    let name = |value: &'a Value| {
        value
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| Error::new(format!("{what} must be a name or a list of names")))
    };
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(list)) => list.iter().map(name).collect::<Result<_>>().map(Some),
        Some(value) => Ok(Some(vec![name(value)?])),
    }
}

fn light_audience(value: &Value) -> Result<Option<Audience<'_>>> {
    let fields = object(value, "light")?;
    let only = group_names(fields.get("only"), "only")?;
    let except = group_names(fields.get("except"), "except")?;
    match (only, except) {
        (Some(_), Some(_)) => Err(Error::new("give only or except, not both")),
        (Some(names), None) => Ok(Some(Audience { names, except: false })),
        (None, Some(names)) => Ok(Some(Audience { names, except: true })),
        (None, None) => Ok(None),
    }
}

fn fire_light<'a>(fields: &'a Map<String, Value>, volume: &Volume) -> Result<Option<(Light, Option<Audience<'a>>)>> {
    let value = match fields.get("light") {
        None | Some(Value::Null | Value::Bool(false)) => return Ok(None),
        Some(value) => value,
    };
    if volume.kind != VolumeKind::Fire {
        return Err(Error::new("light is for fire"));
    }
    let (scale, cast_shadow, audience) = match value {
        Value::Bool(_) => (1.0, false, None),
        Value::Number(_) => (positive_or_zero(Some(value), "light")?, false, None),
        Value::Object(options) => (
            match options.get("intensity").filter(|value| !value.is_null()) {
                Some(value) => positive_or_zero(Some(value), "light intensity")?,
                None => 1.0,
            },
            flag(options.get("castShadow"), "light castShadow", false)?,
            light_audience(value)?,
        ),
        _ => return Err(Error::new("light must be true, false, a number or an object")),
    };
    Ok(volume
        .lamp()
        .filter(|_| scale > 0.0)
        .map(|lamp| (Light { intensity: lamp.intensity * scale, cast_shadow, ..lamp }, audience)))
}

fn light_mask(lights: &[Light], audiences: &[Option<Audience>], groups: &[&str]) -> u128 {
    let misses = |audience: &Audience| audience.names.iter().any(|name| groups.contains(name)) == audience.except;
    lights
        .iter()
        .zip(audiences)
        .filter(|(light, _)| light.kind != LightKind::Ambient)
        .zip(0u32..)
        .filter(|((_, audience), _)| audience.as_ref().is_some_and(misses))
        .fold(u128::MAX, |mask, (_, slot)| mask & !1u128.checked_shl(slot).unwrap_or(0))
}

fn scene_error(error: Error) -> Error {
    Error::new(format!("Scene3D: {}", error.message()))
}

fn model_lights(value: &Value, assets: &mut dyn Assets, out: &mut Vec<Light>) -> Result<()> {
    let fields = object(value, "object")?;
    let scale = match fields.get("lights").filter(|_| fields.get("kind").is_some_and(|kind| kind == "model")) {
        None | Some(Value::Null | Value::Bool(false)) => return Ok(()),
        Some(Value::Bool(true)) => 1.0,
        value => positive_or_zero(value, "lights")?,
    };
    let src = text(fields.get("src"), "model src")?;
    let Some(matrix) = baked_placement(fields, assets)? else { return Ok(()) };
    let request = ModelRequest::read(fields, matrix)?.with_baked(fields, assets)?;
    for mut light in hierarchy(src, assets)?.posed_lights(&request.posing(), matrix)? {
        light.intensity *= scale;
        out.push(light);
    }
    Ok(())
}

pub(crate) struct ModelRequest<'a> {
    layers: Vec<ClipLayer<'a>>,
    baked: Vec<NodeLocal>,
    nodes: Vec<(String, Mat4)>,
    morphs: Vec<(String, f32)>,
    variant: Option<Selector<'a>>,
    reach: Vec<Reach>,
    look_at: Vec<LookAt>,
    floor: Option<f32>,
    placement: Mat4,
    cut: Option<Cut>,
}

impl<'a> ModelRequest<'a> {
    pub(crate) fn read(fields: &'a Map<String, Value>, matrix: Mat4) -> Result<Self> {
        let time = fields.get("animationTime").filter(|value| !value.is_null());
        let clip = selector(fields.get("animation"), "model animation", "clip")?;
        let mut layers = match fields.get("animations").filter(|value| !value.is_null()) {
            None => Vec::new(),
            Some(Value::Array(layers)) => layers.iter().map(clip_layer).collect::<Result<_>>()?,
            Some(value) => return Err(Error::new(format!("model animations must be a list, not {value}"))),
        };
        if clip.is_some() && !layers.is_empty() {
            return Err(Error::new("model animation and animations cannot both be set"));
        }
        let time = time.map(|time| number(Some(time), "model animationTime")).transpose()?;
        let looping = flag(fields.get("animationLoop"), "model animationLoop", true)?;
        if let Some(clip) = clip {
            let time = time.ok_or_else(|| Error::new("model animation needs animationTime"))?;
            layers.push(ClipLayer::new(clip, time, looping));
        }
        let reach = parse_reach(fields.get("reach"))?;
        let look_at = parse_look_at(fields.get("lookAt"))?;
        let floor = fields.get("floor").filter(|value| !value.is_null());
        let floor = floor.map(|floor| number(Some(floor), "model floor")).transpose()?;
        if floor.is_some() && reach.is_empty() {
            return Err(Error::new("model floor needs reach"));
        }
        let solved = !reach.is_empty() || !look_at.is_empty();
        if solved && fields.get("instances").is_some_and(|value| !value.is_null()) {
            return Err(Error::new("model reach and lookAt cannot be used with instances"));
        }
        let placement = if solved { matrix } else { Mat4::IDENTITY };
        Ok(Self {
            layers,
            baked: Vec::new(),
            nodes: parse_node_overrides(fields.get("nodeOverrides"))?,
            morphs: parse_morph_weights(fields.get("morphWeights"))?,
            variant: selector(fields.get("variant"), "model variant", "variant")?,
            reach,
            look_at,
            floor,
            placement,
            cut: Cut::read(fields)?,
        })
    }

    pub(crate) fn with_baked(mut self, fields: &Map<String, Value>, assets: &mut dyn Assets) -> Result<Self> {
        let Some(value) = fields.get("nodes").filter(|value| !value.is_null()) else { return Ok(self) };
        let poses = BakedPoses::read(object(value, "nodes")?, assets)?;
        let track = poses.track(TrackKind::Pose)?;
        if track.names.is_empty() {
            return Err(Error::new(format!("track \"{}\" does not name the nodes it moves", track.name)));
        }
        let named = (0u32..).zip(&track.names);
        self.baked = named
            .filter_map(|(item, name)| {
                let pose = poses.bake.pose(track, item, poses.at)?;
                let (position, rotation) = (Vec3::from_array(pose.position), Quat::from_array(pose.rotation));
                Some(NodeLocal { name: name.clone(), position, rotation })
            })
            .collect();
        Ok(self)
    }

    pub(crate) fn posing(&self) -> Posing<'_> {
        Posing {
            layers: &self.layers,
            baked: &self.baked,
            nodes: &self.nodes,
            morphs: &self.morphs,
            variant: self.variant,
            reach: &self.reach,
            look_at: &self.look_at,
            floor: self.floor,
            placement: self.placement,
            cut: self.cut.as_ref(),
        }
    }

    fn parts(&self, src: &str, assets: &mut dyn Assets) -> Result<Arc<Vec<ModelPart>>> {
        let solved = !self.reach.is_empty() || !self.look_at.is_empty();
        let still = self.layers.is_empty() && self.baked.is_empty() && self.morphs.is_empty() && !solved;
        let held = still && self.variant.is_none() && self.cut.is_none();
        if held && self.nodes.is_empty() {
            return assets.model(src);
        }
        if let Some(asset) = assets.model_asset(src)? {
            return asset.pose(&self.posing()).map(Arc::new);
        }
        if !held {
            return Err(without_hierarchy(src));
        }
        let mut parts = (*assets.model(src)?).clone();
        for (key, transform) in &self.nodes {
            let count = parts.len();
            let part = key.parse::<usize>().ok().and_then(|index| parts.get_mut(index)).ok_or_else(|| {
                unknown_name(&format!("model nodeOverrides: the model has no node \"{key}\""), &[], count)
            })?;
            part.matrix *= *transform;
        }
        Ok(Arc::new(parts))
    }

    fn rest(&self, src: &str, assets: &mut dyn Assets) -> Result<Arc<Vec<ModelPart>>> {
        if self.cut.is_none() {
            return assets.model(src);
        }
        let posing = Posing { cut: self.cut.as_ref(), ..Posing::default() };
        hierarchy(src, assets)?.pose(&posing).map(Arc::new)
    }
}

impl Cut {
    pub fn read(fields: &Map<String, Value>) -> Result<Option<Self>> {
        let hide = node_names(fields.get("hide"), "model hide")?.filter(|nodes| !nodes.is_empty());
        let only = node_names(fields.get("only"), "model only")?;
        match (hide, only) {
            (Some(_), Some(_)) => Err(Error::new("model hide and only cannot both be set")),
            (Some(nodes), None) => Ok(Some(Self { only: false, nodes })),
            (None, Some(nodes)) => Ok(Some(Self { only: true, nodes })),
            (None, None) => Ok(None),
        }
    }
}

fn node_names(value: Option<&Value>, what: &str) -> Result<Option<Vec<String>>> {
    let Some(value) = value.filter(|value| !value.is_null()) else { return Ok(None) };
    let list = value.as_array().ok_or_else(|| Error::new(format!("{what} must be a list of node names")))?;
    let names = list.iter().map(|name| text(Some(name), what).map(str::to_owned));
    let mut names = names.collect::<Result<Vec<String>>>()?;
    names.sort_unstable();
    names.dedup();
    Ok(Some(names))
}

pub(crate) fn hierarchy(src: &str, assets: &mut dyn Assets) -> Result<Arc<ModelAsset>> {
    assets.model_asset(src)?.ok_or_else(|| without_hierarchy(src))
}

fn without_hierarchy(src: &str) -> Error {
    Error::new(format!("the model {src} was loaded without its hierarchy"))
}

fn selector<'a>(value: Option<&'a Value>, what: &str, kind: &str) -> Result<Option<Selector<'a>>> {
    match value.filter(|value| !value.is_null()) {
        None => Ok(None),
        Some(Value::String(name)) => Ok(Some(Selector::Name(name))),
        Some(value) => match value.as_u64().and_then(|index| usize::try_from(index).ok()) {
            Some(index) => Ok(Some(Selector::Index(index))),
            None => Err(Error::new(format!("{what} must be a {kind} name or index, not {value}"))),
        },
    }
}

fn clip_layer(value: &Value) -> Result<ClipLayer<'_>> {
    let fields = object(value, "model animations entry")?;
    let clip = selector(fields.get("clip"), "model animations clip", "clip")?
        .ok_or_else(|| Error::new("model animations clip is required"))?;
    let time = number(fields.get("time"), "model animations time")?;
    let time_scale = match fields.get("timeScale").filter(|value| !value.is_null()) {
        Some(value) => number(Some(value), "model animations timeScale")?,
        None => 1.0,
    };
    let mut layer = ClipLayer::new(clip, time * time_scale, flag(fields.get("loop"), "model animations loop", true)?);
    if let Some(weight) = fields.get("weight").filter(|value| !value.is_null()) {
        layer.weight = positive_or_zero(Some(weight), "model animations weight")?;
    }
    layer.additive = flag(fields.get("additive"), "model animations additive", false)?;
    Ok(layer)
}

const MAX_EDGE_SEGMENTS: usize = 16_384;

fn component_of(fields: &Map<String, Value>) -> &str {
    let kind_name = fields.get("kind").and_then(Value::as_str);
    fields.get("component").and_then(Value::as_str).unwrap_or(match kind_name {
        Some("points") => "Points3D",
        Some("emitter") => "Emitter3D",
        Some("sprite") => "Sprite3D",
        Some("reflector") => "Reflector3D",
        Some("contactShadows") => "ContactShadows3D",
        Some("volume") => "Volume3D",
        Some("edges") => "Edges3D",
        Some("line") => "Line3D",
        Some("lineSegments") => "LineSegments3D",
        _ => "Mesh",
    })
}

fn drawables(value: &Value, index: usize, assets: &mut dyn Assets, out: &mut Vec<Object>) -> Result<()> {
    let fields = object(value, "object")?;
    let component = component_of(fields);
    let fail = |error: Error| Error::new(format!("{component}: {}", error.message()));
    let cast = flag(fields.get("castShadow"), "castShadow", true).map_err(fail)?;
    let receive = flag(fields.get("receiveShadow"), "receiveShadow", true).map_err(fail)?;
    let start = out.len();
    shapes(fields, component, index, assets, out)?;
    bend_objects(fields, &mut out[start..], assets).map_err(fail)?;
    cut_objects(fields, start, assets, out).map_err(fail)?;
    for object in &mut out[start..] {
        match object {
            Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } => {
                material.cast_shadow &= cast;
                material.receive_shadow &= receive;
            }
            Object::Line { .. }
            | Object::LineSegments { .. }
            | Object::Points { .. }
            | Object::Sprite { .. }
            | Object::Reflector { .. }
            | Object::ContactShadows { .. }
            | Object::Volume(_) => {}
        }
    }
    Ok(())
}

const MAX_DEFORM_STEPS: usize = 8;
const MAX_LATTICE_SIDE: u32 = 5;
const MAX_CUT_TOOLS: usize = 32;

fn given<'a>(fields: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    fields.get(key).filter(|value| !value.is_null())
}

fn check_bends(object: &Object) -> Result<()> {
    match object {
        Object::Mesh { .. } | Object::Line { .. } | Object::LineSegments { .. } | Object::Points { .. } => Ok(()),
        Object::InstancedMesh { .. } => Err(Error::new("deform does not work with instances")),
        Object::Sprite { .. } => Err(Error::new("deform does not work on a Sprite3D")),
        Object::Volume(_) => Err(Error::new("deform does not work on a Volume3D")),
        Object::Reflector { .. } => Err(Error::new("deform does not work on a Reflector3D")),
        Object::ContactShadows { .. } => Err(Error::new("deform does not work on ContactShadows3D")),
    }
}

fn bend_objects(fields: &Map<String, Value>, objects: &mut [Object], assets: &mut dyn Assets) -> Result<()> {
    let Some(value) = given(fields, "deform").filter(|_| !objects.is_empty()) else { return Ok(()) };
    objects.iter().try_for_each(check_bends)?;
    let warps = parse_warps(value, objects, assets)?;
    if warps.is_empty() {
        return Ok(());
    }
    for object in objects {
        match object {
            Object::Mesh { mesh, matrix, .. } => {
                let (rest, matrix) = (mesh.clone(), *matrix);
                let key = MeshKey::hashed("deform", deform::digest(&rest, &matrix, &warps));
                *mesh = assets.mesh(key, &mut || {
                    let bent = deform::deform(&rest, &matrix, &warps);
                    bent.check().map(|()| bent)
                })?;
            }
            Object::Line { points, matrix, .. } | Object::Points { positions: points, matrix, .. } => {
                let route = Route::new(matrix, &warps);
                points.iter_mut().for_each(|at| *at = route.place(*at));
            }
            Object::LineSegments { segments, matrix, .. } => {
                let route = Route::new(matrix, &warps);
                segments.iter_mut().flatten().for_each(|at| *at = route.place(*at));
            }
            Object::InstancedMesh { .. }
            | Object::Sprite { .. }
            | Object::Reflector { .. }
            | Object::ContactShadows { .. }
            | Object::Volume(_) => {}
        }
    }
    Ok(())
}

fn bend_lights(root: &Map<String, Value>, lights: &mut [Light], assets: &mut dyn Assets) -> Result<()> {
    let Some(values) = root.get("lights").and_then(Value::as_array) else { return Ok(()) };
    for (light, value) in lights.iter_mut().zip(values) {
        let Some(value) = value.get("deform").filter(|value| !value.is_null()) else { continue };
        let warps = parse_warps(value, &[], assets)?;
        let route = Route::new(&Mat4::IDENTITY, &warps);
        light.position = route.place(light.position);
        light.target = route.place(light.target);
    }
    Ok(())
}

fn parse_warps(value: &Value, objects: &[Object], assets: &mut dyn Assets) -> Result<Vec<Warp>> {
    let groups = value.as_array().ok_or_else(|| Error::new("deform must be an array"))?;
    let mut warps = Vec::with_capacity(groups.len());
    for group in groups {
        let group = object(group, "deform")?;
        let frame = matrix(group.get("matrix"))?;
        check_transform(&frame)?;
        let values = group.get("steps").and_then(Value::as_array);
        let values = values.ok_or_else(|| Error::new("deform steps must be an array"))?;
        if values.len() > MAX_DEFORM_STEPS {
            return Err(Error::new(format!("deform takes at most {MAX_DEFORM_STEPS} steps, not {}", values.len())));
        }
        let mut steps = Vec::with_capacity(values.len());
        for value in values {
            steps.push(parse_deform(value, &frame, objects, assets)?);
        }
        warps.push(Warp { matrix: frame, steps });
    }
    Ok(deform::moving(warps))
}

fn direction(value: Option<&Value>, what: &str) -> Result<DVec3> {
    let way = vec3(value, what)?.as_dvec3();
    way.try_normalize().ok_or_else(|| Error::new(format!("{what} needs a direction, not [0, 0, 0]")))
}

fn parse_deform(value: &Value, frame: &Mat4, objects: &[Object], assets: &mut dyn Assets) -> Result<Deform> {
    let fields = object(value, "deform step")?;
    let kind = text(fields.get("kind"), "deform step kind")?;
    let place = |key: &str| vec3(fields.get(key), &format!("{kind} {key}")).map(|at| at.as_dvec3());
    let way = |key: &str| direction(fields.get(key), &format!("{kind} {key}"));
    let any = |key: &str| number(fields.get(key), &format!("{kind} {key}")).map(f64::from);
    let above_zero = |key: &str| positive(fields.get(key), &format!("{kind} {key}")).map(f64::from);
    Ok(match kind {
        "bend" => {
            let (along, wanted) = (way("along")?, way("toward")?);
            let toward = wanted - along * wanted.dot(along);
            if toward.length() < 1e-6 {
                return Err(Error::new("bend toward must point away from the line of along"));
            }
            let (radians, length) = (any("angle")?.to_radians(), above_zero("length")?);
            Deform::Bend { at: place("at")?, along, toward: toward.normalize(), radians, length }
        }
        "dent" => Deform::Dent { at: place("at")?, radius: above_zero("radius")?, push: place("push")? },
        "squash" => Deform::Squash { at: place("at")?, axis: way("axis")?, amount: above_zero("amount")? },
        "smear" => {
            let streaks = match given(fields, "ragged") {
                None => None,
                Some(value) => {
                    let ragged = object(value, "smear ragged")?;
                    Some(Streaks {
                        width: positive(ragged.get("width"), "smear ragged width")?.into(),
                        seed: u32_range(ragged.get("seed"), "smear ragged seed", 0, u32::MAX)?,
                    })
                }
            };
            let amount = positive_or_zero(fields.get("amount"), "smear amount")?.into();
            Deform::Smear { at: place("at")?, along: way("along")?, amount, streaks }
        }
        "wave" => Deform::Wave {
            at: place("at")?,
            radius: positive_or_zero(fields.get("radius"), "wave radius")?.into(),
            width: above_zero("width")?,
            height: any("height")?,
        },
        "twist" => {
            Deform::Twist { at: place("at")?, axis: way("axis")?, radians_per_unit: any("perUnit")?.to_radians() }
        }
        "lattice" => Deform::Lattice(parse_lattice(fields)?),
        "cage" => Deform::Lattice(parse_cage(fields, frame, objects, assets)?),
        other => return Err(Error::new(format!("unknown deform step \"{other}\""))),
    })
}

fn box_corners(value: &Value, what: &str) -> Result<[DVec3; 2]> {
    let corners = value.as_array().filter(|corners| corners.len() == 2);
    let corners = corners.ok_or_else(|| Error::new(format!("{what} must be [low, high]")))?;
    let (low, high) = (vec3(corners.first(), what)?.as_dvec3(), vec3(corners.last(), what)?.as_dvec3());
    if low.cmpgt(high).any() {
        return Err(Error::new(format!("{what} must be [low, high], with every low below its high")));
    }
    Ok([low, high])
}

fn parse_lattice(fields: &Map<String, Value>) -> Result<Lattice> {
    let corners = given(fields, "box").ok_or_else(|| Error::new("lattice needs a box"))?;
    let [low, high] = box_corners(corners, "lattice box")?;
    let values = fields.get("sides").and_then(Value::as_array).filter(|sides| sides.len() == 3);
    let values = values.ok_or_else(|| Error::new("lattice sides must be three whole numbers"))?;
    let mut sides = [0; 3];
    for (side, value) in sides.iter_mut().zip(values) {
        *side = u32_range(Some(value), "lattice points on a side", 2, MAX_LATTICE_SIDE)? as usize;
    }
    let points: Vec<DVec3> =
        points(fields.get("points"), "lattice points")?.into_iter().map(|at| at.as_dvec3()).collect();
    let needed: usize = sides.iter().product();
    if points.len() != needed {
        return Err(Error::new(format!("a lattice of {sides:?} needs {needed} points, not {}", points.len())));
    }
    Ok(Lattice { low, high, sides, points })
}

fn parse_cage(
    fields: &Map<String, Value>,
    frame: &Mat4,
    objects: &[Object],
    assets: &mut dyn Assets,
) -> Result<Lattice> {
    let baked = BakedPoses::read(object(field(fields, "baked", "a cage")?, "cage baked")?, assets)?;
    let track = baked.track(TrackKind::Points)?;
    let sides = deform::grid_sides(&baked_points(&baked, track, 0.0)).ok_or_else(|| {
        Error::new(format!("a cage needs a jelly: the points of track \"{}\" do not fill a box", baked.name))
    })?;
    let [low, high] = match given(fields, "box") {
        Some(value) => box_corners(value, "cage box")?,
        None => box_around(objects, frame).ok_or_else(|| Error::new("a cage needs a box here"))?,
    };
    let points = baked_points(&baked, track, baked.at).into_iter().map(|at| at.as_dvec3()).collect();
    Ok(Lattice { low, high, sides, points })
}

fn box_around(objects: &[Object], frame: &Mat4) -> Option<[DVec3; 2]> {
    let into = frame.as_dmat4().inverse();
    let mut found: Option<[DVec3; 2]> = None;
    for object in objects {
        let Object::Mesh { mesh, matrix, .. } = object else { continue };
        let into = into * matrix.as_dmat4();
        for at in &mesh.positions {
            let at = into.transform_point3(at.as_dvec3());
            found = Some(found.map_or([at, at], |[low, high]| [low.min(at), high.max(at)]));
        }
    }
    found
}

fn cut_objects(
    fields: &Map<String, Value>,
    start: usize,
    assets: &mut dyn Assets,
    out: &mut Vec<Object>,
) -> Result<()> {
    let Some(value) = given(fields, "cut") else { return Ok(()) };
    let request = object(value, "cut")?;
    if given(fields, "instances").is_some() {
        return Err(Error::new("cut does not work with instances"));
    }
    let mut tools = Vec::new();
    if let Some(away) = given(request, "away") {
        let away = away.as_array().ok_or_else(|| Error::new("cut away must be an array of tools"))?;
        if away.len() > MAX_CUT_TOOLS {
            return Err(Error::new(format!("cut takes at most {MAX_CUT_TOOLS} tools, not {}", away.len())));
        }
        for tool in away {
            tools.push(Tool { planes: parse_tool(tool)?, keep: false });
        }
    }
    if let Some(keep) = given(request, "keep") {
        tools.push(Tool { planes: parse_tool(keep)?, keep: true });
    }
    let thickness = match given(request, "thickness") {
        None => 0.0,
        value => positive_or_zero(value, "cut thickness")?,
    };
    let inside_scale = match given(request, "insideScale") {
        None => 1.0,
        value => positive(value, "cut insideScale")?,
    };
    let close = flag(request.get("fill"), "cut fill", false)?;
    let in_world = match given(request, "space") {
        None => false,
        value => match text(value, "cut space")? {
            "object" => false,
            "world" => true,
            other => {
                return Err(Error::new(format!("cut space must be \"object\" or \"world\", not \"{other}\"")));
            }
        },
    };
    let inside = match given(request, "inside") {
        None => None,
        value => Some(material(value, assets)?),
    };
    if tools.is_empty() && thickness == 0.0 {
        return Ok(());
    }
    let origin = match given(fields, "origin") {
        None => baked_placement(fields, assets)?,
        value => Some(matrix(value)?),
    };
    let Some(origin) = origin else { return Ok(()) };
    check_transform(&origin)?;
    let mut body = Vec::new();
    let mut overlays = Vec::new();
    for object in out.split_off(start) {
        let Object::Mesh { mesh, matrix, material } = object else {
            return Err(Error::new("cut works on meshes only"));
        };
        if material.shader.as_ref().is_some_and(|shader| shader.vertex_wgsl.is_some()) {
            return Err(Error::new("cut does not work on a material with a vertex shader"));
        }
        check_transform(&matrix)?;
        if mesh.laid_on.is_empty() && !material.fur {
            body.push((mesh, matrix, material));
        } else {
            overlays.push((mesh, matrix, material));
        }
    }
    if body.len() > 1 {
        for (mesh, matrix, _) in &mut body {
            let local = slice::into_object(&origin, matrix, mesh);
            if local != Mat4::IDENTITY {
                let normals = glam::Mat3::from_mat4(local).inverse().transpose();
                let mesh = Arc::make_mut(mesh);
                for at in &mut mesh.positions {
                    *at = local.transform_point3(*at);
                }
                for normal in &mut mesh.normals {
                    *normal = (normals * *normal).normalize_or(*normal);
                }
                if local.determinant() < 0.0 {
                    for face in mesh.indices.as_chunks_mut::<3>().0 {
                        face.swap(1, 2);
                    }
                }
            }
            *matrix = origin;
        }
    }
    let groups = std::iter::once(body).chain(overlays.into_iter().map(|part| vec![part]));
    for parts in groups {
        let Some((first, matrix, material)) = parts.first() else { continue };
        let matrix = *matrix;
        let into_tools = if in_world { matrix } else { slice::into_object(&origin, &matrix, first) };
        let tools: Vec<Tool> = tools.iter().map(|tool| tool.moved(&into_tools)).collect();
        let fill = (first.laid_on.is_empty() && !material.fur).then(|| Fill {
            thickness: thickness * 3.0 / slice::stretch(&into_tools).element_sum(),
            close,
            repeats: slice::stretch(&matrix) / inside_scale,
        });
        let meshes: Vec<_> = parts.iter().map(|(mesh, _, _)| mesh.as_ref()).collect();
        let digest = slice::digest(&meshes, &tools, fill.as_ref());
        let mut made: Option<slice::Cut> = None;
        let mut build = || slice::cut(&meshes, &tools, fill.as_ref());
        let mut skins = Vec::with_capacity(parts.len());
        for index in 0..parts.len() {
            let mut key = blake3::Hasher::new();
            key.update(&digest);
            key.update(&(index as u64).to_le_bytes());
            skins.push(assets.mesh(MeshKey::hashed("cut-skin", *key.finalize().as_bytes()), &mut || {
                let cut = made.get_or_insert_with(&mut build);
                Ok(std::mem::take(&mut cut.skins[index]))
            })?);
        }
        let caps = assets.mesh(MeshKey::hashed("cut-caps", digest), &mut || {
            let cut = made.get_or_insert_with(&mut build);
            Ok(std::mem::take(&mut cut.caps))
        })?;
        let face_material = inside.clone().unwrap_or_else(|| untextured(material));
        for (skin, (_, _, material)) in skins.into_iter().zip(parts) {
            if skin.triangle_count() > 0 {
                out.push(Object::Mesh { mesh: skin, matrix, material });
            }
        }
        if caps.triangle_count() > 0 {
            out.push(Object::Mesh { mesh: caps, matrix, material: face_material });
        }
    }
    Ok(())
}

fn untextured(material: &Material) -> Material {
    let mut plain = material.clone();
    if plain.emissive_map.take().is_some() {
        plain.emissive = Vec3::ZERO;
    }
    if plain.roughness_map.take().is_some() && plain.metalness_from_roughness {
        plain.metalness = 0.0;
        plain.metalness_from_roughness = false;
    }
    plain.texture = None;
    plain.surface_maps = None;
    plain.normal_map = None;
    plain.ao_map = None;
    plain.triplanar = None;
    plain.set_alpha_map(None);
    plain.set_light_map(None);
    plain
}

fn parse_tool(value: &Value) -> Result<Vec<Vec4>> {
    let fields = object(value, "a cut tool")?;
    let kind = text(fields.get("kind"), "cut tool kind")?;
    let planes = match kind {
        "planes" => {
            let planes = fields.get("planes").and_then(Value::as_array);
            let planes = planes.ok_or_else(|| Error::new("planes must be an array of [nx, ny, nz, d]"))?;
            planes.iter().map(tool_plane).collect::<Result<Vec<_>>>()?
        }
        "ball" => {
            slice::ball(vec3(fields.get("center"), "ball center")?, positive(fields.get("radius"), "ball radius")?)
        }
        "cylinder" => {
            let (from, to) = (vec3(fields.get("from"), "cylinder from")?, vec3(fields.get("to"), "cylinder to")?);
            slice::cylinder(from, to, positive(fields.get("radius"), "cylinder radius")?)
                .ok_or_else(|| Error::new("a cylinder needs two different ends"))?
        }
        "block" => {
            let size = vec3(fields.get("size"), "block size")?;
            if size.min_element() <= 0.0 {
                return Err(Error::new(format!("block size must be above 0 on every side, not {size}")));
            }
            let matrix = matrix(fields.get("matrix"))?;
            check_transform(&matrix)?;
            slice::block(size, &matrix)
        }
        "wedge" => {
            let (from, to) = (number(fields.get("from"), "wedge from")?, number(fields.get("to"), "wedge to")?);
            if !(to > from && to - from <= 180.0) {
                return Err(Error::new(format!(
                    "a wedge opens by more than 0 and at most 180 degrees, not from {from} to {to}"
                )));
            }
            let axis = match text(fields.get("axis"), "wedge axis")? {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                other => return Err(Error::new(format!("wedge axis must be x, y or z, not \"{other}\""))),
            };
            slice::wedge(from.into(), to.into(), axis, vec3(fields.get("at"), "wedge at")?)
        }
        other => return Err(Error::new(format!("unknown cut tool \"{other}\""))),
    };
    if !slice::has_volume(&planes) {
        return Err(Error::new(format!("a cut tool has no volume: nothing is inside these {kind}")));
    }
    Ok(planes)
}

fn tool_plane(value: &Value) -> Result<Vec4> {
    let values = numbers(Some(value), "a cut plane")?;
    let &[x, y, z, d] = values.as_slice() else {
        return Err(Error::new(format!("a cut plane needs four numbers, not {}", values.len())));
    };
    let length = Vec3::new(x, y, z).length();
    if length < 1e-9 {
        return Err(Error::new("a cut plane needs a direction, not [0, 0, 0]"));
    }
    Ok(-Vec4::new(x, y, z, d) / length)
}

const MAX_SUBDIVIDE: u32 = 4;
const MAX_SUBDIVIDED_TRIANGLES: usize = 500_000;

fn subdivision(fields: &Map<String, Value>) -> Result<u32> {
    let Some(value) = fields.get("subdivide").filter(|value| !value.is_null()) else { return Ok(0) };
    value
        .as_u64()
        .and_then(|levels| u32::try_from(levels).ok())
        .filter(|&levels| levels <= MAX_SUBDIVIDE)
        .ok_or_else(|| Error::new(format!("subdivide must be a whole number from 0 to {MAX_SUBDIVIDE}, not {value}")))
}

fn check_subdivided(triangles: usize, levels: u32) -> Result<()> {
    let total = triangles.saturating_mul(4usize.pow(levels));
    if total <= MAX_SUBDIVIDED_TRIANGLES {
        return Ok(());
    }
    Err(Error::new(format!("subdivide {levels} would make {total} triangles; the limit is {MAX_SUBDIVIDED_TRIANGLES}")))
}

fn subdivided(mesh: &Mesh, bind: Option<&Bind>, levels: u32, assets: &mut dyn Assets) -> Result<Arc<Mesh>> {
    let shape = bind.map(Bind::topology);
    let mut hasher = blake3::Hasher::new();
    hasher.update(&levels.to_le_bytes());
    for count in [mesh.positions.len(), mesh.uvs.len(), mesh.uvs1.len(), mesh.colors.len()] {
        hasher.update(&(count as u64).to_le_bytes());
    }
    let floats = (mesh.positions.iter().flat_map(|held| held.to_array()))
        .chain(mesh.uvs.iter().chain(&mesh.uvs1).flat_map(|held| held.to_array()))
        .chain(mesh.colors.iter().flat_map(|held| held.to_array()));
    for value in floats {
        hasher.update(&value.to_bits().to_le_bytes());
    }
    for index in &mesh.indices {
        hasher.update(&index.to_le_bytes());
    }
    if let Some(shape) = shape {
        for held in [&shape.indices, &shape.at, &shape.first] {
            hasher.update(&(held.len() as u64).to_le_bytes());
            held.iter().for_each(|value| {
                hasher.update(&value.to_le_bytes());
            });
        }
    }
    let key = MeshKey::hashed("subdivide", *hasher.finalize().as_bytes());
    assets.mesh(key, &mut || {
        Ok(match bind.and_then(|bind| bind.subdivision_plan(levels)) {
            Some(plan) => plan.apply(mesh),
            None => geometry::subdivide(mesh, shape, levels),
        })
    })
}

fn subdivided_parts(parts: &[ModelPart], levels: u32, assets: &mut dyn Assets) -> Result<Arc<Vec<ModelPart>>> {
    check_subdivided(parts.iter().map(|part| part.mesh.triangle_count()).sum(), levels)?;
    let smooth = |part: &ModelPart| {
        if part.mesh.positions.is_empty() {
            return Ok(part.clone());
        }
        Ok(ModelPart { mesh: subdivided(&part.mesh, part.bind.as_deref(), levels, assets)?, ..part.clone() })
    };
    parts.iter().map(smooth).collect::<Result<_>>().map(Arc::new)
}

fn push_mesh_object(
    mesh: Arc<Mesh>,
    matrix: Mat4,
    material: Material,
    fields: &Map<String, Value>,
    assets: &mut dyn Assets,
    out: &mut Vec<Object>,
) -> Result<()> {
    check_projection(&mesh, &material)?;
    match fields.get("instances").filter(|v| !v.is_null()) {
        None => {
            out.push(Object::Mesh { mesh, matrix, material });
        }
        Some(value) => {
            let instances = parse_instances(value, assets)?;
            if !instances.is_empty() {
                out.push(Object::InstancedMesh { mesh, matrix, material, instances });
            }
        }
    }
    Ok(())
}

fn check_projection(mesh: &Mesh, material: &Material) -> Result<()> {
    let bumped = material.triplanar.is_some() && material.normal_map.is_some();
    if bumped && mesh.uvs.windows(2).all(|pair| pair[0] == pair[1]) {
        return Err(Error::new(
            "material bumpMap and normalMap follow UVs, which this mesh has none of; triplanar projects only map, roughnessMap and metalRoughMap",
        ));
    }
    Ok(())
}

fn parse_fur(value: &Value) -> Result<Fur> {
    let fields = object(value, "fur")?;
    let known = ["length", "density", "shells", "seed"];
    if let Some(name) = fields.keys().find(|name| !known.contains(&name.as_str())) {
        return Err(Error::new(format!("fur takes length, density, shells and seed, not \"{name}\"")));
    }
    let whole = |name: &str, fallback: u32, min: u32, max: u32| {
        let value = fields.get(name).filter(|value| !value.is_null());
        value.map_or(Ok(fallback), |value| u32_range(Some(value), &format!("fur {name}"), min, max))
    };
    Ok(Fur {
        length: positive(fields.get("length"), "fur length")?,
        density: whole("density", 64, 1, fur::MAX_DENSITY)?,
        shells: whole("shells", 24, 1, fur::MAX_SHELLS)?,
        seed: whole("seed", 0, 0, u32::MAX)?,
    })
}

fn push_fur(first: usize, fields: &Map<String, Value>, assets: &mut dyn Assets, out: &mut Vec<Object>) -> Result<()> {
    let Some(value) = fields.get("fur").filter(|value| !value.is_null()) else {
        return Ok(());
    };
    let fur = parse_fur(value)?;
    let bases = out[first..].to_vec();
    let end = out.len();
    for mut object in bases {
        let (Object::Mesh { mesh, material, .. } | Object::InstancedMesh { mesh, material, .. }) = &mut object else {
            continue;
        };
        if material.is_transparent() || matches!(material.alpha_mode, AlphaMode::Mask { .. }) {
            return Err(Error::new("fur needs an opaque material"));
        }
        for (name, present) in [
            ("shader", material.shader.is_some()),
            ("matcap", material.matcap.is_some()),
            ("triplanar projection", material.triplanar.is_some()),
            ("wireframe", material.wireframe),
            ("shadowCatcher", material.shadow_catcher.is_some()),
        ] {
            if present {
                return Err(Error::new(format!("fur cannot be combined with {name}")));
            }
        }
        let map = material.texture.clone();
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"fur");
        hasher.update(&fur.density.to_le_bytes());
        hasher.update(&fur.seed.to_le_bytes());
        if let Some(map) = &map {
            hasher.update(&texture_digest(map, "fur", 0.0));
        }
        let coat = assets.derived_texture(*hasher.finalize().as_bytes(), &mut || fur.coat(map.as_deref()))?;
        material.texture = Some(coat);
        material.cast_shadow = false;
        material.fur = true;
        let (base, color) = (mesh.clone(), material.color);
        for level in 1..=fur.shells {
            let height = level as f32 / fur.shells as f32;
            let shell = Arc::new(fur.shell(&base, level)?);
            let mut layer = object.clone();
            if let Object::Mesh { mesh, material, .. } | Object::InstancedMesh { mesh, material, .. } = &mut layer {
                *mesh = shell;
                material.color = (color.truncate() * (0.5 + 0.5 * height)).extend(color.w);
                material.alpha_mode = AlphaMode::Mask { cutoff: height - 0.5 / fur.shells as f32 };
            }
            out.push(layer);
        }
    }
    for object in &mut out[first..end] {
        if let Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } = object {
            material.color = (material.color.truncate() * 0.5).extend(material.color.w);
        }
    }
    Ok(())
}

const MAX_DECALS: usize = 16;
const DECAL_LIFT: f32 = 0.001;

struct Surface<'a> {
    rest: (&'a Mesh, Mat4),
    posed: (&'a Mesh, Mat4),
    material: &'a Material,
}

fn furred(mesh: &Mesh, length: f32) -> Cow<'_, Mesh> {
    if length == 0.0 {
        return Cow::Borrowed(mesh);
    }
    let positions = mesh.positions.iter().zip(&mesh.normals).map(|(&at, &normal)| at + normal * length).collect();
    Cow::Owned(Mesh { positions, normals: mesh.normals.clone(), ..Mesh::default() })
}

fn push_decals(
    surfaces: &[Surface<'_>],
    matrix: Mat4,
    part: Mat4,
    fields: &Map<String, Value>,
    assets: &mut dyn Assets,
    out: &mut Vec<Object>,
) -> Result<()> {
    let Some(value) = fields.get("decals").filter(|value| !value.is_null()) else {
        return Ok(());
    };
    let list = value.as_array().ok_or_else(|| Error::new("decals must be a list"))?;
    if list.len() > MAX_DECALS {
        return Err(Error::new(format!("decals takes at most {MAX_DECALS}, not {}", list.len())));
    }
    let hair = match fields.get("fur").filter(|value| !value.is_null()) {
        Some(value) => parse_fur(value)?.length,
        None => 0.0,
    };
    let tips: Vec<_> = surfaces.iter().map(|surface| furred(surface.posed.0, hair)).collect();
    for (index, value) in list.iter().enumerate() {
        let entry = object(value, "decals entry")?;
        let size = vec3(entry.get("size"), "decal size")?;
        if size.min_element() <= 0.0 {
            return Err(Error::new(format!("decal size must be above 0, not {size}")));
        }
        let decal = Decal { matrix: placement(entry)?, size };
        check_transform(&decal.matrix)?;
        let map = decal_map(entry.get("map"), assets)?;
        let lift = DECAL_LIFT * size.x.max(size.y) * (1.0 + index as f32 / 4.0);
        let mut mesh = Mesh::default();
        let mut under = None;
        for (surface, tips) in surfaces.iter().zip(&tips) {
            let before = mesh.indices.len();
            decal.lay(surface.rest, (tips, surface.posed.1), lift, &mut mesh)?;
            if mesh.indices.len() > before {
                under.get_or_insert(surface.material);
            }
        }
        if let Some(under) = under {
            if under.shader.as_ref().is_some_and(|shader| shader.vertex_wgsl.is_some()) {
                return Err(Error::new("decals cannot follow a shaderMaterial that has vertexWgsl"));
            }
            let fades = matches!(under.alpha_mode, AlphaMode::Auto | AlphaMode::Blend);
            let material = Material {
                color: Vec3::ONE.extend(if fades { under.color.w } else { 1.0 }),
                texture: Some(map),
                roughness: under.roughness,
                metalness: under.metalness,
                unlit: under.unlit,
                clip_plane: under.clip_plane,
                receive_shadow: under.receive_shadow,
                cast_shadow: false,
                ..Material::default()
            };
            let first = out.len();
            push_mesh_object(Arc::new(mesh), matrix, material, fields, assets, out)?;
            let mut see_through = under.is_transparent();
            if let Some(Object::InstancedMesh { instances, .. }) = out.get_mut(first) {
                for instance in instances {
                    instance.color = Vec3::ONE.extend(instance.color.w);
                    instance.matrix = part * instance.matrix * part.inverse();
                    see_through |= instance.color.w < 1.0;
                }
            }
            if let Some(Object::Mesh { mesh, .. } | Object::InstancedMesh { mesh, .. }) = out.get_mut(first)
                && !see_through
            {
                Arc::make_mut(mesh).laid_on.clear();
            }
        }
    }
    Ok(())
}

fn decal_map(value: Option<&Value>, assets: &mut dyn Assets) -> Result<Arc<Texture>> {
    let map = texture_field(value, "decal map", false, assets)?.ok_or_else(|| Error::new("decal map is required"))?;
    if value.and_then(|value| value.get("wrap")).is_some_and(|wrap| !wrap.is_null()) {
        return Ok(map);
    }
    let key = texture_digest(&map, "decal", 0.0);
    assets.derived_texture(key, &mut || {
        let clamp = TextureWrap::ClampToEdge;
        Ok((*map).clone().with_sampler(clamp, clamp, map.filter))
    })
}

fn shapes(
    fields: &Map<String, Value>,
    component: &str,
    index: usize,
    assets: &mut dyn Assets,
    out: &mut Vec<Object>,
) -> Result<()> {
    let fail = |error: Error| Error::new(format!("{component}: {}", error.message()));
    let Some(matrix) = baked_placement(fields, assets).map_err(fail)? else { return Ok(()) };
    check_transform(&matrix).map_err(fail)?;
    let kind = text(fields.get("kind"), "object kind").map_err(fail)?;
    if !matches!(kind, "mesh" | "model") && fields.get("decals").is_some_and(|value| !value.is_null()) {
        return Err(fail(Error::new("decals work on a Mesh only")));
    }
    let levels = subdivision(fields).map_err(fail)?;
    if !matches!(kind, "mesh" | "model") && levels > 0 {
        return Err(fail(Error::new("subdivide works on a Mesh only")));
    }
    if !matches!(kind, "mesh" | "model") && fields.get("fur").is_some_and(|value| !value.is_null()) {
        return Err(fail(Error::new("fur works on a Mesh only")));
    }
    match kind {
        "mesh" => {
            let geometry_name = text(fields.get("geometry"), "geometry").map_err(fail)?;
            let mut mesh = with_primitive_args(fields, &fail, |args| {
                let key = MeshKey::primitive(geometry_name, args);
                assets.mesh(key, &mut || geometry::primitive(geometry_name, args)).map_err(fail)
            })?;
            if let Some(colors_val) = fields.get("colors").filter(|v| !v.is_null()) {
                let colors = rgba_list(colors_val, "mesh colors").map_err(fail)?;
                let mut cloned = (*mesh).clone();
                cloned.colors = colors;
                cloned.check().map_err(fail)?;
                mesh = Arc::new(cloned);
            }
            if levels > 0 {
                check_subdivided(mesh.triangle_count(), levels).map_err(fail)?;
                mesh = subdivided(&mesh, None, levels, assets).map_err(fail)?;
            }
            let mat = material(fields.get("material"), assets).map_err(fail)?;
            let first = out.len();
            push_mesh_object(mesh.clone(), matrix, mat.clone(), fields, assets, out).map_err(fail)?;
            push_fur(first, fields, assets, out).map_err(fail)?;
            let still = Surface { rest: (&mesh, Mat4::IDENTITY), posed: (&mesh, Mat4::IDENTITY), material: &mat };
            push_decals(&[still], matrix, Mat4::IDENTITY, fields, assets, out).map_err(fail)
        }
        "custom" => {
            let mesh = if let Some(key) = custom_mesh_stored_key(fields, assets) {
                if let Some(mesh) = assets.cached_mesh(&key) {
                    mesh
                } else {
                    let mut parsed = parse_custom_mesh(fields, assets).map_err(fail)?;
                    assets.mesh(key, &mut || Ok(std::mem::take(&mut parsed))).map_err(fail)?
                }
            } else {
                let mut parsed = parse_custom_mesh(fields, assets).map_err(fail)?;
                let key = MeshKey::hashed("custom", mesh_digest(&parsed));
                assets.mesh(key, &mut || Ok(std::mem::take(&mut parsed))).map_err(fail)?
            };
            let mat = material(fields.get("material"), assets).map_err(fail)?;
            push_mesh_object(mesh, matrix, mat, fields, assets, out).map_err(fail)
        }
        "lathe" => {
            let pts = points2(fields.get("points"), "lathe points").map_err(fail)?;
            let segments = match fields.get("segments").filter(|v| !v.is_null()) {
                Some(v) => u32_range(Some(v), "lathe segments", 3, 512).map_err(fail)?,
                None => 32,
            };
            let phi_start = match fields.get("phiStart").filter(|v| !v.is_null()) {
                Some(v) => number(Some(v), "lathe phiStart").map_err(fail)?,
                None => 0.0,
            };
            let phi_length = match fields.get("phiLength").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "lathe phiLength").map_err(fail)?,
                None => TAU,
            };
            let colors = match fields.get("colors").filter(|v| !v.is_null()) {
                Some(v) => Some(rgba_list(v, "lathe colors").map_err(fail)?),
                None => None,
            };
            let mut hasher = blake3::Hasher::new();
            hasher.update(&(pts.len() as u64).to_le_bytes());
            for p in &pts {
                hasher.update(&p.x.to_bits().to_le_bytes());
                hasher.update(&p.y.to_bits().to_le_bytes());
            }
            hasher.update(&segments.to_le_bytes());
            hasher.update(&phi_start.to_bits().to_le_bytes());
            hasher.update(&phi_length.to_bits().to_le_bytes());
            if let Some(c) = &colors {
                hasher.update(&(c.len() as u64).to_le_bytes());
                for v in c {
                    for f in v.to_array() {
                        hasher.update(&f.to_bits().to_le_bytes());
                    }
                }
            }
            let key = MeshKey::hashed("lathe", *hasher.finalize().as_bytes());
            let mesh = assets
                .mesh(key, &mut || geometry::lathe_mesh(&pts, segments, phi_start, phi_length, colors.as_deref()))
                .map_err(fail)?;
            let mat = material(fields.get("material"), assets).map_err(fail)?;
            push_mesh_object(mesh, matrix, mat, fields, assets, out).map_err(fail)
        }
        "ring" => {
            let inner = match fields.get("innerRadius").filter(|v| !v.is_null()) {
                Some(v) => positive_or_zero(Some(v), "ring innerRadius").map_err(fail)?,
                None => 0.5,
            };
            let outer = match fields.get("outerRadius").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "ring outerRadius").map_err(fail)?,
                None => 1.0,
            };
            let segments = match fields.get("segments").filter(|v| !v.is_null()) {
                Some(v) => u32_range(Some(v), "ring segments", 3, 512).map_err(fail)?,
                None => 32,
            };
            let args = [inner, outer, segments as f32];
            let key = MeshKey::primitive("ring", &args);
            let mesh = assets.mesh(key, &mut || geometry::ring(inner, outer, segments)).map_err(fail)?;
            let mat = material(fields.get("material"), assets).map_err(fail)?;
            push_mesh_object(mesh, matrix, mat, fields, assets, out).map_err(fail)
        }
        "polygon" => {
            let pts = points2(fields.get("points"), "polygon points").map_err(fail)?;
            let mut hasher = blake3::Hasher::new();
            hasher.update(&(pts.len() as u64).to_le_bytes());
            for p in &pts {
                hasher.update(&p.x.to_bits().to_le_bytes());
                hasher.update(&p.y.to_bits().to_le_bytes());
            }
            let key = MeshKey::hashed("polygon", *hasher.finalize().as_bytes());
            let mesh = assets.mesh(key, &mut || geometry::polygon(&pts)).map_err(fail)?;
            let mat = material(fields.get("material"), assets).map_err(fail)?;
            push_mesh_object(mesh, matrix, mat, fields, assets, out).map_err(fail)
        }
        "tube" => {
            let path = points3_any(fields.get("path"), "tube path").map_err(fail)?;
            let radii = match fields.get("radius") {
                value @ Some(Value::Array(_)) => numbers(value, "tube radius").map_err(fail)?,
                value => vec![positive(value, "tube radius").map_err(fail)?],
            };
            let draw = draw_range(fields.get("draw")).map_err(fail)?;
            let caps = flag(fields.get("caps"), "tube caps", false).map_err(fail)?;
            let tubular = match fields.get("tubularSegments").filter(|v| !v.is_null()) {
                Some(v) => Some(u32_range(Some(v), "tube tubularSegments", 1, 2048).map_err(fail)?),
                None => None,
            };
            let radial = match fields.get("radialSegments").filter(|v| !v.is_null()) {
                Some(v) => u32_range(Some(v), "tube radialSegments", 3, 256).map_err(fail)?,
                None => 16,
            };
            let closed = flag(fields.get("closed"), "tube closed", false).map_err(fail)?;
            let mut hasher = blake3::Hasher::new();
            hasher.update(&(path.len() as u64).to_le_bytes());
            for p in &path {
                for f in p.to_array() {
                    hasher.update(&f.to_bits().to_le_bytes());
                }
            }
            hasher.update(&(radii.len() as u64).to_le_bytes());
            for f in radii.iter().chain(&draw) {
                hasher.update(&f.to_bits().to_le_bytes());
            }
            hasher.update(&[u8::from(caps)]);
            hasher.update(&tubular.unwrap_or(0).to_le_bytes());
            hasher.update(&radial.to_le_bytes());
            hasher.update(&[u8::from(closed)]);
            let key = MeshKey::hashed("tube", *hasher.finalize().as_bytes());
            let mesh = assets
                .mesh(key, &mut || geometry::tube(&path, &radii, draw, caps, tubular, radial, closed))
                .map_err(fail)?;
            if mesh.indices.is_empty() {
                return Ok(());
            }
            let mat = material(fields.get("material"), assets).map_err(fail)?;
            push_mesh_object(mesh, matrix, mat, fields, assets, out).map_err(fail)
        }
        "fluid" => {
            let mesh = fluid_mesh(fields, assets).map_err(fail)?;
            if mesh.indices.is_empty() {
                return Ok(());
            }
            let mat = material(fields.get("material"), assets).map_err(fail)?;
            push_mesh_object(mesh, matrix, mat, fields, assets, out).map_err(fail)
        }
        "water" => {
            let water = parse_water(fields).map_err(fail)?;
            let mut material = material(fields.get("material"), assets).map_err(fail)?;
            let colour = material.color.truncate();
            if water.foam > 0.0 {
                material.color = Vec3::ONE.extend(material.color.w);
            }
            let key = MeshKey::hashed("water", water.digest(colour));
            let mesh = assets.mesh(key, &mut || Ok(water.mesh(colour))).map_err(fail)?;
            push_mesh_object(mesh, matrix, material, fields, assets, out).map_err(fail)
        }
        "model" => {
            let src = text(fields.get("src"), "model src").map_err(fail)?;
            let request = ModelRequest::read(fields, matrix).map_err(fail)?;
            let request = request.with_baked(fields, assets).map_err(fail)?;
            let mut posed = request.parts(src, assets).map_err(fail)?;
            if levels > 0 {
                posed = subdivided_parts(&posed, levels, assets).map_err(fail)?;
            }
            let override_material = match fields.get("material") {
                None | Some(Value::Null) => None,
                Some(_) => Some(material(fields.get("material"), assets).map_err(fail)?),
            };
            let mut materials: Vec<Material> =
                posed.iter().map(|part| override_material.clone().unwrap_or_else(|| part.material.clone())).collect();
            apply_material_overrides(fields.get("materialOverrides"), &posed, &mut materials, assets).map_err(fail)?;
            let instances = match fields.get("instances").filter(|v| !v.is_null()) {
                Some(value) => Some(parse_instances(value, assets).map_err(fail)?),
                None => None,
            };
            out.reserve(posed.len());
            let first = out.len();
            for (part, material) in posed.iter().zip(&materials) {
                if request.cut.is_some() && part.mesh.indices.is_empty() {
                    continue;
                }
                check_projection(&part.mesh, material).map_err(fail)?;
                let material = material.clone();
                let (mesh, matrix) = (part.mesh.clone(), matrix * part.matrix);
                match &instances {
                    None => out.push(Object::Mesh { mesh, matrix, material }),
                    Some(list) if list.is_empty() => {}
                    Some(list) => {
                        out.push(Object::InstancedMesh { mesh, matrix, material, instances: list.clone() });
                    }
                }
            }
            push_fur(first, fields, assets, out).map_err(fail)?;
            if fields.get("decals").is_some_and(|value| !value.is_null()) {
                let mut rest = request.rest(src, assets).map_err(fail)?;
                if levels > 0 {
                    rest = subdivided_parts(&rest, levels, assets).map_err(fail)?;
                }
                let surfaces: Vec<Surface<'_>> = rest
                    .iter()
                    .zip(posed.iter())
                    .zip(&materials)
                    .map(|((rest, posed), material)| Surface {
                        rest: (&rest.mesh, rest.matrix),
                        posed: (&posed.mesh, posed.matrix),
                        material,
                    })
                    .collect();
                if instances.is_none() {
                    push_decals(&surfaces, matrix, Mat4::IDENTITY, fields, assets, out).map_err(fail)?;
                } else {
                    for surface in surfaces.iter().filter(|surface| surface.posed.1.determinant() != 0.0) {
                        let one = std::slice::from_ref(surface);
                        push_decals(one, matrix, surface.posed.1, fields, assets, out).map_err(fail)?;
                    }
                }
            }
            Ok(())
        }
        "extrude" => {
            let depth = positive(fields.get("depth"), "extrude depth").map_err(fail)?;
            let bevel_size = match fields.get("bevelSize").filter(|v| !v.is_null()) {
                Some(v) => positive_or_zero(Some(v), "extrude bevelSize").map_err(fail)?,
                None => 0.0,
            };
            let bevel_segments = match fields.get("bevelSegments").filter(|v| !v.is_null()) {
                Some(v) => u32_range(Some(v), "extrude bevelSegments", 0, 32).map_err(fail)?,
                None => {
                    if bevel_size > 0.0 {
                        3
                    } else {
                        0
                    }
                }
            };
            let (contours, contours_hash) = match fields.get("outline").filter(|value| !value.is_null()) {
                Some(id) => assets.outline_with_key(text(Some(id), "extrude outline").map_err(fail)?).map_err(fail)?,
                None => (outlines(fields.get("contours"), "extrude contours").map_err(fail)?.into(), None),
            };
            let mesh = extruded(&contours, contours_hash, depth, bevel_size, bevel_segments, assets).map_err(fail)?;
            let mat = material(fields.get("material"), assets).map_err(fail)?;
            push_mesh_object(mesh, matrix, mat, fields, assets, out).map_err(fail)
        }
        "sdf" => {
            let node = sdf_node(fields.get("node")).map_err(fail)?;
            let resolution = match fields.get("resolution").filter(|v| !v.is_null()) {
                Some(v) => {
                    u32_range(Some(v), "Sdf3D resolution", MIN_SDF_RESOLUTION, MAX_SDF_RESOLUTION).map_err(fail)?
                }
                None => DEFAULT_SDF_RESOLUTION,
            };
            let bounds = match fields.get("bounds").filter(|v| !v.is_null()) {
                Some(v) => {
                    let arr = v.as_array().ok_or_else(|| fail(Error::new("Sdf3D bounds must be [min, max]")))?;
                    if arr.len() != 2 {
                        return Err(fail(Error::new("Sdf3D bounds must be [min, max]")));
                    }
                    Some([
                        vec3(Some(&arr[0]), "Sdf3D bounds min").map_err(fail)?,
                        vec3(Some(&arr[1]), "Sdf3D bounds max").map_err(fail)?,
                    ])
                }
                None => None,
            };
            let options = SdfOptions { resolution, bounds };
            let key = MeshKey::hashed("sdf", node.digest(options));
            let mesh = assets.mesh(key, &mut || sdf::sdf_to_mesh(&node, options)).map_err(fail)?;
            let mat = material(fields.get("material"), assets).map_err(fail)?;
            push_mesh_object(mesh, matrix, mat, fields, assets, out).map_err(fail)
        }
        "surface" => {
            let columns = count(fields.get("columns"), "surface columns").map_err(fail)?;
            let rows = count(fields.get("rows"), "surface rows").map_err(fail)?;
            let points = match stored_numbers(fields.get("points"), "surface points", assets).map_err(fail)? {
                Some(values) => triples(&values, "surface points"),
                None => points(fields.get("points"), "surface points"),
            }
            .map_err(fail)?;
            let colors = match text(fields.get("colorBy"), "colorBy").map_err(fail)? {
                "none" => None,
                "height" => Some(height_colors(&points)),
                other => {
                    return Err(fail(Error::new(format!("colorBy must be \"none\" or \"height\", not \"{other}\""))));
                }
            };
            let mut material = material(fields.get("material"), assets).map_err(fail)?;
            material.double_sided = true;
            let mesh = geometry::surface(columns, rows, &points, colors).map_err(fail)?;
            out.push(Object::Mesh { mesh: Arc::new(mesh), matrix, material });
            Ok(())
        }
        "line" => {
            let points = points(fields.get("points"), "line points").map_err(fail)?;
            if points.len() < 2 {
                return Err(fail(Error::new("line points need at least two points")));
            }
            let width = positive(fields.get("width"), "line width").map_err(fail)?;
            let color = color4(fields.get("color"), "line color").map_err(fail)?;
            let draw = draw_range(fields.get("draw")).map_err(fail)?;
            let closed = flag(fields.get("closed"), "line closed", false).map_err(fail)?;
            let dash_size = match fields.get("dashSize").filter(|v| !v.is_null()) {
                Some(v) => positive_or_zero(Some(v), "line dashSize").map_err(fail)?,
                None => 0.0,
            };
            let gap_size = match fields.get("gapSize").filter(|v| !v.is_null()) {
                Some(v) => positive_or_zero(Some(v), "line gapSize").map_err(fail)?,
                None => 0.0,
            };
            let dash_scale = match fields.get("dashScale").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "line dashScale").map_err(fail)?,
                None => 1.0,
            };
            let dash_offset = match fields.get("dashOffset").filter(|v| !v.is_null()) {
                Some(v) => number(Some(v), "line dashOffset").map_err(fail)?,
                None => 0.0,
            };
            let colors = match fields.get("colors").filter(|v| !v.is_null()) {
                Some(v) => rgba_list(v, "line colors").map_err(fail)?,
                None => Vec::new(),
            };
            if !colors.is_empty() && colors.len() != points.len() {
                return Err(fail(Error::new(format!(
                    "colors length ({}) must match points length ({})",
                    colors.len(),
                    points.len()
                ))));
            }
            let (points, colors) = geometry::cut_polyline_with_colors(&points, &colors, draw).map_err(fail)?;
            if !points.is_empty() {
                out.push(Object::Line {
                    points,
                    width,
                    color,
                    matrix,
                    closed,
                    dash_size,
                    gap_size,
                    dash_scale,
                    dash_offset,
                    colors,
                });
            }
            Ok(())
        }
        "lineSegments" => {
            let segments = line_segments(fields.get("segments"), "lineSegments segments").map_err(fail)?;
            let width = match fields.get("width").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "lineSegments width").map_err(fail)?,
                None => 0.02,
            };
            let base_color = match fields.get("color").filter(|v| !v.is_null()) {
                Some(v) => color4(Some(v), "lineSegments color").map_err(fail)?,
                None => Vec4::ONE,
            };
            let opacity = match fields.get("opacity").filter(|v| !v.is_null()) {
                Some(v) => unit(Some(v), "lineSegments opacity").map_err(fail)?,
                None => 1.0,
            };
            let dash_size = match fields.get("dashSize").filter(|v| !v.is_null()) {
                Some(v) => positive_or_zero(Some(v), "lineSegments dashSize").map_err(fail)?,
                None => 0.0,
            };
            let gap_size = match fields.get("gapSize").filter(|v| !v.is_null()) {
                Some(v) => positive_or_zero(Some(v), "lineSegments gapSize").map_err(fail)?,
                None => 0.0,
            };
            let dash_scale = match fields.get("dashScale").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "lineSegments dashScale").map_err(fail)?,
                None => 1.0,
            };
            let dash_offset = match fields.get("dashOffset").filter(|v| !v.is_null()) {
                Some(v) => number(Some(v), "lineSegments dashOffset").map_err(fail)?,
                None => 0.0,
            };
            let colors = match fields.get("colors").filter(|v| !v.is_null()) {
                Some(v) => rgba_list(v, "lineSegments colors").map_err(fail)?,
                None => Vec::new(),
            };
            if !colors.is_empty() && colors.len() != segments.len() * 2 {
                return Err(fail(Error::new(format!(
                    "colors length ({}) must match points length ({})",
                    colors.len(),
                    segments.len() * 2
                ))));
            }
            let color = Vec4::new(base_color.x, base_color.y, base_color.z, base_color.w * opacity);
            if !segments.is_empty() {
                out.push(Object::LineSegments {
                    segments,
                    width,
                    color,
                    matrix,
                    dash_size,
                    gap_size,
                    dash_scale,
                    dash_offset,
                    colors,
                });
            }
            Ok(())
        }
        "points" => {
            let positions = positions(fields.get("positions"), "positions", assets).map_err(fail)?;
            let colors = colors_or_none(fields.get("colors"), "colors", assets).map_err(fail)?;
            let sizes = match fields.get("sizes").filter(|v| !v.is_null()) {
                Some(v) => match stored_numbers(Some(v), "sizes", assets).map_err(fail)? {
                    Some(sizes) => sizes,
                    None => numbers(Some(v), "sizes").map_err(fail)?,
                },
                None => Vec::new(),
            };
            let size = match fields.get("size").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "size").map_err(fail)?,
                None => 0.1,
            };
            let (color, size_attenuation, blending, texture) = billboard_appearance(fields, assets).map_err(fail)?;
            let attributes = match fields.get("attributes").filter(|v| !v.is_null()) {
                None => Vec::new(),
                Some(Value::Object(map)) => {
                    if map.len() > MAX_POINT_ATTRIBUTES {
                        return Err(fail(Error::new(format!(
                            "accepts at most {MAX_POINT_ATTRIBUTES} attributes, not {}",
                            map.len()
                        ))));
                    }
                    let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
                    sorted
                        .into_iter()
                        .map(|(name, value)| {
                            let vals = numbers(Some(value), &format!("attribute \"{name}\""))?;
                            Ok((name.to_owned(), vals))
                        })
                        .collect::<Result<Vec<_>>>()
                        .map_err(fail)?
                }
                Some(_) => return Err(fail(Error::new("attributes must be an object"))),
            };
            let shader = parse_shader_field(fields.get("shader"), assets, false).map_err(fail)?;
            let soft = soft_distance(fields, "soft").map_err(fail)?.unwrap_or(0.0);
            check_points(
                &positions,
                &[],
                &colors,
                &sizes,
                size,
                color,
                texture.as_deref(),
                &matrix,
                shader.as_ref(),
                &attributes,
                soft,
            )?;
            out.push(Object::Points {
                positions,
                tails: Vec::new(),
                colors,
                sizes,
                size,
                color,
                size_attenuation,
                blending,
                texture,
                matrix,
                shader: shader.map(Box::new),
                attributes,
                soft,
            });
            Ok(())
        }
        "emitter" => {
            let emitter = parse_emitter(fields).map_err(fail)?;
            emitter.check()?;
            let blending = billboard_blending(fields).map_err(fail)?;
            if emitter.streak && fields.get("map").is_some_and(|map| !map.is_null()) {
                return Err(fail(Error::new("map is for the disc shape")));
            }
            let texture = texture_field(fields.get("map"), "map", false, assets).map_err(fail)?;
            let Emitted { positions, tails, colors, sizes } = emitter.emit();
            out.push(Object::Points {
                positions,
                tails,
                colors,
                sizes,
                size: 1.0,
                color: Vec4::ONE,
                size_attenuation: true,
                blending,
                texture,
                matrix,
                shader: None,
                attributes: Vec::new(),
                soft: soft_distance(fields, "soft").map_err(fail)?.unwrap_or(0.0),
            });
            Ok(())
        }
        "sprite" => {
            let position = match fields.get("position").filter(|v| !v.is_null()) {
                Some(v) => vec3(Some(v), "position").map_err(fail)?,
                None => Vec3::ZERO,
            };
            let size = match fields.get("size").filter(|v| !v.is_null()) {
                Some(Value::Number(_)) => Vec2::splat(positive(fields.get("size"), "size").map_err(fail)?),
                Some(v) => {
                    let pair = vec2_pair(Some(v), "size").map_err(fail)?;
                    if !(pair.x > 0.0 && pair.y > 0.0) {
                        return Err(fail(Error::new(format!(
                            "size must be finite numbers above 0, not ({}, {})",
                            pair.x, pair.y
                        ))));
                    }
                    pair
                }
                None => Vec2::ONE,
            };
            let center = match fields.get("center").filter(|v| !v.is_null()) {
                Some(v) => vec2_pair(Some(v), "center").map_err(fail)?,
                None => Vec2::splat(0.5),
            };
            let rotation = match fields.get("rotation").filter(|v| !v.is_null()) {
                Some(v) => number(Some(v), "rotation").map_err(fail)?,
                None => 0.0,
            };
            let depth_test = flag(fields.get("depthTest"), "depthTest", true).map_err(fail)?;
            let axis_lock = match fields.get("axisLock").filter(|v| !v.is_null()) {
                None => false,
                Some(v) => match text(Some(v), "axisLock").map_err(fail)? {
                    "none" => false,
                    "y" => true,
                    other => {
                        return Err(fail(Error::new(format!("axisLock must be \"none\" or \"y\", not \"{other}\""))));
                    }
                },
            };
            let (color, size_attenuation, blending, texture) = billboard_appearance(fields, assets).map_err(fail)?;
            let soft = soft_distance(fields, "soft").map_err(fail)?.unwrap_or(0.0);
            check_sprite(position, size, center, rotation, color, texture.as_deref(), &matrix, soft)?;
            out.push(Object::Sprite {
                position,
                size,
                center,
                rotation,
                color,
                size_attenuation,
                blending,
                depth_test,
                axis_lock_y: axis_lock,
                texture,
                matrix,
                soft,
            });
            Ok(())
        }
        "reflector" => {
            let width = match fields.get("width").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "width").map_err(fail)?,
                None => 10.0,
            };
            let depth = match fields.get("depth").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "depth").map_err(fail)?,
                None => 10.0,
            };
            let color = match fields.get("color").filter(|v| !v.is_null()) {
                Some(v) => color3(Some(v), "color").map_err(fail)?,
                None => Vec3::ONE,
            };
            let reflectivity = unit_or(fields.get("reflectivity"), "reflectivity", 0.6).map_err(fail)?;
            let fresnel = unit_or(fields.get("fresnel"), "fresnel", 0.5).map_err(fail)?;
            let roughness = unit_or(fields.get("roughness"), "roughness", 0.0).map_err(fail)?;
            check_reflector(width, depth, color, reflectivity, fresnel, roughness, &matrix)?;
            out.push(Object::Reflector { width, depth, matrix, color, reflectivity, fresnel, roughness });
            Ok(())
        }
        "contactShadows" => {
            let or = |key: &str, default: f32| match fields.get(key).filter(|v| !v.is_null()) {
                Some(value) => number(Some(value), key).map_err(fail),
                None => Ok(default),
            };
            let (width, depth) = (or("width", 4.0)?, or("depth", 4.0)?);
            let (height, blur, opacity) = (or("height", 2.0)?, or("blur", 0.4)?, or("opacity", 0.4)?);
            let color = match fields.get("color").filter(|v| !v.is_null()) {
                Some(value) => color3(Some(value), "color").map_err(fail)?,
                None => Vec3::ZERO,
            };
            check_contact_shadows(width, depth, height, blur, opacity, color, &matrix)?;
            out.push(Object::ContactShadows { width, depth, matrix, height, blur, opacity, color });
            Ok(())
        }
        "volume" => {
            let or = |key: &str, default: f32| match fields.get(key).filter(|v| !v.is_null()) {
                Some(value) => number(Some(value), key).map_err(fail),
                None => Ok(default),
            };
            let kind = match text(fields.get("type"), "type").map_err(fail)? {
                "cloud" => VolumeKind::Cloud,
                "smoke" => VolumeKind::Smoke,
                "fire" => VolumeKind::Fire,
                other => return Err(fail(Error::new(format!("type must be cloud, smoke or fire, not \"{other}\"")))),
            };
            let defaults = Volume::default();
            let size = match fields.get("size").filter(|v| !v.is_null()) {
                Some(value) => vec3(Some(value), "size").map_err(fail)?,
                None => defaults.size,
            };
            let whole = |key: &str, default: u32, min: u32, max: u32| match fields.get(key).filter(|v| !v.is_null()) {
                Some(value) => u32_range(Some(value), key, min, max).map_err(fail),
                None => Ok(default),
            };
            let given = |key: &str| fields.get(key).filter(|v| !v.is_null());
            let is_fire = kind == VolumeKind::Fire;
            let albedo = match given("color") {
                Some(_) if is_fire => {
                    return Err(fail(Error::new("color is for cloud and smoke; fire takes colors")));
                }
                color @ Some(_) => color3(color, "color").map_err(fail)?,
                None => kind.albedo(),
            };
            let ramp = match given("colors") {
                Some(_) if !is_fire => return Err(fail(Error::new("colors is for fire"))),
                Some(value) => Some(fire_colors(value).map_err(fail)?),
                None => None,
            };
            if given("glow").is_some() && !is_fire {
                return Err(fail(Error::new("glow is for fire")));
            }
            let volume = Volume {
                kind,
                matrix,
                size,
                density: or("density", defaults.density)?,
                seed: whole("seed", defaults.seed, 0, u32::MAX)?,
                time: or("time", defaults.time)?,
                steps: whole("steps", defaults.steps, 1, MAX_STEPS)?,
                albedo,
                ramp,
                glow: or("glow", defaults.glow)?,
            };
            volume.check()?;
            out.push(Object::Volume(volume));
            Ok(())
        }
        "edges" => {
            let geometry_name = match fields.get("geometry").filter(|v| !v.is_null()) {
                Some(v) => Some(text(Some(v), "edges geometry").map_err(fail)?),
                None => None,
            };
            let src = match fields.get("src").filter(|v| !v.is_null()) {
                Some(v) => Some(text(Some(v), "edges src").map_err(fail)?),
                None => None,
            };
            if geometry_name.is_some() == src.is_some() {
                return Err(fail(Error::new("give exactly one of geometry or src")));
            }
            let threshold = match fields.get("threshold").filter(|v| !v.is_null()) {
                Some(v) => number(Some(v), "edges threshold").map_err(fail)?,
                None => 15.0,
            };
            if !(threshold.is_finite() && (0.0..=180.0).contains(&threshold)) {
                return Err(fail(Error::new(format!("threshold must be from 0 to 180, not {threshold}"))));
            }
            let width = match fields.get("width").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "edges width").map_err(fail)?,
                None => 0.02,
            };
            let base_color = match fields.get("color").filter(|v| !v.is_null()) {
                Some(v) => color4(Some(v), "edges color").map_err(fail)?,
                None => Vec4::ONE,
            };
            let opacity = match fields.get("opacity").filter(|v| !v.is_null()) {
                Some(v) => unit(Some(v), "edges opacity").map_err(fail)?,
                None => 1.0,
            };
            let color = Vec4::new(base_color.x, base_color.y, base_color.z, base_color.w * opacity);
            let wrap_edges_err = |err: Error| {
                if err.message().starts_with(&format!("{component}:")) { err } else { fail(err) }
            };
            let mut segments: Vec<[Vec3; 2]> = Vec::new();
            if let Some(name) = geometry_name {
                let mesh = with_primitive_args(fields, &fail, |args| {
                    let key = MeshKey::primitive(name, args);
                    assets.mesh(key, &mut || geometry::primitive(name, args)).map_err(fail)
                })?;
                segments = geometry::edges(&mesh, threshold).map_err(wrap_edges_err)?;
                if segments.len() > MAX_EDGE_SEGMENTS {
                    return Err(fail(Error::new(format!(
                        "edge count {} exceeds limit {MAX_EDGE_SEGMENTS}",
                        segments.len()
                    ))));
                }
            } else if let Some(src) = src {
                let parts = assets.model(src).map_err(fail)?;
                for part in parts.iter() {
                    if !part.matrix.is_finite() {
                        return Err(fail(Error::new("a model part has a non-finite transform")));
                    }
                    let part_edges = geometry::edges(&part.mesh, threshold).map_err(wrap_edges_err)?;
                    if segments.len() + part_edges.len() > MAX_EDGE_SEGMENTS {
                        return Err(fail(Error::new(format!("edge count exceeds limit {MAX_EDGE_SEGMENTS}"))));
                    }
                    for [a, b] in part_edges {
                        segments.push([part.matrix.transform_point3(a), part.matrix.transform_point3(b)]);
                    }
                }
            }
            if !segments.is_empty() {
                out.push(Object::LineSegments {
                    segments,
                    width,
                    color,
                    matrix,
                    dash_size: 0.0,
                    gap_size: 0.0,
                    dash_scale: 1.0,
                    dash_offset: 0.0,
                    colors: Vec::new(),
                });
            }
            Ok(())
        }
        "text" => {
            let content = text(fields.get("text"), "text").map_err(fail)?;
            let options = text_options(fields, assets).map_err(fail)?;
            let bevel_size = match fields.get("bevelSize").filter(|v| !v.is_null()) {
                Some(v) => positive_or_zero(Some(v), "text bevelSize").map_err(fail)?,
                None => 0.0,
            };
            let bevel_segments = match fields.get("bevelSegments").filter(|v| !v.is_null()) {
                Some(v) => u32_range(Some(v), "text bevelSegments", 0, 32).map_err(fail)?,
                None => {
                    if bevel_size > 0.0 {
                        3
                    } else {
                        0
                    }
                }
            };
            let pieces: Vec<(Mat4, Vec<Vec<Vec2>>)> = match fields.get("letters").filter(|v| !v.is_null()) {
                None => {
                    let contours = text3d::text_contours(content, &options.0, &options.1).map_err(fail)?;
                    if contours.is_empty() { Vec::new() } else { vec![(matrix, contours)] }
                }
                Some(value) => {
                    let letters = value.as_array().ok_or_else(|| fail(Error::new("text letters must be an array")))?;
                    let mut pieces = Vec::new();
                    for glyph in text3d::text_glyphs(content, &options.0, &options.1).map_err(fail)? {
                        let pose = letters.get(glyph.index).filter(|pose| !pose.is_null());
                        let (Some((middle, contours)), Some(pose)) = (glyph.centred(), pose) else {
                            continue;
                        };
                        let placed = matrix
                            * Mat4::from_translation(middle.extend(0.0))
                            * self::matrix(Some(pose)).map_err(fail)?;
                        check_transform(&placed).map_err(fail)?;
                        pieces.push((placed, contours));
                    }
                    pieces
                }
            };
            if pieces.is_empty() {
                return Ok(());
            }
            let material = material(fields.get("material"), assets).map_err(fail)?;
            for (matrix, contours) in pieces {
                let mesh =
                    extruded(&contours, None, options.0.depth, bevel_size, bevel_segments, assets).map_err(fail)?;
                out.push(Object::Mesh { mesh, matrix, material: material.clone() });
            }
            Ok(())
        }
        other => Err(fail(Error::new(format!("unknown object kind \"{other}\" at object {index}")))),
    }
}

fn fire_colors(value: &Value) -> Result<Ramp> {
    let list = value.as_array().ok_or_else(|| Error::new("colors must be a list of colors"))?;
    let colors = list.iter().map(|color| color3(Some(color), "colors")).collect::<Result<Vec<_>>>()?;
    Ramp::new(&colors)
}

fn billboard_appearance(
    fields: &Map<String, Value>,
    assets: &mut dyn Assets,
) -> Result<(Vec4, bool, Blending, Option<Arc<Texture>>)> {
    let base_color = match fields.get("color").filter(|v| !v.is_null()) {
        Some(v) => color4(Some(v), "color")?,
        None => Vec4::ONE,
    };
    let opacity = match fields.get("opacity").filter(|v| !v.is_null()) {
        Some(v) => unit(Some(v), "opacity")?,
        None => 1.0,
    };
    let color = Vec4::new(base_color.x, base_color.y, base_color.z, base_color.w * opacity);
    let size_attenuation = flag(fields.get("sizeAttenuation"), "sizeAttenuation", true)?;
    let blending = billboard_blending(fields)?;
    let texture = texture_field(fields.get("map"), "map", false, assets)?;
    Ok((color, size_attenuation, blending, texture))
}

fn billboard_blending(fields: &Map<String, Value>) -> Result<Blending> {
    match fields.get("blending").filter(|v| !v.is_null()) {
        None => Ok(Blending::Normal),
        Some(v) => match text(Some(v), "blending")? {
            "normal" => Ok(Blending::Normal),
            "additive" => Ok(Blending::Additive),
            "multiply" => Ok(Blending::Multiply),
            other => Err(Error::new(format!("blending must be normal, additive, or multiply, not \"{other}\""))),
        },
    }
}

fn soft_distance(fields: &Map<String, Value>, what: &str) -> Result<Option<f32>> {
    let Some(value) = fields.get("soft").filter(|value| !value.is_null()) else { return Ok(None) };
    let soft = number(Some(value), what)?;
    if soft >= 0.0 {
        Ok(Some(soft))
    } else {
        Err(Error::new(format!("{what} must be a finite number 0 or above, not {soft}")))
    }
}

fn double(value: &Value, what: &str) -> Result<f64> {
    value
        .as_f64()
        .filter(|number| number.is_finite())
        .ok_or_else(|| Error::new(format!("{what} must be a finite number, not {value}")))
}

fn born_and_end(value: &Value, what: &str) -> Result<[f64; 2]> {
    match value.as_array().map(Vec::as_slice) {
        Some([born, end]) => Ok([double(born, what)?, double(end, what)?]),
        _ => Err(Error::new(format!("{what} must be a list of 2 numbers, not {value}"))),
    }
}

fn emitter_origin(value: &Value) -> Result<Origin> {
    let Some(fields) = value.as_object() else {
        return Ok(Origin::still(vec3(Some(value), "origin")?.as_dvec3()));
    };
    Ok(Origin {
        from: double(field(fields, "from", "origin")?, "origin from")?,
        step: double(field(fields, "step", "origin")?, "origin step")?,
        points: points3_any(fields.get("points"), "origin")?.into_iter().map(|point| point.as_dvec3()).collect(),
    })
}

fn parse_emitter(fields: &Map<String, Value>) -> Result<Emitter> {
    let given = |name: &str| fields.get(name).filter(|value| !value.is_null());
    let real = |name: &str, fallback: f64| given(name).map_or(Ok(fallback), |value| double(value, name));
    let vector = |name: &str, fallback: DVec3| {
        given(name).map_or(Ok(fallback), |value| vec3(Some(value), name).map(|vector| vector.as_dvec3()))
    };
    let pair = |name: &str, fallback: [f64; 2]| given(name).map_or(Ok(fallback), |value| born_and_end(value, name));
    let colors = |name: &str| given(name).map(|value| rgba_list(value, name)).transpose();
    let defaults = Emitter::default();
    Ok(Emitter {
        rate: real("rate", defaults.rate)?,
        burst: given("burst").map_or(Ok(0), |value| u32_range(Some(value), "burst", 0, MAX_EMITTED))?,
        duration: given("duration").map(|value| double(value, "duration")).transpose()?,
        life: real("life", defaults.life)?,
        time: real("time", defaults.time)?,
        origin: given("origin").map(emitter_origin).transpose()?.unwrap_or(defaults.origin),
        direction: vector("direction", defaults.direction)?,
        spread_degrees: real("spread", defaults.spread_degrees)?,
        speed: pair("speed", defaults.speed)?,
        gravity: vector("gravity", defaults.gravity)?,
        drag: real("drag", defaults.drag)?,
        turbulence: given("turbulence").map(emitter_turbulence).transpose()?,
        toward: given("toward").map(emitter_toward).transpose()?,
        floor: given("floor").map(emitter_floor).transpose()?,
        size: pair("size", defaults.size)?,
        opacity: pair("opacity", defaults.opacity)?,
        colors: colors("colors")?.unwrap_or(defaults.colors),
        color_over_life: colors("colorOverLife")?.unwrap_or_default(),
        streak: match given("shape").map_or(Ok("disc"), |value| text(Some(value), "shape"))? {
            "disc" => false,
            "streak" => true,
            other => return Err(Error::new(format!("shape must be disc or streak, not \"{other}\""))),
        },
        seed: given("seed").map_or(Ok(defaults.seed), |value| u32_range(Some(value), "seed", 0, u32::MAX))?,
    })
}

fn emitter_turbulence(value: &Value) -> Result<Turbulence> {
    let fields = object(value, "turbulence")?;
    Ok(Turbulence {
        scale: double(field(fields, "scale", "turbulence")?, "turbulence scale")?,
        strength: double(field(fields, "strength", "turbulence")?, "turbulence strength")?,
    })
}

fn emitter_toward(value: &Value) -> Result<Toward> {
    let fields = object(value, "toward")?;
    Ok(Toward {
        position: vec3(fields.get("position"), "toward position")?.as_dvec3(),
        strength: double(field(fields, "strength", "toward")?, "toward strength")?,
    })
}

fn emitter_floor(value: &Value) -> Result<Floor> {
    let fields = object(value, "floor")?;
    let real = |name: &str, fallback: f64| match fields.get(name).filter(|value| !value.is_null()) {
        Some(value) => double(value, &format!("floor {name}")),
        None => Ok(fallback),
    };
    Ok(Floor { y: real("y", 0.0)?, bounce: real("bounce", 0.4)?, friction: real("friction", 0.2)? })
}

fn with_primitive_args<T>(
    fields: &Map<String, Value>,
    fail: &dyn Fn(Error) -> Error,
    build: impl FnOnce(&[f32]) -> Result<T>,
) -> Result<T> {
    let mut stack_args = [0.0f32; 8];
    let heap_args: Vec<f32>;
    let args: &[f32] = match fields.get("args") {
        None | Some(Value::Null) => &[],
        Some(value) => {
            let array =
                value.as_array().ok_or_else(|| fail(Error::new("geometry args must be an array of numbers")))?;
            if array.len() <= stack_args.len() {
                for (dst, item) in stack_args.iter_mut().zip(array) {
                    *dst = number(Some(item), "geometry args").map_err(fail)?;
                }
                &stack_args[..array.len()]
            } else {
                heap_args = numbers(Some(value), "geometry args").map_err(fail)?;
                &heap_args
            }
        }
    };
    build(args)
}

fn parse_water(fields: &Map<String, Value>) -> Result<Water> {
    let given = |name: &str| fields.get(name).filter(|value| !value.is_null());
    let size = match given("size") {
        Some(value) => vec2_pair(Some(value), "size")?,
        None => Vec2::splat(10.0),
    };
    if size.min_element() <= 0.0 {
        return Err(Error::new(format!("size must be above 0, not {} by {}", size.x, size.y)));
    }
    let whole = |name: &str, fallback: u32, min: u32, max: u32| {
        given(name).map_or(Ok(fallback), |value| u32_range(Some(value), name, min, max))
    };
    let real = |name: &str, fallback: f32, read: fn(Option<&Value>, &str) -> Result<f32>| {
        given(name).map_or(Ok(fallback), |value| read(Some(value), name))
    };
    Ok(Water {
        size: size.to_array(),
        segments: whole("segments", 128, 8, 400)?,
        waves: whole("waves", 8, 1, 32)?,
        height: real("height", 0.2, positive_or_zero)?,
        wavelength: real("wavelength", 4.0, positive)?,
        direction: real("direction", 0.0, number)?,
        foam: real("foam", 0.0, unit)?,
        seed: whole("seed", 0, 0, u32::MAX)?,
        time: real("time", 0.0, number)?,
    })
}

fn extruded(
    contours: &[Vec<Vec2>],
    contours_hash: Option<[u8; 32]>,
    depth: f32,
    bevel_size: f32,
    bevel_segments: u32,
    assets: &mut dyn Assets,
) -> Result<Arc<Mesh>> {
    let key = match contours_hash {
        Some(digest) => MeshKey::extrusion_beveled_hashed(digest, depth, bevel_size, bevel_segments),
        None => MeshKey::extrusion_beveled(contours, depth, bevel_size, bevel_segments),
    };
    assets.mesh(key, &mut || extrude::extrusion_beveled(contours, depth, bevel_size, bevel_segments))
}

fn height_colors(points: &[Vec3]) -> Vec<Vec4> {
    let (low, high) =
        points.iter().fold((f32::MAX, f32::MIN), |(low, high), point| (low.min(point.y), high.max(point.y)));
    let span = (high - low).max(1e-6);
    let stops = [srgb_color(0.10, 0.16, 0.42), srgb_color(0.20, 0.66, 0.92), srgb_color(1.0, 0.88, 0.55)];
    points
        .iter()
        .map(|point| {
            let scaled = ((point.y - low) / span).clamp(0.0, 1.0) * 2.0;
            let (from, to, local) =
                if scaled < 1.0 { (stops[0], stops[1], scaled) } else { (stops[1], stops[2], scaled - 1.0) };
            from.lerp(to, local).extend(1.0)
        })
        .collect()
}

fn model_camera(src: &str, fields: &Map<String, Value>, assets: &mut dyn Assets) -> Result<Camera> {
    let name = selector(fields.get("camera"), "camera camera", "camera")?.unwrap_or(Selector::Index(0));
    let request = ModelRequest::read(fields, placement(fields)?)?;
    let mut camera = hierarchy(src, assets)?.posed_camera(name, &request.posing(), placement(fields)?)?;
    for (key, field) in [("near", &mut camera.near), ("far", &mut camera.far)] {
        if let Some(value) = fields.get(key).filter(|value| !value.is_null()) {
            *field = positive(Some(value), &format!("camera {key}"))?;
        }
    }
    Ok(camera)
}

fn camera(value: &Value, assets: &mut dyn Assets) -> Result<Camera> {
    let fields = object(value, "camera")?;
    if let Some(src) = fields.get("src").filter(|value| !value.is_null()) {
        return checked_camera(model_camera(text(Some(src), "camera src")?, fields, assets)?);
    }
    let ortho_height = match fields.get("orthoHeight").filter(|v| !v.is_null()) {
        Some(v) => Some(positive(Some(v), "camera orthoHeight")?),
        None => None,
    };
    let fov_y_degrees = match fields.get("fov").filter(|v| !v.is_null()) {
        Some(v) => number(Some(v), "camera fov")?,
        None if ortho_height.is_some() => 45.0,
        None => return Err(Error::new("camera fov is required")),
    };
    let lens_shift = match fields.get("lensShift").filter(|v| !v.is_null()) {
        Some(v) => vec2_pair(Some(v), "camera lensShift")?,
        None => Vec2::ZERO,
    };
    let projection_matrix = match fields.get("projectionMatrix").filter(|v| !v.is_null()) {
        Some(v) => Some(matrix(Some(v))?),
        None => None,
    };
    let camera = Camera {
        position: vec3(fields.get("position"), "camera position")?,
        target: vec3(fields.get("target"), "camera target")?,
        up: vec3(fields.get("up"), "camera up")?,
        fov_y_degrees,
        ortho_height,
        ortho_width: None,
        aspect_ratio: None,
        near: positive(fields.get("near"), "camera near")?,
        far: positive(fields.get("far"), "camera far")?,
        equirect: match fields.get("projection").filter(|value| !value.is_null()) {
            None => false,
            Some(value) if value == "equirect" => true,
            Some(value) => return Err(Error::new(format!("camera projection must be \"equirect\", not {value}"))),
        },
        lens_shift,
        projection_matrix,
    };
    if camera.equirect && camera.ortho_height.is_some() {
        return Err(Error::new("camera projection equirect does not take orthoHeight"));
    }
    checked_camera(camera)
}

fn checked_camera(camera: Camera) -> Result<Camera> {
    if camera.ortho_height.is_none() && !(camera.fov_y_degrees > 0.0 && camera.fov_y_degrees < 180.0) {
        return Err(Error::new(format!("camera fov must be between 0 and 180 degrees, not {}", camera.fov_y_degrees)));
    }
    if camera.far <= camera.near {
        return Err(Error::new(format!("camera far {} must be past its near {}", camera.far, camera.near)));
    }
    if camera.up.length_squared() <= 0.0 || (camera.target - camera.position).length_squared() <= 0.0 {
        return Err(Error::new("camera position, target and up must not coincide"));
    }
    Ok(camera)
}

pub(crate) fn light(value: &Value) -> Result<Light> {
    let fields = object(value, "light")?;
    let kind_str = text(fields.get("type").or_else(|| fields.get("kind")), "light type")?;
    let kind = match kind_str {
        "directional" => LightKind::Directional,
        "point" => LightKind::Point,
        "spot" => LightKind::Spot {
            cone_degrees: match fields.get("cone").filter(|v| !v.is_null()) {
                Some(v) => number(Some(v), "light cone")?.clamp(1.0, 89.0),
                None => 30.0,
            },
        },
        "ambient" => LightKind::Ambient,
        "hemisphere" => {
            let ground_color = match fields.get("groundColor").filter(|v| !v.is_null()) {
                Some(v) => color3(Some(v), "light groundColor")?,
                None => srgb_color(0.2, 0.2, 0.2),
            };
            LightKind::Hemisphere { ground_color }
        }
        "rectArea" => LightKind::RectArea {
            width: match fields.get("width").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "width")?,
                None => 1.0,
            },
            height: match fields.get("height").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "height")?,
                None => 1.0,
            },
        },
        other => return Err(Error::new(format!("unknown light type \"{other}\""))),
    };
    let color = match fields.get("color").filter(|v| !v.is_null()) {
        Some(v) => color3(Some(v), "light color")?,
        None => Vec3::ONE,
    };
    let intensity = match fields.get("intensity").filter(|v| !v.is_null()) {
        Some(v) => positive_or_zero(Some(v), "light intensity")?,
        None => 1.0,
    };
    let default_pos = match kind {
        LightKind::Hemisphere { .. } => Vec3::Y,
        _ => Vec3::new(0.0, 5.0, 0.0),
    };
    let position = match fields.get("position").filter(|v| !v.is_null()) {
        Some(v) => vec3(Some(v), "light position")?,
        None => default_pos,
    };
    let target = match fields.get("target").filter(|v| !v.is_null()) {
        Some(v) => vec3(Some(v), "light target")?,
        None => Vec3::ZERO,
    };
    let shadow_map_size = match fields.get("shadowMapSize").filter(|v| !v.is_null()) {
        Some(v) => Some(u32_range(Some(v), "light shadowMapSize", 64, 4096)?),
        None => None,
    };
    let shadow_softness = match fields.get("shadowSoftness").filter(|v| !v.is_null()) {
        Some(v) => positive_or_zero(Some(v), "light shadowSoftness")?,
        None => 1.0,
    };
    let shadow_strength = match fields.get("shadowStrength").filter(|v| !v.is_null()) {
        Some(v) => unit(Some(v), "light shadowStrength")?,
        None => 1.0,
    };
    let shadow_radius = match fields.get("shadowRadius").filter(|v| !v.is_null()) {
        Some(v) => positive_or_zero(Some(v), "light shadowRadius")?,
        None => 0.0,
    };
    let shadow_bias = match fields.get("shadowBias").filter(|v| !v.is_null()) {
        Some(v) => Some(positive_or_zero(Some(v), "light shadowBias")?),
        None => None,
    };
    let shadow_normal_bias = match fields.get("shadowNormalBias").filter(|v| !v.is_null()) {
        Some(v) => positive_or_zero(Some(v), "light shadowNormalBias")?,
        None => 0.0,
    };
    let shadow_bounds = match fields.get("shadowBounds").filter(|v| !v.is_null()) {
        Some(v) => Some(positive(Some(v), "light shadowBounds")?),
        None => None,
    };
    let shadow_samples = match fields.get("shadowSamples").filter(|v| !v.is_null()) {
        Some(v) => u32_range(Some(v), "light shadowSamples", 0, 16)?,
        None => 0,
    };
    let shadow_blur_samples = match fields.get("shadowBlurSamples").filter(|v| !v.is_null()) {
        Some(v) => u32_range(Some(v), "light shadowBlurSamples", 0, 64)?,
        None => 0,
    };
    let shadow_cascades = match fields.get("shadowCascades").filter(|v| !v.is_null()) {
        Some(v) if v.as_u64() == Some(1) => 1,
        Some(_) => return Err(Error::new("shadowCascades is not drawn yet; use shadowBounds and shadowMapSize")),
        None => 1,
    };
    let penumbra = match fields.get("penumbra").filter(|v| !v.is_null()) {
        Some(v) => Some(unit(Some(v), "light penumbra")?),
        None => None,
    };
    let distance = match fields.get("distance").filter(|v| !v.is_null()) {
        Some(v) => Some(positive(Some(v), "light distance")?),
        None => None,
    };
    let cast_shadow = flag(fields.get("castShadow"), "castShadow", true)?;
    let parsed = Light {
        kind,
        color,
        intensity,
        position,
        target,
        shadow_map_size,
        shadow_softness,
        shadow_strength,
        shadow_radius,
        shadow_bias,
        shadow_normal_bias,
        shadow_bounds,
        shadow_samples,
        shadow_blur_samples,
        shadow_cascades,
        penumbra,
        distance,
        cast_shadow,
        gobo: None,
    };
    if matches!(parsed.kind, LightKind::RectArea { .. }) {
        rect_area_basis(&parsed).map_err(|error| {
            Error::new(error.message().strip_prefix("Light: ").unwrap_or(error.message()).to_owned())
        })?;
    }
    Ok(parsed)
}

fn with_gobo(mut light: Light, value: &Value, assets: &mut dyn Assets, gobos: &mut Vec<Arc<Texture>>) -> Result<Light> {
    let fields = object(value, "light")?;
    let map = fields.get("map").filter(|value| !value.is_null());
    let time = fields.get("mapTime").filter(|value| !value.is_null());
    let caustics = map.is_some_and(|map| map == "caustics");
    if time.is_some() && !caustics {
        return Err(Error::new("mapTime needs map=\"caustics\""));
    }
    if map.is_none() {
        return Ok(light);
    }
    if !matches!(light.kind, LightKind::Spot { .. }) {
        return Err(Error::new("map works on spot lights only"));
    }
    if gobos.len() == MAX_GOBOS {
        return Err(Error::new(format!("at most {MAX_GOBOS} lights can have a map")));
    }
    let texture = if caustics {
        let time = time.map(|time| number(Some(time), "light mapTime")).transpose()?;
        Some(Arc::new(crate::caustics::texture(time.unwrap_or(0.0))?))
    } else {
        texture_field(map, "light map", false, assets)?
    };
    if let Some(texture) = texture {
        light.gobo = Some(gobos.len() as u32);
        gobos.push(texture);
    }
    Ok(light)
}

fn material(value: Option<&Value>, assets: &mut dyn Assets) -> Result<Material> {
    material_over(Material::default(), value, assets)
}

fn material_over(base: Material, value: Option<&Value>, assets: &mut dyn Assets) -> Result<Material> {
    let mut material = base;
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(material);
    };
    let fields = object(value, "material")?;
    let color = match fields.get("color") {
        None | Some(Value::Null) => None,
        Some(_) => Some(color4(fields.get("color"), "material color")?),
    };
    let opacity = match fields.get("opacity") {
        None | Some(Value::Null) => None,
        Some(_) => Some(unit(fields.get("opacity"), "material opacity")?),
    };
    if color.is_some() || opacity.is_some() {
        // why: an opaque material ignores its own alpha, so it must not surface through an override
        let opaque = material.alpha_mode == AlphaMode::Opaque;
        let base_opacity = if opaque { 1.0 } else { material.color.w };
        let color = color.unwrap_or(material.color.truncate().extend(1.0));
        material.color = color.truncate().extend(color.w * opacity.unwrap_or(base_opacity));
        if opaque && material.color.w < 1.0 {
            material.alpha_mode = AlphaMode::Blend;
        }
    }
    material.metalness = unit_or(fields.get("metalness"), "material metalness", material.metalness)?;
    material.roughness = unit_or(fields.get("roughness"), "material roughness", material.roughness)?.max(0.04);
    let has_explicit_emissive = fields.get("emissive").is_some_and(|v| !v.is_null());
    if has_explicit_emissive {
        material.emissive = color3(fields.get("emissive"), "material emissive")?;
    }
    if let Some(value) = fields.get("shadowCatcher").filter(|value| !value.is_null()) {
        material.shadow_catcher = Some(unit(Some(value), "material shadowCatcher")?);
    }
    if let Some(plane) = clip_plane(fields.get("clipPlane"))? {
        material.clip_plane = Some(plane);
    }
    if let Some(value) = fields.get("clipPlanes").filter(|value| !value.is_null()) {
        material.set_clip_planes(clip_planes(Some(value), "material clipPlanes")?);
    }
    if let Some(soft) = soft_distance(fields, "material soft")? {
        material.set_soft(soft);
    }
    if let Some(value) = fields.get("depthWrite").filter(|value| !value.is_null()) {
        material.set_depth_write(Some(flag(Some(value), "material depthWrite", true)?));
    }
    if let Some(value) = fields.get("colorWrite").filter(|value| !value.is_null()) {
        material.set_color_write(flag(Some(value), "material colorWrite", material.color_write())?);
    }
    if let Some(value) = fields.get("polygonOffset").filter(|value| !value.is_null()) {
        material.set_polygon_offset(flag(Some(value), "material polygonOffset", material.polygon_offset())?);
    }
    if let Some(value) = fields.get("polygonOffsetFactor").filter(|value| !value.is_null()) {
        material.set_polygon_offset_factor(number(Some(value), "material polygonOffsetFactor")?);
    }
    if let Some(value) = fields.get("polygonOffsetUnits").filter(|value| !value.is_null()) {
        material.set_polygon_offset_units(number(Some(value), "material polygonOffsetUnits")?);
    }
    if let Some(value) = fields.get("dithering").filter(|value| !value.is_null()) {
        material.set_dithering(flag(Some(value), "material dithering", material.dithering())?);
    }
    if let Some(value) = fields.get("renderOrder").filter(|value| !value.is_null()) {
        let order = value
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| Error::new(format!("material renderOrder must be a 32-bit integer, not {value}")))?;
        material.set_render_order(order);
    }
    if let Some(value) = fields.get("stencil").filter(|value| !value.is_null()) {
        material.set_stencil(Some(stencil_state(value)?));
    }
    if let Some(value) = fields.get("clearcoat").filter(|value| !value.is_null()) {
        material.clearcoat = unit(Some(value), "material clearcoat")?;
    }
    if let Some(value) = fields.get("clearcoatRoughness").filter(|value| !value.is_null()) {
        material.clearcoat_roughness = unit(Some(value), "material clearcoatRoughness")?;
    }
    if let Some(value) = fields.get("sheen").filter(|value| !value.is_null()) {
        material.sheen = unit(Some(value), "material sheen")?;
    }
    if let Some(value) = fields.get("sheenColor").filter(|value| !value.is_null()) {
        material.sheen_color = color3(Some(value), "material sheenColor")?;
    }
    if let Some(value) = fields.get("sheenRoughness").filter(|value| !value.is_null()) {
        material.sheen_roughness = unit(Some(value), "material sheenRoughness")?;
    }
    if let Some(value) = fields.get("toonSteps").filter(|value| !value.is_null()) {
        let Some(steps) = value.as_u64() else {
            return Err(Error::new(format!(
                "material toonSteps must be 0 or a whole number from 2 to 16, not {value}"
            )));
        };
        if steps == 1 || steps > 16 {
            return Err(Error::new(format!("material toonSteps must be 0 or from 2 to 16, not {steps}")));
        }
        material.toon_steps = steps as u32;
    }
    material.transmission = unit_or(fields.get("transmission"), "material transmission", material.transmission)?;
    if let Some(value) = fields.get("ior").filter(|value| !value.is_null()) {
        material.ior = ior(Some(value))?;
    }
    if let Some(value) = fields.get("thickness").filter(|value| !value.is_null()) {
        material.thickness = positive_or_zero(Some(value), "material thickness")?;
    }
    if let Some(value) = fields.get("attenuationColor").filter(|value| !value.is_null()) {
        material.attenuation_color = color3(Some(value), "material attenuationColor")?;
    }
    if let Some(value) = fields.get("attenuationDistance").filter(|value| !value.is_null()) {
        material.attenuation_distance = attenuation_distance(Some(value))?;
    }
    if let Some(value) = fields.get("anisotropy").filter(|value| !value.is_null()) {
        material.anisotropy = unit(Some(value), "material anisotropy")?;
    }
    if let Some(value) = fields.get("anisotropyRotation").filter(|value| !value.is_null()) {
        material.anisotropy_rotation = number(Some(value), "material anisotropyRotation")?;
    }
    if let Some(value) = fields.get("iridescence").filter(|value| !value.is_null()) {
        material.iridescence = unit(Some(value), "material iridescence")?;
    }
    if let Some(value) = fields.get("iridescenceIor").filter(|value| !value.is_null()) {
        material.iridescence_ior = ranged(Some(value), "material iridescenceIor", 1.0, 2.5)?;
    }
    if let Some(value) = fields.get("iridescenceThickness").filter(|value| !value.is_null()) {
        material.iridescence_thickness = ranged(Some(value), "material iridescenceThickness", 0.0, 1200.0)?;
    }
    if let Some(value) = fields.get("iridescenceThicknessMin").filter(|value| !value.is_null()) {
        material.iridescence_thickness_min = ranged(Some(value), "material iridescenceThicknessMin", 0.0, 1200.0)?;
    }
    material.specular = unit_or(fields.get("specular"), "material specular", material.specular)?;
    if let Some(value) = fields.get("specularColor").filter(|value| !value.is_null()) {
        material.specular_color = color3(Some(value), "material specularColor")?;
    }
    if let Some(value) = fields.get("dispersion").filter(|value| !value.is_null()) {
        material.dispersion = positive_or_zero(Some(value), "material dispersion")?;
    }
    if let Some(value) = fields.get("subsurface").filter(|value| !value.is_null()) {
        material.subsurface = unit(Some(value), "material subsurface")?;
    }
    if let Some(value) = fields.get("subsurfaceColor").filter(|value| !value.is_null()) {
        material.subsurface_color = color3(Some(value), "material subsurfaceColor")?;
    }
    material.wireframe = flag(fields.get("wireframe"), "material wireframe", material.wireframe)?;
    material.flat_shading = flag(fields.get("flatShading"), "material flatShading", material.flat_shading)?;
    material.double_sided = flag(fields.get("doubleSided"), "material doubleSided", material.double_sided)?;
    material.unlit = flag(fields.get("unlit"), "material unlit", material.unlit)?;
    material.blending = match fields.get("blending").and_then(Value::as_str) {
        None => material.blending,
        Some("normal") => Blending::Normal,
        Some("additive") => Blending::Additive,
        Some("multiply") => Blending::Multiply,
        Some(other) => {
            return Err(Error::new(format!(
                "material blending must be normal, additive, or multiply, not \"{other}\""
            )));
        }
    };
    let alpha_test = match fields.get("alphaTest").filter(|v| !v.is_null()) {
        Some(v) => Some(unit(Some(v), "material alphaTest")?),
        None => None,
    };
    let alpha_cutoff = match fields.get("alphaCutoff").filter(|v| !v.is_null()) {
        Some(v) => Some(unit(Some(v), "material alphaCutoff")?),
        None => None,
    };
    let base_cutoff = match material.alpha_mode {
        AlphaMode::Mask { cutoff } => cutoff,
        AlphaMode::Auto | AlphaMode::Opaque | AlphaMode::Blend => 0.5,
    };
    let cutoff = alpha_cutoff.or(alpha_test).unwrap_or(base_cutoff);
    material.alpha_mode = match fields.get("alphaMode").filter(|v| !v.is_null()) {
        None if alpha_test.is_some() => AlphaMode::Mask { cutoff },
        None if matches!(material.alpha_mode, AlphaMode::Mask { .. }) => AlphaMode::Mask { cutoff },
        None => material.alpha_mode,
        Some(v) => match text(Some(v), "material alphaMode")? {
            "auto" => AlphaMode::Auto,
            "opaque" => AlphaMode::Opaque,
            "mask" => AlphaMode::Mask { cutoff },
            "blend" => AlphaMode::Blend,
            other => {
                return Err(Error::new(format!(
                    "material alphaMode must be auto, opaque, mask or blend, not \"{other}\""
                )));
            }
        },
    };
    replace_map(&mut material.texture, texture_field(fields.get("map"), "material map", false, assets)?);
    material.triplanar = triplanar(fields)?.or(material.triplanar);
    replace_map(&mut material.matcap, texture_field(fields.get("matcap"), "material matcap", false, assets)?);
    let emissive_map = texture_field(fields.get("emissiveMap"), "material emissiveMap", false, assets)?;
    if emissive_map.is_some() && !has_explicit_emissive && material.emissive == Vec3::ZERO {
        material.emissive = Vec3::ONE;
    }
    replace_map(&mut material.emissive_map, emissive_map);
    if let Some(value) = fields.get("emissiveIntensity").filter(|value| !value.is_null()) {
        material.emissive *= positive_or_zero(Some(value), "material emissiveIntensity")?;
    }
    if let Some(value) = fields.get("emissiveFromColor").filter(|value| !value.is_null()) {
        material.emissive_from_color = positive_or_zero(Some(value), "material emissiveFromColor")?;
    }
    let normal_map = texture_field(fields.get("normalMap"), "material normalMap", true, assets)?;
    let bump_map = texture_field(fields.get("bumpMap"), "material bumpMap", false, assets)?;
    if normal_map.is_some() && bump_map.is_some() {
        return Err(Error::new("material: give normalMap or bumpMap, not both"));
    }
    replace_map(&mut material.normal_map, normal_map);
    if let Some(heights) = bump_map {
        let scale = match fields.get("bumpScale").filter(|value| !value.is_null()) {
            Some(value) => number(Some(value), "material bumpScale")?,
            None => 1.0,
        };
        let key = texture_digest(&heights, "bump", scale);
        let baked = assets.derived_texture(key, &mut || normal_from_height(&heights.as_linear_data(), scale))?;
        replace_map(&mut material.normal_map, Some(baked));
        material.normal_scale = 1.0;
    }
    if let Some(mr) = texture_field(fields.get("metalRoughMap"), "material metalRoughMap", true, assets)? {
        replace_map(&mut material.roughness_map, Some(mr));
        material.metalness_from_roughness = true;
    } else if let Some(map) = texture_field(fields.get("roughnessMap"), "material roughnessMap", true, assets)? {
        replace_map(&mut material.roughness_map, Some(map));
        material.metalness_from_roughness = false;
    }
    replace_map(&mut material.ao_map, texture_field(fields.get("aoMap"), "material aoMap", true, assets)?);
    if let Some(map) = texture_field(fields.get("alphaMap"), "material alphaMap", true, assets)? {
        replace_map(&mut material.extras_mut().alpha_map, Some(map));
    }
    if let Some(map) = texture_field(fields.get("lightMap"), "material lightMap", true, assets)? {
        replace_map(&mut material.extras_mut().light_map, Some(map));
    }
    if let Some(value) = fields.get("lightMapIntensity").filter(|value| !value.is_null()) {
        material.set_light_map_intensity(positive_or_zero(Some(value), "material lightMapIntensity")?);
    }
    if let Some(map) = texture_field(fields.get("gradientMap"), "material gradientMap", false, assets)? {
        replace_map(&mut material.extras_mut().gradient_map, Some(map));
    }
    for map in SurfaceMap::ALL {
        let what = format!("material {}", map.prop());
        if let Some(texture) = texture_field(fields.get(map.prop()), &what, map.is_linear(), assets)? {
            let mut slot = material.surface_map(map).cloned();
            replace_map(&mut slot, Some(texture));
            material.set_surface_map(map, slot);
        }
    }
    if let Some(shader) = shader_field(fields.get("shader"), assets)? {
        material.shader = Some(Box::new(shader));
    }
    Ok(material)
}

fn triplanar(fields: &Map<String, Value>) -> Result<Option<f32>> {
    let scale = fields.get("projectionScale").filter(|value| !value.is_null());
    let Some(projection) = fields.get("projection").filter(|value| !value.is_null()) else {
        return match scale {
            Some(_) => Err(Error::new("material projectionScale needs projection: \"triplanar\"")),
            None => Ok(None),
        };
    };
    let projection = text(Some(projection), "material projection")?;
    if projection != "triplanar" {
        return Err(Error::new(format!("material projection must be \"triplanar\", not \"{projection}\"")));
    }
    let size = scale.map(|scale| number(Some(scale), "material projectionScale")).transpose()?.unwrap_or(1.0);
    if size <= 0.0 {
        return Err(Error::new(format!("material projectionScale must be above 0, not {size}")));
    }
    Ok(Some(size))
}

fn replace_map(slot: &mut Option<Arc<Texture>>, map: Option<Arc<Texture>>) {
    let Some(mut map) = map else {
        return;
    };
    let uv_set = slot.as_ref().map_or(0, |old| old.uv_set);
    if map.uv_set != uv_set {
        Arc::make_mut(&mut map).uv_set = uv_set;
    }
    *slot = Some(map);
}

fn shader_field(value: Option<&Value>, assets: &mut dyn Assets) -> Result<Option<ShaderMaterial>> {
    parse_shader_field(value, assets, true)
}

fn parse_shader_field(
    value: Option<&Value>,
    assets: &mut dyn Assets,
    check_mesh: bool,
) -> Result<Option<ShaderMaterial>> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let fields = object(value, "material shader")?;
    let wgsl = text(fields.get("wgsl"), "material shader wgsl")?;
    let mut shader = ShaderMaterial::new(wgsl);
    if let Some(value) = fields.get("vertexWgsl").or_else(|| fields.get("vertex")).filter(|v| !v.is_null()) {
        let vertex_wgsl = text(Some(value), "material shader vertexWgsl")?;
        if vertex_wgsl.trim().is_empty() {
            return Err(Error::new("material shader vertexWgsl must not be empty"));
        }
        shader.vertex_wgsl = Some(Arc::from(vertex_wgsl));
    }
    shader.time = match fields.get("time").filter(|v| !v.is_null()) {
        Some(v) => number(Some(v), "material shader time")?,
        None => 0.0,
    };
    shader.transparent = flag(fields.get("transparent"), "material shader transparent", false)?;
    shader.surface = flag(fields.get("surface"), "material shader surface", false)?;
    match fields.get("uniforms").filter(|v| !v.is_null()) {
        None => {}
        Some(Value::Array(items)) => {
            if items.len() > MAX_SHADER_UNIFORMS {
                return Err(Error::new(format!(
                    "material shader accepts at most {MAX_SHADER_UNIFORMS} uniforms, not {}",
                    items.len()
                )));
            }
            for (index, item) in items.iter().enumerate() {
                let (vec, _) = shader_uniform_value(item, &format!("material shader uniform[{index}]"))?;
                shader.uniforms[index] = vec;
            }
        }
        Some(Value::Object(map)) => {
            if map.len() > MAX_SHADER_UNIFORMS {
                return Err(Error::new(format!(
                    "material shader accepts at most {MAX_SHADER_UNIFORMS} uniforms, not {}",
                    map.len()
                )));
            }
            let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            for (index, (name, item)) in sorted.into_iter().enumerate() {
                let (vec, kind) = shader_uniform_value(item, &format!("material shader uniform \"{name}\""))?;
                shader.uniforms[index] = vec;
                shader.uniform_layout.push((name.to_owned(), kind));
            }
        }
        Some(_) => return Err(Error::new("material shader uniforms must be an object or array")),
    }
    if let Some(maps_val) = fields.get("maps").filter(|v| !v.is_null()) {
        let map = object(maps_val, "material shader maps")?;
        if map.len() > MAX_SHADER_MAPS {
            return Err(Error::new(format!(
                "material shader accepts at most {MAX_SHADER_MAPS} maps, not {}",
                map.len()
            )));
        }
        let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
        for (name, entry) in sorted {
            let is_color = match entry {
                Value::Object(obj) => flag(obj.get("color"), &format!("material shader maps.{name} color"), false)?,
                _ => false,
            };
            let linear = !is_color;
            if let Some(tex) = texture_field(Some(entry), &format!("material shader maps.{name}"), linear, assets)? {
                shader.maps.push((name.to_owned(), tex));
            }
        }
    }
    if check_mesh {
        shader.check()?;
    }
    Ok(Some(shader))
}

fn shader_uniform_value(value: &Value, what: &str) -> Result<(Vec4, ShaderUniformKind)> {
    match value {
        Value::Number(_) => Ok((Vec4::new(number(Some(value), what)?, 0.0, 0.0, 0.0), ShaderUniformKind::Float)),
        Value::Object(map) if map.len() == 1 && map.contains_key("color") => {
            Ok((color4(map.get("color"), what)?, ShaderUniformKind::Vec4))
        }
        Value::Array(items) => match items.as_slice() {
            [x, y] => {
                Ok((Vec4::new(number(Some(x), what)?, number(Some(y), what)?, 0.0, 0.0), ShaderUniformKind::Vec2))
            }
            [x, y, z] => Ok((
                Vec4::new(number(Some(x), what)?, number(Some(y), what)?, number(Some(z), what)?, 0.0),
                ShaderUniformKind::Vec3,
            )),
            [x, y, z, w] => Ok((
                Vec4::new(
                    number(Some(x), what)?,
                    number(Some(y), what)?,
                    number(Some(z), what)?,
                    number(Some(w), what)?,
                ),
                ShaderUniformKind::Vec4,
            )),
            _ => Err(Error::new(format!("{what} array must have 2, 3 or 4 numbers, not {}", items.len()))),
        },
        _ => Err(Error::new(format!("{what} must be a finite number, color, or 2-4 element array"))),
    }
}

fn procedural_texture(
    kind: &Value,
    fields: &Map<String, Value>,
    what: &str,
    linear: bool,
    assets: &mut dyn Assets,
) -> Result<Arc<Texture>> {
    let kind = kind
        .as_str()
        .and_then(Kind::named)
        .ok_or_else(|| Error::new(format!("{what} procedural must be wood, marble, brick or concrete, not {kind}")))?;
    let seed = match fields.get("seed").filter(|v| !v.is_null()) {
        Some(value) => u32_range(Some(value), &format!("{what} seed"), 0, u32::MAX)?,
        None => 0,
    };
    let size = match fields.get("size").filter(|v| !v.is_null()) {
        Some(value) => u32_range(Some(value), &format!("{what} size"), procedural::MIN_SIZE, procedural::MAX_SIZE)?,
        None => procedural::DEFAULT_SIZE,
    };
    let colors = match fields.get("colors").filter(|v| !v.is_null()) {
        None => kind.colors(),
        Some(value) => {
            let wrong = || Error::new(format!("{what} colors must be two colors"));
            let [first, second] = value.as_array().map(Vec::as_slice).ok_or_else(wrong)? else {
                return Err(wrong());
            };
            let color = |value: &Value| -> Result<[f32; 3]> {
                let channels = numbers(Some(value), &format!("{what} colors"))?;
                match channels[..] {
                    [r, g, b] | [r, g, b, _] => Ok([r, g, b]),
                    _ => Err(wrong()),
                }
            };
            [color(first)?, color(second)?]
        }
    };
    let procedural = Procedural { kind, seed, size, colors };
    assets.derived_texture(procedural.key(linear), &mut || procedural.texture(linear))
}

fn texture_field(
    value: Option<&Value>,
    what: &str,
    linear: bool,
    assets: &mut dyn Assets,
) -> Result<Option<Arc<Texture>>> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let (base, repeat, offset, rotation, wrap, filter, flip_y, anisotropy, mipmaps) = match value {
        Value::String(src) => {
            (load_texture_src(src, linear, assets)?, Vec2::ONE, Vec2::ZERO, 0.0, None, None, None, None, None)
        }
        Value::Object(fields) => {
            let repeat = match fields.get("repeat").filter(|v| !v.is_null()) {
                Some(v) => vec2_pair(Some(v), &format!("{what} repeat"))?,
                None => Vec2::ONE,
            };
            let offset = match fields.get("offset").filter(|v| !v.is_null()) {
                Some(v) => vec2_pair(Some(v), &format!("{what} offset"))?,
                None => Vec2::ZERO,
            };
            let rotation = match fields.get("rotation").filter(|v| !v.is_null()) {
                Some(v) => number(Some(v), &format!("{what} rotation"))?,
                None => 0.0,
            };
            let wrap = match fields.get("wrap").filter(|v| !v.is_null()) {
                None => None,
                Some(v) => match text(Some(v), &format!("{what} wrap"))? {
                    "repeat" => Some(TextureWrap::Repeat),
                    "clamp" => Some(TextureWrap::ClampToEdge),
                    "mirror" => Some(TextureWrap::MirroredRepeat),
                    other => {
                        return Err(Error::new(format!(
                            "{what} wrap must be repeat, clamp or mirror, not \"{other}\""
                        )));
                    }
                },
            };
            let filter = match fields.get("filter").filter(|v| !v.is_null()) {
                None => None,
                Some(v) => match text(Some(v), &format!("{what} filter"))? {
                    "linear" => Some(TextureFilter::Linear),
                    "nearest" => Some(TextureFilter::Nearest),
                    other => {
                        return Err(Error::new(format!("{what} filter must be linear or nearest, not \"{other}\"")));
                    }
                },
            };
            let flip_y = match fields.get("flipY").filter(|v| !v.is_null()) {
                Some(v) => Some(flag(Some(v), &format!("{what} flipY"), false)?),
                None => None,
            };
            let anisotropy = if let Some(v) = fields.get("maxAnisotropy").filter(|v| !v.is_null()) {
                Some(u32_range(Some(v), &format!("{what} maxAnisotropy"), 1, 16)? as u16)
            } else if let Some(v) = fields.get("anisotropy").filter(|v| !v.is_null()) {
                Some(u32_range(Some(v), &format!("{what} anisotropy"), 1, 16)? as u16)
            } else {
                None
            };
            let mipmaps = match fields.get("mipmaps").filter(|v| !v.is_null()) {
                Some(v) => Some(flag(Some(v), &format!("{what} mipmaps"), false)?),
                None => None,
            };
            let tex = if let Some(kind) = fields.get("procedural").filter(|v| !v.is_null()) {
                procedural_texture(kind, fields, what, linear, assets)?
            } else if let Some(src) = fields.get("src").and_then(Value::as_str) {
                load_texture_src(src, linear, assets)?
            } else if let Some(svg) = fields.get("svg").and_then(Value::as_str) {
                let width = u32_range(fields.get("width"), &format!("{what} width"), 1, 8192)?;
                let height = u32_range(fields.get("height"), &format!("{what} height"), 1, 8192)?;
                let embeds = parse_svg_embeds(fields.get("embeds"), what)?;
                assets.svg_texture(svg, width, height, &embeds)?
            } else if let Some(scene_val) = fields.get("scene").filter(|v| !v.is_null()) {
                let width = u32_range(fields.get("width"), &format!("{what} width"), 1, 8192)?;
                let height = u32_range(fields.get("height"), &format!("{what} height"), 1, 8192)?;
                let scene_json = match scene_val {
                    Value::String(s) => s.clone(),
                    Value::Object(_) => serde_json::to_string(scene_val)
                        .map_err(|e| Error::new(format!("{what} scene is not serializable: {e}")))?,
                    _ => return Err(Error::new(format!("{what} scene must be an object or JSON string"))),
                };
                assets.scene_texture(&scene_json, width, height)?
            } else if let Some(canvas_val) = fields.get("canvas").filter(|v| !v.is_null()) {
                let name = text(Some(canvas_val), &format!("{what} canvas"))?;
                if name.is_empty() {
                    return Err(Error::new(format!("{what} canvas must not be empty")));
                }
                let width = u32_range(fields.get("width"), &format!("{what} width"), 1, 8192)?;
                let height = u32_range(fields.get("height"), &format!("{what} height"), 1, 8192)?;
                assets.canvas_texture(name, width, height, linear)?
            } else {
                return Err(Error::new(format!("{what} object must have src, svg, scene, canvas, or procedural")));
            };
            (tex, repeat, offset, rotation, wrap, filter, flip_y, anisotropy, mipmaps)
        }
        _ => return Err(Error::new(format!("{what} must be a string or texture spec object"))),
    };
    let needs_linear = linear && !base.linear;
    let needs_repeat = repeat != base.repeat;
    let needs_offset = offset != base.offset;
    let needs_rotation = rotation != base.rotation;
    let needs_wrap = wrap.is_some_and(|w| base.wrap_u != w || base.wrap_v != w);
    let needs_filter = filter.is_some_and(|f| base.filter != f);
    let needs_flip_y = flip_y.is_some_and(|f| base.flip_y != f);
    let needs_anisotropy = anisotropy.is_some_and(|a| base.anisotropy != a);
    let needs_mipmaps = mipmaps.is_some_and(|m| base.mipmaps != Some(m));
    let needs_placing = needs_repeat
        || needs_offset
        || needs_rotation
        || needs_wrap
        || needs_filter
        || needs_flip_y
        || needs_anisotropy
        || needs_mipmaps;
    let place = |texture: &Texture| {
        let mut t = texture.clone();
        if needs_repeat {
            t = t.with_repeat(repeat);
        }
        if wrap.is_some() || filter.is_some() {
            let wrap_u = wrap.unwrap_or(t.wrap_u);
            let wrap_v = wrap.unwrap_or(t.wrap_v);
            let tex_filter = filter.unwrap_or(t.filter);
            t = t.with_sampler(wrap_u, wrap_v, tex_filter);
        }
        if needs_offset {
            t = t.with_offset(offset);
        }
        if needs_rotation {
            t = t.with_rotation(rotation);
        }
        if let Some(flip_y) = flip_y {
            t.flip_y = flip_y;
        }
        if let Some(anisotropy) = anisotropy {
            t.anisotropy = anisotropy;
        }
        if let Some(mipmaps) = mipmaps {
            t.mipmaps = Some(mipmaps);
        }
        t
    };
    let reusable = has_reusable_source(value);
    let source = if !needs_linear {
        base.clone()
    } else if reusable {
        assets.variant_texture(variant_key(&base, true), &mut || Ok(base.as_linear_data()))?
    } else {
        Arc::new(base.as_linear_data())
    };
    if !needs_placing {
        return Ok(Some(source));
    }
    if !reusable {
        return Ok(Some(Arc::new(place(&source))));
    }
    assets.variant_texture(variant_key(&place(&base), needs_linear), &mut || Ok(place(&source))).map(Some)
}

// why: svg, scene and canvas pictures can change every frame, and a data URI is decoded again on every parse.
fn has_reusable_source(value: &Value) -> bool {
    let src = match value {
        Value::Object(fields) if fields.get("procedural").is_some_and(|kind| !kind.is_null()) => return true,
        Value::Object(fields) => fields.get("src").and_then(Value::as_str),
        other => other.as_str(),
    };
    src.is_some_and(|src| !src.starts_with("data:"))
}

fn load_texture_src(src: &str, linear: bool, assets: &mut dyn Assets) -> Result<Arc<Texture>> {
    if src.starts_with("data:") {
        let bytes = crate::gltf_model::decode_data_uri(src)?;
        let tex = if linear { Texture::from_encoded_linear(&bytes)? } else { Texture::from_encoded(&bytes)? };
        Ok(Arc::new(tex))
    } else {
        assets.texture(src)
    }
}

fn parse_svg_embeds(value: Option<&Value>, what: &str) -> Result<Vec<(String, SvgEmbed)>> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let map = object(value, &format!("{what} embeds"))?;
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        let entry = &map[key];
        let embed = match entry {
            Value::String(src) => SvgEmbed::Image(src.clone()),
            Value::Object(obj) => {
                let scene_val = field(obj, "scene", &format!("{what} embeds.{key}"))?;
                let scene_json = match scene_val {
                    Value::String(s) => s.clone(),
                    Value::Object(_) => serde_json::to_string(scene_val)
                        .map_err(|e| Error::new(format!("{what} embeds.{key} scene: {e}")))?,
                    _ => return Err(Error::new(format!("{what} embeds.{key} scene must be an object or string"))),
                };
                let width = u32_range(obj.get("width"), &format!("{what} embeds.{key} width"), 1, 8192)?;
                let height = u32_range(obj.get("height"), &format!("{what} embeds.{key} height"), 1, 8192)?;
                SvgEmbed::Scene { scene_json, width, height }
            }
            _ => return Err(Error::new(format!("{what} embeds.{key} must be a string or {{ scene, width, height }}"))),
        };
        out.push((key.clone(), embed));
    }
    Ok(out)
}

fn baked_instances(value: &Value, colors: Option<Vec<Vec4>>, assets: &mut dyn Assets) -> Result<Vec<Instance>> {
    let poses = BakedPoses::read(object(value, "instances.baked")?, assets)?;
    let track = poses.track(TrackKind::Pose)?;
    if let Some(colors) = &colors
        && colors.len() != track.items as usize
    {
        return Err(Error::new(format!(
            "instances.colors length {} must match the {} items of track \"{}\"",
            colors.len(),
            track.items,
            poses.name
        )));
    }
    let mut out = Vec::with_capacity(track.items as usize);
    for item in 0..track.items {
        let Some(matrix) = poses.bake.matrix(track, item, poses.at) else { continue };
        check_transform(&matrix)?;
        let color = colors.as_ref().map_or(Vec4::ONE, |colors| colors[item as usize]);
        out.push(Instance { matrix, color, attrs: Vec4::ZERO });
    }
    Ok(out)
}

fn parse_instances(value: &Value, assets: &mut dyn Assets) -> Result<Vec<Instance>> {
    let fields = object(value, "instances")?;
    let colors: Option<Vec<Vec4>> = match fields.get("colors").filter(|v| !v.is_null()) {
        Some(v) => Some(rgba_list(v, "instances.colors")?),
        None => None,
    };
    if let Some(baked) = fields.get("baked").filter(|v| !v.is_null()) {
        return baked_instances(baked, colors, assets);
    }
    let mats_arr = fields
        .get("matrices")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::new("instances.matrices must be an array of 16-number matrices"))?;
    if let Some(c) = &colors
        && c.len() != mats_arr.len()
    {
        return Err(Error::new(format!(
            "instances.colors length {} must match instances.matrices length {}",
            c.len(),
            mats_arr.len()
        )));
    }
    let attr_cols: Vec<Vec<f32>> = match fields.get("attributes").filter(|v| !v.is_null()) {
        None => Vec::new(),
        Some(Value::Object(map)) => {
            if map.len() > 4 {
                return Err(Error::new(format!(
                    "instances.attributes accepts at most 4 attributes, not {}",
                    map.len()
                )));
            }
            let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let mut cols = Vec::with_capacity(sorted.len());
            for (name, val) in sorted {
                let vals = numbers(Some(val), &format!("instances.attributes.{name}"))?;
                if vals.len() != mats_arr.len() {
                    return Err(Error::new(format!(
                        "instances.attributes.{name} length {} must match instances.matrices length {}",
                        vals.len(),
                        mats_arr.len()
                    )));
                }
                cols.push(vals);
            }
            cols
        }
        Some(_) => return Err(Error::new("instances.attributes must be an object")),
    };
    let mut out = Vec::with_capacity(mats_arr.len());
    for (i, m_val) in mats_arr.iter().enumerate() {
        let m = matrix(Some(m_val))?;
        check_transform(&m)?;
        let color = colors.as_ref().map_or(Vec4::ONE, |c| c[i]);
        let mut attrs = [0.0f32; 4];
        for (slot, col) in attrs.iter_mut().zip(&attr_cols) {
            *slot = col[i];
        }
        out.push(Instance { matrix: m, color, attrs: Vec4::from_array(attrs) });
    }
    Ok(out)
}

fn baked_of(value: Option<&Value>) -> Option<&Value> {
    value.and_then(|value| value.get("baked")).filter(|value| !value.is_null())
}

fn stored_list(value: Option<&Value>, assets: &mut dyn Assets) -> Result<Option<Arc<[f64]>>> {
    match value.and_then(|value| value.get("stored")) {
        Some(id) => assets.stored(text(Some(id), "stored list")?).map(Some),
        None => Ok(None),
    }
}

fn stored_numbers(value: Option<&Value>, what: &str, assets: &mut dyn Assets) -> Result<Option<Vec<f32>>> {
    let Some(list) = stored_list(value, assets)? else { return Ok(None) };
    list.iter().map(|&item| single(item, what)).collect::<Result<_>>().map(Some)
}

fn vectors(value: Option<&Value>, what: &str, assets: &mut dyn Assets) -> Result<Vec<Vec3>> {
    match stored_numbers(value, what, assets)? {
        Some(values) => triples(&values, what),
        None => points3_any(value, what),
    }
}

fn colors_or_none(value: Option<&Value>, what: &str, assets: &mut dyn Assets) -> Result<Vec<Vec4>> {
    let Some(value) = value.filter(|value| !value.is_null()) else { return Ok(Vec::new()) };
    match stored_numbers(Some(value), what, assets)? {
        Some(values) => rgba_groups(&values, what),
        None => rgba_list(value, what),
    }
}

fn positions(value: Option<&Value>, what: &str, assets: &mut dyn Assets) -> Result<Vec<Vec3>> {
    let Some(baked) = baked_of(value) else { return vectors(value, what, assets) };
    let points = BakedPoses::read(object(baked, "positions.baked")?, assets)?;
    let track = points.track(TrackKind::Points)?;
    Ok(baked_points(&points, track, points.at))
}

fn baked_points(baked: &BakedPoses<'_>, track: &Track, at: f64) -> Vec<Vec3> {
    let mut point = [0.0; 3];
    let mut out = Vec::with_capacity(track.items as usize);
    for item in 0..track.items {
        if baked.bake.values(track, item, at, &mut point) {
            out.push(Vec3::from_array(point));
        }
    }
    out
}

fn fluid_mesh(fields: &Map<String, Value>, assets: &mut dyn Assets) -> Result<Arc<Mesh>> {
    use splashsurf_lib::{GridDecompositionParameters, Parameters, SpatialDecomposition, reconstruct_surface};

    let source =
        object(baked_of(fields.get("positions")).ok_or_else(|| Error::new("missing water bake"))?, "positions.baked")?;
    let points = BakedPoses::read(source, assets)?;
    let track = points.track(TrackKind::Points)?;
    let fluid = track.fluid.ok_or_else(|| Error::new(format!("track \"{}\" needs physics water", track.name)))?;
    let at = points.at.clamp(0.0, f64::from(points.bake.frames() - 1));
    let mut hash = blake3::Hasher::new();
    hash.update(text(source.get("key"), "baked key")?.as_bytes());
    hash.update(&[0]);
    hash.update(track.name.as_bytes());
    hash.update(&at.to_le_bytes());
    let key = MeshKey::hashed("fluid", *hash.finalize().as_bytes());
    assets.mesh(key, &mut || {
        let mut particles = Vec::with_capacity(track.items as usize);
        for item in 0..track.items {
            let mut particle = [0.0; 3];
            if points.bake.values(track, item, at, &mut particle) {
                if !particle.iter().all(|value| value.is_finite()) {
                    return Err(Error::new("non-finite water position"));
                }
                particles.push(particle.into());
            }
        }
        if particles.is_empty() {
            return Ok(Mesh::default());
        }
        let mut params = Parameters::new(fluid.drop, 4.0 * fluid.drop * fluid.smooth, 0.6 * fluid.drop);
        // why: splashsurf guarantees the same surface across thread counts only with SIMD off and uniform decomposition forced.
        params.enable_simd = false;
        params.spatial_decomposition = SpatialDecomposition::UniformGrid(GridDecompositionParameters {
            subdomain_num_cubes_per_dim: 64,
            auto_disable: false,
        });
        let surface = reconstruct_surface::<i64, f32>(&particles, &params)
            .map_err(|error| Error::new(format!("water surface reconstruction failed: {error}")))?
            .mesh;
        let positions: Vec<_> = surface.vertices.iter().map(|v| Vec3::new(v.x, v.y, v.z)).collect();
        let indices: Vec<_> = surface.triangles.iter().flatten().map(|&index| index as u32).collect();
        let normals = compute_vertex_normals(&positions, &indices);
        let mesh = Mesh { positions, normals, indices, ..Mesh::default() };
        mesh.check()?;
        Ok(mesh)
    })
}

fn baked_triangles(value: &Value, frame: f64, assets: &mut dyn Assets) -> Result<Vec<u32>> {
    let fields = object(value, "indices.baked")?;
    let bake = assets.bake(text(fields.get("key"), "baked key")?)?;
    let track = track_of(&bake, text(fields.get("track"), "baked track")?, TrackKind::Indices)?;
    Ok(bake.indices(track, frame.max(0.0) as u32).into_flattened())
}

fn stored_field_digest(value: Option<&Value>, assets: &mut dyn Assets) -> Option<Option<[u8; 32]>> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Some(None);
    };
    if baked_of(Some(value)).is_some() {
        return None;
    }
    let obj = value.as_object()?;
    if obj.len() != 1 {
        return None;
    }
    let id = obj.get("stored")?.as_str()?;
    assets.stored_digest(id).map(Some)
}

fn custom_mesh_stored_key(fields: &Map<String, Value>, assets: &mut dyn Assets) -> Option<MeshKey> {
    let positions = stored_field_digest(fields.get("positions"), assets)??;
    let mut hasher = blake3::Hasher::new();
    hasher.update(&positions);
    for name in ["indices", "normals", "uvs", "colors"] {
        match stored_field_digest(fields.get(name), assets)? {
            Some(digest) => {
                hasher.update(&[1]);
                hasher.update(&digest);
            }
            None => {
                hasher.update(&[0]);
            }
        }
    }
    Some(MeshKey::hashed("custom-stored", *hasher.finalize().as_bytes()))
}

fn parse_custom_mesh(fields: &Map<String, Value>, assets: &mut dyn Assets) -> Result<Mesh> {
    let frame = baked_of(fields.get("positions")).and_then(|baked| baked.get("at")).and_then(Value::as_f64);
    let positions = positions(fields.get("positions"), "custom positions", assets)?;
    if positions.is_empty() {
        return Err(Error::new("custom mesh needs at least 3 positions"));
    }
    let indices: Vec<u32> = match fields.get("indices").filter(|v| !v.is_null()) {
        Some(v) if baked_of(Some(v)).is_some() => baked_triangles(&v["baked"], frame.unwrap_or(0.0), assets)?,
        Some(v) => {
            let refused = |item: String| Error::new(format!("custom index must be a non-negative integer, not {item}"));
            if let Some(list) = stored_list(Some(v), assets)? {
                list.iter()
                    .map(|&item| index_of(item).ok_or_else(|| refused(item.to_string())))
                    .collect::<Result<_>>()?
            } else {
                let arr = v.as_array().ok_or_else(|| Error::new("custom indices must be an array of integers"))?;
                arr.iter()
                    .map(|item| {
                        item.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| refused(item.to_string()))
                    })
                    .collect::<Result<_>>()?
            }
        }
        None => (0..positions.len() as u32).collect(),
    };
    let normals: Vec<Vec3> = match fields.get("normals").filter(|v| !v.is_null()) {
        Some(v) => vectors(Some(v), "custom normals", assets)?,
        None => compute_vertex_normals(&positions, &indices),
    };
    let uvs: Vec<Vec2> = match fields.get("uvs").filter(|v| !v.is_null()) {
        Some(v) => match stored_numbers(Some(v), "custom uvs", assets)? {
            Some(values) => pairs(&values, "custom uvs")?,
            None => points2(Some(v), "custom uvs")?,
        },
        None => Vec::new(),
    };
    let colors = colors_or_none(fields.get("colors"), "custom colors", assets)?;
    let mesh = Mesh { positions, normals, uvs, colors, indices, ..Mesh::default() };
    mesh.check()?;
    Ok(mesh)
}

fn compute_vertex_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let mut normals = vec![Vec3::ZERO; positions.len()];
    for tri in indices.as_chunks::<3>().0 {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a < positions.len() && b < positions.len() && c < positions.len() {
            let face = (positions[b] - positions[a]).cross(positions[c] - positions[a]);
            normals[a] += face;
            normals[b] += face;
            normals[c] += face;
        }
    }
    for n in &mut normals {
        *n = n.try_normalize().unwrap_or(Vec3::Y);
    }
    normals
}

fn vec2_pair(value: Option<&Value>, what: &str) -> Result<Vec2> {
    let arr = value.and_then(Value::as_array).ok_or_else(|| Error::new(format!("{what} must be [x, y]")))?;
    if arr.len() != 2 {
        return Err(Error::new(format!("{what} needs 2 numbers, not {}", arr.len())));
    }
    Ok(Vec2::new(number(Some(&arr[0]), what)?, number(Some(&arr[1]), what)?))
}

fn points2(value: Option<&Value>, what: &str) -> Result<Vec<Vec2>> {
    let arr = value.and_then(Value::as_array).ok_or_else(|| Error::new(format!("{what} must be an array")))?;
    if arr.is_empty() {
        return Ok(Vec::new());
    }
    if arr[0].is_array() {
        arr.iter().map(|item| vec2_pair(Some(item), what)).collect()
    } else {
        pairs(&numbers(value, what)?, what)
    }
}

fn pairs(values: &[f32], what: &str) -> Result<Vec<Vec2>> {
    if !values.len().is_multiple_of(2) {
        return Err(Error::new(format!("{what} need two numbers per point, not {}", values.len())));
    }
    Ok(values.as_chunks::<2>().0.iter().map(|p| Vec2::new(p[0], p[1])).collect())
}

fn draw_range(value: Option<&Value>) -> Result<[f32; 2]> {
    let range = match value {
        None | Some(Value::Null) => return Ok([0.0, 1.0]),
        value @ Some(Value::Array(_)) => numbers(value, "draw")?,
        value => vec![0.0, number(value, "draw")?],
    };
    <[f32; 2]>::try_from(range).map_err(|_| Error::new("draw must be within 0..1"))
}

fn points3_any(value: Option<&Value>, what: &str) -> Result<Vec<Vec3>> {
    let arr = value.and_then(Value::as_array).ok_or_else(|| Error::new(format!("{what} must be an array")))?;
    if arr.is_empty() {
        return Ok(Vec::new());
    }
    if arr[0].is_array() { arr.iter().map(|item| vec3(Some(item), what)).collect() } else { points(value, what) }
}

fn rgba_list(value: &Value, what: &str) -> Result<Vec<Vec4>> {
    let arr = value.as_array().ok_or_else(|| Error::new(format!("{what} must be an array")))?;
    if arr.is_empty() {
        return Ok(Vec::new());
    }
    if arr[0].is_array() {
        arr.iter().map(|item| color4(Some(item), what)).collect()
    } else {
        rgba_groups(&numbers(Some(value), what)?, what)
    }
}

fn rgba_groups(values: &[f32], what: &str) -> Result<Vec<Vec4>> {
    if !values.len().is_multiple_of(4) {
        return Err(Error::new(format!("{what} need four numbers per color, not {}", values.len())));
    }
    Ok(values.as_chunks::<4>().0.iter().map(|c| srgb_color(c[0], c[1], c[2]).extend(c[3])).collect())
}

fn u32_range(value: Option<&Value>, what: &str, min: u32, max: u32) -> Result<u32> {
    match value.and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()) {
        Some(v) if (min..=max).contains(&v) => Ok(v),
        _ => Err(Error::new(format!("{what} must be a whole number from {min} to {max}"))),
    }
}

fn text_options(fields: &Map<String, Value>, assets: &mut dyn Assets) -> Result<(Text3DOptions, FontBook)> {
    let mut book = FontBook::new();
    let mut registered_family = None;
    if let Some(value) = fields.get("fontPath").or_else(|| fields.get("fontSrc")).filter(|v| !v.is_null()) {
        let src = text(Some(value), "text fontPath")?;
        let bytes = assets.font(src)?;
        registered_family = Some(book.register_bytes(bytes)?);
    }
    if let Some(value) = fields.get("fontData").filter(|v| !v.is_null()) {
        let encoded = text(Some(value), "text fontData")?;
        let bytes = if encoded.starts_with("data:") {
            crate::gltf_model::decode_data_uri(encoded)?
        } else {
            let compact: std::borrow::Cow<'_, str> = if encoded.bytes().any(|b| b.is_ascii_whitespace()) {
                std::borrow::Cow::Owned(encoded.chars().filter(|c| !c.is_ascii_whitespace()).collect())
            } else {
                std::borrow::Cow::Borrowed(encoded)
            };
            base64::engine::general_purpose::STANDARD
                .decode(compact.as_bytes())
                .map_err(|error| Error::new(format!("text fontData has invalid base64: {error}")))?
        };
        registered_family = Some(book.register_bytes(bytes)?);
    }

    let defaults = Text3DOptions::default();
    let size = match fields.get("size") {
        None | Some(Value::Null) => defaults.size,
        Some(value) => positive(Some(value), "text size")?,
    };
    let depth = match fields.get("depth") {
        None | Some(Value::Null) => defaults.depth,
        Some(value) => positive(Some(value), "text depth")?,
    };
    let line_height = match fields.get("lineHeight") {
        None | Some(Value::Null) => defaults.line_height,
        Some(value) => positive(Some(value), "text lineHeight")?,
    };
    let align = match fields.get("align") {
        None | Some(Value::Null) => defaults.align,
        Some(value) => match text(Some(value), "text align")? {
            "left" => TextAlign::Left,
            "center" => TextAlign::Center,
            "right" => TextAlign::Right,
            other => return Err(Error::new(format!("text align must be left, center or right, not \"{other}\""))),
        },
    };
    let font_weight = match fields.get("fontWeight") {
        None | Some(Value::Null) => defaults.font_weight,
        Some(value) => match value.as_u64().and_then(|w| u16::try_from(w).ok()) {
            Some(weight @ 1..=1000) => weight,
            _ => return Err(Error::new(format!("text fontWeight must be from 1 to 1000, not {value}"))),
        },
    };
    let font_family = match fields.get("fontFamily").or_else(|| fields.get("font")) {
        None | Some(Value::Null) => registered_family.unwrap_or(defaults.font_family),
        Some(value) => text(Some(value), "text fontFamily")?.to_owned(),
    };

    let options = Text3DOptions { size, depth, line_height, align, font_family, font_weight };
    Ok((options, book))
}

struct Background {
    color: Option<Vec4>,
    environment: bool,
}

fn background(value: Option<&Value>) -> Result<Background> {
    match value {
        None | Some(Value::Null) => Ok(Background { color: None, environment: false }),
        Some(Value::String(text)) if text == "environment" => Ok(Background { color: None, environment: true }),
        Some(_) => Ok(Background { color: Some(color4(value, "background")?), environment: false }),
    }
}

fn environment(value: Option<&Value>, assets: &mut dyn Assets) -> Result<(Environment, Option<Arc<EnvMap>>)> {
    match value.filter(|value| !value.is_null()) {
        None => Ok((Environment::Studio, None)),
        Some(Value::String(name)) => match name.as_str() {
            "studio" => Ok((Environment::Studio, None)),
            "sunset" => Ok((Environment::Sunset, None)),
            "night" => Ok((Environment::Night, None)),
            "none" => Ok((Environment::None, None)),
            other => Err(Error::new(format!(
                "environment must be studio, sunset, night, none or {{ src }}, not \"{other}\""
            ))),
        },
        Some(Value::Object(fields)) if fields.contains_key("panels") || fields.contains_key("base") => {
            if fields.contains_key("src") || fields.contains_key("sky") {
                return Err(Error::new("environment with panels takes { src } or { sky } inside base"));
            }
            let panels = panels(fields.get("panels"))?;
            let (preset, base) = environment(fields.get("base"), assets)?;
            let key = format!("panels:{}", Value::Object(fields.clone()));
            let map = assets.generated_env_map(&key, &mut || EnvMap::lightformed(base.as_deref(), preset, &panels))?;
            Ok((Environment::Studio, Some(map)))
        }
        Some(Value::Object(fields)) if fields.contains_key("sky") => {
            if fields.contains_key("src") {
                return Err(Error::new("environment takes { src } or { sky }, not both"));
            }
            let sky = sky(&fields["sky"])?;
            let map = assets.generated_env_map(&sky.key(), &mut || sky.map())?;
            Ok((Environment::Studio, Some(map)))
        }
        Some(Value::Object(fields)) => {
            let src = text(fields.get("src"), "environment src")?;
            let map = if src.starts_with("data:") {
                Arc::new(EnvMap::load(&crate::gltf_model::decode_data_uri(src)?)?)
            } else {
                assets.env_map(src)?
            };
            Ok((Environment::Studio, Some(map)))
        }
        Some(_) => Err(Error::new("environment must be a preset name or { src }")),
    }
}

fn sky(value: &Value) -> Result<Sky> {
    let fields = object(value, "environment sky")?;
    Ok(Sky {
        sun_elevation: ranged(fields.get("sunElevation"), "environment sky sunElevation", -90.0, 90.0)?,
        sun_azimuth: number(fields.get("sunAzimuth"), "environment sky sunAzimuth")?,
        turbidity: match fields.get("turbidity") {
            None | Some(Value::Null) => 3.0,
            value => ranged(value, "environment sky turbidity", 2.0, 10.0)?,
        },
    })
}

fn panels(value: Option<&Value>) -> Result<Vec<Panel>> {
    let list = value.and_then(Value::as_array).ok_or_else(|| Error::new("environment panels must be a list"))?;
    if list.len() > MAX_PANELS {
        return Err(Error::new(format!("environment panels takes at most {MAX_PANELS}, not {}", list.len())));
    }
    list.iter()
        .map(|item| {
            let fields = object(item, "environment panel")?;
            let direction = vec3(fields.get("direction"), "environment panel direction")?;
            if direction.try_normalize().is_none() {
                return Err(Error::new("environment panel direction must not be zero"));
            }
            let color = match fields.get("color") {
                None | Some(Value::Null) => Vec3::ONE,
                value => srgb3(value, "environment panel color")?,
            };
            let intensity = match fields.get("intensity") {
                None | Some(Value::Null) => 1.0,
                value => positive_or_zero(value, "environment panel intensity")?,
            };
            Ok(Panel::new(
                direction,
                ranged(fields.get("width"), "environment panel width", 0.1, 170.0)?,
                ranged(fields.get("height"), "environment panel height", 0.1, 170.0)?,
                color * intensity,
            ))
        })
        .collect()
}

fn object_id(value: &Value) -> Result<u8> {
    match object(value, "object")?.get("objectId").filter(|value| !value.is_null()) {
        None => Ok(0),
        value => Ok(u32_range(value, "objectId", 1, 255)? as u8),
    }
}

fn output(value: Option<&Value>) -> Result<Output> {
    let unknown = || Error::new("output must be color, normal, objectId, depth or matte");
    let output = match value {
        None | Some(Value::Null) => Output::Color,
        Some(Value::String(name)) => match name.as_str() {
            "color" => Output::Color,
            "normal" => Output::Normal,
            "objectId" => Output::ObjectId,
            _ => return Err(unknown()),
        },
        Some(Value::Object(fields)) => match fields.get("kind").and_then(Value::as_str) {
            Some("depth") => Output::Depth {
                near: number(fields.get("near"), "output near")?,
                far: number(fields.get("far"), "output far")?,
            },
            Some("matte") => {
                let ids = fields
                    .get("ids")
                    .and_then(Value::as_array)
                    .ok_or_else(|| Error::new("output matte needs ids from 1 to 255"))?;
                let ids = ids
                    .iter()
                    .map(|id| u32_range(Some(id), "output matte id", 1, 255).map(|id| id as u8))
                    .collect::<Result<_>>()?;
                Output::Matte { ids }
            }
            _ => return Err(unknown()),
        },
        Some(_) => return Err(unknown()),
    };
    output.check()?;
    Ok(output)
}

fn outputs(value: Option<&Value>) -> Result<Vec<(String, Output)>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let read = |(name, kind): (&String, &Value)| {
        let output = output(Some(kind)).map_err(|error| Error::new(format!("outputs {name}: {}", error.message())))?;
        Ok((name.clone(), output))
    };
    object(value, "outputs")?.iter().map(read).collect()
}

fn quality(value: Option<&Value>) -> Result<Option<PathTrace>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let fields = object(value, "quality")?;
    let mut path = PathTrace::default();
    for (name, value) in fields.iter().filter(|(_, value)| !value.is_null()) {
        let read = |min, max| u32_range(Some(value), &format!("quality {name}"), min, max);
        match name.as_str() {
            "mode" => {}
            "samples" => path.samples = read(1, MAX_PATH_SAMPLES)?,
            "bounces" => path.bounces = read(1, MAX_PATH_BOUNCES)?,
            "seed" => path.seed = read(0, u32::MAX)?,
            "denoise" => path.denoise = flag(Some(value), "quality denoise", path.denoise)?,
            "caustics" => path.caustics = flag(Some(value), "quality caustics", false)?,
            other => {
                return Err(Error::new(format!(
                    "quality takes mode, samples, bounces, seed, denoise and caustics, not \"{other}\""
                )));
            }
        }
    }
    match fields.get("mode").and_then(Value::as_str) {
        Some("path") => Ok(Some(path)),
        _ => Err(Error::new("quality mode must be \"path\"")),
    }
}

fn tone_mapping(value: Option<&Value>) -> Result<ToneMapping> {
    match value.and_then(Value::as_str).unwrap_or("aces") {
        "aces" => Ok(ToneMapping::Aces),
        "neutral" => Ok(ToneMapping::Neutral),
        "agx" => Ok(ToneMapping::AgX),
        "reinhard" => Ok(ToneMapping::Reinhard),
        "cineon" => Ok(ToneMapping::Cineon),
        "linear" => Ok(ToneMapping::Linear),
        other => Err(Error::new(format!(
            "toneMapping must be aces, neutral, agx, reinhard, cineon or linear, not \"{other}\""
        ))),
    }
}

fn output_color_space(value: Option<&Value>) -> Result<OutputColorSpace> {
    match value.and_then(Value::as_str).unwrap_or("srgb") {
        "srgb" => Ok(OutputColorSpace::Srgb),
        "display-p3" => Ok(OutputColorSpace::DisplayP3),
        "rec2020" => Ok(OutputColorSpace::Rec2020),
        other => Err(Error::new(format!("outputColorSpace must be srgb, display-p3 or rec2020, not \"{other}\""))),
    }
}

fn shadow_map_type(value: Option<&Value>) -> Result<ShadowMapType> {
    match value.and_then(Value::as_str).unwrap_or("pcf") {
        "basic" => Ok(ShadowMapType::Basic),
        "pcf" => Ok(ShadowMapType::Pcf),
        "pcfSoft" => Ok(ShadowMapType::PcfSoft),
        "vsm" => Ok(ShadowMapType::Vsm),
        "pcss" => Ok(ShadowMapType::Pcss),
        other => Err(Error::new(format!("shadowMapType must be basic, pcf, pcfSoft, vsm or pcss, not \"{other}\""))),
    }
}

fn light_probe(fields: &Map<String, Value>) -> Result<([Vec3; 9], f32)> {
    let list = fields
        .get("sh")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::new("sh must be an array of 9 [r, g, b] triples"))?;
    if list.len() != 9 {
        return Err(Error::new(format!("sh must have 9 [r, g, b] triples, not {}", list.len())));
    }
    let mut sh = [Vec3::ZERO; 9];
    for (slot, item) in sh.iter_mut().zip(list) {
        *slot = vec3(Some(item), "lightProbe sh")?;
    }
    let intensity = match fields.get("intensity").filter(|v| !v.is_null()) {
        Some(v) => positive_or_zero(Some(v), "lightProbe intensity")?,
        None => 1.0,
    };
    Ok((sh, intensity))
}

fn fog(value: Option<&Value>) -> Result<Option<Fog>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let fields = object(value, "fog")?;
    let color = match fields.get("color") {
        None | Some(Value::Null) => Vec3::ONE,
        Some(_) => color3(fields.get("color"), "fog color")?,
    };
    match text(fields.get("type"), "fog type")? {
        "linear" => {
            let near = positive_or_zero(fields.get("near"), "fog near")?;
            let far = positive(fields.get("far"), "fog far")?;
            if far <= near {
                return Err(Error::new(format!("fog far {far} must be past its near {near}")));
            }
            Ok(Some(Fog::Linear { near, far, color }))
        }
        "exp2" => Ok(Some(Fog::Exp2 { density: positive(fields.get("density"), "fog density")?, color })),
        "height" => {
            let density = positive_or_zero(fields.get("density"), "fog density")?;
            let base_y = match fields.get("baseY") {
                None | Some(Value::Null) => 0.0,
                value => number(value, "fog baseY")?,
            };
            let falloff = match fields.get("falloff") {
                None | Some(Value::Null) => 1.0,
                value => positive(value, "fog falloff")?,
            };
            Ok(Some(Fog::Height { density, base_y, falloff, color }))
        }
        other => Err(Error::new(format!("fog type must be linear, exp2 or height, not \"{other}\""))),
    }
}

fn bloom(value: Option<&Value>) -> Result<Option<Bloom>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let fields = object(value, "bloom")?;
    let mut bloom = Bloom::default();
    if let Some(value) = fields.get("threshold").filter(|value| !value.is_null()) {
        bloom.threshold = positive_or_zero(Some(value), "bloom threshold")?;
    }
    if let Some(value) = fields.get("intensity").filter(|value| !value.is_null()) {
        bloom.intensity = positive_or_zero(Some(value), "bloom intensity")?;
    }
    if let Some(value) = fields.get("radius").filter(|value| !value.is_null()) {
        bloom.radius = unit(Some(value), "bloom radius")?;
    }
    Ok(Some(bloom))
}

fn ssao(value: Option<&Value>) -> Result<Option<Ssao>> {
    match value {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(Some(Ssao::default())),
        Some(Value::Object(fields)) => {
            let mut ssao = Ssao::default();
            if let Some(value) = fields.get("radius").filter(|value| !value.is_null()) {
                ssao.radius = positive(Some(value), "ssao radius")?;
            }
            if let Some(value) = fields.get("intensity").filter(|value| !value.is_null()) {
                ssao.intensity = positive_or_zero(Some(value), "ssao intensity")?;
            }
            if let Some(value) = fields.get("bias").filter(|value| !value.is_null()) {
                ssao.bias = positive_or_zero(Some(value), "ssao bias")?;
            }
            Ok(Some(ssao))
        }
        Some(_) => Err(Error::new("ssao must be a boolean or an object")),
    }
}

fn dof(value: Option<&Value>) -> Result<Option<Dof>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let fields = object(value, "dof")?;
    let mut dof = Dof::default();
    if let Some(value) = fields.get("focusDistance").filter(|value| !value.is_null()) {
        dof.focus_distance = positive(Some(value), "dof focusDistance")?;
    }
    if let Some(value) = fields.get("aperture").filter(|value| !value.is_null()) {
        dof.aperture = positive_or_zero(Some(value), "dof aperture")?;
    }
    if let Some(value) = fields.get("maxBlur").filter(|value| !value.is_null()) {
        dof.max_blur = ranged(Some(value), "dof maxBlur", 0.0, 0.1)?;
    }
    if let Some(value) = fields.get("blades").filter(|value| !value.is_null()) {
        dof.blades = whole(value, "dof blades")?;
    }
    if let Some(value) = fields.get("bladeRotation").filter(|value| !value.is_null()) {
        dof.blade_rotation = number(Some(value), "dof bladeRotation")?;
    }
    if let Some(value) = fields.get("squeeze").filter(|value| !value.is_null()) {
        dof.squeeze = positive(Some(value), "dof squeeze")?;
    }
    if let Some(value) = fields.get("samples").filter(|value| !value.is_null()) {
        let (least, most) = (MIN_DOF_SAMPLES, MAX_DOF_SAMPLES);
        dof.samples = value
            .as_f64()
            .filter(|count| count.fract() == 0.0 && (f64::from(least)..=f64::from(most)).contains(count))
            .map(|count| count as u32)
            .ok_or_else(|| {
                Error::new(format!("dof samples must be a whole number from {least} to {most}, not {value}"))
            })?;
    }
    Ok(Some(dof))
}

fn lens(value: Option<&Value>) -> Result<Option<LensBend>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let fields = object(value, "lens")?;
    let bend = match text(fields.get("type"), "lens type")? {
        "radial" => {
            let term = |name: &str| match fields.get(name).filter(|value| !value.is_null()) {
                Some(value) => number(Some(value), &format!("lens {name}")),
                None => Ok(0.0),
            };
            LensBend::Radial { k1: term("k1")?, k2: term("k2")? }
        }
        "panini" => LensBend::Panini { amount: number(fields.get("amount"), "lens amount")? },
        other => return Err(Error::new(format!("lens type must be radial or panini, not \"{other}\""))),
    };
    Ok(Some(bend))
}

fn god_rays(value: Option<&Value>) -> Result<Option<GodRays>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let fields = object(value, "godRays")?;
    let mut rays = GodRays { position: vec3(fields.get("position"), "godRays position")?, ..GodRays::default() };
    if let Some(value) = fields.get("intensity").filter(|value| !value.is_null()) {
        rays.intensity = positive_or_zero(Some(value), "godRays intensity")?;
    }
    if let Some(value) = fields.get("decay").filter(|value| !value.is_null()) {
        rays.decay = ranged(Some(value), "godRays decay", 0.0, 1.0)?;
    }
    if let Some(value) = fields.get("samples").filter(|value| !value.is_null()) {
        rays.samples = whole(value, "godRays samples")?;
    }
    Ok(Some(rays))
}

fn whole(value: &Value, what: &str) -> Result<u32> {
    value
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| Error::new(format!("{what} must be a whole number")))
}

fn post(value: Option<&Value>, assets: &mut dyn Assets) -> Result<Option<PostFx>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let fields = object(value, "post")?;
    let mut post = PostFx::default();
    if let Some(value) = fields.get("vignette").filter(|value| !value.is_null()) {
        post.vignette = unit(Some(value), "post vignette")?;
    }
    if let Some(value) = fields.get("chromaticAberration").filter(|value| !value.is_null()) {
        post.chromatic_aberration = ranged(Some(value), "post chromaticAberration", 0.0, 0.05)?;
    }
    if let Some(value) = fields.get("saturation").filter(|value| !value.is_null()) {
        post.saturation = ranged(Some(value), "post saturation", 0.0, 3.0)?;
    }
    if let Some(value) = fields.get("contrast").filter(|value| !value.is_null()) {
        post.contrast = ranged(Some(value), "post contrast", 0.0, 3.0)?;
    }
    if let Some(value) = fields.get("grain").filter(|value| !value.is_null()) {
        post.grain = ranged(Some(value), "post grain", 0.0, 0.5)?;
    }
    if let Some(value) = fields.get("grainSeed").filter(|value| !value.is_null()) {
        post.grain_seed = value.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| {
            Error::new(format!("post grainSeed must be a whole number from 0 to {}, not {value}", u32::MAX))
        })?;
    }
    if let Some(value) = fields.get("lut").filter(|value| !value.is_null()) {
        let src = text(Some(value), "post lut")?;
        if src.is_empty() {
            return Err(Error::new("post lut must not be empty"));
        }
        let lut = if src.starts_with("data:") {
            let bytes = crate::gltf_model::decode_data_uri(src)
                .map_err(|error| Error::new(format!("post lut: {}", error.message())))?;
            Arc::new(Lut3D::from_bytes(&bytes)?)
        } else {
            assets.lut(src)?
        };
        post.lut = Some(lut);
    }
    if let Some(value) = fields.get("lutIntensity").filter(|value| !value.is_null()) {
        post.lut_intensity = unit(Some(value), "post lutIntensity")?;
    }
    if let Some(value) = fields.get("halation").filter(|value| !value.is_null()) {
        post.halation = unit(Some(value), "post halation")?;
    }
    if let Some(value) = fields.get("halationThreshold").filter(|value| !value.is_null()) {
        post.halation_threshold = unit(Some(value), "post halationThreshold")?;
    }
    if let Some(value) = fields.get("aa").filter(|value| !value.is_null()) {
        match text(Some(value), "post aa")? {
            "none" => {
                post.fxaa = false;
                post.smaa = false;
            }
            "fxaa" => {
                post.fxaa = true;
                post.smaa = false;
            }
            "smaa" => {
                post.fxaa = false;
                post.smaa = true;
            }
            other => return Err(Error::new(format!("post aa must be none, fxaa or smaa, not \"{other}\""))),
        }
    }
    if let Some(value) = fields.get("sharpen").filter(|value| !value.is_null()) {
        post.sharpen = ranged(Some(value), "post sharpen", 0.0, 4.0)?;
    }
    if let Some(value) = fields.get("outline").filter(|value| !value.is_null()) {
        let outline = object(value, "post outline")?;
        post.outline_thickness = match outline.get("thickness").filter(|v| !v.is_null()) {
            Some(v) => positive_or_zero(Some(v), "post outline thickness")?,
            None => 1.0,
        };
        if let Some(v) = outline.get("color").filter(|v| !v.is_null()) {
            post.outline_color = color3(Some(v), "post outline color")?;
        }
        if let Some(v) = outline.get("threshold").filter(|v| !v.is_null()) {
            post.outline_threshold = positive_or_zero(Some(v), "post outline threshold")?;
        }
    }
    if let Some(value) = fields.get("halftone").filter(|value| !value.is_null()) {
        let halftone = object(value, "post halftone")?;
        if let Some(v) = halftone.get("scale").filter(|v| !v.is_null()) {
            post.halftone_scale = positive_or_zero(Some(v), "post halftone scale")?;
        }
        if let Some(v) = halftone.get("angle").filter(|v| !v.is_null()) {
            post.halftone_angle = number(Some(v), "post halftone angle")?.to_radians();
        }
        if let Some(v) = halftone.get("dotSize").filter(|v| !v.is_null()) {
            post.halftone_dot_size = positive_or_zero(Some(v), "post halftone dotSize")?;
        }
    }
    if let Some(value) = fields.get("glitch").filter(|value| !value.is_null()) {
        let glitch = object(value, "post glitch")?;
        if let Some(v) = glitch.get("amount").filter(|v| !v.is_null()) {
            post.glitch = unit(Some(v), "post glitch amount")?;
        }
        if let Some(v) = glitch.get("seed").filter(|v| !v.is_null()) {
            post.glitch_seed = number(Some(v), "post glitch seed")?;
        }
    }
    if let Some(value) = fields.get("tiltShift").filter(|value| !value.is_null()) {
        let tilt = object(value, "post tiltShift")?;
        if let Some(v) = tilt.get("focus").filter(|v| !v.is_null()) {
            post.tilt_shift_focus = unit(Some(v), "post tiltShift focus")?;
        }
        if let Some(v) = tilt.get("range").filter(|v| !v.is_null()) {
            post.tilt_shift_range = unit(Some(v), "post tiltShift range")?;
        }
        if let Some(v) = tilt.get("blur").filter(|v| !v.is_null()) {
            post.tilt_shift_blur = positive_or_zero(Some(v), "post tiltShift blur")?;
        }
    }
    if let Some(value) = fields.get("anamorphicFlare").filter(|value| !value.is_null()) {
        let flare = object(value, "post anamorphicFlare")?;
        if let Some(v) = flare.get("threshold").filter(|v| !v.is_null()) {
            post.anamorphic_threshold = positive_or_zero(Some(v), "post anamorphicFlare threshold")?;
        }
        if let Some(v) = flare.get("intensity").filter(|v| !v.is_null()) {
            post.anamorphic_intensity = positive_or_zero(Some(v), "post anamorphicFlare intensity")?;
        }
        if let Some(v) = flare.get("length").filter(|v| !v.is_null()) {
            post.anamorphic_length = positive_or_zero(Some(v), "post anamorphicFlare length")?;
        }
        if let Some(v) = flare.get("color").filter(|v| !v.is_null()) {
            post.anamorphic_color = color3(Some(v), "post anamorphicFlare color")?;
        }
    }
    if let Some(value) = fields.get("ssr").filter(|value| !value.is_null()) {
        let ssr = object(value, "post ssr")?;
        if let Some(v) = ssr.get("strength").filter(|v| !v.is_null()) {
            post.ssr_strength = unit(Some(v), "post ssr strength")?;
        }
        if let Some(v) = ssr.get("maxDistance").filter(|v| !v.is_null()) {
            post.ssr_max_distance = positive(Some(v), "post ssr maxDistance")?;
        }
    }
    if let Some(value) = fields.get("gtao").filter(|value| !value.is_null()) {
        post.gtao = flag(Some(value), "post gtao", false)?;
    }
    Ok(Some(post))
}

fn motion_blur(value: Option<&Value>) -> Result<Option<MotionBlur>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let fields = object(value, "motionBlur")?;
    let mut blur = MotionBlur::default();
    if let Some(value) = fields.get("samples").filter(|value| !value.is_null()) {
        blur.samples = u32_range(Some(value), "motionBlur samples", 1, MotionBlur::MAX_SAMPLES)?;
    }
    if let Some(value) = fields.get("shutterAngle").filter(|value| !value.is_null()) {
        blur.shutter_angle = ranged(Some(value), "motionBlur shutterAngle", 0.0, 360.0)?;
    }
    Ok(Some(blur))
}

fn antialias(value: Option<&Value>) -> Result<u32> {
    match value.and_then(Value::as_u64).unwrap_or(2) {
        samples @ (1 | 2 | 4) => Ok(samples as u32),
        other => Err(Error::new(format!("antialias must be 1, 2 or 4, not {other}"))),
    }
}

pub(crate) fn placement(fields: &Map<String, Value>) -> Result<Mat4> {
    match fields.get("matrix").filter(|value| !value.is_null()) {
        Some(value) => matrix(Some(value)),
        None => Ok(Mat4::IDENTITY),
    }
}

struct BakedPoses<'a> {
    bake: Arc<Bake>,
    name: &'a str,
    at: f64,
}

impl<'a> BakedPoses<'a> {
    fn read(fields: &'a Map<String, Value>, assets: &mut dyn Assets) -> Result<Self> {
        let bake = assets.bake(text(fields.get("key"), "baked key")?)?;
        let name = text(fields.get("track"), "baked track")?;
        let at = fields.get("at").and_then(Value::as_f64).filter(|at| at.is_finite());
        let at = at.ok_or_else(|| Error::new("baked at must be a finite number"))?;
        Ok(Self { bake, name, at })
    }

    fn track(&self, wanted: TrackKind) -> Result<&Track> {
        track_of(&self.bake, self.name, wanted)
    }
}

fn track_of<'a>(bake: &'a Bake, name: &str, wanted: TrackKind) -> Result<&'a Track> {
    let track = bake.track(name).ok_or_else(|| Error::new(format!("the bake has no track \"{name}\"")))?;
    if track.kind == wanted {
        return Ok(track);
    }
    let held = |kind| match kind {
        TrackKind::Pose => "poses",
        TrackKind::Points => "points",
        TrackKind::Scalar => "numbers",
        TrackKind::Indices => "indices",
        TrackKind::Grid => "grids",
    };
    Err(Error::new(format!("track \"{name}\" holds {}, not {}", held(track.kind), held(wanted))))
}

pub(crate) fn baked_placement(fields: &Map<String, Value>, assets: &mut dyn Assets) -> Result<Option<Mat4>> {
    let own = placement(fields)?;
    let Some(value) = fields.get("baked").filter(|value| !value.is_null()) else { return Ok(Some(own)) };
    let baked = object(value, "baked")?;
    let poses = BakedPoses::read(baked, assets)?;
    let track = poses.track(TrackKind::Pose)?;
    let item = u32_range(baked.get("item"), "baked item", 0, u32::MAX)?;
    if item >= track.items {
        let (name, items) = (poses.name, track.items);
        return Err(Error::new(format!("track \"{name}\" has no item {item}; it has {items}")));
    }
    let from = match given(baked, "from") {
        None => None,
        value => Some(Mat4::from_translation(-vec3(value, "baked from")?)),
    };
    Ok(poses.bake.matrix(track, item, poses.at).map(|pose| match from {
        None => own * pose,
        Some(from) => own * pose * from,
    }))
}

fn matrix(value: Option<&Value>) -> Result<Mat4> {
    let array = value.and_then(Value::as_array).ok_or_else(|| Error::new("matrix must be an array of numbers"))?;
    if array.len() != 16 {
        for item in array {
            number(Some(item), "matrix")?;
        }
        return Err(Error::new(format!("a matrix needs 16 numbers, not {}", array.len())));
    }
    let mut columns = [0.0f32; 16];
    for (dst, item) in columns.iter_mut().zip(array) {
        *dst = number(Some(item), "matrix")?;
    }
    Ok(Mat4::from_cols_array(&columns))
}

fn outlines(value: Option<&Value>, what: &str) -> Result<Vec<Vec<Vec2>>> {
    let contours =
        value.and_then(Value::as_array).ok_or_else(|| Error::new(format!("{what} must be an array of contours")))?;
    contours
        .iter()
        .map(|contour| {
            let values = numbers(Some(contour), what)?;
            if !values.len().is_multiple_of(2) {
                return Err(Error::new(format!("{what} need two numbers per point, not {}", values.len())));
            }
            Ok(values.as_chunks::<2>().0.iter().map(|pair| Vec2::new(pair[0], pair[1])).collect())
        })
        .collect()
}

fn points(value: Option<&Value>, what: &str) -> Result<Vec<Vec3>> {
    triples(&numbers(value, what)?, what)
}

fn triples(values: &[f32], what: &str) -> Result<Vec<Vec3>> {
    if !values.len().is_multiple_of(3) {
        return Err(Error::new(format!("{what} need three numbers per point, not {}", values.len())));
    }
    Ok(values.as_chunks::<3>().0.iter().map(|chunk| Vec3::new(chunk[0], chunk[1], chunk[2])).collect())
}

fn line_segments(value: Option<&Value>, what: &str) -> Result<Vec<[Vec3; 2]>> {
    let arr = value.and_then(Value::as_array).ok_or_else(|| Error::new(format!("{what} must be an array")))?;
    if arr.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(first) = arr[0].as_array() {
        if first.first().is_some_and(Value::is_array) {
            arr.iter()
                .map(|pair| {
                    let pair =
                        pair.as_array().ok_or_else(|| Error::new(format!("{what} entries must be [p0, p1] pairs")))?;
                    if pair.len() != 2 {
                        return Err(Error::new(format!("{what} entries need 2 points, not {}", pair.len())));
                    }
                    Ok([vec3(Some(&pair[0]), what)?, vec3(Some(&pair[1]), what)?])
                })
                .collect()
        } else {
            if !arr.len().is_multiple_of(2) {
                return Err(Error::new(format!("{what} need two points per segment, not {}", arr.len())));
            }
            let pts: Vec<Vec3> = arr.iter().map(|item| vec3(Some(item), what)).collect::<Result<_>>()?;
            Ok(pts.as_chunks::<2>().0.to_vec())
        }
    } else {
        let vals = numbers(value, what)?;
        if !vals.len().is_multiple_of(6) {
            return Err(Error::new(format!("{what} need six numbers per segment, not {}", vals.len())));
        }
        Ok(vals.as_chunks::<6>().0.iter().map(|s| [Vec3::new(s[0], s[1], s[2]), Vec3::new(s[3], s[4], s[5])]).collect())
    }
}

fn apply_material_overrides(
    value: Option<&Value>,
    parts: &[ModelPart],
    materials: &mut [Material],
    assets: &mut dyn Assets,
) -> Result<()> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(());
    };
    const KINDS: usize = 3;
    let named = |kind: usize, key: &str| -> Vec<usize> {
        (0..parts.len()).filter(|&part| parts[part].names.by_kind()[kind].1 == Some(key)).collect()
    };
    let mut matched = Vec::new();
    for (key, entry) in object(value, "model materialOverrides")? {
        let index = || key.parse().ok().filter(|index| *index < parts.len()).map(|index| (KINDS, vec![index]));
        let found = (0..KINDS).map(|kind| (kind, named(kind, key))).find(|(_, found)| !found.is_empty());
        let Some((rank, found)) = found.or_else(index) else {
            let lists: [(&str, Vec<&str>); KINDS] = std::array::from_fn(|kind| {
                let names = parts.iter().map(|part| part.names.by_kind()[kind]);
                (PartNames::default().by_kind()[kind].0, names.filter_map(|(_, name)| name).collect())
            });
            return Err(unknown_name(
                &format!("model materialOverrides: the model has no material \"{key}\""),
                &lists,
                parts.len(),
            ));
        };
        matched.push((rank, key, entry, found));
    }
    matched.sort_by_key(|(rank, ..)| *rank);
    for (_, key, entry, found) in matched {
        for part in found {
            materials[part] = material_over(materials[part].clone(), Some(entry), assets)
                .map_err(|error| Error::new(format!("model materialOverrides.{key}: {}", error.message())))?;
        }
    }
    Ok(())
}

fn parse_morph_weights(value: Option<&Value>) -> Result<Vec<(String, f32)>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    object(value, "model morphWeights")?
        .iter()
        .map(|(key, weight)| Ok((key.clone(), number(Some(weight), &format!("model morphWeights.{key}"))?)))
        .collect()
}

fn entries<'a>(value: Option<&'a Value>, what: &str) -> Result<Vec<&'a Map<String, Value>>> {
    match value.filter(|value| !value.is_null()) {
        None => Ok(Vec::new()),
        Some(Value::Array(list)) => list.iter().map(|entry| object(entry, what)).collect(),
        Some(value) => Err(Error::new(format!("{what} must be a list, not {value}"))),
    }
}

fn ik_weight(fields: &Map<String, Value>, what: &str) -> Result<f32> {
    match fields.get("weight").filter(|value| !value.is_null()) {
        Some(value) => number(Some(value), what),
        None => Ok(1.0),
    }
}

fn parse_reach(value: Option<&Value>) -> Result<Vec<Reach>> {
    entries(value, "model reach")?
        .into_iter()
        .map(|fields| {
            let pole = fields.get("pole").filter(|value| !value.is_null());
            Ok(Reach {
                end: text(fields.get("end"), "model reach end")?.to_owned(),
                target: vec3(fields.get("target"), "model reach target")?,
                pole: pole.map(|pole| vec3(Some(pole), "model reach pole")).transpose()?,
                weight: ik_weight(fields, "model reach weight")?,
                chain: chain_length(fields.get("chain"))?,
            })
        })
        .collect()
}

fn chain_length(value: Option<&Value>) -> Result<u32> {
    let Some(value) = value.filter(|value| !value.is_null()) else { return Ok(2) };
    value
        .as_u64()
        .and_then(|chain| u32::try_from(chain).ok())
        .ok_or_else(|| Error::new(format!("model reach chain must be a whole number, not {value}")))
}

fn parse_look_at(value: Option<&Value>) -> Result<Vec<LookAt>> {
    entries(value, "model lookAt")?
        .into_iter()
        .map(|fields| {
            Ok(LookAt {
                node: text(fields.get("node"), "model lookAt node")?.to_owned(),
                target: vec3(fields.get("target"), "model lookAt target")?,
                weight: ik_weight(fields, "model lookAt weight")?,
            })
        })
        .collect()
}

fn parse_node_overrides(value: Option<&Value>) -> Result<Vec<(String, Mat4)>> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let map = object(value, "model nodeOverrides")?;
    let mut out = Vec::with_capacity(map.len());
    for (key, entry) in map {
        let label = format!("model nodeOverrides.{key}");
        let m = match entry {
            Value::Array(_) => matrix(Some(entry)).map_err(|e| Error::new(format!("{label}: {}", e.message())))?,
            Value::Object(fields) => {
                if let Some(m_val) = fields.get("matrix").filter(|v| !v.is_null()) {
                    matrix(Some(m_val)).map_err(|e| Error::new(format!("{label}: {}", e.message())))?
                } else {
                    let pos = match fields.get("position").filter(|v| !v.is_null()) {
                        Some(v) => vec3(Some(v), &format!("{label} position"))?,
                        None => Vec3::ZERO,
                    };
                    let rot = match fields.get("rotation").filter(|v| !v.is_null()) {
                        Some(v) => vec3(Some(v), &format!("{label} rotation"))?,
                        None => Vec3::ZERO,
                    };
                    let scale = match fields.get("scale").filter(|v| !v.is_null()) {
                        Some(Value::Number(_)) => Vec3::splat(number(fields.get("scale"), &format!("{label} scale"))?),
                        Some(v) => vec3(Some(v), &format!("{label} scale"))?,
                        None => Vec3::ONE,
                    };
                    let q = Quat::from_euler(EulerRot::XYZ, rot.x, rot.y, rot.z);
                    Mat4::from_scale_rotation_translation(scale, q, pos)
                }
            }
            _ => {
                return Err(Error::new(format!("{label} must be a transform object or 16-number matrix array")));
            }
        };
        check_transform(&m).map_err(|e| Error::new(format!("{label}: {}", e.message())))?;
        out.push((key.clone(), m));
    }
    Ok(out)
}

fn numbers(value: Option<&Value>, what: &str) -> Result<Vec<f32>> {
    let array =
        value.and_then(Value::as_array).ok_or_else(|| Error::new(format!("{what} must be an array of numbers")))?;
    array.iter().map(|item| number(Some(item), what)).collect()
}

fn clip_planes(value: Option<&Value>, what: &str) -> Result<Vec<Vec4>> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let list = value.as_array().ok_or_else(|| Error::new(format!("{what} must be an array of plane vec4s")))?;
    if list.len() > MAX_CLIP_PLANES {
        return Err(Error::new(format!("{what} takes at most {MAX_CLIP_PLANES} planes, not {}", list.len())));
    }
    list.iter().filter_map(|item| clip_plane(Some(item)).transpose()).collect()
}

fn stencil_state(value: &Value) -> Result<StencilState> {
    let fields = object(value, "material stencil")?;
    let mut state = StencilState::default();
    if let Some(v) = fields.get("func").filter(|v| !v.is_null()) {
        state.func = match text(Some(v), "material stencil func")? {
            "always" => StencilFunc::Always,
            "never" => StencilFunc::Never,
            "equal" => StencilFunc::Equal,
            "notEqual" => StencilFunc::NotEqual,
            "less" => StencilFunc::Less,
            "lessEqual" => StencilFunc::LessEqual,
            "greater" => StencilFunc::Greater,
            "greaterEqual" => StencilFunc::GreaterEqual,
            other => return Err(Error::new(format!("material stencil func has unknown value \"{other}\""))),
        };
    }
    if let Some(v) = fields.get("ref").filter(|v| !v.is_null()) {
        state.ref_value = whole(v, "material stencil ref")?;
    }
    if let Some(v) = fields.get("readMask").filter(|v| !v.is_null()) {
        state.read_mask = whole(v, "material stencil readMask")?;
    }
    if let Some(v) = fields.get("writeMask").filter(|v| !v.is_null()) {
        state.write_mask = whole(v, "material stencil writeMask")?;
    }
    let parse_op = |key: &str| -> Result<Option<StencilOp>> {
        let Some(v) = fields.get(key).filter(|v| !v.is_null()) else {
            return Ok(None);
        };
        let op = match text(Some(v), &format!("material stencil {key}"))? {
            "keep" => StencilOp::Keep,
            "zero" => StencilOp::Zero,
            "replace" => StencilOp::Replace,
            "incrementClamp" => StencilOp::IncrementClamp,
            "decrementClamp" => StencilOp::DecrementClamp,
            "invert" => StencilOp::Invert,
            "incrementWrap" => StencilOp::IncrementWrap,
            "decrementWrap" => StencilOp::DecrementWrap,
            other => return Err(Error::new(format!("material stencil {key} has unknown value \"{other}\""))),
        };
        Ok(Some(op))
    };
    if let Some(op) = parse_op("failOp")? {
        state.fail_op = op;
    }
    if let Some(op) = parse_op("zFailOp")? {
        state.z_fail_op = op;
    }
    if let Some(op) = parse_op("passOp")? {
        state.pass_op = op;
    }
    Ok(state)
}

fn clip_plane(value: Option<&Value>) -> Result<Option<Vec4>> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let array = value.as_array().ok_or_else(|| Error::new("material clipPlane must be an array of four numbers"))?;
    if array.len() != 4 {
        for item in array {
            number(Some(item), "material clipPlane")?;
        }
        return Err(Error::new(format!("material clipPlane needs four numbers, not {}", array.len())));
    }
    let raw = Vec4::new(
        number(Some(&array[0]), "material clipPlane")?,
        number(Some(&array[1]), "material clipPlane")?,
        number(Some(&array[2]), "material clipPlane")?,
        number(Some(&array[3]), "material clipPlane")?,
    );
    check_clip_plane(raw).map(Some)
}

pub(crate) fn vec3(value: Option<&Value>, what: &str) -> Result<Vec3> {
    let array =
        value.and_then(Value::as_array).ok_or_else(|| Error::new(format!("{what} must be an array of numbers")))?;
    if array.len() != 3 {
        for item in array {
            number(Some(item), what)?;
        }
        return Err(Error::new(format!("{what} needs three numbers, not {}", array.len())));
    }
    Ok(Vec3::new(number(Some(&array[0]), what)?, number(Some(&array[1]), what)?, number(Some(&array[2]), what)?))
}

fn color3(value: Option<&Value>, what: &str) -> Result<Vec3> {
    let array =
        value.and_then(Value::as_array).ok_or_else(|| Error::new(format!("{what} must be an array of numbers")))?;
    if array.len() != 3 {
        for item in array {
            number(Some(item), what)?;
        }
        return Err(Error::new(format!("{what} needs three sRGB numbers, not {}", array.len())));
    }
    Ok(srgb_color(number(Some(&array[0]), what)?, number(Some(&array[1]), what)?, number(Some(&array[2]), what)?))
}

fn srgb3(value: Option<&Value>, what: &str) -> Result<Vec3> {
    let array =
        value.and_then(Value::as_array).ok_or_else(|| Error::new(format!("{what} must be an array of numbers")))?;
    if array.len() != 3 && array.len() != 4 {
        for item in array {
            number(Some(item), what)?;
        }
        return Err(Error::new(format!("{what} needs three sRGB numbers, not {}", array.len())));
    }
    Ok(Vec3::new(number(Some(&array[0]), what)?, number(Some(&array[1]), what)?, number(Some(&array[2]), what)?))
}

fn sdf_stops(value: Option<&Value>, what: &str) -> Result<Vec<(f32, Vec3)>> {
    let arr = value.and_then(Value::as_array).ok_or_else(|| Error::new(format!("{what} must be an array of stops")))?;
    let mut stops = Vec::with_capacity(arr.len());
    for item in arr {
        let pair = item.as_array().ok_or_else(|| Error::new(format!("{what} stop must be [offset, color]")))?;
        if pair.len() != 2 {
            return Err(Error::new(format!("{what} stop must be [offset, color]")));
        }
        stops.push((number(Some(&pair[0]), what)?, srgb3(Some(&pair[1]), what)?));
    }
    Ok(stops)
}

fn sdf_color(value: Option<&Value>) -> Result<Option<SdfColor>> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    if value.is_array() {
        return Ok(Some(SdfColor::Solid(srgb3(Some(value), "Sdf3D color")?)));
    }
    let fields = value.as_object().ok_or_else(|| Error::new("Sdf3D color must be a color array or gradient object"))?;
    match text(fields.get("type"), "Sdf3D color type")? {
        "solid" => Ok(Some(SdfColor::Solid(srgb3(fields.get("color"), "Sdf3D solid color")?))),
        "linear" => Ok(Some(SdfColor::Linear {
            from: vec3(fields.get("from"), "Sdf3D linear color from")?,
            to: vec3(fields.get("to"), "Sdf3D linear color to")?,
            stops: sdf_stops(fields.get("stops"), "Sdf3D linear color stops")?,
        })),
        "radial" => Ok(Some(SdfColor::Radial {
            center: vec3(fields.get("center"), "Sdf3D radial color center")?,
            radius: positive(fields.get("radius"), "Sdf3D radial color radius")?,
            stops: sdf_stops(fields.get("stops"), "Sdf3D radial color stops")?,
        })),
        "polar" => {
            let center = match fields.get("center").filter(|v| !v.is_null()) {
                Some(v) => {
                    let arr = v.as_array().ok_or_else(|| Error::new("Sdf3D polar center must be [x, y]"))?;
                    if arr.len() != 2 {
                        return Err(Error::new("Sdf3D polar center must be [x, y]"));
                    }
                    Vec2::new(
                        number(Some(&arr[0]), "Sdf3D polar center")?,
                        number(Some(&arr[1]), "Sdf3D polar center")?,
                    )
                }
                None => Vec2::ZERO,
            };
            let angle_offset = match fields.get("angleOffset").filter(|v| !v.is_null()) {
                Some(v) => number(Some(v), "Sdf3D polar angleOffset")?,
                None => 0.0,
            };
            Ok(Some(SdfColor::Polar {
                center,
                angle_offset,
                stops: sdf_stops(fields.get("stops"), "Sdf3D polar color stops")?,
            }))
        }
        "zones" => {
            let base = srgb3(fields.get("base"), "Sdf3D zones base")?;
            let list = fields
                .get("zones")
                .and_then(Value::as_array)
                .ok_or_else(|| Error::new("Sdf3D zones must be an array"))?;
            let mut zones = Vec::with_capacity(list.len());
            for item in list {
                let obj = item.as_object().ok_or_else(|| Error::new("Sdf3D color zone must be an object"))?;
                let sharpness = match obj.get("sharpness").filter(|v| !v.is_null()) {
                    Some(v) => positive(Some(v), "Sdf3D zone sharpness")?,
                    None => 2.0,
                };
                zones.push(SdfColorZone {
                    position: vec3(obj.get("position"), "Sdf3D zone position")?,
                    radius: positive(obj.get("radius"), "Sdf3D zone radius")?,
                    color: srgb3(obj.get("color"), "Sdf3D zone color")?,
                    sharpness,
                });
            }
            Ok(Some(SdfColor::Zones { base, zones }))
        }
        other => Err(Error::new(format!("Sdf3D: unknown color type \"{other}\""))),
    }
}

fn sdf_node(value: Option<&Value>) -> Result<SdfNode> {
    let fields = value.and_then(Value::as_object).ok_or_else(|| Error::new("Sdf3D: node must be an object"))?;
    let color = sdf_color(fields.get("color"))?;
    let opt_non_neg = |name: &str, default: f32| -> Result<f32> {
        match fields.get(name).filter(|v| !v.is_null()) {
            Some(v) => positive_or_zero(Some(v), &format!("Sdf3D {name}")),
            None => Ok(default),
        }
    };
    match text(fields.get("op"), "Sdf3D op")? {
        "sphere" => Ok(SdfNode::Sphere { radius: positive(fields.get("radius"), "Sdf3D sphere radius")?, color }),
        "box" => Ok(SdfNode::Box {
            size: vec3(fields.get("size"), "Sdf3D box size")?,
            radius: opt_non_neg("radius", 0.0)?,
            color,
        }),
        "capsule" => Ok(SdfNode::Capsule {
            from: vec3(fields.get("from"), "Sdf3D capsule from")?,
            to: vec3(fields.get("to"), "Sdf3D capsule to")?,
            radius: positive(fields.get("radius"), "Sdf3D capsule radius")?,
            color,
        }),
        "torus" => Ok(SdfNode::Torus {
            major: positive(fields.get("major"), "Sdf3D torus major")?,
            minor: positive(fields.get("minor"), "Sdf3D torus minor")?,
            color,
        }),
        "cylinder" => Ok(SdfNode::Cylinder {
            radius: positive(fields.get("radius"), "Sdf3D cylinder radius")?,
            height: positive(fields.get("height"), "Sdf3D cylinder height")?,
            bevel: opt_non_neg("bevel", 0.0)?,
            color,
        }),
        "ellipsoid" => Ok(SdfNode::Ellipsoid { radii: vec3(fields.get("radii"), "Sdf3D ellipsoid radii")?, color }),
        "extrudeSvg" => {
            let path = text(fields.get("path"), "Sdf3D extrudeSvg path")?.to_owned();
            let depth = positive(fields.get("depth"), "Sdf3D extrudeSvg depth")?;
            let bevel = opt_non_neg("bevel", 0.0)?;
            let dome = opt_non_neg("dome", 0.0)?;
            let scale = match fields.get("scale").filter(|v| !v.is_null()) {
                Some(v) => positive(Some(v), "Sdf3D extrudeSvg scale")?,
                None => 1.0,
            };
            let normalize = flag(fields.get("normalize"), "Sdf3D extrudeSvg normalize", true)?;
            Ok(SdfNode::ExtrudeSvg { path, depth, bevel, dome, scale, normalize, color })
        }
        "extrudePolygon" => {
            let points = points2(fields.get("points"), "Sdf3D extrudePolygon points")?;
            let holes = match fields.get("holes").filter(|v| !v.is_null()) {
                Some(v) => outlines(Some(v), "Sdf3D extrudePolygon holes")?,
                None => Vec::new(),
            };
            let depth = positive(fields.get("depth"), "Sdf3D extrudePolygon depth")?;
            let bevel = opt_non_neg("bevel", 0.0)?;
            let dome = opt_non_neg("dome", 0.0)?;
            Ok(SdfNode::ExtrudePolygon { points, holes, depth, bevel, dome, color })
        }
        "transform" => {
            let translate = match fields.get("translate").filter(|v| !v.is_null()) {
                Some(v) => vec3(Some(v), "Sdf3D transform translate")?,
                None => Vec3::ZERO,
            };
            let rotate = match fields.get("rotate").filter(|v| !v.is_null()) {
                Some(v) => vec3(Some(v), "Sdf3D transform rotate")?,
                None => Vec3::ZERO,
            };
            let scale = match fields.get("scale").filter(|v| !v.is_null()) {
                Some(v) if v.is_number() => Vec3::splat(number(Some(v), "Sdf3D transform scale")?),
                Some(v) => vec3(Some(v), "Sdf3D transform scale")?,
                None => Vec3::ONE,
            };
            let child = Box::new(sdf_node(fields.get("child"))?);
            Ok(SdfNode::Transform { translate, rotate, scale, child, color })
        }
        "twist" => {
            let axis = match text(fields.get("axis"), "Sdf3D twist axis")? {
                "x" => TwistAxis::X,
                "y" => TwistAxis::Y,
                "z" => TwistAxis::Z,
                other => return Err(Error::new(format!("Sdf3D: twist axis must be x, y or z, not \"{other}\""))),
            };
            let angle = number(fields.get("angle"), "Sdf3D twist angle")?;
            let child = Box::new(sdf_node(fields.get("child"))?);
            Ok(SdfNode::Twist { axis, angle, child, color })
        }
        "round" => Ok(SdfNode::Round {
            radius: opt_non_neg("radius", 0.0)?,
            child: Box::new(sdf_node(fields.get("child"))?),
            color,
        }),
        "union" => {
            let list = fields
                .get("children")
                .and_then(Value::as_array)
                .ok_or_else(|| Error::new("Sdf3D: union children must be an array"))?;
            let mut children = Vec::with_capacity(list.len());
            for child in list {
                children.push(sdf_node(Some(child))?);
            }
            let smooth = opt_non_neg("smooth", 0.0)?;
            let color_blend = match fields.get("colorBlend").filter(|v| !v.is_null()) {
                Some(v) => positive_or_zero(Some(v), "Sdf3D union colorBlend")?,
                None => smooth,
            };
            Ok(SdfNode::Union { children, smooth, color_blend, color })
        }
        "subtract" => Ok(SdfNode::Subtract {
            base: Box::new(sdf_node(fields.get("base"))?),
            cut: Box::new(sdf_node(fields.get("cut"))?),
            smooth: opt_non_neg("smooth", 0.0)?,
            color,
        }),
        "intersect" => {
            let smooth = opt_non_neg("smooth", 0.0)?;
            let color_blend = match fields.get("colorBlend").filter(|v| !v.is_null()) {
                Some(v) => positive_or_zero(Some(v), "Sdf3D intersect colorBlend")?,
                None => smooth,
            };
            Ok(SdfNode::Intersect {
                a: Box::new(sdf_node(fields.get("a"))?),
                b: Box::new(sdf_node(fields.get("b"))?),
                smooth,
                color_blend,
                color,
            })
        }
        "morph" => {
            let from = Box::new(sdf_node(fields.get("from"))?);
            let to = Box::new(sdf_node(fields.get("to"))?);
            let t = number(fields.get("t"), "Sdf3D morph t")?;
            let bulge = opt_non_neg("bulge", 0.0)?;
            let color_blend = opt_non_neg("colorBlend", 0.14)?;
            Ok(SdfNode::Morph { from, to, t, bulge, color_blend, color })
        }
        other => Err(Error::new(format!("Sdf3D: unknown op \"{other}\""))),
    }
}

fn color4(value: Option<&Value>, what: &str) -> Result<Vec4> {
    let array =
        value.and_then(Value::as_array).ok_or_else(|| Error::new(format!("{what} must be an array of numbers")))?;
    match array.as_slice() {
        [r, g, b] => Ok(srgb_color(number(Some(r), what)?, number(Some(g), what)?, number(Some(b), what)?).extend(1.0)),
        [r, g, b, a] => Ok(srgb_color(number(Some(r), what)?, number(Some(g), what)?, number(Some(b), what)?)
            .extend(number(Some(a), what)?)),
        _ => {
            for item in array {
                number(Some(item), what)?;
            }
            Err(Error::new(format!("{what} needs three or four sRGB numbers, not {}", array.len())))
        }
    }
}

fn single(number: f64, what: &str) -> Result<f32> {
    let narrowed = number as f32;
    if narrowed.is_finite() {
        Ok(narrowed)
    } else {
        Err(Error::new(format!("{what} must be a finite number, not {number}")))
    }
}

fn index_of(number: f64) -> Option<u32> {
    let index = number as u32;
    (f64::from(index) == number).then_some(index)
}

fn number(value: Option<&Value>, what: &str) -> Result<f32> {
    match value.and_then(Value::as_f64) {
        Some(number) if number.is_finite() && (number as f32).is_finite() => Ok(number as f32),
        _ => Err(Error::new(format!(
            "{what} must be a finite number, not {}",
            value.map_or("nothing".to_owned(), Value::to_string)
        ))),
    }
}

fn positive(value: Option<&Value>, what: &str) -> Result<f32> {
    let number = number(value, what)?;
    if number > 0.0 { Ok(number) } else { Err(Error::new(format!("{what} must be above 0, not {number}"))) }
}

fn positive_or_zero(value: Option<&Value>, what: &str) -> Result<f32> {
    let number = number(value, what)?;
    if number >= 0.0 { Ok(number) } else { Err(Error::new(format!("{what} must be 0 or more, not {number}"))) }
}

fn ranged(value: Option<&Value>, what: &str, min: f32, max: f32) -> Result<f32> {
    let number = number(value, what)?;
    if (min..=max).contains(&number) {
        Ok(number)
    } else {
        Err(Error::new(format!("{what} must be from {min} to {max}, not {number}")))
    }
}

fn unit(value: Option<&Value>, what: &str) -> Result<f32> {
    ranged(value, what, 0.0, 1.0)
}

fn unit_or(value: Option<&Value>, what: &str, default: f32) -> Result<f32> {
    match value {
        None | Some(Value::Null) => Ok(default),
        Some(_) => unit(value, what),
    }
}

fn ior(value: Option<&Value>) -> Result<f32> {
    let number = number(value, "material ior")?;
    if (MIN_IOR..=MAX_IOR).contains(&number) {
        Ok(number)
    } else {
        Err(Error::new(format!("material ior must be from 1 to 2.5, not {number}")))
    }
}

fn attenuation_distance(value: Option<&Value>) -> Result<f32> {
    if let Some(Value::String(word)) = value
        && word.eq_ignore_ascii_case("infinity")
    {
        return Ok(f32::INFINITY);
    }
    let number = number(value, "material attenuationDistance")?;
    if number > 0.0 {
        Ok(number)
    } else {
        Err(Error::new(format!("material attenuationDistance must be above 0 or \"infinity\", not {number}")))
    }
}

fn count(value: Option<&Value>, what: &str) -> Result<u32> {
    match value.and_then(Value::as_u64) {
        Some(count @ 2..=4096) => Ok(count as u32),
        _ => Err(Error::new(format!("{what} must be a whole number from 2 to 4096"))),
    }
}

fn flag(value: Option<&Value>, what: &str, default: bool) -> Result<bool> {
    match value {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(other) => Err(Error::new(format!("{what} must be true or false, not {other}"))),
    }
}

pub(crate) fn text<'a>(value: Option<&'a Value>, what: &str) -> Result<&'a str> {
    value.and_then(Value::as_str).ok_or_else(|| Error::new(format!("{what} must be a string")))
}

pub(crate) fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Map<String, Value>> {
    value.as_object().ok_or_else(|| Error::new(format!("{what} must be an object")))
}

fn field<'a>(fields: &'a Map<String, Value>, key: &str, what: &str) -> Result<&'a Value> {
    fields.get(key).ok_or_else(|| Error::new(format!("{what} needs {key}")))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::render;

    struct StubAssets;

    impl Assets for StubAssets {
        fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
            Err(Error::new(format!("no model {src}")))
        }

        fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
            Err(Error::new(format!("no texture {src}")))
        }
    }

    const CUSTOM_FONT: &[u8] = include_bytes!("../../supermotion/tests/fixtures/fonts/Custom.ttf");
    const IDENTITY_M: &str = "[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]";
    const SCENE_HEAD: &str = r#""camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"none","lights":[{"type":"ambient","color":[1,1,1],"intensity":1,"position":[0,0,0],"target":[0,0,0]}],"antialias":1"#;

    #[test]
    fn an_unchanged_custom_mesh_is_one_mesh_in_every_frame() -> Result<()> {
        struct CachedAssets(crate::MeshCache);
        impl Assets for CachedAssets {
            fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
                StubAssets.model(src)
            }

            fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
                StubAssets.texture(src)
            }

            fn mesh(&mut self, key: MeshKey, build: &mut dyn FnMut() -> Result<Mesh>) -> Result<Arc<Mesh>> {
                self.0.get_or_build(key, build)
            }
        }
        let mut assets = CachedAssets(crate::MeshCache::new(2));
        let mut frame = |width: f32, color: &str| {
            let json = format!(
                r#"{{{SCENE_HEAD},"objects":[{{"kind":"custom","component":"CustomMesh3D","positions":[[0,0,0],[{width},0,0],[0,1,0]],"matrix":{IDENTITY_M},"material":{{"color":{color}}}}}]}}"#
            );
            let mut scene = parse_scene(&json, &mut assets)?;
            let Object::Mesh { mesh, .. } = scene.objects.remove(0) else { panic!("a mesh") };
            Ok::<_, Error>(mesh)
        };
        let first = frame(1.0, "[1,0,0]")?;
        assert_eq!(first.positions, [Vec3::ZERO, Vec3::X, Vec3::Y]);
        assert!(Arc::ptr_eq(&first, &frame(1.0, "[0,1,0]")?), "the same geometry is the same mesh");
        let wider = frame(2.0, "[1,0,0]")?;
        assert_eq!(wider.positions[1], Vec3::X * 2.0, "changed geometry is a new mesh");
        frame(3.0, "[1,0,0]")?;
        assert_eq!(assets.0.len(), 2, "a mesh that changes every frame stays within the cache's limit");
        Ok(())
    }

    struct VariantAssets {
        image: Arc<Texture>,
        variants: std::collections::HashMap<[u8; 32], Arc<Texture>>,
    }

    impl VariantAssets {
        fn new(shade: u8) -> Result<Self> {
            let image = Arc::new(Texture::from_srgb_rgba8(4, 4, &[shade; 64])?);
            Ok(Self { image, variants: std::collections::HashMap::new() })
        }

        fn normal_map(&mut self, spec: &str) -> Result<Arc<Texture>> {
            let spec: Value = serde_json::from_str(spec).expect("a texture spec");
            texture_field(Some(&spec), "map", true, self).map(|map| map.expect("a map"))
        }
    }

    impl Assets for VariantAssets {
        fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
            StubAssets.model(src)
        }

        fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
            Ok(self.image.clone())
        }

        fn variant_texture(
            &mut self,
            key: [u8; 32],
            build: &mut dyn FnMut() -> Result<Texture>,
        ) -> Result<Arc<Texture>> {
            if let Some(texture) = self.variants.get(&key) {
                return Ok(texture.clone());
            }
            let texture = Arc::new(build()?);
            self.variants.insert(key, texture.clone());
            Ok(texture)
        }

        fn svg_texture(&mut self, _: &str, _: u32, _: u32, _: &[(String, SvgEmbed)]) -> Result<Arc<Texture>> {
            Ok(self.image.clone())
        }

        fn scene_texture(&mut self, _: &str, _: u32, _: u32) -> Result<Arc<Texture>> {
            Ok(self.image.clone())
        }

        fn canvas_texture(&mut self, _: &str, _: u32, _: u32, _: bool) -> Result<Arc<Texture>> {
            Ok(self.image.clone())
        }
    }

    #[test]
    fn an_unchanged_map_is_one_texture_in_every_frame() -> Result<()> {
        let mut assets = VariantAssets::new(9)?;
        let spec = r#"{"src":"a.png","repeat":[2,3]}"#;
        let first = assets.normal_map(spec)?;
        assert!(first.linear);
        assert_eq!((first.repeat, first.wrap_u), (Vec2::new(2.0, 3.0), TextureWrap::Repeat));
        assert!(Arc::ptr_eq(&first, &assets.normal_map(spec)?));
        let plain = assets.normal_map(r#""a.png""#)?;
        assert!(Arc::ptr_eq(&plain, &assets.normal_map(r#""a.png""#)?));

        let mut seen = vec![first.clone(), plain];
        for change in [
            r#""repeat":[2,4]"#,
            r#""repeat":[2,3],"offset":[0.5,0]"#,
            r#""repeat":[2,3],"rotation":1"#,
            r#""repeat":[2,3],"wrap":"clamp""#,
            r#""repeat":[2,3],"wrap":"mirror""#,
            r#""repeat":[2,3],"filter":"nearest""#,
            r#""repeat":[2,3],"flipY":true"#,
            r#""repeat":[2,3],"anisotropy":1"#,
            r#""repeat":[2,3],"mipmaps":false"#,
            r#""repeat":[2,3],"mipmaps":true"#,
        ] {
            let map = assets.normal_map(&format!(r#"{{"src":"a.png",{change}}}"#))?;
            assert!(seen.iter().all(|other| !Arc::ptr_eq(other, &map)), "{change} is a texture of its own");
            seen.push(map);
        }
        let spec: Value = serde_json::from_str(spec).expect("a texture spec");
        let color = texture_field(Some(&spec), "map", false, &mut assets)?.expect("a map");
        assert!(!color.linear, "a color map does not take the data map's texture");

        assets.image = VariantAssets::new(10)?.image;
        let repainted = texture_field(Some(&spec), "map", true, &mut assets)?.expect("a map");
        assert!(!Arc::ptr_eq(&first, &repainted), "other pixels under the same name are another texture");
        assert_eq!(repainted.texels()[0].x, 10.0 / 255.0);
        Ok(())
    }

    #[test]
    fn a_map_that_only_moves_keeps_its_mip_levels() -> Result<()> {
        let mut assets = VariantAssets::new(9)?;
        assets.normal_map(r#"{"src":"a.png","offset":[0.1,0]}"#)?.mip_chain(true);
        assert!(assets.normal_map(r#"{"src":"a.png","offset":[0.2,0]}"#)?.mips_ready(true));
        Ok(())
    }

    #[test]
    fn a_map_drawn_from_svg_scene_or_canvas_is_not_held() -> Result<()> {
        let mut assets = VariantAssets::new(9)?;
        for source in [r#""svg":"<svg/>""#, r#""scene":"{}""#, r#""canvas":"hud""#] {
            let map = assets.normal_map(&format!(r#"{{{source},"width":4,"height":4,"repeat":[2,2]}}"#))?;
            assert!(map.linear);
            assert_eq!(map.repeat, Vec2::splat(2.0));
        }
        assert!(assets.variants.is_empty());
        Ok(())
    }

    #[test]
    fn material_map_decodes_jpeg_and_webp_data_uris() -> Result<()> {
        let mut jpeg_bytes = Vec::new();
        let rgb = image::RgbImage::from_raw(1, 1, vec![0, 255, 0]).expect("rgb");
        image::DynamicImage::ImageRgb8(rgb)
            .write_to(&mut Cursor::new(&mut jpeg_bytes), image::ImageFormat::Jpeg)
            .expect("jpeg");
        let jpeg_uri =
            format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&jpeg_bytes));

        let mut webp_bytes = Vec::new();
        image_webp::WebPEncoder::new(&mut webp_bytes)
            .encode(&[0, 0, 255, 255], 1, 1, image_webp::ColorType::Rgba8)
            .expect("webp");
        let webp_uri =
            format!("data:image/webp;base64,{}", base64::engine::general_purpose::STANDARD.encode(&webp_bytes));

        for (uri, channel) in [(jpeg_uri, 1usize), (webp_uri, 2usize)] {
            let json = format!(
                r#"{{{SCENE_HEAD},"objects":[{{"kind":"mesh","component":"Mesh","geometry":"box","args":[1,1,1],"matrix":{IDENTITY_M},"material":{{"map":"{uri}"}}}}]}}"#
            );
            let scene = parse_scene(&json, &mut StubAssets)?;
            let img = render::render(&scene, 32, 32, 1)?;
            let center_off = (16 * 32 + 16) * 4;
            let px = &img.rgba[center_off..center_off + 4];
            assert!(px[channel] > 180 && px[3] == 255, "dominant channel {channel}: {px:?}");
        }
        Ok(())
    }

    #[test]
    fn every_surface_map_reaches_the_material_under_the_name_tsx_sends() -> Result<()> {
        let pixel = "data:image/webp;base64,UklGRhoAAABXRUJQVlA4TA0AAAAvAAAAEAcQERGIiP4HAA==";
        let sent = include_str!("../../../tsx/three.tsx");
        for map in SurfaceMap::ALL {
            let prop = map.prop();
            assert!(sent.contains(&format!("  \"{prop}\",\n")), "three.tsx sends {prop}");
            let json = format!(
                r#"{{{SCENE_HEAD},"objects":[{{"kind":"mesh","component":"Mesh","geometry":"box","args":[1,1,1],"matrix":{IDENTITY_M},"material":{{"{prop}":"{pixel}"}}}}]}}"#
            );
            let scene = parse_scene(&json, &mut StubAssets)?;
            let Object::Mesh { material, .. } = &scene.objects[0] else { panic!("a mesh") };
            for other in SurfaceMap::ALL {
                assert_eq!(material.surface_map(other).is_some(), other == map, "{prop} sets {other:?}");
            }
            assert_eq!(material.surface_map(map).map(|texture| texture.linear), Some(map.is_linear()), "{prop}");
        }
        Ok(())
    }

    #[test]
    fn json_text_object_renders_multiline_with_font_data() -> Result<()> {
        let font_b64 = base64::engine::general_purpose::STANDARD.encode(CUSTOM_FONT);
        let json = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"text","component":"Text3D","text":"Hello\nmotion","size":0.8,"depth":0.2,"lineHeight":1.3,"align":"center","fontData":"{font_b64}","matrix":{IDENTITY_M},"material":{{"color":[1,0.1,0.1]}}}}]}}"#
        );
        let scene = parse_scene(&json, &mut StubAssets)?;
        let img = render::render(&scene, 96, 96, 1)?;
        let top_row_hit = (0..46u32).any(|y| (0..96u32).any(|x| img.rgba[((y * 96 + x) * 4 + 3) as usize] > 0));
        let bot_row_hit = (48..96u32).any(|y| (0..96u32).any(|x| img.rgba[((y * 96 + x) * 4 + 3) as usize] > 0));
        assert!(top_row_hit && bot_row_hit, "multiline JSON Text3D renders upper and lower rows");
        Ok(())
    }

    #[test]
    fn json_parses_structured_textures_instances_hemisphere_shadow_tuning_and_vcolors() -> Result<()> {
        struct SvgCall {
            width: u32,
            height: u32,
            embeds: Vec<(String, SvgEmbed)>,
        }

        struct RecordingAssets {
            svg_calls: Vec<SvgCall>,
            scene_calls: Vec<(String, u32, u32)>,
        }

        impl Assets for RecordingAssets {
            fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
                Err(Error::new(format!("no model {src}")))
            }

            fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
                Ok(Arc::new(Texture::from_srgb_rgba8(1, 1, &[200, 100, 50, 255])?))
            }

            fn svg_texture(
                &mut self,
                _svg: &str,
                width: u32,
                height: u32,
                embeds: &[(String, SvgEmbed)],
            ) -> Result<Arc<Texture>> {
                self.svg_calls.push(SvgCall { width, height, embeds: embeds.to_vec() });
                Ok(Arc::new(Texture::from_srgb_rgba8(1, 1, &[10, 200, 30, 255])?))
            }

            fn scene_texture(&mut self, scene_json: &str, width: u32, height: u32) -> Result<Arc<Texture>> {
                self.scene_calls.push((scene_json.to_owned(), width, height));
                Ok(Arc::new(Texture::from_srgb_rgba8(1, 1, &[30, 40, 220, 255])?))
            }
        }

        let json = format!(
            r#"{{
                "camera":{{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},
                "environment":"studio",
                "envIntensity":0.4,
                "shadows":true,
                "lights":[
                    {{"type":"hemisphere","color":[0.4,0.6,1],"groundColor":[0.2,0.1,0.05],"intensity":0.8,"position":[0,1,0],"target":[0,0,0]}},
                    {{"type":"directional","color":[1,1,1],"intensity":2,"position":[2,4,2],"target":[0,0,0],"shadowMapSize":512,"shadowSoftness":1.5,"shadowStrength":0.7,"shadowBounds":6}},
                    {{"type":"point","color":[1,1,1],"intensity":3,"position":[-2,2,1],"target":[0,0,0],"castShadow":false}}
                ],
                "objects":[
                    {{
                        "kind":"mesh","component":"Mesh","geometry":"plane","args":[1,1],"matrix":{IDENTITY_M},
                        "colors":[[1,0,0,1],[0,1,0,1],[0,0,1,1],[1,1,0,1]],
                        "instances":{{"matrices":[{IDENTITY_M},{IDENTITY_M}],"colors":[[1,1,1,1],[0.5,0.5,1,0.8]]}},
                        "material":{{
                            "unlit":true,
                            "blending":"additive",
                            "map":{{"svg":"<svg/>","width":64,"height":32,"repeat":[2,3],"embeds":{{"b":"pic.png","a":{{"scene":{{"camera":{{}}}},"width":16,"height":16}}}}}},
                            "emissiveMap":{{"scene":{{"camera":{{}}}},"width":32,"height":32}},
                            "normalMap":{{"src":"n.png","repeat":[4,4]}},
                            "metalRoughMap":"mr.png",
                            "aoMap":"ao.png"
                        }}
                    }},
                    {{
                        "kind":"custom","component":"CustomMesh",
                        "positions":[[0,0,0],[1,0,0],[0,1,0]],
                        "colors":[[1,0,0,1],[0,1,0,1],[0,0,1,1]]
                    }},
                    {{
                        "kind":"lathe","component":"Lathe",
                        "points":[[0.2,0],[0.4,1]],
                        "segments":8,
                        "colors":[[1,0,0,1],[0,0,1,1]]
                    }},
                    {{"kind":"ring","component":"Ring","innerRadius":0.3,"outerRadius":0.8,"segments":12}},
                    {{"kind":"polygon","component":"Polygon","points":[[0,0],[1,0],[0.5,1]]}},
                    {{"kind":"tube","component":"Tube","path":[[0,0,0],[0,1,0],[1,1,0]],"radius":0.1,"radialSegments":8}}
                ]
            }}"#
        );
        let mut assets = RecordingAssets { svg_calls: Vec::new(), scene_calls: Vec::new() };
        let scene = parse_scene(&json, &mut assets)?;
        assert!((scene.env_intensity - 0.4).abs() < 1e-6);
        assert_eq!(scene.lights.len(), 3);
        assert!(matches!(scene.lights[0].kind, LightKind::Hemisphere { .. }));
        assert_eq!(scene.lights[1].shadow_map_size, Some(512));
        assert!((scene.lights[1].shadow_softness - 1.5).abs() < 1e-6);
        assert!((scene.lights[1].shadow_strength - 0.7).abs() < 1e-6);
        assert_eq!(scene.lights[1].shadow_bounds, Some(6.0));
        assert!(scene.lights[1].cast_shadow, "castShadow defaults to true");
        assert!(!scene.lights[2].cast_shadow);
        let bad = json.replace("\"castShadow\":false", "\"castShadow\":\"no\"");
        let message = parse_scene(&bad, &mut RecordingAssets { svg_calls: Vec::new(), scene_calls: Vec::new() })
            .err()
            .map(|error| error.message().to_owned())
            .unwrap_or_default();
        assert!(message.starts_with("Light: castShadow must be true or false"), "{message}");

        assert_eq!(assets.svg_calls.len(), 1);
        assert_eq!(assets.svg_calls[0].width, 64);
        assert_eq!(assets.svg_calls[0].height, 32);
        assert_eq!(assets.svg_calls[0].embeds.len(), 2);
        assert_eq!(assets.svg_calls[0].embeds[0].0, "a");
        assert_eq!(assets.svg_calls[0].embeds[1], ("b".to_owned(), SvgEmbed::Image("pic.png".to_owned())));
        assert_eq!(assets.scene_calls.len(), 1);
        assert_eq!((assets.scene_calls[0].1, assets.scene_calls[0].2), (32, 32));

        let Object::InstancedMesh { mesh, material, instances, .. } = &scene.objects[0] else {
            panic!("first object is instanced mesh");
        };
        assert_eq!(mesh.colors.len(), 4);
        assert_eq!(instances.len(), 2);
        assert!(material.unlit);
        assert_eq!(material.blending, Blending::Additive);
        assert_eq!(material.texture.as_ref().unwrap().repeat, Vec2::new(2.0, 3.0));
        assert!(material.normal_map.as_ref().unwrap().linear);
        assert_eq!(material.normal_map.as_ref().unwrap().repeat, Vec2::new(4.0, 4.0));
        assert!(material.roughness_map.as_ref().unwrap().linear);
        assert!(material.metalness_from_roughness);
        assert!(material.ao_map.as_ref().unwrap().linear);
        assert_eq!(scene.objects.len(), 6);
        Ok(())
    }

    struct MapAssets {
        srcs: Vec<String>,
    }

    impl Assets for MapAssets {
        fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
            Err(Error::new(format!("no model {src}")))
        }

        fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
            Err(Error::new(format!("no texture {src}")))
        }

        fn env_map(&mut self, src: &str) -> Result<Arc<EnvMap>> {
            self.srcs.push(src.to_owned());
            let mut texels = vec![Vec3::splat(0.02); 8 * 4];
            texels[2] = Vec3::splat(40.0);
            Ok(Arc::new(EnvMap::from_texels(8, 4, texels)?))
        }
    }

    fn hdri_json(environment: &str, background: &str) -> String {
        format!(
            r#"{{"camera":{{"position":[0,0,4],"target":[0,0,0],"up":[0,1,0],"fov":40,"near":0.1,"far":100}},"environment":{environment},"background":{background},"toneMapping":"linear","antialias":1,"objects":[{{"kind":"mesh","component":"Mesh","geometry":"sphere","matrix":{IDENTITY_M},"material":{{"metalness":1,"roughness":0.1}}}}]}}"#
        )
    }

    #[test]
    fn tone_mapping_reads_agx_and_names_the_choices_for_another_word() -> Result<()> {
        assert_eq!(tone_mapping(Some(&serde_json::json!("agx")))?, ToneMapping::AgX);
        assert_eq!(tone_mapping(Some(&serde_json::json!("reinhard")))?, ToneMapping::Reinhard);
        assert_eq!(tone_mapping(Some(&serde_json::json!("cineon")))?, ToneMapping::Cineon);
        let message = tone_mapping(Some(&serde_json::json!("filmic"))).err().map(|error| error.message().to_owned());
        assert_eq!(
            message.as_deref(),
            Some("toneMapping must be aces, neutral, agx, reinhard, cineon or linear, not \"filmic\"")
        );
        Ok(())
    }

    #[test]
    fn path_mode_refuses_an_object_under_the_name_of_its_component() -> Result<()> {
        let parse = |quality: &str, object: &str| {
            let json = format!(r#"{{{SCENE_HEAD}{quality},"objects":[{{{object},"matrix":{IDENTITY_M}}}]}}"#);
            parse_scene(&json, &mut StubAssets)
        };
        let segments = r#""kind":"lineSegments","component":"GridHelper3D","segments":[0,0,0,1,0,0]"#;
        for (object, name) in [
            (segments, "GridHelper3D"),
            (r#""kind":"edges","geometry":"box""#, "Edges3D"),
            (r#""kind":"sprite""#, "Sprite3D"),
            (r#""kind":"emitter""#, "Emitter3D"),
            (r#""kind":"mesh","geometry":"box","material":{"soft":0.5}"#, "material.soft"),
        ] {
            let error = parse(r#","quality":{"mode":"path"}"#, object).expect_err(name);
            assert_eq!(error.message(), format!("Scene3D: path mode does not draw {name}"));
            parse("", object)?;
            parse(r#","quality":{"mode":"path"},"output":"normal""#, object)?;
        }
        Ok(())
    }

    #[test]
    fn a_stored_list_is_read_as_the_list_written_out() -> Result<()> {
        struct Lists;
        impl Assets for Lists {
            fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
                StubAssets.model(src)
            }
            fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
                StubAssets.texture(src)
            }
            fn stored(&mut self, id: &str) -> Result<Arc<[f64]>> {
                match id {
                    "positions" => Ok(Arc::from([0.0, 0.0, 0.0, 1.0, 0.0, 0.1, 0.0, 1.0, 0.0])),
                    "indices" => Ok(Arc::from([0.0, 1.0, 2.0])),
                    "half" => Ok(Arc::from([0.0, 1.5, 2.0])),
                    "short" => Ok(Arc::from([0.0, 1.0])),
                    _ => Err(Error::new(format!("no list {id}"))),
                }
            }
        }
        let parse = |positions: &str, indices: &str| {
            let object = format!(
                r#"{{"kind":"custom","component":"CustomMesh3D","positions":{positions},"indices":{indices},"matrix":{IDENTITY_M}}}"#
            );
            parse_scene(&format!(r#"{{{SCENE_HEAD},"objects":[{object}]}}"#), &mut Lists)
        };
        let by_id = parse(r#"{"stored":"positions"}"#, r#"{"stored":"indices"}"#)?;
        let written = parse("[[0,0,0],[1,0,0.1],[0,1,0]]", "[0,1,2]")?;
        assert_eq!(format!("{:?}", by_id.objects), format!("{:?}", written.objects));
        for (positions, indices, wanted) in [
            ("positions", "half", "custom index must be a non-negative integer, not 1.5"),
            ("short", "indices", "need three numbers per point, not 2"),
            ("gone", "indices", "no list gone"),
        ] {
            let stored = |id: &str| format!(r#"{{"stored":"{id}"}}"#);
            let error = parse(&stored(positions), &stored(indices)).expect_err(wanted);
            assert!(error.message().contains(wanted), "{}", error.message());
        }
        Ok(())
    }

    #[test]
    fn quality_path_is_read_and_checked() -> Result<()> {
        let parse = |quality: &str| parse_scene(&format!(r#"{{{SCENE_HEAD}{quality}}}"#), &mut StubAssets);
        assert_eq!(parse("")?.path, None);
        assert_eq!(parse(r#","quality":null"#)?.path, None);
        assert_eq!(parse(r#","quality":{"mode":"path"}"#)?.path, Some(PathTrace::default()));
        let settings = parse(r#","quality":{"mode":"path","samples":9,"bounces":2,"seed":4294967295}"#)?.path;
        assert_eq!(settings.map(|path| (path.samples, path.bounces, path.seed)), Some((9, 2, u32::MAX)));
        let denoise = |quality: &str| Ok::<_, Error>(parse(quality)?.path.map(|path| path.denoise));
        assert_eq!(denoise(r#","quality":{"mode":"path"}"#)?, Some(true));
        assert_eq!(denoise(r#","quality":{"mode":"path","denoise":null}"#)?, Some(true));
        assert_eq!(denoise(r#","quality":{"mode":"path","denoise":false}"#)?, Some(false));
        let extras = parse(r#","quality":{"mode":"path","denoise":true,"caustics":true}"#)?.path;
        assert_eq!(extras.map(|settings| (settings.denoise, settings.caustics)), Some((true, true)));
        for (quality, wanted) in [
            (r#"{"mode":"raster"}"#, "Scene3D: quality mode must be \"path\""),
            (r#"{"mode":"path","samples":4097}"#, "quality samples must be a whole number from 1 to 4096"),
            (r#"{"mode":"path","bounces":0}"#, "quality bounces must be a whole number from 1 to 16"),
            (r#"{"mode":"path","seed":1.5}"#, "quality seed must be a whole number from 0 to 4294967295"),
            (
                r#"{"mode":"path","depth":1}"#,
                "quality takes mode, samples, bounces, seed, denoise and caustics, not \"depth\"",
            ),
            (r#"{"mode":"path","denoise":1}"#, "quality denoise must be true or false"),
            (r#"{"mode":"path","caustics":"on"}"#, "quality caustics must be true or false"),
        ] {
            let message = parse(&format!(r#","quality":{quality}"#)).err().map(|error| error.message().to_owned());
            assert!(message.as_ref().is_some_and(|message| message.contains(wanted)), "{message:?}");
        }
        Ok(())
    }

    #[test]
    fn output_and_object_ids_are_read_and_checked() -> Result<()> {
        let mesh = |id: &str| {
            format!(r#"{{"kind":"mesh","component":"Mesh","geometry":"box","args":[1,1,1],"matrix":{IDENTITY_M}{id}}}"#)
        };
        let parse = |output: &str, objects: &str| {
            parse_scene(&format!(r#"{{{SCENE_HEAD}{output},"objects":[{objects}]}}"#), &mut StubAssets)
        };
        let scene =
            parse(r#","output":{"kind":"matte","ids":[7]}"#, &format!("{},{}", mesh(""), mesh(r#","objectId":7"#)))?;
        assert_eq!(scene.output, Output::Matte { ids: vec![7] });
        assert_eq!(scene.object_ids, [0, 7]);
        assert_eq!(parse(r#","output":"objectId""#, "")?.output, Output::ObjectId);
        assert_eq!(
            parse(r#","output":{"kind":"depth","near":1,"far":3}"#, "")?.output,
            Output::Depth { near: 1.0, far: 3.0 }
        );
        for (output, object, wanted) in [
            (r#","output":"normals""#, "", "output must be color, normal, objectId, depth or matte"),
            (r#","output":{"kind":"depth","near":3,"far":1}"#, "", "needs 0 <= near < far"),
            (r#","output":{"kind":"matte","ids":[]}"#, "", "needs ids from 1 to 255"),
            ("", r#","objectId":300"#, "objectId must be a whole number from 1 to 255"),
        ] {
            let objects = if object.is_empty() { String::new() } else { mesh(object) };
            let message = parse(output, &objects).err().map(|error| error.message().to_owned()).unwrap_or_default();
            assert!(message.contains(wanted), "{message}");
        }
        assert!(parse("", "")?.outputs.is_empty());
        let named = parse(r#","outputs":{"ink":"normal","hero":{"kind":"matte","ids":[7]},"same":"color"}"#, "")?;
        assert_eq!(named.output, Output::Color);
        for (name, output) in
            [("ink", Output::Normal), ("hero", Output::Matte { ids: vec![7] }), ("same", Output::Color)]
        {
            assert!(named.outputs.contains(&(name.to_owned(), output)), "{name}: {:?}", named.outputs);
        }
        let error = parse(r#","outputs":{"ink":"normals"}"#, "").expect_err("no such output");
        assert!(error.message().contains("outputs ink: output must be color"), "{}", error.message());
        Ok(())
    }

    #[test]
    fn environment_src_loads_a_map_and_background_environment_needs_one() -> Result<()> {
        let mut assets = MapAssets { srcs: Vec::new() };
        let scene = parse_scene(&hdri_json(r#"{"src":"assets/studio.hdr"}"#, r#""environment""#), &mut assets)?;
        assert_eq!(assets.srcs, ["assets/studio.hdr"]);
        assert_eq!((scene.env_map.as_ref().expect("a map").width, scene.background_environment), (8, true));
        assert_eq!(scene.background, None, "the backdrop is the map, not a colour");
        let with_sky = render::render(&scene, 32, 32, 1)?;
        assert_eq!(with_sky.rgba[3], 255, "the map fills the frame behind the sphere");
        let mut mut_scene = scene.clone();
        mut_scene.background_environment = false;
        assert_eq!(render::render(&mut_scene, 32, 32, 1)?.rgba[3], 0, "without the backdrop flag the frame is clear");

        let mut assets = MapAssets { srcs: Vec::new() };
        let header = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 1\n\xff\x80\x40\x81";
        let uri =
            format!("data:image/vnd.radiance;base64,{}", base64::engine::general_purpose::STANDARD.encode(header));
        let scene = parse_scene(&hdri_json(&format!(r#"{{"src":"{uri}"}}"#), "null"), &mut assets)?;
        assert!(assets.srcs.is_empty(), "a data URI decodes without the asset loader");
        assert_eq!(scene.env_map.as_ref().expect("a map").texels, [Vec3::new(255.0, 128.0, 64.0) / 128.0]);

        let preset = parse_scene(&hdri_json(r#""sunset""#, r#""environment""#), &mut assets);
        let message = preset.err().map(|error| error.message().to_owned()).unwrap_or_default();
        assert!(message.contains("needs environment: { src }"), "{message}");
        for (environment, cause) in [
            (r#""hdris""#, "studio, sunset, night, none or { src }"),
            (r#"{"src":7}"#, "environment src must be a string"),
            (r#"{"path":"a.hdr"}"#, "environment src must be a string"),
            ("7", "environment must be a preset name or { src }"),
        ] {
            let message = parse_scene(&hdri_json(environment, "null"), &mut assets)
                .err()
                .map(|error| error.message().to_owned())
                .unwrap_or_default();
            assert!(message.contains(cause) && message.starts_with("Scene3D:"), "{cause:?} in {message:?}");
        }
        Ok(())
    }

    #[test]
    fn parses_orthographic_camera_and_env_rotation() -> Result<()> {
        let json = r#"{
            "camera":{"position":[4,4,4],"target":[0,0,0],"up":[0,1,0],"orthoHeight":6.5,"near":0.1,"far":50},
            "environment":"studio",
            "envRotation":1.25,
            "objects":[]
        }"#;
        let mut assets = StubAssets;
        let scene = parse_scene(json, &mut assets)?;
        assert_eq!(scene.camera.ortho_height, Some(6.5));
        assert!((scene.env_rotation - 1.25).abs() < 1e-6);
        let proj = scene.camera.projection(16.0 / 9.0);
        assert!(proj.is_finite());
        assert!((proj.w_axis.w - 1.0).abs() < 1e-6, "orthographic projection has w=1");
        Ok(())
    }

    #[test]
    fn background_rotation_and_blurriness_parse_with_their_ranges() -> Result<()> {
        let json = |extra: &str| {
            format!(
                r#"{{"camera":{{"position":[0,0,4],"target":[0,0,0],"up":[0,1,0],"fov":40,"near":0.1,"far":100}},"environment":{{"src":"assets/studio.hdr"}},"background":"environment","envRotation":0.5{extra}}}"#
            )
        };
        let mut assets = MapAssets { srcs: Vec::new() };
        let scene = parse_scene(&json(r#","backgroundRotation":-1.5,"backgroundBlurriness":0.25"#), &mut assets)?;
        assert_eq!(scene.background_rotation, Some(-1.5));
        assert!((scene.background_blurriness - 0.25).abs() < 1e-6);
        assert!((scene.env_rotation - 0.5).abs() < 1e-6, "envRotation stays its own control");
        for omitted in ["", r#","backgroundRotation":null,"backgroundBlurriness":null"#] {
            let scene = parse_scene(&json(omitted), &mut assets)?;
            assert_eq!((scene.background_rotation, scene.background_blurriness), (None, 0.0), "{omitted}");
        }
        for (extra, cause) in [
            (r#","backgroundRotation":"soon""#, "Scene3D: backgroundRotation must be a finite number, not \"soon\""),
            (r#","backgroundRotation":[1]"#, "Scene3D: backgroundRotation must be a finite number"),
            (r#","backgroundBlurriness":1.5"#, "Scene3D: backgroundBlurriness must be from 0 to 1, not 1.5"),
            (r#","backgroundBlurriness":-0.1"#, "Scene3D: backgroundBlurriness must be from 0 to 1, not -0.1"),
            (
                r#","backgroundBlurriness":"sharp""#,
                "Scene3D: backgroundBlurriness must be a finite number, not \"sharp\"",
            ),
        ] {
            let message = parse_scene(&json(extra), &mut assets)
                .err()
                .map(|error| error.message().to_owned())
                .unwrap_or_default();
            assert!(message.contains(cause), "{cause:?} in {message:?}");
        }
        Ok(())
    }

    struct PosedAssets {
        asset: Arc<ModelAsset>,
        static_models: usize,
    }

    impl Default for PosedAssets {
        fn default() -> Self {
            Self { asset: Arc::new(ModelAsset::sliding(&["Slide", "Glide"], 4.0)), static_models: 0 }
        }
    }

    impl Assets for PosedAssets {
        fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
            self.static_models += 1;
            self.asset.evaluate(None, 0.0, false).map(Arc::new)
        }

        fn model_asset(&mut self, _src: &str) -> Result<Option<Arc<ModelAsset>>> {
            Ok(Some(self.asset.clone()))
        }

        fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
            Err(Error::new(format!("no texture {src}")))
        }
    }

    fn slid(fields: &str) -> Result<f32> {
        let scene = model_object(IDENTITY_M, fields, &mut PosedAssets::default())?;
        let Object::Mesh { matrix, .. } = &scene.objects[0] else {
            panic!("a mesh");
        };
        Ok(matrix.w_axis.x)
    }

    fn model_object(matrix: &str, fields: &str, assets: &mut PosedAssets) -> Result<Scene> {
        let fields = if fields.is_empty() { String::new() } else { format!(",{fields}") };
        let json = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"model","component":"Mesh","src":"clip.glb","matrix":{matrix}{fields}}}]}}"#
        );
        parse_scene(&json, assets)
    }

    #[test]
    fn a_model_with_animation_time_is_posed_by_its_clips() -> Result<()> {
        let mut assets = PosedAssets::default();
        let scene = model_object(IDENTITY_M, r#""animation":"Slide","animationTime":0.5"#, &mut assets)?;
        assert_eq!(assets.static_models, 0, "the still model is not loaded for an animated one");
        let Object::Mesh { matrix, .. } = &scene.objects[0] else {
            panic!("a mesh");
        };
        assert_eq!(*matrix, Mat4::from_translation(Vec3::new(0.5, 0.0, 0.0)), "the posed part replaces the still one");

        assert_eq!(
            slid(r#""animation":1,"animationTime":5"#)?,
            2.0,
            "clip 1 loops by default, and slides twice as far"
        );
        assert_eq!(slid(r#""animation":1,"animationTime":5,"animationLoop":false"#)?, 8.0, "and clamps on request");
        assert_eq!(slid(r#""animationTime":0.25"#)?, 0.0, "a time without a clip is the rest pose");

        let mut assets = PosedAssets::default();
        let moved = "[1,0,0,0,0,1,0,0,0,0,1,0,1,0,0,1]";
        let scene = model_object(moved, r#""animation":"Slide","animationTime":0.5"#, &mut assets)?;
        let Object::Mesh { matrix, .. } = &scene.objects[0] else {
            panic!("a mesh");
        };
        assert_eq!(
            *matrix,
            Mat4::from_translation(Vec3::new(1.5, 0.0, 0.0)),
            "the Mesh's own transform applies to the pose"
        );

        let mut assets = PosedAssets::default();
        let scene = model_object(IDENTITY_M, "", &mut assets)?;
        assert_eq!(assets.static_models, 1, "a still model never goes through the pose path");
        assert_eq!(scene.objects.len(), 1);
        Ok(())
    }

    #[test]
    fn model_animations_crossfade_by_weight_and_add_layers() -> Result<()> {
        let fade = |weight: f32| {
            slid(&format!(
                r#""animations":[{{"clip":"Slide","time":1,"weight":{}}},{{"clip":"Glide","time":1,"weight":{weight}}}]"#,
                1.0 - weight
            ))
        };
        assert_eq!([fade(0.0)?, fade(0.5)?, fade(1.0)?], [1.0, 1.5, 2.0], "Slide moves 1 a second and Glide 2");
        assert_eq!(slid(r#""animations":[{"clip":"Slide","time":1,"weight":0.25}]"#)?, 0.25, "the rest pose fills in");
        let added =
            r#""animations":[{"clip":"Slide","time":1},{"clip":"Glide","time":0.5,"weight":0.5,"additive":true}]"#;
        assert_eq!(slid(added)?, 1.5, "an additive layer adds its change since the start of its clip");
        let error = |fields: &str| slid(fields).expect_err("an error").message().to_owned();
        assert!(error(r#""animations":[{"time":1}]"#).contains("model animations clip is required"));
        assert!(error(r#""animations":[{"clip":0,"time":1,"weight":-1}]"#).contains("model animations weight"));
        assert!(
            error(r#""animation":0,"animationTime":0,"animations":[{"clip":0,"time":1}]"#)
                .contains("cannot both be set")
        );
        Ok(())
    }

    #[test]
    fn a_model_animation_needs_a_time_and_a_name_or_index() {
        let error = |fields: &str| {
            let message = model_object(IDENTITY_M, fields, &mut PosedAssets::default())
                .expect_err("an error")
                .message()
                .to_owned();
            assert!(message.contains("Mesh: "), "{message}");
            message
        };
        assert!(error(r#""animation":"Slide""#).contains("model animation needs animationTime"));
        assert!(
            error(r#""animation":1.5,"animationTime":0"#)
                .contains("model animation must be a clip name or index, not 1.5")
        );
        assert!(error(r#""animationTime":"soon""#).contains("model animationTime must be a finite number"));
        assert!(
            error(r#""animationTime":0,"animationLoop":"yes""#).contains("model animationLoop must be true or false")
        );
    }

    #[test]
    fn text_letters_place_each_glyph_and_skip_null_ones() -> Result<()> {
        let draw = |letters: &str| -> Result<Vec<u8>> {
            let json = format!(
                r#"{{{SCENE_HEAD},"objects":[{{"kind":"text","component":"Text3D","text":"I I","size":0.8{letters},"matrix":{IDENTITY_M},"material":{{"color":[1,0.1,0.1]}}}}]}}"#
            );
            let scene = parse_scene(&json, &mut StubAssets)?;
            Ok(crate::render::render(&scene, 96, 64, 1)?.rgba)
        };
        let still = draw(&format!(r#","letters":[{IDENTITY_M},null,{IDENTITY_M}]"#))?;
        assert_eq!(still, draw("")?);
        let gone = draw(&format!(r#","letters":[null,null,{IDENTITY_M}]"#))?;
        assert_ne!(gone, still);
        assert_ne!(gone, draw(r#","letters":[null,null,null]"#)?);
        Ok(())
    }

    #[test]
    fn texture_uv_offset_and_rotation_parse_and_reject_invalid_values() -> Result<()> {
        let json = format!(
            r#"{{
                "camera":{{"position":[0,0,4],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},
                "objects":[{{
                    "kind":"mesh","component":"Mesh","geometry":"plane","args":[1,1],"matrix":{IDENTITY_M},
                    "material":{{
                        "map":{{"svg":"<svg/>","width":16,"height":16,"repeat":[2,3],"offset":[0.25,-0.5],"rotation":1.5}},
                        "emissiveMap":{{"scene":{{"camera":{{}}}},"width":16,"height":16,"offset":[0.1,0.2],"rotation":0.5}},
                        "normalMap":{{"src":"n.png","offset":[0.5,0.25],"rotation":-0.75}}
                    }}
                }}]
            }}"#
        );
        struct TexAssets;

        impl Assets for TexAssets {
            fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
                Err(Error::new(format!("no model {src}")))
            }

            fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
                Ok(Arc::new(Texture::from_srgb_rgba8(1, 1, &[200, 100, 50, 255])?))
            }

            fn svg_texture(
                &mut self,
                _svg: &str,
                _width: u32,
                _height: u32,
                _embeds: &[(String, SvgEmbed)],
            ) -> Result<Arc<Texture>> {
                Ok(Arc::new(Texture::from_srgb_rgba8(1, 1, &[10, 200, 30, 255])?))
            }

            fn scene_texture(&mut self, _scene_json: &str, _width: u32, _height: u32) -> Result<Arc<Texture>> {
                Ok(Arc::new(Texture::from_srgb_rgba8(1, 1, &[30, 40, 220, 255])?))
            }
        }

        let mut assets = TexAssets;
        let scene = parse_scene(&json, &mut assets)?;
        let Object::Mesh { material, .. } = &scene.objects[0] else {
            panic!("mesh");
        };
        let map = material.texture.as_ref().unwrap();
        assert_eq!(map.repeat, Vec2::new(2.0, 3.0));
        assert_eq!(map.offset, Vec2::new(0.25, -0.5));
        assert!((map.rotation - 1.5).abs() < 1e-6);

        let emissive = material.emissive_map.as_ref().unwrap();
        assert_eq!(emissive.offset, Vec2::new(0.1, 0.2));
        assert!((emissive.rotation - 0.5).abs() < 1e-6);

        let normal = material.normal_map.as_ref().unwrap();
        assert_eq!(normal.offset, Vec2::new(0.5, 0.25));
        assert!((normal.rotation + 0.75).abs() < 1e-6);

        for (bad_map, expected) in [
            (r#"{"src":"n.png","offset":["bad",0]}"#, "material map offset must be a finite number"),
            (r#"{"src":"n.png","offset":[1e40,0]}"#, "material map offset must be a finite number"),
            (r#"{"src":"n.png","rotation":"bad"}"#, "material map rotation must be a finite number"),
            (r#"{"src":"n.png","rotation":1e40}"#, "material map rotation must be a finite number"),
        ] {
            let bad_json = format!(
                r#"{{"camera":{{"position":[0,0,4],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"objects":[{{"kind":"mesh","component":"Mesh","geometry":"plane","args":[1,1],"matrix":{IDENTITY_M},"material":{{"map":{bad_map}}}}}]}}"#
            );
            let err = parse_scene(&bad_json, &mut assets).expect_err("invalid uv transform").to_string();
            assert!(err.contains(expected), "{err}");
        }
        Ok(())
    }

    #[test]
    fn points_json_parses_defaults_and_rejects_invalid_fields() -> Result<()> {
        let json = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"points","component":"Points3D","positions":[0,0,0,1,0,0],"matrix":{IDENTITY_M}}}]}}"#
        );
        let scene = parse_scene(&json, &mut StubAssets)?;
        assert_eq!(scene.objects.len(), 1);
        for (bad_obj, label) in [
            (r#"{"kind":"points","positions":[0,0,0,1,0,0],"colors":[[1,0,0]]}"#, "colors length"),
            (r#"{"kind":"points","positions":[0,0,0,1,0,0],"sizes":[0.1]}"#, "sizes length"),
            (r#"{"kind":"points","positions":[0,0,0],"size":-0.2}"#, "size"),
            (r#"{"kind":"points","positions":[[0,0,0]],"matrix":[0,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}"#, "singular"),
        ] {
            let bad = format!(r#"{{{SCENE_HEAD},"objects":[{bad_obj}]}}"#);
            let err = parse_scene(&bad, &mut StubAssets).expect_err(label).to_string();
            assert!(err.contains("Points3D"), "error for {label} should name Points3D: {err}");
        }
        Ok(())
    }

    fn objects_of(object: &str) -> Result<Vec<Object>> {
        Ok(parse_scene(&format!(r#"{{{SCENE_HEAD},"objects":[{object}]}}"#), &mut StubAssets)?.objects)
    }

    #[test]
    fn soft_is_read_on_points_sprites_and_materials_and_a_bad_one_is_named() -> Result<()> {
        let objects = objects_of(
            r#"{"kind":"points","positions":[0,0,0],"soft":0.3},{"kind":"sprite","soft":0.5},{"kind":"mesh","geometry":"box","material":{"soft":0.4}}"#,
        )?;
        let [Object::Points { soft: points, .. }, Object::Sprite { soft: sprite, .. }, Object::Mesh { material, .. }] =
            objects.as_slice()
        else {
            panic!("points, a sprite and a mesh")
        };
        assert_eq!((*points, *sprite, material.soft()), (0.3, 0.5, 0.4));
        assert!(material.is_transparent(), "a soft material is see-through at full opacity");
        for (object, expected) in [
            (
                r#"{"kind":"points","positions":[0,0,0],"soft":-1}"#,
                "Points3D: soft must be a finite number 0 or above, not -1",
            ),
            (r#"{"kind":"sprite","soft":-1}"#, "Sprite3D: soft must be a finite number 0 or above, not -1"),
            (
                r#"{"kind":"mesh","geometry":"box","material":{"soft":-1}}"#,
                "soft must be a finite number 0 or above, not -1",
            ),
        ] {
            let error = objects_of(object).expect_err(expected).to_string();
            assert!(error.contains(expected), "{error}");
        }
        Ok(())
    }

    #[test]
    fn an_emitter_becomes_the_points_alive_at_its_time() -> Result<()> {
        let alive = |settings: &str| -> Result<(Vec<Vec3>, Vec<Vec3>)> {
            let mut objects = objects_of(&format!(r#"{{"kind":"emitter"{settings}}}"#))?;
            let Some(Object::Points { positions, tails, .. }) = objects.pop() else { panic!("points") };
            Ok((positions, tails))
        };
        assert_eq!(alive(r#","time":1"#)?.0.len(), 61);
        assert_eq!(alive(r#","time":-1"#)?.0.len(), 0);
        let (positions, tails) = alive(r#","burst":5,"rate":0,"time":0.5,"shape":"streak""#)?;
        assert_eq!((positions.len(), tails.len()), (5, 5));
        let trail = r#","rate":2,"time":1,"speed":[0,0],"origin":{"from":0,"step":0.5,"points":[0,0,0,1,0,0,2,0,0]}"#;
        assert_eq!(alive(trail)?.0, [Vec3::ZERO, Vec3::X, Vec3::X * 2.0]);
        let full = r#","time":0.4,"duration":3,"direction":[1,1,0],"spread":90,"gravity":[0,-9.81,0],"drag":0.4,"turbulence":{"scale":1,"strength":0.2},"toward":{"position":[1,1,1],"strength":0.5},"floor":{},"size":[0.2,0.1],"opacity":[0.5,1],"colors":[[1,0,0],[0,1,0]],"colorOverLife":[[1,1,1],[0.5,0.5,0.5]],"soft":0.2,"seed":9,"blending":"additive""#;
        assert!(!alive(full)?.0.is_empty());
        Ok(())
    }

    #[test]
    fn a_bad_emitter_setting_is_named() {
        for (settings, expected) in [
            (r#""rate":4000,"burst":1000"#, "rate x life plus burst must be at most 5000 particles, got 9000"),
            (r#""gravity":[0,1,0],"floor":{}"#, "floor needs gravity that points down"),
            (r#""burst":2.5"#, "burst"),
            (r#""size":[1]"#, "size must be a list of 2 numbers"),
            (r#""turbulence":{"scale":1}"#, "turbulence"),
            (r#""shape":"square""#, "shape must be disc or streak, not \"square\""),
            (r#""shape":"streak","map":{"src":"n.png"}"#, "map is for the disc shape"),
            (r#""soft":-1"#, "soft must be a finite number 0 or above, not -1"),
            (r#""blending":"screen""#, "blending"),
        ] {
            let error = objects_of(&format!(r#"{{"kind":"emitter",{settings}}}"#)).expect_err(expected).to_string();
            assert!(error.contains("Emitter3D: ") && error.contains(expected), "{error}");
        }
    }

    #[test]
    fn rect_area_light_parses_defaults_and_rejects_invalid_values() -> Result<()> {
        let json = format!(
            r#"{{{SCENE_HEAD},"lights":[{{"type":"rectArea","position":[0,2,4],"target":[0,0,0]}},{{"type":"rectArea","width":4,"height":0.4,"position":[1,2,3],"target":[0,0,0]}}]}}"#
        );
        let scene = parse_scene(&json, &mut StubAssets)?;
        assert_eq!(scene.lights.len(), 2);
        assert!(matches!(scene.lights[0].kind, LightKind::RectArea { width, height } if width == 1.0 && height == 1.0));
        assert!(
            matches!(scene.lights[1].kind, LightKind::RectArea { width, height } if (width - 4.0).abs() < 1e-6 && (height - 0.4).abs() < 1e-6)
        );

        for bad_light in [
            r#"{"type":"rectArea","width":0,"height":1,"position":[0,0,3],"target":[0,0,0]}"#,
            r#"{"type":"rectArea","width":1,"height":-2,"position":[0,0,3],"target":[0,0,0]}"#,
            r#"{"type":"rectArea","width":"bad","height":1,"position":[0,0,3],"target":[0,0,0]}"#,
            r#"{"type":"rectArea","width":2,"height":2,"position":[1,2,3],"target":[1,2,3]}"#,
        ] {
            let bad = format!(r#"{{{SCENE_HEAD},"lights":[{bad_light}]}}"#);
            let err = parse_scene(&bad, &mut StubAssets).expect_err("invalid rectArea light").to_string();
            assert!(err.contains("Light"), "expected Light in error, got: {err}");
        }
        Ok(())
    }

    #[test]
    fn sprite_json_parses_defaults_and_rejects_invalid_fields() -> Result<()> {
        let json = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"sprite"}},{{"kind":"sprite","position":[1,2,3],"size":[2,0.5],"center":[0,0],"rotation":1.5,"color":[1,0,0],"opacity":0.5,"sizeAttenuation":false,"blending":"additive","depthTest":false}}]}}"#
        );
        let scene = parse_scene(&json, &mut StubAssets)?;
        assert_eq!(scene.objects.len(), 2);
        let Object::Sprite { position, size, center, rotation, color, size_attenuation, blending, depth_test, .. } =
            &scene.objects[0]
        else {
            panic!("expected Sprite");
        };
        assert_eq!(*position, Vec3::ZERO);
        assert_eq!(*size, Vec2::ONE);
        assert_eq!(*center, Vec2::splat(0.5));
        assert_eq!(*rotation, 0.0);
        assert_eq!(*color, Vec4::ONE);
        assert!(*size_attenuation);
        assert_eq!(*blending, Blending::Normal);
        assert!(*depth_test);

        let Object::Sprite { position, size, center, rotation, color, size_attenuation, blending, depth_test, .. } =
            &scene.objects[1]
        else {
            panic!("expected Sprite");
        };
        assert_eq!(*position, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(*size, Vec2::new(2.0, 0.5));
        assert_eq!(*center, Vec2::ZERO);
        assert!((rotation - 1.5).abs() < 1e-6);
        assert!((color.w - 0.5).abs() < 1e-6);
        assert!(!*size_attenuation);
        assert_eq!(*blending, Blending::Additive);
        assert!(!*depth_test);

        for (bad_obj, label) in [
            (r#"{"kind":"sprite","size":0}"#, "zero size"),
            (r#"{"kind":"sprite","size":[-1,1]}"#, "negative size"),
            (r#"{"kind":"sprite","size":"bad"}"#, "bad size"),
            (r#"{"kind":"sprite","center":[0]}"#, "center len"),
            (r#"{"kind":"sprite","position":[0,1]}"#, "pos len"),
            (r#"{"kind":"sprite","rotation":"bad"}"#, "rotation"),
            (r#"{"kind":"sprite","opacity":2}"#, "opacity"),
            (r#"{"kind":"sprite","depthTest":"yes"}"#, "depthTest"),
            (r#"{"kind":"sprite","matrix":[0,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}"#, "singular"),
        ] {
            let bad = format!(r#"{{{SCENE_HEAD},"objects":[{bad_obj}]}}"#);
            let err = parse_scene(&bad, &mut StubAssets).expect_err(label).to_string();
            assert!(err.contains("Sprite3D"), "error for {label} should name Sprite3D: {err}");
        }
        Ok(())
    }

    #[test]
    fn edges_json_parses_primitive_model_and_rejects_invalid_fields() -> Result<()> {
        struct ModelAssets;
        impl Assets for ModelAssets {
            fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
                if src == "cube.glb" {
                    let mesh = Arc::new(geometry::primitive("box", &[1.0, 1.0, 1.0])?);
                    return Ok(Arc::new(vec![ModelPart {
                        mesh,
                        material: Material::default(),
                        matrix: Mat4::from_translation(Vec3::new(2.0, 0.0, 0.0)),
                        ..ModelPart::default()
                    }]));
                }
                if src == "dense.glb" {
                    let mut mesh = Mesh::default();
                    let count = 17_000u32;
                    for i in 0..count {
                        let base = i * 3;
                        let x = i as f32 * 0.01;
                        mesh.positions.extend([
                            Vec3::new(x, 0.0, 0.0),
                            Vec3::new(x + 0.005, 0.0, 0.0),
                            Vec3::new(x, 0.005, 0.0),
                        ]);
                        mesh.normals.extend([Vec3::Z; 3]);
                        mesh.indices.extend([base, base + 1, base + 2]);
                    }
                    return Ok(Arc::new(vec![ModelPart {
                        mesh: Arc::new(mesh),
                        material: Material::default(),
                        matrix: Mat4::IDENTITY,
                        ..ModelPart::default()
                    }]));
                }
                Err(Error::new(format!("no model {src}")))
            }

            fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
                Err(Error::new(format!("no texture {src}")))
            }
        }

        let mut assets = ModelAssets;
        let prim_json = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"edges","geometry":"box","args":[1,1,1],"threshold":15,"color":[1,0,0],"width":0.03,"opacity":0.5,"matrix":{IDENTITY_M}}}]}}"#
        );
        let prim_scene = parse_scene(&prim_json, &mut assets)?;
        assert_eq!(prim_scene.objects.len(), 1);
        let Object::LineSegments { segments, width, color, .. } = &prim_scene.objects[0] else {
            panic!("edges emits Object::LineSegments");
        };
        assert_eq!(segments.len(), 12);
        assert!((*width - 0.03).abs() < 1e-6);
        assert!((color.w - 0.5).abs() < 1e-6);

        let model_json =
            format!(r#"{{{SCENE_HEAD},"objects":[{{"kind":"edges","src":"cube.glb","matrix":{IDENTITY_M}}}]}}"#);
        let model_scene = parse_scene(&model_json, &mut assets)?;
        assert_eq!(model_scene.objects.len(), 1);
        let Object::LineSegments { segments, .. } = &model_scene.objects[0] else {
            panic!("model edges emit Object::LineSegments");
        };
        assert_eq!(segments.len(), 12);
        assert!(
            segments[0][0].x >= 1.4 && segments[0][1].x >= 1.4,
            "part.matrix translates model edges: {:?}",
            segments[0]
        );

        for (bad_obj, label) in [
            (r#"{"kind":"edges"}"#, "missing both"),
            (r#"{"kind":"edges","geometry":"box","src":"cube.glb"}"#, "both set"),
            (r#"{"kind":"edges","geometry":"box","threshold":-5}"#, "negative threshold"),
            (r#"{"kind":"edges","geometry":"box","threshold":181}"#, "threshold > 180"),
            (r#"{"kind":"edges","geometry":"box","width":0}"#, "zero width"),
            (r#"{"kind":"edges","geometry":"box","opacity":1.5}"#, "opacity > 1"),
            (r#"{"kind":"edges","geometry":"box","matrix":[0,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}"#, "singular"),
            (r#"{"kind":"edges","src":"dense.glb"}"#, "segment cap"),
        ] {
            let bad = format!(r#"{{{SCENE_HEAD},"objects":[{bad_obj}]}}"#);
            let err = parse_scene(&bad, &mut assets).expect_err(label).to_string();
            assert!(err.contains("Edges3D"), "error for {label} should name Edges3D: {err}");
        }
        Ok(())
    }

    #[test]
    fn json_parses_shadow_radius_and_post_lut_with_strict_validation() -> Result<()> {
        struct LutAssets {
            calls: Vec<String>,
        }
        impl Assets for LutAssets {
            fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
                unreachable!()
            }
            fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
                unreachable!()
            }
            fn lut(&mut self, src: &str) -> Result<Arc<Lut3D>> {
                self.calls.push(src.to_owned());
                Lut3D::parse("LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n").map(Arc::new)
            }
        }
        let mut assets = LutAssets { calls: Vec::new() };
        let cube = "LUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n";
        let data_uri = format!("data:text/plain;base64,{}", base64::engine::general_purpose::STANDARD.encode(cube));
        let json = format!(
            r#"{{{SCENE_HEAD},"post":{{"lut":"{data_uri}","lutIntensity":0.5}},"lights":[{{"type":"directional","shadowRadius":0.15}}],"objects":[]}}"#
        );
        let scene = parse_scene(&json, &mut assets)?;
        assert!((scene.lights[0].shadow_radius - 0.15).abs() < 1e-6);
        let post = scene.post.expect("post");
        assert!(post.lut.is_some());
        assert!((post.lut_intensity - 0.5).abs() < 1e-6);
        assert!(assets.calls.is_empty());

        let asset_json = format!(r#"{{{SCENE_HEAD},"post":{{"lut":"grade.cube"}},"objects":[]}}"#);
        let scene = parse_scene(&asset_json, &mut assets)?;
        assert_eq!(assets.calls, vec!["grade.cube"]);
        assert!((scene.post.expect("post").lut_intensity - 1.0).abs() < 1e-6);

        let bad_radius = format!(r#"{{{SCENE_HEAD},"lights":[{{"type":"spot","shadowRadius":-0.1}}],"objects":[]}}"#);
        let err = parse_scene(&bad_radius, &mut assets).expect_err("negative shadowRadius").to_string();
        assert!(err.contains("Light") && err.contains("shadowRadius"), "{err}");

        for bad_post in [
            r#"{"lut":""}"#,
            r#"{"lut":42}"#,
            r#"{"lut":"data:text/plain,not-a-cube"}"#,
            r#"{"lutIntensity":-0.1}"#,
            r#"{"lutIntensity":1.2}"#,
        ] {
            let bad = format!(r#"{{{SCENE_HEAD},"post":{bad_post},"objects":[]}}"#);
            let err = parse_scene(&bad, &mut assets).expect_err(bad_post).to_string();
            assert!(err.contains("post") && err.contains("lut"), "{bad_post}: {err}");
        }
        Ok(())
    }

    #[test]
    fn json_parses_instanced_gltf_models() -> Result<()> {
        struct TwoPartAssets;
        impl Assets for TwoPartAssets {
            fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
                let mesh = Arc::new(geometry::primitive("box", &[1.0, 1.0, 1.0])?);
                Ok(Arc::new(vec![
                    ModelPart {
                        mesh: mesh.clone(),
                        material: Material::default(),
                        matrix: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
                        ..ModelPart::default()
                    },
                    ModelPart {
                        mesh,
                        material: Material::default(),
                        matrix: Mat4::from_translation(Vec3::new(0.0, -1.0, 0.0)),
                        ..ModelPart::default()
                    },
                ]))
            }
            fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
                unreachable!()
            }
        }
        let mut assets = TwoPartAssets;
        let json = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"model","component":"Mesh","src":"pair.glb","matrix":{IDENTITY_M},"instances":{{"matrices":[{IDENTITY_M},{IDENTITY_M}],"colors":[[1,0,0,1],[0,1,0,1]]}}}}]}}"#
        );
        let scene = parse_scene(&json, &mut assets)?;
        assert_eq!(scene.objects.len(), 2);
        for obj in &scene.objects {
            let Object::InstancedMesh { instances, .. } = obj else {
                panic!("expected InstancedMesh for glTF part");
            };
            assert_eq!(instances.len(), 2);
        }

        let empty_json = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"model","component":"Mesh","src":"pair.glb","matrix":{IDENTITY_M},"instances":{{"matrices":[]}}}}]}}"#
        );
        let empty_scene = parse_scene(&empty_json, &mut assets)?;
        assert!(empty_scene.objects.is_empty());
        Ok(())
    }

    #[test]
    fn json_parses_alpha_mode_and_texture_wrap_filter() -> Result<()> {
        struct SimpleTexAssets;
        impl Assets for SimpleTexAssets {
            fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
                unreachable!()
            }
            fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
                Ok(Arc::new(Texture::from_srgb_rgba8(1, 1, &[255, 255, 255, 255])?))
            }
        }
        let mut assets = SimpleTexAssets;
        let json = format!(
            r#"{{{SCENE_HEAD},"objects":[
                {{"kind":"mesh","geometry":"plane","args":[1,1],"matrix":{IDENTITY_M},"material":{{"alphaMode":"mask","alphaCutoff":0.25,"map":{{"src":"a.png","repeat":[2,2],"wrap":"clamp","filter":"nearest"}}}}}},
                {{"kind":"mesh","geometry":"plane","args":[1,1],"matrix":{IDENTITY_M},"material":{{"alphaMode":"opaque","map":{{"src":"a.png","wrap":"mirror","filter":"linear"}}}}}},
                {{"kind":"mesh","geometry":"plane","args":[1,1],"matrix":{IDENTITY_M},"material":{{"alphaMode":"blend"}}}},
                {{"kind":"mesh","geometry":"plane","args":[1,1],"matrix":{IDENTITY_M},"material":{{"alphaMode":"mask"}}}}
            ]}}"#
        );
        let scene = parse_scene(&json, &mut assets)?;
        let Object::Mesh { material: m0, .. } = &scene.objects[0] else { panic!("mesh 0") };
        assert_eq!(m0.alpha_mode, AlphaMode::Mask { cutoff: 0.25 });
        let t0 = m0.texture.as_ref().unwrap();
        assert_eq!(t0.repeat, Vec2::new(2.0, 2.0));
        assert_eq!(t0.wrap_u, TextureWrap::ClampToEdge);
        assert_eq!(t0.wrap_v, TextureWrap::ClampToEdge);
        assert_eq!(t0.filter, TextureFilter::Nearest);

        let Object::Mesh { material: m1, .. } = &scene.objects[1] else { panic!("mesh 1") };
        assert_eq!(m1.alpha_mode, AlphaMode::Opaque);
        let t1 = m1.texture.as_ref().unwrap();
        assert_eq!(t1.wrap_u, TextureWrap::MirroredRepeat);
        assert_eq!(t1.wrap_v, TextureWrap::MirroredRepeat);
        assert_eq!(t1.filter, TextureFilter::Linear);

        let Object::Mesh { material: m2, .. } = &scene.objects[2] else { panic!("mesh 2") };
        assert_eq!(m2.alpha_mode, AlphaMode::Blend);

        let Object::Mesh { material: m3, .. } = &scene.objects[3] else { panic!("mesh 3") };
        assert_eq!(m3.alpha_mode, AlphaMode::Mask { cutoff: 0.5 });

        for bad_mat in [
            r#"{"alphaMode":"invalid"}"#,
            r#"{"alphaMode":"mask","alphaCutoff":1.5}"#,
            r#"{"alphaCutoff":-0.1}"#,
            r#"{"map":{"src":"a.png","wrap":"border"}}"#,
            r#"{"map":{"src":"a.png","filter":"cubic"}}"#,
        ] {
            let bad = format!(
                r#"{{{SCENE_HEAD},"objects":[{{"kind":"mesh","geometry":"plane","args":[1,1],"matrix":{IDENTITY_M},"material":{bad_mat}}}]}}"#
            );
            assert!(parse_scene(&bad, &mut assets).is_err(), "{bad_mat} should fail");
        }
        Ok(())
    }

    #[test]
    fn json_parses_light_shadow_bias_penumbra_and_distance() -> Result<()> {
        let json = format!(
            r#"{{{SCENE_HEAD},"lights":[
                {{"type":"directional","shadowBias":0.002}},
                {{"type":"spot","penumbra":0.4,"distance":12.5}},
                {{"type":"point"}}
            ],"objects":[]}}"#
        );
        let scene = parse_scene(&json, &mut StubAssets)?;
        assert_eq!(scene.lights[0].shadow_bias, Some(0.002));
        assert_eq!(scene.lights[0].penumbra, None);
        assert_eq!(scene.lights[0].distance, None);
        assert_eq!(scene.lights[1].penumbra, Some(0.4));
        assert_eq!(scene.lights[1].distance, Some(12.5));
        assert_eq!(scene.lights[2].shadow_bias, None);
        assert_eq!(scene.lights[2].penumbra, None);
        assert_eq!(scene.lights[2].distance, None);

        for (bad_light, needle) in [
            (r#"{"type":"directional","shadowBias":-0.001}"#, "shadowBias"),
            (r#"{"type":"directional","shadowBias":"bad"}"#, "shadowBias"),
            (r#"{"type":"spot","penumbra":-0.1}"#, "penumbra"),
            (r#"{"type":"spot","penumbra":1.2}"#, "penumbra"),
            (r#"{"type":"point","distance":0}"#, "distance"),
            (r#"{"type":"point","distance":-3}"#, "distance"),
        ] {
            let bad = format!(r#"{{{SCENE_HEAD},"lights":[{bad_light}],"objects":[]}}"#);
            let err = parse_scene(&bad, &mut StubAssets).expect_err(needle).to_string();
            assert!(err.contains("Light") && err.contains(needle), "{err}");
        }
        Ok(())
    }

    #[test]
    fn json_parses_line_segments_nested_and_flat() -> Result<()> {
        let json = format!(
            r#"{{{SCENE_HEAD},"objects":[
                {{"kind":"lineSegments","segments":[[[0,0,0],[1,0,0]],[[0,1,0],[1,1,0]]],"width":0.05,"color":[1,0,0],"opacity":0.5,"matrix":{IDENTITY_M}}},
                {{"kind":"lineSegments","segments":[[0,0,0],[0,1,0],[1,0,0],[1,1,0]],"matrix":{IDENTITY_M}}},
                {{"kind":"lineSegments","segments":[0,0,0,1,2,3],"matrix":{IDENTITY_M}}},
                {{"kind":"lineSegments","segments":[],"matrix":{IDENTITY_M}}}
            ]}}"#
        );
        let scene = parse_scene(&json, &mut StubAssets)?;
        assert_eq!(scene.objects.len(), 3);
        let Object::LineSegments { segments, width, color, .. } = &scene.objects[0] else {
            panic!("expected LineSegments 0");
        };
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0], [Vec3::ZERO, Vec3::X]);
        assert_eq!(segments[1], [Vec3::Y, Vec3::new(1.0, 1.0, 0.0)]);
        assert!((*width - 0.05).abs() < 1e-6);
        assert!((color.w - 0.5).abs() < 1e-6);

        let Object::LineSegments { segments, width, .. } = &scene.objects[1] else {
            panic!("expected LineSegments 1");
        };
        assert_eq!(segments.len(), 2);
        assert!((*width - 0.02).abs() < 1e-6);

        let Object::LineSegments { segments, .. } = &scene.objects[2] else {
            panic!("expected LineSegments 2");
        };
        assert_eq!(segments, &[[Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)]]);

        for bad_obj in [
            r#"{"kind":"lineSegments","segments":[[0,0,0]]}"#,
            r#"{"kind":"lineSegments","segments":[0,0,0,1]}"#,
            r#"{"kind":"lineSegments","segments":[[[0,0,0]]]}"#,
            r#"{"kind":"lineSegments","segments":[[[0,0,0],[1,0,0]]],"width":0}"#,
        ] {
            let bad = format!(r#"{{{SCENE_HEAD},"objects":[{bad_obj}]}}"#);
            assert!(parse_scene(&bad, &mut StubAssets).is_err(), "{bad_obj} should fail");
        }
        Ok(())
    }

    #[test]
    fn json_parses_post_halation_and_threshold() -> Result<()> {
        let json = format!(r#"{{{SCENE_HEAD},"post":{{"halation":0.35,"halationThreshold":0.6}},"objects":[]}}"#);
        let scene = parse_scene(&json, &mut StubAssets)?;
        let post = scene.post.expect("post");
        assert!((post.halation - 0.35).abs() < 1e-6);
        assert!((post.halation_threshold - 0.6).abs() < 1e-6);

        let defaults_json = format!(r#"{{{SCENE_HEAD},"post":{{}},"objects":[]}}"#);
        let defaults = parse_scene(&defaults_json, &mut StubAssets)?.post.expect("post");
        assert_eq!(defaults.halation, 0.0);
        assert!((defaults.halation_threshold - 0.8).abs() < 1e-6);

        for (bad_post, needle) in [
            (r#"{"halation":-0.1}"#, "halation"),
            (r#"{"halation":1.1}"#, "halation"),
            (r#"{"halationThreshold":-0.1}"#, "halationThreshold"),
            (r#"{"halationThreshold":1.5}"#, "halationThreshold"),
        ] {
            let bad = format!(r#"{{{SCENE_HEAD},"post":{bad_post},"objects":[]}}"#);
            let err = parse_scene(&bad, &mut StubAssets).expect_err(needle).to_string();
            assert!(err.contains("post") && err.contains(needle), "{err}");
        }
        Ok(())
    }

    #[test]
    fn json_parses_shader_vertex_wgsl_and_alias() -> Result<()> {
        let valid_wgsl = "fn shade_custom(input: CustomInput) -> vec4f { return vec4f(1.0); }";
        let valid_vertex = "fn displace_vertex(input: VertexInput) -> VertexOutput { return VertexOutput(input.position, input.normal); }";
        let json = format!(
            r#"{{{SCENE_HEAD},"objects":[
                {{"kind":"mesh","geometry":"box","args":[1,1,1],"matrix":{IDENTITY_M},"material":{{"shader":{{"wgsl":"{valid_wgsl}","vertexWgsl":"{valid_vertex}"}}}}}},
                {{"kind":"mesh","geometry":"box","args":[1,1,1],"matrix":{IDENTITY_M},"material":{{"shader":{{"wgsl":"{valid_wgsl}","vertex":"{valid_vertex}"}}}}}}
            ]}}"#
        );
        let scene = parse_scene(&json, &mut StubAssets)?;
        let Object::Mesh { material: m0, .. } = &scene.objects[0] else { panic!("mesh 0") };
        assert_eq!(m0.shader.as_ref().unwrap().vertex_wgsl.as_deref(), Some(valid_vertex));
        let Object::Mesh { material: m1, .. } = &scene.objects[1] else { panic!("mesh 1") };
        assert_eq!(m1.shader.as_ref().unwrap().vertex_wgsl.as_deref(), Some(valid_vertex));

        let empty_v = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"mesh","geometry":"box","args":[1,1,1],"matrix":{IDENTITY_M},"material":{{"shader":{{"wgsl":"{valid_wgsl}","vertexWgsl":"   "}}}}}}]}}"#
        );
        let err = parse_scene(&empty_v, &mut StubAssets).expect_err("empty vertexWgsl").to_string();
        assert!(err.contains("vertexWgsl"), "{err}");
        Ok(())
    }

    #[test]
    fn json_parses_model_material_and_node_overrides() -> Result<()> {
        struct TwoPartAssets;
        impl Assets for TwoPartAssets {
            fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
                let mesh = Arc::new(geometry::primitive("box", &[1.0, 1.0, 1.0])?);
                let m1 = Material { metalness: 0.2, ..Material::default() };
                Ok(Arc::new(vec![
                    ModelPart {
                        mesh: mesh.clone(),
                        material: Material::default(),
                        matrix: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
                        ..ModelPart::default()
                    },
                    ModelPart {
                        mesh,
                        material: m1,
                        matrix: Mat4::from_translation(Vec3::new(0.0, -1.0, 0.0)),
                        ..ModelPart::default()
                    },
                ]))
            }
            fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
                unreachable!()
            }
        }
        let mut assets = TwoPartAssets;
        let json = format!(
            r#"{{{SCENE_HEAD},"objects":[{{
                "kind":"model","component":"Mesh","src":"pair.glb",
                "matrix":[1,0,0,0,0,1,0,0,0,0,1,0,2,0,0,1],
                "material":{{"roughness":0.8}},
                "materialOverrides":{{"0":{{"metalness":0.9}}}},
                "nodeOverrides":{{"0":{{"position":[3,0,0],"scale":2}},"1":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,5,1]}}
            }}]}}"#
        );
        let scene = parse_scene(&json, &mut assets)?;
        assert_eq!(scene.objects.len(), 2);

        let Object::Mesh { material: m0, matrix: mat0, .. } = &scene.objects[0] else { panic!("mesh 0") };
        assert!((m0.metalness - 0.9).abs() < 1e-6);
        assert_eq!(*mat0, Mat4::from_translation(Vec3::new(5.0, 1.0, 0.0)) * Mat4::from_scale(Vec3::splat(2.0)));

        let Object::Mesh { material: m1, matrix: mat1, .. } = &scene.objects[1] else { panic!("mesh 1") };
        assert!((m1.roughness - 0.8).abs() < 1e-6, "fallback material applies when override doesn't match");
        assert_eq!(*mat1, Mat4::from_translation(Vec3::new(2.0, -1.0, 5.0)));

        let bad_override = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"model","src":"pair.glb","matrix":{IDENTITY_M},"nodeOverrides":{{"0":[0,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}}}}]}}"#
        );
        assert!(parse_scene(&bad_override, &mut assets).is_err(), "singular node override should fail");
        Ok(())
    }

    #[test]
    fn json_parses_chamfer_box_with_default_and_explicit_segments() -> Result<()> {
        let json = format!(
            r#"{{{SCENE_HEAD},"objects":[
                {{"kind":"mesh","geometry":"chamferBox","args":[1.0,0.8,0.6,0.08],"matrix":{IDENTITY_M}}},
                {{"kind":"mesh","geometry":"chamferBox","args":[1.0,0.8,0.6,0.08,3],"matrix":{IDENTITY_M}}},
                {{"kind":"mesh","geometry":"chamferBox","args":[1.0,0.8,0.6,0],"matrix":{IDENTITY_M}}}
            ]}}"#
        );
        let scene = parse_scene(&json, &mut StubAssets)?;
        assert_eq!(scene.objects.len(), 3);
        let Object::Mesh { mesh: m0, .. } = &scene.objects[0] else { panic!("mesh 0") };
        let Object::Mesh { mesh: m1, .. } = &scene.objects[1] else { panic!("mesh 1") };
        let Object::Mesh { mesh: m2, .. } = &scene.objects[2] else { panic!("mesh 2") };
        assert_eq!(m0.triangle_count(), 44);
        assert_eq!(m1.triangle_count(), 156);
        assert_eq!(m2.triangle_count(), 12);

        let too_large = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"mesh","geometry":"chamferBox","args":[1.0,0.4,0.6,0.25],"matrix":{IDENTITY_M}}}]}}"#
        );
        assert!(parse_scene(&too_large, &mut StubAssets).is_err());
        Ok(())
    }

    fn grouped_scene(lights: &[(&str, &str)], groups: &[&str], fields: &str) -> Result<Scene> {
        let lights: Vec<String> = lights
            .iter()
            .map(|(kind, audience)| {
                format!(
                    r#"{{"type":"{kind}","color":[1,1,1],"intensity":1,"position":[0,3,0],"target":[0,0,0]{audience}}}"#
                )
            })
            .collect();
        let objects: Vec<String> = groups
            .iter()
            .map(|group| format!(r#"{{"kind":"mesh","geometry":"box","args":[1,1,1],"matrix":{IDENTITY_M}{group}}}"#))
            .collect();
        let camera = r#""camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}"#;
        let json = format!(
            r#"{{{camera},"environment":"none","antialias":1,"lights":[{}],"objects":[{}]{fields}}}"#,
            lights.join(","),
            objects.join(",")
        );
        parse_scene(&json, &mut StubAssets)
    }

    fn masks(lights: &[(&str, &str)], groups: &[&str]) -> Result<Vec<u128>> {
        let scene = grouped_scene(lights, groups, "")?;
        let mask = |object: &Object| match object {
            Object::Mesh { material, .. } => material.light_mask(),
            _ => panic!("a mesh"),
        };
        Ok(scene.objects.iter().map(mask).collect())
    }

    const UNNAMED: &str = "";
    const CAST: &str = r#","lightGroup":"cast""#;
    const SET: &str = r#","lightGroup":["set","floor"]"#;
    const SKIPS_FIRST: u128 = !1;

    #[test]
    fn only_and_except_pick_the_objects_a_light_reaches() -> Result<()> {
        let groups = [UNNAMED, CAST, SET];
        for (audience, wanted) in [
            ("", [u128::MAX; 3]),
            (r#","only":null,"except":null"#, [u128::MAX; 3]),
            (r#","only":"cast""#, [SKIPS_FIRST, u128::MAX, SKIPS_FIRST]),
            (r#","except":"cast""#, [u128::MAX, SKIPS_FIRST, u128::MAX]),
            (r#","only":["cast","floor"]"#, [SKIPS_FIRST, u128::MAX, u128::MAX]),
            (r#","except":["cast","floor"]"#, [u128::MAX, SKIPS_FIRST, SKIPS_FIRST]),
            (r#","only":"nobody""#, [SKIPS_FIRST; 3]),
        ] {
            assert_eq!(masks(&[("point", audience)], &groups)?, wanted, "{audience}");
        }
        Ok(())
    }

    #[test]
    fn a_light_group_that_is_not_a_name_fails_naming_its_prop() {
        for (audience, wanted) in [
            (r#","only":"a","except":"b""#, "Light: give only or except, not both"),
            (r#","only":"""#, "Light: only must be a name or a list of names"),
            (r#","except":["a",""]"#, "Light: except must be a name or a list of names"),
            (r#","only":3"#, "Light: only must be a name or a list of names"),
        ] {
            let error = masks(&[("point", audience)], &[CAST]).expect_err(audience);
            assert_eq!(error.message(), wanted, "{audience}");
        }
        let error = masks(&[("point", "")], &[r#","lightGroup":"""#]).expect_err("an empty group name");
        assert_eq!(error.message(), "Mesh: lightGroup must be a name or a list of names");
    }

    #[test]
    fn a_mask_names_the_slot_of_a_light_among_all_but_plain_ambient_ones() -> Result<()> {
        let only = r#","only":"cast""#;
        let lights = [("ambient", ""), ("hemisphere", ""), ("directional", ""), ("point", only)];
        assert_eq!(masks(&lights, &[UNNAMED, CAST])?, [!(1 << 2), u128::MAX]);
        Ok(())
    }

    #[test]
    fn an_ambient_light_with_an_audience_takes_a_slot_as_an_even_hemisphere() -> Result<()> {
        let lights = [("ambient", r#","except":"cast""#), ("point", "")];
        let scene = grouped_scene(&lights, &[CAST], "")?;
        assert_eq!(scene.lights[0].kind, LightKind::Hemisphere { ground_color: Vec3::ONE });
        assert_eq!(masks(&lights, &[CAST, UNNAMED])?, [SKIPS_FIRST, u128::MAX]);
        Ok(())
    }

    #[test]
    fn caustics_refuse_a_light_with_an_audience() -> Result<()> {
        let quality = r#","quality":{"mode":"path","caustics":true}"#;
        let error = grouped_scene(&[("point", r#","only":"cast""#)], &[CAST], quality).expect_err("a masked light");
        assert_eq!(error.message(), "Scene3D: caustics does not support a Light with only or except");
        grouped_scene(&[("point", "")], &[CAST], quality)?;
        Ok(())
    }

    #[test]
    fn post_outline_defaults_thickness_and_rejects_non_objects() -> Result<()> {
        let default_outline = parse_scene(&format!(r#"{{{SCENE_HEAD},"post":{{"outline":{{}}}}}}"#), &mut StubAssets)?;
        assert_eq!(default_outline.post.expect("post").outline_thickness, 1.0);

        let disabled =
            parse_scene(&format!(r#"{{{SCENE_HEAD},"post":{{"outline":{{"thickness":0}}}}}}"#), &mut StubAssets)?;
        assert_eq!(disabled.post.expect("post").outline_thickness, 0.0);

        for key in ["outline", "halftone", "glitch", "tiltShift", "anamorphicFlare", "ssr"] {
            let err = parse_scene(&format!(r#"{{{SCENE_HEAD},"post":{{"{key}":0.8}}}}"#), &mut StubAssets)
                .expect_err(key)
                .to_string();
            assert!(err.contains(&format!("post {key} must be an object")), "{key}: {err}");
        }
        Ok(())
    }

    #[test]
    fn line_colors_render_gradient_cut_and_reject_mismatches() -> Result<()> {
        let line_json = format!(
            r#"{{{SCENE_HEAD},"toneMapping":"linear","objects":[{{"kind":"line","points":[-2,0,0,2,0,0],"width":0.4,"color":[1,1,1,1],"colors":[[1,0,0,1],[0,0,1,1]],"matrix":{IDENTITY_M}}}]}}"#
        );
        let line_scene = parse_scene(&line_json, &mut StubAssets)?;
        let img_1 = render::render(&line_scene, 64, 32, 1)?;
        let img_4 = render::render(&line_scene, 64, 32, 4)?;
        assert_eq!(img_1.rgba, img_4.rgba);
        fn px(img: &render::Image, x: usize, y: usize) -> &[u8] {
            let off = (y * img.width as usize + x) * 4;
            &img.rgba[off..off + 4]
        }
        let left = px(&img_1, 18, 16);
        let right = px(&img_1, 45, 16);
        assert!(left[3] == 255 && left[0] > 200 && left[1] == 0 && left[2] < 100, "left: {left:?}");
        assert!(right[3] == 255 && right[2] > 200 && right[1] == 0 && right[0] < 100, "right: {right:?}");

        let loop_json = format!(
            r#"{{{SCENE_HEAD},"toneMapping":"linear","objects":[{{"kind":"line","component":"LineLoop3D","closed":true,"points":[-1.5,-1,0,1.5,-1,0,0,1.2,0],"width":0.4,"color":[1,1,1,1],"colors":[[1,0,0,1],[0,1,0,1],[0,0,1,1]],"matrix":{IDENTITY_M}}}]}}"#
        );
        let loop_scene = parse_scene(&loop_json, &mut StubAssets)?;
        let loop_img = render::render(&loop_scene, 64, 32, 1)?;
        let pixels = loop_img.rgba.as_chunks::<4>().0;
        assert!(pixels.iter().any(|p| p[3] == 255 && p[0] > 200 && p[1] < 80 && p[2] < 80), "red corner");
        assert!(pixels.iter().any(|p| p[3] == 255 && p[1] > 200 && p[0] < 80 && p[2] < 80), "green corner");
        assert!(pixels.iter().any(|p| p[3] == 255 && p[2] > 200 && p[0] < 80 && p[1] < 80), "blue corner");
        let closing = px(&loop_img, 26, 15);
        assert!(
            closing[3] == 255 && closing[0] > 140 && closing[2] > 140 && closing[1] < 40,
            "closing edge: {closing:?}"
        );

        let seg_json = format!(
            r#"{{{SCENE_HEAD},"toneMapping":"linear","objects":[{{"kind":"lineSegments","segments":[[[-2,0,0],[2,0,0]]],"width":0.4,"color":[1,1,1,1],"colors":[[1,0,0,1],[0,0,1,1]],"matrix":{IDENTITY_M}}}]}}"#
        );
        let seg_scene = parse_scene(&seg_json, &mut StubAssets)?;
        let seg_img = render::render(&seg_scene, 64, 32, 1)?;
        let seg_left = px(&seg_img, 18, 16);
        let seg_right = px(&seg_img, 45, 16);
        assert!(
            seg_left[3] == 255 && seg_left[0] > 200 && seg_left[1] == 0 && seg_left[2] < 100,
            "seg left: {seg_left:?}"
        );
        assert!(
            seg_right[3] == 255 && seg_right[2] > 200 && seg_right[1] == 0 && seg_right[0] < 100,
            "seg right: {seg_right:?}"
        );

        let cut_objects = objects_of(&format!(
            r#"{{"kind":"line","points":[-2,0,0,2,0,0],"width":0.2,"color":[1,1,1,1],"draw":[0,0.5],"colors":[[1,0,0,1],[0,0,1,1]],"matrix":{IDENTITY_M}}}"#
        ))?;
        let [Object::Line { points, colors, .. }] = cut_objects.as_slice() else { panic!("expected Line") };
        assert_eq!(points, &[Vec3::new(-2.0, 0.0, 0.0), Vec3::ZERO]);
        assert_eq!(colors, &[Vec4::new(1.0, 0.0, 0.0, 1.0), Vec4::new(0.5, 0.0, 0.5, 1.0)]);

        for (bad, want) in [
            (
                format!(
                    r#"{{"kind":"line","points":[0,0,0,1,0,0],"width":0.1,"color":[1,1,1,1],"draw":[0,0.5],"colors":[[1,0,0,1],[0,1,0,1],[0,0,1,1]],"matrix":{IDENTITY_M}}}"#
                ),
                "Line3D: colors length (3) must match points length (2)",
            ),
            (
                format!(
                    r#"{{"kind":"lineSegments","segments":[[[0,0,0],[1,0,0]]],"width":0.1,"color":[1,1,1,1],"colors":[[1,0,0,1]],"matrix":{IDENTITY_M}}}"#
                ),
                "LineSegments3D: colors length (1) must match points length (2)",
            ),
        ] {
            let err = objects_of(&bad).expect_err(want).to_string();
            assert!(err.contains(want), "{err}");
        }
        Ok(())
    }

    #[test]
    fn shadow_cascades_rejects_values_other_than_one() -> Result<()> {
        const MSG: &str = "shadowCascades is not drawn yet; use shadowBounds and shadowMapSize";
        for bad in ["0", "2", "4", "5", r#""four""#] {
            let json = format!(
                r#"{{"camera":{{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","lights":[{{"type":"directional","color":[1,1,1],"intensity":1,"position":[0,5,0],"target":[0,0,0],"shadowCascades":{bad}}}],"antialias":1,"objects":[]}}"#
            );
            let err = parse_scene(&json, &mut StubAssets).expect_err(bad).to_string();
            assert!(err.contains(MSG), "{bad}: {err}");
        }
        for extra in ["", r#","shadowCascades":1"#] {
            let json = format!(
                r#"{{"camera":{{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","lights":[{{"type":"directional","color":[1,1,1],"intensity":1,"position":[0,5,0],"target":[0,0,0]{extra}}}],"antialias":1,"objects":[]}}"#
            );
            let scene = parse_scene(&json, &mut StubAssets)?;
            assert_eq!(scene.lights[0].shadow_cascades, 1);
        }
        Ok(())
    }

    #[test]
    fn custom_mesh_stored_cache_hit_skips_reading_stored_lists_and_matches_inline() -> Result<()> {
        struct CountingStoredAssets {
            lists: rustc_hash::FxHashMap<String, ([u8; 32], Arc<[f64]>)>,
            meshes: crate::cache::MeshCache,
            stored_reads: usize,
            mesh_builds: usize,
        }

        impl CountingStoredAssets {
            fn insert(&mut self, id: &str, values: Vec<f64>) {
                let mut hasher = blake3::Hasher::new();
                for v in &values {
                    hasher.update(&v.to_le_bytes());
                }
                let digest = *hasher.finalize().as_bytes();
                self.lists.insert(id.to_owned(), (digest, values.into()));
            }
        }

        impl Assets for CountingStoredAssets {
            fn model(&mut self, _: &str) -> Result<Arc<Vec<ModelPart>>> {
                Err(Error::new("no models"))
            }
            fn texture(&mut self, _: &str) -> Result<Arc<Texture>> {
                Err(Error::new("no textures"))
            }
            fn stored(&mut self, id: &str) -> Result<Arc<[f64]>> {
                self.stored_reads += 1;
                self.lists
                    .get(id)
                    .map(|(_, values)| values.clone())
                    .ok_or_else(|| Error::new(format!("the list {id} was not stored")))
            }
            fn stored_digest(&mut self, id: &str) -> Option<[u8; 32]> {
                self.lists.get(id).map(|&(digest, _)| digest)
            }
            fn cached_mesh(&mut self, key: &MeshKey) -> Option<Arc<Mesh>> {
                self.meshes.get(key)
            }
            fn mesh(&mut self, key: MeshKey, build: &mut dyn FnMut() -> Result<Mesh>) -> Result<Arc<Mesh>> {
                if let Some(mesh) = self.meshes.get(&key) {
                    return Ok(mesh);
                }
                self.mesh_builds += 1;
                let mesh = Arc::new(build()?);
                self.meshes.insert(key, mesh.clone());
                Ok(mesh)
            }
        }

        let mut assets = CountingStoredAssets {
            lists: rustc_hash::FxHashMap::default(),
            meshes: crate::cache::MeshCache::new(16),
            stored_reads: 0,
            mesh_builds: 0,
        };
        assets.insert("pos", vec![-1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        assets.insert("idx", vec![0.0, 1.0, 2.0]);
        assets.insert("uv", vec![0.0, 0.0, 1.0, 0.0, 0.5, 1.0]);
        assets.insert("idx_alt", vec![0.0, 2.0, 1.0]);

        let stored_json = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"custom","component":"CustomMesh3D","positions":{{"stored":"pos"}},"indices":{{"stored":"idx"}},"normals":null,"uvs":{{"stored":"uv"}},"colors":null,"matrix":{IDENTITY_M}}}]}}"#
        );
        let inline_json = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"custom","component":"CustomMesh3D","positions":[[-1,0,0],[1,0,0],[0,1,0]],"indices":[0,1,2],"normals":null,"uvs":[[0,0],[1,0],[0.5,1]],"colors":null,"matrix":{IDENTITY_M}}}]}}"#
        );
        let first = parse_scene(&stored_json, &mut assets)?;
        let reads_after_first = assets.stored_reads;
        assert_eq!(assets.mesh_builds, 1);
        let second = parse_scene(&stored_json, &mut assets)?;
        assert_eq!(assets.stored_reads, reads_after_first, "cached stored custom mesh must not re-read lists");
        assert_eq!(assets.mesh_builds, 1);

        let inline = parse_scene(&inline_json, &mut StubAssets)?;
        let (Object::Mesh { mesh: m1, .. }, Object::Mesh { mesh: m2, .. }, Object::Mesh { mesh: mi, .. }) =
            (&first.objects[0], &second.objects[0], &inline.objects[0])
        else {
            panic!("expected custom meshes");
        };
        assert!(Arc::ptr_eq(m1, m2));
        assert_eq!(m1.positions, mi.positions);
        assert_eq!(m1.normals, mi.normals);
        assert_eq!(m1.uvs, mi.uvs);
        assert_eq!(m1.indices, mi.indices);

        let changed_json = stored_json.replace(r#""stored":"idx""#, r#""stored":"idx_alt""#);
        let changed = parse_scene(&changed_json, &mut assets)?;
        assert_eq!(assets.mesh_builds, 2);
        let Object::Mesh { mesh: m3, .. } = &changed.objects[0] else { panic!("expected custom mesh") };
        assert!(!Arc::ptr_eq(m1, m3));
        assert_eq!(m3.indices, vec![0, 2, 1]);
        Ok(())
    }

    #[test]
    fn outline_with_precomputed_key_matches_inline_extrude_key() -> Result<()> {
        let contour = vec![vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)]];
        let digest = crate::cache::contours_key(&contour);

        struct OutlineAssets {
            contours: Arc<[Vec<Vec2>]>,
            digest: [u8; 32],
            seen_keys: Vec<MeshKey>,
            meshes: crate::cache::MeshCache,
        }

        impl Assets for OutlineAssets {
            fn model(&mut self, _: &str) -> Result<Arc<Vec<ModelPart>>> {
                Err(Error::new("no models"))
            }
            fn texture(&mut self, _: &str) -> Result<Arc<Texture>> {
                Err(Error::new("no textures"))
            }
            fn outline(&mut self, id: &str) -> Result<Arc<[Vec<Vec2>]>> {
                if id == "tri" { Ok(self.contours.clone()) } else { Err(Error::new("missing outline")) }
            }
            fn outline_with_key(&mut self, id: &str) -> Result<KeyedOutline> {
                self.outline(id).map(|c| (c, Some(self.digest)))
            }
            fn mesh(&mut self, key: MeshKey, build: &mut dyn FnMut() -> Result<Mesh>) -> Result<Arc<Mesh>> {
                self.seen_keys.push(key.clone());
                self.meshes.get_or_build(key, build)
            }
        }

        let mut assets = OutlineAssets {
            contours: contour.into(),
            digest,
            seen_keys: Vec::new(),
            meshes: crate::cache::MeshCache::new(8),
        };
        let by_outline = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"extrude","component":"Extrude3D","depth":0.4,"outline":"tri","matrix":{IDENTITY_M}}}]}}"#
        );
        let inline = format!(
            r#"{{{SCENE_HEAD},"objects":[{{"kind":"extrude","component":"Extrude3D","depth":0.4,"contours":[[0,0,1,0,0,1]],"matrix":{IDENTITY_M}}}]}}"#
        );
        let a = parse_scene(&by_outline, &mut assets)?;
        let b = parse_scene(&inline, &mut assets)?;
        assert_eq!(assets.seen_keys.len(), 2);
        assert_eq!(assets.seen_keys[0], assets.seen_keys[1], "precomputed outline key must equal inline contours key");
        let (Object::Mesh { mesh: ma, .. }, Object::Mesh { mesh: mb, .. }) = (&a.objects[0], &b.objects[0]) else {
            panic!("expected extrude meshes");
        };
        assert!(Arc::ptr_eq(ma, mb));
        Ok(())
    }
}
