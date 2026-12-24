use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use nsh_render::{FontRegistry, SkiaTextEngine};
use serde_json::{Map, Value, json};
use supermotion::{EditDocument, FrameRange, FramesJob, Renderer, render_frames, to_tsx};

mod parity;

use parity::{Limits, parity_failure};

const SIZE: (u32, u32) = (320, 180);
const SPAN: u32 = 12;
const LOOKS: [u32; 3] = [1, 5, 10];
const LIMITS: Limits = Limits { mean: 1.5, worst: 36 };
const TIGHT_LIMITS: Limits = Limits { mean: 0.8, worst: 36 };
const EASINGS: [&str; 9] = [
    "linear",
    "easeIn",
    "easeOut",
    "easeInOut",
    "spring",
    "hold",
    "bounceOut",
    "elasticOut",
    "cubic-bezier(0.34, 1.56, 0.64, 1)",
];
const TRANSITIONS: [&str; 9] =
    ["fade", "slideUp", "slideDown", "slideLeft", "slideRight", "scalePop", "blur", "wipe", "circleIris"];
const BLENDS: [&str; 6] = ["multiply", "screen", "overlay", "difference", "hue", "plus-lighter"];
const FILTERS: [&str; 7] = ["brightness", "contrast", "saturate", "hue", "grayscale", "sepia", "invert"];

struct Dice(u64);

impl Dice {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn real(&mut self, low: f64, high: f64) -> f64 {
        ((low + self.unit() * (high - low)) * 100.0).round() / 100.0
    }

    fn whole(&mut self, limit: usize) -> usize {
        (self.unit() * limit as f64) as usize
    }

    fn chance(&mut self, odds: f64) -> bool {
        self.unit() < odds
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.whole(items.len())]
    }

    fn color(&mut self) -> String {
        let alpha = if self.chance(0.2) { "a0" } else { "ff" };
        format!("#{:06x}{alpha}", self.whole(0x100_0000))
    }

    fn track(&mut self, low: f64, high: f64) -> Value {
        let (first, last) = (self.real(low, high), self.real(low, high));
        json!([
            { "frame": 0, "value": first, "easing": self.pick(&EASINGS) },
            { "frame": 9, "value": last, "easing": "linear" },
        ])
    }

    fn color_track(&mut self) -> Value {
        let (first, last) = (self.color(), self.color());
        json!([
            { "frame": 0, "value": first, "easing": self.pick(&EASINGS) },
            { "frame": 9, "value": last, "easing": "linear" },
        ])
    }

    fn transition(&mut self) -> Value {
        json!({ "kind": self.pick(&TRANSITIONS), "duration": 2 + self.whole(6), "easing": self.pick(&EASINGS), "delay": self.whole(3) })
    }

    fn shadow(&mut self, inset: bool) -> Value {
        json!({ "color": self.color(), "x": self.real(-8.0, 8.0), "y": self.real(-8.0, 8.0), "blur": self.real(0.0, 10.0), "inset": inset && self.chance(0.5) })
    }

    fn motion(&mut self) -> Value {
        json!({
            "kind": self.pick(&["typewriter", "fade", "rise", "drop", "pop", "blur"]),
            "unit": self.pick(&["character", "word", "line"]),
            "duration": 1 + self.whole(6),
            "stagger": self.whole(3),
            "easing": self.pick(&EASINGS),
        })
    }
}

fn put(layer: &mut Map<String, Value>, field: &str, value: Value) {
    layer.insert(field.to_owned(), value);
}

fn keyed(layer: &mut Map<String, Value>, table: &str, property: &str, track: Value) {
    let tracks = layer.entry(table).or_insert_with(|| json!({}));
    tracks[property] = track;
}

