use std::sync::Arc;

use nsh_core::{
    AttributedText, BackdropMaterial, BorderStyle, Borders, Bounds, BoxShadow, Color, Effects, Filter, GlassEffect,
    ImageOptions, ImageSource, MacOsBackdrop, MacOsBackdropMaterial, MountBatch, MountItem, Point, ROOT_ID, ResizeMode,
    ResolvedTextStyle, Size, TextEngine, TextSpan, ViewKind, ViewStyle, WindowsBackdrop,
    geometry::{Edges, Points, px},
};
use nsh_render::{Painter, SkiaTextEngine};
use nsh_scene::{DisplayItem, DisplayList, Scene, display::TextItem};

const SIDE: u32 = 120;

fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<Points> {
    Bounds::new(Point::new(px(x), px(y)), Size::new(px(width), px(height)))
}

fn view(id: u32, frame: Bounds<Points>, style: ViewStyle) -> Vec<MountItem> {
    vec![
        MountItem::Create { id, kind: ViewKind::View },
        MountItem::Insert { parent: ROOT_ID, child: id, before: None },
        MountItem::Frame { id, frame },
        MountItem::ViewStyle { id, style: Box::new(style) },
    ]
}

fn scene_of(items: Vec<MountItem>) -> DisplayList {
    let mut scene = Scene::new(Size::new(px(SIDE as f32), px(SIDE as f32)), 1.0);
    scene.set_background(Color::TRANSPARENT);
    scene.apply(&MountBatch { items });
    scene.display_list()
}

fn paint(list: &DisplayList) -> Vec<u8> {
    let mut out = vec![0; (SIDE * SIDE * 4) as usize];
    Painter::new().paint(list, &mut out).expect("the CPU painter paints");
    if let Ok(mut gpu) = Painter::with_gpu() {
        let mut other = vec![0; out.len()];
        gpu.paint(list, &mut other).expect("the GPU painter paints");
        let psnr = psnr(&premultiplied(&out), &premultiplied(&other));
        assert!(psnr > 35.0, "the GPU painter differs from the CPU painter: {psnr:.1} dB");
    }
    out
}

fn premultiplied(pixels: &[u8]) -> Vec<f64> {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|[r, g, b, a]| {
            let alpha = f64::from(*a) / 255.0;
            [f64::from(*r) * alpha, f64::from(*g) * alpha, f64::from(*b) * alpha, f64::from(*a)]
        })
        .collect()
}

fn psnr(a: &[f64], b: &[f64]) -> f64 {
    let error = a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f64>() / a.len() as f64;
    if error == 0.0 { f64::INFINITY } else { 10.0 * (255.0_f64.powi(2) / error).log10() }
}

fn pixel(frame: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * SIDE + x) * 4) as usize;
    [frame[at], frame[at + 1], frame[at + 2], frame[at + 3]]
}

fn alpha_sum(frame: &[u8]) -> u64 {
    frame.as_chunks::<4>().0.iter().map(|pixel| u64::from(pixel[3])).sum()
}

fn rounded(continuous: bool) -> ViewStyle {
    ViewStyle { border_radius: px(30.0), continuous_corners: continuous, ..Default::default() }
}

fn borders(width: Edges<Points>, style: BorderStyle) -> Borders {
    Borders { widths: width, colors: [Color::rgba(0, 0, 255, 255); 4], style }
}

fn all(width: f32) -> Edges<Points> {
    Edges { top: px(width), right: px(width), bottom: px(width), left: px(width) }
}

#[test]
fn a_continuous_border_follows_the_edge_of_the_continuous_fill() {
    let box_at = bounds(10.0, 10.0, 100.0, 100.0);
    let fill =
        paint(&scene_of(view(2, box_at, ViewStyle { background_color: Color::rgba(0, 0, 255, 255), ..rounded(true) })));
    let uneven = Edges { top: px(6.0), right: px(7.0), bottom: px(6.0), left: px(6.0) };
    for widths in [all(6.0), uneven] {
        let ringed = |continuous| {
            let style = ViewStyle { borders: borders(widths, BorderStyle::Solid), ..rounded(continuous) };
            paint(&scene_of(view(2, box_at, style)))
        };
        let (continuous, circular) = (ringed(true), ringed(false));
        assert_ne!(continuous, circular);
        for step in 0..14 {
            let (x, y) = (10 + step, 24 - step);
            let (edge, border) = (pixel(&fill, x, y)[3], pixel(&continuous, x, y)[3]);
            assert!(edge.abs_diff(border) <= 6, "at {x},{y} the fill covers {edge} and the border {border}");
        }
        assert_eq!(pixel(&continuous, 60, 60)[3], 0, "the inside of the ring stays open");
    }
}

