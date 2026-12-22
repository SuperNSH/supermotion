use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::json::{Object, describe, numbers_of, rec_of, text_or_number};

pub(super) const STOP_COUNT: &str = "$stops";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum LottieTheme {
    #[default]
    Initial,
    Off,
    Named(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LottieOverrides {
    pub animation: Option<String>,
    pub theme: LottieTheme,
    pub slots: BTreeMap<String, Value>,
    pub text: BTreeMap<String, String>,
}

impl LottieOverrides {
    pub fn fingerprint(&self) -> String {
        let theme = match &self.theme {
            LottieTheme::Initial => json!(0),
            LottieTheme::Off => json!(1),
            LottieTheme::Named(id) => json!([id]),
        };
        json!([self.animation, theme, self.slots, self.text]).to_string()
    }
}

fn hex_color(text: &str) -> Option<Vec<f64>> {
    let digits = text.strip_prefix('#')?;
    let digits: String = match digits.len() {
        3 | 4 => digits.chars().flat_map(|digit| [digit, digit]).collect(),
        6 | 8 => digits.to_owned(),
        _ => return None,
    };
    let number = u32::from_str_radix(&digits, 16).ok()?;
    let bytes = number.to_be_bytes();
    let bytes = if digits.len() == 8 { &bytes[..] } else { &bytes[1..] };
    Some(bytes.iter().map(|byte| f64::from(*byte) / 255.0).collect())
}

fn is_text_document(target: &Object) -> bool {
    let first = target.get("k").map(|k| k.as_array().and_then(|list| list.first()).unwrap_or(k));
    let doc = first.map(|first| first.get("s").unwrap_or(first));
    doc.is_some_and(|doc| doc.get("t").is_some_and(Value::is_string))
}

fn is_image(target: &Object) -> bool {
    target.contains_key("id") && !target.contains_key("k") && !target.contains_key("layers")
}

fn text_fields(value: &Object, where_: &str) -> Result<Object, String> {
    let mut fields = Object::new();
    for (key, value) in value {
        let chosen = |names: &[&str]| -> Result<Value, String> {
            let index = names.iter().position(|name| value.as_str() == Some(name));
            index.map(Value::from).ok_or_else(|| format!("Lottie: {where_} {key} cannot be {}", describe(value)))
        };
        let (short, value) = match key.as_str() {
            "text" => ("t", value.clone()),
            "fontName" => ("f", value.clone()),
            "fontSize" => ("s", value.clone()),
            "fillColor" => ("fc", value.clone()),
            "strokeColor" => ("sc", value.clone()),
            "strokeWidth" => ("sw", value.clone()),
            "strokeOverFill" => ("of", value.clone()),
            "lineHeight" => (LINE_HEIGHT_SHARE, value.clone()),
            "tracking" => ("tr", value.clone()),
            "baselineShift" => ("ls", value.clone()),
            "wrapSize" => ("sz", value.clone()),
            "wrapPosition" => ("ps", value.clone()),
            "textCaps" => ("ca", chosen(&["Regular", "AllCaps", "SmallCaps"])?),
            "justify" => (
                "j",
                chosen(&[
                    "Left",
                    "Right",
                    "Center",
                    "JustifyLastLeft",
                    "JustifyLastRight",
                    "JustifyLastCenter",
                    "JustifyLastFull",
                ])?,
            ),
            other => return Err(format!("Lottie: {where_} sets {other}, which is not a text setting")),
        };
        fields.insert(short.to_owned(), value);
    }
    Ok(fields)
}

const LINE_HEIGHT_SHARE: &str = "$lines";

fn write_text(doc: &mut Object, fields: &Object) {
    doc.extend(fields.clone());
    if let Some(share) = doc.remove(LINE_HEIGHT_SHARE).and_then(|share| share.as_f64()) {
        let size = doc.get("s").and_then(Value::as_f64).unwrap_or(0.0);
        doc.insert("lh".to_owned(), json!(size * share));
    }
}

fn each_document(target: &mut Object, change: &dyn Fn(&mut Object)) {
    let Some(k) = target.get_mut("k") else {
        return;
    };
    let entries = match k {
        Value::Array(list) => list.iter_mut().collect(),
        other => vec![other],
    };
    for entry in entries {
        let doc = if entry.get("s").is_some_and(Value::is_object) { &mut entry["s"] } else { entry };
        if let Some(doc) = doc.as_object_mut() {
            change(doc);
        }
    }
}

fn set_property(target: &mut Object, mut property: Object) {
    for key in ["a", "k", "x", STOP_COUNT] {
        target.remove(key);
    }
    let holds_ramp = target.get("p").is_some_and(Value::is_number);
    if !holds_ramp
        && property.get("k").is_some_and(|k| k.get("k").is_some())
        && let Some(Value::Object(mut ramp)) = property.remove("k")
    {
        ramp.extend(property.remove("p").map(|count| (STOP_COUNT.to_owned(), count)));
        property = ramp;
    }
    if holds_ramp && let Some(count) = property.remove(STOP_COUNT) {
        target.insert("p".to_owned(), count);
        target.insert("k".to_owned(), Value::Object(property));
    } else {
        target.extend(property);
    }
}

fn gradient_values(value: &Value, where_: &str) -> Result<(usize, Vec<f64>), String> {
    let stops = value.as_array().filter(|stops| !stops.is_empty());
    let stops = stops.ok_or_else(|| format!("Lottie: {where_} must be a list of {{offset, color}} stops"))?;
    let (mut colors, mut alphas) = (Vec::new(), Vec::new());
    for stop in stops {
        let offset = stop.get("offset").and_then(Value::as_f64);
        let color = stop.get("color").map(|color| match color.as_str().and_then(hex_color) {
            Some(color) => Ok(color),
            None => numbers_of(color, where_),
        });
        let (Some(offset), Some(color)) = (offset, color.transpose()?.filter(|color| color.len() >= 3)) else {
            return Err(format!("Lottie: {where_} must be a list of {{offset, color}} stops"));
        };
        colors.extend([offset, color[0], color[1], color[2]]);
        alphas.extend([offset, color.get(3).copied().unwrap_or(1.0)]);
    }
    if alphas.as_chunks::<2>().0.iter().any(|stop| stop[1] != 1.0) {
        colors.append(&mut alphas);
    }
    Ok((stops.len(), colors))
}

struct Slot {
    label: String,
    value: SlotValue,
}

enum SlotValue {
    Property(Object),
    Text(Vec<(f64, Object)>),
    Given(Value),
}

fn is_gradient(value: &Value) -> bool {
    value.as_array().and_then(|list| list.first()).is_some_and(|first| first.get("offset").is_some())
}

fn theme_rule(rule: &Object, label: String) -> Result<Slot, String> {
    let kind = rule.get("type").and_then(Value::as_str).unwrap_or("");
    let keyframes = rule.get("keyframes").and_then(Value::as_array);
    let entries: Vec<(f64, &Value, &Value)> = match keyframes {
        Some(list) => list
            .iter()
            .map(|entry| {
                let value =
                    entry.get("value").ok_or_else(|| format!("Lottie: {label} has a keyframe with no value"))?;
                Ok((entry.get("frame").and_then(Value::as_f64).unwrap_or(0.0), value, entry))
            })
            .collect::<Result<_, String>>()?,
        None => rule.get("value").map(|value| (0.0, value, &Value::Null)).into_iter().collect(),
    };
    let value = match kind {
        "Text" => {
            let docs = entries.iter().map(|(at, value, _)| Ok((*at, text_fields(rec_of(value, &label)?, &label)?)));
            SlotValue::Text(docs.collect::<Result<_, String>>()?)
        }
        "Image" => SlotValue::Given(entries.first().map_or(Value::Null, |(_, value, _)| (*value).clone())),
        "Color" | "Scalar" | "Position" | "Vector" | "Gradient" => {
            let mut property = Object::new();
            let mut values = Vec::new();
            for (_, value, _) in &entries {
                values.push(if kind == "Gradient" {
                    let (count, stops) = gradient_values(value, &label)?;
                    property.insert(STOP_COUNT.to_owned(), json!(count));
                    json!(stops)
                } else {
                    json!(numbers_of(value, &label)?)
                });
            }
            if keyframes.is_some() {
                let keys = entries.iter().zip(&values).map(|((at, _, entry), value)| {
                    let mut key = json!({"t": at, "s": value});
                    let renamed =
                        [("inTangent", "i"), ("outTangent", "o"), ("valueInTangent", "ti"), ("valueOutTangent", "to")];
                    for (long, short) in renamed {
                        if let Some(tangent) = entry.get(long).filter(|tangent| !tangent.is_null()) {
                            key[short] = tangent.clone();
                        }
                    }
                    key["h"] = json!(u8::from(entry.get("hold") == Some(&Value::Bool(true))));
                    key
                });
                property.insert("a".to_owned(), json!(1));
                property.insert("k".to_owned(), keys.collect());
            } else if let Some(value) = values.first() {
                property.insert("a".to_owned(), json!(0));
                property.insert("k".to_owned(), value.clone());
            }
            if let Some(source) = rule.get("expression").and_then(Value::as_str) {
                property.insert("x".to_owned(), json!(source));
            }
            if !property.contains_key("k") {
                return Err(format!("Lottie: {label} has no value"));
            }
            SlotValue::Property(property)
        }
        other => return Err(format!("Lottie: {label} has the type {other:?}, which is not supported")),
    };
    Ok(Slot { label, value })
}

impl Slot {
    fn write(&self, target: &mut Object) -> Result<(), String> {
        match &self.value {
            SlotValue::Property(property) => {
                set_property(target, property.clone());
                Ok(())
            }
            SlotValue::Text(docs) => {
                target.remove("x");
                if let [(_, fields)] = docs.as_slice() {
                    each_document(target, &|doc| write_text(doc, fields));
                    return Ok(());
                }
                let mut base = Object::new();
                each_document(target, &|_| {});
                if let Some(first) = target.get("k").map(|k| k.as_array().and_then(|list| list.first()).unwrap_or(k)) {
                    base = first.get("s").unwrap_or(first).as_object().cloned().unwrap_or_default();
                }
                let keys = docs.iter().map(|(at, fields)| {
                    let mut doc = base.clone();
                    write_text(&mut doc, fields);
                    json!({"t": at, "s": doc})
                });
                let keys: Value = keys.collect();
                target.insert("k".to_owned(), keys);
                Ok(())
            }
            SlotValue::Given(value) => self.write_given(target, value),
        }
    }

    fn write_given(&self, target: &mut Object, value: &Value) -> Result<(), String> {
        let label = &self.label;
        if is_image(target) {
            let source = value.as_str().or_else(|| value.get("src").or_else(|| value.get("p")).and_then(Value::as_str));
            let source = source.ok_or_else(|| format!("Lottie: {label} is an image: give it a file or a data URI"))?;
            target.insert("p".to_owned(), json!(source));
            target.insert("u".to_owned(), value.get("u").cloned().unwrap_or_else(|| json!("")));
            for (long, short) in [("width", "w"), ("height", "h"), ("w", "w"), ("h", "h")] {
                if let Some(size) = value.get(long).filter(|size| size.is_number()) {
                    target.insert(short.to_owned(), size.clone());
                }
            }
            return Ok(());
        }
        if is_text_document(target) {
            target.remove("x");
            let fields = match value {
                Value::String(text) => json!({ "t": text }).as_object().cloned().unwrap_or_default(),
                Value::Object(own) if own.contains_key("k") => {
                    set_property(target, own.clone());
                    return Ok(());
                }
                Value::Object(own) => text_fields(own, label)?,
                other => return Err(format!("Lottie: {label} is text, got {}", describe(other))),
            };
            each_document(target, &|doc| write_text(doc, &fields));
            return Ok(());
        }
        let property = match value {
            Value::Object(own) if own.contains_key("k") => own.clone(),
            Value::String(text) => {
                let color = hex_color(text)
                    .ok_or_else(|| format!("Lottie: {label} takes a colour such as #ff8800, got {text:?}"))?;
                Object::from_iter([("a".to_owned(), json!(0)), ("k".to_owned(), json!(color))])
            }
            value if is_gradient(value) => {
                let (count, stops) = gradient_values(value, label)?;
                Object::from_iter([
                    (STOP_COUNT.to_owned(), json!(count)),
                    ("a".to_owned(), json!(0)),
                    ("k".to_owned(), json!(stops)),
                ])
            }
            Value::Number(_) | Value::Array(_) => {
                numbers_of(value, label)?;
                Object::from_iter([("a".to_owned(), json!(0)), ("k".to_owned(), value.clone())])
            }
            other => return Err(format!("Lottie: {label} cannot be {}", describe(other))),
        };
        set_property(target, property);
        Ok(())
    }
}

fn each_slotted(
    value: &mut Value,
    visit: &mut dyn FnMut(&str, &mut Object) -> Result<(), String>,
) -> Result<(), String> {
    match value {
        Value::Array(items) => items.iter_mut().try_for_each(|item| each_slotted(item, visit)),
        Value::Object(object) => {
            if let Some(id) = object.get("sid").and_then(Value::as_str).map(str::to_owned) {
                visit(&id, object)?;
            }
            object.values_mut().try_for_each(|child| each_slotted(child, visit))
        }
        _ => Ok(()),
    }
}

fn listed<'a>(names: impl IntoIterator<Item = &'a String>) -> String {
    let names: Vec<&str> = names.into_iter().map(String::as_str).collect();
    if names.is_empty() { "none".to_owned() } else { names.join(", ") }
}

pub(super) fn apply(
    root: &mut Value,
    theme: Option<(&str, &Value)>,
    animation: &str,
    overrides: &LottieOverrides,
) -> Result<(), String> {
    let mut slots: BTreeMap<String, Vec<Slot>> = BTreeMap::new();
    let own = root.as_object_mut().and_then(|root| root.remove("slots"));
    for (id, slot) in own.as_ref().and_then(Value::as_object).into_iter().flatten() {
        if let Some(value) = slot.get("p").filter(|value| !value.is_null()) {
            slots
                .entry(id.clone())
                .or_default()
                .push(Slot { label: format!("slot {id:?}"), value: SlotValue::Given(value.clone()) });
        }
    }
    let mut known: BTreeSet<String> = slots.keys().cloned().collect();
    each_slotted(root, &mut |id, _| {
        known.insert(id.to_owned());
        Ok(())
    })?;
    if let Some((id, theme)) = theme {
        for rule in theme.get("rules").and_then(Value::as_array).into_iter().flatten() {
            let rule = rec_of(rule, &format!("theme {id:?} rule"))?;
            let slot =
                text_or_number(rule.get("id")).ok_or_else(|| format!("Lottie: theme {id:?} has a rule with no id"))?;
            let only = rule.get("animations").and_then(Value::as_array);
            if only.is_none_or(|only| only.iter().any(|name| name.as_str() == Some(animation))) {
                let label = format!("theme {id:?} slot {slot:?}");
                slots.entry(slot).or_default().push(theme_rule(rule, label)?);
            }
        }
    }
    for (id, value) in &overrides.slots {
        if !known.contains(id) {
            return Err(format!("Lottie: the animation has no slot {id:?}; it has {}", listed(&known)));
        }
        slots
            .entry(id.clone())
            .or_default()
            .push(Slot { label: format!("slot {id:?}"), value: SlotValue::Given(value.clone()) });
    }
    each_slotted(root, &mut |id, target| slots.get(id).into_iter().flatten().try_for_each(|slot| slot.write(target)))?;
    replace_text(root, &overrides.text)
}

fn replace_text(root: &mut Value, text: &BTreeMap<String, String>) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    let mut names = BTreeSet::new();
    let Some(root) = root.as_object_mut() else {
        return Ok(());
    };
    let mut comps: Vec<&mut Value> = Vec::new();
    for (key, value) in root.iter_mut() {
        match key.as_str() {
            "layers" => comps.push(value),
            "assets" => {
                let assets = value.as_array_mut().into_iter().flatten();
                comps.extend(assets.filter_map(|asset| asset.get_mut("layers")));
            }
            _ => {}
        }
    }
    for layer in comps.into_iter().filter_map(Value::as_array_mut).flatten() {
        let name = layer.get("nm").and_then(Value::as_str).unwrap_or("").to_owned();
        let Some(source) = layer.get_mut("t").and_then(|text| text.get_mut("d")).and_then(Value::as_object_mut) else {
            continue;
        };
        if let Some(text) = text.get(&name) {
            source.remove("x");
            each_document(source, &|doc| {
                doc.insert("t".to_owned(), json!(text));
            });
        }
        names.insert(name);
    }
    match text.keys().find(|name| !names.contains(*name)) {
        Some(missing) => Err(format!("Lottie: the animation has no text layer {missing:?}; it has {}", listed(&names))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn animation() -> Value {
        json!({
            "slots": {"ink": {"p": {"a": 0, "k": [0, 0, 1]}}},
            "assets": [{"id": "logo", "sid": "logo", "w": 10, "h": 10, "p": "a.png", "u": "images/"}],
            "layers": [
                {"ty": 4, "nm": "Box", "shapes": [
                    {"ty": "fl", "c": {"sid": "ink", "a": 0, "k": [1, 0, 0]}},
                    {"ty": "gf", "g": {"p": 2, "k": {"sid": "ramp", "a": 0, "k": [0, 1, 0, 0, 1, 0, 0, 1]}}}
                ]},
                {"ty": 5, "nm": "Title", "t": {"d": {"sid": "title", "k": [{"t": 0, "s": {"t": "old", "s": 20, "f": "Inter"}}]}}}
            ]
        })
    }

    fn applied(slots: Value) -> Result<Value, String> {
        let mut root = animation();
        let slots = slots.as_object().unwrap().clone().into_iter().collect();
        apply(&mut root, None, "a", &LottieOverrides { slots, ..Default::default() })?;
        Ok(root)
    }

    #[test]
    fn the_animation_s_own_slots_fill_its_properties() {
        assert_eq!(applied(json!({})).unwrap()["layers"][0]["shapes"][0]["c"]["k"], json!([0, 0, 1]));
    }

    #[test]
    fn a_colour_text_and_image_can_be_replaced() {
        let root = applied(json!({"ink": "#f00", "title": "new", "logo": "b.png"})).unwrap();
        assert_eq!(root["layers"][0]["shapes"][0]["c"]["k"], json!([1.0, 0.0, 0.0]));
        assert_eq!(root["layers"][1]["t"]["d"]["k"][0]["s"], json!({"t": "new", "s": 20, "f": "Inter"}));
        assert_eq!(root["assets"][0]["p"], json!("b.png"));
    }

    #[test]
    fn a_gradient_can_get_another_number_of_stops() {
        let stops = json!([{"offset": 0, "color": "#ff0000"}, {"offset": 0.5, "color": [0, 1, 0, 0.5]}, {"offset": 1, "color": "#00f"}]);
        let root = applied(json!({ "ramp": stops })).unwrap();
        let ramp = &root["layers"][0]["shapes"][1]["g"]["k"];
        assert_eq!(ramp[STOP_COUNT], json!(3));
        assert_eq!(ramp["k"].as_array().unwrap().len(), 18);
    }

    #[test]
    fn a_slot_the_animation_lacks_is_an_error_that_lists_the_others() {
        let error = applied(json!({"paper": 1})).unwrap_err();
        assert!(error.contains("paper") && error.contains("ink, logo, ramp, title"), "{error}");
        assert!(applied(json!({"ink": "red"})).unwrap_err().contains("ink"));
    }

    #[test]
    fn a_theme_can_animate_a_slot_for_one_animation() {
        let theme = json!({"rules": [
            {"id": "ink", "type": "Color", "keyframes": [
                {"frame": 0, "value": [1, 0, 0], "outTangent": {"x": 0, "y": 0}, "inTangent": {"x": 1, "y": 1}},
                {"frame": 10, "value": [0, 1, 0], "hold": true}
            ]},
            {"id": "title", "type": "Text", "animations": ["other"], "value": {"text": "no"}},
            {"id": "title", "type": "Text", "value": {"text": "yes", "justify": "Center", "lineHeight": 1.5}}
        ]});
        let mut root = animation();
        apply(&mut root, Some(("dark", &theme)), "a", &LottieOverrides::default()).unwrap();
        let ink = &root["layers"][0]["shapes"][0]["c"];
        assert_eq!((&ink["a"], &ink["k"][1]["h"], &ink["k"][0]["i"]["x"]), (&json!(1), &json!(1), &json!(1)));
        let doc = &root["layers"][1]["t"]["d"]["k"][0]["s"];
        assert_eq!((&doc["t"], &doc["j"], &doc["lh"]), (&json!("yes"), &json!(2), &json!(30.0)));
    }

    #[test]
    fn text_is_replaced_by_the_name_of_its_layer() {
        let mut root = animation();
        let text = |name: &str| BTreeMap::from([(name.to_owned(), "hi".to_owned())]);
        apply(&mut root, None, "a", &LottieOverrides { text: text("Title"), ..Default::default() }).unwrap();
        assert_eq!(root["layers"][1]["t"]["d"]["k"][0]["s"]["t"], json!("hi"));
        let error = replace_text(&mut root, &text("Subtitle")).unwrap_err();
        assert!(error.contains("Subtitle") && error.contains("Title"), "{error}");
    }
}
