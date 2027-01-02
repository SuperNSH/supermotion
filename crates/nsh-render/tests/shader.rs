use std::sync::Arc;

use nsh_core::{
    BlendMode, Color,
    geometry::Percentage,
    shader::{Shader, ShaderLayer, ShaderRole, UniformValue},
};
use nsh_render::{Gpu, Painter, RenderError};
use nsh_scene::{
    DisplayItem, DisplayList,
    display::{LayerBlend, LayerFilter, Matrix, Paint, Radii, Rect, Rgba, ShaderItem, Size},
};

const RED: &str = "fn shade(uv: vec2f) -> vec4f { return vec4f(1.0, 0.0, 0.0, 1.0); }";
const GREEN: &str = "fn shade(uv: vec2f) -> vec4f { return vec4f(0.0, 1.0, 0.0, 1.0); }";
const GRADIENT: &str = "fn shade(uv: vec2f) -> vec4f { return vec4f(uv.x, uv.y, 0.0, 1.0); }";
const INVERT_CONTENT: &str =
    "fn shade(uv: vec2f) -> vec4f { let c = sample_content(uv); return vec4f(1.0 - c.rgb, c.a); }";
const INVERT_BACKDROP: &str = "fn shade(uv: vec2f) -> vec4f { return vec4f(1.0 - sample_backdrop(uv).rgb, 1.0); }";
const CROSSFADE: &str = "fn shade(uv: vec2f) -> vec4f { return mix(sample_from(uv), sample_to(uv), nsh.progress); }";

fn require_gpu() -> bool {
    std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty())
}

fn gpu() -> Option<Arc<Gpu>> {
    let gpu = Gpu::lazy();
    if gpu.available() {
        return Some(gpu);
    }
    assert!(!require_gpu(), "NSH_REQUIRE_GPU is set, and this machine has no GPU adapter");
    eprintln!("skipped: no GPU adapter on this machine");
    None
}

fn painter(gpu: &Arc<Gpu>) -> Painter {
    let mut painter = Painter::new();
    painter.set_gpu(Arc::clone(gpu));
    painter
}

fn item(layer: ShaderLayer, width: f32, height: f32) -> ShaderItem {
    ShaderItem {
        shader: layer.shader.clone(),
        words: layer.uniforms.clone(),
        size: Size { width, height },
        scale: 1.0,
        time_s: 0.0,
        progress: layer.progress.0,
        overflow: 0.0,
        render_scale: 1.0,
        role: layer.role,
        from: None,
        clear: Rgba::TRANSPARENT,
    }
}

fn layer(source: &str, role: ShaderRole) -> ShaderLayer {
    let shader = Shader::compile(source).expect("the program compiles");
    ShaderLayer::new(shader, &[], &mut Vec::new()).with_role(role)
}

fn list(width: u32, height: u32, background: Rgba) -> DisplayList {
    DisplayList::new(Size { width: width as f32, height: height as f32 }, 1.0, background)
}

fn paint(painter: &mut Painter, list: &DisplayList) -> Result<Vec<u8>, RenderError> {
    let (width, height) = (list.size().width as usize, list.size().height as usize);
    let mut out = vec![0u8; width * height * 4];
    painter.paint(list, &mut out)?;
    Ok(out)
}

fn pixel(out: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = (y as usize * width as usize + x as usize) * 4;
    [out[at], out[at + 1], out[at + 2], out[at + 3]]
}

fn near(actual: [u8; 4], expected: [u8; 4], tolerance: i32) -> bool {
    actual.iter().zip(expected).all(|(a, e)| (i32::from(*a) - i32::from(e)).abs() <= tolerance)
}

#[test]
fn a_solid_program_fills_its_box_exactly() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let mut list = list(20, 10, Rgba::BLACK);
    let fill = item(layer(RED, ShaderRole::Fill), 20.0, 10.0);
    list.push(DisplayItem::ShaderFill { item: Box::new(fill), radii: Radii::uniform(0.0) });
    let out = paint(&mut painter, &list).expect("paints");
    for y in 0..10 {
        for x in 0..20 {
            assert_eq!(pixel(&out, 20, x, y), [255, 0, 0, 255], "at {x},{y}");
        }
    }
}

