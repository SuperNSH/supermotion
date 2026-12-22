use std::{collections::BTreeMap, sync::Arc};

use nsh_core::TextTransform;
use nsh_render::{FontRegistry, SkiaTextEngine};
use nsh_scene::display::{DisplayItem, LayerFilter};
use serde_json::{Value, json};

use super::{
    eval::{Edge, UnitPose, cue_at, gain, settled, source_seconds, spoken_words, unit_pose},
    *,
};

const TABLE: &str = include_str!("../../tests/fixtures/studio/eval-format2.json");
const DOCUMENTS: [&str; 4] = [
    include_str!("../../tests/fixtures/studio/format2-layers.studio.json"),
    include_str!("../../tests/fixtures/studio/format2-text.studio.json"),
    include_str!("../../tests/fixtures/studio/format2-groups.studio.json"),
    include_str!("../../tests/fixtures/studio/format2-media.studio.json"),
];

fn engine() -> SkiaTextEngine {
    SkiaTextEngine::with_fonts(Arc::new(FontRegistry::new(false))).warnings(false)
}

fn read(sidecar: &Value) -> Result<EditDocument, String> {
    let mut read = EditDocument::read_sidecar(&sidecar.to_string(), |_| 30.0)?;
    Ok(read.remove("main").expect("the main composition"))
}

fn read_layers(layers: Value) -> Result<EditDocument, String> {
    read(&json!({ "format": 2, "compositions": { "main": { "layers": layers } } }))
}

fn local_frame(document: &EditDocument, layer: &Layer, frame: u32) -> Option<u32> {
    let outer = match &layer.parent {
        None => frame,
        Some(parent) => {
            let group = document.layers.iter().find(|layer| layer.id == *parent)?;
            local_frame(document, group, frame)?
        }
    };
    outer.checked_sub(layer.from).filter(|local| layer.visible && *local < layer.duration)
}

struct Row<'a> {
    at: String,
    expected: &'a Value,
    tolerance: f64,
}

impl Row<'_> {
    fn number(&self, name: &str, actual: f64) {
        let Some(expected) = self.expected[name].as_f64() else { return };
        assert!((actual - expected).abs() <= self.tolerance, "{} {name}: {actual}, not {expected}", self.at);
    }

    fn color(&self, name: &str, actual: Option<Color>) {
        let Some(expected) = self.expected[name].as_str() else { return };
        assert_eq!(actual.map(Color::hex).as_deref(), Some(expected), "{} {name}", self.at);
    }

    fn pose(&self, name: &str, actual: UnitPose) {
        let row = Row { at: format!("{} {name}", self.at), ..*self };
        row.number("opacity", f64::from(actual.opacity));
        row.number("dy", f64::from(actual.dy));
        row.number("scale", f64::from(actual.scale));
        row.number("blur", f64::from(actual.blur));
    }
}

fn check_units(row: &Row<'_>, layer: &Layer, local: u32) {
    let Some(text) = &layer.text else { return };
    for (name, animation, edge) in [("in", text.animation.enter, Edge::In), ("out", text.animation.exit, Edge::Out)] {
        let expected = &row.expected["textAnimation"][name];
        let Some(animation) = animation else {
            assert!(expected.is_null(), "{} {name}", row.at);
            continue;
        };
        let units = expected["units"].as_array().expect("the units");
        for (index, unit) in units.iter().enumerate() {
            let pose = unit_pose(&animation, edge, local, layer.duration, (index, units.len()), text.font_size);
            Row { expected: unit, at: row.at.clone(), ..*row }.pose(&format!("{name} unit {index}"), pose);
        }
    }
}