fn dress(dice: &mut Dice, layer: &mut Map<String, Value>, group: bool, rounds: bool) {
    const ODDS: f64 = 0.16;
    if dice.chance(ODDS) {
        put(layer, "rotation", json!(dice.real(-60.0, 60.0)));
    }
    if dice.chance(ODDS) {
        put(layer, "opacity", json!(dice.real(0.3, 1.0)));
    }
    if dice.chance(ODDS) {
        put(layer, "scale", json!(dice.real(0.6, 1.4)));
    }
    if dice.chance(ODDS) {
        put(layer, "scaleX", json!(dice.pick(&["-1", "1.3", "0.7"]).parse::<f64>().expect("a number")));
        put(layer, "scaleY", json!(dice.real(0.7, 1.3)));
    }
    if dice.chance(ODDS) {
        put(layer, "anchor", json!({ "x": dice.real(-0.2, 1.2), "y": dice.real(-0.2, 1.2) }));
    }
    if dice.chance(ODDS) {
        put(layer, "blur", json!(dice.real(0.0, 6.0)));
    }
    if dice.chance(ODDS) {
        let mut filters = json!({});
        for _ in 0..3 {
            let name = dice.pick(&FILTERS);
            filters[name] = json!(match name {
                "hue" => dice.real(-180.0, 180.0),
                "grayscale" | "sepia" | "invert" => dice.real(0.0, 1.0),
                _ => dice.real(0.3, 2.0),
            });
        }
        put(layer, "filters", filters);
        let first = dice.whole(FILTERS.len());
        let order: Vec<&str> = (0..FILTERS.len()).map(|step| FILTERS[(first + step * 3) % FILTERS.len()]).collect();
        put(layer, "filterOrder", json!(order));
    }
    if dice.chance(ODDS) {
        put(
            layer,
            "mask",
            json!({
                "shape": dice.pick(&["rect", "ellipse"]),
                "x": dice.real(-0.2, 0.4),
                "y": dice.real(-0.2, 0.4),
                "width": dice.real(0.3, 1.1),
                "height": dice.real(0.3, 1.1),
                "radius": dice.real(0.0, 20.0),
                "feather": dice.real(0.0, 8.0),
                "invert": dice.chance(0.3),
            }),
        );
    }
    if dice.chance(ODDS) {
        let shadows: Vec<Value> = (0..1 + dice.whole(3)).map(|_| dice.shadow(rounds)).collect();
        put(layer, "shadows", json!(shadows));
    }
    if dice.chance(ODDS) {
        put(layer, "blend", json!(dice.pick(&BLENDS)));
    }
    if dice.chance(ODDS) {
        put(layer, "transitionIn", dice.transition());
    }
    if dice.chance(ODDS) {
        put(layer, "transitionOut", dice.transition());
    }
    for (property, low, high) in [
        ("x", 10.0, 120.0),
        ("y", 10.0, 80.0),
        ("rotation", -40.0, 40.0),
        ("scale", 0.5, 1.4),
        ("opacity", 0.1, 1.0),
        ("width", 60.0, 160.0),
        ("height", 40.0, 100.0),
        ("scaleX", 0.5, 1.5),
        ("scaleY", 0.5, 1.5),
        ("blur", 0.0, 6.0),
        ("brightness", 0.4, 1.8),
        ("contrast", 0.4, 1.8),
        ("saturate", 0.0, 2.0),
        ("hue", -180.0, 180.0),
    ] {
        let sized = property == "width" || property == "height";
        if dice.chance(0.05) && !(group && sized) {
            keyed(layer, "keyframes", property, dice.track(low, high));
        }
    }
}

fn boxed(dice: &mut Dice, layer: &mut Map<String, Value>, fills: bool, rounds: bool) {
    if fills {
        let gradient = rounds && dice.chance(0.25);
        let fill = if gradient {
            json!({ "angle": dice.real(0.0, 360.0), "stops": [{ "at": 0, "color": dice.color() }, { "at": 1, "color": dice.color() }] })
        } else {
            json!(dice.color())
        };
        put(layer, "fill", fill);
        if !gradient && dice.chance(0.15) {
            keyed(layer, "colorKeyframes", "fill", dice.color_track());
        }
    }
    if dice.chance(0.4) {
        put(layer, "stroke", json!(dice.color()));
        put(layer, "strokeWidth", json!(dice.real(1.0, 8.0)));
        if dice.chance(0.2) {
            keyed(layer, "keyframes", "strokeWidth", dice.track(0.0, 10.0));
        }
        if dice.chance(0.2) {
            keyed(layer, "colorKeyframes", "stroke", dice.color_track());
        }
    }
    if !rounds {
        return;
    }
    put(layer, "radius", json!(dice.real(0.0, 40.0)));
    if dice.chance(0.3) {
        put(layer, "corners", json!({ "topLeft": dice.real(0.0, 60.0), "bottomRight": dice.real(0.0, 30.0) }));
    }
    if dice.chance(0.15) {
        keyed(layer, "keyframes", dice.pick(&["radius", "radiusTopRight", "radiusBottomLeft"]), dice.track(0.0, 50.0));
    }
}

