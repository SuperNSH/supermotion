use std::collections::BTreeMap;
use std::sync::Arc;

use glam::Mat4;
use serde_json::{Map, Value};

use super::{
    Assets, ModelPart, ModelRequest, Surface, apply_material_overrides, baked_placement, check_projection, flag,
    hierarchy, material, object, object_id, placement, push_decals, push_fur, subdivided_parts, subdivision, text,
};
use crate::error::{Error, Result};
use crate::model::{ModelAsset, Posing};
use crate::parallel;
use crate::scene::{Instance, Material, Object, check_transform};

type Fields = Map<String, Value>;

const DEFAULT_STEP: f64 = 1.0 / 60.0;
const POSED_BY: [&str; 5] = ["animations", "variant", "reach", "lookAt", "hide"];
const DRAWN_BY: [&str; 3] = ["matrix", "materialOverrides", "objectId"];
const CLIP_FIELDS: [&str; 4] = ["animation", "animationTime", "animationLoop", "animations"];
const LOOK_FIELDS: [&str; 5] = ["instances", "material", "materialOverrides", "decals", "fur"];

struct Group<'a> {
    pose: usize,
    overrides: Option<&'a Value>,
    id: u8,
    placements: Vec<Mat4>,
}

pub(super) fn of(fields: &Fields) -> Option<&Fields> {
    let instances = fields.get("instances")?.as_object()?;
    set(instances, "copies").map(|_| instances)
}

pub(super) fn draw(
    fields: &Fields,
    instances: &Fields,
    id: u8,
    assets: &mut dyn Assets,
    objects: &mut Vec<Object>,
    ids: &mut Vec<u8>,
) -> Result<()> {
    draw_with(&ModelAsset::pose, fields, instances, id, assets, objects, ids)
}

