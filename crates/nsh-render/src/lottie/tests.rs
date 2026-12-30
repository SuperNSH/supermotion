use serde_json::json;

use super::*;

const SIZE: usize = 16;

fn expect_error<T>(result: Result<T, String>) -> String {
    result.err().expect("an error")
}

fn parse(root: &Value) -> Result<Arc<LottieAnimation>, String> {
    parse_animation(root.to_string().as_bytes(), &LottieSource::default())
}

fn animation(layers: Value, more: Value) -> Value {
    let mut root =
        json!({"v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": SIZE, "h": SIZE, "assets": [], "layers": layers});
    root.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    root
}

fn still(root: &Value, frame: f64) -> Result<Vec<u8>, String> {
    let options = LottieOptions::default();
    LottieScene {
        animation: parse(root)?,
        frame,
        fps: 30.0,
        options,
        pixel_size: (SIZE as u32, SIZE as u32),
        font_version: 0,
    }
    .render_rgba()
}

fn pixel(rgba: &[u8], x: usize, y: usize) -> [u8; 4] {
    std::array::from_fn(|channel| rgba[(y * SIZE + x) * 4 + channel])
}

fn draw(layers: Value) -> Vec<u8> {
    still(&animation(layers, json!({})), 0.0).unwrap()
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> Value {
    json!({"ty": "rc", "p": {"k": [x + width / 2.0, y + height / 2.0]}, "s": {"k": [width, height]}, "r": {"k": 0}})
}

fn fill(rgb: [f64; 3]) -> Value {
    json!({"ty": "fl", "c": {"k": rgb}, "o": {"k": 100}, "r": 1})
}

fn shapes(items: Value) -> Value {
    json!({"ty": 4, "nm": "Shapes", "shapes": items})
}

fn solid(color: &str, more: Value) -> Value {
    let mut layer = json!({"ty": 1, "nm": "Solid", "sc": color, "sw": SIZE, "sh": SIZE});
    layer.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    layer
}

fn square(x: f64, y: f64, size: f64) -> Value {
    json!({"c": true, "v": [[x, y], [x + size, y], [x + size, y + size], [x, y + size]],
           "i": [[0, 0], [0, 0], [0, 0], [0, 0]], "o": [[0, 0], [0, 0], [0, 0], [0, 0]]})
}

fn mask(mode: &str, path: Value, more: Value) -> Value {
    let mut mask = json!({"mode": mode, "pt": {"k": path}, "o": {"k": 100}});
    mask.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    mask
}

fn near(actual: [u8; 4], expected: [u8; 4], tolerance: u8) {
    let close = actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= tolerance);
    assert!(close, "{actual:?} is not {expected:?}");
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

#[test]
fn json_that_cannot_be_read_and_oversized_files_are_refused() {
    let source = LottieSource::default();
    assert!(expect_error(parse_animation(b"{ nope", &source)).contains("JSON"));
    assert!(expect_error(inspect(&vec![b' '; MAX_SOURCE_BYTES + 1], None)).contains("limit"));
}

#[test]
fn inspect_reads_metadata_and_markers() {
    let root = animation(
        json!([]),
        json!({
            "ip": 10, "op": 130, "w": 640.123456789, "h": 360, "markers": [{"cm": "start", "tm": 20, "dr": 5}]
        }),
    );
    let info = inspect(root.to_string().as_bytes(), None).unwrap();
    assert_eq!((info.width, info.height, info.fps), (640.123456789, 360.0, 30.0));
    assert_eq!((info.frames, info.duration), (120.0, 4.0));
    assert_eq!(info.markers, [LottieMarker { name: "start".to_owned(), frame: 10.0, duration_in_frames: 5.0 }]);
}

#[test]
fn gradient_stop_counts_are_bounded() {
    for count in [1.0e9, 1000.0] {
        let gradient = json!({"ty": "gf", "o": {"k": 100}, "s": {"k": [0, 0]}, "e": {"k": [16, 0]}, "t": 1,
            "g": {"p": count, "k": {"k": [0, 1, 0, 0, 1, 0, 0, 1]}}});
        let error = expect_error(parse(&animation(json!([shapes(json!([gradient]))]), json!({}))));
        assert!(error.contains("gradient") && error.contains("stops"), "{error}");
    }
}

#[test]
fn nested_repeaters_stay_within_the_render_budget() {
    let repeat = json!({"ty": "rp", "m": 1, "c": {"k": 100}, "o": {"k": 0}, "tr": {"p": {"k": [1, 0]}}});
    let items = json!([rect(0.0, 0.0, 1.0, 1.0), fill([1.0; 3]), repeat, repeat, repeat]);
    let error = expect_error(still(&animation(json!([shapes(items)]), json!({})), 0.0));
    assert!(error.contains("budget"), "{error}");
}

#[test]
fn cache_keys_hold_the_exact_time() {
    let animation = parse(&animation(json!([]), json!({"fr": 1, "op": 1000}))).unwrap();
    let key = |frame: f64| {
        let options = LottieOptions::default();
        LottieScene { animation: animation.clone(), frame, fps: 1.0, options, pixel_size: (16, 16), font_version: 0 }
            .cache_key()
            .unwrap()
    };
    assert_ne!(key(100.0), key(100.000001));
    assert_eq!(key(100.0), key(100.0));
}

#[test]
fn loops_can_be_counted_and_never_leave_the_animation() {
    let at =
        |elapsed: f64, looped: LottieLoop, direction: LottieDirection| position_of(elapsed, 10.0, looped, direction);
    use LottieDirection::{Alternate, Forward, Reverse};
    assert_eq!(at(25.0, LottieLoop::Once, Forward), 9.0);
    assert_eq!(at(15.0, LottieLoop::Times(2), Forward), 5.0);
    assert_eq!(at(25.0, LottieLoop::Times(2), Forward), 9.0);
    assert_eq!(at(12.0, LottieLoop::Times(2), Alternate), 7.0);
    assert_eq!(at(99.0, LottieLoop::Times(2), Alternate), 0.0);
    assert_eq!(at(19.6, LottieLoop::Forever, Alternate), 0.0);
    assert_eq!(at(3.0, LottieLoop::Forever, Reverse), 6.0);
}

#[test]
fn a_marker_chooses_its_own_range() {
    let markers = json!([{"cm": "in", "tm": 0, "dr": 0}, {"cm": "hold", "tm": 10, "dr": 5}]);
    let animation = parse(&animation(json!([]), json!({ "markers": markers }))).unwrap();
    let at = |marker: &str, frame: f64| {
        let options = LottieOptions { marker: Some(marker.to_owned()), ..Default::default() };
        LottieScene { animation: animation.clone(), frame, fps: 30.0, options, pixel_size: (16, 16), font_version: 0 }
            .root_time()
    };
    assert_eq!((at("in", 20.0), at("hold", 2.0), at("hold", 20.0)), (Ok(9.0), Ok(12.0), Ok(14.0)));
    let error = at("out", 0.0).unwrap_err();
    assert!(error.contains("\"out\"") && error.contains("in, hold"), "{error}");
}

#[test]
fn a_stretched_layer_keeps_its_own_keyframes_in_composition_time() {
    let moving = json!({"o": {"a": 1, "k": [{"t": 0, "s": [0], "h": 1}, {"t": 10, "s": [100], "h": 1}]}});
    let root =
        animation(json!([solid("#ff0000", json!({"ks": moving, "sr": 2, "st": 5, "ip": 0, "op": 30}))]), json!({}));
    assert_eq!(pixel(&still(&root, 9.0).unwrap(), 8, 8), CLEAR);
    assert_eq!(pixel(&still(&root, 10.0).unwrap(), 8, 8), RED);
}

#[test]
fn a_precomposition_plays_in_its_own_stretched_time() {
    let inner = json!([solid("#ff0000", json!({"ip": 4, "op": 30}))]);
    let more = json!({"assets": [{"id": "inner", "layers": inner}]});
    let root = animation(json!([{"ty": 0, "nm": "Inner", "refId": "inner", "w": 16, "h": 16, "st": 2, "sr": 2}]), more);
    assert_eq!(pixel(&still(&root, 9.0).unwrap(), 8, 8), CLEAR);
    assert_eq!(pixel(&still(&root, 10.0).unwrap(), 8, 8), RED);
}

#[test]
fn overlapping_shapes_fade_as_one_layer() {
    let items =
        json!([rect(0.0, 0.0, 10.0, 16.0), fill([1.0, 0.0, 0.0]), rect(6.0, 0.0, 10.0, 16.0), fill([0.0, 0.0, 1.0])]);
    let mut layer = shapes(items);
    layer["ks"] = json!({"o": {"k": 50}});
    let rgba = draw(json!([layer]));
    near(pixel(&rgba, 8, 8), [128, 0, 0, 128], 1);
    near(pixel(&rgba, 14, 8), [0, 0, 128, 128], 1);
}

#[test]
fn a_faint_mask_hides_everything_outside_it() {
    let masked = json!({"masksProperties": [mask("a", square(0.0, 0.0, 8.0), json!({"o": {"k": 50}}))]});
    let rgba = draw(json!([solid("#ff0000", masked)]));
    near(pixel(&rgba, 4, 4), [128, 0, 0, 128], 1);
    assert_eq!(pixel(&rgba, 12, 12), CLEAR);
}

#[test]
fn every_mask_mode_combines_with_the_one_before() {
    let shown = |mode: &str| {
        let masks = json!([
            mask("a", square(0.0, 0.0, 10.0), json!({"o": {"k": 60}})),
            mask(mode, square(6.0, 6.0, 10.0), json!({}))
        ]);
        let rgba = draw(json!([solid("#ff0000", json!({ "masksProperties": masks }))]));
        [pixel(&rgba, 2, 2)[3], pixel(&rgba, 8, 8)[3], pixel(&rgba, 14, 14)[3]]
    };
    assert_eq!(shown("a"), [153, 255, 255]);
    assert_eq!(shown("s"), [153, 0, 0]);
    assert_eq!(shown("i"), [0, 153, 0]);
    assert_eq!(shown("l"), [153, 255, 255]);
    assert_eq!(shown("d"), [0, 153, 0]);
    assert_eq!(shown("f"), [153, 102, 255]);
    assert_eq!(shown("n"), [153, 153, 0]);
}

#[test]
fn a_mask_can_grow_shrink_invert_and_soften() {
    let shown = |more: Value| {
        let masks = json!([mask("a", square(4.0, 4.0, 8.0), more)]);
        let rgba = draw(json!([solid("#ff0000", json!({ "masksProperties": masks }))]));
        [pixel(&rgba, 2, 8)[3], pixel(&rgba, 5, 8)[3], pixel(&rgba, 8, 8)[3]]
    };
    assert_eq!(shown(json!({})), [0, 255, 255]);
    assert_eq!(shown(json!({"x": {"k": 3}})), [255, 255, 255]);
    assert_eq!(shown(json!({"x": {"k": -2}})), [0, 0, 255]);
    assert_eq!(shown(json!({"inv": true})), [255, 0, 0]);
    let soft = shown(json!({"f": {"k": [6, 6]}}));
    assert!(soft[0] > 0 && soft[0] < soft[1] && soft[1] < 255, "{soft:?}");
}

#[test]
fn mattes_cut_by_alpha_or_brightness_and_their_opposites() {
    let half = shapes(json!([rect(0.0, 0.0, 8.0, 16.0), fill([1.0; 3]), rect(8.0, 0.0, 4.0, 16.0), fill([0.0; 3])]));
    let shown = |kind: u8| {
        let mut source = half.clone();
        source["td"] = json!(1);
        let rgba = draw(json!([source, solid("#ff0000", json!({ "tt": kind }))]));
        [pixel(&rgba, 4, 8)[3], pixel(&rgba, 10, 8)[3], pixel(&rgba, 14, 8)[3]]
    };
    assert_eq!(shown(1), [255, 255, 0]);
    assert_eq!(shown(2), [0, 0, 255]);
    assert_eq!(shown(3), [255, 0, 0]);
    assert_eq!(shown(4), [0, 255, 255]);
}

#[test]
fn a_half_transparent_white_matte_lets_half_through() {
    let source = solid("#ffffff", json!({"td": 1, "ks": {"o": {"k": 50}}}));
    near(pixel(&draw(json!([source, solid("#ff0000", json!({"tt": 3}))])), 8, 8), [128, 0, 0, 128], 1);
}

#[test]
fn a_matte_can_come_from_a_named_layer_and_loops_are_refused() {
    let mut source = shapes(json!([rect(0.0, 0.0, 8.0, 16.0), fill([1.0; 3])]));
    source["ind"] = json!(7);
    let rgba = draw(json!([solid("#ff0000", json!({"tt": 1, "tp": 7, "ind": 1})), source]));
    assert_eq!((pixel(&rgba, 4, 8), pixel(&rgba, 12, 8)), (RED, CLEAR));
    let loops = json!([solid("#ff0000", json!({"tt": 1, "tp": 1, "ind": 1}))]);
    let root = animation(json!([solid("#0000ff", json!({"tt": 1, "tp": 1, "ind": 2})), loops[0]]), json!({}));
    assert!(expect_error(still(&root, 0.0)).contains("form a loop"));
}

#[test]
fn blend_modes_reach_the_layers_below() {
    let shown =
        |mode: u8| pixel(&draw(json!([solid("#804020", json!({ "bm": mode })), solid("#c08040", json!({}))])), 8, 8);
    near(shown(1), [96, 32, 8, 255], 1);
    near(shown(2), [224, 160, 88, 255], 1);
    near(shown(10), [64, 64, 32, 255], 1);
    near(shown(16), [255, 192, 96, 255], 1);
    near(shown(17), [255, 0, 0, 255], 1);
}

#[test]
fn a_camera_and_depth_change_size_and_order() {
    let card = |color: &str, z: f64| {
        solid(
            color,
            json!({
                "ddd": 1, "sw": 8, "sh": 8, "ks": {"p": {"k": [8, 8, z]}, "a": {"k": [4, 4, 0]}}
            }),
        )
    };
    let camera = json!({"ty": 13, "nm": "Camera", "ddd": 1, "pe": {"k": 100}, "ks": {"p": {"k": [8, 8, -100]}, "a": {"k": [8, 8, 0]}}});
    let rgba = draw(json!([camera, card("#ff0000", 100.0), card("#0000ff", 0.0)]));
    assert_eq!(pixel(&rgba, 8, 8), BLUE, "the nearer layer is on top though it is listed below");
    let rgba = draw(json!([camera, card("#ff0000", 100.0)]));
    assert_eq!((pixel(&rgba, 8, 8), pixel(&rgba, 5, 8)), (RED, CLEAR), "twice the distance is half the size");
}

#[test]
fn a_turned_card_shows_perspective() {
    let turned = solid(
        "#ff0000",
        json!({
            "ddd": 1, "ks": {"p": {"k": [8, 8, 0]}, "a": {"k": [8, 8, 0]}, "ry": {"k": 60}}
        }),
    );
    let rgba = draw(json!([turned]));
    let height = |x: usize| (0..SIZE).filter(|y| pixel(&rgba, x, *y)[3] > 127).count();
    assert_ne!(height(5), height(10));
    assert_eq!(pixel(&rgba, 1, 8), CLEAR);
}

#[test]
fn colour_effects_change_the_layer() {
    let shown = |effect: Value| pixel(&draw(json!([solid("#ffffff", json!({ "ef": [effect] }))])), 8, 8);
    let values = |list: Value| -> Value {
        list.as_array().unwrap().iter().map(|value| json!({"ty": 0, "v": {"k": value}})).collect()
    };
    let filled = json!({"ty": 21, "nm": "Fill", "ef": values(json!([0, 0, [1, 0, 0, 1], 0, 0, 0, 1]))});
    assert_eq!(shown(filled), RED);
    let tint = json!({"ty": 20, "nm": "Tint", "ef": values(json!([[0, 0, 0, 1], [0, 0, 1, 1], 100]))});
    assert_eq!(shown(tint), BLUE);
    let tritone =
        json!({"ty": 23, "nm": "Tritone", "ef": values(json!([[1, 0, 0, 1], [0, 1, 0, 1], [0, 0, 1, 1], 0]))});
    assert_eq!(shown(tritone), RED);
}

#[test]
fn a_shadow_falls_where_after_effects_puts_it() {
    let values: Value = json!([[1, 0, 0, 1], 255, 90, 6, 0, 0])
        .as_array()
        .unwrap()
        .iter()
        .map(|value| json!({"ty": 0, "v": {"k": value}}))
        .collect();
    let mut layer = shapes(json!([rect(2.0, 6.0, 4.0, 4.0), fill([0.0, 0.0, 1.0])]));
    layer["ef"] = json!([{"ty": 25, "nm": "Shadow", "ef": values}]);
    let rgba = draw(json!([layer]));
    assert_eq!((pixel(&rgba, 4, 8), pixel(&rgba, 10, 8), pixel(&rgba, 4, 13)), (BLUE, RED, CLEAR));
}

#[test]
fn a_blur_softens_an_edge() {
    let values: Value =
        json!([10, 1, 0]).as_array().unwrap().iter().map(|value| json!({"ty": 0, "v": {"k": value}})).collect();
    let mut layer = shapes(json!([rect(0.0, 0.0, 8.0, 16.0), fill([1.0, 0.0, 0.0])]));
    layer["ef"] = json!([{"ty": 29, "nm": "Blur", "ef": values}]);
    let rgba = draw(json!([layer]));
    let edge = [pixel(&rgba, 6, 8)[3], pixel(&rgba, 9, 8)[3]];
    assert!(edge[0] < 255 && edge[0] > edge[1] && edge[1] > 0, "{edge:?}");
}

#[test]
fn an_effect_or_style_that_cannot_be_drawn_is_named() {
    let effect = json!([solid("#ffffff", json!({"ef": [{"ty": 33, "nm": "Twirl"}]}))]);
    let error = expect_error(parse(&animation(effect, json!({}))));
    assert!(error.contains("\"Solid\"") && error.contains("Twirl"), "{error}");
    let style = json!([solid("#ffffff", json!({"sy": [{"ty": 5, "nm": "Bevel", "bs": 4}]}))]);
    let error = expect_error(parse(&animation(style, json!({}))));
    assert!(error.contains("\"Solid\"") && error.contains("Bevel"), "{error}");
}

#[test]
fn layer_styles_draw_below_and_above_the_layer() {
    let styled = |style: Value| {
        let mut layer = shapes(json!([rect(4.0, 4.0, 8.0, 8.0), fill([0.0, 0.0, 1.0])]));
        layer["sy"] = json!([style]);
        draw(json!([layer]))
    };
    let color = json!({"k": [1, 0, 0, 1]});
    let shadow = styled(
        json!({"ty": 1, "nm": "Shadow", "c": color, "o": {"k": 100}, "a": {"k": 180}, "d": {"k": 3}, "s": {"k": 0}}),
    );
    assert_eq!((pixel(&shadow, 8, 8), pixel(&shadow, 13, 8), pixel(&shadow, 2, 8)), (BLUE, RED, CLEAR));
    let overlay = styled(json!({"ty": 7, "nm": "Overlay", "c": color, "so": {"k": 100}, "o": {"k": 100}}));
    assert_eq!((pixel(&overlay, 8, 8), pixel(&overlay, 2, 8)), (RED, CLEAR));
    let outline = styled(json!({"ty": 0, "nm": "Stroke", "c": color, "s": {"k": 2}}));
    assert_eq!((pixel(&outline, 8, 8), pixel(&outline, 3, 8)[0] > 250), (BLUE, true));
    let edge = [pixel(&outline, 2, 8)[3], pixel(&outline, 1, 8)[3], pixel(&outline, 0, 8)[3]];
    assert!(edge[0] > 180 && edge[1] < 80 && edge[2] < 5, "the outline is two units wide with a soft edge: {edge:?}");
}

#[test]
fn an_expression_moves_a_layer_on_every_thread_alike() {
    let ks = json!({"p": {"k": [0, 0], "x": "[time * 30, 0]"}});
    let root = animation(json!([solid("#ff0000", json!({ "ks": ks }))]), json!({}));
    let here = still(&root, 8.0).unwrap();
    assert_eq!((pixel(&here, 7, 8), pixel(&here, 8, 8)), (CLEAR, RED));
    let there = std::thread::spawn(move || still(&root, 8.0).unwrap()).join().unwrap();
    assert_eq!(here, there);
}

#[test]
fn an_archive_draws_its_animation_with_its_image_and_theme() {
    let mut png = Vec::new();
    let mut surface = raster_n32_premul((1, 1)).unwrap();
    surface.canvas().clear(Color::RED);
    png.extend_from_slice(&surface.image_snapshot().encode(None, skia_safe::EncodedImageFormat::PNG, None).unwrap());
    let inner = animation(
        json!([
            {"ty": 4, "nm": "Box", "shapes": [rect(8.0, 0.0, 8.0, 16.0), {"ty": "fl", "c": {"sid": "ink", "k": [0, 0, 0]}, "o": {"k": 100}}]},
            {"ty": 2, "nm": "Photo", "refId": "photo"}
        ]),
        json!({"assets": [{"id": "photo", "w": 8, "h": 16, "u": "", "p": "red.png"}]}),
    );
    let theme = json!({"rules": [{"id": "ink", "type": "Color", "value": [0, 0, 1]}]});
    let manifest =
        json!({"version": "2", "animations": [{"id": "main", "initialTheme": "blue"}], "themes": [{"id": "blue"}]});
    let (manifest, inner, theme) = (manifest.to_string(), inner.to_string(), theme.to_string());
    let bytes = archive::tests::zip(&[
        ("manifest.json", manifest.as_bytes()),
        ("a/main.json", inner.as_bytes()),
        ("t/blue.json", theme.as_bytes()),
        ("i/red.png", &png),
    ]);
    let info = inspect(&bytes, None).unwrap();
    assert_eq!((info.animations, info.themes), (vec!["main".to_owned()], vec!["blue".to_owned()]));
    let shown = |theme: LottieTheme| {
        let source = LottieSource { overrides: LottieOverrides { theme, ..Default::default() }, ..Default::default() };
        let animation = parse_animation(&bytes, &source).unwrap();
        let options = LottieOptions::default();
        LottieScene { animation, frame: 0.0, fps: 30.0, options, pixel_size: (16, 16), font_version: 0 }
            .render_rgba()
            .unwrap()
    };
    let themed = shown(LottieTheme::Initial);
    assert_eq!((pixel(&themed, 4, 8), pixel(&themed, 12, 8)), (RED, BLUE));
    assert_eq!(pixel(&shown(LottieTheme::Off), 12, 8), [0, 0, 0, 255]);
}

fn text_layer(doc: Value, more: Value) -> Value {
    let mut own = json!({"t": "HH", "f": "Inter", "s": 10, "fc": [1, 0, 0], "j": 0, "tr": 0, "lh": 12});
    own.as_object_mut().unwrap().extend(doc.as_object().unwrap().clone());
    let mut text = json!({"d": {"k": [{"t": 0, "s": own}]}});
    text.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    json!({"ty": 5, "nm": "Title", "ks": {"p": {"k": [0, 12]}}, "t": text})
}

fn inked(rgba: &[u8], columns: std::ops::Range<usize>) -> usize {
    columns.map(|x| (0..SIZE).filter(|y| pixel(rgba, x, *y)[3] > 64).count()).sum()
}

#[test]
fn an_animator_changes_only_the_letters_its_range_covers() {
    let faded = json!({"a": [{"nm": "Fade", "a": {"o": {"k": 0}}, "s": {"t": 0, "b": 1, "r": 2, "sh": 1, "s": {"k": 0}, "e": {"k": 1}, "a": {"k": 100}}}]});
    let plain = draw(json!([text_layer(json!({}), json!({}))]));
    let animated = draw(json!([text_layer(json!({}), faded)]));
    assert!(inked(&plain, 0..7) > 10);
    assert_eq!(inked(&animated, 0..7), 0);
    assert_eq!(inked(&animated, 8..16), inked(&plain, 8..16));
}

#[test]
fn text_wraps_inside_its_box() {
    let boxed = |width: f64| {
        let doc = json!({"t": "HH HH", "s": 5, "lh": 6, "sz": [width, 20], "ps": [0, 0]});
        let mut layer = text_layer(doc, json!({}));
        layer["ks"] = json!({"p": {"k": [0, 0]}});
        let rgba = draw(json!([layer]));
        (0..SIZE).filter(|y| (0..SIZE).any(|x| pixel(&rgba, x, *y)[3] > 100)).max().unwrap()
    };
    assert!(boxed(10.0) >= boxed(100.0) + 5);
}

#[test]
fn text_follows_a_mask_and_can_have_an_outline() {
    let line = json!({"c": false, "v": [[8, 0], [8, 16]], "i": [[0, 0], [0, 0]], "o": [[0, 0], [0, 0]]});
    let mut layer = text_layer(
        json!({"t": "HHH", "s": 6}),
        json!({"p": {"m": 0, "f": {"k": 0}, "l": {"k": 0}, "a": {"k": 0}, "p": {"k": 1}, "r": {"k": 0}}}),
    );
    layer["ks"] = json!({});
    layer["masksProperties"] = json!([mask("n", line, json!({}))]);
    let rgba = draw(json!([layer]));
    let rows = (0..SIZE).filter(|y| (0..SIZE).any(|x| pixel(&rgba, x, *y)[3] > 100)).count();
    assert!(rows > 9, "the letters run down the path: {rows}");
    let outlined = draw(json!([text_layer(json!({"sc": [0, 0, 1], "sw": 2, "of": true}), json!({}))]));
    assert!(outlined.as_chunks::<4>().0.iter().any(|pixel| pixel[2] > 200 && pixel[0] < 60));
}

#[test]
fn a_letter_no_font_can_draw_is_an_error() {
    let root = animation(json!([text_layer(json!({"t": "\u{10FFFE}"}), json!({}))]), json!({}));
    let source = LottieSource { fonts: Some(Arc::new(crate::fonts::FontRegistry::new(false))), ..Default::default() };
    let parsed = parse_animation(root.to_string().as_bytes(), &source).unwrap();
    let error = expect_error(
        LottieScene {
            animation: parsed,
            frame: 0.0,
            fps: 30.0,
            options: LottieOptions::default(),
            pixel_size: (SIZE as u32, SIZE as u32),
            font_version: 0,
        }
        .render_rgba(),
    );
    assert!(error.contains("\"Title\"") && error.contains("no font"), "{error}");
}

#[test]
fn arabic_and_emoji_text_layers_shape_and_render() {
    let mut arabic_layer =
        text_layer(json!({"t": "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}", "s": 12, "j": 1}), json!({}));
    arabic_layer["ks"] = json!({"p": {"k": [14, 12]}});
    let arabic_rgba = draw(json!([arabic_layer]));
    let arabic_ink: usize = arabic_rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 32).count();
    assert!(arabic_ink > 0, "Arabic shaped text renders pixels");

    let mut emoji_layer = text_layer(json!({"t": "\u{1F600}", "s": 12}), json!({}));
    emoji_layer["ks"] = json!({"p": {"k": [2, 13]}});
    let emoji_rgba = draw(json!([emoji_layer]));
    let emoji_ink: usize = emoji_rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 32).count();
    assert!(emoji_ink > 0, "Color emoji text renders pixels");
}