#[test]
fn uv_runs_left_to_right_and_top_to_bottom() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let mut list = list(20, 10, Rgba::BLACK);
    list.push(DisplayItem::ShaderFill {
        item: Box::new(item(layer(GRADIENT, ShaderRole::Fill), 20.0, 10.0)),
        radii: Radii::uniform(0.0),
    });
    let out = paint(&mut painter, &list).expect("paints");
    let top_left = pixel(&out, 20, 0, 0);
    let top_right = pixel(&out, 20, 19, 0);
    let bottom_left = pixel(&out, 20, 0, 9);
    assert!(top_left[0] < 16 && top_left[1] < 16, "top left is dark: {top_left:?}");
    assert!(top_right[0] > 240 && top_right[1] < 16, "top right is red-light: {top_right:?}");
    assert!(bottom_left[0] < 16 && bottom_left[1] > 240, "bottom left is green-light: {bottom_left:?}");
}

#[test]
fn a_uniform_colour_reaches_the_program() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let source = "struct Uniforms { color: vec4f }\nfn shade(uv: vec2f) -> vec4f { return uniforms.color; }";
    let shader = Shader::compile(source).expect("compiles");
    let values: [(Arc<str>, UniformValue); 1] = [("color".into(), UniformValue::Color(Color(0x3366ccff)))];
    let layer = ShaderLayer::new(shader, &values, &mut Vec::new()).with_role(ShaderRole::Fill);
    let mut list = list(8, 8, Rgba::BLACK);
    list.push(DisplayItem::ShaderFill { item: Box::new(item(layer, 8.0, 8.0)), radii: Radii::uniform(0.0) });
    let out = paint(&mut painter, &list).expect("paints");
    assert!(near(pixel(&out, 8, 4, 4), [0x33, 0x66, 0xcc, 0xff], 1), "{:?}", pixel(&out, 8, 4, 4));
}

#[test]
fn the_built_ins_are_the_size_the_time_and_the_scale() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let source = "fn shade(uv: vec2f) -> vec4f { return vec4f(nsh.size.x / 100.0, nsh.size.y / 100.0, nsh.time, nsh.scale / 4.0); }";
    let mut fill = item(layer(source, ShaderRole::Fill), 100.0, 50.0);
    fill.scale = 2.0;
    fill.time_s = 0.25;
    let mut list = DisplayList::new(Size { width: 200.0, height: 100.0 }, 2.0, Rgba::TRANSPARENT);
    list.push(DisplayItem::ShaderFill { item: Box::new(fill), radii: Radii::uniform(0.0) });
    let out = paint(&mut painter, &list).expect("paints");
    assert!(near(pixel(&out, 200, 100, 50), [255, 128, 64, 128], 3), "{:?}", pixel(&out, 200, 100, 50));
}

#[test]
fn a_half_transparent_output_blends_over_what_is_behind() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let mut list = list(10, 10, Rgba::BLACK);
    list.push(DisplayItem::FillRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        paint: Paint::solid(Rgba::new(0, 0, 255, 255)),
    });
    let half = "fn shade(uv: vec2f) -> vec4f { return vec4f(1.0, 0.0, 0.0, 0.5); }";
    list.push(DisplayItem::ShaderFill {
        item: Box::new(item(layer(half, ShaderRole::Fill), 10.0, 10.0)),
        radii: Radii::uniform(0.0),
    });
    let out = paint(&mut painter, &list).expect("paints");
    assert!(near(pixel(&out, 10, 5, 5), [128, 0, 127, 255], 2), "{:?}", pixel(&out, 10, 5, 5));
}

#[test]
fn an_effect_samples_the_children_it_wraps() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let mut list = list(10, 10, Rgba::BLACK);
    list.push(DisplayItem::SaveLayerShader {
        item: Box::new(item(layer(INVERT_CONTENT, ShaderRole::Effect), 10.0, 10.0)),
    });
    list.push(DisplayItem::FillRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        paint: Paint::solid(Rgba::new(255, 0, 0, 255)),
    });
    list.push(DisplayItem::RestoreLayer);
    let out = paint(&mut painter, &list).expect("paints");
    assert!(near(pixel(&out, 10, 5, 5), [0, 255, 255, 255], 2), "{:?}", pixel(&out, 10, 5, 5));
}

