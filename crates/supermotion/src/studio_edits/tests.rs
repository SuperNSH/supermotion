use std::{collections::BTreeMap, sync::Arc};

use nsh_core::{BlendMode, TextTransform};
use nsh_render::{FontRegistry, Painter, SkiaTextEngine};
use nsh_scene::display::*;
use serde_json::{Value, json};

use super::*;

fn engine() -> (Arc<FontRegistry>, SkiaTextEngine) {
    let fonts = Arc::new(FontRegistry::new(false));
    let engine = SkiaTextEngine::with_fonts(fonts.clone()).warnings(false);
    (fonts, engine)
}

fn layer(kind: &str, id: &str) -> Value {
    let mut layer = json!({ "id": id, "kind": kind });
    match kind {
        "text" => layer["text"] = json!("Hi"),
        "shape" => layer["shape"] = json!("ellipse"),
        "image" => layer["src"] = json!("assets/logo.png"),
        _ => layer["text"] = json!("Badge"),
    }
    layer
}

fn paint(list: &DisplayList, fonts: &Arc<FontRegistry>) -> Vec<u8> {
    let mut out = vec![0; (list.size().width * list.size().height * 4.0) as usize];
    let mut painter = Painter::new();
    painter.set_font_registry(fonts.clone());
    painter.paint(list, &mut out).expect("paints");
    out
}

fn document(layers: Vec<Value>) -> EditDocument {
    EditDocument::from_value(&json!({ "layers": layers }), 30.0).expect("a document")
}

fn no_images() -> ImageCache {
    ImageCache::new(std::env::temp_dir())
}

fn overlay_of(document: &EditDocument, frame: u32, scale: f32, engine: &SkiaTextEngine) -> DisplayList {
    overlay(document, frame, 200.0, 100.0, scale, engine, &no_images(), &[]).expect("an overlay")
}

fn kinds(list: &DisplayList) -> Vec<&'static str> {
    list.items()
        .iter()
        .map(|item| match item {
            DisplayItem::BoxShadow(_) => "shadow",
            DisplayItem::Text(_) => "text",
            DisplayItem::Canvas(_) => "canvas",
            DisplayItem::StrokeRRect(_) => "stroke",
            DisplayItem::Concat(_) => "concat",
            DisplayItem::ClipRect(_) => "clip-rect",
            DisplayItem::ClipPath { .. } => "clip-path",
            DisplayItem::ClipRRect { .. } => "clip-rrect",
            DisplayItem::SaveLayerAlpha { .. } => "alpha",
            DisplayItem::SaveLayerFilter { filters } => match filters[0] {
                LayerFilter::Blur { .. } => "blur",
                LayerFilter::DropShadow { .. } => "drop-shadow",
                _ => "filter",
            },
            DisplayItem::SaveLayerBlend { .. } => "blend",
            DisplayItem::BackdropFilter { .. } => "backdrop",
            DisplayItem::Save => "save",
            DisplayItem::Restore => "restore",
            DisplayItem::Translate { .. } => "translate",
            DisplayItem::Image(_) => "image",
            DisplayItem::FillRect { .. } => "fill-rect",
            DisplayItem::FillRRect(_) => "fill-rrect",
            _ => "other",
        })
        .collect()
}

#[test]
fn parsing_fills_the_contract_defaults_per_kind_and_strips_inapplicable_fields() {
    let doc = document(vec![layer("text", "l_1"), layer("shape", "l_2"), layer("badge", "l_3"), layer("image", "l_4")]);
    let text = &doc.layers[0];
    assert_eq!((text.name.as_str(), text.visible, text.locked, text.from, text.duration), ("Text", true, false, 0, 30));
    assert_eq!((text.x, text.y, text.width, text.height), (0.0, 0.0, 320.0, 80.0));
    let text = text.text.as_ref().unwrap();
    assert_eq!(
        (text.text.as_str(), text.font_family.as_str(), text.font_size, text.font_weight),
        ("Hi", "Inter", 48.0, 700)
    );
    assert_eq!((text.letter_spacing, text.line_height, text.align, text.color.hex()).3, "#ffffff");
    assert_eq!(
        (text.style, text.transform, text.decoration, text.max_width),
        (FontStyle::Normal, TextTransform::None, Decoration::None, None)
    );
    let shape = &doc.layers[1];
    assert_eq!(
        (shape.width, shape.height, shape.shape, shape.name.as_str()),
        (240.0, 240.0, Some(Shape::Ellipse), "Shape")
    );
    assert_eq!(shape.box_style.as_ref().unwrap().fill, Some(Fill::Solid(Color(0x86aaffff))));
    assert!(shape.text.is_none() && shape.padding.is_none() && shape.box_style.as_ref().unwrap().radius.is_none());
    assert_eq!((shape.blend, shape.blur, shape.backdrop_blur), (BlendMode::Normal, 0.0, 0.0));
    let badge = &doc.layers[2];
    assert_eq!((badge.width, badge.height, badge.padding), (360.0, 56.0, Some(16.0)));
    assert_eq!(badge.box_style.as_ref().unwrap().radius, Some(8.0));
    assert_eq!(badge.text.as_ref().unwrap().align, Align::Center);
    let image = &doc.layers[3];
    assert_eq!(
        (image.width, image.height, image.src.as_deref(), image.fit),
        (240.0, 240.0, Some("assets/logo.png"), Fit::Fill)
    );
    assert_eq!(image.box_style.as_ref().unwrap().radius, Some(12.0));
    assert!(image.box_style.as_ref().unwrap().fill.is_none() && image.text.is_none() && image.padding.is_none());
    let value = doc.to_value();
    let shape = &value["layers"][1];
    assert!(shape.get("text").is_none() && shape.get("padding").is_none() && shape.get("radius").is_none(), "{shape}");
    assert_eq!(shape["fill"], "#86aaff");
    assert!(shape.get("blend").is_none() && shape.get("blur").is_none() && shape.get("starPoints").is_none());
    assert_eq!(value["layers"][0]["text"], "Hi");
    assert_eq!(value["layers"][0]["shadow"], Value::Null);
    assert_eq!(value["layers"][0]["keyframes"], json!({}));
    assert_eq!(value["layers"][3]["src"], "assets/logo.png");
    assert_eq!(value["layers"][3]["fit"], "fill");
    assert!(value.get("markers").is_none(), "no markers, no field");
    assert_eq!(EditDocument::from_value(&value, 30.0).unwrap(), doc, "the stored document round-trips");
}