#[test]
fn ddd_expressions_propagate_3d_matrices_and_spaces() {
    let mut root = json!({
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 16, "h": 16, "ddd": 1, "assets": [],
        "layers": [
            {
                "ddd": 1, "ind": 1, "ty": 3, "nm": "Parent3D", "ip": 0, "op": 30,
                "ks": {"p": {"k": [10, 20, 30]}, "ry": {"k": 90}}
            },
            {
                "ddd": 1, "ind": 2, "ty": 1, "nm": "Child3D", "parent": 1, "sc": "#ff0000", "sw": 4, "sh": 4, "ip": 0, "op": 30,
                "ks": {
                    "p": {"k": [0, 0, 5], "x": "var w = toWorld([1, 2, 3]); var b = fromWorld(w); [b[0], b[1], b[2]]"}
                }
            },
            {
                "ddd": 1, "ind": 3, "ty": 3, "nm": "Probe", "parent": 1, "ip": 0, "op": 30,
                "ks": {
                    "p": {"k": [0, 0, 0], "x": "var w = thisComp.layer('Parent3D').toWorld([0, 0, 4]); var c = thisComp.layer('Parent3D').toComp([0, 0, 0]); [w[0], w[1], c[0]]"}
                }
            }
        ]
    });
    let prog = expression::Program::of(root.as_object_mut().unwrap()).unwrap().unwrap();
    let child_id = root["layers"][1]["ks"]["p"]["$id"].as_u64().unwrap() as u32;
    let probe_id = root["layers"][2]["ks"]["p"]["$id"].as_u64().unwrap() as u32;
    let child_p = prog.vector(child_id, 0.0).unwrap();
    assert!(
        (child_p[0] - 1.0).abs() < 1e-6 && (child_p[1] - 2.0).abs() < 1e-6 && (child_p[2] - 3.0).abs() < 1e-6,
        "{child_p:?}"
    );
    let probe_p = prog.vector(probe_id, 0.0).unwrap();
    assert!(
        (probe_p[0] - 14.0).abs() < 1e-5 && (probe_p[1] - 20.0).abs() < 1e-5 && probe_p[2].is_finite(),
        "{probe_p:?}"
    );

    let rendered = still(&root, 0.0).unwrap();
    assert_eq!(rendered.len(), SIZE * SIZE * 4);
}