#[test]
fn an_effect_draws_its_overflow_beyond_the_box() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let mut effect = item(layer(GREEN, ShaderRole::Effect), 20.0, 20.0);
    effect.overflow = 4.0;
    let mut list = DisplayList::new(Size { width: 40.0, height: 40.0 }, 1.0, Rgba::TRANSPARENT);
    list.push(DisplayItem::Translate { x: 8.0, y: 8.0 });
    list.push(DisplayItem::SaveLayerShader { item: Box::new(effect) });
    list.push(DisplayItem::RestoreLayer);
    let out = paint(&mut painter, &list).expect("paints");
    assert_eq!(pixel(&out, 40, 6, 6), [0, 255, 0, 255], "inside the overflow ring");
    assert_eq!(pixel(&out, 40, 2, 2)[3], 0, "beyond the overflow nothing draws");
}

#[test]
fn an_effect_inside_an_opacity_group_is_faded_with_it() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let mut list = list(10, 10, Rgba::BLACK);
    list.push(DisplayItem::SaveLayerAlpha { alpha: 0.5 });
    list.push(DisplayItem::SaveLayerShader { item: Box::new(item(layer(GREEN, ShaderRole::Effect), 10.0, 10.0)) });
    list.push(DisplayItem::RestoreLayer);
    list.push(DisplayItem::Restore);
    let out = paint(&mut painter, &list).expect("paints");
    assert!(near(pixel(&out, 10, 5, 5), [0, 128, 0, 255], 3), "{:?}", pixel(&out, 10, 5, 5));
}

#[test]
fn a_transition_mixes_its_two_pictures_at_its_progress() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let mut before = DisplayList::new(Size { width: 10.0, height: 10.0 }, 1.0, Rgba::TRANSPARENT);
    before.push(DisplayItem::FillRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        paint: Paint::solid(Rgba::new(255, 0, 0, 255)),
    });
    let mut transition = item(
        ShaderLayer::new(Shader::compile(CROSSFADE).expect("compiles"), &[], &mut Vec::new())
            .with_role(ShaderRole::Transition)
            .with_progress(Percentage(0.5), None),
        10.0,
        10.0,
    );
    transition.from = Some(Arc::new(before));
    let mut list = list(10, 10, Rgba::BLACK);
    list.push(DisplayItem::SaveLayerShader { item: Box::new(transition) });
    list.push(DisplayItem::FillRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        paint: Paint::solid(Rgba::new(0, 0, 255, 255)),
    });
    list.push(DisplayItem::RestoreLayer);
    let out = paint(&mut painter, &list).expect("paints");
    assert!(near(pixel(&out, 10, 5, 5), [128, 0, 128, 255], 2), "{:?}", pixel(&out, 10, 5, 5));
}

#[test]
fn a_fill_reads_what_is_behind_its_box() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let mut list = list(10, 10, Rgba::BLACK);
    list.push(DisplayItem::FillRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        paint: Paint::solid(Rgba::new(255, 0, 0, 255)),
    });
    let fill = item(layer(INVERT_BACKDROP, ShaderRole::Fill), 10.0, 10.0);
    list.push(DisplayItem::ShaderBackdrop { item: Box::new(fill.clone()) });
    list.push(DisplayItem::ShaderFill { item: Box::new(fill), radii: Radii::uniform(0.0) });
    let out = paint(&mut painter, &list).expect("paints");
    assert!(near(pixel(&out, 10, 5, 5), [0, 255, 255, 255], 2), "{:?}", pixel(&out, 10, 5, 5));
}

fn on_both(gpu: &Arc<Gpu>, list: &DisplayList) -> Vec<(&'static str, Vec<u8>)> {
    let mut painters = vec![("cpu", painter(gpu))];
    if let Ok(mut on_gpu) = Painter::with_gpu() {
        on_gpu.set_gpu(Arc::clone(gpu));
        painters.push(("gpu", on_gpu));
    }
    painters.into_iter().map(|(name, mut painter)| (name, paint(&mut painter, list).expect("paints"))).collect()
}

const BOX: (f32, f32) = (60.0, 40.0);

fn placed(scale: (f32, f32), degrees: f32, at: (f32, f32)) -> Matrix {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let mut matrix = Matrix::IDENTITY;
    (matrix.0[0], matrix.0[1]) = (scale.0 * cos, scale.0 * sin);
    (matrix.0[4], matrix.0[5]) = (-scale.1 * sin, scale.1 * cos);
    (matrix.0[12], matrix.0[13]) = at;
    matrix
}

fn in_box(matrix: &Matrix, x: f32, y: f32) -> (f32, f32) {
    let m = &matrix.0;
    let (x, y) = (x - m[12], y - m[13]);
    let area = m[0] * m[5] - m[4] * m[1];
    ((x * m[5] - y * m[4]) / area, (y * m[0] - x * m[1]) / area)
}