fn check_caption(row: &Row<'_>, layer: &Layer, local: u32) {
    let (Some(captions), Some(text)) = (&layer.captions, &layer.text) else { return };
    let cue = cue_at(captions, local);
    assert_eq!(cue.map(|cue| cue as u64), row.expected["cue"].as_u64(), "{} cue", row.at);
    let Some(cue) = cue else { return };
    let words = spoken_words(captions, cue, local);
    let expected = row.expected["words"].as_array().expect("the words");
    assert_eq!(words.len(), expected.len(), "{} words", row.at);
    for (word, expected) in words.iter().zip(expected) {
        let shown = &captions.cues[cue].text[word.bytes.clone()];
        let row = Row { at: format!("{} word {shown:?}", row.at), expected, ..*row };
        assert_eq!(expected["text"], shown, "{}", row.at);
        row.number("scale", f64::from(word.scale));
        row.color("color", Some(if word.active { captions.active_color } else { text.color }));
    }
}

#[test]
fn every_value_of_format_2_matches_the_table_the_editor_asserts_too() {
    let table: Value = serde_json::from_str(TABLE).expect("the table");
    let tolerance = table["tolerance"].as_f64().expect("the tolerance");
    for row in table["easing"].as_array().expect("the easings") {
        let name = row["easing"].as_str().expect("an easing");
        let easing = Easing::parse(name).expect("a named easing");
        for (p, value) in row["p"].as_array().unwrap().iter().zip(row["value"].as_array().unwrap()) {
            let (p, value) = (p.as_f64().unwrap(), value.as_f64().unwrap());
            let eased = f64::from(ease(easing, p as f32));
            assert!((eased - value).abs() <= tolerance, "{name} at {p}: {eased}, not {value}");
        }
    }
    let document = read(&table["sidecar"]).expect("the table's sidecar");
    let (width, height) = (table["width"].as_f64().unwrap() as f32, table["height"].as_f64().unwrap() as f32);
    let fps = table["fps"].as_f64().unwrap();
    let engine = engine();
    let mut checked = 0;
    for step in table["frames"].as_array().expect("the frames") {
        let frame = step["frame"].as_u64().unwrap() as u32;
        for layer in &document.layers {
            let expected = &step["layers"][&layer.id];
            let row = Row { at: format!("frame {frame} {}", layer.id), expected, tolerance };
            let local = local_frame(&document, layer, frame);
            let look = local.map(|local| settled(layer, local));
            let placed = match (&look, local) {
                (Some(look), Some(local)) if layer.kind.is_visual() => place(look, local, width, height, &engine),
                _ => None,
            };
            let shown = if layer.kind.is_visual() { placed.is_some() } else { local.is_some() };
            assert_eq!(shown, !expected.is_null(), "{} is on", row.at);
            let (Some(local), Some(look), true) = (local, look, shown) else { continue };
            checked += 1;
            row.number("local", f64::from(local));
            if let Some(placed) = placed {
                for (name, value) in [
                    ("left", placed.left),
                    ("top", placed.top),
                    ("width", placed.width),
                    ("height", placed.height),
                    ("rotation", placed.rotation),
                    ("scaleX", placed.scale * placed.scale_x),
                    ("scaleY", placed.scale * placed.scale_y),
                    ("opacity", placed.opacity),
                    ("blur", placed.blur),
                    ("radius", look.radius(placed.width, placed.height)),
                ] {
                    row.number(name, f64::from(value));
                }
            }
            let filters = Row { at: format!("{} filters", row.at), expected: &expected["filters"], tolerance };
            for (name, value) in [
                ("brightness", look.filters.brightness),
                ("contrast", look.filters.contrast),
                ("saturate", look.filters.saturate),
                ("hue", look.filters.hue),
                ("grayscale", look.filters.grayscale),
                ("sepia", look.filters.sepia),
                ("invert", look.filters.invert),
            ] {
                filters.number(name, f64::from(value));
            }
            if let Some(style) = &look.box_style {
                row.number("strokeWidth", f64::from(style.stroke_width));
                row.color("stroke", style.stroke);
                row.color(
                    "fill",
                    match &style.fill {
                        Some(Fill::Solid(color)) => Some(*color),
                        _ => None,
                    },
                );
            } else if let Some(text) = &look.text {
                row.number("strokeWidth", f64::from(text.stroke_width));
                row.color("stroke", text.stroke);
            }
            if let Some(text) = &look.text {
                row.number("fontSize", f64::from(text.font_size));
                row.number("letterSpacing", f64::from(text.letter_spacing));
                row.color("color", Some(text.color));
            }
            if let Some(media) = &look.media {
                let seconds = table["mediaSeconds"][look.src.as_deref().expect("a source")].as_f64();
                row.number("sourceTime", source_seconds(media, local, fps, seconds));
                row.number("gain", f64::from(gain(&look, local)));
            }
            check_units(&row, &look, local);
            check_caption(&row, &look, local);
        }
    }
    assert!(checked > 150, "only {checked} rows were compared");
}

