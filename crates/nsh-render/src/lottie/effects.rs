use std::array;

use serde_json::Value;
use skia_safe::{
    BlendMode, Color4f, ColorFilter, ImageFilter, Paint as SkPaint, Point, Rect, RuntimeEffect, TileMode,
    color_filters, image_filters, runtime_effect::RuntimeShaderBuilder, shaders,
};

use super::{
    eval::{Cx, unit},
    geometry::{Mat, mat_mul, mat_rotation, mat_scaling, mat_skew, mat_translation},
    json::{Object, integer_of, name_of, rec_of},
    paint::{Blend, FillStyle, NORMAL, Ramp, apply_style, color_filter_from, override_color},
    value::{VecProp, prop_or},
};

const BLUR_SIGMA: f64 = 0.3;
const SHADOW_SIGMA: f64 = 0.25;
const DEFAULT_GLOW_RANGE: f64 = 50.0;
const OUTLINE_EDGE_PIXELS: f32 = 0.6;
const OUTLINE_RINGS: f32 = 12.0;

const TONES_SKSL: &str = "uniform float4 dark; uniform float4 middle; uniform float4 light; uniform float amount;
half4 main(half4 c) {
    float a = max(float(c.a), 0.0001);
    float3 rgb = clamp(float3(c.rgb) / a, 0, 1);
    float3 linear = mix(rgb / 12.92, pow((rgb + 0.055) / 1.055, float3(2.4)), step(0.04045, rgb));
    float mean = dot(linear, float3(1.0 / 3.0));
    float shade = mean <= 0.0031308 ? mean * 12.92 : 1.055 * pow(mean, 1.0 / 2.4) - 0.055;
    float3 tone = shade < 0.5 ? mix(dark.rgb, middle.rgb, shade * 2) : mix(middle.rgb, light.rgb, shade * 2 - 1);
    return half4(half3(mix(rgb, tone, amount) * c.a), c.a);
}";
const COVERAGE_IN_COLOR_SKSL: &str = "uniform float4 color; uniform float4 curve;
half4 main(half4 c) {
    float coverage = clamp(mix(float(c.a), 1 - float(c.a), curve.x) * curve.y, 0, 1);
    return half4(color * (coverage * curve.z));
}";
const OUTLINE_SKSL: &str = "uniform shader content; uniform float2 radius; uniform float rings;
half4 main(float2 at) {
    float reached = content.eval(at).a;
    for (int ring = 1; ring <= 12; ring++) {
        if (float(ring) > rings) { break; }
        for (int turn = 0; turn < 40; turn++) {
            float angle = float(turn) * 0.15707963;
            float2 step = float2(cos(angle), sin(angle)) * radius * (float(ring) / rings);
            reached = max(reached, float(content.eval(at + step).a));
        }
    }
    return half4(half(reached));
}";

#[derive(Clone)]
pub(super) struct Levels([VecProp; 5]);

#[derive(Clone)]
pub(super) enum Effect {
    Tint { black: VecProp, white: VecProp, amount: VecProp },
    Fill { color: VecProp, opacity: VecProp },
    Stroke(Box<StrokeEffect>),
    Tritone { light: VecProp, middle: VecProp, dark: VecProp, original: VecProp },
    Levels { all: Box<Levels>, channels: Vec<(usize, Levels)> },
    Shadow { color: VecProp, opacity: VecProp, direction: VecProp, distance: VecProp, softness: VecProp, only: VecProp },
    Blur { amount: VecProp, axes: VecProp, repeat_edges: VecProp },
    Matte { layer: VecProp, channel: VecProp, invert: VecProp },
    Transform(Box<TransformEffect>),
}

#[derive(Clone)]
pub(super) struct StrokeEffect {
    path: VecProp,
    all_paths: VecProp,
    color: VecProp,
    brush: VecProp,
    opacity: VecProp,
    start: VecProp,
    end: VecProp,
    spacing: VecProp,
    style: VecProp,
}