#[test]
fn a_backdrop_behind_a_scaled_or_turned_box_is_in_its_place() {
    let Some(gpu) = gpu() else { return };
    let (width, height) = (120, 90);
    let tile = |x: u32, y: u32| [40 + 30 * (x / 20) as u8, 50 + 40 * (y / 18) as u8, 90, 255];
    let behind = || {
        let mut list = list(width, height, Rgba::BLACK);
        for (x, y) in (0..height).step_by(18).flat_map(|y| (0..width).step_by(20).map(move |x| (x, y))) {
            let [r, g, b, a] = tile(x, y);
            list.push(DisplayItem::FillRect {
                rect: Rect::new(x as f32, y as f32, 20.0, 18.0),
                paint: Paint::solid(Rgba::new(r, g, b, a)),
            });
        }
        list
    };
    for (what, matrix) in [
        ("scaled down", placed((0.5, 0.5), 0.0, (31.0, 22.0))),
        ("scaled up", placed((1.5, 1.5), 0.0, (12.0, 9.0))),
        ("stretched", placed((1.6, 0.7), 0.0, (10.0, 30.0))),
        ("turned", placed((0.8, 0.8), 30.0, (45.0, 12.0))),
        ("mirrored", placed((-1.0, 1.0), 0.0, (95.0, 20.0))),
        ("past the edge", placed((1.5, 1.5), 0.0, (-31.0, 44.0))),
    ] {
        let fill = item(layer(INVERT_BACKDROP, ShaderRole::Fill), BOX.0, BOX.1);
        let mut list = behind();
        list.push(DisplayItem::Save);
        list.push(DisplayItem::Concat(Box::new(matrix)));
        list.push(DisplayItem::ShaderBackdrop { item: Box::new(fill.clone()) });
        list.push(DisplayItem::ShaderFill { item: Box::new(fill), radii: Radii::uniform(0.0) });
        list.push(DisplayItem::Restore);
        for (renderer, out) in on_both(&gpu, &list) {
            for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
                let (u, v) = in_box(&matrix, x as f32 + 0.5, y as f32 + 0.5);
                let from_edge = (BOX.0 / 2.0 - (u - BOX.0 / 2.0).abs()).min(BOX.1 / 2.0 - (v - BOX.1 / 2.0).abs());
                let seam = [x % 20, 19 - x % 20, y % 18, 17 - y % 18].into_iter().min() < Some(3);
                if seam || from_edge.abs() < 4.0 {
                    continue;
                }
                let [r, g, b, a] = tile(x, y);
                let expected = if from_edge > 0.0 { [255 - r, 255 - g, 255 - b, a] } else { [r, g, b, a] };
                let actual = pixel(&out, width, x, y);
                assert!(near(actual, expected, 2), "{what}, {renderer}: ({x}, {y}) is {actual:?}, not {expected:?}");
            }
        }
    }
}

const CROSS_OUTGOING: &str = "fn sm_outgoing(uv: vec2f) -> vec4f { return sample_backdrop(uv); }
fn shade(uv: vec2f) -> vec4f { return mix(sm_outgoing(uv), sample_content(uv), 0.5); }";

fn crossing(list: &mut DisplayList) {
    let effect = item(layer(CROSS_OUTGOING, ShaderRole::Effect), 40.0, 40.0);
    let solid = |r, g, b| DisplayItem::FillRect {
        rect: Rect::new(0.0, 0.0, 40.0, 40.0),
        paint: Paint::solid(Rgba::new(r, g, b, 255)),
    };
    list.push(solid(200, 0, 0));
    list.push(DisplayItem::ShaderBackdrop { item: Box::new(effect.clone()) });
    list.push(DisplayItem::SaveLayerShader { item: Box::new(effect) });
    list.push(solid(0, 0, 200));
    list.push(DisplayItem::RestoreLayer);
}