#[test]
fn parsing_rejects_each_violation_naming_the_field() {
    let fps = 30.0;
    let cases: Vec<(Value, &str)> = vec![
        (json!({ "layers": [], "extra": 1 }), "document.extra"),
        (json!({ "layers": {} }), "document.layers"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "colour": "#fff" }] }), "layers[0].colour"),
        (json!({ "layers": [{ "id": "l_1", "kind": "label" }] }), "layers[0].kind"),
        (json!({ "layers": [{ "id": "l_1" }] }), "layers[0].kind"),
        (json!({ "layers": [{ "kind": "text" }] }), "layers[0].id"),
        (json!({ "layers": [{ "id": "bad id!", "kind": "text" }] }), "layers[0].id"),
        (json!({ "layers": [layer("text", "l_1"), layer("shape", "l_1")] }), "layers[1].id"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "opacity": 1.5 }] }), "layers[0].opacity"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "opacity": -0.1 }] }), "layers[0].opacity"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "scale": 0.001 }] }), "layers[0].scale"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "scale": 101 }] }), "layers[0].scale"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "width": 0 }] }), "layers[0].width"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "x": 1e39 }] }), "layers[0].x"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "x": 100_001 }] }), "layers[0].x"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "y": -100_001 }] }), "layers[0].y"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "rotation": 36_001 }] }), "layers[0].rotation"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "x": null }] }), "layers[0].x"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "y": "12" }] }), "layers[0].y"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "duration": 0 }] }), "layers[0].duration"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "duration": 10_000_001 }] }), "layers[0].duration"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "from": 10_000_001 }] }), "layers[0].from"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "from": -1 }] }), "layers[0].from"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "fontWeight": 650 }] }), "layers[0].fontWeight"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "fontWeight": 50 }] }), "layers[0].fontWeight"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "fontFamily": "Comic\nSans" }] }), "layers[0].fontFamily"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "fontFamily": "" }] }), "layers[0].fontFamily"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "fontFamily": 42 }] }), "layers[0].fontFamily"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "fontSize": 0 }] }), "layers[0].fontSize"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "fontSize": 2001 }] }), "layers[0].fontSize"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "letterSpacing": 41 }] }), "layers[0].letterSpacing"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "lineHeight": 0.4 }] }), "layers[0].lineHeight"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "align": "justify" }] }), "layers[0].align"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "color": "#fff" }] }), "layers[0].color"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "text": 5 }] }), "layers[0].text"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "text": "a".repeat(4001) }] }), "layers[0].text"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "fontStyle": "bold" }] }), "layers[0].fontStyle"),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "textTransform": "small-caps" }] }),
            "layers[0].textTransform",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "textDecoration": "overline" }] }),
            "layers[0].textDecoration",
        ),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "maxWidth": 0 }] }), "layers[0].maxWidth"),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "visible": "yes" }] }), "layers[0].visible"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "shape": "hexagon" }] }), "layers[0].shape"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "strokeWidth": 201 }] }), "layers[0].strokeWidth"),
        (json!({ "layers": [{ "id": "l_1", "kind": "badge", "padding": 401 }] }), "layers[0].padding"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "radius": 401 }] }), "layers[0].radius"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "fill": "red" }] }), "layers[0].fill"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "fill": { "stops": [] } }] }), "layers[0].fill.angle"),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "shape", "fill": { "angle": 361, "stops": [] } }] }),
            "layers[0].fill.angle",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "shape", "fill": { "angle": 90, "stops": [{ "at": 0, "color": "#f00" }] } }] }),
            "layers[0].fill.stops",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "shape", "fill": { "angle": 90, "stops": [{ "at": 0.2, "color": "#f00" }, { "at": 1, "color": "#00f" }] } }] }),
            "layers[0].fill.stops",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "shape", "fill": { "angle": 90, "stops": [{ "at": 0, "color": "#f00" }, { "at": 0, "color": "#00f" }, { "at": 1, "color": "#0f0" }] } }] }),
            "layers[0].fill.stops",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "shape", "fill": { "angle": 90, "stops": [{ "at": 0, "color": "#f00" }, { "at": 1, "color": "#00f" }, { "at": 1, "color": "#0f0" }, { "at": 1, "color": "#0ff" }, { "at": 1, "color": "#ff0" }, { "at": 1, "color": "#fff" }, { "at": 1, "color": "#000" }, { "at": 1, "color": "#888" }, { "at": 1, "color": "#444" }] } }] }),
            "layers[0].fill.stops",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "shape", "fill": { "angle": 90, "stops": [{ "at": 0, "color": "red" }, { "at": 1, "color": "#00f" }] } }] }),
            "layers[0].fill.stops[0].color",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "shape", "shape": "ellipse", "fill": { "angle": 90, "stops": [{ "at": 0, "color": "#ff0000" }, { "at": 1, "color": "#0000ff" }] } }] }),
            "layers[0].fill gradients are for rect and badge",
        ),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "blend": "divide" }] }), "layers[0].blend"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "blur": 101 }] }), "layers[0].blur"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "backdropBlur": 101 }] }), "layers[0].backdropBlur"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "starPoints": 2 }] }), "layers[0].starPoints"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "starInner": 0.96 }] }), "layers[0].starInner"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "headLength": 3 }] }), "layers[0].headLength"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "headAngle": 81 }] }), "layers[0].headAngle"),
        (json!({ "layers": [{ "id": "l_1", "kind": "image", "src": "../x.png" }] }), "layers[0].src"),
        (json!({ "layers": [{ "id": "l_1", "kind": "image", "src": "/etc/x.png" }] }), "layers[0].src"),
        (json!({ "layers": [{ "id": "l_1", "kind": "image", "src": "assets//x.png" }] }), "layers[0].src"),
        (json!({ "layers": [{ "id": "l_1", "kind": "image", "src": "assets/../../x.png" }] }), "layers[0].src"),
        (json!({ "layers": [{ "id": "l_1", "kind": "image", "src": "assets\\x.png" }] }), "layers[0].src"),
        (json!({ "layers": [{ "id": "l_1", "kind": "image", "src": "assets/x.txt" }] }), "layers[0].src"),
        (json!({ "layers": [{ "id": "l_1", "kind": "image", "src": "http://evil.example/x.png" }] }), "layers[0].src"),
        (json!({ "layers": [{ "id": "l_1", "kind": "image", "fit": "stretch" }] }), "layers[0].fit"),
        (json!({ "layers": [{ "id": "l_1", "kind": "image" }] }), "layers[0].src"),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "shape", "shadow": { "color": "#000000", "blur": 201 } }] }),
            "layers[0].shadow.blur",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "shape", "shadow": { "color": "#000000", "spread": 1 } }] }),
            "layers[0].shadow.spread",
        ),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "shadow": { "x": 1 } }] }), "layers[0].shadow.color"),
        (json!({ "layers": [{ "id": "l_1", "kind": "shape", "shadow": 5 }] }), "layers[0].shadow"),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "keyframes": { "x": [{ "frame": 0, "value": 0 }, { "frame": 0, "value": 1 }] } }] }),
            "layers[0].keyframes.x",
        ),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "keyframes": { "x": [] } }] }), "layers[0].keyframes.x"),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "keyframes": { "left": [] } }] }),
            "layers[0].keyframes.left",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "keyframes": { "x": [{ "frame": 0 }] } }] }),
            "layers[0].keyframes.x[0].value",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "duration": 10, "keyframes": { "x": [{ "frame": 0, "value": 1 }, { "frame": 10, "value": 2 }] } }] }),
            "layers[0].keyframes.x[1].frame is beyond the layer's duration",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "keyframes": { "x": [{ "frame": 0, "value": 1, "ease": "spring" }] } }] }),
            "layers[0].keyframes.x[0].ease",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "keyframes": { "opacity": [{ "frame": 0, "value": 2 }] } }] }),
            "layers[0].keyframes.opacity",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "keyframes": { "scale": [{ "frame": 0, "value": 0 }] } }] }),
            "layers[0].keyframes.scale",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "keyframes": { "x": [{ "frame": 0, "value": 0, "easing": "bounce" }] } }] }),
            "layers[0].keyframes.x[0].easing",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "transitionIn": { "kind": "zoom" } }] }),
            "layers[0].transitionIn.kind",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "transitionIn": { "kind": "fade", "duration": 0 } }] }),
            "layers[0].transitionIn.duration",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "transitionIn": { "kind": "fade", "duration": 241 } }] }),
            "layers[0].transitionIn.duration",
        ),
        (
            json!({ "layers": [{ "id": "l_1", "kind": "text", "transitionIn": { "kind": "fade", "speed": 2 } }] }),
            "layers[0].transitionIn.speed",
        ),
        (json!({ "layers": [{ "id": "l_1", "kind": "text", "transitionIn": "fade" }] }), "layers[0].transitionIn"),
        (json!("[]"), "document"),
        (json!({ "layers": [], "markers": {} }), "document.markers"),
        (
            json!({ "layers": [], "markers": [{ "frame": 3, "label": "a" }, { "frame": 3, "label": "b" }] }),
            "document.markers[1] is on the frame of document.markers[0]",
        ),
        (json!({ "layers": [], "markers": [{ "frame": -1 }] }), "document.markers[0].frame"),
        (json!({ "layers": [], "markers": [{ "frame": 10_000_001 }] }), "document.markers[0].frame"),
        (json!({ "layers": [], "markers": [{}] }), "document.markers[0].frame"),
        (json!({ "layers": [], "markers": [{ "frame": 1, "label": "a\u{7}b" }] }), "document.markers[0].label"),
        (json!({ "layers": [], "markers": [{ "frame": 1, "label": "x".repeat(121) }] }), "document.markers[0].label"),
        (json!({ "layers": [], "markers": [{ "frame": 1, "color": "#fff" }] }), "document.markers[0].color"),
    ];
    for (value, field) in cases {
        match EditDocument::from_value(&value, fps) {
            Ok(parsed) => panic!("{value} was accepted as {}", parsed.to_value()),
            Err(error) => assert!(error.contains(field), "{value}: {error:?} does not name {field}"),
        }
    }
    let many = vec![layer("text", "l_1"); MAX_LAYERS + 1];
    assert!(EditDocument::from_value(&json!({ "layers": many }), fps).unwrap_err().contains("1024"));
    let markers = vec![json!({ "frame": 1 }); MAX_LAYERS + 1];
    assert!(EditDocument::from_value(&json!({ "layers": [], "markers": markers }), fps).is_err());
}

#[test]
fn the_new_limits_admit_a_thousand_layers_and_long_values() {
    let many: Vec<Value> = (0..MAX_LAYERS).map(|index| layer("text", &format!("l_{index}"))).collect();
    assert_eq!(document(many).layers.len(), MAX_LAYERS);
    let keyframes: Vec<Value> = (0..MAX_KEYFRAMES).map(|frame| json!({ "frame": frame, "value": frame })).collect();
    let doc = document(vec![json!({
        "id": "l_1", "kind": "text", "text": "a".repeat(4000), "fontFamily": "Comic Sans", "x": -100_000, "y": 100_000,
        "rotation": -36_000, "scale": 100, "fontSize": 2000, "duration": 512,
        "keyframes": { "x": keyframes }
    })]);
    assert_eq!(doc.layers[0].text.as_ref().unwrap().font_family, "Comic Sans");
    assert_eq!(doc.layers[0].keyframes.of(Property::X).len(), MAX_KEYFRAMES);
    let badge = document(vec![
        json!({ "id": "l_1", "kind": "badge", "strokeWidth": 200, "padding": 400, "shadow": { "color": "#000000", "blur": 200 }, "text": "" }),
    ]);
    assert_eq!(badge.layers[0].box_style.as_ref().unwrap().stroke_width, 200.0);
    assert_eq!(badge.layers[0].padding, Some(400.0));
    assert_eq!(badge.layers[0].text.as_ref().unwrap().text, "");
}