#[derive(Clone)]
pub(super) struct TransformEffect {
    anchor: VecProp,
    position: VecProp,
    uniform: VecProp,
    scale_height: VecProp,
    scale_width: VecProp,
    skew: VecProp,
    skew_axis: VecProp,
    rotation: VecProp,
    opacity: VecProp,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MatteChannel {
    Alpha,
    Luma,
}

pub(super) enum Step {
    Filter(ImageFilter),
    Place(Mat, f64),
    Matte { layer: f64, channel: MatteChannel, invert: bool },
    Stroke(StrokePlan),
    Nothing,
}

pub(super) struct StrokePlan {
    pub(super) mask: Option<usize>,
    pub(super) color: [f32; 4],
    pub(super) width: f64,
    pub(super) opacity: f64,
    pub(super) start: f64,
    pub(super) end: f64,
    pub(super) spacing: f64,
    pub(super) reveal: bool,
    pub(super) keep_original: bool,
}

struct Parameters<'a> {
    list: &'a [Value],
    where_: &'a str,
}

impl Parameters<'_> {
    fn at(&self, index: usize, fallback: &[f64]) -> Result<VecProp, String> {
        let empty = Object::new();
        let holder = self.list.get(index).and_then(Value::as_object).unwrap_or(&empty);
        prop_or(holder, "v", &format!("{} parameter {}", self.where_, index + 1), fallback)
    }

    fn levels(&self, first: usize) -> Result<Levels, String> {
        let [a, b, c, d, e] = array::from_fn(|index| self.at(first + index, &[[0.0, 1.0, 1.0, 0.0, 1.0][index]]));
        Ok(Levels([a?, b?, c?, d?, e?]))
    }
}

fn is_expression_control(raw: &Object, parameters: &[Value]) -> bool {
    match raw.get("mn").and_then(Value::as_str) {
        Some(name) => name.starts_with("Pseudo/") || (name.starts_with("ADBE ") && name.ends_with(" Control")),
        None => parameters.len() <= 1,
    }
}

pub(super) fn effects_of(raw: &Object, where_: &str) -> Result<Vec<Effect>, String> {
    let mut effects = Vec::new();
    for entry in raw.get("ef").and_then(Value::as_array).into_iter().flatten() {
        let effect = rec_of(entry, &format!("{where_} effect"))?;
        if effect.get("en").and_then(Value::as_f64) == Some(0.0) {
            continue;
        }
        let name = name_of(effect, "effect");
        let label = format!("{where_} effect {name:?}");
        let ty = integer_of(effect.get("ty"), &format!("{label} type"), 5)?;
        let list = effect.get("ef").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let values = Parameters { list, where_: &label };
        let color = |index: usize| values.at(index, &[0.0, 0.0, 0.0, 1.0]);
        let number = |index: usize, fallback: f64| values.at(index, &[fallback]);
        let match_name = effect.get("mn").and_then(Value::as_str).unwrap_or("");
        effects.push(match ty {
            _ if match_name == "ADBE Easy Levels2" => {
                let channel = number(0, 1.0)?;
                let levels = values.levels(2)?;
                let picked = channel.values().next().and_then(|value| value.first()).copied().unwrap_or(1.0);
                match picked as i64 {
                    1 => Effect::Levels { all: Box::new(levels), channels: Vec::new() },
                    index @ 2..=5 => Effect::Levels {
                        all: Box::new(Parameters { list: &[], where_: &label }.levels(0)?),
                        channels: vec![(index as usize - 2, levels)],
                    },
                    other => return Err(format!("Lottie: {label} works on channel {other}, which is not supported")),
                }
            }
            5 if is_expression_control(effect, list) => continue,
            20 => Effect::Tint { black: color(0)?, white: values.at(1, &[1.0; 4])?, amount: number(2, 100.0)? },
            21 => Effect::Fill { color: color(2)?, opacity: number(6, 1.0)? },
            22 => Effect::Stroke(Box::new(StrokeEffect {
                path: number(0, 1.0)?,
                all_paths: number(1, 0.0)?,
                color: color(3)?,
                brush: number(4, 2.0)?,
                opacity: number(6, 1.0)?,
                start: number(7, 0.0)?,
                end: number(8, 100.0)?,
                spacing: number(9, 15.0)?,
                style: number(10, 1.0)?,
            })),
            23 => Effect::Tritone {
                light: values.at(0, &[1.0; 4])?,
                middle: values.at(1, &[0.5; 4])?,
                dark: color(2)?,
                original: number(3, 0.0)?,
            },
            24 => Effect::Levels {
                all: Box::new(values.levels(3)?),
                channels: (0..4)
                    .map(|index| Ok((index, values.levels(10 + index * 7)?)))
                    .collect::<Result<_, String>>()?,
            },
            25 => Effect::Shadow {
                color: color(0)?,
                opacity: number(1, 127.5)?,
                direction: number(2, 135.0)?,
                distance: number(3, 5.0)?,
                softness: number(4, 0.0)?,
                only: number(5, 0.0)?,
            },
            28 => Effect::Matte { layer: number(0, 0.0)?, channel: number(1, 4.0)?, invert: number(2, 0.0)? },
            29 => Effect::Blur { amount: number(0, 0.0)?, axes: number(1, 1.0)?, repeat_edges: number(2, 0.0)? },
            35 => Effect::Transform(Box::new(TransformEffect {
                anchor: values.at(0, &[0.0, 0.0])?,
                position: values.at(1, &[0.0, 0.0])?,
                uniform: number(2, 1.0)?,
                scale_height: number(3, 100.0)?,
                scale_width: number(4, 100.0)?,
                skew: number(5, 0.0)?,
                skew_axis: number(6, 0.0)?,
                rotation: number(7, 0.0)?,
                opacity: number(8, 100.0)?,
            })),
            _ => return Err(format!("Lottie {where_}: effect {name:?} is not supported")),
        });
    }
    Ok(effects)
}