#[test]
fn a_transition_inside_a_group_reads_the_scene_it_leaves_and_not_the_page() {
    let Some(gpu) = gpu() else { return };
    let page = Rgba::new(255, 240, 0, 255);
    let blend = |alpha, mode| DisplayItem::SaveLayerBlend { alpha, blend: LayerBlend::Css(mode) };
    let half = || DisplayItem::SaveLayerAlpha { alpha: 0.5 };
    let blur = || DisplayItem::SaveLayerFilter { filters: vec![LayerFilter::Blur { sigma: 1.0 }] };
    let small = || DisplayItem::Concat(Box::new(placed((0.5, 0.5), 0.0, (10.0, 10.0))));
    let turned = || DisplayItem::Concat(Box::new(placed((1.0, 1.0), 90.0, (40.0, 0.0))));
    for (what, groups, expected) in [
        ("opacity", vec![half()], [178, 120, 50, 255]),
        ("blend", vec![blend(1.0, BlendMode::Multiply)], [100, 0, 0, 255]),
        ("faded normal blend", vec![blend(0.5, BlendMode::Normal)], [178, 120, 50, 255]),
        ("blur", vec![blur()], [100, 0, 100, 255]),
        ("blur in opacity", vec![half(), blur()], [178, 120, 50, 255]),
        ("scaled opacity", vec![small(), half()], [178, 120, 50, 255]),
        ("turned blur", vec![turned(), blur()], [100, 0, 100, 255]),
    ] {
        let mut list = list(40, 40, page);
        for group in &groups {
            list.push(group.clone());
        }
        crossing(&mut list);
        for _ in groups.iter().filter(|group| !matches!(group, DisplayItem::Concat(_))) {
            list.push(DisplayItem::Restore);
        }
        for (renderer, out) in on_both(&gpu, &list) {
            let actual = pixel(&out, 40, 20, 20);
            assert!(near(actual, expected, 2), "{what}, {renderer}: {actual:?}, not {expected:?}");
        }
    }
}

#[test]
fn a_group_with_a_transition_blurs_what_lies_past_the_frame() {
    let Some(gpu) = gpu() else { return };
    let mut list = list(40, 40, Rgba::BLACK);
    list.push(DisplayItem::SaveLayerFilter { filters: vec![LayerFilter::Blur { sigma: 4.0 }] });
    list.push(DisplayItem::FillRect {
        rect: Rect::new(-40.0, -40.0, 120.0, 120.0),
        paint: Paint::solid(Rgba::new(0, 200, 0, 255)),
    });
    list.push(DisplayItem::Concat(Box::new(placed((0.1, 0.1), 0.0, (30.0, 30.0)))));
    crossing(&mut list);
    list.push(DisplayItem::Restore);
    for (renderer, out) in on_both(&gpu, &list) {
        assert!(near(pixel(&out, 40, 0, 0), [0, 200, 0, 255], 2), "{renderer}: {:?}", pixel(&out, 40, 0, 0));
    }
}

#[test]
fn a_backdrop_beside_a_transition_in_a_group_still_reads_the_page() {
    let Some(gpu) = gpu() else { return };
    let glass = item(layer(INVERT_BACKDROP, ShaderRole::Fill), 20.0, 40.0);
    let mut list = list(80, 40, Rgba::new(255, 240, 0, 255));
    list.push(DisplayItem::Translate { x: 3.0, y: 0.0 });
    list.push(DisplayItem::SaveLayerAlpha { alpha: 0.5 });
    crossing(&mut list);
    list.push(DisplayItem::SaveLayerAlpha { alpha: 0.5 });
    list.push(DisplayItem::Translate { x: 50.0, y: 0.0 });
    list.push(DisplayItem::ShaderBackdrop { item: Box::new(glass.clone()) });
    list.push(DisplayItem::ShaderFill { item: Box::new(glass), radii: Radii::uniform(0.0) });
    list.push(DisplayItem::Restore);
    list.push(DisplayItem::Restore);
    for (renderer, out) in on_both(&gpu, &list) {
        let actual = pixel(&out, 80, 63, 20);
        assert!(near(actual, [191, 184, 64, 255], 2), "{renderer}: {actual:?}");
    }
}

#[test]
fn a_scaled_effect_that_reads_the_backdrop_has_solid_edges() {
    let Some(gpu) = gpu() else { return };
    let corner = "fn shade(uv: vec2f) -> vec4f { return sample_content(vec2f(1.0, 1.0)) + 0.0 * sample_backdrop(uv); }";
    let effect = item(layer(corner, ShaderRole::Effect), BOX.0, BOX.1);
    for matrix in [placed((0.77, 0.77), 0.0, (20.3, 11.6)), placed((1.23, 1.23), 20.0, (30.0, 10.0))] {
        let mut list = list(120, 90, Rgba::BLACK);
        list.push(DisplayItem::Concat(Box::new(matrix)));
        list.push(DisplayItem::ShaderBackdrop { item: Box::new(effect.clone()) });
        list.push(DisplayItem::SaveLayerShader { item: Box::new(effect.clone()) });
        list.push(DisplayItem::FillRect {
            rect: Rect::new(0.0, 0.0, BOX.0, BOX.1),
            paint: Paint::solid(Rgba::new(255, 255, 255, 255)),
        });
        list.push(DisplayItem::RestoreLayer);
        for (renderer, out) in on_both(&gpu, &list) {
            assert_eq!(pixel(&out, 120, 42, 40), [255; 4], "{matrix:?}, {renderer}: the last pixel of the content");
        }
    }
}