fn written(dice: &mut Dice, layer: &mut Map<String, Value>, kind: &str) {
    put(layer, "fontSize", json!(dice.real(14.0, 30.0).round()));
    put(layer, "fontFamily", json!(dice.pick(&["Inter", "Oswald", "Newsreader", "JetBrains Mono", "Space Grotesk"])));
    put(layer, "color", json!(dice.color()));
    put(layer, "align", json!(dice.pick(&["left", "center", "right"])));
    if dice.chance(0.2) {
        put(layer, "letterSpacing", json!(dice.real(-1.0, 6.0)));
        put(layer, "lineHeight", json!(dice.real(0.9, 1.8)));
    }
    if dice.chance(0.2) {
        put(layer, "textTransform", json!(dice.pick(&["uppercase", "lowercase", "capitalize"])));
    }
    if dice.chance(0.2) {
        put(layer, "textDecoration", json!(dice.pick(&["underline", "line-through"])));
    }
    if kind != "badge" && dice.chance(0.3) {
        put(layer, "verticalAlign", json!(dice.pick(&["top", "middle", "bottom"])));
    }
    if kind != "badge" && dice.chance(0.3) {
        put(layer, "textStroke", json!(dice.color()));
        put(layer, "textStrokeWidth", json!(dice.real(1.0, 5.0)));
    }
    if dice.chance(0.12) {
        keyed(layer, "keyframes", "fontSize", dice.track(12.0, 32.0));
    }
    if dice.chance(0.12) {
        keyed(layer, "keyframes", "letterSpacing", dice.track(0.0, 6.0));
    }
    if dice.chance(0.12) {
        keyed(layer, "colorKeyframes", "color", dice.color_track());
    }
}

fn subject(dice: &mut Dice, id: &str) -> Value {
    let kind = dice.pick(&["shape", "shape", "text", "text", "badge", "image", "video", "caption"]);
    let shape = dice.pick(&["rect", "rect", "ellipse", "triangle", "star", "line", "arrow"]);
    let rounds = matches!(kind, "badge" | "image" | "video") || (kind == "shape" && shape == "rect");
    let base = json!({
        "id": id, "kind": kind, "name": id, "from": 0, "duration": SPAN,
        "x": dice.real(20.0, 120.0), "y": dice.real(15.0, 70.0),
        "width": dice.real(90.0, 180.0), "height": dice.real(50.0, 100.0),
    });
    let Value::Object(mut layer) = base else { unreachable!("an object") };
    match kind {
        "shape" => {
            put(&mut layer, "shape", json!(shape));
            if shape == "star" {
                put(&mut layer, "starPoints", json!(3 + dice.whole(6)));
            }
            boxed(dice, &mut layer, true, rounds);
        }
        "text" => {
            put(&mut layer, "text", json!(dice.pick(&["Studio parity", "Two lines\nof words", "AVA fi office"])));
            written(dice, &mut layer, kind);
            if dice.chance(0.3) {
                put(&mut layer, "textAnimation", json!({ "in": dice.motion(), "out": dice.motion() }));
            }
        }
        "badge" => {
            put(&mut layer, "text", json!("New badge"));
            put(&mut layer, "padding", json!(dice.real(0.0, 20.0)));
            written(dice, &mut layer, kind);
            boxed(dice, &mut layer, true, true);
        }
        "caption" => {
            written(dice, &mut layer, kind);
            put(&mut layer, "captionStyle", json!(dice.pick(&["plain", "karaoke", "word", "pop"])));
            put(&mut layer, "activeColor", json!(dice.color()));
            put(
                &mut layer,
                "cues",
                json!([{ "from": 0, "to": 7, "text": "one two" }, { "from": 7, "to": 12, "text": "three" }]),
            );
        }
        _ => {
            put(&mut layer, "src", json!(if kind == "image" { "media/card.png" } else { "media/loop.mp4" }));
            put(&mut layer, "fit", json!(dice.pick(&["fill", "cover", "contain", "none", "scale-down"])));
            boxed(dice, &mut layer, false, true);
            if dice.chance(0.4) {
                put(
                    &mut layer,
                    "framing",
                    json!({ "x": dice.real(0.0, 1.0), "y": dice.real(0.0, 1.0), "zoom": dice.real(0.8, 2.5) }),
                );
            }
            if dice.chance(0.2) {
                keyed(&mut layer, "keyframes", "framingZoom", dice.track(0.8, 2.5));
                keyed(&mut layer, "keyframes", "framingX", dice.track(0.0, 1.0));
            }
            if kind == "video" {
                put(&mut layer, "trim", json!(dice.real(0.0, 1.0)));
                put(&mut layer, "rate", json!(dice.real(0.5, 2.0)));
                put(&mut layer, "reverse", json!(dice.chance(0.3)));
                put(&mut layer, "loop", json!(dice.chance(0.3)));
                put(&mut layer, "muted", json!(true));
            }
        }
    }
    dress(dice, &mut layer, false, rounds);
    Value::Object(layer)
}