#[test]
fn ddd_from_comp_and_from_comp_vec_round_trip_with_and_without_camera() {
    let mut no_cam = json!({
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 100, "h": 80, "ddd": 1, "assets": [],
        "layers": [
            {
                "ddd": 1, "ind": 1, "ty": 3, "nm": "Parent3D", "ip": 0, "op": 30,
                "ks": {"p": {"k": [40, 30, 50]}, "rx": {"k": 25}, "ry": {"k": -35}}
            },
            {
                "ddd": 1, "ind": 2, "ty": 3, "nm": "ChildPt", "parent": 1, "ip": 0, "op": 30,
                "ks": {
                    "p": {"k": [10, -5, 20], "x": "var c = toComp([1.5, -2.5, 3.5]); var b = fromComp(c); [b[0], b[1], b[2]]"}
                }
            },
            {
                "ddd": 1, "ind": 3, "ty": 3, "nm": "ChildVec", "parent": 1, "ip": 0, "op": 30,
                "ks": {
                    "p": {"k": [10, -5, 20], "x": "var v = toCompVec([0.75, -1.25, 2.5]); var b = fromCompVec(v); [b[0], b[1], b[2]]"}
                }
            },
            {
                "ddd": 1, "ind": 4, "ty": 3, "nm": "Plane2D", "parent": 1, "ip": 0, "op": 30,
                "ks": {
                    "p": {"k": [10, -5, 20], "x": "var c = toComp([7, -9, 0]); var b = fromComp([c[0], c[1]]); [b[0], b[1], b[2]]"}
                }
            }
        ]
    });
    let prog = expression::Program::of(no_cam.as_object_mut().unwrap()).unwrap().unwrap();
    let pt_id = no_cam["layers"][1]["ks"]["p"]["$id"].as_u64().unwrap() as u32;
    let vec_id = no_cam["layers"][2]["ks"]["p"]["$id"].as_u64().unwrap() as u32;
    let plane_id = no_cam["layers"][3]["ks"]["p"]["$id"].as_u64().unwrap() as u32;
    let pt = prog.vector(pt_id, 0.0).unwrap();
    assert!((pt[0] - 1.5).abs() < 1e-6 && (pt[1] + 2.5).abs() < 1e-6 && (pt[2] - 3.5).abs() < 1e-6, "{pt:?}");
    let vec = prog.vector(vec_id, 0.0).unwrap();
    assert!((vec[0] - 0.75).abs() < 1e-6 && (vec[1] + 1.25).abs() < 1e-6 && (vec[2] - 2.5).abs() < 1e-6, "{vec:?}");
    let plane = prog.vector(plane_id, 0.0).unwrap();
    assert!((plane[0] - 7.0).abs() < 1e-6 && (plane[1] + 9.0).abs() < 1e-6 && plane[2].abs() < 1e-6, "{plane:?}");

    let mut with_cam = json!({
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 120, "ddd": 1, "assets": [],
        "layers": [
            {
                "ddd": 1, "ind": 1, "ty": 13, "nm": "Camera", "ip": 0, "op": 30,
                "pe": {"k": 150},
                "ks": {"p": {"k": [120, 40, -180]}, "a": {"k": [80, 60, 20]}}
            },
            {
                "ddd": 1, "ind": 2, "ty": 3, "nm": "Card", "ip": 0, "op": 30,
                "ks": {
                    "p": {"k": [70, 55, 30], "x": "var c = toComp([4, -6, 8]); var b = fromComp(c); [b[0], b[1], b[2]]"},
                    "rx": {"k": 15}, "ry": {"k": 40}, "rz": {"k": -20}
                }
            },
            {
                "ddd": 1, "ind": 3, "ty": 3, "nm": "CardVec", "ip": 0, "op": 30,
                "ks": {
                    "p": {"k": [70, 55, 30], "x": "var v = toCompVec([1, 2, -3]); var b = fromCompVec(v); [b[0], b[1], b[2]]"},
                    "rx": {"k": 15}, "ry": {"k": 40}, "rz": {"k": -20}
                }
            }
        ]
    });
    let prog = expression::Program::of(with_cam.as_object_mut().unwrap()).unwrap().unwrap();
    let cam_pt_id = with_cam["layers"][1]["ks"]["p"]["$id"].as_u64().unwrap() as u32;
    let cam_vec_id = with_cam["layers"][2]["ks"]["p"]["$id"].as_u64().unwrap() as u32;
    let cam_pt = prog.vector(cam_pt_id, 0.0).unwrap();
    assert!(
        (cam_pt[0] - 4.0).abs() < 1e-6 && (cam_pt[1] + 6.0).abs() < 1e-6 && (cam_pt[2] - 8.0).abs() < 1e-6,
        "{cam_pt:?}"
    );
    let cam_vec = prog.vector(cam_vec_id, 0.0).unwrap();
    assert!(
        (cam_vec[0] - 1.0).abs() < 1e-6 && (cam_vec[1] - 2.0).abs() < 1e-6 && (cam_vec[2] + 3.0).abs() < 1e-6,
        "{cam_vec:?}"
    );
}