#[test]
fn markers_are_sorted_kept_on_the_sidecar_and_counted_by_is_empty() {
    let doc = EditDocument::from_value(
        &json!({ "layers": [], "markers": [{ "frame": 40, "label": "Outro" }, { "frame": 12 }, { "frame": 5, "label": "Intro" }] }),
        30.0,
    )
    .expect("a document");
    assert_eq!(
        doc.markers,
        vec![
            Marker { frame: 5, label: "Intro".into(), color: None },
            Marker { frame: 12, label: String::new(), color: None },
            Marker { frame: 40, label: "Outro".into(), color: None }
        ]
    );
    assert!(doc.to_value()["markers"][0]["label"] == "Intro" && doc.to_value()["markers"][1]["label"] == "");
    assert!(!doc.is_empty(), "markers alone make a document");
    let mut compositions = BTreeMap::from([("animated".to_owned(), doc.clone())]);
    let text = EditDocument::sidecar_value(&compositions).to_string();
    assert_eq!(EditDocument::read_sidecar(&text, |_| 30.0).unwrap(), compositions);
    assert!(
        EditDocument::read_sidecar("{\"format\": 1, \"compositions\": {\"a\": {\"layers\": []}}}", |_| 30.0)
            .unwrap()["a"]
            .markers
            .is_empty()
    );
    compositions.get_mut("animated").unwrap().markers.clear();
    assert!(EditDocument::sidecar_value(&compositions)["compositions"]["animated"].get("markers").is_none());
    assert!(compositions["animated"].is_empty());
}

#[cfg(unix)]
#[test]
fn image_sources_are_read_once_and_never_outside_the_project() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let root = dir.path().canonicalize().expect("the root");
    std::fs::create_dir_all(root.join("assets")).unwrap();
    let png = tiny_png();
    std::fs::write(root.join("assets/logo.png"), &png).unwrap();
    std::fs::write(root.join("assets/notes.txt"), b"nope").unwrap();
    let elsewhere = tempfile::tempdir().expect("another temp dir");
    std::fs::write(elsewhere.path().join("secret.png"), &png).unwrap();
    std::os::unix::fs::symlink(elsewhere.path().join("secret.png"), root.join("assets/link.png")).unwrap();
    std::os::unix::fs::symlink(root.join("assets/logo.png"), root.join("assets/inside.png")).unwrap();
    let cache = ImageCache::new(&root);
    let image = cache.load("assets/logo.png").expect("the logo");
    assert_eq!(image.size, Some((2, 2)));
    assert_eq!(image.bytes.as_ref(), png.as_slice());
    assert!(Arc::ptr_eq(&image, &cache.load("assets/logo.png").unwrap()), "the bytes are read once");
    assert!(cache.load("assets/inside.png").is_ok(), "a link that stays inside the project is fine");
    for (src, reason) in [
        ("../secret.png", "traversal"),
        ("assets/missing.png", "missing"),
        ("assets/notes.txt", "not an image"),
        ("assets/link.png", "a link out of the project"),
        ("assets", "a directory"),
    ] {
        let error = cache.load(src).err().unwrap_or_else(|| panic!("{src} was read"));
        assert!(!error.is_empty(), "{reason}");
    }
    assert!(ImageCache::new(root.join("nowhere")).load("assets/logo.png").is_err());
    let good = document(vec![json!({ "id": "l_1", "kind": "image", "src": "assets/logo.png" }), layer("text", "l_2")]);
    assert_eq!(check_images(&good, &root), Ok(()));
    let bad = document(vec![
        json!({ "id": "l_1", "kind": "image", "src": "assets/logo.png" }),
        json!({ "id": "l_2", "kind": "image", "src": "assets/missing.png" }),
    ]);
    let error = check_images(&bad, &root).unwrap_err();
    assert!(error.starts_with("layers[1].src names no image in the project"), "{error}");
    let mut changed = png.clone();
    changed.extend_from_slice(b"\0\0\0\0\0\0\0\0");
    std::fs::write(root.join("assets/logo.png"), &changed).unwrap();
    let again = cache.load("assets/logo.png").unwrap();
    assert_ne!(again.stamp, image.stamp, "a rewritten file is read again");
    assert_eq!(again.bytes.len(), changed.len());
}

#[test]
fn a_vanished_image_is_listed_with_its_layer_and_hides_like_the_hide_list() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let root = dir.path().canonicalize().expect("the root");
    std::fs::create_dir_all(root.join("assets")).unwrap();
    std::fs::write(root.join("assets/logo.png"), tiny_png()).unwrap();
    let (_, engine) = engine();
    let logo =
        json!({ "id": "l_1", "kind": "image", "src": "assets/logo.png", "x": 10, "y": 10, "width": 40, "height": 20 });
    let card = json!({ "id": "l_2", "kind": "shape", "shape": "rect", "x": 100, "y": 100, "width": 40, "height": 40, "fill": "#ff8800" });
    let doc = document(vec![
        logo.clone(),
        card.clone(),
        json!({ "id": "l_3", "kind": "image", "src": "assets/gone.png", "x": 60, "y": 60, "width": 40, "height": 20 }),
    ]);
    let cache = ImageCache::new(&root);
    let missing = missing_images(&doc, &cache);
    assert_eq!(missing.len(), 1, "only the vanished file is listed");
    assert_eq!(missing[0].id, "l_3");
    assert!(
        missing[0].message.starts_with("layers[2].src names no image in the project: assets/gone.png:"),
        "{}",
        missing[0].message
    );
    assert_eq!(check_images(&doc, &root), Err(missing[0].message.clone()), "render, still and check still refuse");
    let hidden: Vec<String> = missing.iter().map(|missing| missing.id.clone()).collect();
    let with_gone = overlay(&doc, 3, 200.0, 100.0, 1.0, &engine, &cache, &hidden).unwrap();
    let without = overlay(&document(vec![logo, card]), 3, 200.0, 100.0, 1.0, &engine, &cache, &[]).unwrap();
    assert_eq!(with_gone.hash(), without.hash(), "a vanished image paints as if its layer were hidden");
    assert!(cache.exists("assets/logo.png").is_ok() && cache.exists("assets/gone.png").is_err());

    std::fs::remove_file(root.join("assets/logo.png")).unwrap();
    let missing = missing_images(&doc, &cache);
    assert_eq!(
        missing.iter().map(|missing| missing.id.as_str()).collect::<Vec<_>>(),
        ["l_1", "l_3"],
        "the first broken layer comes first"
    );
    assert!(
        missing[0].message.starts_with("layers[0].src names no image in the project: assets/logo.png"),
        "{}",
        missing[0].message
    );
    std::fs::write(root.join("assets/logo.png"), tiny_png()).unwrap();
    assert_eq!(missing_images(&doc, &cache).len(), 1, "a restored file clears its layer");
}

fn tiny_png() -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, 2, 2);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255])
        .unwrap();
    out
}

#[test]
fn hidden_ids_leave_the_other_layers_untouched() {
    let (_, engine) = engine();
    let doc = document(vec![
        json!({ "id": "l_1", "kind": "shape", "shape": "rect", "x": 4, "y": 4, "width": 20, "height": 20 }),
        json!({ "id": "l_2", "kind": "shape", "shape": "rect", "x": 60, "y": 4, "width": 20, "height": 20, "fill": "#ff8800" }),
    ]);
    let all = overlay_of(&doc, 3, 1.0, &engine);
    let hidden = overlay(&doc, 3, 200.0, 100.0, 1.0, &engine, &no_images(), &["l_2".to_owned()]).unwrap();
    assert_eq!(kinds(&hidden).iter().filter(|kind| **kind == "fill-rrect").count(), 1, "{:?}", kinds(&hidden));
    assert_eq!(kinds(&all).iter().filter(|kind| **kind == "fill-rrect").count(), 2);
    let only =
        overlay(&doc, 3, 200.0, 100.0, 1.0, &engine, &no_images(), &["l_2".to_owned(), "l_1".to_owned()]).unwrap();
    assert_eq!(only.len(), 0, "every layer hidden paints nothing");
    assert_eq!(
        hidden.hash(),
        overlay(&doc, 3, 200.0, 100.0, 1.0, &engine, &no_images(), &["l_2".to_owned()]).unwrap().hash()
    );
    assert_ne!(hidden.hash(), all.hash());
}

#[test]
fn hide_lists_up_to_sixteen_layer_ids() {
    assert_eq!(parse_hide(""), Some(Vec::new()));
    assert_eq!(parse_hide("scale=0.5"), Some(Vec::new()));
    assert_eq!(parse_hide("hide=l_1,l_2"), Some(vec!["l_1".to_owned(), "l_2".to_owned()]));
    assert_eq!(parse_hide("hide=a"), Some(vec!["a".to_owned()]));
    assert_eq!(parse_hide("hide=l_1,l_1"), Some(vec!["l_1".to_owned()]), "duplicates collapse");
    assert!(valid_layer_id(&"a".repeat(64)) && !valid_layer_id(&"a".repeat(65)));
    for bad in [
        "hide=l_1,",
        "hide=l_1;;l_2",
        "hide=l l",
        "hide=../../etc",
        "hide=%20",
        "hide=l_1,l_2,l_3,l_4,l_5,l_6,l_7,l_8,l_9,l_10,l_11,l_12,l_13,l_14,l_15,l_16,l_17",
    ] {
        assert_eq!(parse_hide(bad), None, "{bad}");
    }
}