fn scene(dice: &mut Dice, index: u32) -> Vec<Value> {
    let from = index * SPAN;
    let mut layers = vec![subject(dice, &format!("s{index}-a"))];
    if dice.chance(0.5) {
        layers.push(subject(dice, &format!("s{index}-b")));
    }
    if !dice.chance(0.5) {
        for layer in &mut layers {
            layer["from"] = json!(from);
        }
        return layers;
    }
    let id = format!("s{index}-group");
    for layer in &mut layers {
        layer["parent"] = json!(id);
    }
    let base = json!({ "id": id, "kind": "group", "name": id, "from": from, "duration": SPAN, "x": 20, "y": 10, "width": 260, "height": 150 });
    let Value::Object(mut group) = base else { unreachable!("an object") };
    dress(dice, &mut group, true, false);
    let isolates =
        ["opacity", "blend", "mask", "filters", "blur", "shadows"].iter().any(|key| group.contains_key(*key));
    if !isolates {
        // why: nsh-core 0.11.0 has no CSS isolation: "isolate", so a plain group cannot isolate a blended child in exported TSX.
        for layer in &mut layers {
            if let Some(object) = layer.as_object_mut() {
                object.remove("blend");
            }
        }
    }
    layers.push(Value::Object(group));
    layers
}

fn have_ffmpeg() -> bool {
    let available =
        Command::new(nsh_media::ffmpeg_binary()).arg("-version").output().is_ok_and(|output| output.status.success());
    if !available {
        eprintln!("skipping: ffmpeg is not available");
    }
    available
}

fn write_media(dir: &Path) {
    let media = dir.join("media");
    std::fs::create_dir_all(&media).expect("the media directory");
    for (source, name) in [("testsrc=size=160x90:rate=30:duration=2", "loop.mp4"), ("testsrc2=size=64x48", "card.png")]
    {
        let mut command = Command::new(nsh_media::ffmpeg_binary());
        command.args(["-v", "error", "-y", "-f", "lavfi", "-i", source]);
        if name.ends_with(".png") {
            command.args(["-frames:v", "1"]);
        } else {
            command.args(["-pix_fmt", "yuv420p"]);
        }
        assert!(command.arg(media.join(name)).status().expect("ffmpeg runs").success(), "{name}");
    }
}

fn entry(dir: &Path, name: &str, frames: u32, overlay: bool) -> PathBuf {
    let (import, tag) =
        if overlay { ("import { StudioOverlay } from \"./studio-overlay\";", "<StudioOverlay />") } else { ("", "") };
    let (width, height) = SIZE;
    let path = dir.join(name);
    std::fs::write(
        &path,
        format!(
            r##"import {{ mount, View }} from "nsh";
import {{ AbsoluteFill, Composition }} from "supermotion";
{import}

function Scene() {{
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#182540" }}}}>
      <View style={{{{ position: "absolute", left: 60, top: 0, width: 90, height: 180, backgroundColor: "#c05a3c" }}}} />
      {tag}
    </AbsoluteFill>
  );
}}

mount(() => <Composition id="parity" width={{{width}}} height={{{height}}} fps={{30}} durationInFrames={{{frames}}} component={{Scene}} />);
"##
        ),
    )
    .expect("writes the entry");
    path
}

