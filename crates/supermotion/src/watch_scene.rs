use std::{collections::BTreeMap, path::Path, sync::Arc};

use glam::{Mat4, Vec3};
use serde_json::{Map, Value, json};
use supermotion_3d::{AlphaMode, Blending, Camera, Cut, Material, Mesh, NodeShare, Object, Scene};

use crate::three::{SceneAssets, flatten_on_cpu, parse_on_cpu};

pub(crate) const WATCH_FIELD: &str = "\"watch\":[";

const BATCH: usize = 255;
const MAX_CLASSES: usize = 254;
const OTHERS: u8 = 255;
const DRAWN_OPACITY: f32 = 0.5;
const SEE_THROUGH: f32 = 0.5;
const MIN_PIXELS: usize = 12;
const UNSEEN_KINDS: [&str; 3] = ["lightProbe", "contactShadows", "volume"];
const HEAD_FIELDS: [&str; 4] = ["camera", "layoutHeight", "lens", "clipPlanes"];
const MATERIAL_FIELDS: [&str; 14] = [
    "color",
    "opacity",
    "map",
    "projection",
    "projectionScale",
    "alphaMode",
    "alphaCutoff",
    "doubleSided",
    "wireframe",
    "flatShading",
    "shadowCatcher",
    "clipPlane",
    "clipPlanes",
    "transmission",
];
const EDGES: [&str; 4] = ["left", "right", "top", "bottom"];

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ReadError {
    Watch(String),
    Picture(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Limits {
    pub(crate) visible: f64,
    pub(crate) inside: f64,
    pub(crate) size: f64,
    pub(crate) light: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { visible: 0.5, inside: 0.9, size: 0.0, light: 0.0 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Thing {
    pub(crate) name: String,
    pub(crate) node: Option<String>,
    pub(crate) limits: Limits,
    pub(crate) frames: Vec<(u32, u32)>,
    pub(crate) front: Vec3,
    pub(crate) bounds: Option<[Vec3; 2]>,
}

impl Thing {
    fn new(name: &str, front: Vec3) -> Self {
        Self { name: name.to_owned(), node: None, limits: Limits::default(), frames: Vec::new(), front, bounds: None }
    }

    fn read(entry: &Value) -> Option<Self> {
        let limit = |key: &str, fallback: f64| entry.get(key).and_then(Value::as_f64).unwrap_or(fallback);
        let range = |range: &Value| {
            let end = |index: usize| range.get(index).and_then(Value::as_u64).and_then(|end| u32::try_from(end).ok());
            Some((end(0)?, end(1)?))
        };
        let usual = Limits::default();
        Some(Self {
            node: entry.get("node").and_then(Value::as_str).map(str::to_owned),
            limits: Limits {
                visible: limit("visible", usual.visible),
                inside: limit("inside", usual.inside),
                size: limit("size", usual.size),
                light: limit("light", usual.light),
            },
            frames: entry.get("frames").and_then(Value::as_array).into_iter().flatten().filter_map(range).collect(),
            ..Self::new(entry.get("name")?.as_str()?, entry.get("front").and_then(point).unwrap_or(Vec3::ZERO))
        })
    }

    fn join(&mut self, other: Self) {
        if self.node != other.node {
            self.node = None;
        }
        if self.frames.is_empty() || other.frames.is_empty() {
            self.frames.clear();
        } else {
            self.frames.extend(other.frames);
        }
        let (mine, theirs) = (self.limits, other.limits);
        self.limits = Limits {
            visible: mine.visible.max(theirs.visible),
            inside: mine.inside.max(theirs.inside),
            size: mine.size.max(theirs.size),
            light: mine.light.max(theirs.light),
        };
    }

    pub(crate) fn counts_at(&self, frame: u32) -> bool {
        self.frames.is_empty() || self.frames.iter().any(|&(first, last)| (first..=last).contains(&frame))
    }
}

struct Source {
    label: String,
    src: Option<String>,
    cut: Option<Cut>,
    asks: Vec<(usize, Option<String>)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Class {
    label: String,
    things: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sight {
    pub(crate) visible: Option<f64>,
    pub(crate) inside: f64,
    pub(crate) size: f64,
    pub(crate) bounds: Option<[f64; 4]>,
    pub(crate) edge: Option<&'static str>,
    pub(crate) hider: Option<String>,
    pub(crate) pixels: Vec<usize>,
}

#[derive(Clone)]
pub(crate) struct WatchScene {
    pub(crate) things: Vec<Thing>,
    pub(crate) camera: Camera,
    pub(crate) size: (u32, u32),
    classes: Vec<Class>,
    all: Scene,
    alone: Vec<Scene>,
}

impl WatchScene {
    pub(crate) fn read(
        json: &str,
        wanted: &[String],
        size: (u32, u32),
        assets: &SceneAssets,
    ) -> Result<Option<Self>, ReadError> {
        let mut root: Value =
            serde_json::from_str(json).map_err(|error| ReadError::Picture(format!("a scene is not JSON: {error}")))?;
        if root.get("output").is_some_and(|output| !output.is_null() && output != "color") {
            return Ok(None);
        }
        flatten_on_cpu(assets, &mut root).map_err(ReadError::Picture)?;
        let Some(Value::Array(objects)) = root.get_mut("objects").map(Value::take) else { return Ok(None) };
        let mut things: Vec<Thing> = Vec::new();
        let mut sources = Vec::with_capacity(objects.len());
        let mut kept = Vec::with_capacity(objects.len());
        for mut object in objects {
            let Some(fields) = object.as_object_mut() else { continue };
            if fields.get("kind").and_then(Value::as_str).is_some_and(|kind| UNSEEN_KINDS.contains(&kind)) {
                continue;
            }
            sources.push(source_of(fields, wanted, &mut things));
            make_plain(fields);
            fields.insert("objectId".to_owned(), json!(kept.len() % BATCH + 1));
            kept.push(object);
        }
        if things.is_empty() {
            return Ok(None);
        }
        let mut head: Map<String, Value> = HEAD_FIELDS
            .iter()
            .filter_map(|key| Some(((*key).to_owned(), root.get_mut(*key).map(Value::take)?)))
            .collect();
        head.insert("antialias".to_owned(), json!(1));
        head.insert("environment".to_owned(), json!("none"));
        head.insert("output".to_owned(), json!("objectId"));
        let mut base: Option<Scene> = None;
        let mut found: Vec<(usize, Object)> = Vec::new();
        let mut first = 0;
        while !kept.is_empty() {
            let rest = kept.split_off(kept.len().min(BATCH));
            let batch = std::mem::replace(&mut kept, rest);
            let count = batch.len();
            head.insert("objects".to_owned(), Value::Array(batch));
            let text = serde_json::to_string(&head)
                .map_err(|error| ReadError::Picture(format!("a scene cannot be written: {error}")))?;
            let mut scene = parse_on_cpu(assets, &text).map_err(ReadError::Picture)?;
            let ids = std::mem::take(&mut scene.object_ids);
            let objects = std::mem::take(&mut scene.objects);
            found.extend(ids.into_iter().zip(objects).map(|(id, object)| (first + usize::from(id) - 1, object)));
            base.get_or_insert(scene);
            first += count;
        }
        let Some(base) = base else { return Ok(None) };
        let drawn = drawn_parts(&sources, found, &things, assets)?;
        Self::sorted(base, things, drawn, size).map(Some)
    }

    fn sorted(
        base: Scene,
        mut things: Vec<Thing>,
        drawn: Vec<(Class, Object)>,
        size: (u32, u32),
    ) -> Result<Self, ReadError> {
        let mut classes: Vec<Class> = Vec::new();
        for watched in [true, false] {
            for (class, _) in drawn.iter().filter(|(class, _)| class.things.is_empty() != watched) {
                if !classes.contains(class) {
                    classes.push(class.clone());
                }
            }
        }
        let watched = classes.iter().filter(|class| !class.things.is_empty()).count();
        if watched > MAX_CLASSES {
            return Err(ReadError::Watch(format!(
                "a scene takes up to {MAX_CLASSES} watched things, this one has {watched}"
            )));
        }
        let mut alone = vec![base.clone(); things.len()];
        let mut all = base;
        for (class, object) in drawn {
            let at = classes.iter().position(|known| *known == class).unwrap_or(MAX_CLASSES);
            for &thing in &class.things {
                widen(&mut things[thing].bounds, &object);
                alone[thing].objects.push(object.clone());
                alone[thing].object_ids.push(1);
            }
            all.objects.push(object);
            all.object_ids.push(if at < MAX_CLASSES { at as u8 + 1 } else { OTHERS });
        }
        classes.truncate(MAX_CLASSES);
        Ok(Self { things, camera: all.camera, size, classes, all, alone })
    }

    pub(crate) fn look(&mut self, camera: Camera, threads: usize) -> Result<Vec<Option<Sight>>, String> {
        let (width, height) = self.size;
        let layout = self.all.layout_height.unwrap_or(height as f32);
        let lens = self.all.lens;
        self.all.camera = camera;
        let full = ids(&self.all, self.size, threads)?;
        let mut sights = Vec::with_capacity(self.things.len());
        for (index, scene) in self.alone.iter_mut().enumerate() {
            if scene.objects.is_empty() {
                sights.push(None);
                continue;
            }
            let near = if camera.equirect || lens.is_some() {
                (scene.camera, scene.lens, scene.layout_height) = (camera, lens, Some(layout));
                Some(ids(scene, self.size, threads)?)
            } else {
                None
            };
            let wide = if camera.equirect {
                None
            } else {
                (scene.camera, scene.lens, scene.layout_height) = (widened(camera), None, Some(layout * 2.0));
                Some(ids(scene, (width * 2, height * 2), threads)?)
            };
            let mut sight =
                count(index, &self.classes, &full, near.as_deref(), wide.as_deref(), (width as usize, height as usize));
            if sight.inside.is_nan() {
                let aspect = width as f32 / height as f32;
                let in_frame = self.things[index]
                    .bounds
                    .is_some_and(|[low, high]| camera.equirect || in_picture(&camera, aspect, (low + high) * 0.5));
                sight.inside = f64::from(u8::from(in_frame));
            }
            sights.push(Some(sight));
        }
        Ok(sights)
    }

    pub(crate) fn solids(&self) -> Vec<Solid> {
        let middles: Vec<Vec3> =
            self.things.iter().filter_map(|thing| thing.bounds).map(|[low, high]| (low + high) * 0.5).collect();
        let mut solids = Vec::new();
        for object in &self.all.objects {
            match object {
                Object::Mesh { mesh, matrix, .. } => {
                    solids.extend(mesh_bounds(mesh).and_then(|bounds| Solid::new(mesh, bounds, *matrix)));
                }
                Object::InstancedMesh { mesh, matrix, instances, .. } => {
                    let Some(bounds) = mesh_bounds(mesh) else { continue };
                    let placed = instances.iter().map(|instance| *matrix * instance.matrix);
                    solids.extend(placed.filter_map(|matrix| Solid::new(mesh, bounds, matrix)));
                }
                _ => {}
            }
        }
        let is_room = |solid: &Solid| middles.iter().all(|middle| solid.boxed(*middle).is_some());
        solids.retain(|solid| !is_room(solid));
        solids
    }
}

pub(crate) struct Solid {
    mesh: Arc<Mesh>,
    inverse: Mat4,
    low: Vec3,
    high: Vec3,
}

impl Solid {
    fn new(mesh: &Arc<Mesh>, [low, high]: [Vec3; 2], matrix: Mat4) -> Option<Self> {
        let inverse = matrix.inverse();
        inverse.is_finite().then(|| Self { mesh: mesh.clone(), inverse, low, high })
    }

    fn boxed(&self, point: Vec3) -> Option<Vec3> {
        let at = self.inverse.transform_point3(point);
        (at.cmpge(self.low).all() && at.cmple(self.high).all()).then_some(at)
    }

    pub(crate) fn holds(&self, point: Vec3) -> bool {
        let Some(at) = self.boxed(point) else { return false };
        let along = Vec3::new(0.577, 0.211, 0.789);
        let corner = |index: u32| self.mesh.positions[index as usize];
        let crossed = |&&[a, b, c]: &&[u32; 3]| crosses(at, along, [corner(a), corner(b), corner(c)]);
        self.mesh.indices.as_chunks::<3>().0.iter().filter(crossed).count() % 2 == 1
    }
}

fn crosses(from: Vec3, along: Vec3, [a, b, c]: [Vec3; 3]) -> bool {
    let (first, second) = (b - a, c - a);
    let across = along.cross(second);
    let scale = first.dot(across);
    if scale == 0.0 {
        return false;
    }
    let offset = from - a;
    let u = offset.dot(across) / scale;
    let turned = offset.cross(first);
    let v = along.dot(turned) / scale;
    u >= 0.0 && v >= 0.0 && u + v <= 1.0 && second.dot(turned) / scale > 0.0
}

pub(crate) fn point(value: &Value) -> Option<Vec3> {
    let axis = |index: usize| Some(value.get(index)?.as_f64()? as f32);
    Some(Vec3::new(axis(0)?, axis(1)?, axis(2)?))
}

pub(crate) fn picture_size((width, height): (f32, f32), short_side: u32) -> (u32, u32) {
    let scale = short_side as f32 / width.min(height).max(1.0);
    let even = |side: f32| ((side * scale * 0.5).round().max(1.0) as u32) * 2;
    (even(width), even(height))
}

fn source_of(fields: &mut Map<String, Value>, wanted: &[String], things: &mut Vec<Thing>) -> Source {
    let src = fields.get("src").and_then(Value::as_str).map(str::to_owned);
    let label = label_of(fields, src.as_deref());
    let cut = Cut::read(fields).unwrap_or_default();
    let mut given: Vec<Thing> = match fields.remove("watch") {
        Some(Value::Array(entries)) => entries.iter().filter_map(Thing::read).collect(),
        _ => Vec::new(),
    };
    if given.is_empty() && wanted.contains(&label) {
        let front = fields.get("matrix").and_then(Value::as_array).and_then(|matrix| {
            let axis = |index: usize| Some(matrix.get(index)?.as_f64()? as f32);
            Some(Vec3::new(axis(8)?, axis(9)?, axis(10)?))
        });
        given.push(Thing::new(&label, front.unwrap_or(Vec3::ZERO)));
    }
    let asks = given
        .into_iter()
        .map(|thing| {
            let node = thing.node.clone();
            let index = match things.iter().position(|known| known.name == thing.name) {
                Some(index) => {
                    things[index].join(thing);
                    index
                }
                None => {
                    things.push(thing);
                    things.len() - 1
                }
            };
            (index, node)
        })
        .collect();
    Source { label, src, cut, asks }
}

fn label_of(fields: &Map<String, Value>, src: Option<&str>) -> String {
    if let Some(stem) = src.and_then(|src| Path::new(src).file_stem()) {
        return stem.to_string_lossy().into_owned();
    }
    let word = |key: &str| fields.get(key).and_then(Value::as_str);
    let component = word("component").or_else(|| word("kind")).unwrap_or("Mesh");
    word("geometry").map_or_else(|| component.to_owned(), |geometry| format!("{component} {geometry}"))
}

fn make_plain(fields: &mut Map<String, Value>) {
    for key in ["subdivide", "fur", "decals", "lights"] {
        fields.remove(key);
    }
    if fields.get("map").is_some_and(is_painted) {
        fields.remove("map");
    }
    if let Some(material) = fields.get_mut("material") {
        make_plain_material(material);
    }
    if let Some(Value::Object(overrides)) = fields.get_mut("materialOverrides") {
        overrides.values_mut().for_each(make_plain_material);
    }
}

fn make_plain_material(material: &mut Value) {
    if let Some(fields) = material.as_object_mut() {
        fields.retain(|key, value| {
            MATERIAL_FIELDS.contains(&key.as_str()) && !(key.as_str() == "map" && is_painted(value))
        });
    }
}

fn is_painted(map: &Value) -> bool {
    map.is_object() && !map.get("src").is_some_and(Value::is_string)
}

fn drawn_parts(
    sources: &[Source],
    found: Vec<(usize, Object)>,
    things: &[Thing],
    assets: &SceneAssets,
) -> Result<Vec<(Class, Object)>, ReadError> {
    let mut shares: Vec<(usize, Option<Vec<NodeShare>>)> = Vec::new();
    let mut current = usize::MAX;
    let mut part = 0;
    let mut drawn = Vec::with_capacity(found.len());
    for (index, mut object) in found {
        let source = &sources[index];
        if index != current {
            (current, part) = (index, 0);
            shares = node_shares(source, things, assets)?;
        }
        let mut whole = Vec::new();
        let mut faces: Vec<(usize, &[bool])> = Vec::new();
        for (thing, parts) in &shares {
            match parts.as_ref().map(|parts| parts.get(part)) {
                None | Some(Some(NodeShare::Whole)) => whole.push(*thing),
                Some(Some(NodeShare::Faces(held))) => faces.push((*thing, held)),
                Some(Some(NodeShare::Nothing) | None) => {}
            }
        }
        part += 1;
        if let Object::Points { shader, .. } = &mut object {
            *shader = None;
        }
        let pieces = if faces.is_empty() { vec![(whole, object)] } else { split(&object, &whole, &faces) };
        for (mut held, piece) in pieces {
            held.sort_unstable();
            held.dedup();
            if draws(&piece, !held.is_empty()) {
                let label = held.last().map_or_else(|| source.label.clone(), |&thing| things[thing].name.clone());
                drawn.push((Class { label, things: held }, piece));
            }
        }
    }
    Ok(drawn)
}

type ThingShares = (usize, Option<Vec<NodeShare>>);

fn node_shares(source: &Source, things: &[Thing], assets: &SceneAssets) -> Result<Vec<ThingShares>, ReadError> {
    source
        .asks
        .iter()
        .map(|(thing, node)| {
            let Some(node) = node else { return Ok((*thing, None)) };
            let name = &things[*thing].name;
            let Some(src) = &source.src else {
                return Err(ReadError::Watch(format!(
                    "watch \"{name}\": node \"{node}\" needs a <Mesh src>, not {}",
                    source.label
                )));
            };
            let asset = assets.model_asset(src).map_err(|error| ReadError::Picture(error.message().to_owned()))?;
            let parts = asset
                .under_node(node, source.cut.as_ref())
                .map_err(|error| ReadError::Watch(format!("watch \"{name}\": {}", error.message())))?;
            Ok((*thing, Some(parts)))
        })
        .collect()
}

fn split(object: &Object, whole: &[usize], faces: &[(usize, &[bool])]) -> Vec<(Vec<usize>, Object)> {
    let (Object::Mesh { mesh, .. } | Object::InstancedMesh { mesh, .. }) = object else {
        return vec![(whole.to_vec(), object.clone())];
    };
    let mut groups: BTreeMap<Vec<usize>, Vec<u32>> = BTreeMap::new();
    for (index, corners) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        let mut held = whole.to_vec();
        held.extend(faces.iter().filter(|(_, picked)| picked.get(index) == Some(&true)).map(|(thing, _)| *thing));
        groups.entry(held).or_default().extend(corners);
    }
    groups
        .into_iter()
        .map(|(held, indices)| {
            let mut part = Mesh::clone(mesh);
            part.indices = indices;
            (held, with_mesh(object, Arc::new(part)))
        })
        .collect()
}

fn with_mesh(object: &Object, part: Arc<Mesh>) -> Object {
    let mut object = object.clone();
    if let Object::Mesh { mesh, .. } | Object::InstancedMesh { mesh, .. } = &mut object {
        *mesh = part;
    }
    object
}

fn draws(object: &Object, watched: bool) -> bool {
    let covers = |material: &Material| {
        let fades = matches!(material.alpha_mode, AlphaMode::Auto | AlphaMode::Blend);
        material.shadow_catcher.is_none()
            && (watched || material.transmission <= SEE_THROUGH)
            && !(fades && material.color.w < DRAWN_OPACITY)
    };
    let hides = |blending: Blending| watched || blending == Blending::Normal;
    match object {
        Object::Mesh { mesh, material, .. } => !mesh.indices.is_empty() && covers(material),
        Object::InstancedMesh { mesh, material, instances, .. } => {
            !mesh.indices.is_empty() && !instances.is_empty() && covers(material)
        }
        Object::Line { color, .. } | Object::LineSegments { color, .. } => color.w >= DRAWN_OPACITY,
        Object::Points { positions, color, blending, .. } => {
            !positions.is_empty() && color.w >= DRAWN_OPACITY && hides(*blending)
        }
        Object::Sprite { color, blending, .. } => color.w >= DRAWN_OPACITY && hides(*blending),
        Object::Reflector { .. } => true,
        Object::ContactShadows { .. } | Object::Volume(_) => false,
    }
}

fn mesh_bounds(mesh: &Mesh) -> Option<[Vec3; 2]> {
    let mut bounds = None;
    mesh.indices.iter().for_each(|&index| reach(&mut bounds, mesh.positions[index as usize]));
    bounds
}

fn reach(bounds: &mut Option<[Vec3; 2]>, point: Vec3) {
    *bounds = Some(bounds.map_or([point; 2], |[low, high]| [low.min(point), high.max(point)]));
}

fn widen(bounds: &mut Option<[Vec3; 2]>, object: &Object) {
    match object {
        Object::Mesh { mesh, matrix, .. } => {
            for &index in &mesh.indices {
                reach(bounds, matrix.transform_point3(mesh.positions[index as usize]));
            }
        }
        Object::InstancedMesh { mesh, matrix, instances, .. } => {
            let Some([low, high]) = mesh_bounds(mesh) else { return };
            for instance in instances {
                let placed = *matrix * instance.matrix;
                corners(low, high).into_iter().for_each(|corner| reach(bounds, placed.transform_point3(corner)));
            }
        }
        Object::Line { points, matrix, .. } | Object::Points { positions: points, matrix, .. } => {
            points.iter().for_each(|&point| reach(bounds, matrix.transform_point3(point)));
        }
        Object::LineSegments { segments, matrix, .. } => {
            segments.as_flattened().iter().for_each(|&point| reach(bounds, matrix.transform_point3(point)));
        }
        Object::Sprite { position, matrix, .. } => reach(bounds, matrix.transform_point3(*position)),
        Object::Reflector { width, depth, matrix, .. } => {
            let half = Vec3::new(*width, 0.0, *depth) * 0.5;
            corners(-half, half).into_iter().for_each(|corner| reach(bounds, matrix.transform_point3(corner)));
        }
        Object::ContactShadows { .. } | Object::Volume(_) => {}
    }
}

pub(crate) fn corners(low: Vec3, high: Vec3) -> [Vec3; 8] {
    std::array::from_fn(|index| {
        let side = |bit: usize, low: f32, high: f32| if index & bit == 0 { low } else { high };
        Vec3::new(side(1, low.x, high.x), side(2, low.y, high.y), side(4, low.z, high.z))
    })
}

fn ids(scene: &Scene, (width, height): (u32, u32), threads: usize) -> Result<Vec<u8>, String> {
    let image = supermotion_3d::render(scene, width, height, threads).map_err(|error| error.message().to_owned())?;
    Ok(image.rgba.as_chunks::<4>().0.iter().map(|pixel| pixel[0]).collect())
}

fn widened(mut camera: Camera) -> Camera {
    let half = (camera.fov_y_degrees.to_radians() * 0.5).tan();
    camera.fov_y_degrees = (half * 2.0).atan().to_degrees() * 2.0;
    camera.ortho_height = camera.ortho_height.map(|height| height * 2.0);
    camera.ortho_width = camera.ortho_width.map(|width| width * 2.0);
    camera.lens_shift *= 0.5;
    camera.projection_matrix =
        camera.projection_matrix.map(|matrix| Mat4::from_scale(Vec3::new(0.5, 0.5, 1.0)) * matrix);
    camera
}

fn in_picture(camera: &Camera, aspect: f32, point: Vec3) -> bool {
    let forward = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
    let right = forward.cross(camera.up).normalize_or(Vec3::X);
    let offset = point - camera.position;
    let view = Vec3::new(offset.dot(right), offset.dot(right.cross(forward)), -offset.dot(forward));
    let clip = camera.projection(aspect) * view.extend(1.0);
    clip.w > 0.0 && clip.x.abs() <= clip.w && clip.y.abs() <= clip.w
}

fn count(
    index: usize,
    classes: &[Class],
    full: &[u8],
    near: Option<&[u8]>,
    wide: Option<&[u8]>,
    (width, height): (usize, usize),
) -> Sight {
    let holds = |id: u8| id == 0 || classes.get(usize::from(id) - 1).is_some_and(|class| class.things.contains(&index));
    let in_wide = |x: usize, y: usize| wide.is_some_and(|wide| wide[(y + height / 2) * width * 2 + x + width / 2] != 0);
    let mut alone = 0usize;
    let mut pixels = Vec::new();
    let mut hiders: BTreeMap<u8, usize> = BTreeMap::new();
    let mut area: Option<[usize; 4]> = None;
    for y in 0..height {
        for x in 0..width {
            let at = y * width + x;
            if !near.map_or_else(|| in_wide(x, y), |near| near[at] != 0) {
                continue;
            }
            alone += 1;
            area = Some(area.map_or([x, y, x + 1, y + 1], |[left, top, right, bottom]| {
                [left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)]
            }));
            if holds(full[at]) {
                pixels.push(at);
            } else {
                *hiders.entry(full[at]).or_default() += 1;
            }
        }
    }
    let (inside, edge) = match wide {
        Some(wide) => outside(wide, (width, height)),
        None => (if alone == 0 { f64::NAN } else { 1.0 }, None),
    };
    let hider = hiders.into_iter().max_by_key(|&(id, count)| (count, std::cmp::Reverse(id))).map(|(id, _)| {
        classes.get(usize::from(id) - 1).map_or_else(|| "other things".to_owned(), |class| class.label.clone())
    });
    Sight {
        visible: (alone >= MIN_PIXELS).then_some(pixels.len() as f64 / alone as f64),
        inside,
        size: alone as f64 / (width * height) as f64,
        bounds: area.map(|[left, top, right, bottom]| {
            [
                left as f64 / width as f64,
                top as f64 / height as f64,
                right as f64 / width as f64,
                bottom as f64 / height as f64,
            ]
        }),
        edge,
        hider,
        pixels,
    }
}

fn outside(wide: &[u8], (width, height): (usize, usize)) -> (f64, Option<&'static str>) {
    let mut sides = [0usize; 4];
    let (mut total, mut within) = (0usize, 0usize);
    for (at, _) in wide.iter().enumerate().filter(|(_, id)| **id != 0) {
        let (x, y) = (at % (width * 2), at / (width * 2));
        let past = [x < width / 2, x >= width / 2 + width, y < height / 2, y >= height / 2 + height];
        total += 1;
        within += usize::from(!past.contains(&true));
        for (side, past) in sides.iter_mut().zip(past) {
            *side += usize::from(past);
        }
    }
    let edge = (0..4).rev().max_by_key(|&side| sides[side]).filter(|&side| sides[side] > 0).map(|side| EDGES[side]);
    (if total == 0 { f64::NAN } else { within as f64 / total as f64 }, edge)
}