#[test]
fn a_badge_with_empty_text_paints_nothing_in_the_overlay_and_the_tsx() {
    let (fonts, engine) = engine();
    let doc = document(vec![
        json!({ "id": "l_1", "kind": "badge", "name": "Hollow", "text": "" }),
        json!({ "id": "l_2", "kind": "badge", "name": "Label", "text": "NEW" }),
    ]);
    let both = overlay_of(&doc, 0, 1.0, &engine);
    let painted: Vec<&str> = kinds(&both).into_iter().filter(|kind| !matches!(*kind, "save" | "restore")).collect();
    assert_eq!(painted, ["fill-rrect", "text"], "only the badge with text paints");
    let labelled = document(vec![json!({ "id": "l_2", "kind": "badge", "name": "Label", "text": "NEW" })]);
    assert_eq!(
        paint(&both, &fonts),
        paint(&overlay_of(&labelled, 0, 1.0, &engine), &fonts),
        "the empty badge leaves no box"
    );
    let tsx = to_tsx(&doc, 320, 180, &engine);
    let hollow = tsx.split("function Layer_Hollow").nth(1).unwrap().split("function Layer_Label").next().unwrap();
    assert!(
        hollow.contains(r#"{""}"#) && !hollow.contains("backgroundColor") && !hollow.contains("padding"),
        "{hollow}"
    );
}

#[test]
fn measured_reports_the_badge_and_text_sizes_the_overlay_paints() {
    let (_, engine) = engine();
    let doc = document(vec![
        json!({ "id": "l_1", "kind": "badge", "text": "NEW", "padding": 30 }),
        json!({ "id": "l_2", "kind": "badge", "text": "A longer badge label that wraps", "padding": 12, "maxWidth": 160 }),
        json!({ "id": "l_3", "kind": "text", "text": "First line\nSecond line", "width": 300, "fontSize": 28 }),
        json!({ "id": "l_4", "kind": "text", "text": "A line that is wrapped by a max width", "width": 300, "fontSize": 32, "maxWidth": 180 }),
        json!({ "id": "l_5", "kind": "shape", "shape": "rect" }),
    ]);
    let sizes = measured(&doc, &engine);
    assert_eq!(sizes.len(), 4, "shapes are not measured");
    assert_eq!(sizes["l_1"], badge_size(&doc.layers[0], &engine));
    assert_eq!(sizes["l_1"].0, 360.0, "the badge keeps its minimum width");
    assert!(sizes["l_1"].1 > 56.0, "the padding grows the badge: {:?}", sizes["l_1"]);
    let wrapped = sizes["l_2"];
    assert!(wrapped.0 <= 160.0 && wrapped.1 > 56.0 + 24.0, "a badge wraps at maxWidth: {wrapped:?}");
    assert!(sizes["l_3"].0 <= 300.0 && sizes["l_3"].1 > 56.0, "two lines are taller than one: {:?}", sizes["l_3"]);
    assert!(
        sizes["l_4"].0 <= 180.0 && sizes["l_4"].1 > sizes["l_3"].1,
        "the text wraps at maxWidth: {:?}",
        sizes["l_4"]
    );
    let single = measured(
        &document(vec![json!({ "id": "l_1", "kind": "text", "text": "First line", "width": 300, "fontSize": 28 })]),
        &engine,
    );
    assert!(single["l_1"].1 < sizes["l_3"].1);
}

#[test]
fn component_names_come_from_the_layer_names_and_never_collide() {
    let doc = document(vec![
        json!({ "id": "l_ab12", "kind": "text", "name": "Headline" }),
        json!({ "id": "l_2", "kind": "text", "name": "My Box!" }),
        json!({ "id": "l_3", "kind": "text", "name": "My Box" }),
        json!({ "id": "l_4", "kind": "text", "name": "Headline" }),
        json!({ "id": "l_5", "kind": "text", "name": "///" }),
        json!({ "id": "l_6", "kind": "text", "name": "2B" }),
    ]);
    let layers: Vec<&Layer> = doc.layers.iter().collect();
    assert_eq!(
        component_names(&layers),
        vec!["Layer_Headline", "Layer_My_Box", "Layer_My_Box_2", "Layer_Headline_2", "Layer_Unnamed", "Layer_2B"]
    );
    let tsx = to_tsx(&doc, 320, 180, &engine().1);
    assert!(tsx.contains("function Layer_My_Box_2()") && !tsx.contains("Layer_l_"), "{tsx}");
}

#[test]
fn a_corner_radius_and_the_stroke_follow_the_pixel_ratio() {
    let (_, engine) = engine();
    let doc = document(vec![
        json!({ "id": "l_1", "kind": "shape", "shape": "rect", "x": 0, "y": 0, "width": 40, "height": 40, "radius": 60, "stroke": "#000000", "strokeWidth": 4 }),
    ]);
    for (scale, expected) in [(0.5, 10.0), (1.0, 20.0), (2.0, 40.0)] {
        let list = overlay_of(&doc, 0, scale, &engine);
        let fill = list
            .items()
            .iter()
            .find_map(|item| match item {
                DisplayItem::FillRRect(fill) => Some(fill.radii.top_left),
                _ => None,
            })
            .expect("a rounded fill");
        assert_eq!(fill, expected, "scale {scale}");
        let stroke = list
            .items()
            .iter()
            .find_map(|item| match item {
                DisplayItem::StrokeRRect(stroke) => Some(stroke.stroke.widths[0]),
                _ => None,
            })
            .expect("a stroke");
        assert_eq!(stroke, 4.0 * scale);
    }
    let badge = document(vec![json!({ "id": "l_1", "kind": "badge", "text": "NEW", "radius": 20, "padding": 2 })]);
    let list = overlay_of(&badge, 0, 2.0, &engine);
    let radii = list
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::FillRRect(fill) => Some(fill.radii.top_left),
            _ => None,
        })
        .expect("a rounded badge");
    assert_eq!(radii, 40.0, "the radius is in points, doubled at pixel ratio 2");
    let clamped = document(vec![json!({ "id": "l_1", "kind": "badge", "text": "NEW", "radius": 30, "padding": 2 })]);
    let list = overlay_of(&clamped, 0, 2.0, &engine);
    let radii = list
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::FillRRect(fill) => Some(fill.radii.top_left),
            _ => None,
        })
        .expect("a rounded badge");
    assert_eq!(radii, 56.0, "a badge clamps the radius to half its measured height");
}

#[test]
fn a_text_block_is_centred_even_when_it_overflows_its_box() {
    let (_, engine) = engine();
    let doc = document(vec![
        json!({ "id": "l_1", "kind": "text", "text": "One\nTwo\nThree\nFour", "x": 10, "y": 20, "width": 300, "height": 60, "fontSize": 32 }),
    ]);
    let list = overlay_of(&doc, 0, 2.0, &engine);
    let text = list
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::Text(text) => Some((text.origin.y, text.size.height, text.center_y)),
            _ => None,
        })
        .expect("a text item");
    assert!(!text.2, "the overlay centres the block itself");
    assert!(text.0 < 40.0, "a block taller than its 60 pt box starts above the box: {:?}", text);
}

#[test]
fn keyframes_are_sorted_and_static_values_win_without_them() {
    let doc = document(vec![json!({
        "id": "l_1", "kind": "text", "x": 50,
        "keyframes": { "x": [
            { "frame": 24, "value": 400, "easing": "linear" },
            { "frame": 0, "value": 100, "easing": "easeOut" }
        ] }
    })]);
    let x = doc.layers[0].keyframes.of(Property::X);
    assert_eq!(
        x.iter().map(|keyframe| (keyframe.frame, keyframe.value, keyframe.easing)).collect::<Vec<_>>(),
        vec![(0, 100.0, Easing::EaseOut), (24, 400.0, Easing::Linear)]
    );
    assert_eq!(sample(x, 0, 50.0), 100.0);
    assert_eq!(sample(x, 12, 50.0), 100.0 + 300.0 * ease(Easing::EaseOut, 0.5));
    assert_eq!(sample(x, 24, 50.0), 400.0);
    assert_eq!(sample(x, 40, 50.0), 400.0);
    assert_eq!(sample(doc.layers[0].keyframes.of(Property::Y), 3, 50.0), 50.0, "no keyframes keeps the static value");
    assert_eq!(doc.to_value()["layers"][0]["keyframes"]["x"][0]["frame"], 0);
}

#[test]
fn easing_matches_the_contract_formulas() {
    assert_eq!(ease(Easing::Linear, 0.5), 0.5);
    assert_eq!(ease(Easing::EaseIn, 0.0), 0.0);
    assert_eq!(ease(Easing::EaseIn, 0.5), 0.125);
    assert_eq!(ease(Easing::EaseIn, 1.0), 1.0);
    assert_eq!(ease(Easing::EaseOut, 0.0), 0.0);
    assert_eq!(ease(Easing::EaseOut, 0.5), 0.875);
    assert_eq!(ease(Easing::EaseOut, 1.0), 1.0);
    assert_eq!(ease(Easing::EaseInOut, 0.0), 0.0);
    assert_eq!(ease(Easing::EaseInOut, 0.25), 0.0625);
    assert_eq!(ease(Easing::EaseInOut, 0.5), 0.5);
    assert_eq!(ease(Easing::EaseInOut, 0.75), 1.0 - 0.125 / 2.0);
    assert_eq!(ease(Easing::EaseInOut, 1.0), 1.0);
    assert_eq!(ease(Easing::Spring, 0.0), 0.0);
    assert_eq!(ease(Easing::Spring, 1.0), 1.0);
    let spring = ease(Easing::Spring, 0.5);
    assert!((spring - 1.0).abs() < 0.06, "spring at 0.5 is {spring}");
    assert!(ease(Easing::Spring, 0.4) > 1.0, "the spring overshoots");
}