#[test]
fn adjustment_layers_apply_effects_and_masks_to_underlying_layers() {
    let values =
        |list: Value| -> Value { list.as_array().unwrap().iter().map(|v| json!({"ty": 0, "v": {"k": v}})).collect() };
    let tint = json!({"ty": 20, "nm": "Tint", "ef": values(json!([[0, 0, 0, 1], [0, 0, 1, 1], 100]))});
    let adj_masked = json!({
        "ty": 5, "nm": "Adj", "adjustmentLayer": true, "ip": 0, "op": 30,
        "ks": {"o": {"k": 100}},
        "masksProperties": [mask("a", square(0.0, 0.0, 8.0), json!({}))],
        "ef": [tint]
    });
    let rgba = draw(json!([adj_masked, solid("#ffffff", json!({}))]));
    assert_eq!(pixel(&rgba, 4, 4), BLUE, "masked adjustment tints left top blue");
    assert_eq!(pixel(&rgba, 12, 12), [255, 255, 255, 255], "outside adjustment mask remains white");

    let adj_flag = json!({
        "ty": 1, "nm": "AdjSolid", "adjustmentLayer": true, "sc": "#00ff00", "sw": 16, "sh": 16, "ip": 0, "op": 30,
        "ks": {"o": {"k": 100}},
        "ef": [tint]
    });
    let full = draw(json!([adj_flag, solid("#ffffff", json!({}))]));
    assert_eq!(pixel(&full, 12, 12), BLUE, "adjustmentLayer flag applies Tint instead of drawing solid green");

    let adj_bounded = json!({
        "ty": 1, "nm": "AdjHalf", "adjustmentLayer": true, "sw": 8, "sh": 8, "ip": 0, "op": 30,
        "ks": {"p": {"k": [0, 0]}, "a": {"k": [0, 0]}, "o": {"k": 100}},
        "ef": [tint]
    });
    let bounded = draw(json!([adj_bounded, solid("#ffffff", json!({}))]));
    assert_eq!(pixel(&bounded, 4, 4), BLUE, "inside bounded adjustment layer is tinted");
    assert_eq!(pixel(&bounded, 12, 12), [255, 255, 255, 255], "outside bounded replaces=true adjustment stays white");

    let bad_text = animation(json!([{"ty": 5, "nm": "EmptyText", "ip": 0, "op": 30, "ks": {}}]), json!({}));
    assert!(parse(&bad_text).is_err(), "ty 5 without text data must not be silently treated as an adjustment layer");
}