#[test]
fn a_format_2_document_survives_a_round_trip_and_a_plain_one_stays_format_1() {
    let table: Value = serde_json::from_str(TABLE).expect("the table");
    let mut sidecars = vec![table["sidecar"].to_string()];
    sidecars.extend(DOCUMENTS.map(str::to_owned));
    for sidecar in sidecars {
        let compositions = EditDocument::read_sidecar(&sidecar, |_| 30.0).expect("reads");
        let written = EditDocument::sidecar_value(&compositions);
        assert_eq!(written["format"], 2);
        assert_eq!(EditDocument::read_sidecar(&written.to_string(), |_| 30.0).expect("reads again"), compositions);
    }
    let plain = read_layers(json!([{ "id": "a", "kind": "text", "text": "Hi", "x": 4 }])).expect("a plain document");
    let written = EditDocument::sidecar_value(&BTreeMap::from([("main".to_owned(), plain)]));
    assert_eq!(written["format"], 1);
    let layer = written["compositions"]["main"]["layers"][0].as_object().expect("the layer");
    for name in ["scaleX", "filters", "mask", "parent", "label", "colorKeyframes", "verticalAlign", "textStroke"] {
        assert!(!layer.contains_key(name), "{name} is written though nothing set it");
    }
}

#[test]
fn a_format_2_document_is_refused_with_the_path_of_the_field() {
    let text = |fields: Value| {
        let mut layer = json!({ "id": "a", "kind": "text", "text": "Hi" });
        layer.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        json!([layer])
    };
    let kind = |kind: &str, fields: Value| {
        let mut layer = json!({ "id": "a", "kind": kind });
        layer.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        json!([layer])
    };
    let caption = |cues: Value| kind("caption", json!({ "duration": 90, "cues": cues }));
    let group = |id: &str, parent: Option<&str>| json!({ "id": id, "kind": "group", "parent": parent });
    let nested = |depth: usize| {
        let layers: Vec<Value> = (0..depth)
            .map(|index| {
                let parent = (index + 1 < depth).then(|| format!("g{}", index + 1));
                group(&format!("g{index}"), parent.as_deref())
            })
            .collect();
        Value::Array(layers)
    };
    for (layers, message) in [
        (text(json!({ "scaleX": 0 })), "layers[0].scaleX must not be 0"),
        (text(json!({ "scaleY": 101 })), "layers[0].scaleY must be between -100 and 100, got 101"),
        (text(json!({ "label": "grey" })), "layers[0].label must be one of"),
        (text(json!({ "filters": { "hue": 361 } })), "layers[0].filters.hue must be between -360 and 360, got 361"),
        (text(json!({ "filters": { "vibrance": 1 } })), "layers[0].filters.vibrance is not a studio document field"),
        (text(json!({ "mask": { "shape": "star" } })), "layers[0].mask.shape must be one of"),
        (text(json!({ "mask": { "width": 0 } })), "layers[0].mask.width must be above 0"),
        (text(json!({ "textStrokeWidth": 101 })), "layers[0].textStrokeWidth must be between 0 and 100, got 101"),
        (text(json!({ "verticalAlign": "centre" })), "layers[0].verticalAlign must be one of"),
        (text(json!({ "volume": 1 })), "layers[0].volume is not for text layers"),
        (text(json!({ "src": "a.mp4", "trim": 1 })), "layers[0].trim is not for text layers"),
        (
            text(json!({ "textAnimation": { "in": { "kind": "spin" } } })),
            "layers[0].textAnimation.in.kind must be one of",
        ),
        (text(json!({ "textAnimation": { "through": null } })), "layers[0].textAnimation.through is not"),
        (
            text(json!({ "textAnimation": { "out": { "kind": "fade", "duration": 0 } } })),
            "layers[0].textAnimation.out.duration must be",
        ),
        (
            text(json!({ "keyframes": { "volume": [{ "frame": 0, "value": 1 }] } })),
            "layers[0].keyframes.volume is not for this text layer",
        ),
        (
            text(json!({ "keyframes": { "fontSize": [{ "frame": 0, "value": 0 }] } })),
            "layers[0].keyframes.fontSize[0].value must be between 1 and 2000, got 0",
        ),
        (
            text(json!({ "keyframes": { "scaleX": [{ "frame": 0, "value": 0 }] } })),
            "layers[0].keyframes.scaleX[0].value must not be 0",
        ),
        (
            text(json!({ "keyframes": { "skew": [{ "frame": 0, "value": 0 }] } })),
            "layers[0].keyframes.skew is not a keyframed property",
        ),
        (
            text(json!({ "colorKeyframes": { "fill": [{ "frame": 0, "value": "#ffffff" }] } })),
            "layers[0].colorKeyframes.fill is not for text layers",
        ),
        (
            text(json!({ "colorKeyframes": { "color": [{ "frame": 0, "value": "white" }] } })),
            "layers[0].colorKeyframes.color[0].value must be #RRGGBB or #RRGGBBAA",
        ),
        (
            text(json!({ "keyframes": { "x": [{ "frame": 0, "value": 0, "easing": "cubic-bezier(1.2, 0, 0, 1)" }] } })),
            "layers[0].keyframes.x[0].easing",
        ),
        (kind("video", json!({})), "layers[0].src is required on a video layer"),
        (kind("audio", json!({})), "layers[0].src is required on an audio layer"),
        (kind("audio", json!({ "src": "bed.exe" })), "layers[0].src must be a project-relative POSIX path"),
        (kind("video", json!({ "src": "a.mp4", "rate": 0 })), "layers[0].rate must be"),
        (kind("video", json!({ "src": "a.mp4", "pan": 2 })), "layers[0].pan must be between -1 and 1, got 2"),
        (caption(json!([{ "from": 5, "to": 5, "text": "a" }])), "layers[0].cues[0].to must be after its from 5, got 5"),
        (
            caption(json!([{ "from": 0, "to": 9, "text": "a" }, { "from": 8, "to": 12, "text": "b" }])),
            "layers[0].cues[1].from is before the end of layers[0].cues[0]",
        ),
        (
            caption(
                json!([{ "from": 0, "to": 9, "text": "one two", "words": [{ "from": 0, "to": 12, "text": "one" }] }]),
            ),
            "layers[0].cues[0].words[0] must be inside its cue's frames 0 to 9, got 0 to 12",
        ),
        (
            caption(
                json!([{ "from": 0, "to": 9, "text": "one two", "words": [{ "from": 0, "to": 4, "text": "three" }] }]),
            ),
            "layers[0].cues[0].words[0].text \"three\" is not in the cue's text",
        ),
        (
            json!([{ "id": "a", "kind": "text", "text": "Hi", "parent": "gone" }]),
            "layers[0].parent \"gone\" is not the id of a layer",
        ),
        (
            json!([{ "id": "a", "kind": "text", "text": "Hi", "parent": "b" }, { "id": "b", "kind": "text", "text": "Hi" }]),
            "layers[0].parent \"b\" is a text layer, not a group",
        ),
        (
            json!([{ "id": "a", "kind": "text", "text": "Hi", "parent": "g" }, { "id": "b", "kind": "text", "text": "Hi" }, group("g", None)]),
            "the layers of a group come directly before it",
        ),
        (nested(10), "groups deep; the limit is 8"),
    ] {
        let error = read_layers(layers.clone()).expect_err(&format!("{layers} is accepted"));
        assert!(error.contains(message), "{layers}\n  says {error:?}\n  not  {message:?}");
        assert!(error.starts_with("main: "), "{error}");
    }
    read_layers(nested(8)).expect("eight groups deep");
}