#[test]
fn transition_progress_runs_over_the_window_and_reverses_for_out() {
    let transition = Transition { kind: TransitionKind::Fade, duration: 6, delay: 0, easing: Easing::Linear };
    assert_eq!(transition_progress(&transition, 0, 20, false), Some(0.0));
    assert_eq!(transition_progress(&transition, 3, 20, false), Some(0.5));
    assert_eq!(transition_progress(&transition, 6, 20, false), None);
    assert_eq!(transition_progress(&transition, 13, 20, true), None);
    assert_eq!(transition_progress(&transition, 14, 20, true), Some(1.0));
    assert_eq!(transition_progress(&transition, 15, 20, true), Some(5.0 / 6.0));
    assert_eq!(transition_progress(&transition, 17, 20, true), Some(0.5));
    assert!((transition_progress(&transition, 19, 20, true).unwrap() - 1.0 / 6.0).abs() < 1e-6);
    assert_eq!(
        transition_progress(&Transition { duration: 40, ..transition }, 0, 20, true),
        Some(1.0),
        "clamped to the layer"
    );
    assert_eq!(transition_progress(&Transition { duration: 40, ..transition }, 10, 20, true), Some(0.5));
}

#[test]
fn the_overlay_changes_over_the_keyframes_and_a_slide_and_is_stable() {
    let (_fonts, engine) = engine();
    let doc = document(vec![json!({
        "id": "l_1", "kind": "text", "text": "Headline", "x": 20, "y": 40,
        "keyframes": { "x": [{ "frame": 0, "value": 20, "easing": "easeOut" }, { "frame": 24, "value": 220, "easing": "linear" }] },
        "transitionIn": { "kind": "slideUp", "duration": 12, "easing": "easeOut" }
    })]);
    let lists = [0, 6, 12].map(|frame| overlay_of(&doc, frame, 1.0, &engine));
    assert_eq!(lists[0].len(), 0, "a slide at p = 0 is fully transparent");
    let hashes: Vec<[u8; 32]> = lists.iter().map(DisplayList::hash).collect();
    assert_ne!(hashes[1], hashes[2]);
    let again = overlay_of(&doc, 6, 1.0, &engine);
    assert_eq!(again.hash(), hashes[1], "the same inputs give the same list");
    assert_eq!(format!("{:?}", again.items()), format!("{:?}", lists[1].items()));
    let six = place(&doc.layers[0], 6, 320.0, 180.0, &engine).unwrap();
    assert!((six.top - (40.0 + 0.125 * 140.0)).abs() < 1e-4, "{:?}", six.top);
    assert!((six.left - (20.0 + 200.0 * ease(Easing::EaseOut, 0.25))).abs() < 1e-4, "{:?}", six.left);
    assert!((six.opacity - 1.0).abs() < 1e-6);
}

#[test]
fn slide_down_and_slide_right_start_beyond_the_opposite_edges() {
    let (_, engine) = engine();
    let doc = document(vec![json!({
        "id": "l_1", "kind": "shape", "shape": "rect", "x": 50, "y": 60, "width": 80, "height": 40,
        "transitionIn": { "kind": "slideDown", "duration": 4, "easing": "linear" },
        "transitionOut": { "kind": "slideRight", "duration": 4, "easing": "linear" }
    })]);
    let down = place(&doc.layers[0], 1, 320.0, 180.0, &engine).unwrap();
    assert!((down.top - (60.0 - 0.75 * 100.0)).abs() < 1e-4, "{:?}", down);
    assert!((down.left - 50.0).abs() < 1e-4 && (down.opacity - 0.5).abs() < 1e-6, "{:?}", down);
    let right = place(&doc.layers[0], 30 - 2, 320.0, 180.0, &engine).unwrap();
    assert!((right.left - (50.0 - 0.5 * 130.0)).abs() < 1e-4, "{:?}", right);
    assert!((right.top - 60.0).abs() < 1e-4, "{:?}", right);
}

#[test]
fn compositing_is_bit_identical_and_leaves_the_frame_alone_when_nothing_is_visible() {
    let (fonts, engine) = engine();
    let mut base = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::new(10, 20, 30, 255));
    base.push(DisplayItem::FillRect { rect: Rect::new(4.0, 4.0, 32.0, 24.0), paint: Paint::solid(Rgba::WHITE) });
    let doc = document(vec![
        json!({ "id": "l_1", "kind": "shape", "shape": "rect", "from": 4, "x": 8, "y": 8, "width": 40, "height": 20 }),
    ]);
    let merged = composite(&base, &overlay_of(&doc, 5, 1.0, &engine));
    assert_eq!(merged.len(), base.len() + 3);
    let first = paint(&merged, &fonts);
    let second = paint(&composite(&base, &overlay_of(&doc, 5, 1.0, &engine)), &fonts);
    assert_eq!(first, second, "two composites give the same pixels");
    assert_ne!(first, paint(&base, &fonts), "the layer changes the frame");
    for untouched in [
        composite(&base, &overlay_of(&EditDocument::default(), 5, 1.0, &engine)),
        composite(&base, &overlay_of(&doc, 3, 1.0, &engine)),
        composite(&base, &overlay_of(&doc, 4 + 30, 1.0, &engine)),
    ] {
        assert_eq!(untouched.len(), base.len());
        assert_eq!(paint(&untouched, &fonts), paint(&base, &fonts));
    }
    let empty_text = document(vec![json!({ "id": "l_1", "kind": "text", "text": "" })]);
    assert_eq!(overlay_of(&empty_text, 0, 1.0, &engine).len(), 0, "an empty text paints nothing");
}