#[test]
fn expression_orientation_slerp_and_ao_step_match_three_rs() {
    let orient_keys = json!([
        {"t": 0, "s": [0, 350, 0], "e": [0, 10, 0]},
        {"t": 10, "s": [0, 10, 0]}
    ]);
    let layer = json!({
        "ty": 1, "nm": "3D", "ddd": 1, "sw": 4, "sh": 4, "sc": "#ffffff", "ip": 0, "op": 30,
        "ks": {
            "p": {"k": [8, 8, 0]},
            "a": {"k": [2, 2, 0]},
            "or": {"a": 1, "k": orient_keys, "x": "var v = transform.orientation.valueAtTime(time); v;"},
            "o": {"k": 100, "x": "var v = transform.orientation.valueAtTime(5 / 30); Math.abs(v[1]) < 1.0 || Math.abs(v[1] - 360) < 1.0 ? 100 : 0;"}
        }
    });
    let rgba = draw(json!([layer]));
    assert_eq!(
        pixel(&rgba, 8, 8)[3],
        255,
        "expression orientation must interpolate along shortest arc (0/360, not 180)"
    );

    let ao_layer = json!({
        "ty": 1, "nm": "AO", "sw": 4, "sh": 4, "sc": "#ffffff", "ip": 0, "op": 30, "ao": 1,
        "ks": {
            "p": {"a": 1, "k": [
                {"t": 0, "s": [0, 0, 0], "e": [10, 0, 0]},
                {"t": 10, "s": [10, 0, 0], "e": [10, 10, 0]},
                {"t": 20, "s": [10, 10, 0]}
            ]},
            "a": {"k": [0, 0, 0]},
            "o": {"k": 100, "x": "var pt = toComp([1, 0]); Math.abs(pt[1]) < 0.05 ? 100 : 0;"}
        }
    });
    let ao_anim = animation(json!([ao_layer]), json!({"fr": 60, "ip": 0, "op": 30}));
    let rendered = still(&ao_anim, 9.95 * 0.5).expect("render ao");
    assert_eq!(pixel(&rendered, 11, 2)[3], 255, "expression ao step must be 0.01 frames, not 0.01*fps");
}