fn decode_png(path: &Path) -> Vec<u8> {
    let bytes = std::fs::read(path).expect("the PNG");
    let mut reader = png::Decoder::new(std::io::Cursor::new(&bytes)).read_info().expect("a PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut pixels).expect("the pixels");
    pixels.truncate(info.buffer_size());
    pixels
}

fn pictures(entry: &Path, studio: Option<EditDocument>, frames: u32) -> impl Fn(u32) -> Vec<u8> + use<> {
    let output = entry.with_extension("frames");
    let mut job = FramesJob::new(entry, &output);
    job.frames = Some(FrameRange::new(0, frames - 1).expect("a range").into());
    job.renderer = Renderer::Cpu;
    job.studio = studio.map(|document| ("parity".to_owned(), document));
    render_frames(&job, |_| {}).expect("renders the frames");
    move |frame| decode_png(&output.join(format!("frame-{frame:05}.png")))
}

fn differing(dir: &Path, scenes: &[Vec<Value>], limits: &Limits) -> Vec<Option<String>> {
    let layers: Vec<&Value> = scenes.iter().flatten().collect();
    let document = EditDocument::from_value(&json!({ "layers": layers }), 30.0).expect("the document");
    let frames = scenes.len() as u32 * SPAN;
    let engine = SkiaTextEngine::with_fonts(Arc::new(FontRegistry::new(false)));
    std::fs::write(dir.join("studio-overlay.tsx"), to_tsx(&document, SIZE.0, SIZE.1, &engine)).expect("the module");
    let tsx = pictures(&entry(dir, "video.tsx", frames, true), None, frames);
    let studio = pictures(&entry(dir, "plain.tsx", frames, false), Some(document), frames);
    (0..scenes.len() as u32)
        .map(|index| {
            LOOKS.iter().find_map(|look| {
                let frame = index * SPAN + look;
                parity_failure(&format!("frame {frame}"), limits, SIZE, &studio(frame), &tsx(frame))
            })
        })
        .collect()
}

fn regression_scenes() -> Vec<(&'static str, Vec<Value>)> {
    vec![
        (
            "video framing keyframes",
            vec![json!({
                "id": "v1", "kind": "video", "name": "Clip", "from": 0, "duration": SPAN,
                "x": 30, "y": 20, "width": 160, "height": 90,
                "src": "media/loop.mp4", "fit": "cover", "muted": true,
                "framing": { "x": 0.5, "y": 0.5, "zoom": 1.0 },
                "keyframes": {
                    "framingZoom": [{ "frame": 0, "value": 1.0, "easing": "linear" }, { "frame": 10, "value": 2.2, "easing": "linear" }],
                    "framingX": [{ "frame": 0, "value": 0.1, "easing": "linear" }, { "frame": 10, "value": 0.9, "easing": "linear" }]
                }
            })],
        ),
        (
            "badge border and padding",
            vec![json!({
                "id": "b1", "kind": "badge", "name": "BorderBadge", "from": SPAN, "duration": SPAN,
                "x": 40, "y": 40, "text": "New badge", "fontFamily": "Inter", "fontSize": 22,
                "color": "#ffffff", "fill": "#2244aa", "stroke": "#ffcc00", "strokeWidth": 6,
                "padding": 10, "radius": 12
            })],
        ),
        (
            "badge wipe with outset shadows at p=1",
            vec![json!({
                "id": "b2", "kind": "badge", "name": "WipeBadge", "from": SPAN * 2, "duration": SPAN,
                "x": 50, "y": 50, "text": "Wipe", "fontFamily": "Inter", "fontSize": 20,
                "color": "#111111", "fill": "#ffffff", "padding": 10, "radius": 8,
                "shadows": [{ "color": "#000000cc", "x": 6, "y": 6, "blur": 6, "inset": false }],
                "transitionIn": { "kind": "wipe", "duration": 3, "easing": "linear" }
            })],
        ),
        (
            "rect circleIris with outset shadows at p=1",
            vec![json!({
                "id": "r1", "kind": "shape", "shape": "rect", "name": "IrisRect", "from": SPAN * 3, "duration": SPAN,
                "x": 60, "y": 40, "width": 120, "height": 70, "fill": "#44cc88", "radius": 10,
                "shadows": [{ "color": "#000000cc", "x": -6, "y": 8, "blur": 8, "inset": false }],
                "transitionIn": { "kind": "circleIris", "duration": 3, "easing": "linear" }
            })],
        ),
        (
            "motion text fade center multiline space grotesk letterSpacing outline",
            vec![json!({
                "id": "t1", "kind": "text", "name": "FadeText", "from": SPAN * 4, "duration": SPAN,
                "x": 30, "y": 20, "width": 180, "height": 110, "text": "Two lines\nof words",
                "fontFamily": "Space Grotesk", "fontSize": 24, "align": "center",
                "letterSpacing": 4, "lineHeight": 1.35, "color": "#ffffff",
                "textStroke": "#112233", "textStrokeWidth": 2,
                "textAnimation": { "in": { "kind": "fade", "unit": "word", "duration": 4, "stagger": 1, "easing": "easeOut" } }
            })],
        ),
        (
            "motion text rise right character letterSpacing",
            vec![json!({
                "id": "t2", "kind": "text", "name": "RiseText", "from": SPAN * 5, "duration": SPAN,
                "x": 40, "y": 30, "width": 180, "height": 90, "text": "AVA fi office",
                "fontFamily": "Inter", "fontSize": 22, "align": "right",
                "letterSpacing": 3, "lineHeight": 1.2, "color": "#ffee88",
                "textAnimation": { "in": { "kind": "rise", "unit": "character", "duration": 3, "stagger": 1, "easing": "linear" } }
            })],
        ),
        (
            "caption pop with letterSpacing lineHeight and outline",
            vec![json!({
                "id": "c1", "kind": "caption", "name": "PopCap", "from": SPAN * 6, "duration": SPAN,
                "x": 30, "y": 30, "width": 200, "height": 90, "fontFamily": "Space Grotesk",
                "fontSize": 24, "align": "center", "letterSpacing": 4, "lineHeight": 1.05,
                "color": "#ffffff", "activeColor": "#ffaa22", "captionStyle": "pop",
                "textStroke": "#000000", "textStrokeWidth": 2,
                "cues": [{ "from": 0, "to": 7, "text": "one two" }, { "from": 7, "to": 12, "text": "three" }]
            })],
        ),
        (
            "rotated masked badge with keyframed letterSpacing",
            vec![json!({
                "id": "b3", "kind": "badge", "name": "MaskedBadge", "from": SPAN * 7, "duration": SPAN,
                "x": 90, "y": 40, "width": 150, "height": 60, "text": "New badge", "padding": 12,
                "fontSize": 20, "fontFamily": "Oswald", "color": "#ffffff", "fill": "#2ad7ee",
                "keyframes": {
                    "letterSpacing": [{ "frame": 0, "value": 1.5, "easing": "linear" }, { "frame": 9, "value": 4.0, "easing": "linear" }],
                    "rotation": [{ "frame": 0, "value": -22.0, "easing": "linear" }, { "frame": 9, "value": 22.0, "easing": "linear" }]
                },
                "mask": { "shape": "ellipse", "x": 0.25, "y": 0.25, "width": 0.5, "height": 0.5, "radius": 0, "feather": 2.0, "invert": false }
            })],
        ),
    ]
}

#[test]
fn random_format_2_layers_paint_the_same_from_the_sidecar_and_from_the_copied_tsx() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::Builder::new().prefix("supermotion-parity-").tempdir().expect("a temp dir");
    write_media(dir.path());
    let seed = std::env::var("PARITY_SEED").ok().and_then(|seed| seed.parse().ok()).unwrap_or(1);
    let mut dice = Dice(seed);
    let scenes: Vec<Vec<Value>> = (0..60).map(|index| scene(&mut dice, index)).collect();
    let failures: Vec<String> = differing(dir.path(), &scenes, &LIMITS)
        .into_iter()
        .zip(&scenes)
        .filter_map(|(failure, scene)| failure.map(|failure| format!("{failure}\n{}", json!(scene))))
        .collect();
    assert!(failures.is_empty(), "{} of {} scenes differ\n{}", failures.len(), scenes.len(), failures.join("\n\n"));
}