fn tones_filter(uniforms: &[f32; 13]) -> ColorFilter {
    thread_local! {
        static EFFECT: RuntimeEffect =
            RuntimeEffect::make_for_color_filter(TONES_SKSL, None).expect("the tones colour filter compiles");
    }
    EFFECT.with(|effect| color_filter_from(effect, uniforms))
}

fn coverage_in_color_filter(uniforms: &[f32; 8]) -> ColorFilter {
    thread_local! {
        static EFFECT: RuntimeEffect = RuntimeEffect::make_for_color_filter(COVERAGE_IN_COLOR_SKSL, None)
            .expect("the coverage colour filter compiles");
    }
    EFFECT.with(|effect| color_filter_from(effect, uniforms))
}

fn outline_effect() -> RuntimeEffect {
    thread_local! {
        static EFFECT: RuntimeEffect =
            RuntimeEffect::make_for_shader(OUTLINE_SKSL, None).expect("the outline shader compiles");
    }
    EFFECT.with(RuntimeEffect::clone)
}

fn tones(dark: &[f64], middle: &[f64], light: &[f64], amount: f64) -> ColorFilter {
    let channel = |rgb: &[f64], index: usize| rgb.get(index).copied().unwrap_or(1.0) as f32;
    let uniforms = [
        channel(dark, 0),
        channel(dark, 1),
        channel(dark, 2),
        channel(dark, 3),
        channel(middle, 0),
        channel(middle, 1),
        channel(middle, 2),
        channel(middle, 3),
        channel(light, 0),
        channel(light, 1),
        channel(light, 2),
        channel(light, 3),
        amount as f32,
    ];
    tones_filter(&uniforms)
}

fn level_table(values: [f64; 5]) -> [u8; 256] {
    let [in_black, in_white, gamma, out_black, out_white] = values;
    let (low, high) = (in_black.min(in_white), in_black.max(in_white));
    array::from_fn(|index| {
        let level = index as f64 / 255.0;
        let mapped = if level <= low || level >= high {
            if (level <= low) == (in_white >= in_black) { out_black } else { out_white }
        } else {
            let share = (level - in_black) / (in_white - in_black);
            out_black + (out_white - out_black) * share.powf(gamma.max(1.0e-6).recip())
        };
        (unit(mapped) * 255.0).round() as u8
    })
}

fn direction(degrees: f64, distance: f64) -> Point {
    let (sin, cos) = (degrees - 90.0).to_radians().sin_cos();
    Point::new((distance * cos) as f32, (distance * sin) as f32)
}

fn color4f([r, g, b, _]: [f32; 4], alpha: f64) -> Color4f {
    Color4f::new(r, g, b, unit(alpha) as f32)
}