#[test]
fn every_kind_paints_and_the_shadow_stroke_gradient_blend_and_backdrop_reach_the_list() {
    let (fonts, engine) = engine();
    let doc = document(vec![
        json!({ "id": "l_1", "kind": "badge", "text": "New", "x": 4, "y": 4, "shadow": { "color": "#00000080", "x": 2, "y": 3, "blur": 4 }, "stroke": "#ff8800", "strokeWidth": 2 }),
        json!({ "id": "l_2", "kind": "shape", "shape": "arrow", "x": 4, "y": 40, "width": 100, "height": 20 }),
        json!({ "id": "l_3", "kind": "shape", "shape": "star", "x": 120, "y": 4, "width": 60, "height": 60, "rotation": 15, "scale": 1.5, "transitionIn": { "kind": "wipe", "duration": 6 } }),
        json!({ "id": "l_4", "kind": "text", "text": "Blurred", "transitionIn": { "kind": "blur", "duration": 6 }, "opacity": 0.5 }),
        json!({ "id": "l_5", "kind": "text", "text": "Hidden", "visible": false }),
        json!({ "id": "l_6", "kind": "shape", "shape": "ellipse", "transitionIn": { "kind": "circleIris", "duration": 6 }, "shadow": { "color": "#ff0000", "x": 0, "y": 0, "blur": 8 } }),
        json!({ "id": "l_7", "kind": "shape", "shape": "rect", "x": 180, "y": 4, "width": 16, "height": 16, "fill": { "angle": 90, "stops": [{ "at": 0, "color": "#ff0000" }, { "at": 1, "color": "#0000ff" }] }, "blend": "multiply", "backdropBlur": 4 }),
    ]);
    for frame in [0, 2, 5] {
        let list = overlay_of(&doc, frame, 2.0, &engine);
        let pixels = paint(&list, &fonts);
        assert_eq!(pixels.len(), 400 * 200 * 4);
        let again = paint(&overlay_of(&doc, frame, 2.0, &engine), &fonts);
        assert_eq!(pixels, again, "frame {frame}");
    }
    let list = overlay_of(&doc, 2, 2.0, &engine);
    let kinds = kinds(&list);
    for kind in [
        "shadow",
        "text",
        "canvas",
        "stroke",
        "concat",
        "clip-rect",
        "clip-path",
        "alpha",
        "blur",
        "drop-shadow",
        "fill-rrect",
        "blend",
        "backdrop",
        "clip-rrect",
    ] {
        assert!(kinds.contains(&kind), "{kind} is painted: {kinds:?}");
    }
    assert!(!kinds.contains(&"other"), "{kinds:?}");
    let gradient = list
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::FillRRect(fill) => match &fill.paint {
                Paint::Linear(gradient) => Some(gradient.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("a linear gradient");
    assert_eq!(gradient.stops.len(), 2);
    assert!(
        gradient.start.x < gradient.end.x && (gradient.start.y - gradient.end.y).abs() < 1e-4,
        "90deg runs left to right: {:?} {:?}",
        gradient.start,
        gradient.end
    );
    let blurred = place(&doc.layers[3], 3, 200.0, 100.0, &engine).unwrap();
    assert!(
        (blurred.blur - 24.0 * (1.0 - ease(Easing::EaseOut, 0.5))).abs() < 1e-4,
        "sigma 24 at the eased p = 0.5: {:?}",
        blurred.blur
    );
    let backdrop = list.items().iter().position(|item| matches!(item, DisplayItem::BackdropFilter { .. })).unwrap();
    let alpha = list.items().iter().position(|item| matches!(item, DisplayItem::SaveLayerBlend { .. })).unwrap();
    assert!(backdrop < alpha, "the backdrop is drawn outside the blend layer");
}

fn backdrop_document() -> EditDocument {
    document(vec![
        json!({ "id": "l_1", "kind": "shape", "shape": "rect", "x": 20, "y": 10, "width": 80, "height": 40, "fill": "#ffffff33", "stroke": "#ffffff80", "strokeWidth": 2, "radius": 12, "rotation": 10, "scale": 1.1, "backdropBlur": 12, "shadow": { "color": "#00000080", "x": 4, "y": 6, "blur": 8 } }),
        json!({ "id": "l_2", "kind": "badge", "text": "NEW", "x": 20, "y": 70, "padding": 8, "backdropBlur": 6, "shadow": { "color": "#ff0000", "x": 0, "y": 2, "blur": 4 } }),
        json!({ "id": "l_3", "kind": "shape", "shape": "rect", "x": 120, "y": 10, "width": 40, "height": 40, "fill": "#ff8800", "transitionIn": { "kind": "wipe", "duration": 6 }, "opacity": 0.5, "blur": 2, "blend": "multiply", "backdropBlur": 4 }),
    ])
}

#[test]
fn a_backdrop_blur_layer_closes_its_group_so_no_save_or_rounded_clip_leaks_into_later_items() {
    let (_, engine) = engine();
    let doc = backdrop_document();
    for frame in [0, 3] {
        let list = overlay_of(&doc, frame, 1.0, &engine);
        let mut depth = 0usize;
        let mut rounded: Vec<bool> = Vec::new();
        for item in list.items() {
            match item {
                DisplayItem::Save
                | DisplayItem::SaveLayerAlpha { .. }
                | DisplayItem::SaveLayerFilter { .. }
                | DisplayItem::SaveLayerBlend { .. }
                | DisplayItem::BackdropFilter { .. }
                | DisplayItem::SaveLayerShader { .. } => {
                    depth += 1;
                    rounded.push(false);
                }
                DisplayItem::Restore | DisplayItem::RestoreLayer => {
                    depth = depth.checked_sub(1).unwrap_or_else(|| panic!("frame {frame}: a Restore closes nothing"));
                    rounded.pop();
                }
                DisplayItem::ClipRRect { .. } => {
                    *rounded.last_mut().expect("a clip inside an open group") = true;
                }
                DisplayItem::BoxShadow(_)
                | DisplayItem::StrokeRRect(_)
                | DisplayItem::FillRRect(_)
                | DisplayItem::FillRect { .. } => {
                    assert!(
                        !rounded.iter().any(|set| *set),
                        "frame {frame}: the backdrop's rounded clip is still active at {item:?}"
                    );
                }
                _ => {}
            }
        }
        assert_eq!(depth, 0, "frame {frame}: the list ends {depth} saves deep");
        let kinds = kinds(&list);
        assert!(kinds.contains(&"backdrop") && kinds.contains(&"clip-rrect") && kinds.contains(&"shadow"), "{kinds:?}");
    }
}

#[test]
fn a_backdrop_blur_frame_painted_after_another_frame_on_the_same_painter_is_the_fresh_frame() {
    let (fonts, engine) = engine();
    let doc = backdrop_document();
    let fresh = paint(&overlay_of(&doc, 3, 1.0, &engine), &fonts);
    let mut reused = vec![0; fresh.len()];
    let mut painter = Painter::new();
    painter.set_font_registry(fonts.clone());
    painter.paint(&overlay_of(&doc, 0, 1.0, &engine), &mut reused).expect("paints frame 0");
    painter.paint(&overlay_of(&doc, 3, 1.0, &engine), &mut reused).expect("paints frame 3");
    assert_eq!(reused, fresh, "frame 3 after frame 0 on one painter is the frame a fresh painter makes");
}

#[test]
fn a_null_fill_stroke_radius_or_padding_clears_the_default_and_round_trips() {
    let (fonts, engine) = engine();
    let doc = document(vec![
        json!({ "id": "l_1", "kind": "shape", "name": "Outlined", "shape": "rect", "x": 10, "y": 10, "width": 40, "height": 20, "fill": null, "stroke": "#0b0d11", "strokeWidth": 3, "radius": null }),
        json!({ "id": "l_2", "kind": "badge", "name": "Tag", "text": "NEW", "x": 10, "y": 40, "fill": null, "padding": null, "radius": null }),
        json!({ "id": "l_3", "kind": "shape", "name": "Bare", "shape": "rect", "x": 10, "y": 60, "width": 40, "height": 20, "fill": null, "stroke": null, "shadow": null, "transitionIn": null }),
        json!({ "id": "l_4", "kind": "shape", "name": "Shadowed", "shape": "rect", "x": 60, "y": 10, "width": 40, "height": 20, "fill": null, "shadow": { "color": "#00000080", "x": 2, "y": 3, "blur": 4 } }),
        json!({ "id": "l_5", "kind": "shape", "name": "Ring", "shape": "ellipse", "x": 120, "y": 10, "width": 40, "height": 20, "fill": null, "stroke": "#ff8800", "strokeWidth": 2 }),
    ]);
    let outlined = &doc.layers[0];
    let outlined_box = outlined.box_style.as_ref().unwrap();
    assert!(outlined_box.fill.is_none(), "null clears the fill");
    assert_eq!((outlined_box.stroke, outlined_box.radius), (Some(Color(0x0b0d11ff)), Some(0.0)));
    assert_eq!(outlined.to_value()["fill"], Value::Null, "a cleared fill is written as null");
    assert_eq!(outlined.to_value()["radius"], 0, "a null radius is no radius");
    let tag = &doc.layers[1];
    assert_eq!(tag.box_style.as_ref().unwrap().fill, None, "a badge loses its plate");
    assert_eq!(tag.padding, Some(0.0), "a null padding is 0");
    assert_eq!((tag.to_value()["fill"].clone(), tag.to_value()["padding"].clone()), (Value::Null, json!(0)));
    let bare = &doc.layers[2];
    assert!(bare.box_style.as_ref().unwrap().fill.is_none() && bare.box_style.as_ref().unwrap().stroke.is_none());
    assert!(bare.shadows.is_empty() && bare.transition_in.is_none() && bare.transition_out.is_none());
    assert_eq!((bare.to_value()["fill"].clone(), bare.to_value()["stroke"].clone()), (Value::Null, Value::Null));
    assert_eq!(EditDocument::from_value(&doc.to_value(), 30.0).unwrap(), doc, "the cleared fields round-trip");
    assert!(
        EditDocument::from_value(
            &json!({ "layers": [{ "id": "l_1", "kind": "text", "keyframes": { "x": null } }] }),
            30.0
        )
        .is_err(),
        "a null keyframe list stays refused"
    );

    let list = overlay_of(&doc, 0, 1.0, &engine);
    let kinds = kinds(&list);
    for kind in ["stroke", "shadow", "text", "canvas"] {
        assert!(kinds.contains(&kind), "{kind} is painted without a fill: {kinds:?}");
    }
    assert!(!kinds.contains(&"fill-rrect") && !kinds.contains(&"fill-rect"), "nothing is filled: {kinds:?}");
    let pixels = paint(&list, &fonts);
    let at = |x: usize, y: usize| -> [u8; 4] { pixels[(y * 200 + x) * 4..(y * 200 + x) * 4 + 4].try_into().unwrap() };
    assert_eq!(at(29, 19), [0, 0, 0, 0], "the outlined rect's centre is left to the composition");
    assert_eq!(at(11, 19), [0x0b, 0x0d, 0x11, 255], "its 3 pt stroke is painted");
    assert_eq!(at(29, 69), [0, 0, 0, 0], "a rect with no fill and no stroke paints nothing");
    assert_eq!(at(79, 19)[3], 128, "a rect with no fill still paints its shadow: {:?}", at(79, 19));
    assert_eq!(at(139, 19), [0, 0, 0, 0], "the ring's centre is left to the composition");
    assert_eq!(at(120, 20), [255, 136, 0, 255], "the ring's 2 pt stroke is painted: {:?}", at(120, 20));

    let tsx = to_tsx(&doc, 320, 180, &engine);
    let component = |name: &str| {
        tsx.split(&format!("function Layer_{name}()")).nth(1).expect(name).split("\n}\n").next().unwrap().to_owned()
    };
    let outlined = component("Outlined");
    assert!(outlined.contains("borderWidth: 3,") && outlined.contains("borderColor: \"#0b0d11\","), "{outlined}");
    assert!(outlined.contains("borderRadius: 0,"), "{outlined}");
    assert!(!outlined.contains("backgroundColor") && !outlined.contains("backgroundImage"), "{outlined}");
    let tag = component("Tag");
    assert!(tag.contains("<Text") && tag.contains("padding: 0,") && !tag.contains("backgroundColor"), "{tag}");
    assert!(!component("Bare").contains("backgroundColor") && !component("Shadowed").contains("backgroundColor"));
    assert!(component("Ring").contains("<Ellipse fill=\"none\""), "{}", component("Ring"));
}

#[test]
fn both_clips_of_a_layer_are_intersected() {
    let (_, engine) = engine();
    let doc = document(vec![json!({
        "id": "l_1", "kind": "shape", "shape": "rect", "x": 0, "y": 0, "width": 80, "height": 40, "duration": 8,
        "transitionIn": { "kind": "wipe", "duration": 6, "easing": "linear" },
        "transitionOut": { "kind": "wipe", "duration": 6, "easing": "linear" }
    })]);
    let placed = place(&doc.layers[0], 3, 320.0, 180.0, &engine).unwrap();
    assert_eq!(placed.clips, [Some(Clip::Wipe(0.5)), Some(Clip::Wipe(5.0 / 6.0))]);
    let list = overlay_of(&doc, 3, 1.0, &engine);
    assert_eq!(kinds(&list).iter().filter(|kind| **kind == "clip-rect").count(), 2, "{:?}", kinds(&list));
    let tsx = to_tsx(&doc, 320, 180, &engine);
    assert!(
        tsx.contains("clipPath: enter() < 1 ? `inset(0 ${(1 - enter()) * 100}% 0 0)` : \"none\"")
            && tsx.contains("clipPath: leave() < 1 ? `inset(0 ${(1 - leave()) * 100}% 0 0)` : \"none\""),
        "{tsx}"
    );
    assert_eq!(place(&doc.layers[0], 0, 320.0, 180.0, &engine), None, "a wipe at p = 0 hides the layer");
}

#[test]
fn an_image_layer_paints_through_the_store_with_its_intrinsic_size() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir_all(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/logo.png"), tiny_png()).unwrap();
    let images = ImageCache::new(dir.path());
    let (_, engine) = engine();
    let doc = document(vec![
        json!({ "id": "l_1", "kind": "image", "src": "assets/logo.png", "x": 4, "y": 4, "width": 40, "height": 20, "fit": "cover", "stroke": "#000000", "strokeWidth": 2, "radius": 6 }),
    ]);
    let list = overlay(&doc, 0, 200.0, 100.0, 2.0, &engine, &images, &[]).expect("an overlay");
    let kinds = kinds(&list);
    assert!(kinds.contains(&"image") && kinds.contains(&"stroke"), "{kinds:?}");
    let image = list
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::Image(image) => Some(image.clone()),
            _ => None,
        })
        .expect("an image item");
    assert_eq!(image.fit, ImageFit::Cover);
    assert_eq!(image.natural_size, Some(Size::new(4.0, 4.0)), "2 px at pixel ratio 2");
    assert_eq!(
        (image.rect.x, image.rect.y, image.rect.width, image.rect.height),
        (12.0, 12.0, 72.0, 32.0),
        "the content box sits inside the 2 pt border"
    );
    assert_eq!(image.radii.top_left, 8.0, "the radius loses the border");
    assert_eq!(image.data.as_deref(), Some(tiny_png().as_slice()));
    assert!(image.key.starts_with("assets/logo.png@"));
    assert!(
        overlay(&doc, 0, 200.0, 100.0, 1.0, &engine, &ImageCache::new(std::env::temp_dir()), &[]).is_err(),
        "a missing file is an error"
    );
}