fn draw_with(
    pose: &(impl Fn(&ModelAsset, &Posing<'_>) -> Result<Vec<ModelPart>> + Sync),
    fields: &Fields,
    instances: &Fields,
    id: u8,
    assets: &mut dyn Assets,
    objects: &mut Vec<Object>,
    ids: &mut Vec<u8>,
) -> Result<()> {
    if set(fields, "lights").is_some_and(|value| value != &Value::Bool(false)) {
        return Err(Error::new("model lights cannot be used with instances that have poses"));
    }
    if fields.get("kind").and_then(Value::as_str) != Some("model") {
        return Err(Error::new("instances with poses, materials or ids need a Mesh with a model file (src)"));
    }
    let step = pose_step(fields)?;
    let src = text(fields.get("src"), "model src")?;
    let list = set(instances, "copies").and_then(Value::as_array);
    let list = list.ok_or_else(|| Error::new("instances.copies must be a list"))?;
    let Some(matrix) = baked_placement(fields, assets)? else { return Ok(()) };
    if list.is_empty() {
        return Ok(());
    }
    let mut entries = Vec::with_capacity(list.len());
    for value in list {
        let entry = object(value, "instances entry")?;
        entries.push((value, entry, posing_fields(fields, entry)?));
    }
    let mut requests: Vec<ModelRequest<'_>> = Vec::new();
    let mut groups: Vec<Group<'_>> = Vec::new();
    let mut posed_at = BTreeMap::new();
    let mut drawn_at = BTreeMap::new();
    for (value, entry, posing) in &entries {
        let placed = matrix * placement(entry)?;
        check_transform(&placed)?;
        let mut request = ModelRequest::read(posing, placed)?;
        for layer in &mut request.layers {
            layer.seconds = snapped(layer.seconds, step);
        }
        let key = format!("{:?}", request.posing());
        let pose = *posed_at.entry(key).or_insert_with(|| {
            requests.push(request);
            requests.len() - 1
        });
        let overrides = set(entry, "materialOverrides").or_else(|| set(fields, "materialOverrides"));
        let id = match object_id(value)? {
            0 => id,
            own => own,
        };
        let group = *drawn_at.entry((pose, overrides.map(Value::to_string), id)).or_insert_with(|| {
            groups.push(Group { pose, overrides, id, placements: Vec::new() });
            groups.len() - 1
        });
        groups[group].placements.push(placed);
    }
    let asset = hierarchy(src, assets)?;
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let mut posed = parallel::map(requests.len(), threads, |at| pose(&asset, &requests[at].posing()).map(Arc::new))
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    let levels = subdivision(fields)?;
    if levels > 0 {
        for parts in &mut posed {
            *parts = subdivided_parts(parts, levels, assets)?;
        }
    }
    let shared = match set(fields, "material") {
        Some(value) => Some(material(Some(value), assets)?),
        None => None,
    };
    let laid = match set(fields, "decals") {
        Some(_) => Some(rest(fields, src, levels, assets)?),
        None => None,
    };
    let casts = flag(fields.get("castShadow"), "castShadow", true)?;
    let receives = flag(fields.get("receiveShadow"), "receiveShadow", true)?;
    for Group { pose, overrides, id, placements } in groups {
        let parts = &posed[pose];
        let mut materials: Vec<Material> =
            parts.iter().map(|part| shared.clone().unwrap_or_else(|| part.material.clone())).collect();
        apply_material_overrides(overrides, parts, &mut materials, assets)?;
        let first = objects.len();
        for (part, material) in parts.iter().zip(&materials) {
            check_projection(&part.mesh, material)?;
            let instance = |placed: &Mat4| Instance { matrix: *placed * part.matrix, ..Instance::default() };
            objects.push(Object::InstancedMesh {
                mesh: part.mesh.clone(),
                matrix: Mat4::IDENTITY,
                material: material.clone(),
                instances: placements.iter().map(instance).collect(),
            });
        }
        push_fur(first, fields, assets, objects)?;
        if let Some((rest, single)) = &laid {
            let surfaces: Vec<Surface<'_>> = rest
                .iter()
                .zip(parts.iter())
                .zip(&materials)
                .map(|((rest, posed), material)| Surface {
                    rest: (&rest.mesh, rest.matrix),
                    posed: (&posed.mesh, posed.matrix),
                    material,
                })
                .collect();
            for &placed in &placements {
                push_decals(&surfaces, placed, Mat4::IDENTITY, single, assets, objects)?;
            }
        }
        for object in &mut objects[first..] {
            if let Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } = object {
                material.cast_shadow &= casts;
                material.receive_shadow &= receives;
            }
        }
        ids.resize(objects.len(), id);
    }
    Ok(())
}

fn rest(fields: &Fields, src: &str, levels: u32, assets: &mut dyn Assets) -> Result<(Arc<Vec<ModelPart>>, Fields)> {
    let mut parts = assets.model(src)?;
    if levels > 0 {
        parts = subdivided_parts(&parts, levels, assets)?;
    }
    let mut single = fields.clone();
    single.remove("instances");
    Ok((parts, single))
}

fn posing_fields(fields: &Fields, entry: &Fields) -> Result<Fields> {
    if let Some(name) = entry.keys().find(|name| !POSED_BY.iter().chain(&DRAWN_BY).any(|known| known == name)) {
        let known: Vec<&str> = DRAWN_BY.iter().chain(&POSED_BY).copied().collect();
        return Err(Error::new(format!("an instances entry takes {}, not \"{name}\"", known.join(", "))));
    }
    if set(entry, "hide").is_some_and(|value| value.as_array().is_none_or(|names| !names.is_empty())) {
        return Err(Error::new("an instances entry cannot hide parts yet: a Mesh has no hide"));
    }
    let own_clips = set(entry, "animations").is_some();
    let kept = |name: &str| !LOOK_FIELDS.contains(&name) && !(own_clips && CLIP_FIELDS.contains(&name));
    let mut posing: Fields =
        fields.iter().filter(|(name, _)| kept(name)).map(|(name, value)| (name.clone(), value.clone())).collect();
    for name in POSED_BY {
        if let Some(value) = set(entry, name) {
            posing.insert(name.to_owned(), value.clone());
        }
    }
    Ok(posing)
}

fn pose_step(fields: &Fields) -> Result<f64> {
    let Some(value) = set(fields, "poseStep") else { return Ok(DEFAULT_STEP) };
    value
        .as_f64()
        .filter(|step| *step >= 0.0 && step.is_finite())
        .ok_or_else(|| Error::new(format!("poseStep must be 0 or above, not {value}")))
}

fn snapped(seconds: f32, step: f64) -> f32 {
    if step == 0.0 { seconds } else { ((f64::from(seconds) / step).round() * step) as f32 }
}

fn set<'a>(fields: &'a Fields, name: &str) -> Option<&'a Value> {
    fields.get(name).filter(|value| !value.is_null())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::gltf_model::load_asset;
    use crate::json::parse_scene;
    use crate::render::render;
    use crate::scene::{Scene, Texture};

    const HEAD: &str = r#""camera":{"position":[0,0,14],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"none","lights":[{"type":"directional","color":[1,1,1],"intensity":2,"position":[3,4,9],"target":[0,0,0]}],"antialias":1"#;
    const COPIES: [(&str, &str); 8] = [
        ("Slide", r#""animations":[{"clip":"Slide","time":0.25}]"#),
        ("Spin", r#""animations":[{"clip":"Spin","time":0.25}]"#),
        ("Slide later", r#""animations":[{"clip":"Slide","time":0.75}]"#),
        ("both", r#""animations":[{"clip":"Slide","time":0.5},{"clip":"Spin","time":0.5,"weight":0.5}]"#),
        ("still", r#""objectId":7"#),
        ("coloured", r#""animations":[{"clip":"Spin","time":0.75}],"materialOverrides":{"0":{"color":[0,0.4,1,1]}}"#),
        ("looking", r#""lookAt":[{"node":"Slider","target":[0,3,6],"weight":1}]"#),
        ("Slide again", r#""animations":[{"clip":"Slide","time":0.25}]"#),
    ];

    struct Slider(Arc<ModelAsset>);

    impl Slider {
        fn new() -> Result<Self> {
            let file = include_bytes!("../../../supermotion/tests/fixtures/three/slider.gltf");
            load_asset(file).map(|asset| Self(Arc::new(asset)))
        }
    }

    impl Assets for Slider {
        fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
            self.0.evaluate(None, 0.0, false).map(Arc::new)
        }

        fn model_asset(&mut self, _src: &str) -> Result<Option<Arc<ModelAsset>>> {
            Ok(Some(self.0.clone()))
        }

        fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
            Err(Error::new(format!("no texture {src}")))
        }
    }

    fn placed(at: usize) -> String {
        let matrix = Mat4::from_rotation_translation(
            glam::Quat::from_rotation_z(0.2 * at as f32),
            glam::Vec3::new((at % 4) as f32 * 2.5 - 4.5, (at / 4) as f32 * 3.0 - 1.5, 0.1 * at as f32),
        );
        serde_json::to_string(&matrix.to_cols_array()).expect("numbers")
    }

    fn scene(objects: &str) -> Result<Scene> {
        parse_scene(&format!(r#"{{{HEAD},"objects":[{objects}]}}"#), &mut Slider::new()?)
    }

    fn posed(copies: &[String], more: &str) -> String {
        let list = copies.join(",");
        format!(r#"{{"kind":"model","src":"slider.gltf","instances":{{"copies":[{list}]}}{more}}}"#)
    }

    fn message(object: &str) -> String {
        scene(object).err().expect("refused").message().to_owned()
    }

    #[test]
    fn copies_match_singles() -> Result<()> {
        let fields = |at: usize| format!(r#""matrix":{},{}"#, placed(at), COPIES[at].1);
        let copies: Vec<String> = (0..COPIES.len()).map(|at| format!("{{{}}}", fields(at))).collect();
        let singles: Vec<String> =
            (0..COPIES.len()).map(|at| format!(r#"{{"kind":"model","src":"slider.gltf",{}}}"#, fields(at))).collect();
        let together = scene(&posed(&copies, ""))?;
        let apart = scene(&singles.join(","))?;
        assert_eq!((together.objects.len(), apart.objects.len()), (7, 8), "two copies have one pose");
        let wanted = render(&apart, 160, 120, 1)?;
        for threads in [1, 4] {
            assert!(render(&together, 160, 120, threads)?.rgba == wanted.rgba, "{threads} threads");
        }
        for (at, (name, _)) in COPIES.iter().enumerate() {
            let mut fewer = singles.clone();
            fewer.remove(at);
            assert!(render(&scene(&fewer.join(","))?, 160, 120, 1)?.rgba != wanted.rgba, "{name} is in the picture");
        }
        Ok(())
    }

    #[test]
    fn copies_share_poses() -> Result<()> {
        let list: Vec<String> = (0..60)
            .map(|at| {
                let time = (at % 5) as f64 * 0.2 + (at % 3) as f64 * 0.003;
                format!(r#"{{"matrix":{},"animations":[{{"clip":"Slide","time":{time}}}]}}"#, placed(at % 8))
            })
            .collect();
        for (more, poses) in [("", 5), (r#","poseStep":0"#, 15)] {
            let value: Value = serde_json::from_str(&posed(&list, more)).expect("JSON");
            let fields = value.as_object().expect("an object");
            let calls = AtomicUsize::new(0);
            let pose = |asset: &ModelAsset, posing: &Posing<'_>| {
                calls.fetch_add(1, Ordering::Relaxed);
                asset.pose(posing)
            };
            let (mut objects, mut ids) = (Vec::new(), Vec::new());
            let instances = of(fields).expect("copies");
            draw_with(&pose, fields, instances, 3, &mut Slider::new()?, &mut objects, &mut ids)?;
            assert_eq!(calls.load(Ordering::Relaxed), poses);
            assert_eq!(ids, vec![3; poses]);
            let drawn: usize = objects
                .iter()
                .map(|object| match object {
                    Object::InstancedMesh { instances, .. } => instances.len(),
                    _ => 0,
                })
                .sum();
            assert_eq!(drawn, 60);
        }
        Ok(())
    }

    #[test]
    fn a_copy_overrides_the_pose_of_its_mesh() -> Result<()> {
        let object = |entry: &str| {
            format!(
                r#"{{"kind":"model","src":"slider.gltf","animation":"Slide","animationTime":0.25,"objectId":2,"instances":{{"copies":[{entry}]}}}}"#
            )
        };
        let first = |entry: &str| -> Result<(Mat4, Vec<u8>)> {
            let scene = scene(&object(entry))?;
            let Object::InstancedMesh { instances, .. } = &scene.objects[0] else { panic!("an instanced mesh") };
            Ok((instances[0].matrix, scene.object_ids.clone()))
        };
        let (shared, ids) = first("{}")?;
        assert_ne!(shared, Mat4::IDENTITY);
        assert_eq!(ids, [2]);
        let (own, ids) = first(r#"{"animations":[{"clip":"Slide","time":0}],"objectId":9}"#)?;
        assert_ne!(own, shared);
        assert_eq!(ids, [9]);
        Ok(())
    }

    #[test]
    fn a_copy_that_cannot_be_posed_says_why() {
        let one = |entry: &str| message(&posed(&[entry.to_owned()], ""));
        assert_eq!(one(r#"{"hide":["Hat"]}"#), "Mesh: an instances entry cannot hide parts yet: a Mesh has no hide");
        assert_eq!(
            one(r#"{"color":"red"}"#),
            "Mesh: an instances entry takes matrix, materialOverrides, objectId, animations, variant, reach, lookAt, hide, not \"color\""
        );
        assert!(one(r#"{"animations":[{"clip":"Fly","time":0}]}"#).contains("Fly"));
        assert_eq!(
            message(&posed(&["{}".to_owned()], r#","poseStep":-1"#)),
            "Mesh: poseStep must be 0 or above, not -1"
        );
        let lit = posed(&["{}".to_owned()], "").replace(r#""kind":"model""#, r#""kind":"model","lights":true"#);
        assert_eq!(message(&lit), "Mesh: model lights cannot be used with instances that have poses");
        let boxes = r#"{"kind":"mesh","geometry":"box","instances":{"copies":[{"objectId":2}]}}"#;
        assert_eq!(message(boxes), "Mesh: instances with poses, materials or ids need a Mesh with a model file (src)");
        assert!(scene(&posed(&[r#"{"hide":[]}"#.to_owned()], "")).is_ok());
    }
}