impl Effect {
    pub(super) fn at(&self, cx: &Cx<'_>, time: f64, bounds: Option<Rect>) -> Step {
        let color = |prop: &VecProp| override_color(&cx.vec(prop, time), cx.colors);
        let tone = |prop: &VecProp| color(prop).map(f64::from);
        let filter = |filter: ColorFilter| image_filters::color_filter(filter, None, None);
        let built = match self {
            Self::Tint { black, white, amount } => {
                let (black, white) = (tone(black), tone(white));
                let middle: [f64; 4] = array::from_fn(|index| (black[index] + white[index]) / 2.0);
                filter(tones(&black, &middle, &white, cx.ratio(amount, time)))
            }
            Self::Tritone { light, middle, dark, original } => {
                filter(tones(&tone(dark), &tone(middle), &tone(light), 1.0 - cx.ratio(original, time)))
            }
            Self::Fill { color: fill, opacity } => {
                let uniforms = in_color(color(fill), cx.num(opacity, time), [0.0, 1.0]);
                filter(coverage_in_color_filter(&uniforms))
            }
            Self::Levels { all, channels } => {
                let table = |levels: &Levels| level_table(levels.0.each_ref().map(|prop| cx.num(prop, time)));
                let composite = table(all);
                let identity: [u8; 256] = array::from_fn(|index| index as u8);
                let mut tables = [identity; 4];
                for (channel, levels) in channels {
                    tables[*channel] = table(levels);
                }
                for table in &mut tables[..3] {
                    *table = table.map(|level| composite[usize::from(level)]);
                }
                let [r, g, b, a] = &tables;
                color_filters::table_argb(Some(a), Some(r), Some(g), Some(b)).and_then(filter)
            }
            Self::Shadow { color: shade, opacity, direction: angle, distance, softness, only } => {
                let offset = direction(cx.num(angle, time), cx.num(distance, time));
                let sigma = (cx.num(softness, time) * SHADOW_SIGMA).max(0.0) as f32;
                let shade = color4f(color(shade), cx.num(opacity, time) / 255.0);
                if cx.num(only, time) == 1.0 {
                    image_filters::drop_shadow_only(offset, (sigma, sigma), shade, None, None, None)
                } else {
                    image_filters::drop_shadow(offset, (sigma, sigma), shade, None, None, None)
                }
            }
            Self::Blur { amount, axes, repeat_edges } => {
                let sigma = (cx.num(amount, time) * BLUR_SIGMA).max(0.0) as f32;
                let sigmas = match cx.num(axes, time) as i64 {
                    2 => (sigma, 0.0),
                    3 => (0.0, sigma),
                    _ => (sigma, sigma),
                };
                if sigma <= 0.0 {
                    return Step::Nothing;
                }
                match bounds.filter(|_| cx.num(repeat_edges, time) == 1.0) {
                    Some(bounds) => image_filters::crop(bounds, TileMode::Clamp, None)
                        .and_then(|edges| image_filters::blur(sigmas, TileMode::Decal, edges, None))
                        .and_then(|blurred| image_filters::crop(bounds, TileMode::Decal, blurred)),
                    None => image_filters::blur(sigmas, TileMode::Decal, None, None),
                }
            }
            Self::Matte { layer, channel, invert } => {
                let layer = cx.num(layer, time);
                if layer <= 0.0 {
                    return Step::Nothing;
                }
                return Step::Matte {
                    layer,
                    channel: match cx.num(channel, time) as i64 {
                        4 => MatteChannel::Alpha,
                        5 => MatteChannel::Luma,
                        other => {
                            cx.fail(format!(
                                "Lottie: a Set Matte effect reads channel {other}, which is not supported"
                            ));
                            return Step::Nothing;
                        }
                    },
                    invert: cx.num(invert, time) == 1.0,
                };
            }
            Self::Transform(effect) => {
                let (matrix, alpha) = effect.at(cx, time);
                return Step::Place(matrix, alpha);
            }
            Self::Stroke(effect) => {
                let style = cx.num(&effect.style, time) as i64;
                let (start, end) = (cx.ratio(&effect.start, time), cx.ratio(&effect.end, time));
                return Step::Stroke(StrokePlan {
                    mask: (cx.num(&effect.all_paths, time) != 1.0)
                        .then(|| (cx.num(&effect.path, time).max(1.0) as usize) - 1),
                    color: color(&effect.color),
                    width: cx.num(&effect.brush, time) * 2.0,
                    opacity: unit(cx.num(&effect.opacity, time)),
                    start: start.min(end),
                    end: start.max(end),
                    spacing: cx.num(&effect.spacing, time).max(0.0) / 100.0,
                    reveal: style == 3,
                    keep_original: style != 2,
                });
            }
        };
        built.map_or(Step::Nothing, Step::Filter)
    }
}

