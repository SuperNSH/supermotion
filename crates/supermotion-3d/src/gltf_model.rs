use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine as _;
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use gltf::{Semantic, accessor::DataType, accessor::Dimensions};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::gltf_buffers::{self, is_fallback_buffer, list};
use crate::gltf_material::{ReadMaterial, SURFACE_TEXTURES, TextureCache, UvSets, read_material};
use crate::json::{ModelPart, PartNames};
use crate::model::{
    AnimationClip, AssetCamera, AssetLight, AssetNode, AssetPart, Channel, Keys, Look, ModelAsset, MorphTargets,
    Motion, PointerChannel, PointerKeys, PointerTarget, Pose, Property, Skeleton, SkinWeights, TextureSlot, Trs,
    flat_shaded, hierarchy_order,
};
use crate::scene::{Camera, Light, LightKind, Mesh};

pub(crate) const SUPPORTED_EXTENSIONS: [&str; 23] = [
    "EXT_mesh_gpu_instancing",
    "EXT_meshopt_compression",
    "EXT_texture_webp",
    "KHR_animation_pointer",
    "KHR_draco_mesh_compression",
    "KHR_lights_punctual",
    "KHR_materials_anisotropy",
    "KHR_materials_clearcoat",
    "KHR_materials_dispersion",
    "KHR_materials_emissive_strength",
    "KHR_materials_ior",
    "KHR_materials_iridescence",
    "KHR_materials_pbrSpecularGlossiness",
    "KHR_materials_sheen",
    "KHR_materials_specular",
    "KHR_materials_transmission",
    "KHR_materials_unlit",
    "KHR_materials_variants",
    "KHR_materials_volume",
    "KHR_mesh_quantization",
    "KHR_meshopt_compression",
    "KHR_texture_basisu",
    "KHR_texture_transform",
];

const TEXTURE_SOURCES: [&str; 2] = ["KHR_texture_basisu", "EXT_texture_webp"];

pub type ReadFile<'a> = dyn FnMut(&str) -> Result<Vec<u8>> + 'a;

pub fn load(bytes: &[u8]) -> Result<Vec<ModelPart>> {
    load_asset(bytes)?.evaluate(None, 0.0, false)
}

pub fn load_from_path(path: &Path) -> Result<Vec<ModelPart>> {
    let bytes =
        std::fs::read(path).map_err(|error| Error::new(format!("reading model {}: {error}", path.display())))?;
    let folder = path.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new("."));
    load_asset_with(&bytes, &mut |name| read_beside(folder, folder, name))?.evaluate(None, 0.0, false)
}

pub fn load_asset(bytes: &[u8]) -> Result<ModelAsset> {
    load_asset_with(bytes, &mut |name| {
        Err(Error::new(format!("a model references the external file \"{name}\" without a base directory")))
    })
}

pub fn load_asset_with(bytes: &[u8], read: &mut ReadFile<'_>) -> Result<ModelAsset> {
    let (mut root, blob, fallbacks) = parse_root(bytes)?;
    let mut buffers = read_buffers(&root, blob, read)?;
    gltf_buffers::unpack(&mut root, &mut buffers)?;
    let raw_animations = take_pointer_animations(&mut root);
    let document = typed_document(root)?;
    let mut cache = TextureCache {
        document: &document,
        buffers: &buffers,
        read,
        fallbacks,
        decoded: HashMap::new(),
        sampled: HashMap::new(),
        warnings: Vec::new(),
    };
    let variants = variant_names(&document);
    let nodes: Vec<gltf::Node> = document.nodes().collect();
    let mut parent: Vec<Option<usize>> = vec![None; nodes.len()];
    for node in &nodes {
        for child in node.children() {
            // why: glTF lets a node be listed under several parents; the last one owns it, as in three.js
            parent[child.index()] = Some(node.index());
        }
    }
    let order = hierarchy_order(&parent)?;
    let nodes: Vec<AssetNode> = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            Ok(AssetNode {
                name: node.name().map(Arc::from),
                mesh: node.mesh().and_then(|mesh| mesh.name().map(Arc::from)),
                parent: parent[index],
                rest: Pose { trs: rest_trs(node), weights: node_weights(node)? },
                matrix: Mat4::from_cols_array_2d(&node.transform().matrix()),
                decomposed: matches!(node.transform(), gltf::scene::Transform::Decomposed { .. }),
            })
        })
        .collect::<Result<_>>()?;
    let morph_targets: Vec<usize> = nodes.iter().map(|node| node.rest.weights.len()).collect();
    let mut parts = Vec::new();
    let mut lights = Vec::new();
    let mut cameras = Vec::new();
    for node in drawn_nodes(&document, &parent) {
        collect_parts(&node, &nodes, &buffers, &mut cache, &mut parts)?;
        collect_views(&node, &document, &mut lights, &mut cameras)?;
    }
    if parts.is_empty() {
        return Err(Error::new("a model has no triangle meshes"));
    }
    let skins: Vec<Skeleton> = document.skins().map(|skin| skeleton(skin, &buffers)).collect::<Result<_>>()?;
    for part in &parts {
        if let Some(skin) = &part.skin {
            let count = skins[skin.skeleton].joints.len();
            if let Some(joint) = skin.joints.iter().flatten().find(|&&joint| joint as usize >= count) {
                return Err(Error::new(format!("a model skin has {count} joints, but a vertex names joint {joint}")));
            }
        }
    }
    let mut warnings = cache.warnings;
    let clips = document
        .animations()
        .map(|animation| {
            let raw = raw_animations.get(animation.index());
            AnimationClip {
                name: animation.name().map(str::to_owned),
                motion: parse_motion(animation, raw, &document, &buffers, &morph_targets, &mut warnings),
            }
        })
        .collect();
    Ok(ModelAsset { nodes, order, parts, skins, clips, variants, lights, cameras, warnings, cuts: Mutex::default() })
}

pub fn external_files(bytes: &[u8]) -> Result<Vec<String>> {
    let (root, _, _) = parse_root(bytes)?;
    let buffers = list(&root, "buffers").iter().filter(|buffer| !is_fallback_buffer(buffer));
    let uris = buffers.chain(list(&root, "images")).filter_map(|holder| holder.get("uri")?.as_str());
    let mut files: Vec<String> =
        uris.filter(|uri| !uri.starts_with("data:")).map(relative_name).collect::<Result<_>>()?;
    files.sort();
    files.dedup();
    Ok(files)
}

fn take_pointer_animations(root: &mut Value) -> Vec<Value> {
    let Some(animations) = root.get_mut("animations").and_then(Value::as_array_mut) else {
        return Vec::new();
    };
    let raw = animations.clone();
    for animation in animations {
        if let Some(channels) = animation.get_mut("channels").and_then(Value::as_array_mut) {
            channels.retain(|channel| {
                channel.get("target").and_then(|target| target.get("path")).and_then(Value::as_str) != Some("pointer")
            });
        }
    }
    raw
}

pub fn resolve_beside(folder: &Path, root: &Path, name: &str) -> Result<PathBuf> {
    let outside = || Error::new(format!("a model names the file \"{name}\", which is outside its folder and the app"));
    let relative = Path::new(name);
    // why: checked before touching the disk, so a Windows drive or \\server path is never opened
    if relative.components().any(|part| matches!(part, Component::Prefix(_) | Component::RootDir)) {
        return Err(outside());
    }
    let path = folder.join(relative);
    let path = std::fs::canonicalize(&path)
        .map_err(|error| Error::new(format!("reading model file {}: {error}", path.display())))?;
    let inside = |allowed: &Path| std::fs::canonicalize(allowed).is_ok_and(|allowed| path.starts_with(allowed));
    if inside(folder) || inside(root) { Ok(path) } else { Err(outside()) }
}

fn read_beside(folder: &Path, root: &Path, name: &str) -> Result<Vec<u8>> {
    let path = resolve_beside(folder, root, name)?;
    std::fs::read(&path).map_err(|error| Error::new(format!("reading model file {}: {error}", path.display())))
}

fn unreadable(error: impl std::fmt::Display) -> Error {
    Error::new(format!("a model is not a readable glTF file: {error}"))
}

fn typed_document(root: Value) -> Result<gltf::Document> {
    let root = serde_json::from_value(root).map_err(unreadable)?;
    gltf::Document::from_json(root).map_err(unreadable)
}

type ParsedRoot<'a> = (Value, Option<Cow<'a, [u8]>>, HashMap<usize, Vec<usize>>);

fn parse_root(bytes: &[u8]) -> Result<ParsedRoot<'_>> {
    let (json, blob) = if bytes.starts_with(b"glTF") {
        // why: the gltf crate subtracts the 12 bytes of the header from the length in it without a check
        let length = bytes.as_chunks::<4>().0.get(2).map_or(0, |length| u32::from_le_bytes(*length));
        if length < 12 {
            return Err(unreadable("its header is cut short"));
        }
        let glb = gltf::Glb::from_slice(bytes).map_err(unreadable)?;
        (glb.json, glb.bin)
    } else {
        (Cow::Borrowed(bytes), None)
    };
    let mut root: Value = serde_json::from_slice(&json).map_err(unreadable)?;
    // why: the gltf crate refuses required extensions that it has no typed support for, so they are checked here
    if let Some(Value::Array(required)) = root.as_object_mut().and_then(|root| root.remove("extensionsRequired")) {
        let unsupported: Vec<&str> =
            required.iter().filter_map(Value::as_str).filter(|name| !SUPPORTED_EXTENSIONS.contains(name)).collect();
        if !unsupported.is_empty() {
            return Err(Error::new(format!(
                "a model requires glTF extensions that are not supported: {}",
                unsupported.join(", ")
            )));
        }
    }
    let mut fallbacks: HashMap<usize, Vec<usize>> = HashMap::new();
    for (tex_index, texture) in root.get_mut("textures").and_then(Value::as_array_mut).into_iter().flatten().enumerate()
    {
        let mut sources: Vec<Value> = TEXTURE_SOURCES
            .iter()
            .filter_map(|name| texture.get("extensions")?.get(name)?.get("source").cloned())
            .collect();
        if let Some(base) = texture.get("source").cloned() {
            sources.push(base);
        }
        if let Some(primary) = sources.first().cloned() {
            let rest: Vec<usize> = sources[1..]
                .iter()
                .filter_map(|v| v.as_u64().and_then(|i| usize::try_from(i).ok()))
                .filter(|&i| Some(i as u64) != primary.as_u64())
                .collect();
            if !rest.is_empty() {
                fallbacks.insert(tex_index, rest);
            }
            texture["source"] = primary;
        }
    }
    for (index, image) in root.get_mut("images").and_then(Value::as_array_mut).into_iter().flatten().enumerate() {
        let has = |key: &str| image.get(key).is_some_and(|value| !value.is_null());
        // why: the gltf crate panics on an image without a source, and on an embedded one without its mimeType
        if !has("bufferView") && !has("uri") {
            return Err(Error::new(format!("a model image {index} has neither a uri nor a bufferView")));
        }
        if has("bufferView") && !has("mimeType") {
            image["mimeType"] = Value::from("image/png");
        }
    }
    check_links(&root)?;
    Ok((root, blob, fallbacks))
}

// why: the gltf crate checks every other link of a file, and panics on these ones
fn check_links(root: &Value) -> Result<()> {
    let within = |index: &Value, key: &str| {
        index.as_u64().is_some_and(|index| usize::try_from(index).is_ok_and(|index| index < list(root, key).len()))
    };
    for primitive in list(root, "meshes").iter().flat_map(|mesh| list(mesh, "primitives")) {
        for (name, accessor) in primitive.get("attributes").and_then(Value::as_object).into_iter().flatten() {
            if !within(accessor, "accessors") {
                return Err(Error::new(format!(
                    "a model primitive has the {name} accessor {accessor}, which is missing"
                )));
            }
        }
    }
    for (node_index, node) in list(root, "nodes").iter().enumerate() {
        if let Some(attrs) = node
            .get("extensions")
            .and_then(|ext| ext.get("EXT_mesh_gpu_instancing"))
            .and_then(|inst| inst.get("attributes"))
            .and_then(Value::as_object)
        {
            for (name, accessor) in attrs {
                if !within(accessor, "accessors") {
                    return Err(Error::new(format!(
                        "a model node {node_index} EXT_mesh_gpu_instancing has {name} accessor {accessor}, which is missing"
                    )));
                }
            }
        }
    }
    for channel in list(root, "animations").iter().flat_map(|animation| list(animation, "channels")) {
        let target = channel.get("target").unwrap_or(&Value::Null);
        let (node, path) = (target.get("node").unwrap_or(&Value::Null), target.get("path").and_then(Value::as_str));
        if path == Some("pointer") {
            let pointer = target
                .get("extensions")
                .and_then(|ext| ext.get("KHR_animation_pointer"))
                .and_then(|ext| ext.get("pointer"))
                .and_then(Value::as_str);
            if !pointer.is_some_and(|p| p.starts_with('/')) {
                return Err(Error::new("a model animation pointer channel is missing KHR_animation_pointer.pointer"));
            }
            continue;
        }
        if !within(node, "nodes") {
            return Err(Error::new(format!("a model animation moves the node {node}, which is missing")));
        }
        if !matches!(path, Some("translation" | "rotation" | "scale" | "weights")) {
            return Err(Error::new(format!("a model animation has the unknown path {path:?}")));
        }
    }
    Ok(())
}

fn read_buffers<'a>(
    root: &Value,
    mut blob: Option<Cow<'a, [u8]>>,
    read: &mut ReadFile<'_>,
) -> Result<Vec<Cow<'a, [u8]>>> {
    list(root, "buffers")
        .iter()
        .map(|buffer| {
            if is_fallback_buffer(buffer) {
                return Ok(Cow::Borrowed(&[][..]));
            }
            let bytes = match buffer.get("uri").and_then(Value::as_str) {
                Some(uri) => read_uri(uri, read).map(Cow::Owned),
                None => blob.take().ok_or_else(|| Error::new("the file has no binary chunk")),
            }
            .map_err(|error| Error::new(format!("a model buffer could not be read: {}", error.message())))?;
            let needed = buffer.get("byteLength").and_then(Value::as_u64).unwrap_or(0);
            if (bytes.len() as u64) < needed {
                return Err(Error::new(format!(
                    "a model buffer could not be read: it has {} bytes where {needed} are needed",
                    bytes.len()
                )));
            }
            Ok(bytes)
        })
        .collect()
}

fn drawn_nodes<'a>(document: &'a gltf::Document, parent: &[Option<usize>]) -> Vec<gltf::Node<'a>> {
    let mut waiting: Vec<gltf::Node> = match document.default_scene().or_else(|| document.scenes().next()) {
        Some(scene) => scene.nodes().collect(),
        None => document.nodes().filter(|node| parent[node.index()].is_none()).collect(),
    };
    waiting.reverse();
    let mut is_seen = vec![false; parent.len()];
    let mut drawn = Vec::new();
    while let Some(node) = waiting.pop() {
        if !std::mem::replace(&mut is_seen[node.index()], true) {
            let from = waiting.len();
            waiting.extend(node.children());
            waiting[from..].reverse();
            drawn.push(node);
        }
    }
    drawn
}

const MAX_MORPH_TARGETS: usize = 64;

const MAX_MORPH_BYTES: usize = 64 << 20;

fn rest_trs(node: &gltf::Node) -> Trs {
    let (translation, rotation, scale) = node.transform().decomposed();
    Trs {
        translation: Vec3::from_array(translation),
        rotation: Quat::from_array(rotation),
        scale: Vec3::from_array(scale),
    }
}

fn skeleton(skin: gltf::Skin, buffers: &[Cow<'_, [u8]>]) -> Result<Skeleton> {
    let joints: Vec<usize> = skin.joints().map(|joint| joint.index()).collect();
    let get_buffer_data = |buffer: gltf::Buffer| buffers.get(buffer.index()).map(Cow::as_ref);
    if let Some(accessor) = skin.inverse_bind_matrices()
        && (accessor.data_type() != DataType::F32 || accessor.dimensions() != Dimensions::Mat4)
    {
        return Err(Error::new("a model skin has inverse bind matrices that are not MAT4 float"));
    }
    if let Some(accessor) = skin.inverse_bind_matrices()
        && (accessor.count() != joints.len() || joints.is_empty())
    {
        return Err(Error::new(format!(
            "a model skin has {} joints and {} inverse bind matrices",
            joints.len(),
            accessor.count()
        )));
    }
    let inverse_bind: Vec<Mat4> = match skin.reader(get_buffer_data).read_inverse_bind_matrices() {
        Some(matrices) => matrices.map(|matrix| Mat4::from_cols_array_2d(&matrix)).collect(),
        None => vec![Mat4::IDENTITY; joints.len()],
    };
    Ok(Skeleton { joints, inverse_bind })
}

fn read_keyframe_times(accessor: &gltf::Accessor, buffers: &[Cow<'_, [u8]>], label: &str) -> Result<Vec<f32>> {
    let times = vectors::<1>(accessor, buffers)
        .ok_or_else(|| Error::new(format!("a model animation {label} has an unreadable or empty input sampler")))?;
    let times: Vec<f32> = times.into_iter().map(|[time]| time).collect();
    if !times.iter().all(|t| t.is_finite() && *t >= 0.0) {
        return Err(Error::new(format!("a model animation {label} has non-finite or negative keyframe times")));
    }
    if times.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(Error::new(format!("a model animation {label} has keyframe times out of order")));
    }
    Ok(times)
}

fn parse_motion(
    animation: gltf::Animation,
    raw_animation: Option<&Value>,
    document: &gltf::Document,
    buffers: &[Cow<'_, [u8]>],
    morph_targets: &[usize],
    warnings: &mut Vec<String>,
) -> Result<Motion> {
    let label = || animation.name().map_or_else(|| format!("#{}", animation.index()), str::to_owned);
    let mut channels = Vec::new();
    let mut pointers = Vec::new();
    let mut duration: f32 = 0.0;
    for channel in animation.channels() {
        let (node, property) = (channel.target().node().index(), channel.target().property());
        let sampler = channel.sampler();
        let times = read_keyframe_times(&sampler.input(), buffers, &label())?;
        duration = duration.max(times[times.len() - 1]);
        let keys = match property {
            gltf::animation::Property::MorphTargetWeights => {
                weight_keys(sampler, &times, morph_targets[node], buffers, &label())?
            }
            gltf::animation::Property::Translation => {
                trs_keys(Property::Translation, sampler, times.len(), buffers, &label())?
            }
            gltf::animation::Property::Rotation => {
                trs_keys(Property::Rotation, sampler, times.len(), buffers, &label())?
            }
            gltf::animation::Property::Scale => trs_keys(Property::Scale, sampler, times.len(), buffers, &label())?,
        };
        channels.push(Channel { node, times, keys });
    }
    if let Some(raw_channels) = raw_animation.and_then(|anim| anim.get("channels")?.as_array()) {
        let raw_samplers = raw_animation.and_then(|anim| anim.get("samplers")?.as_array());
        let lights_count = document
            .extension_value("KHR_lights_punctual")
            .and_then(|ext| ext.get("lights")?.as_array())
            .map_or(0, Vec::len);
        let bounds = PointerBounds {
            materials: document.materials().len(),
            lights: lights_count,
            cameras: document.cameras().len(),
        };
        for raw_channel in raw_channels {
            let target = raw_channel.get("target").unwrap_or(&Value::Null);
            if target.get("path").and_then(Value::as_str) != Some("pointer") {
                continue;
            }
            let pointer = target
                .get("extensions")
                .and_then(|ext| ext.get("KHR_animation_pointer"))
                .and_then(|ext| ext.get("pointer"))
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    Error::new(format!(
                        "a model animation {} has a pointer channel without KHR_animation_pointer.pointer",
                        label()
                    ))
                })?;
            let sampler_idx =
                raw_channel.get("sampler").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or_else(
                    || Error::new(format!("a model animation {} pointer channel has no sampler", label())),
                )?;
            let raw_sampler = raw_samplers.and_then(|s| s.get(sampler_idx)).ok_or_else(|| {
                Error::new(format!("a model animation {} names missing sampler {sampler_idx}", label()))
            })?;
            let input_idx = raw_sampler
                .get("input")
                .and_then(Value::as_u64)
                .and_then(|i| usize::try_from(i).ok())
                .ok_or_else(|| Error::new(format!("a model animation {} sampler has no input", label())))?;
            let output_idx = raw_sampler
                .get("output")
                .and_then(Value::as_u64)
                .and_then(|i| usize::try_from(i).ok())
                .ok_or_else(|| Error::new(format!("a model animation {} sampler has no output", label())))?;
            let input = document.accessors().nth(input_idx).ok_or_else(|| {
                Error::new(format!("a model animation {} names missing input accessor {input_idx}", label()))
            })?;
            let output = document.accessors().nth(output_idx).ok_or_else(|| {
                Error::new(format!("a model animation {} names missing output accessor {output_idx}", label()))
            })?;
            let times = read_keyframe_times(&input, buffers, &label())?;
            let last_time = times[times.len() - 1];
            let interpolation = raw_sampler.get("interpolation").and_then(Value::as_str).unwrap_or("LINEAR");
            if parse_pointer_channel(
                pointer,
                interpolation,
                times,
                &output,
                buffers,
                morph_targets,
                bounds,
                &label(),
                &mut channels,
                &mut pointers,
                warnings,
            )? {
                duration = duration.max(last_time);
            }
        }
    }
    Ok(Motion { duration, channels, pointers })
}

#[derive(Clone, Copy)]
struct PointerBounds {
    materials: usize,
    lights: usize,
    cameras: usize,
}