#[test]
fn a_program_whose_uniforms_do_not_fit_fails_the_paint() {
    let gpu = Gpu::lazy();
    let mut painter = painter(&gpu);
    let source = "struct Uniforms { color: vec4f }\nfn shade(uv: vec2f) -> vec4f { return uniforms.color; }";
    let mut fill = item(layer(source, ShaderRole::Fill), 8.0, 8.0);
    fill.words = Arc::from(Vec::new());
    let mut list = list(8, 8, Rgba::BLACK);
    list.push(DisplayItem::ShaderFill { item: Box::new(fill), radii: Radii::uniform(0.0) });
    let error = paint(&mut painter, &list).expect_err("the paint fails");
    assert_eq!(error.code(), "ERR_RENDER_SHADER");
    assert!(error.to_string().contains("uniforms"), "{error}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_shader_the_driver_cannot_compile_is_refused_by_name() {
    let Some(gpu) = gpu() else { return };
    let source = "fn shade(uv: vec2f) -> vec4f {
        var big: array<vec4f, 3000000>;
        let i = u32(uv.x * 1e6);
        big[i] = vec4f(uv, 0.0, 1.0);
        return big[i / 2u];
    }";
    let mut list = list(8, 8, Rgba::BLACK);
    list.push(DisplayItem::ShaderFill {
        item: Box::new(item(layer(source, ShaderRole::Fill), 8.0, 8.0)),
        radii: Radii::uniform(0.0),
    });
    // why: how much stack a shader may use is up to the Mac's GPU, so one that draws it is fine too.
    if let Err(error) = paint(&mut painter(&gpu), &list) {
        assert!(error.to_string().contains("the GPU refused the shader"), "{error}");
    }
}

#[test]
fn a_list_with_a_shader_fails_without_a_gpu_handle() {
    let mut painter = Painter::new();
    let mut list = list(8, 8, Rgba::BLACK);
    list.push(DisplayItem::ShaderFill {
        item: Box::new(item(layer(RED, ShaderRole::Fill), 8.0, 8.0)),
        radii: Radii::uniform(0.0),
    });
    let error = paint(&mut painter, &list).expect_err("no GPU");
    assert!(error.to_string().contains("no GPU adapter was found"), "{error}");
}

fn wave() -> DisplayList {
    let source = "fn shade(uv: vec2f) -> vec4f { return vec4f(uv, fract(nsh.time), 1.0); }";
    let mut fill = item(layer(source, ShaderRole::Fill), 64.0, 48.0);
    fill.time_s = 0.3;
    let mut list = list(64, 48, Rgba::BLACK);
    list.push(DisplayItem::ShaderFill { item: Box::new(fill), radii: Radii::uniform(0.0) });
    list
}

#[test]
fn threads_that_paint_at_once_paint_the_same_pixels_as_one() {
    let Some(gpu) = gpu() else { return };
    let reference = paint(&mut painter(&gpu), &wave()).expect("paints");
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let gpu = Arc::clone(&gpu);
            std::thread::spawn(move || {
                let mut painter = painter(&gpu);
                (0..3).map(|_| paint(&mut painter, &wave()).expect("paints")).collect::<Vec<_>>()
            })
        })
        .collect();
    for thread in threads {
        for out in thread.join().expect("the thread") {
            assert!(out == reference, "a painter on another thread painted different pixels");
        }
    }
}