impl TransformEffect {
    fn at(&self, cx: &Cx<'_>, time: f64) -> (Mat, f64) {
        let [ax, ay] = cx.pair(&self.anchor, time);
        let [px, py] = cx.pair(&self.position, time);
        let height = cx.num(&self.scale_height, time) / 100.0;
        let width = if cx.num(&self.uniform, time) == 1.0 { height } else { cx.num(&self.scale_width, time) / 100.0 };
        let scale = mat_mul(&mat_scaling(width, height), &mat_translation(-ax, -ay));
        let skew = mat_skew(cx.num(&self.skew, time), cx.num(&self.skew_axis, time));
        let turn = mat_rotation(cx.num(&self.rotation, time).to_radians());
        let matrix = mat_mul(&mat_translation(px, py), &mat_mul(&turn, &mat_mul(&skew, &scale)));
        (matrix, cx.ratio(&self.opacity, time))
    }
}

fn in_color(rgb: [f32; 4], opacity: f64, [invert, gain]: [f32; 2]) -> [f32; 8] {
    [rgb[0], rgb[1], rgb[2], 1.0, invert, gain, unit(opacity) as f32, 0.0]
}

#[derive(Clone)]
struct Overlay {
    ramp: Ramp,
    radial: bool,
    reverse: bool,
    scale: VecProp,
    offset: VecProp,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BevelEdge {
    Outer,
    Inner,
    Emboss,
}

#[derive(Clone)]
struct Bevel {
    edge: BevelEdge,
    lit: bool,
    down: bool,
    altitude: VecProp,
    depth: VecProp,
    soften: VecProp,
}

#[derive(Clone)]
enum StyleKind {
    Outline,
    DropShadow,
    InnerShadow,
    OuterGlow,
    InnerGlow { from_center: bool },
    ColorOverlay,
    GradientOverlay(Box<Overlay>),
    Satin { invert: bool },
    Bevel(Box<Bevel>),
}

#[derive(Clone)]
pub(super) struct Style {
    kind: StyleKind,
    blend: Blend,
    color: VecProp,
    opacity: VecProp,
    angle: VecProp,
    distance: VecProp,
    size: VecProp,
    choke: VecProp,
}

pub(super) fn styles_of(raw: &Object, where_: &str) -> Result<Vec<Style>, String> {
    let mut styles = Vec::new();
    for entry in raw.get("sy").and_then(Value::as_array).into_iter().flatten() {
        let style = rec_of(entry, &format!("{where_} layer style"))?;
        let name = name_of(style, "layer style");
        let label = format!("{where_} layer style {name:?}");
        let refuse = |what: &str| Err(format!("Lottie {where_}: layer style {name:?}{what} is not supported"));
        let kind = match integer_of(style.get("ty"), &format!("{label} type"), -1)? {
            0 => StyleKind::Outline,
            1 => StyleKind::DropShadow,
            2 => StyleKind::InnerShadow,
            3 => StyleKind::OuterGlow,
            4 => {
                let source = integer_of(style.get("sr"), &format!("{label} source"), 1)?;
                StyleKind::InnerGlow { from_center: source == 2 }
            }
            5 => {
                let edge = match choice(style, "bs", &label, 2)? {
                    1 => BevelEdge::Outer,
                    2 => BevelEdge::Inner,
                    3 => BevelEdge::Emboss,
                    _ => return refuse(" with a pillow or stroke emboss"),
                };
                if choice(style, "bt", &label, 1)? != 1 {
                    return refuse(" with a chisel technique");
                }
                StyleKind::Bevel(Box::new(Bevel {
                    edge,
                    lit: true,
                    down: choice(style, "bd", &label, 1)? == 2,
                    altitude: prop_or(style, "ll", &label, &[30.0])?,
                    depth: prop_or(style, "sr", &label, &[100.0])?,
                    soften: prop_or(style, "sf", &label, &[0.0])?,
                }))
            }
            6 => StyleKind::Satin { invert: choice(style, "in", &label, 1)? != 0 },
            7 => StyleKind::ColorOverlay,
            8 => {
                let radial = match choice(style, "gt", &label, 1)? {
                    1 => false,
                    2 => true,
                    _ => return refuse(" with a gradient that is neither linear nor radial"),
                };
                if choice(style, "al", &label, 1)? == 0 {
                    return refuse(" with align with layer off");
                }
                StyleKind::GradientOverlay(Box::new(Overlay {
                    ramp: Ramp::parse(style.get("gf"), &label)?,
                    radial,
                    reverse: choice(style, "re", &label, 0)? != 0,
                    scale: prop_or(style, "s", &label, &[100.0])?,
                    offset: prop_or(style, "of", &label, &[0.0, 0.0])?,
                }))
            }
            _ => return refuse(""),
        };
        let noise = prop_or(style, "no", &label, &[0.0])?;
        if noise.expression.is_some() || noise.values().flatten().any(|value| *value != 0.0) {
            return refuse(" with noise");
        }
        let is_glow = matches!(kind, StyleKind::OuterGlow | StyleKind::InnerGlow { .. });
        let range = prop_or(style, "r", &label, &[DEFAULT_GLOW_RANGE])?;
        if is_glow && (range.expression.is_some() || range.values().flatten().any(|value| *value != DEFAULT_GLOW_RANGE))
        {
            return refuse(" with a changed range");
        }
        let mut push = |kind: StyleKind, [mode, color, opacity]: [&str; 3], fallback: (Blend, [f64; 4], f64)| {
            styles.push(Style {
                kind,
                blend: blend_at(style, mode, &label, fallback.0)?,
                color: prop_or(style, color, &label, &fallback.1)?,
                opacity: prop_or(style, opacity, &label, &[fallback.2])?,
                angle: prop_or(style, "a", &label, &[120.0])?,
                distance: prop_or(style, "d", &label, &[0.0])?,
                size: prop_or(style, "s", &label, &[0.0])?,
                choke: prop_or(style, "ch", &label, &[0.0])?,
            });
            Ok::<_, String>(())
        };
        const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
        match kind {
            StyleKind::Bevel(bevel) => {
                let shade = Bevel { lit: false, ..(*bevel).clone() };
                let screen = Blend::Mode(BlendMode::Screen);
                push(StyleKind::Bevel(bevel), ["hm", "hc", "ho"], (screen, [1.0; 4], 75.0))?;
                let multiply = Blend::Mode(BlendMode::Multiply);
                push(StyleKind::Bevel(Box::new(shade)), ["sm", "sc", "so"], (multiply, BLACK, 75.0))?;
            }
            kind @ StyleKind::Satin { .. } => {
                push(kind, ["bm", "c", "o"], (Blend::Mode(BlendMode::Multiply), BLACK, 100.0))?;
            }
            kind => push(kind, ["bm", "c", "o"], (NORMAL, BLACK, 100.0))?,
        }
    }
    Ok(styles)
}

fn blend_at(style: &Object, key: &str, where_: &str, fallback: Blend) -> Result<Blend, String> {
    match style.get(key) {
        None => Ok(fallback),
        Some(Value::Object(mode)) => Blend::parse(mode.get("k"), where_),
        mode => Blend::parse(mode, where_),
    }
}

fn choice(style: &Object, key: &str, where_: &str, fallback: i64) -> Result<i64, String> {
    let prop = prop_or(style, key, where_, &[fallback as f64])?;
    Ok(prop.values().next().and_then(|value| value.first()).map_or(fallback, |value| *value as i64))
}

impl Style {
    pub(super) fn is_below(&self) -> bool {
        matches!(&self.kind, StyleKind::DropShadow | StyleKind::OuterGlow | StyleKind::Outline)
    }