fn parse_pointer_channel(
    pointer: &str,
    interpolation: &str,
    times: Vec<f32>,
    output: &gltf::Accessor,
    buffers: &[Cow<'_, [u8]>],
    morph_targets: &[usize],
    bounds: PointerBounds,
    label: &str,
    channels: &mut Vec<Channel>,
    pointers: &mut Vec<PointerChannel>,
    warnings: &mut Vec<String>,
) -> Result<bool> {
    let spline = interpolation == "CUBICSPLINE";
    let step = interpolation == "STEP";
    let keys = times.len();
    let expected = if spline { 3 * keys } else { keys };
    let segments: Vec<&str> = pointer.trim_start_matches('/').split('/').collect();
    if let ["nodes", node_str, prop] = segments.as_slice()
        && let Ok(node) = node_str.parse::<usize>()
    {
        if node >= morph_targets.len() {
            return Err(Error::new(format!(
                "a model animation {label} has out-of-bounds KHR_animation_pointer target {pointer:?}"
            )));
        }
        match *prop {
            "translation" | "scale" => {
                let prop = if *prop == "translation" { Property::Translation } else { Property::Scale };
                let vec3s: Vec<Vec3> = values::<3>(output, buffers, expected, label, "values")?
                    .into_iter()
                    .map(Vec3::from_array)
                    .collect();
                let keys = if spline {
                    Keys::Spline { property: prop, values: vec3s.into_iter().map(|v| v.extend(0.0)).collect() }
                } else if matches!(prop, Property::Translation) {
                    Keys::Translation { step, values: vec3s }
                } else {
                    Keys::Scale { step, values: vec3s }
                };
                channels.push(Channel { node, times, keys });
                return Ok(true);
            }
            "rotation" => {
                let vec4s: Vec<Vec4> = values::<4>(output, buffers, expected, label, "values")?
                    .into_iter()
                    .map(Vec4::from_array)
                    .collect();
                let keys = if spline {
                    Keys::Spline { property: Property::Rotation, values: vec4s }
                } else {
                    Keys::Rotation { step, values: vec4s.into_iter().map(|v| Quat::from_vec4(v).normalize()).collect() }
                };
                channels.push(Channel { node, times, keys });
                return Ok(true);
            }
            "weights" => {
                let targets = morph_targets[node];
                if targets == 0 {
                    return Err(Error::new(format!(
                        "a model animation {label} animates the weights of a mesh without morph targets"
                    )));
                }
                let per_key = if spline { 3 * targets } else { targets };
                let vals: Vec<f32> =
                    values::<1>(output, buffers, per_key * keys, label, "weights")?.into_iter().map(|[w]| w).collect();
                if vals.iter().any(|w| !w.is_finite()) {
                    return Err(Error::new(format!("a model animation {label} has a non-finite weight")));
                }
                let keys = if spline {
                    Keys::WeightSpline {
                        values: vals
                            .chunks_exact(per_key)
                            .map(|key| {
                                let (in_t, rest) = key.split_at(targets);
                                let (w, out_t) = rest.split_at(targets);
                                [in_t, w, out_t].map(<[f32]>::to_vec)
                            })
                            .collect(),
                    }
                } else {
                    Keys::Weights { step, values: vals.chunks_exact(targets).map(<[f32]>::to_vec).collect() }
                };
                channels.push(Channel { node, times, keys });
                return Ok(true);
            }
            _ => {}
        }
    }
    let Some((target, components)) = parse_pointer_target(&segments, bounds, label, pointer)? else {
        let warning = format!("animation {label} ignores unsupported KHR_animation_pointer target {pointer:?}");
        if !warnings.contains(&warning) {
            warnings.push(warning);
        }
        return Ok(false);
    };
    let pointer_keys = match components {
        1 => {
            let vals: Vec<f32> =
                values::<1>(output, buffers, expected, label, "pointer values")?.into_iter().map(|[v]| v).collect();
            if vals.iter().any(|v| !v.is_finite()) {
                return Err(Error::new(format!("a model animation {label} has a non-finite pointer value")));
            }
            if spline {
                PointerKeys::Spline { components: 1, values: vals }
            } else {
                PointerKeys::Scalar { step, values: vals }
            }
        }
        2 => {
            let vals: Vec<[f32; 2]> = values::<2>(output, buffers, expected, label, "pointer values")?;
            if vals.iter().flatten().any(|v| !v.is_finite()) {
                return Err(Error::new(format!("a model animation {label} has a non-finite pointer value")));
            }
            if spline {
                PointerKeys::Spline { components: 2, values: vals.into_iter().flatten().collect() }
            } else {
                PointerKeys::Vec2 { step, values: vals.into_iter().map(Vec2::from_array).collect() }
            }
        }
        3 => {
            let vals: Vec<[f32; 3]> = values::<3>(output, buffers, expected, label, "pointer values")?;
            if vals.iter().flatten().any(|v| !v.is_finite()) {
                return Err(Error::new(format!("a model animation {label} has a non-finite pointer value")));
            }
            if spline {
                PointerKeys::Spline { components: 3, values: vals.into_iter().flatten().collect() }
            } else {
                PointerKeys::Vec3 { step, values: vals.into_iter().map(Vec3::from_array).collect() }
            }
        }
        4 => {
            let vals: Vec<[f32; 4]> = values::<4>(output, buffers, expected, label, "pointer values")?;
            if vals.iter().flatten().any(|v| !v.is_finite()) {
                return Err(Error::new(format!("a model animation {label} has a non-finite pointer value")));
            }
            if spline {
                PointerKeys::Spline { components: 4, values: vals.into_iter().flatten().collect() }
            } else {
                PointerKeys::Vec4 { step, values: vals.into_iter().map(Vec4::from_array).collect() }
            }
        }
        _ => unreachable!(),
    };
    pointers.push(PointerChannel { target, times, keys: pointer_keys });
    Ok(true)
}

fn parse_pointer_target(
    segments: &[&str],
    bounds: PointerBounds,
    label: &str,
    pointer: &str,
) -> Result<Option<(PointerTarget, usize)>> {
    let out_of_bounds =
        || Error::new(format!("a model animation {label} has out-of-bounds KHR_animation_pointer target {pointer:?}"));
    match segments {
        ["materials", idx, rest @ ..] => {
            let Ok(idx) = idx.parse::<usize>() else {
                return Ok(None);
            };
            if idx >= bounds.materials {
                return Err(out_of_bounds());
            }
            match rest {
                ["pbrMetallicRoughness", "baseColorFactor"] => Ok(Some((PointerTarget::MaterialBaseColor(idx), 4))),
                ["pbrMetallicRoughness", "metallicFactor"] => Ok(Some((PointerTarget::MaterialMetallic(idx), 1))),
                ["pbrMetallicRoughness", "roughnessFactor"] => Ok(Some((PointerTarget::MaterialRoughness(idx), 1))),
                ["emissiveFactor"] => Ok(Some((PointerTarget::MaterialEmissive(idx), 3))),
                ["normalTexture", "scale"] => Ok(Some((PointerTarget::MaterialNormalScale(idx), 1))),
                ["occlusionTexture", "strength"] => Ok(Some((PointerTarget::MaterialOcclusionStrength(idx), 1))),
                ["alphaCutoff"] => Ok(Some((PointerTarget::MaterialAlphaCutoff(idx), 1))),
                ["extensions", "KHR_materials_emissive_strength", "emissiveStrength"] => {
                    Ok(Some((PointerTarget::MaterialEmissiveStrength(idx), 1)))
                }
                ["extensions", "KHR_materials_ior", "ior"] => Ok(Some((PointerTarget::MaterialIor(idx), 1))),
                ["extensions", "KHR_materials_transmission", "transmissionFactor"] => {
                    Ok(Some((PointerTarget::MaterialTransmission(idx), 1)))
                }
                ["extensions", "KHR_materials_clearcoat", "clearcoatFactor"] => {
                    Ok(Some((PointerTarget::MaterialClearcoat(idx), 1)))
                }
                ["extensions", "KHR_materials_clearcoat", "clearcoatRoughnessFactor"] => {
                    Ok(Some((PointerTarget::MaterialClearcoatRoughness(idx), 1)))
                }
                ["extensions", "KHR_materials_sheen", "sheenColorFactor"] => {
                    Ok(Some((PointerTarget::MaterialSheenColor(idx), 3)))
                }
                ["extensions", "KHR_materials_sheen", "sheenRoughnessFactor"] => {
                    Ok(Some((PointerTarget::MaterialSheenRoughness(idx), 1)))
                }
                ["extensions", "KHR_materials_specular", "specularFactor"] => {
                    Ok(Some((PointerTarget::MaterialSpecular(idx), 1)))
                }
                ["extensions", "KHR_materials_specular", "specularColorFactor"] => {
                    Ok(Some((PointerTarget::MaterialSpecularColor(idx), 3)))
                }
                ["extensions", "KHR_materials_anisotropy", "anisotropyStrength"] => {
                    Ok(Some((PointerTarget::MaterialAnisotropy(idx), 1)))
                }
                ["extensions", "KHR_materials_anisotropy", "anisotropyRotation"] => {
                    Ok(Some((PointerTarget::MaterialAnisotropyRotation(idx), 1)))
                }
                ["extensions", "KHR_materials_iridescence", "iridescenceFactor"] => {
                    Ok(Some((PointerTarget::MaterialIridescence(idx), 1)))
                }
                ["extensions", "KHR_materials_dispersion", "dispersion"] => {
                    Ok(Some((PointerTarget::MaterialDispersion(idx), 1)))
                }
                ["extensions", "KHR_materials_volume", "thicknessFactor"] => {
                    Ok(Some((PointerTarget::MaterialThickness(idx), 1)))
                }
                ["extensions", "KHR_materials_volume", "attenuationColor"] => {
                    Ok(Some((PointerTarget::MaterialAttenuationColor(idx), 3)))
                }
                ["extensions", "KHR_materials_volume", "attenuationDistance"] => {
                    Ok(Some((PointerTarget::MaterialAttenuationDistance(idx), 1)))
                }
                ["pbrMetallicRoughness", "baseColorTexture", "extensions", "KHR_texture_transform", prop] => {
                    Ok(tex_transform_target(idx, TextureSlot::BaseColor, prop))
                }
                ["pbrMetallicRoughness", "metallicRoughnessTexture", "extensions", "KHR_texture_transform", prop] => {
                    Ok(tex_transform_target(idx, TextureSlot::MetallicRoughness, prop))
                }
                ["normalTexture", "extensions", "KHR_texture_transform", prop] => {
                    Ok(tex_transform_target(idx, TextureSlot::Normal, prop))
                }
                ["emissiveTexture", "extensions", "KHR_texture_transform", prop] => {
                    Ok(tex_transform_target(idx, TextureSlot::Emissive, prop))
                }
                ["occlusionTexture", "extensions", "KHR_texture_transform", prop] => {
                    Ok(tex_transform_target(idx, TextureSlot::Occlusion, prop))
                }
                ["extensions", ext_name, slot_name, "extensions", "KHR_texture_transform", prop] => {
                    let map = SURFACE_TEXTURES
                        .iter()
                        .find(|&&(_, ext, slot)| ext == *ext_name && slot == *slot_name)
                        .map(|&(map, _, _)| map);
                    Ok(map.and_then(|map| tex_transform_target(idx, TextureSlot::Surface(map), prop)))
                }
                _ => Ok(None),
            }
        }
        ["extensions", "KHR_lights_punctual", "lights", idx, rest @ ..] => {
            let Ok(idx) = idx.parse::<usize>() else {
                return Ok(None);
            };
            if idx >= bounds.lights {
                return Err(out_of_bounds());
            }
            match rest {
                ["color"] => Ok(Some((PointerTarget::LightColor(idx), 3))),
                ["intensity"] => Ok(Some((PointerTarget::LightIntensity(idx), 1))),
                ["range"] => Ok(Some((PointerTarget::LightRange(idx), 1))),
                ["spot", "innerConeAngle"] => Ok(Some((PointerTarget::LightInnerCone(idx), 1))),
                ["spot", "outerConeAngle"] => Ok(Some((PointerTarget::LightOuterCone(idx), 1))),
                _ => Ok(None),
            }
        }
        ["cameras", idx, rest @ ..] => {
            let Ok(idx) = idx.parse::<usize>() else {
                return Ok(None);
            };
            if idx >= bounds.cameras {
                return Err(out_of_bounds());
            }
            match rest {
                ["perspective", "yfov"] => Ok(Some((PointerTarget::CameraFov(idx), 1))),
                ["perspective", "aspectRatio"] => Ok(Some((PointerTarget::CameraAspectRatio(idx), 1))),
                ["perspective", "znear"] => Ok(Some((PointerTarget::CameraNear(idx), 1))),
                ["perspective", "zfar"] => Ok(Some((PointerTarget::CameraFar(idx), 1))),
                ["orthographic", "xmag"] => Ok(Some((PointerTarget::CameraOrthoXmag(idx), 1))),
                ["orthographic", "ymag"] => Ok(Some((PointerTarget::CameraOrthoYmag(idx), 1))),
                ["orthographic", "znear"] => Ok(Some((PointerTarget::CameraNear(idx), 1))),
                ["orthographic", "zfar"] => Ok(Some((PointerTarget::CameraFar(idx), 1))),
                _ => Ok(None),
            }
        }
        _ => Ok(None),
    }
}

fn tex_transform_target(idx: usize, slot: TextureSlot, prop: &str) -> Option<(PointerTarget, usize)> {
    match prop {
        "offset" => Some((PointerTarget::TextureOffset(idx, slot), 2)),
        "scale" => Some((PointerTarget::TextureScale(idx, slot), 2)),
        "rotation" => Some((PointerTarget::TextureRotation(idx, slot), 1)),
        _ => None,
    }
}

fn trs_keys(
    property: Property,
    sampler: gltf::animation::Sampler,
    keys: usize,
    buffers: &[Cow<'_, [u8]>],
    label: &str,
) -> Result<Keys> {
    let output = sampler.output();
    let vec3s = |count| {
        let found = values::<3>(&output, buffers, count, label, "values")?;
        Ok(found.into_iter().map(Vec3::from_array).collect::<Vec<Vec3>>())
    };
    let vec4s = |count| {
        let found = values::<4>(&output, buffers, count, label, "values")?;
        Ok(found.into_iter().map(Vec4::from_array).collect::<Vec<Vec4>>())
    };
    if sampler.interpolation() == gltf::animation::Interpolation::CubicSpline {
        let values = match property {
            Property::Rotation => vec4s(3 * keys)?,
            Property::Translation | Property::Scale => {
                vec3s(3 * keys)?.into_iter().map(|value| value.extend(0.0)).collect()
            }
        };
        return Ok(Keys::Spline { property, values });
    }
    let step = sampler.interpolation() == gltf::animation::Interpolation::Step;
    Ok(match property {
        Property::Rotation => {
            let values = vec4s(keys)?.into_iter().map(|value| Quat::from_vec4(value).normalize()).collect();
            Keys::Rotation { step, values }
        }
        Property::Translation => Keys::Translation { step, values: vec3s(keys)? },
        Property::Scale => Keys::Scale { step, values: vec3s(keys)? },
    })
}

fn weight_keys(
    sampler: gltf::animation::Sampler,
    times: &[f32],
    targets: usize,
    buffers: &[Cow<'_, [u8]>],
    label: &str,
) -> Result<Keys> {
    if targets == 0 {
        return Err(Error::new(format!(
            "a model animation {label} animates the weights of a mesh without morph targets"
        )));
    }
    let interpolation = sampler.interpolation();
    let spline = interpolation == gltf::animation::Interpolation::CubicSpline;
    let per_key = if spline { 3 * targets } else { targets };
    let values: Vec<f32> = values::<1>(&sampler.output(), buffers, per_key * times.len(), label, "weights")?
        .into_iter()
        .map(|[weight]| weight)
        .collect();
    if values.iter().any(|weight| !weight.is_finite()) {
        return Err(Error::new(format!("a model animation {label} has a non-finite weight")));
    }
    Ok(if spline {
        Keys::WeightSpline {
            values: values
                .chunks_exact(per_key)
                .map(|key| {
                    let (in_tangents, rest) = key.split_at(targets);
                    let (weights, out_tangents) = rest.split_at(targets);
                    [in_tangents, weights, out_tangents].map(<[f32]>::to_vec)
                })
                .collect(),
        }
    } else {
        Keys::Weights {
            step: interpolation == gltf::animation::Interpolation::Step,
            values: values.chunks_exact(targets).map(<[f32]>::to_vec).collect(),
        }
    })
}

fn values<const N: usize>(
    accessor: &gltf::Accessor,
    buffers: &[Cow<'_, [u8]>],
    expected: usize,
    label: &str,
    what: &str,
) -> Result<Vec<[f32; N]>> {
    let found = accessor.count();
    if found != expected {
        return Err(Error::new(format!("a model animation {label} has {found} {what} where {expected} are needed")));
    }
    vectors(accessor, buffers)
        .ok_or_else(|| Error::new(format!("a model animation {label} has a sampler without values")))
}

fn vectors<const N: usize>(accessor: &gltf::Accessor, buffers: &[Cow<'_, [u8]>]) -> Option<Vec<[f32; N]>> {
    scaled_vectors(accessor, buffers, accessor.normalized())
}

fn scaled_vectors<const N: usize>(
    accessor: &gltf::Accessor,
    buffers: &[Cow<'_, [u8]>],
    normalized: bool,
) -> Option<Vec<[f32; N]>> {
    if accessor.count() == 0 || accessor.dimensions().multiplicity() != N {
        return None;
    }
    let scaled = |value: f32, max: f32| if normalized { (value / max).max(-1.0) } else { value };
    match accessor.data_type() {
        DataType::I8 => fixed_vectors(accessor, buffers, |value: i8| scaled(f32::from(value), 127.0)),
        DataType::U8 => fixed_vectors(accessor, buffers, |value: u8| scaled(f32::from(value), 255.0)),
        DataType::I16 => fixed_vectors(accessor, buffers, |value: i16| scaled(f32::from(value), 32767.0)),
        DataType::U16 => fixed_vectors(accessor, buffers, |value: u16| scaled(f32::from(value), 65535.0)),
        DataType::U32 => fixed_vectors(accessor, buffers, |value: u32| value as f32),
        DataType::F32 => fixed_vectors(accessor, buffers, |value: f32| value),
    }
}

fn fixed_vectors<const N: usize, T: gltf::accessor::Item + Copy>(
    accessor: &gltf::Accessor,
    buffers: &[Cow<'_, [u8]>],
    convert: impl Fn(T) -> f32,
) -> Option<Vec<[f32; N]>> {
    use gltf::accessor::Iter;
    let count = accessor.count();
    let get = |buffer: gltf::Buffer| buffers.get(buffer.index()).map(Cow::as_ref);
    let accessor = accessor.clone();
    let mut out = Vec::with_capacity(count);
    match N {
        1 => {
            for value in Iter::<T>::new(accessor, get)? {
                let mut item = [0.0f32; N];
                item[0] = convert(value);
                out.push(item);
            }
        }
        2 => {
            for value in Iter::<[T; 2]>::new(accessor, get)? {
                let mut item = [0.0f32; N];
                item[0] = convert(value[0]);
                item[1] = convert(value[1]);
                out.push(item);
            }
        }
        3 => {
            for value in Iter::<[T; 3]>::new(accessor, get)? {
                let mut item = [0.0f32; N];
                item[0] = convert(value[0]);
                item[1] = convert(value[1]);
                item[2] = convert(value[2]);
                out.push(item);
            }
        }
        4 => {
            for value in Iter::<[T; 4]>::new(accessor, get)? {
                let mut item = [0.0f32; N];
                item[0] = convert(value[0]);
                item[1] = convert(value[1]);
                item[2] = convert(value[2]);
                item[3] = convert(value[3]);
                out.push(item);
            }
        }
        _ => return None,
    }
    Some(out)
}

fn integers(accessor: &gltf::Accessor, buffers: &[Cow<'_, [u8]>]) -> Option<Vec<u32>> {
    match accessor.data_type() {
        DataType::U8 => components(accessor, buffers, |value: u8| u32::from(value)),
        DataType::U16 => components(accessor, buffers, |value: u16| u32::from(value)),
        DataType::U32 => components(accessor, buffers, |value: u32| value),
        DataType::I8 | DataType::I16 | DataType::F32 => None,
    }
}

fn triangle_indices(primitive: &gltf::Primitive, buffers: &[Cow<'_, [u8]>], vertices: usize) -> Result<Vec<u32>> {
    let corners = match primitive.indices() {
        Some(accessor) if accessor.dimensions() == Dimensions::Scalar => integers(&accessor, buffers)
            .ok_or_else(|| Error::new("a model primitive has indices that are not whole numbers"))?,
        Some(_) => return Err(Error::new("a model primitive has indices that are not whole numbers")),
        None => (0..vertices as u32).collect(),
    };
    if let Some(index) = corners.iter().find(|&&index| index as usize >= vertices) {
        return Err(Error::new(format!("a model primitive has an index {index} past its {vertices} vertices")));
    }
    let indices = match primitive.mode() {
        gltf::mesh::Mode::TriangleStrip => corners
            .windows(3)
            .enumerate()
            .flat_map(|(index, tri)| if index % 2 == 0 { [tri[0], tri[1], tri[2]] } else { [tri[0], tri[2], tri[1]] })
            .collect(),
        gltf::mesh::Mode::TriangleFan => {
            corners.windows(2).skip(1).flat_map(|edge| [edge[0], edge[1], corners[0]]).collect()
        }
        _ => corners,
    };
    if !indices.len().is_multiple_of(3) {
        return Err(Error::new("a model primitive has an index count that is not a multiple of three"));
    }
    Ok(indices)
}

fn components<T: gltf::accessor::Item + Copy, U>(
    accessor: &gltf::Accessor,
    buffers: &[Cow<'_, [u8]>],
    convert: impl Fn(T) -> U,
) -> Option<Vec<U>> {
    use gltf::accessor::Iter;
    let count = accessor.count();
    if count == 0 {
        return Some(Vec::new());
    }
    let get = |buffer: gltf::Buffer| buffers.get(buffer.index()).map(Cow::as_ref);
    let accessor = accessor.clone();
    match accessor.dimensions() {
        Dimensions::Scalar => {
            let mut out = Vec::with_capacity(count);
            for value in Iter::<T>::new(accessor, get)? {
                out.push(convert(value));
            }
            Some(out)
        }
        Dimensions::Vec2 => {
            let mut out = Vec::with_capacity(count * 2);
            for value in Iter::<[T; 2]>::new(accessor, get)? {
                out.push(convert(value[0]));
                out.push(convert(value[1]));
            }
            Some(out)
        }
        Dimensions::Vec3 => {
            let mut out = Vec::with_capacity(count * 3);
            for value in Iter::<[T; 3]>::new(accessor, get)? {
                out.push(convert(value[0]));
                out.push(convert(value[1]));
                out.push(convert(value[2]));
            }
            Some(out)
        }
        Dimensions::Vec4 => {
            let mut out = Vec::with_capacity(count * 4);
            for value in Iter::<[T; 4]>::new(accessor, get)? {
                out.push(convert(value[0]));
                out.push(convert(value[1]));
                out.push(convert(value[2]));
                out.push(convert(value[3]));
            }
            Some(out)
        }
        Dimensions::Mat2 | Dimensions::Mat3 | Dimensions::Mat4 => None,
    }
}

pub(crate) fn read_uri(uri: &str, read: &mut ReadFile<'_>) -> Result<Vec<u8>> {
    if uri.starts_with("data:") { decode_data_uri(uri) } else { read(&relative_name(uri)?) }
}

fn relative_name(uri: &str) -> Result<String> {
    if uri.contains(':') {
        return Err(Error::new(format!("a model names the file \"{uri}\": only paths relative to the model are read")));
    }
    let name = String::from_utf8(percent_decode(uri.as_bytes())?)
        .map_err(|_| Error::new(format!("a model file name \"{uri}\" is not valid UTF-8")))?;
    // why: some Windows exporters write backslashes, which are not separators on other systems
    Ok(name.replace('\\', "/"))
}

pub(crate) fn decode_data_uri(uri: &str) -> Result<Vec<u8>> {
    let rest = uri.strip_prefix("data:").ok_or_else(|| Error::new("expected a data: URI"))?;
    let (meta, payload) = rest.split_once(',').ok_or_else(|| Error::new("a data: URI has no comma"))?;
    if meta.split(';').any(|part| part.eq_ignore_ascii_case("base64")) {
        let compact: Cow<'_, [u8]> = if payload.bytes().any(|b| b.is_ascii_whitespace()) {
            Cow::Owned(payload.bytes().filter(|b| !b.is_ascii_whitespace()).collect())
        } else {
            Cow::Borrowed(payload.as_bytes())
        };
        base64::engine::general_purpose::STANDARD
            .decode(compact.as_ref())
            .map_err(|error| Error::new(format!("a data: URI has invalid base64: {error}")))
    } else {
        percent_decode(payload.as_bytes())
    }
}

fn percent_decode(input: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        if input[index] == b'%' {
            let hi = input.get(index + 1).and_then(|&b| hex_nibble(b));
            let lo = input.get(index + 2).and_then(|&b| hex_nibble(b));
            let (Some(hi), Some(lo)) = (hi, lo) else {
                return Err(Error::new("a URI has an incomplete percent escape"));
            };
            out.push((hi << 4) | lo);
            index += 3;
        } else {
            out.push(input[index]);
            index += 1;
        }
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn collect_parts(
    node: &gltf::Node,
    nodes: &[AssetNode],
    buffers: &[Cow<'_, [u8]>],
    cache: &mut TextureCache<'_, '_, '_>,
    parts: &mut Vec<AssetPart>,
) -> Result<()> {
    let document = cache.document;
    let instances = node_instances(node, document, buffers)?;
    if let Some(mesh) = node.mesh() {
        for primitive in mesh.primitives() {
            if !draws_triangles(&primitive) {
                cache.warn(format!("mesh {:?} has points or lines, which are not drawn", mesh.name().unwrap_or("")));
                continue;
            }
            let AssetNode { name, mesh: mesh_name, .. } = &nodes[node.index()];
            let mut meshes: Vec<(UvSets, Arc<Mesh>)> = Vec::new();
            let mut morph = None;
            let mut look = |source: &gltf::Material<'_>| -> Result<(Look, Option<usize>, (Vec3, f32))> {
                let ReadMaterial { material, uv_sets, emissive_base } =
                    read_material(source, cache, |set| primitive.get(&Semantic::TexCoords(set)).is_some())?;
                let shared = meshes.iter().find(|(sets, _)| *sets == uv_sets).map(|(_, mesh)| mesh.clone());
                let mesh = match shared {
                    Some(mesh) => mesh,
                    None => {
                        let (mesh, targets) = primitive_mesh(&primitive, buffers, &uv_sets)?;
                        let mesh = Arc::new(mesh);
                        meshes.push((uv_sets, mesh.clone()));
                        morph = targets;
                        mesh
                    }
                };
                let names =
                    PartNames { material: source.name().map(Arc::from), node: name.clone(), mesh: mesh_name.clone() };
                Ok((Look { mesh, material, names }, source.index(), emissive_base))
            };
            let (default, material_index, emissive_base) = look(&primitive.material())?;
            let mut variants = Vec::new();
            let mut variant_material_indices = Vec::new();
            let mut variant_emissive_bases = Vec::new();
            for (names, material) in variant_mappings(&primitive)? {
                let source = document.materials().nth(material).ok_or_else(|| {
                    Error::new(format!("a model variant names material {material}, which is missing"))
                })?;
                let (varied, mat_idx, eb) = look(&source)?;
                variants.push((names, varied));
                variant_material_indices.push(mat_idx);
                variant_emissive_bases.push(eb);
            }
            let skin = match node.skin() {
                Some(skin) => skin_weights(&primitive, skin.index(), buffers, default.mesh.positions.len())?,
                None => None,
            };
            let morph = morph.map(|targets| MorphTargets { names: target_names(&mesh), ..targets });
            let (skin, morph) = (skin.map(Arc::new), morph.map(Arc::new));
            parts.push(AssetPart {
                look: default,
                variants,
                node: node.index(),
                skin,
                morph,
                bind: OnceLock::new(),
                instances: instances.clone(),
                material_index,
                variant_material_indices,
                emissive_base,
                variant_emissive_bases,
            });
        }
    }
    Ok(())
}

fn node_instances(node: &gltf::Node, document: &gltf::Document, buffers: &[Cow<'_, [u8]>]) -> Result<Vec<Mat4>> {
    let Some(ext) = node.extension_value("EXT_mesh_gpu_instancing") else {
        return Ok(Vec::new());
    };
    let what = format!("a model node {:?}: EXT_mesh_gpu_instancing", node.name().unwrap_or(""));
    let attrs = ext
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| Error::new(format!("{what} must have an attributes object")))?;
    let read_attr = |name: &str| -> Result<Option<gltf::Accessor<'_>>> {
        let Some(val) = attrs.get(name) else {
            return Ok(None);
        };
        let index = val
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .ok_or_else(|| Error::new(format!("{what} attribute {name} must be an accessor index")))?;
        let acc = document
            .accessors()
            .nth(index)
            .ok_or_else(|| Error::new(format!("{what} attribute {name} names missing accessor {index}")))?;
        Ok(Some(acc))
    };
    let t_acc = read_attr("TRANSLATION")?;
    let r_acc = read_attr("ROTATION")?;
    let s_acc = read_attr("SCALE")?;
    let mut count: Option<usize> = None;
    for (name, acc) in [("TRANSLATION", &t_acc), ("ROTATION", &r_acc), ("SCALE", &s_acc)] {
        if let Some(acc) = acc {
            if acc.count() == 0 {
                return Err(Error::new(format!("{what} attribute {name} is empty")));
            }
            if let Some(expected) = count
                && acc.count() != expected
            {
                return Err(Error::new(format!(
                    "{what} attribute {name} has {} entries where {expected} are needed",
                    acc.count()
                )));
            }
            count = Some(acc.count());
        }
    }
    let Some(count) = count else {
        return Ok(Vec::new());
    };
    let translations: Option<Vec<Vec3>> = match t_acc {
        Some(acc) => {
            if acc.dimensions() != Dimensions::Vec3 {
                return Err(Error::new(format!("{what} TRANSLATION must be VEC3")));
            }
            let raw = vectors::<3>(&acc, buffers)
                .ok_or_else(|| Error::new(format!("{what} TRANSLATION could not be read")))?;
            let vecs: Vec<Vec3> = raw.into_iter().map(Vec3::from_array).collect();
            if vecs.iter().any(|v| !v.is_finite()) {
                return Err(Error::new(format!("{what} TRANSLATION has a non-finite vector")));
            }
            Some(vecs)
        }
        None => None,
    };
    let rotations: Option<Vec<Quat>> = match r_acc {
        Some(acc) => {
            if acc.dimensions() != Dimensions::Vec4 {
                return Err(Error::new(format!("{what} ROTATION must be VEC4")));
            }
            let normalized = acc.data_type() != DataType::F32;
            let raw = scaled_vectors::<4>(&acc, buffers, normalized)
                .ok_or_else(|| Error::new(format!("{what} ROTATION could not be read")))?;
            let quats: Vec<Quat> = raw
                .into_iter()
                .map(|q| Vec4::from_array(q).try_normalize().map_or(Quat::IDENTITY, Quat::from_vec4))
                .collect();
            if quats.iter().any(|q| !q.is_finite()) {
                return Err(Error::new(format!("{what} ROTATION has a non-finite quaternion")));
            }
            Some(quats)
        }
        None => None,
    };
    let scales: Option<Vec<Vec3>> = match s_acc {
        Some(acc) => {
            if acc.dimensions() != Dimensions::Vec3 {
                return Err(Error::new(format!("{what} SCALE must be VEC3")));
            }
            let raw =
                vectors::<3>(&acc, buffers).ok_or_else(|| Error::new(format!("{what} SCALE could not be read")))?;
            let vecs: Vec<Vec3> = raw.into_iter().map(Vec3::from_array).collect();
            if vecs.iter().any(|v| !v.is_finite()) {
                return Err(Error::new(format!("{what} SCALE has a non-finite vector")));
            }
            Some(vecs)
        }
        None => None,
    };
    Ok((0..count)
        .map(|i| {
            let t = translations.as_ref().map_or(Vec3::ZERO, |v| v[i]);
            let r = rotations.as_ref().map_or(Quat::IDENTITY, |v| v[i]);
            let s = scales.as_ref().map_or(Vec3::ONE, |v| v[i]);
            Mat4::from_scale_rotation_translation(s, r, t)
        })
        .collect())
}

fn draws_triangles(primitive: &gltf::Primitive) -> bool {
    use gltf::mesh::Mode;
    matches!(primitive.mode(), Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan)
}

fn variant_names(document: &gltf::Document) -> Vec<String> {
    let variants = document.extension_value("KHR_materials_variants").and_then(|ext| ext.get("variants")?.as_array());
    let name = |variant: &Value| variant.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
    variants.into_iter().flatten().map(name).collect()
}

fn variant_mappings(primitive: &gltf::Primitive<'_>) -> Result<Vec<(Vec<usize>, usize)>> {
    let mappings = primitive.extension_value("KHR_materials_variants").and_then(|ext| ext.get("mappings")?.as_array());
    let index = |value: &Value| {
        let index = value.as_u64().and_then(|index| usize::try_from(index).ok());
        index.ok_or_else(|| Error::new("a model primitive has a KHR_materials_variants mapping without indexes"))
    };
    mappings
        .into_iter()
        .flatten()
        .map(|mapping| {
            let variants = mapping.get("variants").and_then(Value::as_array).into_iter().flatten();
            Ok((variants.map(index).collect::<Result<_>>()?, index(mapping.get("material").unwrap_or(&Value::Null))?))
        })
        .collect()
}

fn collect_views(
    node: &gltf::Node,
    document: &gltf::Document,
    lights: &mut Vec<AssetLight>,
    cameras: &mut Vec<AssetCamera>,
) -> Result<()> {
    if let Some(reference) = node.extension_value("KHR_lights_punctual") {
        let index = reference.get("light").and_then(Value::as_u64).unwrap_or(u64::MAX);
        let (name, light) = punctual_light(document, index)?;
        lights.push(AssetLight {
            index: usize::try_from(index).ok(),
            name: name.or_else(|| node.name().map(str::to_owned)),
            node: node.index(),
            light,
        });
    }
    if let Some(camera) = node.camera() {
        let name = node.name().or(camera.name()).map(str::to_owned);
        cameras.push(AssetCamera { index: Some(camera.index()), name, node: node.index(), lens: lens(&camera)? });
    }
    Ok(())
}

fn punctual_light(document: &gltf::Document, index: u64) -> Result<(Option<String>, Light)> {
    let what = format!("a model light {index}");
    let source = document
        .extension_value("KHR_lights_punctual")
        .and_then(|ext| ext.get("lights")?.get(usize::try_from(index).ok()?))
        .ok_or_else(|| Error::new(format!("{what} is not in the file")))?;
    let number = |holder: &Value, key: &str, default: f32| match holder.get(key) {
        None => Ok(default),
        Some(value) => match value.as_f64().map(|value| value as f32) {
            Some(value) if value.is_finite() && value >= 0.0 => Ok(value),
            _ => Err(Error::new(format!("{what}: {key} must be a number 0 or above, not {value}"))),
        },
    };
    let mut light = Light { intensity: number(source, "intensity", 1.0)?, ..Light::default() };
    light.kind = match source.get("type").and_then(Value::as_str) {
        Some("directional") => LightKind::Directional,
        Some("point") => LightKind::Point,
        Some("spot") => {
            let cone = source.get("spot").unwrap_or(&Value::Null);
            let outer = number(cone, "outerConeAngle", std::f32::consts::FRAC_PI_4)?;
            let inner = number(cone, "innerConeAngle", 0.0)?;
            light.penumbra = Some(if outer > 0.0 { (1.0 - inner / outer).clamp(0.0, 1.0) } else { 0.0 });
            LightKind::Spot { cone_degrees: outer.to_degrees().clamp(1.0, 89.0) }
        }
        kind => return Err(Error::new(format!("{what} has the unknown type {kind:?}"))),
    };
    if let Some(color) = source.get("color") {
        let channels: Option<Vec<f32>> =
            color.as_array().and_then(|list| list.iter().map(|item| Some(item.as_f64()? as f32)).collect());
        light.color = match channels.as_deref() {
            Some(&[r, g, b]) if [r, g, b].iter().all(|channel| channel.is_finite() && *channel >= 0.0) => {
                Vec3::new(r, g, b)
            }
            _ => return Err(Error::new(format!("{what}: color must be 3 numbers 0 or above, not {color}"))),
        };
    }
    let range = number(source, "range", 0.0)?;
    light.distance = (range > 0.0 && light.kind != LightKind::Directional).then_some(range);
    Ok((source.get("name").and_then(Value::as_str).map(str::to_owned), light))
}

const ENDLESS_FAR: f32 = 1000.0;

fn lens(camera: &gltf::Camera<'_>) -> Result<Camera> {
    let (lens, valid) = match camera.projection() {
        gltf::camera::Projection::Perspective(view) => {
            let far = view.zfar().unwrap_or_else(|| ENDLESS_FAR.max(view.znear() * ENDLESS_FAR));
            let fov_y_degrees = view.yfov().to_degrees();
            let aspect_ratio = view.aspect_ratio();
            let aspect_ok = aspect_ratio.is_none_or(|ar| ar.is_finite() && ar > 0.0);
            let lens = Camera { fov_y_degrees, aspect_ratio, near: view.znear(), far, ..Camera::default() };
            (
                lens,
                aspect_ok
                    && fov_y_degrees.is_finite()
                    && fov_y_degrees > 0.0
                    && fov_y_degrees < 180.0
                    && view.znear().is_finite()
                    && view.znear() > 0.0,
            )
        }
        gltf::camera::Projection::Orthographic(view) => {
            let width = 2.0 * view.xmag().abs();
            let height = 2.0 * view.ymag().abs();
            let near = view.znear();
            let lens = Camera {
                ortho_width: Some(width),
                ortho_height: Some(height),
                near,
                far: view.zfar(),
                ..Camera::default()
            };
            (
                lens,
                width.is_finite()
                    && width > 0.0
                    && height.is_finite()
                    && height > 0.0
                    && near.is_finite()
                    && near >= 0.0,
            )
        }
    };
    if !valid || !lens.far.is_finite() || lens.far <= lens.near {
        return Err(Error::new(format!("a model camera {:?} has an unusable projection", camera.name().unwrap_or(""))));
    }
    Ok(lens)
}

fn primitive_mesh(
    primitive: &gltf::Primitive,
    buffers: &[Cow<'_, [u8]>],
    uv_sets: &[u32],
) -> Result<(Mesh, Option<MorphTargets>)> {
    let positions = primitive
        .get(&Semantic::Positions)
        .and_then(|accessor| vectors(&accessor, buffers))
        .ok_or_else(|| Error::new("a model primitive has no positions"))?;
    let positions: Vec<Vec3> = positions.into_iter().map(Vec3::from_array).collect();
    let indices = triangle_indices(primitive, buffers, positions.len())?;
    let uv_set = |set: u32| -> Result<Vec<Vec2>> {
        let accessor = primitive.get(&Semantic::TexCoords(set)).or_else(|| primitive.get(&Semantic::TexCoords(0)));
        let Some(accessor) = accessor else {
            return Ok(Vec::new());
        };
        let coords = vectors(&accessor, buffers)
            .ok_or_else(|| Error::new(format!("a model primitive has an unreadable TEXCOORD_{set} attribute")))?;
        Ok(coords.into_iter().map(Vec2::from_array).collect())
    };
    let uvs = uv_set(uv_sets.first().copied().unwrap_or(0))?;
    let uvs1 = uv_sets.get(1).copied().map(uv_set).transpose()?.unwrap_or_default();
    let colors = primitive
        .get(&Semantic::Colors(0))
        .map(|colors| {
            vertex_colors(&colors, buffers)
                .ok_or_else(|| Error::new("a model primitive has an unreadable COLOR_0 attribute"))
        })
        .transpose()?
        .unwrap_or_default();
    let normals: Option<Vec<[f32; 3]>> = primitive
        .get(&Semantic::Normals)
        .map(|accessor| {
            vectors(&accessor, buffers)
                .ok_or_else(|| Error::new("a model primitive has an unreadable NORMAL attribute"))
        })
        .transpose()?;
    let flat = normals.is_none();
    let morph = morph_targets(primitive, buffers, positions.len(), flat.then_some(indices.as_slice()))?;
    let mesh = match normals {
        Some(normals) => {
            let normals = normals.into_iter().map(Vec3::from_array).collect();
            Mesh { normals, positions, uvs, uvs1, colors, indices, ..Mesh::default() }
        }
        None => {
            let normals = vec![Vec3::Y; positions.len()];
            let smooth = Mesh { positions, normals, uvs, uvs1, colors, indices, ..Mesh::default() };
            smooth.check()?;
            flat_shaded(&smooth)
        }
    };
    mesh.check()?;
    Ok((mesh, morph))
}

fn vertex_colors(accessor: &gltf::Accessor, buffers: &[Cow<'_, [u8]>]) -> Option<Vec<Vec4>> {
    let normalized = accessor.data_type() != DataType::F32;
    if accessor.dimensions() == Dimensions::Vec3 {
        let colors = scaled_vectors::<3>(accessor, buffers, normalized)?;
        return Some(colors.into_iter().map(|color| Vec3::from_array(color).extend(1.0)).collect());
    }
    Some(scaled_vectors(accessor, buffers, normalized)?.into_iter().map(Vec4::from_array).collect())
}

fn morph_targets(
    primitive: &gltf::Primitive,
    buffers: &[Cow<'_, [u8]>],
    vertices: usize,
    gather: Option<&[u32]>,
) -> Result<Option<MorphTargets>> {
    let targets: Vec<(Option<gltf::Accessor>, Option<gltf::Accessor>, Option<gltf::Accessor>)> =
        primitive.morph_targets().map(|target| (target.positions(), target.normals(), target.tangents())).collect();
    if targets.is_empty() {
        return Ok(None);
    }
    if targets.len() > MAX_MORPH_TARGETS {
        return Err(Error::new(format!(
            "a model primitive has {} morph targets, more than the {MAX_MORPH_TARGETS} supported",
            targets.len()
        )));
    }
    let stored = gather.map_or(vertices, <[u32]>::len);
    let normals = gather.is_none() && targets.iter().any(|(_, normals, _)| normals.is_some());
    let tangents = targets.iter().any(|(_, _, tangents)| tangents.is_some());
    let bytes = targets.len() * stored * size_of::<Vec3>() * (1 + usize::from(normals) + usize::from(tangents));
    if bytes > MAX_MORPH_BYTES {
        return Err(Error::new(format!(
            "a model primitive's {} morph targets over {stored} vertices take {} MiB, over the {} MiB limit",
            targets.len(),
            bytes.div_ceil(1 << 20),
            MAX_MORPH_BYTES >> 20
        )));
    }
    let mut positions = Vec::with_capacity(targets.len() * stored);
    let mut normal_deltas = Vec::new();
    let mut tangent_deltas = Vec::new();
    for (index, (deltas, deltas_normals, deltas_tangents)) in targets.iter().enumerate() {
        let Some(deltas) = deltas else {
            return Err(Error::new(format!("a model primitive's morph target {index} has no position deltas")));
        };
        positions.extend(displacements(deltas, buffers, vertices, gather, index, "position")?);
        if normals {
            let count = normal_deltas.len();
            match deltas_normals {
                Some(deltas) => {
                    normal_deltas.extend(displacements(deltas, buffers, vertices, gather, index, "normal")?)
                }
                None => normal_deltas.resize(count + stored, Vec3::ZERO),
            }
        }
        if tangents {
            let count = tangent_deltas.len();
            match deltas_tangents {
                Some(deltas) => {
                    tangent_deltas.extend(displacements(deltas, buffers, vertices, gather, index, "tangent")?)
                }
                None => tangent_deltas.resize(count + stored, Vec3::ZERO),
            }
        }
    }
    Ok(Some(MorphTargets {
        names: Vec::new(),
        positions,
        normals: normal_deltas,
        tangents: tangent_deltas,
        flat: gather.is_some(),
    }))
}

fn displacements(
    accessor: &gltf::Accessor,
    buffers: &[Cow<'_, [u8]>],
    vertices: usize,
    gather: Option<&[u32]>,
    target: usize,
    kind: &str,
) -> Result<Vec<Vec3>> {
    if accessor.dimensions() != Dimensions::Vec3 || accessor.data_type() == DataType::U32 {
        return Err(Error::new(format!(
            "a model primitive's morph target {target} has {kind} deltas that are not VEC3 float"
        )));
    }
    let count = accessor.count();
    if count == 0 || count != vertices {
        return Err(Error::new(format!(
            "a model primitive's morph target {target} has {count} {kind} deltas where the primitive has {vertices} vertices"
        )));
    }
    let Some(items) = vectors(accessor, buffers) else {
        return Err(Error::new(format!(
            "a model primitive's morph target {target} has {kind} deltas outside its buffer"
        )));
    };
    let values: Vec<Vec3> = items.into_iter().map(Vec3::from_array).collect();
    if values.iter().any(|value| !value.is_finite()) {
        return Err(Error::new(format!("a model primitive's morph target {target} has a non-finite {kind} delta")));
    }
    Ok(match gather {
        None => values,
        Some(indices) => gathered(&values, indices, "vertices")?,
    })
}

fn gathered<T: Copy>(values: &[T], indices: &[u32], what: &str) -> Result<Vec<T>> {
    indices
        .iter()
        .map(|&index| {
            values.get(index as usize).copied().ok_or_else(|| {
                Error::new(format!("a model primitive has an index {index} past its {} {what}", values.len()))
            })
        })
        .collect()
}

fn target_names(mesh: &gltf::Mesh) -> Vec<String> {
    let extras = mesh.extras().as_ref().and_then(|raw| serde_json::from_str::<Value>(raw.get()).ok());
    let names = extras.as_ref().and_then(|extras| extras.get("targetNames")?.as_array());
    let names: Option<Vec<String>> =
        names.and_then(|names| names.iter().map(|name| name.as_str().map(str::to_owned)).collect());
    names.unwrap_or_default()
}

fn mesh_morph_targets(mesh: &gltf::Mesh) -> Result<usize> {
    let counts: Vec<usize> =
        mesh.primitives().map(|primitive| primitive.morph_targets().count()).filter(|&count| count > 0).collect();
    if let Some(&other) = counts.iter().find(|&&count| count != counts[0]) {
        return Err(Error::new(format!("a model mesh has primitives with {} and {other} morph targets", counts[0])));
    }
    Ok(counts.first().copied().unwrap_or(0))
}

fn node_weights(node: &gltf::Node) -> Result<Vec<f32>> {
    let mesh = node.mesh();
    let targets = mesh.as_ref().map(mesh_morph_targets).transpose()?.unwrap_or(0);
    default_weights(node.weights(), mesh.as_ref().and_then(gltf::Mesh::weights), targets)
}

fn default_weights(node: Option<&[f32]>, mesh: Option<&[f32]>, targets: usize) -> Result<Vec<f32>> {
    let Some((holder, weights)) =
        node.map(|weights| ("node", weights)).or_else(|| mesh.map(|weights| ("mesh", weights)))
    else {
        return Ok(vec![0.0; targets]);
    };
    if targets == 0 {
        return Err(Error::new(format!(
            "a model {holder} has {} weights, but its mesh has no morph targets",
            weights.len()
        )));
    }
    check_weights(weights, targets, holder)?;
    Ok(weights.to_vec())
}

fn check_weights(weights: &[f32], targets: usize, holder: &str) -> Result<()> {
    if weights.len() != targets {
        return Err(Error::new(format!(
            "a model {holder} has {} weights, but its mesh has {targets} morph targets",
            weights.len()
        )));
    }
    if weights.iter().any(|weight| !weight.is_finite()) {
        return Err(Error::new(format!("a model {holder} has a non-finite weight")));
    }
    Ok(())
}

fn skin_weights(
    primitive: &gltf::Primitive,
    skeleton: usize,
    buffers: &[Cow<'_, [u8]>],
    vertices: usize,
) -> Result<Option<SkinWeights>> {
    let mut sets: Vec<u32> = primitive
        .attributes()
        .filter_map(|(semantic, _)| match semantic {
            Semantic::Joints(set) | Semantic::Weights(set) => Some(set),
            _ => None,
        })
        .collect();
    sets.sort_unstable();
    sets.dedup();
    if sets.is_empty() {
        return Ok(None);
    }
    let broken = |what: &str| Error::new(format!("a model primitive has {what} that are not VEC4 numbers"));
    let mut pairs: Vec<(Vec<[u16; 4]>, Vec<Vec4>)> = Vec::with_capacity(sets.len());
    for set in sets {
        let (Some(joints_acc), Some(weights_acc)) =
            (primitive.get(&Semantic::Joints(set)), primitive.get(&Semantic::Weights(set)))
        else {
            return Err(Error::new(format!(
                "a model primitive has JOINTS_{set} without matching WEIGHTS_{set} (or vice versa)"
            )));
        };
        if joints_acc.dimensions() != Dimensions::Vec4 {
            return Err(broken("joint sets"));
        }
        let raw_joints = integers(&joints_acc, buffers).ok_or_else(|| broken("joint sets"))?;
        let j: Vec<[u16; 4]> = raw_joints
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| chunk.map(|joint| u16::try_from(joint).unwrap_or(u16::MAX)))
            .collect();
        let normalized = weights_acc.data_type() != DataType::F32;
        let w: Vec<Vec4> = scaled_vectors(&weights_acc, buffers, normalized)
            .ok_or_else(|| broken("weight sets"))?
            .into_iter()
            .map(Vec4::from_array)
            .collect();
        if j.len() != w.len() {
            return Err(Error::new(format!(
                "a model primitive has {} joint sets and {} weight sets",
                j.len(),
                w.len()
            )));
        }
        if let Some((first_j, _)) = pairs.first()
            && j.len() != first_j.len()
        {
            return Err(Error::new(format!(
                "a model primitive has mismatched JOINTS_{set} ({}) / WEIGHTS_{set} ({}) for {} vertices",
                j.len(),
                w.len(),
                first_j.len()
            )));
        }
        if w.iter().any(|v| !v.is_finite()) {
            return Err(Error::new(format!("a model primitive has non-finite WEIGHTS_{set}")));
        }
        pairs.push((j, w));
    }
    let count = pairs[0].0.len();
    let (mut joints, mut weights) = if pairs.len() == 1 {
        let (j, w) = pairs.pop().unwrap();
        (j, w.into_iter().map(normalized_weights).collect())
    } else {
        let mut out_joints = Vec::with_capacity(count);
        let mut out_weights = Vec::with_capacity(count);
        let mut influences = Vec::with_capacity(pairs.len() * 4);
        for vertex in 0..count {
            influences.clear();
            for (j, w) in &pairs {
                let j = j[vertex];
                let w = w[vertex];
                influences.extend([(j[0], w.x), (j[1], w.y), (j[2], w.z), (j[3], w.w)]);
            }
            influences.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            out_joints.push([influences[0].0, influences[1].0, influences[2].0, influences[3].0]);
            out_weights.push(normalized_weights(Vec4::new(
                influences[0].1,
                influences[1].1,
                influences[2].1,
                influences[3].1,
            )));
        }
        (out_joints, out_weights)
    };
    if joints.len() != vertices
        && let corners = triangle_indices(primitive, buffers, joints.len())?
        && corners.len() == vertices
    {
        joints = gathered(&joints, &corners, "joint sets")?;
        weights = gathered(&weights, &corners, "weight sets")?;
    }
    if joints.len() != vertices {
        return Err(Error::new(format!("a model primitive has {} joint sets and {vertices} vertices", joints.len())));
    }
    Ok(Some(SkinWeights { skeleton, joints, weights }))
}

fn normalized_weights(weights: Vec4) -> Vec4 {
    let sum = weights.x + weights.y + weights.z + weights.w;
    // why: exporters round weights, so they are renormalized like three.js does; an unweighted vertex follows joint 0
    if sum > 0.0 { weights / sum } else { Vec4::new(1.0, 0.0, 0.0, 0.0) }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::path::PathBuf;

    use serde_json::{Value, json};

    use super::*;
    use crate::model::Selector;
    use crate::render;
    use crate::scene::{AlphaMode, Material, TextureFilter, TextureWrap};
    use crate::scene::{Camera, Environment, Light, LightKind, Object, Scene};

    fn png_bytes(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().expect("header").write_image_data(rgba).expect("png");
        out
    }

    fn jpeg_bytes(width: u32, height: u32, rgb: Vec<u8>) -> Vec<u8> {
        let mut out = Vec::new();
        let buffer = image::RgbImage::from_raw(width, height, rgb).expect("rgb");
        image::DynamicImage::ImageRgb8(buffer)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg)
            .expect("jpeg");
        out
    }

    fn quad_bin() -> (Vec<u8>, usize, usize, usize) {
        let positions: [[f32; 3]; 4] = [[-1.0, 1.0, 0.0], [1.0, 1.0, 0.0], [1.0, -1.0, 0.0], [-1.0, -1.0, 0.0]];
        let uvs: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let indices: [u16; 6] = [0, 2, 1, 0, 3, 2];
        let mut bytes = Vec::new();
        for p in positions {
            for c in p {
                bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        let uv_offset = bytes.len();
        for uv in uvs {
            for c in uv {
                bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        let idx_offset = bytes.len();
        for i in indices {
            bytes.extend_from_slice(&i.to_le_bytes());
        }
        while !bytes.len().is_multiple_of(4) {
            bytes.push(0);
        }
        (bytes, uv_offset, idx_offset, positions.len() * 12)
    }

    const TEXTURED_MATERIAL: &str = r#"{"doubleSided": true, "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicFactor": 0, "roughnessFactor": 1}}"#;

    fn build_gltf_json(
        buf_len: usize,
        buf_uri: Option<&str>,
        uv_offset: usize,
        idx_offset: usize,
        pos_len: usize,
        img_json: &str,
        extra_views: &str,
        material_json: &str,
    ) -> String {
        let buffer_obj = match buf_uri {
            Some(uri) => format!(r#"{{"byteLength":{buf_len},"uri":"{uri}"}}"#),
            None => format!(r#"{{"byteLength":{buf_len}}}"#),
        };
        let media = if img_json.is_empty() {
            String::new()
        } else {
            format!(
                r#"  "textures": [{{"source": 0, "sampler": 0}}],
  "samplers": [{{"wrapS": 33071, "wrapT": 33071, "magFilter": 9728}}],
  "images": [{img_json}],
  "#
            )
        };
        format!(
            r#"{{
  "asset": {{"version": "2.0"}},
  "scene": 0,
  "scenes": [{{"nodes": [0]}}],
  "nodes": [{{"mesh": 0}}],
  "meshes": [{{
    "primitives": [{{
      "attributes": {{"POSITION": 0, "TEXCOORD_0": 1}},
      "indices": 2,
      "material": 0,
      "mode": 4
    }}]
  }}],
  "materials": [{material_json}],
{media}  "accessors": [
    {{"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3", "min": [-1,-1,0], "max": [1,1,0]}},
    {{"bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC2"}},
    {{"bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR"}}
  ],
  "bufferViews": [
    {{"buffer": 0, "byteOffset": 0, "byteLength": {pos_len}}},
    {{"buffer": 0, "byteOffset": {uv_offset}, "byteLength": 32}},
    {{"buffer": 0, "byteOffset": {idx_offset}, "byteLength": 12}}{extra_views}
  ],
  "buffers": [{buffer_obj}]
}}"#
        )
    }

    fn build_glb(json_text: &str, bin: &[u8]) -> Vec<u8> {
        let mut json_chunk = json_text.as_bytes().to_vec();
        while !json_chunk.len().is_multiple_of(4) {
            json_chunk.push(b' ');
        }
        let mut bin_chunk = bin.to_vec();
        while !bin_chunk.len().is_multiple_of(4) {
            bin_chunk.push(0);
        }
        let total_len = 12 + 8 + json_chunk.len() + 8 + bin_chunk.len();
        let mut out = Vec::with_capacity(total_len);
        out.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total_len as u32).to_le_bytes());
        out.extend_from_slice(&(json_chunk.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        out.extend_from_slice(&json_chunk);
        out.extend_from_slice(&(bin_chunk.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        out.extend_from_slice(&bin_chunk);
        out
    }

    fn scene_of(parts: Vec<ModelPart>) -> Scene {
        Scene {
            camera: Camera { position: Vec3::new(0.0, 0.0, 2.5), ..Camera::default() },
            environment: Environment::None,
            tone_mapping: crate::scene::ToneMapping::Linear,
            lights: vec![Light { kind: LightKind::Ambient, intensity: 1.0, ..Light::default() }],
            antialias: 1,
            objects: parts
                .into_iter()
                .map(|part| Object::Mesh { mesh: part.mesh, matrix: part.matrix, material: part.material })
                .collect(),
            ..Scene::default()
        }
    }

    fn render_parts(parts: Vec<ModelPart>) -> crate::render::Image {
        render::render(&scene_of(parts), 64, 64, 1).expect("renders")
    }

    fn at(image: &crate::render::Image, x: u32, y: u32) -> [u8; 4] {
        let off = ((y * image.width + x) * 4) as usize;
        image.rgba[off..off + 4].try_into().expect("pixel")
    }

    #[test]
    fn gltf_loads_and_renders_data_uri_png_and_jpeg_textures() -> Result<()> {
        let b64 = |data: &[u8]| base64::engine::general_purpose::STANDARD.encode(data);
        let (geom_bytes, uv_offset, idx_offset, pos_len) = quad_bin();
        let buf_uri = format!("data:application/octet-stream;base64,{}", b64(&geom_bytes));

        let png = png_bytes(1, 2, &[255, 0, 0, 255, 0, 0, 255, 255]);
        let png_uri = format!("data:image/png;base64,{}", b64(&png));
        let png_img = format!(r#"{{"uri":"{png_uri}"}}"#);
        let gltf_png = build_gltf_json(
            geom_bytes.len(),
            Some(&buf_uri),
            uv_offset,
            idx_offset,
            pos_len,
            &png_img,
            "",
            TEXTURED_MATERIAL,
        );
        let parts = load(gltf_png.as_bytes())?;
        let texture = parts[0].material.texture.as_ref().expect("png texture loaded");
        assert_eq!(texture.wrap_u, TextureWrap::ClampToEdge);
        assert_eq!(texture.filter, TextureFilter::Nearest);
        let img = render_parts(parts);
        let top = at(&img, 32, 20);
        let bottom = at(&img, 32, 44);
        assert!(top[0] > 200 && top[2] < 20, "top half shows red texel: {top:?}");
        assert!(bottom[2] > 200 && bottom[0] < 20, "bottom half shows blue texel: {bottom:?}");

        let jpg = jpeg_bytes(1, 2, vec![0, 255, 0, 0, 0, 255]);
        let jpg_uri = format!("data:image/jpeg;base64,{}", b64(&jpg));
        let jpg_img = format!(r#"{{"uri":"{jpg_uri}"}}"#);
        let gltf_jpg = build_gltf_json(
            geom_bytes.len(),
            Some(&buf_uri),
            uv_offset,
            idx_offset,
            pos_len,
            &jpg_img,
            "",
            TEXTURED_MATERIAL,
        );
        let img_jpg = render_parts(load(gltf_jpg.as_bytes())?);
        let top_g = at(&img_jpg, 32, 20);
        let bottom_b = at(&img_jpg, 32, 44);
        assert!(top_g[1] > 180 && top_g[0] < 40, "top half shows green JPEG texel: {top_g:?}");
        assert!(bottom_b[2] > 180 && bottom_b[0] < 40, "bottom half shows blue JPEG texel: {bottom_b:?}");
        Ok(())
    }

    #[test]
    fn glb_loads_and_renders_buffer_view_embedded_texture() -> Result<()> {
        let (mut bin, uv_offset, idx_offset, pos_len) = quad_bin();
        let img_offset = bin.len();
        let png = png_bytes(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]);
        let img_len = png.len();
        bin.extend_from_slice(&png);
        let extra = format!(r#", {{"buffer": 0, "byteOffset": {img_offset}, "byteLength": {img_len}}}"#);
        let json = build_gltf_json(
            bin.len(),
            None,
            uv_offset,
            idx_offset,
            pos_len,
            r#"{"bufferView":3,"mimeType":"image/png"}"#,
            &extra,
            TEXTURED_MATERIAL,
        );
        let glb = build_glb(&json, &bin);
        let parts = load(&glb)?;
        let img = render_parts(parts);
        let left = at(&img, 20, 32);
        let right = at(&img, 44, 32);
        assert!(left[0] > 200 && left[1] < 20, "left half red from GLB bufferView: {left:?}");
        assert!(right[1] > 200 && right[0] < 20, "right half green from GLB bufferView: {right:?}");
        Ok(())
    }

    struct ScopedTempDir(PathBuf);

    impl Drop for ScopedTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn external_texture_uri_loads_relative_to_model_path() -> Result<()> {
        let unique = format!(
            "supermotion-3d-gltf-{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("time").as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(dir.join("textures")).expect("create dir");
        let _guard = ScopedTempDir(dir.clone());

        let (geom_bytes, uv_offset, idx_offset, pos_len) = quad_bin();
        std::fs::write(dir.join("quad.bin"), &geom_bytes).expect("write bin");
        let png = png_bytes(1, 2, &[0, 0, 255, 255, 255, 255, 0, 255]);
        std::fs::write(dir.join("textures/albedo.png"), &png).expect("write png");

        let gltf = build_gltf_json(
            geom_bytes.len(),
            Some("quad.bin"),
            uv_offset,
            idx_offset,
            pos_len,
            r#"{"uri":"textures/albedo.png"}"#,
            "",
            TEXTURED_MATERIAL,
        );
        let model_path = dir.join("quad.gltf");
        std::fs::write(&model_path, gltf.as_bytes()).expect("write gltf");

        assert!(load(&std::fs::read(&model_path).expect("read")).is_err());

        let parts = load_from_path(&model_path)?;
        let img = render_parts(parts);
        let top = at(&img, 32, 20);
        let bottom = at(&img, 32, 44);
        assert!(top[2] > 200 && top[0] < 20, "external blue top: {top:?}");
        assert!(bottom[0] > 200 && bottom[1] > 200 && bottom[2] < 20, "external yellow bottom: {bottom:?}");
        Ok(())
    }

    #[test]
    fn gltf_transmission_ior_volume_and_clearcoat_extensions_map_to_the_material() -> Result<()> {
        let (bin, uv_offset, idx_offset, pos_len) = quad_bin();
        let glass = r#"{"name":"BakuGlass","doubleSided":true,"pbrMetallicRoughness":{"baseColorFactor":[0.92,0.96,1.0,1.0],"metallicFactor":0,"roughnessFactor":0.04},"extensions":{"KHR_materials_transmission":{"transmissionFactor":0.55},"KHR_materials_ior":{"ior":1.52},"KHR_materials_volume":{"thicknessFactor":0.4,"attenuationColor":[0.2,0.9,0.5],"attenuationDistance":0.8},"KHR_materials_clearcoat":{"clearcoatFactor":0.6,"clearcoatRoughnessFactor":0.03}}}"#;
        let json = build_gltf_json(bin.len(), None, uv_offset, idx_offset, pos_len, "", "", glass);
        let parts = load(&build_glb(&json, &bin))?;
        let material = &parts[0].material;
        assert_eq!(material.alpha_mode, AlphaMode::Opaque, "transmission does not touch the glTF alpha mode");
        assert!((material.transmission - 0.55).abs() < 1e-6, "transmissionFactor: {}", material.transmission);
        assert!((material.ior - 1.52).abs() < 1e-6, "KHR_materials_ior: {}", material.ior);
        assert!((material.thickness - 0.4).abs() < 1e-6, "thicknessFactor: {}", material.thickness);
        assert!((material.attenuation_color - Vec3::new(0.2, 0.9, 0.5)).length() < 1e-6, "attenuationColor");
        assert!((material.attenuation_distance - 0.8).abs() < 1e-6, "attenuationDistance");
        assert!(
            (material.color.truncate() - Vec3::new(0.92, 0.96, 1.0)).length() < 1e-6,
            "the base colour is kept as the transmission tint: {:?}",
            material.color
        );
        assert_eq!(material.color.w, 1.0, "the base alpha is kept");
        assert!(material.is_transparent(), "a transmissive surface draws after the opaques it refracts");
        assert!((material.clearcoat - 0.6).abs() < 1e-6, "clearcoatFactor: {}", material.clearcoat);
        assert!(
            (material.clearcoat_roughness - 0.03).abs() < 1e-6,
            "clearcoatRoughnessFactor: {}",
            material.clearcoat_roughness
        );
        assert_eq!(material.metalness, 0.0);
        assert!(material.double_sided);
        let mut scene = scene_of(parts);
        scene.background = Some(Vec4::new(0.0, 0.0, 1.0, 1.0));
        let img = render::render(&scene, 64, 64, 1).expect("renders");
        let centre = at(&img, 32, 20);
        assert_eq!(centre[3], 255, "the backdrop shows through the glass at full alpha: {centre:?}");
        assert!(
            centre[0] > 150 && centre[2] < 250,
            "the glass body is opaque and its volume tints the backdrop: {centre:?}"
        );

        let plain = r#"{"pbrMetallicRoughness":{"baseColorFactor":[1,1,1,1]},"extensions":{}}"#;
        let json = build_gltf_json(bin.len(), None, uv_offset, idx_offset, pos_len, "", "", plain);
        let material = &load(&build_glb(&json, &bin))?[0].material;
        assert_eq!((material.transmission, material.ior, material.thickness), (0.0, 1.5, 0.0), "defaults");
        assert_eq!(material.attenuation_color, Vec3::ONE);
        assert!(material.attenuation_distance.is_infinite());
        Ok(())
    }

    #[test]
    fn an_out_of_range_gltf_ior_fails_the_load_naming_the_material() -> Result<()> {
        let (bin, uv_offset, idx_offset, pos_len) = quad_bin();
        let glass = r#"{"name":"BakuGlass","pbrMetallicRoughness":{"baseColorFactor":[1,1,1,1]},"extensions":{"KHR_materials_transmission":{"transmissionFactor":1},"KHR_materials_ior":{"ior":0.7}}}"#;
        let json = build_gltf_json(bin.len(), None, uv_offset, idx_offset, pos_len, "", "", glass);
        let message = match load(&build_glb(&json, &bin)) {
            Err(error) => error.message().to_owned(),
            Ok(_) => panic!("ior 0.7 loads"),
        };
        assert!(message.contains("BakuGlass") && message.contains("ior") && message.contains("0.7"), "{message}");
        Ok(())
    }

    #[test]
    fn gltf_emissive_strength_and_unlit_extensions_map_to_material() -> Result<()> {
        let (bin, uv_offset, idx_offset, pos_len) = quad_bin();
        let neon = r#"{"name":"Neon","emissiveFactor":[0.5,1.0,0.2],"extensions":{"KHR_materials_emissive_strength":{"emissiveStrength":4.0},"KHR_materials_unlit":{}}}"#;
        let json = build_gltf_json(bin.len(), None, uv_offset, idx_offset, pos_len, "", "", neon);
        let parts = load(&build_glb(&json, &bin))?;
        let material = &parts[0].material;
        assert!(material.unlit, "KHR_materials_unlit maps to unlit");
        assert!((material.emissive - Vec3::new(2.0, 4.0, 0.8)).length() < 1e-6, "emissiveStrength scales emissive");
        Ok(())
    }

    #[test]
    fn gltf_texture_transform_applies_independently_across_shared_images() -> Result<()> {
        let mut bin = Bin::new();
        let png = png_bytes(2, 2, &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255]);
        let img_view = bin.views.len();
        bin.views.push(json!({"buffer": 0, "byteOffset": bin.bytes.len(), "byteLength": png.len()}));
        bin.bytes.extend_from_slice(&png);
        let uvs = bin.f32("VEC2", &[0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]);
        let quad_left = quad_primitive(
            &mut bin,
            &[-2.0, 0.5, 0.0, -1.0, 0.5, 0.0, -1.0, -0.5, 0.0, -2.0, -0.5, 0.0],
            &[("TEXCOORD_0", uvs)],
        );
        let mut quad_right = quad_primitive(
            &mut bin,
            &[-0.5, 0.5, 0.0, 0.5, 0.5, 0.0, 0.5, -0.5, 0.0, -0.5, -0.5, 0.0],
            &[("TEXCOORD_0", uvs)],
        );
        quad_right["material"] = json!(1);
        let mut quad_default = quad_primitive(
            &mut bin,
            &[1.0, 0.5, 0.0, 2.0, 0.5, 0.0, 2.0, -0.5, 0.0, 1.0, -0.5, 0.0],
            &[("TEXCOORD_0", uvs)],
        );
        quad_default["material"] = json!(2);
        let mut quad_copy = quad_primitive(
            &mut bin,
            &[-2.0, -1.0, 0.0, -1.0, -1.0, 0.0, -1.0, -2.0, 0.0, -2.0, -2.0, 0.0],
            &[("TEXCOORD_0", uvs)],
        );
        quad_copy["material"] = json!(3);
        let xform_left = json!({"KHR_texture_transform": {"offset": [0.5, 0.0], "scale": [1.0, 1.0], "rotation": 0.0}});
        let xform_emissive =
            json!({"KHR_texture_transform": {"offset": [0.25, 0.5], "scale": [2.0, 3.0], "rotation": 0.25}});
        let xform_normal =
            json!({"KHR_texture_transform": {"offset": [0.1, 0.2], "scale": [0.5, 0.5], "rotation": -0.5}});
        let xform_mr = json!({"KHR_texture_transform": {"offset": [0.0, 0.25], "scale": [4.0, 2.0], "rotation": 1.0}});
        let xform_ao = json!({"KHR_texture_transform": {"offset": [0.75, 0.25], "scale": [1.5, 0.5], "rotation": 0.5}});
        let xform_right = json!({"KHR_texture_transform": {"offset": [0.0, 0.0], "scale": [2.0, 2.0], "rotation": std::f32::consts::FRAC_PI_2}});
        let glb = bin.glb(json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [quad_left, quad_right, quad_default, quad_copy]}],
            "images": [{"bufferView": img_view, "mimeType": "image/png"}],
            "samplers": [
                {"wrapS": 10497, "wrapT": 10497, "magFilter": 9728},
                {"wrapS": 33071, "wrapT": 33071, "magFilter": 9728}
            ],
            "textures": [
                {"source": 0, "sampler": 0},
                {"source": 0, "sampler": 1}
            ],
            "materials": [
                {
                    "name": "Left",
                    "doubleSided": true,
                    "pbrMetallicRoughness": {
                        "baseColorTexture": {"index": 0, "extensions": xform_left},
                        "metallicRoughnessTexture": {"index": 0, "extensions": xform_mr},
                        "metallicFactor": 0.0,
                        "roughnessFactor": 1.0
                    },
                    "emissiveTexture": {"index": 0, "extensions": xform_emissive},
                    "normalTexture": {"index": 0, "extensions": xform_normal},
                    "occlusionTexture": {"index": 0, "extensions": xform_ao}
                },
                {
                    "name": "Right",
                    "doubleSided": true,
                    "pbrMetallicRoughness": {
                        "baseColorTexture": {"index": 1, "extensions": xform_right},
                        "metallicFactor": 0.0,
                        "roughnessFactor": 1.0
                    }
                },
                {
                    "name": "Default",
                    "doubleSided": true,
                    "pbrMetallicRoughness": {
                        "baseColorTexture": {"index": 0},
                        "metallicFactor": 0.0,
                        "roughnessFactor": 1.0
                    }
                },
                {
                    "name": "LeftCopy",
                    "doubleSided": true,
                    "pbrMetallicRoughness": {
                        "baseColorTexture": {"index": 0, "extensions": xform_left},
                        "metallicFactor": 0.0,
                        "roughnessFactor": 1.0
                    }
                }
            ]
        }));
        let parts = load(&glb)?;
        let left_mat = &parts[0].material;
        let right_mat = &parts[1].material;
        let default_mat = &parts[2].material;
        let copy_mat = &parts[3].material;
        let left = left_mat.texture.as_ref().expect("left baseColor");
        let right = right_mat.texture.as_ref().expect("right baseColor");
        let default = default_mat.texture.as_ref().expect("default baseColor");
        let copy = copy_mat.texture.as_ref().expect("copy baseColor");
        assert!(!Arc::ptr_eq(left, right), "distinct transforms do not share an Arc<Texture>");
        assert!(!Arc::ptr_eq(left, default), "transformed and identity textures do not share an Arc<Texture>");
        assert!(Arc::ptr_eq(left, copy), "identical sampler and transform reuse the cached Arc<Texture>");
        assert_eq!(left.offset, Vec2::new(0.5, 0.0));
        assert_eq!(left.repeat, Vec2::ONE);
        assert_eq!(left.rotation, 0.0);
        assert_eq!(left.wrap_u, TextureWrap::Repeat);
        assert_eq!(right.offset, Vec2::ZERO);
        assert_eq!(right.repeat, Vec2::new(2.0, 2.0));
        assert!((right.rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert_eq!(right.wrap_u, TextureWrap::ClampToEdge);
        assert_eq!(right.wrap_v, TextureWrap::ClampToEdge);
        assert_eq!(default.offset, Vec2::ZERO);
        assert_eq!(default.repeat, Vec2::ONE);
        assert_eq!(default.rotation, 0.0);

        let em = left_mat.emissive_map.as_ref().expect("emissive");
        assert_eq!((em.offset, em.repeat, em.rotation), (Vec2::new(0.25, 0.5), Vec2::new(2.0, 3.0), 0.25));
        let nm = left_mat.normal_map.as_ref().expect("normal");
        assert_eq!((nm.offset, nm.repeat, nm.rotation), (Vec2::new(0.1, 0.2), Vec2::new(0.5, 0.5), -0.5));
        let mr = left_mat.roughness_map.as_ref().expect("metallicRoughness");
        assert_eq!((mr.offset, mr.repeat, mr.rotation), (Vec2::new(0.0, 0.25), Vec2::new(4.0, 2.0), 1.0));
        let ao = left_mat.ao_map.as_ref().expect("occlusion");
        assert_eq!((ao.offset, ao.repeat, ao.rotation), (Vec2::new(0.75, 0.25), Vec2::new(1.5, 0.5), 0.5));

        let shifted_quad = build_glb(
            &build_gltf_json(
                {
                    let (mut b, _, _, _) = quad_bin();
                    b.extend_from_slice(&png);
                    b.len()
                },
                None,
                quad_bin().1,
                quad_bin().2,
                quad_bin().3,
                r#"{"bufferView":3,"mimeType":"image/png"}"#,
                &format!(r#",{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#, quad_bin().0.len(), png.len()),
                r#"{"doubleSided":true,"pbrMetallicRoughness":{"baseColorTexture":{"index":0,"extensions":{"KHR_texture_transform":{"offset":[0.5,0.0],"scale":[1.0,1.0],"rotation":0.0}}},"metallicFactor":0,"roughnessFactor":1}}"#,
            )
            .replace("33071", "10497"),
            &{
                let (mut b, _, _, _) = quad_bin();
                b.extend_from_slice(&png);
                b
            },
        );
        let shifted_img = render_parts(load(&shifted_quad)?);
        let top_left = at(&shifted_img, 20, 20);
        let top_right = at(&shifted_img, 44, 20);
        assert!(top_left[1] > 200 && top_left[0] < 20, "offset 0.5 shifts top-left to green: {top_left:?}");
        assert!(top_right[0] > 200 && top_right[1] < 20, "offset 0.5 wraps top-right to red: {top_right:?}");

        let rotated_quad = build_glb(
            &build_gltf_json(
                {
                    let (mut b, _, _, _) = quad_bin();
                    b.extend_from_slice(&png);
                    b.len()
                },
                None,
                quad_bin().1,
                quad_bin().2,
                quad_bin().3,
                r#"{"bufferView":3,"mimeType":"image/png"}"#,
                &format!(r#",{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#, quad_bin().0.len(), png.len()),
                &format!(
                    r#"{{"doubleSided":true,"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0,"extensions":{{"KHR_texture_transform":{{"rotation":{}}}}}}},"metallicFactor":0,"roughnessFactor":1}}}}"#,
                    std::f32::consts::FRAC_PI_2
                ),
            )
            .replace("33071", "10497"),
            &{
                let (mut b, _, _, _) = quad_bin();
                b.extend_from_slice(&png);
                b
            },
        );
        let rot_img = render_parts(load(&rotated_quad)?);
        let rot_tl = at(&rot_img, 20, 20);
        let rot_bl = at(&rot_img, 20, 44);
        assert!(rot_tl[1] > 200 && rot_tl[0] < 20, "rotation pi/2 hits green at top-left: {rot_tl:?}");
        assert!(rot_bl[0] > 200 && rot_bl[1] < 20, "rotation pi/2 hits red at bottom-left: {rot_bl:?}");
        Ok(())
    }

    #[test]
    fn gltf_sheen_anisotropy_and_iridescence_extensions_map_to_material() -> Result<()> {
        let (bin, uv_offset, idx_offset, pos_len) = quad_bin();
        let load_mat = |mat_json: &Value| -> Result<Material> {
            let json = build_gltf_json(bin.len(), None, uv_offset, idx_offset, pos_len, "", "", &mat_json.to_string());
            Ok(load(&build_glb(&json, &bin))?[0].material.clone())
        };

        let full = load_mat(&json!({
            "name": "DesignerFabric",
            "extensions": {
                "KHR_materials_sheen": {
                    "sheenColorFactor": [0.8, 0.4, 0.2],
                    "sheenRoughnessFactor": 0.35
                },
                "KHR_materials_anisotropy": {
                    "anisotropyStrength": 0.7,
                    "anisotropyRotation": 0.6
                },
                "KHR_materials_iridescence": {
                    "iridescenceFactor": 0.9,
                    "iridescenceIor": 1.8,
                    "iridescenceThicknessMaximum": 520.0
                }
            }
        }))?;
        assert_eq!(full.sheen, 1.0);
        assert!((full.sheen_color - Vec3::new(0.8, 0.4, 0.2)).length() < 1e-6);
        assert!((full.sheen_roughness - 0.35).abs() < 1e-6);
        assert!((full.anisotropy - 0.7).abs() < 1e-6);
        assert!((full.anisotropy_rotation - 0.6).abs() < 1e-6);
        assert!((full.iridescence - 0.9).abs() < 1e-6);
        assert!((full.iridescence_ior - 1.8).abs() < 1e-6);
        assert!((full.iridescence_thickness - 520.0).abs() < 1e-6);

        let empty_exts = load_mat(&json!({
            "name": "Defaults",
            "extensions": {
                "KHR_materials_sheen": {},
                "KHR_materials_anisotropy": {},
                "KHR_materials_iridescence": {}
            }
        }))?;
        assert_eq!(empty_exts.sheen, 0.0);
        assert_eq!(empty_exts.sheen_color, Vec3::ZERO);
        assert_eq!(empty_exts.sheen_roughness, 0.0);
        assert_eq!(empty_exts.anisotropy, 0.0);
        assert_eq!(empty_exts.anisotropy_rotation, 0.0);
        assert_eq!(empty_exts.iridescence, 0.0);
        assert!((empty_exts.iridescence_ior - 1.3).abs() < 1e-6);
        assert!((empty_exts.iridescence_thickness - 400.0).abs() < 1e-6);

        let hdr_sheen = load_mat(&json!({
            "name": "HdrSheen",
            "extensions": {
                "KHR_materials_sheen": {"sheenColorFactor": [1.5, 0.5, 0.0]}
            }
        }))?;
        assert_eq!(hdr_sheen.sheen, 1.0);
        assert!((hdr_sheen.sheen_color - Vec3::new(1.5, 0.5, 0.0)).length() < 1e-6);

        let zero_sheen = load_mat(&json!({
            "name": "ZeroSheen",
            "extensions": {
                "KHR_materials_sheen": {"sheenColorFactor": [0.0, 0.0, 0.0], "sheenRoughnessFactor": 0.8}
            }
        }))?;
        assert_eq!(zero_sheen.sheen, 0.0);
        assert_eq!(zero_sheen.sheen_color, Vec3::ZERO);
        assert!((zero_sheen.sheen_roughness - 0.8).abs() < 1e-6);

        let plain = load_mat(&json!({"pbrMetallicRoughness": {"baseColorFactor": [1, 1, 1, 1]}}))?;
        let def = Material::default();
        assert_eq!(
            (plain.sheen, plain.sheen_color, plain.sheen_roughness),
            (def.sheen, def.sheen_color, def.sheen_roughness)
        );
        assert_eq!((plain.anisotropy, plain.anisotropy_rotation), (def.anisotropy, def.anisotropy_rotation));
        assert_eq!(
            (plain.iridescence, plain.iridescence_ior, plain.iridescence_thickness),
            (def.iridescence, def.iridescence_ior, def.iridescence_thickness)
        );
        Ok(())
    }

    #[test]
    fn invalid_gltf_material_and_texture_extensions_fail_naming_the_material() -> Result<()> {
        let (mut bin, uv_offset, idx_offset, pos_len) = quad_bin();
        let png = png_bytes(1, 1, &[255, 255, 255, 255]);
        let img_offset = bin.len();
        bin.extend_from_slice(&png);
        let img_view = format!(r#",{{"buffer":0,"byteOffset":{img_offset},"byteLength":{}}}"#, png.len());
        let load_err = |mat_json: Value| -> String {
            let json = build_gltf_json(
                bin.len(),
                None,
                uv_offset,
                idx_offset,
                pos_len,
                r#"{"bufferView":3,"mimeType":"image/png"}"#,
                &img_view,
                &mat_json.to_string(),
            );
            error_of(load(&build_glb(&json, &bin)))
        };

        let cases = [
            (
                json!({"name": "BadTexObj", "pbrMetallicRoughness": {"baseColorTexture": {"index": 0, "extensions": {"KHR_texture_transform": 42}}}}),
                "BadTexObj",
                "KHR_texture_transform",
            ),
            (
                json!({"name": "BadOffsetLen", "pbrMetallicRoughness": {"baseColorTexture": {"index": 0, "extensions": {"KHR_texture_transform": {"offset": [0.1, 0.2, 0.3]}}}}}),
                "BadOffsetLen",
                "offset",
            ),
            (
                json!({"name": "BadScaleInf", "normalTexture": {"index": 0, "extensions": {"KHR_texture_transform": {"scale": [1e39, 1.0]}}}}),
                "BadScaleInf",
                "scale",
            ),
            (
                json!({"name": "BadRotType", "emissiveTexture": {"index": 0, "extensions": {"KHR_texture_transform": {"rotation": "half"}}}}),
                "BadRotType",
                "rotation",
            ),
            (
                json!({"name": "BadRotInf", "occlusionTexture": {"index": 0, "extensions": {"KHR_texture_transform": {"rotation": 1e39}}}}),
                "BadRotInf",
                "rotation",
            ),
            (
                json!({"name": "BadMrOffset", "pbrMetallicRoughness": {"metallicRoughnessTexture": {"index": 0, "extensions": {"KHR_texture_transform": {"offset": [0.5]}}}}}),
                "BadMrOffset",
                "offset",
            ),
            (
                json!({"name": "BadSheenObj", "extensions": {"KHR_materials_sheen": []}}),
                "BadSheenObj",
                "KHR_materials_sheen",
            ),
            (
                json!({"name": "BadSheenLen", "extensions": {"KHR_materials_sheen": {"sheenColorFactor": [0.5, 0.2]}}}),
                "BadSheenLen",
                "sheenColorFactor",
            ),
            (
                json!({"name": "BadSheenNeg", "extensions": {"KHR_materials_sheen": {"sheenColorFactor": [-0.1, 0.0, 0.0]}}}),
                "BadSheenNeg",
                "sheenColor",
            ),
            (
                json!({"name": "BadSheenInf", "extensions": {"KHR_materials_sheen": {"sheenColorFactor": [1e39, 0.0, 0.0]}}}),
                "BadSheenInf",
                "sheenColorFactor",
            ),
            (
                json!({"name": "BadSheenRough", "extensions": {"KHR_materials_sheen": {"sheenRoughnessFactor": 1.2}}}),
                "BadSheenRough",
                "sheenRoughness",
            ),
            (
                json!({"name": "BadSheenRoughInf", "extensions": {"KHR_materials_sheen": {"sheenRoughnessFactor": -1e39}}}),
                "BadSheenRoughInf",
                "sheenRoughnessFactor",
            ),
            (
                json!({"name": "BadAnisoObj", "extensions": {"KHR_materials_anisotropy": null}}),
                "BadAnisoObj",
                "KHR_materials_anisotropy",
            ),
            (
                json!({"name": "BadAnisoStr", "extensions": {"KHR_materials_anisotropy": {"anisotropyStrength": 1.5}}}),
                "BadAnisoStr",
                "anisotropy",
            ),
            (
                json!({"name": "BadAnisoNeg", "extensions": {"KHR_materials_anisotropy": {"anisotropyStrength": -0.2}}}),
                "BadAnisoNeg",
                "anisotropy",
            ),
            (
                json!({"name": "BadAnisoRot", "extensions": {"KHR_materials_anisotropy": {"anisotropyRotation": 1e39}}}),
                "BadAnisoRot",
                "anisotropyRotation",
            ),
            (
                json!({"name": "BadIridObj", "extensions": {"KHR_materials_iridescence": true}}),
                "BadIridObj",
                "KHR_materials_iridescence",
            ),
            (
                json!({"name": "BadIridFactor", "extensions": {"KHR_materials_iridescence": {"iridescenceFactor": 1.1}}}),
                "BadIridFactor",
                "iridescence",
            ),
            (
                json!({"name": "BadIridIorLow", "extensions": {"KHR_materials_iridescence": {"iridescenceIor": 0.9}}}),
                "BadIridIorLow",
                "iridescenceIor",
            ),
            (
                json!({"name": "BadIridIorHigh", "extensions": {"KHR_materials_iridescence": {"iridescenceIor": 2.8}}}),
                "BadIridIorHigh",
                "iridescenceIor",
            ),
            (
                json!({"name": "BadIridThickNeg", "extensions": {"KHR_materials_iridescence": {"iridescenceThicknessMaximum": -10.0}}}),
                "BadIridThickNeg",
                "iridescenceThickness",
            ),
            (
                json!({"name": "BadIridThickHigh", "extensions": {"KHR_materials_iridescence": {"iridescenceThicknessMaximum": 1500.0}}}),
                "BadIridThickHigh",
                "iridescenceThickness",
            ),
            (
                json!({"name": "BadIridThickInf", "extensions": {"KHR_materials_iridescence": {"iridescenceThicknessMaximum": 1e39}}}),
                "BadIridThickInf",
                "iridescenceThicknessMaximum",
            ),
        ];
        for (mat_json, mat_name, field) in cases {
            let message = load_err(mat_json);
            assert!(
                message.contains(mat_name) && message.contains(field),
                "expected {mat_name} and {field} in: {message}"
            );
        }
        Ok(())
    }

    fn extended_materials_scene(with_extensions: bool) -> Result<Scene> {
        let mut bin = Bin::new();
        let png = png_bytes(2, 2, &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255]);
        let img_view = bin.views.len();
        bin.views.push(json!({"buffer": 0, "byteOffset": bin.bytes.len(), "byteLength": png.len()}));
        bin.bytes.extend_from_slice(&png);
        let uvs = bin.f32("VEC2", &[0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]);
        let normals = bin.f32("VEC3", &QUAD_NORMALS);
        let mut p0 = quad_primitive(
            &mut bin,
            &[-1.8, 0.5, 0.0, -0.9, 0.5, 0.0, -0.9, -0.5, 0.0, -1.8, -0.5, 0.0],
            &[("NORMAL", normals), ("TEXCOORD_0", uvs)],
        );
        p0["material"] = json!(0);
        let mut p1 = quad_primitive(
            &mut bin,
            &[-0.8, 0.5, 0.0, 0.0, 0.5, 0.0, 0.0, -0.5, 0.0, -0.8, -0.5, 0.0],
            &[("NORMAL", normals)],
        );
        p1["material"] = json!(1);
        let mut p2 = quad_primitive(
            &mut bin,
            &[0.1, 0.5, 0.0, 0.9, 0.5, 0.0, 0.9, -0.5, 0.0, 0.1, -0.5, 0.0],
            &[("NORMAL", normals)],
        );
        p2["material"] = json!(2);
        let mut p3 = quad_primitive(
            &mut bin,
            &[1.0, 0.5, 0.0, 1.8, 0.5, 0.0, 1.8, -0.5, 0.0, 1.0, -0.5, 0.0],
            &[("NORMAL", normals)],
        );
        p3["material"] = json!(3);
        let materials = if with_extensions {
            json!([
                {
                    "doubleSided": true,
                    "pbrMetallicRoughness": {
                        "baseColorTexture": {
                            "index": 0,
                            "extensions": {"KHR_texture_transform": {"offset": [0.25, 0.0], "scale": [2.0, 2.0], "rotation": std::f32::consts::FRAC_PI_4}}
                        },
                        "metallicFactor": 0.0,
                        "roughnessFactor": 0.8
                    }
                },
                {
                    "doubleSided": true,
                    "pbrMetallicRoughness": {"baseColorFactor": [0.2, 0.2, 0.35, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.8},
                    "extensions": {"KHR_materials_sheen": {"sheenColorFactor": [1.0, 0.85, 0.7], "sheenRoughnessFactor": 0.25}}
                },
                {
                    "doubleSided": true,
                    "pbrMetallicRoughness": {"baseColorFactor": [0.85, 0.85, 0.9, 1.0], "metallicFactor": 1.0, "roughnessFactor": 0.25},
                    "extensions": {"KHR_materials_anisotropy": {"anisotropyStrength": 0.85, "anisotropyRotation": 0.7}}
                },
                {
                    "doubleSided": true,
                    "pbrMetallicRoughness": {"baseColorFactor": [0.8, 0.82, 0.88, 1.0], "metallicFactor": 0.9, "roughnessFactor": 0.2},
                    "extensions": {"KHR_materials_iridescence": {"iridescenceFactor": 1.0, "iridescenceIor": 1.6, "iridescenceThicknessMaximum": 420.0}}
                }
            ])
        } else {
            json!([
                {"doubleSided": true, "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicFactor": 0.0, "roughnessFactor": 0.8}},
                {"doubleSided": true, "pbrMetallicRoughness": {"baseColorFactor": [0.2, 0.2, 0.35, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.8}},
                {"doubleSided": true, "pbrMetallicRoughness": {"baseColorFactor": [0.85, 0.85, 0.9, 1.0], "metallicFactor": 1.0, "roughnessFactor": 0.25}},
                {"doubleSided": true, "pbrMetallicRoughness": {"baseColorFactor": [0.8, 0.82, 0.88, 1.0], "metallicFactor": 0.9, "roughnessFactor": 0.2}}
            ])
        };
        let glb = bin.glb(json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [p0, p1, p2, p3]}],
            "images": [{"bufferView": img_view, "mimeType": "image/png"}],
            "samplers": [{"wrapS": 10497, "wrapT": 10497, "magFilter": 9728}],
            "textures": [{"source": 0, "sampler": 0}],
            "materials": materials
        }));
        let parts = load(&glb)?;
        Ok(Scene {
            camera: Camera { position: Vec3::new(0.0, 0.4, 3.6), ..Camera::default() },
            environment: Environment::Studio,
            lights: vec![
                Light { kind: LightKind::Ambient, intensity: 0.2, ..Light::default() },
                Light {
                    kind: LightKind::Directional,
                    intensity: 2.5,
                    position: Vec3::new(2.0, 2.0, 3.0),
                    ..Light::default()
                },
            ],
            antialias: 1,
            objects: parts
                .into_iter()
                .map(|part| Object::Mesh { mesh: part.mesh, matrix: part.matrix, material: part.material })
                .collect(),
            ..Scene::default()
        })
    }

    #[test]
    fn gltf_material_and_texture_extensions_render_with_cpu_gpu_parity_and_determinism() -> Result<()> {
        let plain = render::render(&extended_materials_scene(false)?, 160, 96, 1)?;
        let scene = extended_materials_scene(true)?;
        let cpu_one = render::render(&scene, 160, 96, 1)?;
        let cpu_four = render::render(&scene, 160, 96, 4)?;
        assert_eq!(cpu_one.rgba, cpu_four.rgba, "extended glTF CPU 1T == 4T");
        assert_ne!(plain.rgba, cpu_one.rgba, "extensions visibly change the rendered image");
        #[cfg(feature = "gpu")]
        if let Some((device, queue)) = crate::graphics_card::device() {
            let gpu = crate::gpu::render_gpu(&device, &queue, &scene, 160, 96)?.read(&device, &queue)?;
            let db = psnr(&cpu_one.rgba, &gpu.rgba);
            assert!(db >= 35.0, "extended glTF GPU matches CPU: {db:.2} dB");
            let renderer = Arc::new(crate::gpu::GpuRenderer::new(&device, &queue)?);
            let paint = |renderer: &crate::gpu::GpuRenderer| {
                let image = renderer.encode_and_submit(&scene, 160, 96).expect("encodes");
                blake3::hash(&image.read(&device, &queue).expect("readback").rgba)
            };
            let one = paint(&renderer);
            let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..4)
                    .map(|_| {
                        let renderer = renderer.clone();
                        scope.spawn(move || paint(&renderer))
                    })
                    .collect();
                handles.into_iter().map(|handle| handle.join().expect("thread")).collect()
            });
            assert!(hashes.iter().all(|hash| *hash == one), "extended glTF GPU 1T == 4T");
        }
        Ok(())
    }

    #[test]
    fn gltf_pbr_textures_load_with_correct_color_space_and_metalness_packing() -> Result<()> {
        let (mut bin, uv_offset, idx_offset, pos_len) = quad_bin();
        let png = png_bytes(1, 1, &[128, 128, 255, 255]);
        let img_offset = bin.len();
        bin.extend_from_slice(&png);
        let img_view = format!(r#",{{"buffer":0,"byteOffset":{img_offset},"byteLength":{}}}"#, png.len());
        let mat = r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0},"metallicRoughnessTexture":{"index":0}},"normalTexture":{"index":0},"emissiveTexture":{"index":0},"occlusionTexture":{"index":0}}"#;
        let json = build_gltf_json(
            bin.len(),
            None,
            uv_offset,
            idx_offset,
            pos_len,
            r#"{"bufferView":3,"mimeType":"image/png"}"#,
            &img_view,
            mat,
        );
        let parts = load(&build_glb(&json, &bin))?;
        let material = &parts[0].material;
        assert!(material.texture.as_ref().is_some_and(|t| !t.linear), "baseColorTexture is sRGB");
        assert!(material.emissive_map.as_ref().is_some_and(|t| !t.linear), "emissiveTexture is sRGB");
        assert!(material.roughness_map.as_ref().is_some_and(|t| t.linear), "metallicRoughnessTexture is linear");
        assert!(material.metalness_from_roughness, "glTF metallicRoughnessTexture enables G/B unpacking");
        assert!(material.normal_map.as_ref().is_some_and(|t| t.linear), "normalTexture is linear");
        assert!(material.ao_map.as_ref().is_some_and(|t| t.linear), "occlusionTexture is linear");
        Ok(())
    }

    struct Bin {
        bytes: Vec<u8>,
        views: Vec<Value>,
        accessors: Vec<Value>,
    }

    impl Bin {
        fn new() -> Self {
            Self { bytes: Vec::new(), views: Vec::new(), accessors: Vec::new() }
        }

        fn push(&mut self, component_type: u64, kind: &str, count: usize, raw: &[u8]) -> usize {
            while !self.bytes.len().is_multiple_of(4) {
                self.bytes.push(0);
            }
            self.views.push(json!({"buffer": 0, "byteOffset": self.bytes.len(), "byteLength": raw.len()}));
            self.bytes.extend_from_slice(raw);
            self.accessors.push(json!({
                "bufferView": self.views.len() - 1,
                "componentType": component_type,
                "count": count,
                "type": kind
            }));
            self.accessors.len() - 1
        }

        fn f32(&mut self, kind: &str, values: &[f32]) -> usize {
            let components = match kind {
                "SCALAR" => 1,
                "VEC2" => 2,
                "VEC3" => 3,
                "VEC4" => 4,
                "MAT4" => 16,
                _ => unreachable!("a fixture accessor type"),
            };
            let raw: Vec<u8> = values.iter().flat_map(|value| value.to_le_bytes()).collect();
            self.push(5126, kind, values.len() / components, &raw)
        }

        fn positions(&mut self, values: &[f32]) -> usize {
            let accessor = self.f32("VEC3", values);
            let bounds = |pick: fn(f32, f32) -> f32| {
                (0..3)
                    .map(|axis| values.iter().skip(axis).step_by(3).copied().reduce(pick).expect("a position"))
                    .collect::<Vec<f32>>()
            };
            self.accessors[accessor]["min"] = json!(bounds(f32::min));
            self.accessors[accessor]["max"] = json!(bounds(f32::max));
            accessor
        }

        fn u16(&mut self, kind: &str, values: &[u16]) -> usize {
            let components = if kind == "VEC4" { 4 } else { 1 };
            let raw: Vec<u8> = values.iter().flat_map(|value| value.to_le_bytes()).collect();
            self.push(5123, kind, values.len() / components, &raw)
        }

        fn glb(&self, mut document: Value) -> Vec<u8> {
            document["accessors"] = json!(self.accessors);
            document["bufferViews"] = json!(self.views);
            document["buffers"] = json!([{"byteLength": self.bytes.len()}]);
            build_glb(&document.to_string(), &self.bytes)
        }
    }

    const QUAD_POSITIONS: [f32; 12] = [-0.5, 0.5, 0.0, 0.5, 0.5, 0.0, 0.5, -0.5, 0.0, -0.5, -0.5, 0.0];
    fn red_material() -> Value {
        json!({"pbrMetallicRoughness": {"baseColorFactor": [1.0, 0.0, 0.0, 1.0]}})
    }

    fn quad_primitive(bin: &mut Bin, positions: &[f32], extra: &[(&str, usize)]) -> Value {
        let positions = bin.positions(positions);
        let indices = bin.u16("SCALAR", &[0, 2, 1, 0, 3, 2]);
        let mut attributes = json!({"POSITION": positions});
        for (name, accessor) in extra {
            attributes[*name] = json!(accessor);
        }
        json!({"attributes": attributes, "indices": indices, "material": 0, "mode": 4})
    }

    fn quad(bin: &mut Bin, positions: &[f32], extra: &[(&str, usize)]) -> Value {
        json!({"primitives": [quad_primitive(bin, positions, extra)]})
    }

    fn bounce_model(parent_x: f32) -> Vec<u8> {
        let mut bin = Bin::new();
        let three_keys = bin.f32("SCALAR", &[0.0, 1.0, 2.0]);
        let two_keys = bin.f32("SCALAR", &[0.0, 1.0]);
        let translations = bin.f32("VEC3", &[0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0]);
        let (sin, cos) = (45.0f32.to_radians().sin(), 45.0f32.to_radians().cos());
        let rotations = bin.f32("VEC4", &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, sin, cos]);
        let scales = bin.f32("VEC3", &[1.0, 1.0, 1.0, 2.0, 2.0, 2.0]);
        let spline = bin
            .f32("VEC3", &[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
        let mesh = quad(&mut bin, &QUAD_POSITIONS, &[]);
        bin.glb(json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [1]}],
            "nodes": [{"mesh": 0}, {"translation": [parent_x, 0.0, 0.0], "children": [0]}],
            "meshes": [mesh],
            "materials": [red_material()],
            "animations": [
                {
                    "name": "Bounce",
                    "samplers": [
                        {"input": three_keys, "interpolation": "LINEAR", "output": translations},
                        {"input": two_keys, "interpolation": "LINEAR", "output": rotations},
                        {"input": two_keys, "interpolation": "STEP", "output": scales}
                    ],
                    "channels": [
                        {"sampler": 0, "target": {"node": 0, "path": "translation"}},
                        {"sampler": 1, "target": {"node": 0, "path": "rotation"}},
                        {"sampler": 2, "target": {"node": 0, "path": "scale"}}
                    ]
                },
                {
                    "name": "Spline",
                    "samplers": [{"input": two_keys, "interpolation": "CUBICSPLINE", "output": spline}],
                    "channels": [{"sampler": 0, "target": {"node": 0, "path": "translation"}}]
                }
            ]
        }))
    }

    #[test]
    fn node_animation_interpolates_translation_rotation_and_scale_by_name_and_index() -> Result<()> {
        let asset = load_asset(&bounce_model(10.0))?;
        let at = |selector, time| asset.evaluate(Some(selector), time, false).map(|parts| parts[0].matrix);
        let half = at(Selector::Name("Bounce"), 0.5)?;
        assert_eq!(half.transform_point3(Vec3::ZERO), Vec3::new(10.0, 1.0, 0.0), "half way up, under the parent");
        let y = half.transform_vector3(Vec3::Y);
        let diagonal = Vec3::new(-std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2, 0.0);
        assert!((y - diagonal).length() < 1e-5, "half way through a 90° turn about Z: {y}");
        assert!((half.transform_vector3(Vec3::X).length() - 1.0).abs() < 1e-6, "a step scale holds 1 before its key");

        let end = at(Selector::Name("Bounce"), 1.0)?;
        assert_eq!(end.transform_point3(Vec3::ZERO), Vec3::new(10.0, 2.0, 0.0));
        assert!((end.transform_vector3(Vec3::Y).normalize() - -Vec3::X).length() < 1e-5, "90° about Z turns Y onto -X");
        assert!((end.transform_vector3(Vec3::X).length() - 2.0).abs() < 1e-6, "the step scale is 2 at its key");

        assert_eq!(at(Selector::Index(0), 1.5)?, at(Selector::Name("Bounce"), 1.5)?, "index 0 is Bounce");
        assert_eq!(at(Selector::Index(0), -3.0)?, at(Selector::Name("Bounce"), 0.0)?, "before the first key");
        assert_eq!(at(Selector::Index(0), 9.0)?, at(Selector::Name("Bounce"), 2.0)?, "after the last key");
        let rest = asset.evaluate(None, 9.0, true)?;
        assert_eq!(rest[0].matrix, Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0)), "no clip is the rest pose");
        let posed = asset.evaluate(Some(Selector::Index(0)), 0.5, false)?;
        assert!(Arc::ptr_eq(&rest[0].mesh, &posed[0].mesh), "a rigid part keeps its parsed mesh");
        Ok(())
    }

    #[test]
    fn looping_wraps_time_and_clamping_holds_the_end_keys() -> Result<()> {
        let asset = load_asset(&bounce_model(10.0))?;
        let at = |time: f32, looping: bool| {
            asset.evaluate(Some(Selector::Name("Bounce")), time, looping).map(|parts| parts[0].matrix)
        };
        assert_eq!(at(2.5, true)?, at(0.5, true)?, "a looping clip wraps 2.5 s of a 2 s clip to 0.5 s");
        assert_eq!(at(-0.5, true)?, at(1.5, true)?, "a negative time wraps to the end of the loop");
        assert_eq!(at(2.0, true)?, at(0.0, true)?, "the end of the loop is its start");
        assert_eq!(at(2.5, false)?, at(2.0, false)?, "a clamped clip holds its last key");
        assert_eq!(at(-0.5, false)?, at(0.0, false)?, "a clamped clip holds its first key");
        assert_eq!(at(2.5, false)?.transform_point3(Vec3::ZERO), Vec3::new(10.0, 0.0, 0.0));
        assert_eq!(at(1.5, true)?.transform_point3(Vec3::ZERO).y, 1.0);
        assert!(error_of(asset.evaluate(Some(Selector::Name("Bounce")), f32::NAN, true)).contains("finite"));
        Ok(())
    }

    #[test]
    fn rotation_slerp_takes_the_shortest_arc_and_a_cubic_spline_bends_through_its_tangents() -> Result<()> {
        let mut bin = Bin::new();
        let times = bin.f32("SCALAR", &[0.0, 1.0]);
        let (sin, cos) = (85.0f32.to_radians().sin(), 85.0f32.to_radians().cos());
        let turn = bin.f32("VEC4", &[0.0, 0.0, sin, cos, 0.0, 0.0, -sin, cos]);
        let mesh = quad(&mut bin, &QUAD_POSITIONS, &[]);
        let glb = bin.glb(json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [mesh],
            "materials": [red_material()],
            "animations": [{"samplers": [{"input": times, "interpolation": "LINEAR", "output": turn}],
                            "channels": [{"sampler": 0, "target": {"node": 0, "path": "rotation"}}]}]
        }));
        let asset = load_asset(&glb)?;
        let x = asset.evaluate(Some(Selector::Index(0)), 0.5, false)?[0].matrix.transform_vector3(Vec3::X);
        assert!((x - -Vec3::X).length() < 1e-4, "170° to -170° about Z slerps through 180°, not 0°: {x}");

        let asset = load_asset(&bounce_model(0.0))?;
        let by_index = asset.evaluate(Some(Selector::Index(1)), 0.5, false)?;
        let by_name = asset.evaluate(Some(Selector::Name("Spline")), 0.5, false)?;
        assert_eq!(by_index[0].matrix, by_name[0].matrix, "index 1 is the Spline clip");
        let point = by_index[0].matrix.transform_point3(Vec3::ZERO);
        assert!(
            (point.y - 0.875).abs() < 1e-5 && point.x == 0.0,
            "half way: 0.5·(p0 + p1) + span/8·(out0 − in1) = 0.875: {point}"
        );
        let start = asset.evaluate(Some(Selector::Index(1)), 0.0, false)?[0].matrix;
        assert_eq!(start.transform_point3(Vec3::ZERO), Vec3::ZERO, "a spline passes through its keys");
        Ok(())
    }

    const STRIP_POSITIONS: [f32; 12] = [-0.25, 1.0, 0.0, 0.25, 1.0, 0.0, 0.25, 0.0, 0.0, -0.25, 0.0, 0.0];
    const SHIFT_POSITIONS: [f32; 12] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    const X_NORMALS: [f32; 12] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    fn skinned_model(mesh_x: f32, morph: bool, normals: bool) -> Vec<u8> {
        let mut bin = Bin::new();
        let mut attributes = Vec::new();
        if normals {
            attributes.push(("NORMAL", bin.f32("VEC3", &X_NORMALS)));
        }
        let joints = bin.u16("VEC4", &[0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let weights =
            bin.f32("VEC4", &[0.5, 0.5, 0.0, 0.0, 0.5, 0.5, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
        let bind = bin.f32(
            "MAT4",
            &[
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0,
                0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 1.0,
            ],
        );
        let times = bin.f32("SCALAR", &[0.0, 1.0]);
        let (sin, cos) = (22.5f32.to_radians().sin(), 22.5f32.to_radians().cos());
        let swing = bin.f32("VEC4", &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, sin, cos]);
        attributes.extend([("JOINTS_0", joints), ("WEIGHTS_0", weights)]);
        let mut mesh = quad(&mut bin, &STRIP_POSITIONS, &attributes);
        let mut node = json!({"mesh": 0, "skin": 0, "translation": [mesh_x, 0.0, 0.0]});
        if morph {
            mesh["primitives"][0]["targets"] = json!([{"POSITION": bin.positions(&SHIFT_POSITIONS)}]);
            node["weights"] = json!([1.0]);
        }
        bin.glb(json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0, 1]}],
            "nodes": [
                node,
                {"children": [2]},
                {"translation": [0.0, 1.0, 0.0]}
            ],
            "meshes": [mesh],
            "skins": [{"joints": [1, 2], "inverseBindMatrices": bind}],
            "materials": [red_material()],
            "animations": [{"name": "Swing", "samplers": [{"input": times, "interpolation": "LINEAR", "output": swing}],
                            "channels": [{"sampler": 0, "target": {"node": 2, "path": "rotation"}}]}]
        }))
    }

    fn error_of<T>(result: Result<T>) -> String {
        result.err().expect("an error").message().to_owned()
    }

    fn near(a: Vec3, b: Vec3, what: &str) {
        assert!((a - b).length() < 1e-5, "{what}: {a} vs {b}");
    }

    #[test]
    fn skinned_mesh_blends_joint_matrices_for_positions_and_normals() -> Result<()> {
        let asset = load_asset(&skinned_model(10.0, false, true))?;
        let bind = asset.evaluate(Some(Selector::Name("Swing")), 0.0, true)?;
        assert_eq!(
            bind[0].matrix,
            Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0)),
            "a skinned part keeps its node's transform"
        );
        for (posed, source) in bind[0].mesh.positions.iter().zip(STRIP_POSITIONS.as_chunks::<3>().0) {
            near(
                *posed + Vec3::new(10.0, 0.0, 0.0),
                Vec3::from_array(*source),
                "the bind pose leaves every vertex where it was",
            );
        }
        for normal in &bind[0].mesh.normals {
            near(*normal, Vec3::X, "the bind pose leaves every normal where it was");
        }

        let half = asset.evaluate(Some(Selector::Name("Swing")), 0.5, true)?;
        let world =
            |parts: &[ModelPart], vertex: usize| parts[0].matrix.transform_point3(parts[0].mesh.positions[vertex]);
        near(world(&half, 2), Vec3::new(0.25, 0.0, 0.0), "a vertex on joint 0 alone does not move");
        let (sin, cos) = (22.5f32.to_radians().sin(), 22.5f32.to_radians().cos());
        let right = (Vec3::new(0.25, 1.0, 0.0) + Vec3::new(0.25 * cos, 1.0 + 0.25 * sin, 0.0)) * 0.5;
        near(world(&half, 1), right, "a vertex half on each joint takes the average of both");
        let left = (Vec3::new(-0.25, 1.0, 0.0) + Vec3::new(-0.25 * cos, 1.0 - 0.25 * sin, 0.0)) * 0.5;
        near(world(&half, 0), left, "and so does its twin");
        near(half[0].mesh.normals[2], Vec3::X, "a joint 0 normal does not move");
        let (sin, cos) = (11.25f32.to_radians().sin(), 11.25f32.to_radians().cos());
        near(half[0].mesh.normals[1], Vec3::new(cos, sin, 0.0), "a blended normal is renormalized");
        assert_eq!(half[0].mesh.indices, bind[0].mesh.indices);
        assert_eq!(half[0].mesh.triangle_count(), 2);

        let moved = load_asset(&skinned_model(0.0, false, true))?.evaluate(Some(Selector::Index(0)), 0.5, true)?;
        assert_eq!(moved[0].matrix, Mat4::IDENTITY, "without a node transform the part sits at the origin");
        for vertex in 0..4 {
            near(world(&half, vertex), world(&moved, vertex), "the mesh node's transform is ignored for skinning");
        }
        let again = asset.evaluate(Some(Selector::Name("Swing")), 0.5, true)?;
        assert_eq!(
            again[0].mesh.positions, half[0].mesh.positions,
            "an evaluation is a pure function of the clip and time"
        );
        Ok(())
    }

    #[test]
    fn unknown_clips_node_cycles_and_broken_clips_are_errors() -> Result<()> {
        let asset = load_asset(&bounce_model(0.0))?;
        let error = |selector| error_of(asset.evaluate(Some(selector), 0.0, true));
        let message = error(Selector::Name("Nope"));
        assert!(message.contains("\"Nope\"") && message.contains("Bounce, Spline"), "{message}");
        assert!(error(Selector::Index(2)).contains("2 animations, not one at index 2"));

        let mut bin = Bin::new();
        let mesh = quad(&mut bin, &QUAD_POSITIONS, &[]);
        let head = json!({"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "meshes": [mesh], "materials": [red_material()]});
        let mut still = head.clone();
        still["nodes"] = json!([{"mesh": 0}]);
        still["animations"] = json!([]);
        let still = load_asset(&bin.glb(still))?;
        assert!(error_of(still.evaluate(Some(Selector::Index(0)), 0.0, true)).contains("0 animations"));
        assert!(error_of(still.evaluate(Some(Selector::Name("X")), 0.0, true)).contains("no animation named \"X\""));

        let mut cyclic = head.clone();
        cyclic["nodes"] = json!([{"mesh": 0, "children": [1]}, {"children": [0]}]);
        cyclic["animations"] = json!([]);
        let message = error_of(load_asset(&bin.glb(cyclic)));
        assert!(message.contains("cycle"), "{message}");

        let times = bin.f32("SCALAR", &[0.0, 1.0]);
        let one_value = bin.f32("VEC3", &[0.0, 0.0, 0.0]);
        let backwards = bin.f32("SCALAR", &[1.0, 0.0]);
        let values = bin.f32("VEC3", &[0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        for (input, output, expected) in
            [(times, one_value, "1 values where 2 are needed"), (backwards, values, "keyframe times out of order")]
        {
            let mut broken = head.clone();
            broken["nodes"] = json!([{"mesh": 0}]);
            broken["animations"] = json!([{"name": "Bounce",
                "samplers": [{"input": input, "interpolation": "LINEAR", "output": output}],
                "channels": [{"sampler": 0, "target": {"node": 0, "path": "translation"}}]}]);
            let asset = load_asset(&bin.glb(broken))?;
            let message = error_of(asset.evaluate(Some(Selector::Index(0)), 0.0, true));
            assert!(message.contains("Bounce") && message.contains(expected), "{message}");
        }
        Ok(())
    }

    const QUAD_NORMALS: [f32; 12] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
    const TALL_POSITIONS: [f32; 12] = [0.0, 0.5, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    const TALL_NORMALS: [f32; 12] = [0.6, 0.0, 0.0, 0.6, 0.0, 0.0, 0.6, 0.0, 0.0, 0.6, 0.0, 0.0];
    const WIDE_POSITIONS: [f32; 12] = [-0.5, 0.0, 0.0, 0.5, 0.0, 0.0, 0.5, 0.0, 0.0, -0.5, 0.0, 0.0];
    const LIFT_POSITIONS: [f32; 12] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];

    fn morph_primitive(bin: &mut Bin) -> Value {
        let (tall, tall_normals, tangent, wide) = (
            bin.positions(&TALL_POSITIONS),
            bin.f32("VEC3", &TALL_NORMALS),
            bin.f32("VEC3", &[0.0; 12]),
            bin.positions(&WIDE_POSITIONS),
        );
        let normals = bin.f32("VEC3", &QUAD_NORMALS);
        let mut primitive = quad_primitive(bin, &QUAD_POSITIONS, &[("NORMAL", normals)]);
        primitive["targets"] =
            json!([{ "POSITION": tall, "NORMAL": tall_normals, "TANGENT": tangent }, { "POSITION": wide }]);
        primitive
    }

    fn glb_of(bin: Bin, nodes: Value, mesh: Value, animations: Option<Value>) -> Vec<u8> {
        let roots: Vec<usize> = (0..nodes.as_array().expect("nodes").len()).collect();
        let mut document = json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": roots}],
            "nodes": nodes,
            "meshes": [mesh],
            "materials": [red_material()]
        });
        if let Some(animations) = animations {
            document["animations"] = animations;
        }
        bin.glb(document)
    }

    fn weights_clip(bin: &mut Bin, name: &str, interpolation: &str, output: Vec<f32>) -> Value {
        let (times, output) = (bin.f32("SCALAR", &[0.0, 1.0]), bin.f32("SCALAR", &output));
        json!({
            "name": name,
            "samplers": [{"input": times, "interpolation": interpolation, "output": output}],
            "channels": [{"sampler": 0, "target": {"node": 0, "path": "weights"}}]
        })
    }

    fn morph_clips(bin: &mut Bin) -> Vec<Value> {
        let three_keys = bin.f32("SCALAR", &[0.0, 1.0, 2.0]);
        let two_keys = bin.f32("SCALAR", &[0.0, 1.0]);
        let channel = json!([{"sampler": 0, "target": {"node": 0, "path": "weights"}}]);
        vec![
            json!({"name": "Fade", "samplers": [{"input": three_keys, "interpolation": "LINEAR", "output": bin.f32("SCALAR", &[0.0, 0.0, 1.0, 0.5, 0.0, 0.0])}], "channels": channel}),
            json!({"name": "Hold", "samplers": [{"input": two_keys, "interpolation": "STEP", "output": bin.f32("SCALAR", &[0.0, 0.0, 1.0, 0.5])}], "channels": channel}),
            json!({"name": "Spline", "samplers": [{"input": two_keys, "interpolation": "CUBICSPLINE", "output": bin.f32("SCALAR", &[0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 1.0, 1.0, 0.5, 0.0, 0.0])}], "channels": channel}),
        ]
    }

    fn morph_quad(
        mesh_weights: Option<Value>,
        node_weights: Option<Value>,
        extra_clip: Option<&dyn Fn(&mut Bin) -> Value>,
    ) -> Vec<u8> {
        let mut bin = Bin::new();
        let primitive = morph_primitive(&mut bin);
        let mut animations = morph_clips(&mut bin);
        if let Some(extra) = extra_clip {
            animations.push(extra(&mut bin));
        }
        let mut mesh = json!({"primitives": [primitive]});
        if let Some(weights) = mesh_weights {
            mesh["weights"] = weights;
        }
        let mut node = json!({"mesh": 0});
        if let Some(weights) = node_weights {
            node["weights"] = weights;
        }
        glb_of(bin, json!([node]), mesh, Some(json!(animations)))
    }

    #[test]
    fn static_morph_weights_displace_a_still_model_and_node_weights_override_mesh_weights() -> Result<()> {
        let plain = load(&morph_quad(None, None, None))?;
        for (vertex, source) in plain[0].mesh.positions.iter().zip(QUAD_POSITIONS.as_chunks::<3>().0) {
            assert_eq!(*vertex, Vec3::from_array(*source), "no weights, no displacement");
        }
        assert_eq!(plain[0].mesh.normals, [Vec3::Z; 4]);
        let zero = load(&morph_quad(Some(json!([0.0, 0.0])), None, None))?;
        assert_eq!(zero[0].mesh.positions, plain[0].mesh.positions, "zero weights displace nothing");

        let tall = load(&morph_quad(Some(json!([1.0, 0.0])), None, None))?;
        assert_eq!(tall[0].mesh.positions[0], Vec3::new(-0.5, 1.0, 0.0), "the Tall target lifts the top edge");
        assert_eq!(tall[0].mesh.positions[2], Vec3::new(0.5, -0.5, 0.0), "and leaves the bottom edge");
        assert_eq!(tall[0].mesh.normals, [Vec3::new(0.6, 0.0, 1.0).normalize(); 4], "tilted, renormalized normals");
        assert_eq!(tall[0].mesh.indices, plain[0].mesh.indices);

        let wide = load(&morph_quad(Some(json!([1.0, 0.0])), Some(json!([0.0, 1.0])), None))?;
        assert_eq!(wide[0].mesh.positions[0], Vec3::new(-1.0, 0.5, 0.0), "node weights replace the mesh weights");
        assert_eq!(wide[0].mesh.positions[1], Vec3::new(1.0, 0.5, 0.0));
        assert_eq!(wide[0].mesh.normals, [Vec3::Z; 4], "a zero weight leaves the normals alone");

        let both = load(&morph_quad(Some(json!([0.5, 0.25])), None, None))?;
        assert_eq!(both[0].mesh.positions[0], Vec3::new(-0.625, 0.75, 0.0), "weights scale each target");
        assert_eq!(both[0].mesh.normals, [Vec3::new(0.3, 0.0, 1.0).normalize(); 4]);
        Ok(())
    }

    #[test]
    fn given_morph_weights_replace_the_clip_for_those_targets_only() -> Result<()> {
        let mut bin = Bin::new();
        let primitive = morph_primitive(&mut bin);
        let animations = morph_clips(&mut bin);
        let mesh = json!({"primitives": [primitive], "extras": {"targetNames": ["Tall", "Wide"]}});
        let asset = load_asset(&glb_of(bin, json!([{"mesh": 0}]), mesh, Some(json!(animations))))?;
        use crate::model::{ClipLayer, Posing};
        assert_eq!(asset.info()?.morphs, ["Tall", "Wide"]);
        let pose = |clip: bool, weights: &[(&str, f32)]| {
            let morphs: Vec<(String, f32)> = weights.iter().map(|&(key, value)| (key.to_owned(), value)).collect();
            let layer = clip.then(|| ClipLayer::new(Selector::Name("Fade"), 1.0, false));
            asset.pose(&Posing { layers: layer.as_slice(), morphs: &morphs, ..Posing::default() })
        };
        let corner = |clip, weights: &[(&str, f32)]| pose(clip, weights).map(|parts| parts[0].mesh.positions[0]);
        let rest = Vec3::new(-0.5, 0.5, 0.0);
        let tall = Vec3::new(0.0, 0.5, 0.0);
        let wide = Vec3::new(-0.5, 0.0, 0.0);
        near(corner(false, &[("Tall", 2.0)])?, rest + 2.0 * tall, "weight times delta, not clamped");
        near(corner(false, &[("1", -1.0)])?, rest - wide, "an index names a target");
        near(corner(true, &[])?, rest + tall + 0.5 * wide, "the clip alone");
        near(corner(true, &[("Wide", 0.0)])?, rest + tall, "the other target keeps animating");
        let message = error_of(pose(false, &[("smil", 1.0)]));
        assert_eq!(message, "the model has no morph target \"smil\"; its targets are Tall, Wide");
        assert!(error_of(pose(false, &[("2", 1.0)])).contains("no morph target \"2\""));
        let unnamed = load_asset(&morph_quad(None, None, None))?;
        assert_eq!(unnamed.info()?.morphs, ["0", "1"]);
        Ok(())
    }

    #[test]
    fn a_weights_channel_drives_morph_targets_with_linear_step_and_cubic_spline_keys() -> Result<()> {
        let asset = load_asset(&morph_quad(None, None, None))?;
        let corner =
            |selector, time| asset.evaluate(Some(selector), time, false).map(|parts| parts[0].mesh.positions[0]);
        near(
            corner(Selector::Name("Fade"), 0.5)?,
            Vec3::new(-0.625, 0.75, 0.0),
            "LINEAR half way from [0, 0] to [1, 0.5]",
        );
        near(
            corner(Selector::Name("Fade"), 1.5)?,
            Vec3::new(-0.625, 0.75, 0.0),
            "and half way back down its second segment",
        );
        near(corner(Selector::Name("Hold"), 0.5)?, Vec3::new(-0.5, 0.5, 0.0), "STEP holds its first key");
        near(corner(Selector::Name("Hold"), 1.0)?, Vec3::new(-0.75, 1.0, 0.0), "until the next one");
        near(
            corner(Selector::Name("Spline"), 0.5)?,
            Vec3::new(-0.5625, 0.875, 0.0),
            "Hermite: half way each weight is 0.5·(p0 + p1) + span/8·(out0 − in1) = [0.75, 0.125]",
        );
        near(corner(Selector::Name("Spline"), 0.0)?, Vec3::new(-0.5, 0.5, 0.0), "a spline passes through its keys");
        assert_eq!(corner(Selector::Index(2), 0.5)?, corner(Selector::Name("Spline"), 0.5)?, "index 2 is Spline");

        let faded = asset.evaluate(Some(Selector::Name("Fade")), 0.5, false)?;
        assert_eq!(
            faded[0].mesh.normals,
            [Vec3::new(0.3, 0.0, 1.0).normalize(); 4],
            "normal deltas scale by the weight and renormalize"
        );
        assert_eq!(faded[0].mesh.indices, plain_indices(), "morphing keeps the triangles");
        Ok(())
    }

    fn plain_indices() -> Vec<u32> {
        vec![0, 2, 1, 0, 3, 2]
    }

    #[test]
    fn a_weights_channel_wraps_or_clamps_like_a_trs_channel_and_replaces_the_static_weights() -> Result<()> {
        let asset = load_asset(&morph_quad(Some(json!([1.0, 0.0])), Some(json!([0.0, 1.0])), None))?;
        let corner =
            |selector, time, looping| asset.evaluate(selector, time, looping).map(|parts| parts[0].mesh.positions[0]);
        near(corner(None, 0.0, true)?, Vec3::new(-1.0, 0.5, 0.0), "the rest pose keeps the node weights");
        near(
            corner(Some(Selector::Name("Fade")), 0.0, true)?,
            Vec3::new(-0.5, 0.5, 0.0),
            "a channel's first key replaces them",
        );
        near(
            corner(Some(Selector::Name("Fade")), 2.5, true)?,
            Vec3::new(-0.625, 0.75, 0.0),
            "a looping clip wraps 2.5 s of a 2 s clip to 0.5 s",
        );
        near(
            corner(Some(Selector::Name("Hold")), -0.5, true)?,
            Vec3::new(-0.5, 0.5, 0.0),
            "a negative time wraps into the loop",
        );
        near(
            corner(Some(Selector::Name("Fade")), 2.5, false)?,
            Vec3::new(-0.5, 0.5, 0.0),
            "a clamped clip holds its last key",
        );
        near(corner(Some(Selector::Name("Fade")), -0.5, false)?, Vec3::new(-0.5, 0.5, 0.0), "and its first");
        assert!(error_of(asset.evaluate(Some(Selector::Name("Fade")), f32::NAN, true)).contains("finite"));
        Ok(())
    }

    #[test]
    fn morph_targets_are_applied_before_skinning() -> Result<()> {
        let asset = load_asset(&skinned_model(0.0, true, true))?;
        let rest = asset.evaluate(None, 0.0, true)?;
        for (posed, source) in rest[0].mesh.positions.iter().zip(STRIP_POSITIONS.as_chunks::<3>().0) {
            near(
                *posed,
                Vec3::from_array(*source) + Vec3::X,
                "the morph shifts every vertex and the bind pose keeps it",
            );
        }
        let half = asset.evaluate(Some(Selector::Name("Swing")), 0.5, true)?;
        let world = |vertex: usize| half[0].matrix.transform_point3(half[0].mesh.positions[vertex]);
        near(world(2), Vec3::new(1.25, 0.0, 0.0), "a vertex on joint 0 alone moves by the morph only");
        let (sin, cos) = (22.5f32.to_radians().sin(), 22.5f32.to_radians().cos());
        let morphed_first = (Vec3::new(1.25, 1.0, 0.0) + Vec3::new(1.25 * cos, 1.0 + 1.25 * sin, 0.0)) * 0.5;
        near(world(1), morphed_first, "the morphed vertex is skinned");
        let skinned_first = (Vec3::new(0.25, 1.0, 0.0) + Vec3::new(0.25 * cos, 1.0 + 0.25 * sin, 0.0)) * 0.5 + Vec3::X;
        assert!((world(1) - skinned_first).length() > 0.05, "skinning first would give {skinned_first}");
        let (sin, cos) = (11.25f32.to_radians().sin(), 11.25f32.to_radians().cos());
        near(half[0].mesh.normals[1], Vec3::new(cos, sin, 0.0), "the morph leaves the normals to the skin");
        Ok(())
    }

    #[test]
    fn a_flat_shaded_skinned_primitive_poses_instead_of_running_past_its_joint_sets() -> Result<()> {
        let asset = load_asset(&skinned_model(0.0, false, false))?;
        let bind = asset.evaluate(Some(Selector::Name("Swing")), 0.0, true)?;
        assert_eq!(bind[0].mesh.positions.len(), 6, "flat shading splits the quad's corners");
        assert_eq!(bind[0].mesh.normals, [Vec3::Z; 6], "a flat primitive carries face normals");
        let half = asset.evaluate(Some(Selector::Name("Swing")), 0.5, true)?;
        assert_eq!(half[0].mesh.normals, [Vec3::Z; 6], "a turn about Z leaves them on Z");
        let top = half[0].matrix.transform_point3(half[0].mesh.positions[2]);
        assert!(top.y > 1.0 && top.x < 0.25, "a top corner is carried towards joint 1's turn: {top}");
        let bottom = half[0].matrix.transform_point3(half[0].mesh.positions[1]);
        assert_eq!(bottom, Vec3::new(0.25, 0.0, 0.0), "a bottom corner stays on joint 0");
        Ok(())
    }

    #[test]
    fn every_primitive_of_a_morphed_node_moves_and_primitives_without_targets_keep_their_mesh() -> Result<()> {
        let model = |node_weights: &[f32]| {
            let mut bin = Bin::new();
            let morphed = morph_primitive(&mut bin);
            let normals = bin.f32("VEC3", &QUAD_NORMALS);
            let plain = quad_primitive(&mut bin, &QUAD_POSITIONS, &[("NORMAL", normals)]);
            let clips = morph_clips(&mut bin);
            glb_of(
                bin,
                json!([{"mesh": 0, "weights": node_weights}]),
                json!({"primitives": [morphed, plain], "weights": [1.0, 0.0]}),
                Some(json!(clips)),
            )
        };
        let still = load(&model(&[0.0, 1.0]))?;
        assert_eq!(still.len(), 2);
        assert_eq!(
            still[0].mesh.positions[0],
            Vec3::new(-1.0, 0.5, 0.0),
            "the morphed primitive follows the node weights"
        );
        assert_eq!(still[1].mesh.positions[0], Vec3::new(-0.5, 0.5, 0.0), "a primitive without targets is untouched");

        let asset = load_asset(&model(&[0.0, 0.0]))?;
        let rest = asset.evaluate(None, 0.0, true)?;
        let posed = asset.evaluate(Some(Selector::Name("Hold")), 1.0, false)?;
        assert!(Arc::ptr_eq(&asset.parts[0].look.mesh, &rest[0].mesh), "zero weights reuse the parsed mesh");
        assert!(Arc::ptr_eq(&asset.parts[1].look.mesh, &posed[1].mesh), "a primitive without targets always does");
        assert_eq!(posed[0].mesh.positions[0], Vec3::new(-0.75, 1.0, 0.0), "the node's weights animate");
        assert_eq!(posed[1].mesh.positions[0], Vec3::new(-0.5, 0.5, 0.0));
        Ok(())
    }

    #[test]
    fn a_primitive_without_normals_morphs_and_keeps_flat_face_normals() -> Result<()> {
        let model = |weights: &[f32]| {
            let mut bin = Bin::new();
            let lift = bin.positions(&LIFT_POSITIONS);
            let mut primitive = quad_primitive(&mut bin, &QUAD_POSITIONS, &[]);
            primitive["targets"] = json!([{"POSITION": lift}]);
            glb_of(bin, json!([{"mesh": 0, "weights": weights}]), json!({"primitives": [primitive]}), None)
        };
        let lifted = load(&model(&[1.0]))?;
        let (top_left, top_right, bottom_right, bottom_left) = (
            Vec3::new(-0.5, 0.5, 1.0),
            Vec3::new(0.5, 0.5, 1.0),
            Vec3::new(0.5, -0.5, 0.0),
            Vec3::new(-0.5, -0.5, 0.0),
        );
        assert_eq!(
            lifted[0].mesh.positions,
            [top_left, bottom_right, top_right, top_left, bottom_left, bottom_right],
            "every flat-shaded corner follows its vertex's displacement"
        );
        let face = (bottom_right - top_left).cross(top_right - top_left).normalize();
        assert_eq!(lifted[0].mesh.normals, [face; 6], "the face normals follow the morphed triangles");
        let plain = load(&model(&[0.0]))?;
        assert_eq!(plain[0].mesh.normals, [Vec3::Z; 6], "zero weights keep the flat quad");
        assert_eq!(
            plain[0].mesh.positions,
            [top_left, bottom_right, top_right, top_left, bottom_left, bottom_right]
                .map(|position| Vec3::new(position.x, position.y, 0.0)),
            "and its corners"
        );
        Ok(())
    }

    #[test]
    fn broken_morph_targets_and_weights_are_errors_naming_the_issue() -> Result<()> {
        let still = |glb: Vec<u8>| error_of(load(&glb));
        let animated = |glb: Vec<u8>| {
            error_of(load_asset(&glb).and_then(|asset| asset.evaluate(Some(Selector::Name("Blink")), 0.0, true)))
        };
        assert!(
            still(morph_quad(Some(json!([1.0])), None, None))
                .contains("a model mesh has 1 weights, but its mesh has 2 morph targets")
        );
        assert!(
            still(morph_quad(Some(json!([1.0])), Some(json!([1.0, 0.0, 0.0])), None))
                .contains("a model node has 3 weights, but its mesh has 2 morph targets")
        );
        assert!(
            still(morph_quad(Some(json!([1e39, 0.0])), None, None)).contains("a model mesh has a non-finite weight")
        );
        assert!(
            still(morph_quad(None, Some(json!([0.0, -1e39])), None)).contains("a model node has a non-finite weight")
        );

        let mut bin = Bin::new();
        let plain = quad_primitive(&mut bin, &QUAD_POSITIONS, &[]);
        let no_targets = glb_of(bin, json!([{"mesh": 0, "weights": [0.0]}]), json!({"primitives": [plain]}), None);
        assert!(still(no_targets).contains("a model node has 1 weights, but its mesh has no morph targets"));

        let with_targets = |targets: &dyn Fn(&mut Bin) -> Value, weights: &[f32]| {
            let mut bin = Bin::new();
            let normals = bin.f32("VEC3", &QUAD_NORMALS);
            let mut primitive = quad_primitive(&mut bin, &QUAD_POSITIONS, &[("NORMAL", normals)]);
            primitive["targets"] = targets(&mut bin);
            glb_of(bin, json!([{"mesh": 0, "weights": weights}]), json!({"primitives": [primitive]}), None)
        };
        let tall = |bin: &mut Bin| bin.positions(&TALL_POSITIONS);
        let tall_normals = |bin: &mut Bin| bin.f32("VEC3", &TALL_NORMALS);
        let wide = |bin: &mut Bin| bin.positions(&WIDE_POSITIONS);
        let short = |bin: &mut Bin| bin.positions(&[0.0, 0.5, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0]);
        let vec2 = |bin: &mut Bin| bin.f32("VEC2", &[0.0, 0.5, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0]);
        let nan = |bin: &mut Bin| bin.f32("VEC3", &[0.0, 0.5, 0.0, 0.0, 0.5, f32::NAN, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let both = [1.0, 1.0];
        let error = |targets: &dyn Fn(&mut Bin) -> Value| still(with_targets(targets, &both));
        let message = error(&|bin| json!([{"POSITION": short(bin)}, {"POSITION": wide(bin)}]));
        assert!(
            message.contains("morph target 0 has 3 position deltas where the primitive has 4 vertices"),
            "{message}"
        );
        assert!(
            error(&|bin| json!([{"POSITION": nan(bin)}, {"POSITION": wide(bin)}]))
                .contains("morph target 0 has a non-finite position delta")
        );
        assert!(
            error(&|bin| json!([{"POSITION": tall(bin), "NORMAL": nan(bin)}, {"POSITION": wide(bin)}]))
                .contains("morph target 0 has a non-finite normal delta")
        );
        assert!(
            error(&|bin| json!([{"POSITION": vec2(bin)}, {"POSITION": wide(bin)}]))
                .contains("morph target 0 has position deltas that are not VEC3 float")
        );
        assert!(
            error(&|bin| json!([{"POSITION": tall(bin), "NORMAL": tall_normals(bin)}, {"NORMAL": tall_normals(bin)}]))
                .contains("morph target 1 has no position deltas")
        );
        let message = still(with_targets(&|bin| json!(vec![json!({"POSITION": tall(bin)}); 65]), &vec![0.0; 65]));
        assert!(message.contains("a model primitive has 65 morph targets, more than the 64 supported"), "{message}");

        let mut bin = Bin::new();
        let mut two = morph_primitive(&mut bin);
        two["targets"] = json!(two["targets"].as_array().expect("targets")[..1]);
        let three = morph_primitive(&mut bin);
        let inconsistent = glb_of(bin, json!([{"mesh": 0}]), json!({"primitives": [two, three]}), None);
        assert!(still(inconsistent).contains("a model mesh has primitives with 1 and 2 morph targets"));

        let mut bin = Bin::new();
        let vertices = 90_000;
        let positions: Vec<f32> = (0..vertices).flat_map(|index| [index as f32 * 0.001, 0.0, 0.0]).collect();
        let positions = bin.positions(&positions);
        let normals = bin.f32("VEC3", &vec![0.0; 3 * vertices]);
        let targets: Vec<Value> = vec![json!({"POSITION": positions}); 64];
        let huge = glb_of(
            bin,
            json!([{"mesh": 0}]),
            json!({"primitives": [{"attributes": {"POSITION": positions, "NORMAL": normals}, "mode": 4, "targets": targets}]}),
            None,
        );
        assert!(
            still(huge).contains(
                "a model primitive's 64 morph targets over 90000 vertices take 66 MiB, over the 64 MiB limit"
            )
        );

        let short_clip = |bin: &mut Bin| weights_clip(bin, "Blink", "LINEAR", vec![0.0, 0.0, 1.0]);
        let short_spline = |bin: &mut Bin| weights_clip(bin, "Blink", "CUBICSPLINE", vec![0.0; 5]);
        let nan_clip = |bin: &mut Bin| weights_clip(bin, "Blink", "LINEAR", vec![0.0, 0.0, f32::NAN, 0.0]);
        assert!(
            animated(morph_quad(None, None, Some(&short_clip)))
                .contains("a model animation Blink has 3 weights where 4 are needed")
        );
        assert!(
            animated(morph_quad(None, None, Some(&short_spline)))
                .contains("a model animation Blink has 5 weights where 12 are needed")
        );
        assert!(
            animated(morph_quad(None, None, Some(&nan_clip)))
                .contains("a model animation Blink has a non-finite weight")
        );
        let mut bin = Bin::new();
        let plain = quad_primitive(&mut bin, &QUAD_POSITIONS, &[]);
        let clip = weights_clip(&mut bin, "Blink", "LINEAR", vec![0.0, 1.0]);
        let no_targets = glb_of(bin, json!([{"mesh": 0}]), json!({"primitives": [plain]}), Some(json!([clip])));
        assert!(
            animated(no_targets)
                .contains("a model animation Blink animates the weights of a mesh without morph targets")
        );
        Ok(())
    }

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let squared: f64 = a.iter().zip(b).map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2)).sum();
        let mse = squared / a.len() as f64;
        if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() }
    }

    fn animated_scenes() -> Result<Vec<Scene>> {
        let rigid = load_asset(&bounce_model(0.0))?;
        let skinned = load_asset(&skinned_model(0.0, false, true))?;
        let morphed = load_asset(&morph_quad(None, None, None))?;
        let morphed_skin = load_asset(&skinned_model(0.0, true, true))?;
        Ok([
            rigid.evaluate(Some(Selector::Name("Bounce")), 0.0, true)?,
            rigid.evaluate(Some(Selector::Name("Bounce")), 0.5, true)?,
            rigid.evaluate(Some(Selector::Name("Bounce")), 1.0, true)?,
            skinned.evaluate(Some(Selector::Index(0)), 0.0, true)?,
            skinned.evaluate(Some(Selector::Index(0)), 0.5, true)?,
            morphed.evaluate(Some(Selector::Name("Fade")), 0.5, true)?,
            morphed.evaluate(Some(Selector::Name("Spline")), 0.5, true)?,
            morphed_skin.evaluate(Some(Selector::Name("Swing")), 0.5, true)?,
        ]
        .map(scene_of)
        .to_vec())
    }

    #[test]
    fn an_animated_model_renders_the_same_bytes_from_any_thread_count() -> Result<()> {
        let frames: Vec<Vec<u8>> = animated_scenes()?
            .iter()
            .map(|scene| {
                let one = render::render(scene, 96, 96, 1)?;
                let four = render::render(scene, 96, 96, 4)?;
                assert_eq!(one.rgba, four.rgba);
                assert!(one.rgba.as_chunks::<4>().0.iter().any(|texel| texel[3] == 255), "the quad paints something");
                Ok(one.rgba)
            })
            .collect::<Result<_>>()?;
        assert_ne!(frames[0], frames[2], "the pose changes between frames");
        assert_ne!(frames[3], frames[4], "the skin deforms between frames");
        assert_ne!(frames[5], frames[6], "the morph weights change between clips");
        assert_ne!(frames[4], frames[7], "the morph moves the skinned strip");
        Ok(())
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn an_animated_model_renders_the_same_on_the_gpu_from_any_thread_count() -> Result<()> {
        let Some((device, queue)) = crate::graphics_card::device() else {
            return Ok(());
        };
        let scenes = Arc::new(animated_scenes()?);
        for scene in scenes.iter() {
            let cpu = render::render(scene, 96, 96, 2)?;
            let gpu = crate::gpu::render_gpu(&device, &queue, scene, 96, 96)?.read(&device, &queue)?;
            assert!(cpu.rgba.as_chunks::<4>().0.iter().any(|texel| texel[3] == 255), "the quad paints something");
            let db = psnr(&cpu.rgba, &gpu.rgba);
            assert!(db >= 35.0, "the GPU picture matches the CPU picture: {db:.2} dB");
        }
        let renderer = Arc::new(crate::gpu::GpuRenderer::new(&device, &queue)?);
        let paint = |renderer: &crate::gpu::GpuRenderer, scene: &Scene| {
            let image = renderer.encode_and_submit(scene, 96, 96).expect("encodes");
            blake3::hash(&image.read(&device, &queue).expect("a readback").rgba)
        };
        let mut singles = Vec::new();
        for scene in &scenes[3..] {
            let one = paint(&renderer, scene);
            let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..4)
                    .map(|_| {
                        let (renderer, paint) = (renderer.clone(), &paint);
                        scope.spawn(move || paint(&renderer, scene))
                    })
                    .collect();
                handles.into_iter().map(|handle| handle.join().expect("a thread")).collect()
            });
            assert!(
                hashes.iter().all(|hash| *hash == one),
                "a skinned or morphed pose paints the same bytes from any thread"
            );
            singles.push(one);
        }
        assert_ne!(singles[0], singles[1], "the two skin poses differ");
        assert_ne!(singles[2], singles[3], "the two morph poses differ");
        assert_ne!(singles[1], singles[4], "the morph moves the skinned strip");
        Ok(())
    }

    #[test]
    fn morphed_tangents_interpolates_and_normalizes_from_glb() -> Result<()> {
        let mut bin = Bin::new();
        let mut primitive = morph_primitive(&mut bin);
        let d_tan = bin.f32("VEC3", &[0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0]);
        primitive["targets"][0]["TANGENT"] = json!(d_tan);
        let glb = glb_of(bin, json!([{"mesh": 0, "weights": [1.0, 0.0]}]), json!({"primitives": [primitive]}), None);
        let asset = load_asset(&glb)?;
        let morphed = asset.morphed_tangents(0, &[Vec3::X; 4], &crate::model::Posing::default())?;
        let expected = Vec3::new(1.0, 1.0, 0.0).normalize();
        for tangent in morphed {
            assert!((tangent - expected).length() < 1e-5, "{tangent:?}");
        }
        assert!(asset.morphed_tangents(0, &[Vec3::X; 2], &crate::model::Posing::default()).is_err());
        Ok(())
    }

    #[test]
    fn unsupported_pointer_warns_and_preserves_valid_channels_ortho_xmag_and_ext_textures() -> Result<()> {
        let mut bin = Bin::new();
        let png = png_bytes(1, 1, &[255, 255, 255, 255]);
        let img_view = bin.views.len();
        bin.views.push(json!({"buffer": 0, "byteOffset": bin.bytes.len(), "byteLength": png.len()}));
        bin.bytes.extend_from_slice(&png);
        let uvs = bin.f32("VEC2", &[0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]);
        let quad = quad(&mut bin, &QUAD_POSITIONS, &[("TEXCOORD_0", uvs)]);
        let times = bin.f32("SCALAR", &[0.0, 1.0]);
        let roughs = bin.f32("SCALAR", &[0.2, 0.8]);
        let xmags = bin.f32("SCALAR", &[2.0, 4.0]);
        let offsets = bin.f32("VEC2", &[0.0, 0.0, 0.5, 0.25]);
        let glb = bin.glb(json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_animation_pointer", "KHR_materials_clearcoat", "KHR_texture_transform"],
            "scene": 0,
            "scenes": [{"nodes": [0, 1]}],
            "nodes": [{"mesh": 0}, {"camera": 0}],
            "cameras": [{"name": "Ortho", "type": "orthographic", "orthographic": {"xmag": 2.0, "ymag": 1.0, "znear": 0.0, "zfar": 10.0}}],
            "meshes": [quad],
            "images": [{"bufferView": img_view, "mimeType": "image/png"}],
            "textures": [{"source": 0}],
            "materials": [{
                "pbrMetallicRoughness": {"roughnessFactor": 0.2},
                "extensions": {
                    "KHR_materials_clearcoat": {
                        "clearcoatFactor": 1.0,
                        "clearcoatTexture": {"index": 0, "extensions": {"KHR_texture_transform": {"offset": [0.0, 0.0]}}}
                    }
                }
            }],
            "animations": [{
                "name": "Mixed",
                "samplers": [
                    {"input": times, "interpolation": "LINEAR", "output": roughs},
                    {"input": times, "interpolation": "LINEAR", "output": xmags},
                    {"input": times, "interpolation": "LINEAR", "output": offsets}
                ],
                "channels": [
                    {"sampler": 0, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/materials/0/extensions/KHR_unknown/foo"}}}},
                    {"sampler": 0, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/materials/0/pbrMetallicRoughness/roughnessFactor"}}}},
                    {"sampler": 1, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/cameras/0/orthographic/xmag"}}}},
                    {"sampler": 2, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/materials/0/extensions/KHR_materials_clearcoat/clearcoatTexture/extensions/KHR_texture_transform/offset"}}}}
                ]
            }]
        }));
        let asset = load_asset(&glb)?;
        assert!(asset.warnings().iter().any(|w| w.contains("KHR_unknown")), "{:?}", asset.warnings());
        let parts = asset.evaluate(Some(Selector::Name("Mixed")), 0.5, false)?;
        assert!((parts[0].material.roughness - 0.5).abs() < 1e-5);
        let coat_tex = parts[0].material.surface_map(crate::surface_maps::SurfaceMap::Clearcoat).expect("coat tex");
        assert!((coat_tex.offset - Vec2::new(0.25, 0.125)).length() < 1e-5);
        let layer = crate::model::ClipLayer::new(Selector::Name("Mixed"), 0.5, false);
        let posing = crate::model::Posing { layers: std::slice::from_ref(&layer), ..crate::model::Posing::default() };
        let cam = asset.posed_camera(Selector::Name("Ortho"), &posing, Mat4::IDENTITY)?;
        assert_eq!(cam.near, 0.0);
        assert_eq!(cam.ortho_width, Some(6.0));
        assert_eq!(cam.ortho_height, Some(2.0));
        Ok(())
    }

    #[test]
    fn camera_lens_preserves_aspect_ratio_and_pointer_updates_near_far_atomically() -> Result<()> {
        let mut bin = Bin::new();
        let quad = quad(&mut bin, &QUAD_POSITIONS, &[]);
        let times = bin.f32("SCALAR", &[0.0, 1.0]);
        let nears = bin.f32("SCALAR", &[0.5, 0.05]);
        let fars = bin.f32("SCALAR", &[10.0, 0.4]);
        let glb = bin.glb(json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_animation_pointer"],
            "scene": 0,
            "scenes": [{"nodes": [0, 1]}],
            "nodes": [{"mesh": 0}, {"camera": 0}],
            "cameras": [{"name": "Persp", "type": "perspective", "perspective": {"yfov": 0.5, "aspectRatio": 1.75, "znear": 0.5, "zfar": 10.0}}],
            "meshes": [quad],
            "materials": [red_material()],
            "animations": [{
                "name": "Clip",
                "samplers": [
                    {"input": times, "interpolation": "LINEAR", "output": fars},
                    {"input": times, "interpolation": "LINEAR", "output": nears}
                ],
                "channels": [
                    {"sampler": 0, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/cameras/0/perspective/zfar"}}}},
                    {"sampler": 1, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/cameras/0/perspective/znear"}}}}
                ]
            }]
        }));
        let asset = load_asset(&glb)?;
        let rest_cam = asset.posed_camera(Selector::Name("Persp"), &crate::model::Posing::default(), Mat4::IDENTITY)?;
        assert_eq!(rest_cam.aspect_ratio, Some(1.75));
        let layer = crate::model::ClipLayer::new(Selector::Name("Clip"), 1.0, false);
        let posing = crate::model::Posing { layers: std::slice::from_ref(&layer), ..crate::model::Posing::default() };
        let anim_cam = asset.posed_camera(Selector::Name("Persp"), &posing, Mat4::IDENTITY)?;
        assert!((anim_cam.near - 0.05).abs() < 1e-5 && (anim_cam.far - 0.4).abs() < 1e-5);
        Ok(())
    }

    #[test]
    fn additive_pointer_layer_adds_delta_over_base_layer() -> Result<()> {
        let mut bin = Bin::new();
        let quad = quad(&mut bin, &QUAD_POSITIONS, &[]);
        let times = bin.f32("SCALAR", &[0.0, 1.0]);
        let base_vals = bin.f32("SCALAR", &[0.2, 0.4]);
        let add_vals = bin.f32("SCALAR", &[0.1, 0.5]);
        let glb = bin.glb(json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_animation_pointer"],
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [quad],
            "materials": [red_material()],
            "animations": [
                {
                    "name": "Base",
                    "samplers": [{"input": times, "interpolation": "LINEAR", "output": base_vals}],
                    "channels": [{"sampler": 0, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/materials/0/pbrMetallicRoughness/roughnessFactor"}}}}]
                },
                {
                    "name": "Add",
                    "samplers": [{"input": times, "interpolation": "LINEAR", "output": add_vals}],
                    "channels": [{"sampler": 0, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/materials/0/pbrMetallicRoughness/roughnessFactor"}}}}]
                }
            ]
        }));
        let asset = load_asset(&glb)?;
        let layers = [
            crate::model::ClipLayer::new(Selector::Name("Base"), 0.5, false),
            crate::model::ClipLayer {
                weight: 0.5,
                additive: true,
                ..crate::model::ClipLayer::new(Selector::Name("Add"), 1.0, false)
            },
        ];
        let parts = asset.pose(&crate::model::Posing { layers: &layers, ..crate::model::Posing::default() })?;
        assert!(
            (parts[0].material.roughness - 0.5).abs() < 1e-5,
            "0.3 + (0.5 - 0.1) * 0.5 = 0.5, got {}",
            parts[0].material.roughness
        );
        Ok(())
    }

    #[test]
    fn rejects_unreadable_normal_color_bad_times_and_single_sided_skin_weights() -> Result<()> {
        let mut bin = Bin::new();
        let bad_normal = bin.f32("VEC2", &[0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0]);
        let bad_n_mesh = quad(&mut bin, &QUAD_POSITIONS, &[("NORMAL", bad_normal)]);
        let glb = glb_of(bin, json!([{"mesh": 0}]), bad_n_mesh, None);
        assert!(error_of(load(&glb)).contains("NORMAL"));

        let mut bin = Bin::new();
        let bad_color = bin.f32("VEC2", &[1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
        let bad_c_mesh = quad(&mut bin, &QUAD_POSITIONS, &[("COLOR_0", bad_color)]);
        let glb = glb_of(bin, json!([{"mesh": 0}]), bad_c_mesh, None);
        assert!(error_of(load(&glb)).contains("COLOR_0"));

        let mut bin = Bin::new();
        let neg_times = bin.f32("SCALAR", &[-0.5, 1.0]);
        let vals = bin.f32("VEC3", &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let mesh = quad(&mut bin, &QUAD_POSITIONS, &[]);
        let glb = glb_of(
            bin,
            json!([{"mesh": 0}]),
            mesh,
            Some(
                json!([{"name": "Neg", "samplers": [{"input": neg_times, "output": vals}], "channels": [{"sampler": 0, "target": {"node": 0, "path": "translation"}}]}]),
            ),
        );
        let asset = load_asset(&glb)?;
        assert!(error_of(asset.evaluate(Some(Selector::Name("Neg")), 0.0, false)).contains("negative"));

        let mut bin = Bin::new();
        let j0 = bin.u16("VEC4", &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let mesh = quad(&mut bin, &QUAD_POSITIONS, &[("JOINTS_0", j0)]);
        let glb = bin.glb(json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0, 1]}],
            "nodes": [{"mesh": 0, "skin": 0}, {}],
            "meshes": [mesh],
            "skins": [{"joints": [1]}],
            "materials": [red_material()]
        }));
        assert!(error_of(load_asset(&glb)).contains("JOINTS_0"));

        let mut bin = Bin::new();
        let j0 = bin.u16("VEC4", &[0u16, 1, 2, 3].repeat(4));
        let w0 = bin.f32("VEC4", &[0.05f32, 0.05, 0.05, 0.05].repeat(4));
        let j1 = bin.u16("VEC4", &[4u16, 5, 6, 7].repeat(4));
        let w1 = bin.f32("VEC4", &[0.1f32, 0.2, 0.01, 0.01].repeat(4));
        let j2 = bin.u16("VEC4", &[8u16, 9, 10, 11].repeat(4));
        let w2 = bin.f32("VEC4", &[0.3f32, 0.4, 0.0, 0.0].repeat(4));
        let mesh = quad(
            &mut bin,
            &QUAD_POSITIONS,
            &[
                ("JOINTS_0", j0),
                ("WEIGHTS_0", w0),
                ("JOINTS_1", j1),
                ("WEIGHTS_1", w1),
                ("JOINTS_2", j2),
                ("WEIGHTS_2", w2),
            ],
        );
        let mut nodes = vec![json!({"mesh": 0, "skin": 0})];
        nodes.extend((0..12).map(|_| json!({})));
        let joints: Vec<usize> = (1..=12).collect();
        let glb = bin.glb(json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": nodes,
            "meshes": [mesh],
            "skins": [{"joints": joints}],
            "materials": [red_material()]
        }));
        let asset = load_asset(&glb)?;
        let skin = asset.parts[0].skin.as_ref().expect("skin");
        assert_eq!(skin.joints[0], [9, 8, 5, 4]);
        assert!((skin.weights[0].x - 0.4).abs() < 1e-5 && (skin.weights[0].y - 0.3).abs() < 1e-5);
        Ok(())
    }
}