#[test]
fn a_format_1_sidecar_names_the_format_a_new_field_needs() {
    for (layer, field) in [
        (json!({ "id": "a", "kind": "video", "src": "a.mp4" }), "layers[0].kind \"video\""),
        (json!({ "id": "a", "kind": "text", "text": "Hi", "scaleX": 2 }), "layers[0].scaleX"),
        (
            json!({ "id": "a", "kind": "text", "text": "Hi", "keyframes": { "blur": [{ "frame": 0, "value": 1 }] } }),
            "layers[0].keyframes.blur",
        ),
        (
            json!({ "id": "a", "kind": "text", "text": "Hi", "keyframes": { "x": [{ "frame": 0, "value": 1, "easing": "hold" }] } }),
            "layers[0].keyframes.x[0].easing \"hold\"",
        ),
    ] {
        let sidecar = json!({ "format": 1, "compositions": { "main": { "layers": [layer] } } });
        let error = read(&sidecar).expect_err("a format 2 field in format 1");
        assert_eq!(error, format!("main: {field} needs \"format\": 2"));
    }
    assert_eq!(
        read(&json!({ "format": 3, "compositions": {} })),
        Err("the sidecar's format must be 1 or 2".to_owned())
    );
}

fn items(document: &EditDocument, frame: u32) -> Vec<DisplayItem> {
    let images = ImageCache::new(std::env::temp_dir());
    let list = overlay(document, frame, 640.0, 360.0, 1.0, &engine(), &images, &[]).expect("an overlay");
    list.items().to_vec()
}