#[test]
fn uncached_remote_image_is_rejected_without_loader() {
    let root = animation(
        json!([{"ty": 2, "nm": "Remote", "refId": "r"}]),
        json!({"assets": [{"id": "r", "w": 8, "h": 8, "u": "https://example.com/", "p": "pic.png"}]}),
    );
    let err = expect_error(parse(&root));
    assert!(err.contains("https://example.com/pic.png") && err.contains("remote"), "{err}");
}

#[test]
fn a_group_transform_that_overflows_is_an_error() {
    let transform = json!({"ty": "tr", "a": {"k": [1.0e10, 0]}, "s": {"k": [1.0e308, 100]}});
    let group = json!({"ty": "gr", "it": [rect(0.0, 0.0, 4.0, 4.0), fill([1.0, 0.0, 0.0]), transform]});
    let error = expect_error(still(&animation(json!([shapes(json!([group]))]), json!({})), 0.0));
    assert!(error.contains("not finite"), "{error}");
}

#[test]
fn a_frame_that_multiplies_its_layers_is_refused() {
    let uses = |next: usize| json!(vec![json!({"ty": 0, "refId": format!("c{next}"), "w": 16, "h": 16}); 8]);
    let mut assets: Vec<Value> =
        (0..5).map(|index| json!({"id": format!("c{index}"), "layers": uses(index + 1)})).collect();
    assets.push(json!({"id": "c5", "layers": [{"ty": 3, "nm": "End"}]}));
    let error = expect_error(still(&animation(uses(0), json!({"assets": assets})), 0.0));
    assert!(error.contains("20000 layers"), "{error}");
}