#[test]
fn regression_cases_paint_the_same() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::Builder::new().prefix("supermotion-parity-reg-").tempdir().expect("a temp dir");
    write_media(dir.path());
    let named = regression_scenes();
    let scenes: Vec<Vec<Value>> = named.iter().map(|(_, layers)| layers.clone()).collect();
    let failures: Vec<String> = differing(dir.path(), &scenes, &TIGHT_LIMITS)
        .into_iter()
        .zip(&named)
        .filter_map(|(failure, (name, _))| failure.map(|failure| format!("{name}: {failure}")))
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn exact_host_frame_matches_render_and_exported_tsx() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::Builder::new().prefix("supermotion-parity-host-").tempdir().expect("a temp dir");
    write_media(dir.path());
    let layers = json!([
        {
            "id": "v1", "kind": "video", "name": "Clip", "parent": "g1", "from": 0, "duration": SPAN,
            "x": 10, "y": 10, "width": 120, "height": 70, "src": "media/loop.mp4", "fit": "cover", "muted": true,
            "framing": { "x": 0.5, "y": 0.5, "zoom": 1.0 },
            "keyframes": { "framingZoom": [{ "frame": 0, "value": 1.0 }, { "frame": 10, "value": 2.0 }] }
        },
        {
            "id": "b1", "kind": "badge", "name": "Badge", "parent": "g1", "from": 0, "duration": SPAN,
            "x": 140, "y": 15, "text": "LIVE", "fontFamily": "Inter", "fontSize": 18,
            "color": "#ffffff", "fill": "#cc3344", "stroke": "#ffffff", "strokeWidth": 3, "padding": 8, "radius": 8,
            "shadows": [{ "color": "#000000aa", "x": 4, "y": 4, "blur": 6 }],
            "transitionIn": { "kind": "wipe", "duration": 3, "easing": "linear" }
        },
        {
            "id": "g1", "kind": "group", "name": "Group", "from": 0, "duration": SPAN,
            "x": 10, "y": 10, "width": 280, "height": 150, "opacity": 0.9
        },
        {
            "id": "t1", "kind": "text", "name": "Title", "from": 0, "duration": SPAN,
            "x": 20, "y": 95, "width": 240, "height": 60, "text": "Parity check",
            "fontFamily": "Space Grotesk", "fontSize": 22, "align": "center", "letterSpacing": 3,
            "color": "#ffffff", "textStroke": "#000000", "textStrokeWidth": 2,
            "textAnimation": { "in": { "kind": "fade", "unit": "word", "duration": 4, "stagger": 1 } }
        }
    ]);
    let document_json = json!({ "layers": layers });
    let document = EditDocument::from_value(&document_json, 30.0).expect("the document");
    let engine = SkiaTextEngine::with_fonts(Arc::new(FontRegistry::new(false)));
    std::fs::write(dir.path().join("studio-overlay.tsx"), to_tsx(&document, SIZE.0, SIZE.1, &engine))
        .expect("the module");
    let tsx_entry = entry(dir.path(), "video.tsx", SPAN, true);
    let plain_entry = entry(dir.path(), "plain.tsx", SPAN, false);
    let tsx = pictures(&tsx_entry, None, SPAN);
    let studio = pictures(&plain_entry, Some(document), SPAN);

    let mut child = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .arg("studio-host")
        .arg("--entry")
        .arg(&plain_entry)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("the host starts");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
    let mut read_answer = |want_id: u64| -> Value {
        let mut line = String::new();
        loop {
            line.clear();
            let n = stdout.read_line(&mut line).expect("reads host stdout");
            assert!(n > 0, "host closed before answering {want_id}");
            let value: Value = serde_json::from_str(&line).expect("valid host json");
            if value.get("id").and_then(Value::as_u64) == Some(want_id) {
                return value;
            }
        }
    };
    let hello = json!({ "id": 1, "method": "hello", "params": {} });
    writeln!(stdin, "{hello}").expect("writes hello");
    let greeted = read_answer(1);
    assert!(greeted.get("error").is_none(), "hello failed: {greeted}");

    for (index, &frame) in LOOKS.iter().enumerate() {
        let id = (index + 2) as u64;
        let request = json!({
            "id": id,
            "method": "frame",
            "params": {
                "composition": "parity",
                "frame": frame,
                "scale": 1.0,
                "format": "png",
                "document": document_json
            }
        });
        writeln!(stdin, "{request}").expect("writes frame request");
        let answer = read_answer(id);
        assert!(answer.get("error").is_none(), "frame {frame} failed: {answer}");
        let image = answer["result"]["image"].as_str().expect("frame image");
        let host_pixels = decode_png(&dir.path().join(image));
        let studio_pixels = studio(frame);
        let tsx_pixels = tsx(frame);
        assert_eq!(host_pixels, studio_pixels, "frame {frame}: studio-host differs from render --studio");
        if let Some(failure) = parity_failure(&format!("frame {frame}"), &TIGHT_LIMITS, SIZE, &host_pixels, &tsx_pixels)
        {
            panic!("studio-host vs exported TSX: {failure}");
        }
    }

    drop(stdin);
    let _ = child.wait();
}