#[test]
fn a_group_casts_its_shadow_before_its_filters_recolour_it() {
    let layers = json!([
        { "id": "a", "kind": "shape", "parent": "g" },
        { "id": "g", "kind": "group", "shadow": { "color": "#000000" }, "filters": { "invert": 1 }, "blur": 3 },
    ]);
    let filters = items(&read_layers(layers).expect("a group"), 0)
        .into_iter()
        .find_map(|item| if let DisplayItem::SaveLayerFilter { filters } = item { Some(filters) } else { None })
        .expect("the group's filters");
    assert!(
        matches!(filters[..], [LayerFilter::DropShadow { .. }, LayerFilter::ColorMatrix(_), LayerFilter::Blur { .. }]),
        "{filters:?}"
    );
}

#[test]
fn the_text_is_shaped_once_however_many_letters_move() {
    let layers = json!([{
        "id": "a", "kind": "text", "text": "AVAVA", "duration": 60, "textAnimation": { "in": { "kind": "rise", "duration": 10 } },
    }]);
    let document = read_layers(layers).expect("a text");
    let layouts = |frame: u32| -> Vec<_> {
        items(&document, frame)
            .into_iter()
            .filter_map(|item| if let DisplayItem::Text(text) = item { Some((text.layout, text.text)) } else { None })
            .collect()
    };
    let (moving, resting) = (layouts(4), layouts(40));
    assert!(moving.len() > 1, "each letter is at its own height");
    assert_eq!(resting.len(), 1);
    for (_, text) in &moving {
        assert_eq!(text.text, "AVAVA", "every piece keeps the whole text, so its letters stay where the line put them");
    }
    assert_eq!(document.layers[0].text.as_ref().unwrap().transform, TextTransform::None);
}