#[test]
fn the_sidecar_round_trips_every_composition() {
    let first = document(vec![layer("text", "l_1")]);
    let second = document(vec![layer("badge", "l_2")]);
    let mut compositions =
        BTreeMap::from([("animated".to_owned(), first.clone()), ("still".to_owned(), second.clone())]);
    let text = EditDocument::sidecar_value(&compositions).to_string();
    let loaded = EditDocument::read_sidecar(&text, |_| 30.0).expect("reads");
    assert_eq!(loaded, compositions);
    assert!(EditDocument::read_sidecar("{\"format\": 3, \"compositions\": {}}", |_| 30.0).is_err());
    assert!(EditDocument::read_sidecar("{\"compositions\": {}}", |_| 30.0).is_err());
    assert!(EditDocument::read_sidecar("{", |_| 30.0).is_err());
    compositions.clear();
    assert_eq!(
        EditDocument::read_sidecar(&EditDocument::sidecar_value(&compositions).to_string(), |_| 30.0).unwrap().len(),
        0
    );
}

#[test]
fn the_tsx_export_names_each_layer_and_its_keyframes() {
    let (_, engine) = engine();
    let doc = document(vec![
        json!({
            "id": "l_ab12", "kind": "text", "name": "Headline", "text": "Hi\nthere", "from": 3, "x": 10,
            "keyframes": { "x": [{ "frame": 0, "value": 10, "easing": "easeOut" }, { "frame": 24, "value": 110 }] },
            "transitionIn": { "kind": "slideUp", "duration": 12, "easing": "spring" }
        }),
        json!({ "id": "9l", "kind": "shape", "name": "Star", "shape": "star", "scale": 1.5, "duration": 31, "shadow": { "color": "#00000080", "x": 2, "y": 3, "blur": 4 },
                 "keyframes": { "rotation": [{ "frame": 0, "value": 0 }, { "frame": 30, "value": 360, "easing": "spring" }] } }),
        json!({ "id": "l_3", "kind": "badge", "name": "Tag", "text": "New", "stroke": "#ff8800", "strokeWidth": 2, "shadow": { "color": "#00000040", "x": 0, "y": 4, "blur": 8 } }),
        json!({ "id": "l_4", "kind": "text", "name": "Hidden", "text": "Hidden", "visible": false }),
    ]);
    let tsx = to_tsx(&doc, 320, 180, &engine);
    assert_eq!(tsx.matches("<Sequence ").count(), 4, "{tsx}");
    for needle in [
        "function Layer_Headline()",
        "function Layer_Star()",
        "function Layer_Tag()",
        "function Layer_Hidden()",
        "import { Text, View } from \"nsh\";",
        "import { AbsoluteFill, Sequence, Easing, Star, interpolate, keyframes, useCurrentFrame } from \"supermotion\";",
        "const xAt = keyframes([{ at: 0, value: 10, easing: EASE.easeOut }, { at: 24, value: 110 }]);",
        "const enter = () => interpolate(frame(), [0, 12], [0, 1], { easing: EASE.spring, extrapolateLeft: \"clamp\", extrapolateRight: \"clamp\" });",
        "left: xAt(frame())",
        "top: (1 - enter()) * 180,",
        "opacity: Math.max(0, Math.min(1, 2 * enter())),",
        "<Sequence from={3} durationInFrames={30} name={\"Headline\"}>",
        "transform: `rotate(${rotationAt(frame())}deg) scale(1.5)`",
        "const rotationAt = keyframes([{ at: 0, value: 0 }, { at: 30, value: 360, easing: EASE.spring }]);",
        "<Star fill=\"#86aaff\" cx={120} cy={120} outerRadius={120} innerRadius={54} points={5} stroke=\"none\" style={{ filter: \"drop-shadow(2px 3px 4px #00000080)\" }} />",
        "borderWidth: 2,",
        "borderColor: \"#ff8800\",",
        "boxShadow: \"0px 4px 8px #00000040\"",
        "<Text style={{ fontSize: 20, fontFamily: \"Inter\", fontWeight: 600, lineHeight: 24, textAlign: \"center\", color: \"#0b0d11\" }}>{\"New\"}</Text>",
        "export function StudioOverlay()",
    ] {
        assert!(tsx.contains(needle), "{needle:?} is missing from\n{tsx}");
    }
    let hidden = tsx.split("function Layer_Hidden()").nth(1).expect("the hidden layer");
    assert!(hidden.contains("display: \"none\","), "a hidden layer is exported switched off:\n{hidden}");
    let empty = to_tsx(&EditDocument::default(), 320, 180, &engine);
    assert!(empty.contains("return null;") && !empty.contains("import"));
}

