use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use serde_json::{Value, json};

use super::{
    effects::{Effect, Style, effects_of, styles_of},
    json::{Object, describe, integer_of, is_set, name_of, number_of, rec_of, text_or_number},
    paint::Blend,
    shapes::Shapes,
    text::TextDef,
    three::LayerTransform,
    value::{PathProp, VecProp, path_prop, prop_of, prop_or},
};
use crate::runtime_shader::decode_image_pixels;

const MAX_PRECOMP_DEPTH: usize = 16;
const MAX_PARENTS: usize = 512;
const CLOSED_ON_PATH_SINCE: [u32; 3] = [4, 4, 18];
const UNIT_COLORS_SINCE: [u32; 3] = [4, 1, 9];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MaskMode {
    Off,
    Add,
    Subtract,
    Intersect,
    Lighten,
    Darken,
    Difference,
}

pub(super) struct MaskDef {
    pub(super) mode: MaskMode,
    pub(super) inverted: bool,
    pub(super) path: PathProp,
    pub(super) opacity: VecProp,
    pub(super) expansion: VecProp,
    pub(super) feather: VecProp,
}

#[derive(Clone, Copy)]
pub(super) struct MatteKind {
    pub(super) luma: bool,
    pub(super) inverted: bool,
}

pub(super) struct LottieImage {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) rgba: Arc<Vec<u8>>,
    pub(super) premultiplied: bool,
}

pub(super) enum Content {
    Nothing,
    Adjustment { size: Option<[f64; 2]> },
    Shapes(Shapes),
    Solid { rgb: [f64; 3], size: [f64; 2] },
    Image { image: Arc<LottieImage>, size: [f64; 2] },
    Precomp { comp: Arc<Comp>, size: [f64; 2] },
    Text(Box<TextDef>),
    Camera { zoom: VecProp },
}

pub(super) struct Layer {
    pub(super) name: String,
    number: Option<i64>,
    pub(super) parent: Option<usize>,
    pub(super) in_point: f64,
    pub(super) out_point: f64,
    pub(super) start: f64,
    pub(super) stretch: f64,
    pub(super) time_remap: Option<VecProp>,
    pub(super) transform: LayerTransform,
    pub(super) masks: Vec<MaskDef>,
    pub(super) matte: Option<(MatteKind, usize)>,
    pub(super) is_matte_source: bool,
    pub(super) hidden: bool,
    pub(super) follows_path: bool,
    pub(super) in_space: bool,
    pub(super) blend: Blend,
    pub(super) effects: Vec<Effect>,
    pub(super) styles: Vec<Style>,
    pub(super) content: Content,
}

pub(super) struct Comp {
    pub(super) layers: Vec<Layer>,
}

impl Comp {
    pub(super) fn index_of(&self, number: f64) -> Option<usize> {
        self.layers.iter().position(|layer| layer.number.is_some_and(|own| own as f64 == number))
    }
}

pub(super) type FileLoader<'a> = &'a dyn Fn(&str, &str) -> Result<Vec<u8>, String>;

pub(super) struct Reader<'a> {
    assets: HashMap<String, &'a Object>,
    comps: HashMap<String, Arc<Comp>>,
    images: HashMap<String, Arc<LottieImage>>,
    active: HashSet<String>,
    load: FileLoader<'a>,
    pub(super) has_text: bool,
}

fn version_of(root: &Object) -> Option<[u32; 3]> {
    let mut parts = root.get("v")?.as_str()?.split('.').map(|part| part.parse().unwrap_or(0));
    Some([parts.next()?, parts.next().unwrap_or(0), parts.next().unwrap_or(0)])
}

fn each_shape(shapes: &mut Value, change: &dyn Fn(&mut Object)) {
    for shape in shapes.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        change(shape);
        if let Some(items) = shape.get_mut("it") {
            each_shape(items, change);
        }
    }
}

fn each_value(prop: &mut Value, change: &dyn Fn(&mut Value)) {
    let Some(k) = prop.get_mut("k") else {
        return;
    };
    let is_keyed = k.as_array().and_then(|list| list.first()).is_some_and(|first| first.get("t").is_some());
    if !is_keyed {
        return change(k);
    }
    for key in k.as_array_mut().into_iter().flatten() {
        for end in ["s", "e"] {
            if let Some(value) = key.get_mut(end) {
                change(value);
            }
        }
    }
}