#[test]
fn dashed_and_outlined_continuous_boxes_follow_the_continuous_shape() {
    let dashed = |continuous| {
        let style = ViewStyle { borders: borders(all(4.0), BorderStyle::Dashed), ..rounded(continuous) };
        paint(&scene_of(view(2, bounds(10.0, 10.0, 100.0, 100.0), style)))
    };
    assert_ne!(dashed(true), dashed(false));
    let outlined = |continuous| {
        let outline = nsh_core::Outline { width: px(3.0), color: Color::rgba(255, 0, 0, 255), ..Default::default() };
        paint(&scene_of(view(2, bounds(10.0, 10.0, 100.0, 100.0), ViewStyle { outline, ..rounded(continuous) })))
    };
    assert_ne!(outlined(true), outlined(false));
}

#[test]
fn continuous_shadows_have_the_corners_of_the_box_that_casts_them() {
    for inset in [false, true] {
        let shadowed = |continuous| {
            let shadow = BoxShadow {
                offset_x: px(0.0),
                offset_y: px(0.0),
                blur: px(0.0),
                spread: px(6.0),
                color: Color::rgba(0, 0, 0, 255),
                inset,
            };
            let effects = Some(Arc::new(Effects { box_shadows: vec![shadow], ..Default::default() }));
            let style = ViewStyle { effects, ..rounded(continuous) };
            alpha_sum(&paint(&scene_of(view(2, bounds(20.0, 20.0, 80.0, 80.0), style))))
        };
        let (continuous, circular) = (shadowed(true), shadowed(false));
        assert_ne!(continuous, circular, "inset {inset}");
        if !inset {
            assert!(continuous < circular, "a continuous corner covers less: {continuous} against {circular}");
        }
    }
}

fn image(style: ViewStyle, options: ImageOptions, bytes: Vec<u8>, name: &str) -> DisplayList {
    let source = ImageSource { uri: name.into(), data: Some(nsh_core::ImageData::new(bytes)), ..Default::default() };
    let mut items = view(2, bounds(10.0, 10.0, 100.0, 100.0), style);
    items.push(MountItem::Image { id: 2, source: Some(source), resize_mode: ResizeMode::Stretch, options });
    scene_of(items)
}

fn checker_png() -> Vec<u8> {
    let mut surface = skia_safe::surfaces::raster_n32_premul((2, 2)).expect("a surface");
    surface.canvas().clear(skia_safe::Color::RED);
    let mut paint = skia_safe::Paint::default();
    paint.set_color(skia_safe::Color::BLUE);
    surface.canvas().draw_rect(skia_safe::Rect::from_xywh(1.0, 0.0, 1.0, 2.0), &paint);
    surface.image_snapshot().encode(None, skia_safe::EncodedImageFormat::PNG, 100).expect("a PNG").as_bytes().to_vec()
}

#[test]
fn an_image_is_clipped_by_continuous_corners() {
    let clipped =
        |continuous| alpha_sum(&paint(&image(rounded(continuous), ImageOptions::default(), checker_png(), "checker")));
    assert!(clipped(true) < clipped(false));
}

#[test]
fn a_pixelated_image_keeps_sharp_squares() {
    let drawn = |rendering| {
        let options = ImageOptions { rendering, ..Default::default() };
        paint(&image(ViewStyle::default(), options, checker_png(), "checker"))
    };
    let smooth = drawn(nsh_core::ImageRendering::Auto);
    let sharp = drawn(nsh_core::ImageRendering::Pixelated);
    assert_eq!(pixel(&sharp, 58, 60), [255, 0, 0, 255]);
    assert_eq!(pixel(&sharp, 61, 60), [0, 0, 255, 255]);
    assert_ne!(pixel(&smooth, 58, 60), [255, 0, 0, 255]);
}

fn over_stripes(style: ViewStyle) -> Vec<u8> {
    let mut items = view(
        2,
        bounds(0.0, 0.0, 120.0, 120.0),
        ViewStyle { background_color: Color::rgba(200, 30, 30, 255), ..Default::default() },
    );
    for stripe in 0..10 {
        let style = ViewStyle { background_color: Color::rgba(20, 60, 160, 255), ..Default::default() };
        items.extend(view(3 + stripe, bounds(stripe as f32 * 12.0, 0.0, 6.0, 120.0), style));
    }
    items.extend(view(40, bounds(10.0, 10.0, 100.0, 100.0), style));
    paint(&scene_of(items))
}

fn contrast(frame: &[u8]) -> i32 {
    let reds: Vec<i32> = (40..80).map(|x| i32::from(pixel(frame, x, 60)[0])).collect();
    reds.iter().max().expect("pixels") - reds.iter().min().expect("pixels")
}

fn macos(material: MacOsBackdropMaterial) -> ViewStyle {
    let mut backdrop = MacOsBackdrop::default();
    backdrop.material = material;
    ViewStyle { macos_backdrop: Some(backdrop), ..Default::default() }
}