#[test]
fn the_tsx_export_carries_the_new_styles() {
    let (_, engine) = engine();
    let doc = document(vec![
        json!({ "id": "l_1", "kind": "shape", "name": "Gradient", "shape": "rect", "fill": { "angle": 90, "stops": [{ "at": 0, "color": "#ff0000" }, { "at": 1, "color": "#0000ff" }] }, "blend": "multiply", "blur": 2, "backdropBlur": 4 }),
        json!({ "id": "l_2", "kind": "image", "name": "Logo", "src": "assets/logo.png", "fit": "cover", "radius": 8, "stroke": "#0b0d11", "strokeWidth": 2 }),
        json!({ "id": "l_3", "kind": "shape", "name": "Arrow", "shape": "arrow", "stroke": "#ffffff", "headLength": 40, "headAngle": 20 }),
        json!({ "id": "l_4", "kind": "shape", "name": "Star", "shape": "star", "starPoints": 6, "starInner": 0.3 }),
        json!({ "id": "l_5", "kind": "text", "name": "Styled", "text": "Hi", "fontStyle": "italic", "textTransform": "uppercase", "textDecoration": "underline", "maxWidth": 120, "transitionIn": { "kind": "blur", "duration": 6, "easing": "easeIn" }, "transitionOut": { "kind": "fade", "duration": 6, "easing": "easeOut" } }),
        json!({ "id": "l_6", "kind": "shape", "name": "Ellipse", "shape": "ellipse", "stroke": "#ffffff", "strokeWidth": 0, "transitionIn": { "kind": "slideDown", "duration": 6 }, "transitionOut": { "kind": "slideRight", "duration": 6 } }),
        json!({ "id": "l_10", "kind": "shape", "name": "Placed", "shape": "rect", "x": 50, "y": 50, "transitionIn": { "kind": "slideDown", "duration": 6 } }),
        json!({ "id": "l_7", "kind": "shape", "name": "Box", "shape": "rect", "blur": 3, "transitionIn": { "kind": "blur", "duration": 6 }, "transitionOut": { "kind": "blur", "duration": 6 } }),
        json!({ "id": "l_8", "kind": "shape", "name": "Iris", "shape": "rect", "width": 160, "height": 60, "transitionIn": { "kind": "circleIris", "duration": 6 }, "transitionOut": { "kind": "wipe", "duration": 6 } }),
        json!({ "id": "l_9", "kind": "text", "name": "Empty", "text": "" }),
    ]);
    let tsx = to_tsx(&doc, 320, 180, &engine);
    for needle in [
        "import { AbsoluteFill, Sequence, Img, Arrow, Easing, Ellipse, Star, interpolate, useCurrentFrame } from \"supermotion\";",
        "backgroundImage: \"linear-gradient(90deg, #ff0000 0%, #0000ff 100%)\"",
        "mixBlendMode: \"multiply\"",
        "filter: \"blur(2px)\"",
        "backdropFilter: \"blur(4px)\"",
        "src=\"asset:/assets/logo.png\" style={{ width: \"100%\", height: \"100%\", objectFit: \"cover\", borderRadius: 6 }} />",
        "overflow: \"hidden\"",
        "<Arrow fill=\"none\" from={[0, 120]} to={[240, 120]} headLength={40} headAngle={20} stroke=\"#ffffff\" strokeWidth={4} cap=\"round\" join=\"round\" />",
        "<Star fill=\"#86aaff\" cx={120} cy={120} outerRadius={120} innerRadius={36} points={6} stroke=\"none\" />",
        "fontStyle: \"italic\",",
        "textTransform: \"uppercase\",",
        "textDecorationLine: \"underline\",",
        "width: 120,",
        "easeIn: Easing.in(Easing.cubic),",
        "{ easing: EASE.easeIn, extrapolateLeft",
        "<Ellipse fill=\"#86aaff\" cx={120} cy={120} radiusX={120} radiusY={120} stroke=\"none\" />",
        "top: -(1 - enter()) * 240,",
        "left: -(1 - leave()) * 240,",
        "top: 50 - (1 - enter()) * (50 + 240),",
        "filter: `blur(${(1 - enter()) * 24}px)`",
        "filter: `blur(${3 + (1 - enter()) * 24 + (1 - leave()) * 24}px)`",
        "<View style={{ position: \"absolute\", left: 80 - irisEnter(), top: 30 - irisEnter(), borderRadius: irisEnter(), width: irisEnter() * 2, height: irisEnter() * 2, overflow: enter() < 1 ? \"hidden\" : \"visible\" }}>",
        "<View style={{ position: \"absolute\", left: -80 + irisEnter(), top: -30 + irisEnter(), width: 160, height: 60, clipPath: leave() < 1 ? `inset(0 ${(1 - leave()) * 100}% 0 0)` : \"none\" }}>",
        "<Text style={{ fontSize: 48, fontFamily: \"Inter\", fontWeight: 700, lineHeight: 57.600002, textAlign: \"left\", color: \"#ffffff\" }}>{\"\"}</Text>",
    ] {
        assert!(tsx.contains(needle), "{needle:?} is missing from\n{tsx}");
    }
    assert!(
        !tsx.contains("backgroundColor: \"#ff0000\"")
            && !tsx.contains("backgroundColor: \"#0000ff\"")
            && !tsx.contains("maxWidth"),
        "{tsx}"
    );
    let names: Vec<&str> = tsx
        .lines()
        .filter_map(|line| line.strip_prefix("function ").map(|rest| rest.split('(').next().unwrap()))
        .collect();
    assert_eq!(
        names,
        [
            "Layer_Gradient",
            "Layer_Logo",
            "Layer_Arrow",
            "Layer_Star",
            "Layer_Styled",
            "Layer_Ellipse",
            "Layer_Placed",
            "Layer_Box",
            "Layer_Iris",
            "Layer_Empty"
        ]
    );
}

#[test]
fn an_arrow_head_taller_than_its_box_is_painted_in_full() {
    let (fonts, engine) = engine();
    let doc = document(vec![json!({
        "id": "l_1", "kind": "shape", "name": "Arrow", "shape": "arrow", "x": 0, "y": 100, "width": 200, "height": 48,
        "stroke": "#ff8800", "strokeWidth": 4, "headLength": 60, "headAngle": 45,
    })]);
    let list = overlay(&doc, 0, 320.0, 200.0, 1.0, &engine, &no_images(), &[]).expect("an overlay");
    let (x, y) = list
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::Translate { x, y } => Some((*x, *y)),
            _ => None,
        })
        .expect("the canvas origin");
    assert_eq!((x, y), (-4.0, 78.0), "the frame is snapped to device pixels like nsh's layout");
    let canvas = list
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::Canvas(canvas) => Some((canvas.size.width, canvas.size.height)),
            _ => None,
        })
        .expect("a canvas");
    assert_eq!(canvas, (208.0, 92.0), "the canvas spans the head's bounds plus the stroke width: {canvas:?}");
    let pixels = paint(&list, &fonts);
    let at = |x: usize, y: usize| -> [u8; 4] { pixels[(y * 320 + x) * 4..(y * 320 + x) * 4 + 4].try_into().unwrap() };
    assert_eq!(at(168, 92), [255, 136, 0, 255], "the upper wing is painted above the box");
    assert_eq!(at(168, 156), [255, 136, 0, 255], "the lower wing is painted below the box");
    assert_eq!(at(168, 70), [0, 0, 0, 0], "nothing is painted beyond the wing tips");
}

#[test]
fn an_image_export_rounds_the_img_inside_its_border() {
    let (_, engine) = engine();
    let doc = document(vec![
        json!({ "id": "l_1", "kind": "image", "name": "Plain", "src": "assets/logo.png" }),
        json!({ "id": "l_2", "kind": "image", "name": "Rounded", "src": "assets/logo.png", "fit": "scale-down", "radius": 8, "stroke": "#0b0d11", "strokeWidth": 2 }),
        json!({ "id": "l_3", "kind": "image", "name": "Thick", "src": "assets/logo.png", "radius": 2, "stroke": "#0b0d11", "strokeWidth": 4 }),
    ]);
    let tsx = to_tsx(&doc, 320, 180, &engine);
    let component = |name: &str| {
        tsx.split(&format!("function Layer_{name}()")).nth(1).expect(name).split("\n}\n").next().unwrap().to_owned()
    };
    assert!(
        component("Plain").contains("borderRadius: 12,")
            && component("Plain").contains("<Img src=\"asset:/assets/logo.png\" style={{ width: \"100%\", height: \"100%\", objectFit: \"fill\", borderRadius: 12 }} />"),
        "{}",
        component("Plain")
    );
    assert!(
        component("Rounded").contains("borderRadius: 8,")
            && component("Rounded").contains("<Img src=\"asset:/assets/logo.png\" style={{ width: \"100%\", height: \"100%\", objectFit: \"scale-down\", borderRadius: 6 }} />"),
        "{}",
        component("Rounded")
    );
    assert!(component("Thick").contains("objectFit: \"fill\", borderRadius: 0 }}"), "{}", component("Thick"));
}

#[test]
fn the_bundled_fonts_are_served_by_family_and_the_defaults_are_sorted() {
    assert_eq!(fonts(), ["Inter", "JetBrains Mono", "Newsreader", "Oswald", "Space Grotesk"]);
    for family in FAMILIES {
        let bytes = bundled_font(family).expect("a bundled family");
        assert_eq!(&bytes[..4], &[0x00, 0x01, 0x00, 0x00], "a TrueType signature for {family}");
    }
    assert!(bundled_font("Comic Sans").is_none());
}

#[test]
fn badge_size_and_text_inset_include_border_width() {
    let (_, engine) = engine();
    let plain = document(vec![
        json!({ "id": "l_1", "kind": "badge", "text": "NEW", "x": 10, "y": 20, "width": 1, "height": 1, "padding": 8, "strokeWidth": 0 }),
    ]);
    let bordered = document(vec![
        json!({ "id": "l_1", "kind": "badge", "text": "NEW", "x": 10, "y": 20, "width": 1, "height": 1, "padding": 8, "stroke": "#ffffff", "strokeWidth": 6 }),
    ]);
    let plain_box = place(&plain.layers[0], 0, 320.0, 180.0, &engine).expect("plain badge");
    let bordered_box = place(&bordered.layers[0], 0, 320.0, 180.0, &engine).expect("bordered badge");
    assert!((bordered_box.width - plain_box.width - 12.0).abs() < 1e-4, "width adds 2 * border");
    assert!((bordered_box.height - plain_box.height - 12.0).abs() < 1e-4, "height adds 2 * border");
    let text_origin = |doc: &EditDocument| {
        overlay_of(doc, 0, 1.0, &engine)
            .items()
            .iter()
            .find_map(|item| match item {
                DisplayItem::Text(text) => Some((text.origin.x, text.origin.y)),
                _ => None,
            })
            .expect("badge text")
    };
    let (px, py) = text_origin(&plain);
    let (bx, by) = text_origin(&bordered);
    assert!((bx - px - 6.0).abs() < 1e-4, "text x shifts by border: {px} -> {bx}");
    assert!((by - py - 6.0).abs() < 1e-4, "text y shifts by border: {py} -> {by}");
}

#[test]
fn tree_blends_inside_propagates_through_nested_groups() {
    let doc = document(vec![
        json!({ "id": "child", "kind": "shape", "shape": "rect", "parent": "g_inner", "x": 0, "y": 0, "width": 40, "height": 20, "blend": "multiply" }),
        json!({ "id": "g_inner", "kind": "group", "parent": "g_outer", "x": 0, "y": 0, "width": 100, "height": 50 }),
        json!({ "id": "g_outer", "kind": "group", "x": 0, "y": 0, "width": 200, "height": 100 }),
    ]);
    let tree = super::tree::Tree::of(&doc);
    assert!(tree.blends_inside(1), "inner group sees child blend");
    assert!(tree.blends_inside(2), "outer group sees nested blend");
}
