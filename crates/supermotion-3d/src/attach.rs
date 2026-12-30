use std::sync::Arc;

use glam::Mat4;
use serde_json::{Map, Value, json};

use crate::error::{Error, Result};
use crate::json::{Assets, ModelRequest, baked_placement, hierarchy, light, object, placement, text, vec3};
use crate::model::ModelAsset;
use crate::scene::check_transform;

const MAX_LEVELS: usize = 4;
const NODE_GROUP: &str = "nodeGroup";

struct Rig {
    asset: Arc<ModelAsset>,
    world: Vec<Mat4>,
}

struct Space {
    matrix: Mat4,
    watch: Vec<Value>,
    level: usize,
    rig: Option<Rig>,
}

#[derive(Default)]
struct Flat {
    objects: Vec<Value>,
    lights: Vec<Value>,
}

pub fn flatten_children(scene: &mut Value, assets: &mut dyn Assets) -> Result<()> {
    let Some(Value::Array(objects)) = scene.get_mut("objects") else { return Ok(()) };
    if !objects.iter().any(|object| object.get("children").is_some() || is_node_group(object)) {
        return Ok(());
    }
    let mut flat = Flat::default();
    for object in std::mem::take(objects) {
        add(object, None, assets, &mut flat)?;
    }
    *objects = flat.objects;
    match scene.get_mut("lights") {
        Some(Value::Array(lights)) => lights.extend(flat.lights),
        _ => scene["lights"] = Value::Array(flat.lights),
    }
    Ok(())
}

pub fn posed_nodes(asset: &ModelAsset, posing: &Value) -> Result<Vec<(String, Mat4)>> {
    let fields = object(posing, "a model pose")?;
    let matrix = placement(fields)?;
    let world = asset.world_matrices(&ModelRequest::read(fields, matrix)?.posing())?;
    let named = asset.nodes.iter().zip(world);
    Ok(named.filter_map(|(node, world)| Some((node.name.as_deref()?.to_owned(), matrix * world))).collect())
}

fn is_node_group(object: &Value) -> bool {
    object.get("kind").is_some_and(|kind| kind == NODE_GROUP)
}

fn in_mesh(error: Error) -> Error {
    Error::new(format!("Mesh: {}", error.message()))
}

fn in_group(error: Error) -> Error {
    Error::new(format!("Group3D: {}", error.message()))
}

fn take_list(fields: &mut Map<String, Value>, key: &str) -> Vec<Value> {
    match fields.remove(key) {
        Some(Value::Array(list)) => list,
        _ => Vec::new(),
    }
}

fn add(object: Value, space: Option<&Space>, assets: &mut dyn Assets, flat: &mut Flat) -> Result<()> {
    let grouped = is_node_group(&object);
    let mut fields = match object {
        Value::Object(fields) => fields,
        other => {
            flat.objects.push(other);
            return Ok(());
        }
    };
    if grouped {
        return match node_space(&mut fields, space).map_err(in_group)? {
            Some(space) => add_all(fields, &space, assets, flat),
            None => Ok(()),
        };
    }
    if let Some(space) = space {
        space.place(&mut fields)?;
    }
    let children = match fields.remove("children") {
        Some(Value::Object(children)) => children,
        _ => {
            flat.objects.push(Value::Object(fields));
            return Ok(());
        }
    };
    let level = space.map_or(0, |space| space.level) + 1;
    let space = model_space(&fields, level, assets).map_err(in_mesh)?;
    flat.objects.push(Value::Object(fields));
    match space {
        Some(space) => add_all(children, &space, assets, flat),
        None => Ok(()),
    }
}

fn add_all(mut held: Map<String, Value>, space: &Space, assets: &mut dyn Assets, flat: &mut Flat) -> Result<()> {
    for light in take_list(&mut held, "lights") {
        flat.lights.push(space.light(light)?);
    }
    for object in take_list(&mut held, "objects") {
        add(object, Some(space), assets, flat)?;
    }
    Ok(())
}

fn model_space(fields: &Map<String, Value>, level: usize, assets: &mut dyn Assets) -> Result<Option<Space>> {
    if fields.get("kind").is_none_or(|kind| kind != "model") {
        return Err(Error::new("children need a model file (src)"));
    }
    if fields.get("instances").is_some_and(|value| !value.is_null()) {
        return Err(Error::new("children cannot be used with instances"));
    }
    if level > MAX_LEVELS {
        return Err(Error::new(format!("models with children nest up to {MAX_LEVELS} levels deep")));
    }
    let Some(matrix) = baked_placement(fields, assets)? else { return Ok(None) };
    let asset = hierarchy(text(fields.get("src"), "model src")?, assets)?;
    let request = ModelRequest::read(fields, matrix)?.with_baked(fields, assets)?;
    let world = asset.world_matrices(&request.posing())?;
    let watch = fields.get("watch").and_then(Value::as_array).into_iter().flatten();
    let watch = watch.filter(|entry| entry.get("node").is_none()).cloned().collect();
    Ok(Some(Space { matrix, watch, level, rig: Some(Rig { asset, world }) }))
}

fn node_space(group: &mut Map<String, Value>, space: Option<&Space>) -> Result<Option<Space>> {
    let space = space.ok_or_else(|| Error::new("node needs a <Mesh src> around it"))?;
    let rig = space.rig.as_ref().ok_or_else(|| Error::new("node cannot be set inside another Group3D with node"))?;
    let node = rig.asset.named_nodes("node", text(group.get("node"), "node")?)?[0];
    let posed = space.matrix * placement(group)? * rig.world[node];
    if posed.is_finite() && check_transform(&posed).is_err() {
        return Ok(None);
    }
    let matrix = match group.get("nodeScale").filter(|value| !value.is_null()) {
        None => posed,
        Some(value) if value == "keep" => posed,
        Some(value) if value == "ignore" => unscaled(posed),
        Some(value) => return Err(Error::new(format!("nodeScale must be \"keep\" or \"ignore\", not {value}"))),
    };
    Ok(Some(Space { matrix, watch: space.watched(group)?, level: space.level, rig: None }))
}

fn unscaled(matrix: Mat4) -> Mat4 {
    let x = matrix.x_axis.truncate().normalize();
    let y = matrix.y_axis.truncate().reject_from_normalized(x).normalize_or(x.any_orthonormal_vector());
    Mat4::from_cols(x.extend(0.0), y.extend(0.0), x.cross(y).extend(0.0), matrix.w_axis)
}

impl Space {
    fn place(&self, fields: &mut Map<String, Value>) -> Result<()> {
        let matrix = self.matrix * placement(fields)?;
        fields.insert("matrix".to_owned(), json!(matrix.to_cols_array()));
        let watch = self.watched(fields)?;
        if !watch.is_empty() {
            fields.insert("watch".to_owned(), Value::Array(watch));
        }
        Ok(())
    }

    fn watched(&self, fields: &mut Map<String, Value>) -> Result<Vec<Value>> {
        let mut watch = self.watch.clone();
        for mut entry in take_list(fields, "watch") {
            if let Some(front) = entry.get_mut("front") {
                let turned = self.matrix.transform_vector3(vec3(Some(front), "watch front")?);
                *front = json!(turned.to_array());
            }
            watch.push(entry);
        }
        Ok(watch)
    }

    fn light(&self, mut value: Value) -> Result<Value> {
        let held = light(&value).map_err(|error| Error::new(format!("Light: {}", error.message())))?;
        for (key, at) in [("position", held.position), ("target", held.target)] {
            value[key] = json!(self.matrix.transform_point3(at).to_array());
        }
        Ok(value)
    }
}