#[test]
fn every_material_blurs_what_is_behind_it() {
    let bare = contrast(&over_stripes(ViewStyle::default()));
    let materials = [
        ("glass", ViewStyle { glass_effect: GlassEffect::Regular, ..rounded(true) }, bare / 3),
        ("clear glass", ViewStyle { glass_effect: GlassEffect::Clear, ..Default::default() }, bare - 10),
        ("macOS popover", macos(MacOsBackdropMaterial::Popover), 8),
        ("Windows blur", ViewStyle { windows_backdrop: Some(WindowsBackdrop::default()), ..Default::default() }, 8),
    ];
    for (name, style, limit) in materials {
        let left = contrast(&over_stripes(style));
        assert!(left < limit, "{name}: the stripes still differ by {left} of {bare}");
    }
}

#[test]
fn a_material_tints_the_blurred_backdrop() {
    let middle = |style| pixel(&over_stripes(style), 60, 60);
    let plain = middle(ViewStyle { windows_backdrop: Some(WindowsBackdrop::default()), ..Default::default() });
    let popover = middle(macos(MacOsBackdropMaterial::Popover));
    let hud = middle(macos(MacOsBackdropMaterial::HudWindow));
    assert!(popover[1] > plain[1] + 80, "a popover is light: {popover:?} over {plain:?}");
    assert!(hud[0] < plain[0] - 20, "a HUD is dark: {hud:?} over {plain:?}");
    let green = Some(Color::rgba(0, 255, 0, 255));
    let tinted =
        middle(ViewStyle { glass_effect: GlassEffect::Regular, glass_tint_color: green, ..Default::default() });
    assert!(tinted[1] > 180 && tinted[0] < 90, "the glass takes its tint colour: {tinted:?}");
}

#[test]
fn an_ios_material_tints_only_a_view_with_a_backdrop_filter() {
    let blurred = |material| {
        let filters = vec![Filter::Blur(px(8.0))];
        let effects = Some(Arc::new(Effects { backdrop_filters: filters, ..Default::default() }));
        pixel(&over_stripes(ViewStyle { backdrop_material: material, effects, ..Default::default() }), 60, 60)
    };
    let greens = [
        BackdropMaterial::UltraThin,
        BackdropMaterial::Thin,
        BackdropMaterial::Regular,
        BackdropMaterial::Thick,
        BackdropMaterial::Chrome,
    ]
    .map(|material| blurred(material)[1]);
    assert!(greens.is_sorted_by(|a, b| a < b), "a thicker material lets less through: {greens:?}");
    let alone = ViewStyle { backdrop_material: BackdropMaterial::Regular, ..Default::default() };
    assert_eq!(over_stripes(alone), over_stripes(ViewStyle::default()));
}

#[test]
fn a_raised_run_of_text_is_painted_higher_and_hashed() {
    let list = |shift: f32| {
        let style = |baseline_shift| ResolvedTextStyle {
            font_size: px(30.0),
            color: Color::rgba(255, 255, 255, 255),
            baseline_shift,
            ..Default::default()
        };
        let text = AttributedText {
            text: "HH".to_owned(),
            spans: vec![
                TextSpan { start: 0, end: 1, style: style(px(0.0)) },
                TextSpan { start: 1, end: 2, style: style(px(shift)) },
            ],
            ..Default::default()
        };
        let engine = SkiaTextEngine::new();
        let layout = engine.layout(&engine.prepare(&text), Size::new(px(120.0), px(120.0)));
        let mut list =
            DisplayList::new(nsh_scene::display::Size::new(120.0, 120.0), 1.0, nsh_scene::display::Rgba::TRANSPARENT);
        list.push(DisplayItem::Text(Box::new(TextItem {
            origin: nsh_scene::display::Point::new(10.0, 30.0),
            size: nsh_scene::display::Size::new(100.0, 80.0),
            scale: 1.0,
            layout,
            text: Arc::new(text),
            color: None,
            opacity: 1.0,
            center_y: false,
            outline: None,
            fill: None,
        })));
        list
    };
    let top = |frame: &[u8], columns: std::ops::Range<u32>| {
        (0..SIDE).find(|y| columns.clone().any(|x| pixel(frame, x, *y)[3] > 128)).expect("ink")
    };
    let (level, raised) = (list(0.0), list(8.0));
    assert_ne!(level.hash(), raised.hash());
    let (level, raised) = (paint(&level), paint(&raised));
    assert_eq!(top(&level, 12..28), top(&level, 36..52));
    let rise = |frame: &[u8]| top(frame, 12..28) as i32 - top(frame, 36..52) as i32;
    assert_eq!(rise(&raised), 8);
}