fn close_path(prop: Option<&mut Value>, closed: &Value) {
    let Some(prop) = prop else {
        return;
    };
    each_value(prop, &|value| {
        let path = if value.is_array() { value.get_mut(0) } else { Some(value) };
        if let Some(path) = path.and_then(Value::as_object_mut) {
            path.insert("c".to_owned(), closed.clone());
        }
    });
}

pub(super) fn modernize(root: &mut Object) {
    let Some(version) = version_of(root) else {
        return;
    };
    let mut lists: Vec<&mut Value> = Vec::new();
    for (key, value) in root.iter_mut() {
        match key.as_str() {
            "layers" => lists.push(value),
            "assets" => {
                lists.extend(value.as_array_mut().into_iter().flatten().filter_map(|asset| asset.get_mut("layers")));
            }
            _ => {}
        }
    }
    for layer in lists.into_iter().filter_map(Value::as_array_mut).flatten().filter_map(Value::as_object_mut) {
        if version < CLOSED_ON_PATH_SINCE {
            for mask in layer.get_mut("masksProperties").and_then(Value::as_array_mut).into_iter().flatten() {
                let closed = mask.get("cl").cloned().unwrap_or(json!(true));
                close_path(mask.get_mut("pt"), &closed);
            }
        }
        if let Some(shapes) = layer.get_mut("shapes") {
            each_shape(shapes, &|shape| {
                if version < CLOSED_ON_PATH_SINCE && shape.get("ty").and_then(Value::as_str) == Some("sh") {
                    let closed = shape.get("closed").cloned().unwrap_or(json!(false));
                    close_path(shape.get_mut("ks"), &closed);
                }
                if version < UNIT_COLORS_SINCE && matches!(shape.get("ty").and_then(Value::as_str), Some("fl" | "st")) {
                    let to_unit = |value: &mut Value| {
                        for channel in value.as_array_mut().into_iter().flatten().take(3) {
                            *channel = json!(channel.as_f64().unwrap_or(0.0) / 255.0);
                        }
                    };
                    if let Some(color) = shape.get_mut("c") {
                        each_value(color, &to_unit);
                    }
                }
            });
        }
    }
}

pub(super) fn join_path(parts: &[&str]) -> String {
    let mut out = String::new();
    for part in parts.iter().filter(|part| !part.is_empty()) {
        if !out.is_empty() && !out.ends_with('/') {
            out.push('/');
        }
        for ch in part.chars() {
            if ch != '/' || !out.ends_with('/') {
                out.push(ch);
            }
        }
    }
    out
}

fn hex_triplet(text: &str) -> Option<[f64; 3]> {
    let digits = text.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([r, g, b].map(|channel| f64::from(channel) / 255.0))
}

fn matte_of(value: Option<&Value>, where_: &str) -> Result<Option<MatteKind>, String> {
    let (luma, inverted) = match integer_of(value, &format!("{where_} matte"), 0)? {
        0 => return Ok(None),
        1 => (false, false),
        2 => (false, true),
        3 => (true, false),
        4 => (true, true),
        other => return Err(format!("Lottie: {where_} has a matte of type {other}, which is not supported")),
    };
    Ok(Some(MatteKind { luma, inverted }))
}

fn masks_of(raw: &Object, where_: &str) -> Result<Vec<MaskDef>, String> {
    let list = raw.get("masksProperties").and_then(Value::as_array).into_iter().flatten().enumerate();
    list.map(|(index, entry)| {
        let mask = rec_of(entry, &format!("{where_} mask"))?;
        let label = format!("{where_} mask {:?}", name_of(mask, &(index + 1).to_string()));
        let path = mask.get("pt").ok_or_else(|| format!("Lottie: {label} has no path"))?;
        let mode = mask.get("mode").and_then(Value::as_str).unwrap_or("a");
        Ok(MaskDef {
            mode: match mode {
                "n" => MaskMode::Off,
                "a" => MaskMode::Add,
                "s" => MaskMode::Subtract,
                "i" => MaskMode::Intersect,
                "l" => MaskMode::Lighten,
                "d" => MaskMode::Darken,
                "f" => MaskMode::Difference,
                other => return Err(format!("Lottie: {label} has the mode {other:?}, which is not supported")),
            },
            inverted: is_set(mask.get("inv")),
            path: path_prop(path, &format!("{label} path"))?,
            opacity: prop_or(mask, "o", &label, &[100.0])?,
            expansion: prop_or(mask, "x", &label, &[0.0])?,
            feather: prop_or(mask, "f", &label, &[0.0, 0.0])?,
        })
    })
    .collect()
}