    pub(super) fn blend(&self) -> Blend {
        self.blend
    }

    pub(super) fn at(&self, cx: &Cx<'_>, time: f64, pixel: f32, bounds: Rect) -> Option<ImageFilter> {
        let color = override_color(&cx.vec(&self.color, time), cx.colors);
        let opacity = cx.ratio(&self.opacity, time);
        let size = cx.num(&self.size, time).max(0.0);
        let sigma = (size * BLUR_SIGMA) as f32;
        let choke = cx.ratio(&self.choke, time);
        let gain = if choke >= 1.0 { 1.0e4 } else { (1.0 - choke.powf(0.2)).recip() as f32 };
        let radians = cx.num(&self.angle, time).to_radians();
        let distance = cx.num(&self.distance, time);
        let offset = Point::new((-distance * radians.cos()) as f32, (distance * radians.sin()) as f32);
        let paint = |invert: f32, gain: f32| coverage_in_color_filter(&in_color(color, opacity, [invert, gain]));
        let inside = |shade: Option<ImageFilter>| image_filters::blend(BlendMode::DstIn, shade?, None, None);
        let blurred = if sigma > 0.0 { image_filters::blur((sigma, sigma), TileMode::Decal, None, None) } else { None };
        let soft = |offset: Point| image_filters::offset(offset, blurred.clone(), None);
        let less = |more: Option<ImageFilter>, less: Option<ImageFilter>| {
            image_filters::arithmetic(0.0, 1.0, -1.0, 0.0, true, less?, more?, None)
        };
        match &self.kind {
            StyleKind::GradientOverlay(overlay) => inside(image_filters::shader(
                overlay.shader(cx, time, bounds, cx.num(&self.angle, time), opacity),
                None,
            )),
            StyleKind::Satin { invert } => {
                let back = Point::new(-offset.x, -offset.y);
                let forward = soft(offset)?;
                let backward = soft(back)?;
                let apart = image_filters::blend(
                    BlendMode::Plus,
                    less(Some(forward.clone()), Some(backward.clone()))?,
                    less(Some(backward), Some(forward))?,
                    None,
                );
                let invert = if *invert { 1.0 } else { 0.0 };
                inside(image_filters::color_filter(paint(invert, 1.0), apart?, None))
            }
            StyleKind::Bevel(bevel) => {
                let half = size / 2.0;
                let toward = Point::new((half * radians.cos()) as f32, (-half * radians.sin()) as f32);
                let near = soft(toward);
                let far = soft(Point::new(-toward.x, -toward.y));
                let mut shade = if bevel.lit != bevel.down { less(near, far) } else { less(far, near) }?;
                let soften = (cx.num(&bevel.soften, time).max(0.0) * BLUR_SIGMA) as f32;
                if soften > 0.0 {
                    shade = image_filters::blur((soften, soften), TileMode::Decal, shade, None)?;
                }
                let altitude = cx.num(&bevel.altitude, time).to_radians().cos() / 30.0_f64.to_radians().cos();
                let gain = (cx.ratio(&bevel.depth, time) * altitude) as f32;
                let shade = image_filters::color_filter(paint(0.0, gain), shade, None)?;
                match bevel.edge {
                    BevelEdge::Inner => inside(Some(shade)),
                    BevelEdge::Outer => image_filters::blend(BlendMode::DstOut, shade, None, None),
                    BevelEdge::Emboss => Some(shade),
                }
            }
            StyleKind::ColorOverlay => image_filters::color_filter(paint(0.0, 1.0), None, None),
            StyleKind::DropShadow => image_filters::color_filter(paint(0.0, gain), soft(offset)?, None),
            StyleKind::OuterGlow => image_filters::color_filter(paint(0.0, gain), soft(Point::default())?, None),
            StyleKind::InnerShadow => inside(image_filters::color_filter(paint(1.0, gain), soft(offset)?, None)),
            StyleKind::InnerGlow { from_center } => {
                let invert = if *from_center { 0.0 } else { 1.0 };
                inside(image_filters::color_filter(paint(invert, gain), soft(Point::default())?, None))
            }
            StyleKind::Outline if size <= 0.0 => None,
            StyleKind::Outline => {
                let mut builder = RuntimeShaderBuilder::new(outline_effect());
                let radius = size as f32;
                let rings = (radius / pixel).ceil().clamp(1.0, OUTLINE_RINGS);
                builder.set_uniform_float("radius", &[radius, radius]).expect("the outline shader has a radius");
                builder.set_uniform_float("rings", &[rings]).expect("the outline shader has rings");
                let grown = image_filters::runtime_shader_with_options(&builder, radius, "content", None, false)?;
                let edge = pixel * OUTLINE_EDGE_PIXELS;
                let smooth = image_filters::blur((edge, edge), TileMode::Decal, grown, None)?;
                image_filters::color_filter(paint(0.0, 1.0), smooth, None)
            }
        }
    }
}

impl Overlay {
    fn shader(&self, cx: &Cx<'_>, time: f64, bounds: Rect, degrees: f64, opacity: f64) -> skia_safe::Shader {
        let (width, height) = (f64::from(bounds.width()), f64::from(bounds.height()));
        let (sin, cos) = degrees.to_radians().sin_cos();
        let [x, y] = cx.pair(&self.offset, time);
        let center =
            [f64::from(bounds.center_x()) + width * x / 100.0, f64::from(bounds.center_y()) + height * y / 100.0];
        let half = ((width * cos).abs() + (height * sin).abs()) / 2.0 * cx.ratio(&self.scale, time);
        let along = |share: f64| [center[0] + cos * half * share, center[1] - sin * half * share];
        let mut stops = self.ramp.at(cx, time);
        if self.reverse {
            stops.reverse();
            stops.iter_mut().for_each(|(offset, _)| *offset = 1.0 - *offset);
        }
        stops.iter_mut().for_each(|(_, color)| color[3] *= unit(opacity) as f32);
        let from = if self.radial { center } else { along(-1.0) };
        let highlight = self.radial.then_some(center);
        let mut paint = SkPaint::default();
        apply_style(&mut paint, &FillStyle::Gradient { from, to: along(1.0), highlight, stops }, 1.0);
        paint.shader().unwrap_or_else(|| shaders::color(paint.color()))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parse(effect: Value) -> Result<Vec<Effect>, String> {
        effects_of(json!({"ef": [effect]}).as_object().unwrap(), "layer \"Card\"")
    }

    #[test]
    fn expression_controls_draw_nothing_and_unknown_effects_are_refused() {
        let slider = json!({"ty": 5, "nm": "Speed", "mn": "ADBE Slider Control", "ef": [{"ty": 0, "v": {"k": 4}}]});
        assert!(parse(slider).unwrap().is_empty());
        let swirl = json!({"ty": 5, "nm": "Swirl", "mn": "CC Vector Blur", "ef": []});
        let error = parse(swirl).err().unwrap();
        assert!(error.contains("Swirl") && error.contains("Card") && error.contains("not supported"), "{error}");
        assert!(parse(json!({"ty": 27, "nm": "Bend"})).err().unwrap().contains("Bend"));
        assert!(parse(json!({"ty": 27, "nm": "Bend", "en": 0})).unwrap().is_empty());
    }

    #[test]
    fn levels_follow_the_input_and_output_range() {
        let table = level_table([0.25, 0.75, 1.0, 0.0, 1.0]);
        assert_eq!((table[0], table[60], table[128], table[200]), (0, 0, 129, 255));
        let inverted = level_table([0.0, 1.0, 1.0, 1.0, 0.0]);
        assert_eq!((inverted[0], inverted[255]), (255, 0));
        let bright = level_table([0.0, 1.0, 2.0, 0.0, 1.0]);
        assert_eq!(bright[64], 128);
    }

    #[test]
    fn styles_that_cannot_be_drawn_are_refused_by_name() {
        let parse = |style: Value| styles_of(json!({"sy": [style]}).as_object().unwrap(), "layer \"Card\"");
        let error = parse(json!({"ty": 5, "nm": "Bevel and Emboss", "bs": 4})).err().unwrap();
        assert!(error.contains("Bevel and Emboss") && error.contains("Card"), "{error}");
        for (style, why) in [
            (json!({"ty": 5, "nm": "Edge", "bt": {"k": 2}}), "chisel"),
            (json!({"ty": 8, "nm": "Fade", "gt": {"k": 3}}), "linear nor radial"),
            (json!({"ty": 8, "nm": "Fade", "al": {"k": 0}}), "align with layer"),
        ] {
            let error = parse(style).err().unwrap();
            assert!(error.contains(why) && error.contains("Card"), "{error}");
        }
        let noisy = parse(json!({"ty": 1, "nm": "Shade", "no": {"a": 0, "k": 20}})).err().unwrap();
        assert!(noisy.contains("noise"), "{noisy}");
        assert_eq!(parse(json!({"ty": 7, "nm": "Tone", "c": {"k": [1, 0, 0, 1]}})).unwrap().len(), 1);
    }

    #[test]
    fn cached_runtime_effects_compile_and_reuse() {
        let _ = tones(&[0.0, 0.0, 0.0, 1.0], &[0.5, 0.5, 0.5, 1.0], &[1.0, 1.0, 1.0, 1.0], 0.5);
        let _ = coverage_in_color_filter(&in_color([1.0, 0.2, 0.1, 1.0], 0.8, [0.0, 1.0]));
        let first = outline_effect();
        let second = outline_effect();
        assert_eq!(first.uniform_size(), second.uniform_size());
    }
}