#[test]
fn shapes_with_too_many_points_are_refused() {
    let star = |points: u32| json!({"ty": "sr", "sy": 1, "pt": {"k": points}, "p": {"k": [8, 8]}, "or": {"k": 6}, "ir": {"k": 3}});
    let zig_zag = json!({"ty": "zz", "s": {"k": 1}, "r": {"k": 900}});
    let error = expect_error(still(&animation(json!([shapes(json!([star(9999), zig_zag]))]), json!({})), 0.0));
    assert!(error.contains("2000000 points"), "{error}");
    let offset = json!({"ty": "op", "a": {"k": 1}});
    let error = expect_error(still(&animation(json!([shapes(json!([star(9999), offset]))]), json!({})), 0.0));
    assert!(error.contains("offset") && error.contains("too many points"), "{error}");
}

#[test]
fn an_outline_without_a_size_draws_nothing() {
    let mut layer = shapes(json!([rect(4.0, 4.0, 8.0, 8.0), fill([0.0, 0.0, 1.0])]));
    let bare = draw(json!([layer]));
    layer["sy"] = json!([{"ty": 0, "nm": "Stroke", "c": {"k": [1, 0, 0, 1]}, "s": {"k": 0}}]);
    assert_eq!(draw(json!([layer])), bare);
}