impl<'a> Reader<'a> {
    pub(super) fn new(root: &'a Object, load: FileLoader<'a>) -> Self {
        let mut assets = HashMap::new();
        for asset in root.get("assets").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
            if let Some(id) = text_or_number(asset.get("id")) {
                assets.entry(id).or_insert(asset);
            }
        }
        Self { assets, comps: HashMap::new(), images: HashMap::new(), active: HashSet::new(), load, has_text: false }
    }

    pub(super) fn root(&mut self, root: &Object) -> Result<Comp, String> {
        self.comp(root.get("layers"), "the animation", 0)
    }

    fn comp(&mut self, layers: Option<&Value>, where_: &str, depth: usize) -> Result<Comp, String> {
        let list = layers.and_then(Value::as_array).ok_or_else(|| format!("Lottie: {where_} has no layers"))?;
        let raws = list.iter().map(|entry| rec_of(entry, &format!("{where_} layer"))).collect::<Result<Vec<_>, _>>()?;
        let mut numbers: HashMap<i64, usize> = HashMap::new();
        for (index, raw) in raws.iter().enumerate() {
            if raw.contains_key("ind") {
                numbers.entry(integer_of(raw.get("ind"), "layer index", 0)?).or_insert(index);
            }
        }
        let in_space = raws.iter().any(|raw| is_set(raw.get("ddd")));
        let mut comp = Comp { layers: Vec::with_capacity(raws.len()) };
        for (index, raw) in raws.iter().enumerate() {
            comp.layers.push(self.layer(raw, index, &numbers, in_space, depth)?);
        }
        for index in 0..comp.layers.len() {
            if let Some((_, source)) = comp.layers[index].matte {
                comp.layers[source].is_matte_source = true;
            }
            let mut above = comp.layers[index].parent;
            let mut steps = 0;
            while let Some(parent) = above {
                above = comp.layers[parent].parent;
                steps += 1;
                if steps > MAX_PARENTS {
                    let name = &comp.layers[index].name;
                    return Err(format!(
                        "Lottie: layer {name:?}: its parent layers form a loop, or are more than {MAX_PARENTS}"
                    ));
                }
            }
        }
        Ok(comp)
    }

    fn layer(
        &mut self,
        raw: &Object,
        index: usize,
        numbers: &HashMap<i64, usize>,
        comp_in_space: bool,
        depth: usize,
    ) -> Result<Layer, String> {
        let name = name_of(raw, &format!("#{}", index + 1));
        let where_ = format!("layer {name:?}");
        let number =
            |key: &str, what: &str, fallback: f64| number_of(raw.get(key), &format!("{where_} {what}"), fallback);
        let linked = |key: &str, what: &str| -> Result<Option<usize>, String> {
            if raw.get(key).is_none_or(Value::is_null) {
                return Ok(None);
            }
            let wanted = integer_of(raw.get(key), &format!("{where_} {what}"), 0)?;
            let found = numbers.get(&wanted).copied();
            found.map(Some).ok_or_else(|| format!("Lottie: {where_} has the {what} {wanted}, which does not exist"))
        };
        let matte = match matte_of(raw.get("tt"), &where_)? {
            None => None,
            Some(kind) => {
                let source = linked("tp", "matte layer")?.or(index.checked_sub(1));
                Some((kind, source.ok_or_else(|| format!("Lottie: {where_} has a matte but no layer above it"))?))
            }
        };
        let stretch = number("sr", "time stretch", 1.0)?;
        let empty = Object::new();
        let transform = raw.get("ks").and_then(Value::as_object).unwrap_or(&empty);
        Ok(Layer {
            number: raw.contains_key("ind").then(|| integer_of(raw.get("ind"), "layer index", 0)).transpose()?,
            parent: linked("parent", "parent layer")?,
            in_point: number("ip", "in point", 0.0)?,
            out_point: number("op", "out point", f64::INFINITY)?,
            start: number("st", "start time", 0.0)?,
            stretch: if stretch == 0.0 { 1.0 } else { stretch },
            time_remap: raw
                .get("tm")
                .filter(|value| !value.is_null())
                .map(|value| prop_of(value, &format!("{where_} time remap")))
                .transpose()?,
            transform: LayerTransform::parse(transform, &where_)?,
            masks: masks_of(raw, &where_)?,
            matte,
            is_matte_source: is_set(raw.get("td")),
            hidden: is_set(raw.get("hd")),
            follows_path: is_set(raw.get("ao")),
            in_space: is_set(raw.get("ddd")),
            blend: Blend::parse(raw.get("bm"), &where_)?,
            effects: effects_of(raw, &where_)?,
            styles: styles_of(raw, &where_)?,
            content: self.content(raw, &where_, comp_in_space, depth)?,
            name,
        })
    }

    fn asset(&self, raw: &Object, where_: &str) -> Result<(String, &'a Object), String> {
        let id = text_or_number(raw.get("refId")).ok_or_else(|| format!("Lottie: {where_} has no refId"))?;
        let asset = self.assets.get(&id).copied();
        let asset =
            asset.ok_or_else(|| format!("Lottie: {where_} uses asset {id}, which the animation does not have"))?;
        Ok((id, asset))
    }

    fn content(&mut self, raw: &Object, where_: &str, in_space: bool, depth: usize) -> Result<Content, String> {
        let size_of = |raw: &Object, keys: [&str; 2]| -> Result<[f64; 2], String> {
            let [width, height] = keys.map(|key| number_of(raw.get(key), &format!("{where_} {key}"), 0.0));
            Ok([width?, height?])
        };
        let kind = integer_of(raw.get("ty"), &format!("{where_} type"), -1)?;
        let is_adjustment = is_set(raw.get("adjustmentLayer"))
            || is_set(raw.get("al"))
            || is_set(raw.get("ad"))
            || (kind == 5 && raw.get("t").is_none_or(Value::is_null));
        if is_adjustment {
            let sw = size_of(raw, ["sw", "sh"])?;
            let wh = size_of(raw, ["w", "h"])?;
            let size = if sw[0] > 0.0 && sw[1] > 0.0 {
                Some(sw)
            } else if wh[0] > 0.0 && wh[1] > 0.0 {
                Some(wh)
            } else {
                None
            };
            return Ok(Content::Adjustment { size });
        }
        Ok(match kind {
            0 => {
                let (id, asset) = self.asset(raw, where_)?;
                let own = size_of(raw, ["w", "h"])?;
                let size = if own[0] > 0.0 && own[1] > 0.0 { own } else { size_of(asset, ["w", "h"])? };
                Content::Precomp { comp: self.precomp(id, asset, where_, depth)?, size }
            }
            1 => {
                let color = raw.get("sc").unwrap_or(&Value::Null);
                let rgb = color
                    .as_str()
                    .and_then(hex_triplet)
                    .ok_or_else(|| format!("Lottie: {where_} solid colour must be #rrggbb, got {}", describe(color)))?;
                Content::Solid { rgb, size: size_of(raw, ["sw", "sh"])? }
            }
            2 => {
                let (id, asset) = self.asset(raw, where_)?;
                let image = self.image(id, asset, where_)?;
                let size = size_of(asset, ["w", "h"])?;
                let natural = [f64::from(image.width), f64::from(image.height)];
                Content::Image { image, size: if size[0] > 0.0 && size[1] > 0.0 { size } else { natural } }
            }
            3 | 6 | 11 => Content::Nothing,
            4 => Content::Shapes(Shapes::parse(raw.get("shapes"), where_)?),
            5 => {
                self.has_text = true;
                Content::Text(Box::new(TextDef::parse(raw.get("t"), where_)?))
            }
            13 => Content::Camera { zoom: prop_or(raw, "pe", where_, &[0.0])? },
            14 if !in_space => Content::Nothing,
            14 => return Err(format!("Lottie: {where_} is a light, which is not supported")),
            other => return Err(format!("Lottie: {where_} is a layer of type {other}, which is not supported")),
        })
    }

    fn precomp(&mut self, id: String, asset: &Object, where_: &str, depth: usize) -> Result<Arc<Comp>, String> {
        if let Some(known) = self.comps.get(&id) {
            return Ok(known.clone());
        }
        if self.active.contains(&id) {
            return Err(format!("Lottie: {where_}: precomposition {id} contains itself"));
        }
        if depth > MAX_PRECOMP_DEPTH {
            return Err(format!("Lottie: {where_}: precomposition nesting exceeds {MAX_PRECOMP_DEPTH}"));
        }
        self.active.insert(id.clone());
        let comp = Arc::new(self.comp(asset.get("layers"), &format!("precomposition {id}"), depth + 1)?);
        self.active.remove(&id);
        self.comps.insert(id, comp.clone());
        Ok(comp)
    }

    fn image(&mut self, id: String, asset: &Object, where_: &str) -> Result<Arc<LottieImage>, String> {
        if let Some(known) = self.images.get(&id) {
            return Ok(known.clone());
        }
        let path = asset.get("p").and_then(Value::as_str);
        let path = path.ok_or_else(|| format!("Lottie: {where_}: image asset has no file"))?;
        let shown = if path.starts_with("data:") { "data URI" } else { path };
        let failed = |message: String| format!("Lottie: {where_}: image {shown}: {message}");
        let folder = asset.get("u").and_then(Value::as_str).unwrap_or("");
        let bytes = (self.load)(folder, path).map_err(failed)?;
        let pixels = decode_image_pixels(&bytes, None, None).map_err(|error| failed(error.to_string()))?;
        let rgba = pixels.rgba.load().map_err(|error| failed(error.to_string()))?.clone();
        let image =
            LottieImage { width: pixels.width, height: pixels.height, rgba, premultiplied: pixels.premultiplied };
        let image = Arc::new(image);
        self.images.insert(id, image.clone());
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comp(root: Value) -> Result<Comp, String> {
        let object = root.as_object().unwrap();
        Reader::new(object, &|_, name| Err(format!("no {name}"))).root(object)
    }

    fn failure(root: Value) -> String {
        comp(root).err().expect("the animation is refused")
    }

    #[test]
    fn a_layer_of_an_unknown_type_is_named() {
        let error = failure(json!({"layers": [{"ty": 9, "nm": "Clip"}]}));
        assert!(error.contains("\"Clip\"") && error.contains("type 9"), "{error}");
        let error = failure(json!({"layers": [{"ty": 14, "nm": "Lamp"}, {"ty": 3, "ddd": 1}]}));
        assert!(error.contains("\"Lamp\"") && error.contains("light"), "{error}");
    }

    #[test]
    fn parents_that_form_a_loop_are_refused() {
        let error = failure(json!({"layers": [
            {"ty": 3, "nm": "A", "ind": 1, "parent": 2}, {"ty": 3, "nm": "B", "ind": 2, "parent": 1}
        ]}));
        assert!(error.contains("form a loop"), "{error}");
    }

    #[test]
    fn a_very_long_chain_of_parents_is_refused() {
        let chain = |count: usize| -> Vec<Value> {
            (0..count).map(|index| json!({"ty": 3, "ind": index, "parent": (index > 0).then(|| index - 1)})).collect()
        };
        assert!(comp(json!({"layers": chain(500)})).is_ok());
        assert!(failure(json!({"layers": chain(100_000)})).contains("more than 512"));
    }

    #[test]
    fn a_precomposition_inside_itself_is_refused() {
        let inner = json!([{"ty": 0, "nm": "Again", "refId": "loop"}]);
        let error = failure(json!({"assets": [{"id": "loop", "layers": inner}], "layers": inner}));
        assert!(error.contains("contains itself"), "{error}");
    }

    #[test]
    fn a_matte_with_nothing_above_it_is_refused() {
        assert!(failure(json!({"layers": [{"ty": 3, "nm": "Cut", "tt": 1}]})).contains("no layer above"));
    }

    #[test]
    fn a_missing_image_is_named() {
        let root = json!({"assets": [{"id": "a", "p": "x.png"}], "layers": [{"ty": 2, "nm": "Photo", "refId": "a"}]});
        let error = failure(root);
        assert!(error.contains("\"Photo\"") && error.contains("x.png"), "{error}");
    }

    #[test]
    fn old_files_get_unit_colours_and_closed_paths() {
        let mut root = json!({"v": "4.1.5", "layers": [{"ty": 4, "shapes": [{"ty": "gr", "it": [
            {"ty": "fl", "c": {"k": [255, 0, 51, 1]}},
            {"ty": "sh", "closed": true, "ks": {"k": {"v": [], "i": [], "o": []}}}
        ]}]}]});
        modernize(root.as_object_mut().unwrap());
        let items = &root["layers"][0]["shapes"][0]["it"];
        assert_eq!(items[0]["c"]["k"], json!([1.0, 0.0, 0.2, 1]));
        assert_eq!(items[1]["ks"]["k"]["c"], json!(true));
    }

    #[test]
    fn an_old_file_with_an_empty_path_does_not_panic() {
        let mut root = json!({"v": "4.1.5", "layers": [{"ty": 4, "shapes": [{"ty": "sh", "ks": {"k": []}}]}]});
        modernize(root.as_object_mut().unwrap());
        assert_eq!(root["layers"][0]["shapes"][0]["ks"]["k"], json!([]));
    }

    #[test]
    fn paths_join_with_one_slash() {
        assert_eq!(join_path(&["art/", "/images/", "a.png"]), "art/images/a.png");
        assert_eq!(join_path(&["", "images", "a.png"]), "images/a.png");
    }
}