#[test]
fn a_backdrop_is_the_picture_before_the_box_draws() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let mut list = list(10, 10, Rgba::BLACK);
    list.push(DisplayItem::FillRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        paint: Paint::solid(Rgba::new(0, 0, 255, 255)),
    });
    let fill = item(layer(INVERT_BACKDROP, ShaderRole::Fill), 10.0, 10.0);
    list.push(DisplayItem::ShaderBackdrop { item: Box::new(fill.clone()) });
    list.push(DisplayItem::FillRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        paint: Paint::solid(Rgba::new(255, 0, 0, 255)),
    });
    list.push(DisplayItem::ShaderFill { item: Box::new(fill), radii: Radii::uniform(0.0) });
    let out = paint(&mut painter, &list).expect("paints");
    assert!(near(pixel(&out, 10, 5, 5), [255, 255, 0, 255], 2), "{:?}", pixel(&out, 10, 5, 5));
}

#[test]
fn a_screen_program_starts_from_the_scene_background() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let white = Rgba::new(255, 255, 255, 255);
    let mut list = list(10, 10, white);
    let mut screen = item(layer(INVERT_CONTENT, ShaderRole::Screen), 10.0, 10.0);
    screen.clear = white;
    list.push(DisplayItem::SaveLayerShader { item: Box::new(screen) });
    list.push(DisplayItem::RestoreLayer);
    let out = paint(&mut painter, &list).expect("paints");
    assert!(near(pixel(&out, 10, 5, 5), [0, 0, 0, 255], 2), "{:?}", pixel(&out, 10, 5, 5));
}

#[test]
fn a_failed_paint_leaves_no_clip_for_the_next_list() {
    let mut painter = Painter::new();
    let mut failing = list(8, 8, Rgba::BLACK);
    failing.push(DisplayItem::Save);
    failing.push(DisplayItem::ClipRect(Rect::new(0.0, 0.0, 1.0, 1.0)));
    failing.push(DisplayItem::ShaderFill {
        item: Box::new(item(layer(RED, ShaderRole::Fill), 8.0, 8.0)),
        radii: Radii::uniform(0.0),
    });
    assert!(paint(&mut painter, &failing).is_err());
    let mut plain = list(8, 8, Rgba::BLACK);
    plain.push(DisplayItem::FillRect {
        rect: Rect::new(0.0, 0.0, 8.0, 8.0),
        paint: Paint::solid(Rgba::new(255, 0, 0, 255)),
    });
    let out = paint(&mut painter, &plain).expect("paints");
    assert_eq!(pixel(&out, 8, 7, 7), [255, 0, 0, 255]);
    assert_eq!(pixel(&out, 8, 4, 4), [255, 0, 0, 255]);
}

#[test]
fn an_effect_is_drawn_at_pixel_ratio_two() {
    let Some(gpu) = gpu() else { return };
    let mut painter = painter(&gpu);
    let mut effect = item(layer(INVERT_CONTENT, ShaderRole::Effect), 10.0, 10.0);
    effect.scale = 2.0;
    let mut list = DisplayList::new(Size { width: 20.0, height: 20.0 }, 2.0, Rgba::BLACK);
    list.push(DisplayItem::SaveLayerShader { item: Box::new(effect) });
    list.push(DisplayItem::FillRect {
        rect: Rect::new(0.0, 0.0, 20.0, 20.0),
        paint: Paint::solid(Rgba::new(255, 0, 0, 255)),
    });
    list.push(DisplayItem::RestoreLayer);
    let out = paint(&mut painter, &list).expect("paints");
    assert!(near(pixel(&out, 20, 10, 10), [0, 255, 255, 255], 2), "{:?}", pixel(&out, 20, 10, 10));
    assert!(near(pixel(&out, 20, 1, 18), [0, 255, 255, 255], 2), "{:?}", pixel(&out, 20, 1, 18));
}

#[test]
fn an_error_another_thread_raises_on_the_shared_device_does_not_fail_a_shader_frame() {
    let Some(gpu) = gpu() else { return };
    let shared = nsh_render::SharedGpuContext::get().expect("the shared device");
    std::thread::scope(|scope| {
        scope.spawn(|| {
            drop(shared.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some("an invalid buffer"),
                size: 4,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::UNIFORM,
                mapped_at_creation: false,
            }));
        });
    });
    let mut painter = painter(&gpu);
    let mut list = list(8, 8, Rgba::BLACK);
    list.push(DisplayItem::ShaderFill {
        item: Box::new(item(layer(RED, ShaderRole::Fill), 8.0, 8.0)),
        radii: Radii::uniform(0.0),
    });
    let out = paint(&mut painter, &list).expect("the other thread's error is not this frame's");
    assert_eq!(pixel(&out, 8, 4, 4), [255, 0, 0, 255]);
}
