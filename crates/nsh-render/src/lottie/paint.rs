use std::{cell::RefCell, collections::BTreeMap};

use serde_json::Value;
use skia_safe::{
    BlendMode, Blender, Color4f, ColorFilter, Data, Paint as SkPaint, PathEffect, Point, RuntimeEffect, TileMode,
    gradient::{Colors as GradientColors, Gradient, Interpolation, shaders},
};

use super::{
    eval::{Cx, unit},
    geometry::Pt,
    json::{Object, integer_of, number_of, rec_of},
    value::{VecProp, prop_of, prop_or},
};

const MAX_GRADIENT_STOPS: usize = 1000;
const MAX_HIGHLIGHT: f64 = 0.99;

const LUMA_SKSL: &str = "half4 main(half4 c) { return half4(dot(c.rgb, half3(0.2126, 0.7152, 0.0722))); }";
const HARD_MIX_SKSL: &str = "half4 main(half4 s, half4 d) {
    half3 mixed = step(half3(0.999), s.rgb / max(s.a, 0.0001) + d.rgb / max(d.a, 0.0001));
    return half4((1 - d.a) * s.rgb + (1 - s.a) * d.rgb + s.a * d.a * mixed, s.a + d.a - s.a * d.a);
}";
const LARGER_SKSL: &str = "half4 main(half4 s, half4 d) { return max(s, d); }";
const SMALLER_SKSL: &str = "half4 main(half4 s, half4 d) { return min(s, d); }";
const DIFFERENCE_SKSL: &str = "half4 main(half4 s, half4 d) { return abs(s - d); }";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Blend {
    Mode(BlendMode),
    HardMix,
    LargerCoverage,
    SmallerCoverage,
    CoverageDifference,
}

pub(super) const NORMAL: Blend = Blend::Mode(BlendMode::SrcOver);

impl Blend {
    pub(super) fn parse(value: Option<&Value>, where_: &str) -> Result<Self, String> {
        let number = number_of(value, &format!("{where_} blend mode"), 0.0)?;
        Ok(Self::Mode(match number as i64 {
            _ if number.fract() != 0.0 => {
                return Err(format!("Lottie: {where_} blend mode {number} is not a blend mode"));
            }
            0 => BlendMode::SrcOver,
            1 => BlendMode::Multiply,
            2 => BlendMode::Screen,
            3 => BlendMode::Overlay,
            4 => BlendMode::Darken,
            5 => BlendMode::Lighten,
            6 => BlendMode::ColorDodge,
            7 => BlendMode::ColorBurn,
            8 => BlendMode::HardLight,
            9 => BlendMode::SoftLight,
            10 => BlendMode::Difference,
            11 => BlendMode::Exclusion,
            12 => BlendMode::Hue,
            13 => BlendMode::Saturation,
            14 => BlendMode::Color,
            15 => BlendMode::Luminosity,
            16 => BlendMode::Plus,
            17 => return Ok(Self::HardMix),
            _ => return Err(format!("Lottie: {where_} blend mode {number} is not supported")),
        }))
    }

    pub(super) fn apply(self, paint: &mut SkPaint) {
        let (slot, source) = match self {
            Self::Mode(mode) => {
                paint.set_blend_mode(mode);
                return;
            }
            Self::HardMix => (0, HARD_MIX_SKSL),
            Self::LargerCoverage => (1, LARGER_SKSL),
            Self::SmallerCoverage => (2, SMALLER_SKSL),
            Self::CoverageDifference => (3, DIFFERENCE_SKSL),
        };
        thread_local! {
            static BLENDERS: RefCell<[Option<Blender>; 4]> = const { RefCell::new([None, None, None, None]) };
        }
        BLENDERS.with_borrow_mut(|blenders| {
            let blender = blenders[slot].get_or_insert_with(|| {
                RuntimeEffect::make_for_blender(source, None)
                    .expect("the blender compiles")
                    .make_blender(Data::new_empty(), None)
                    .expect("the blender has no inputs")
            });
            paint.set_blender(blender.clone());
        });
    }
}

pub(super) fn color_filter_from(effect: &RuntimeEffect, uniforms: &[f32]) -> ColorFilter {
    let mut stack = [0u8; 64];
    let data = if uniforms.len() <= 16 {
        for (chunk, value) in stack.as_chunks_mut::<4>().0.iter_mut().zip(uniforms) {
            chunk.copy_from_slice(&value.to_ne_bytes());
        }
        Data::new_copy(&stack[..uniforms.len() * 4])
    } else {
        let bytes: Vec<u8> = uniforms.iter().flat_map(|value| value.to_ne_bytes()).collect();
        Data::new_copy(&bytes)
    };
    effect.make_color_filter(data, None).expect("the uniforms fit the colour filter")
}

pub(super) fn luma_filter() -> ColorFilter {
    thread_local! {
        static LUMA: ColorFilter = {
            let effect =
                RuntimeEffect::make_for_color_filter(LUMA_SKSL, None).expect("the luma colour filter compiles");
            color_filter_from(&effect, &[])
        };
    }
    LUMA.with(ColorFilter::clone)
}

#[derive(Clone)]
pub(super) enum ColorDef {
    Solid(VecProp),
    Gradient(Box<GradientDef>),
}

#[derive(Clone)]
pub(super) struct GradientDef {
    radial: bool,
    ramp: Ramp,
    start: VecProp,
    end: VecProp,
    highlight: VecProp,
    highlight_angle: VecProp,
}

impl ColorDef {
    pub(super) fn solid(raw: &Object, where_: &str) -> Result<Self, String> {
        Ok(Self::Solid(prop_or(raw, "c", where_, &[0.0, 0.0, 0.0])?))
    }

    pub(super) fn gradient(raw: &Object, where_: &str) -> Result<Self, String> {
        let ramp = Ramp::parse(raw.get("g"), where_)?;
        let radial = match integer_of(raw.get("t"), &format!("{where_} gradient type"), 1)? {
            1 => false,
            2 => true,
            other => return Err(format!("Lottie: {where_} gradient type {other} is not supported")),
        };
        Ok(Self::Gradient(Box::new(GradientDef {
            radial,
            ramp,
            start: prop_or(raw, "s", where_, &[0.0, 0.0])?,
            end: prop_or(raw, "e", where_, &[0.0, 0.0])?,
            highlight: prop_or(raw, "h", where_, &[0.0])?,
            highlight_angle: prop_or(raw, "a", where_, &[0.0])?,
        })))
    }

    pub(super) fn at(&self, cx: &Cx<'_>, time: f64) -> FillStyle {
        let gradient = match self {
            Self::Solid(rgb) => return FillStyle::Solid(override_color(&cx.vec(rgb, time), cx.colors)),
            Self::Gradient(gradient) => gradient,
        };
        let from = cx.pair(&gradient.start, time);
        let to = cx.pair(&gradient.end, time);
        let stops = gradient.ramp.at(cx, time);
        let highlight = gradient.radial.then(|| {
            let length = (to[0] - from[0]).hypot(to[1] - from[1]);
            let share = (cx.num(&gradient.highlight, time) / 100.0).clamp(-MAX_HIGHLIGHT, MAX_HIGHLIGHT);
            let angle = (to[1] - from[1]).atan2(to[0] - from[0]) + cx.num(&gradient.highlight_angle, time).to_radians();
            [from[0] + angle.cos() * share * length, from[1] + angle.sin() * share * length]
        });
        FillStyle::Gradient { from, to, highlight, stops }
    }
}

#[derive(Clone)]
pub(super) struct Ramp {
    count: usize,
    stops: VecProp,
}

impl Ramp {
    pub(super) fn parse(raw: Option<&Value>, where_: &str) -> Result<Self, String> {
        let ramp = rec_of(raw.unwrap_or(&Value::Null), &format!("{where_} gradient"))?;
        let k = ramp.get("k").ok_or_else(|| format!("Lottie: {where_} gradient has no stops"))?;
        let themed = k.get(super::overrides::STOP_COUNT).or_else(|| ramp.get("p"));
        let count = number_of(themed, &format!("{where_} gradient stops"), 0.0)?;
        if count.fract() != 0.0 || !(1.0..=MAX_GRADIENT_STOPS as f64).contains(&count) {
            return Err(format!(
                "Lottie: {where_} gradient has {count} stops, outside the limit of 1 to {MAX_GRADIENT_STOPS}"
            ));
        }
        let count = count as usize;
        let stops = prop_of(k, &format!("{where_} gradient stops"))?;
        for values in stops.values() {
            if values.len() < count * 4 {
                return Err(format!("Lottie: {where_} gradient has {count} stops but only {} values", values.len()));
            }
        }
        Ok(Self { count, stops })
    }

    pub(super) fn at(&self, cx: &Cx<'_>, time: f64) -> Vec<(f32, [f32; 4])> {
        let mut stops = gradient_stops(&cx.vec(&self.stops, time), self.count);
        for (_, color) in &mut stops {
            if let Some(replaced) = cx.colors.get(&hex_of(&color.map(f64::from))) {
                *color = [replaced[0], replaced[1], replaced[2], replaced[3] * color[3]];
            }
        }
        stops
    }
}

#[derive(Clone)]
pub(super) enum FillStyle {
    Solid([f32; 4]),
    Gradient { from: Pt, to: Pt, highlight: Option<Pt>, stops: Vec<(f32, [f32; 4])> },
}

fn hex_of(rgb: &[f64]) -> String {
    let byte = |index: usize| (unit(rgb.get(index).copied().unwrap_or(0.0)) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(0), byte(1), byte(2))
}

pub(super) fn override_color(rgb: &[f64], colors: &BTreeMap<String, [f32; 4]>) -> [f32; 4] {
    if let Some(color) = colors.get(&hex_of(rgb)) {
        return *color;
    }
    let channel = |index: usize| {
        let value = unit(rgb.get(index).copied().unwrap_or(0.0));
        ((value * 255.0).round() / 255.0) as f32
    };
    [channel(0), channel(1), channel(2), 1.0]
}

#[derive(Clone, Copy)]
enum Side {
    Before,
    After,
}

fn ramp_at<const N: usize>(ramp: &[(f64, [f64; N])], offset: f64, side: Side) -> [f64; N] {
    let index = match side {
        Side::Before => ramp.partition_point(|(at, _)| *at < offset),
        Side::After => ramp.partition_point(|(at, _)| *at <= offset),
    };
    let left = index.checked_sub(1).map(|index| &ramp[index]);
    match (left, ramp.get(index)) {
        (Some((before, from)), Some((after, to))) => {
            let share = if after > before { (offset - before) / (after - before) } else { 0.0 };
            std::array::from_fn(|channel| from[channel] + (to[channel] - from[channel]) * share)
        }
        (Some((_, value)), None) | (None, Some((_, value))) => *value,
        (None, None) => [1.0; N],
    }
}

fn ramp_of<const N: usize>(values: &[f64]) -> Vec<(f64, [f64; N])> {
    let mut reached = 0.0f64;
    values
        .chunks_exact(N + 1)
        .map(|entry| {
            reached = reached.max(unit(entry[0]));
            (reached, std::array::from_fn(|channel| unit(entry[channel + 1])))
        })
        .collect()
}

pub(super) fn gradient_stops(values: &[f64], count: usize) -> Vec<(f32, [f32; 4])> {
    let split = (count * 4).min(values.len());
    let colors = ramp_of::<3>(&values[..split]);
    let alphas = ramp_of::<1>(&values[split..]);
    let mut offsets: Vec<f64> = colors.iter().map(|(at, _)| *at).chain(alphas.iter().map(|(at, _)| *at)).collect();
    offsets.sort_by(f64::total_cmp);
    offsets.dedup();
    let mut stops = Vec::with_capacity(offsets.len());
    for offset in offsets {
        let at = |side: Side| {
            let [r, g, b] = ramp_at(&colors, offset, side);
            let [a] = ramp_at(&alphas, offset, side);
            [r as f32, g as f32, b as f32, a as f32]
        };
        let (before, after) = (at(Side::Before), at(Side::After));
        stops.push((offset as f32, before));
        if before != after {
            stops.push((offset as f32, after));
        }
    }
    stops
}

pub(super) fn apply_style(paint: &mut SkPaint, style: &FillStyle, opacity: f64) {
    let solid = |paint: &mut SkPaint, [r, g, b, a]: [f32; 4]| {
        paint.set_color4f(Color4f::new(r, g, b, a * unit(opacity) as f32), None);
    };
    let (from, to, highlight, stops) = match style {
        FillStyle::Solid(color) => return solid(paint, *color),
        FillStyle::Gradient { from, to, highlight, stops } => (from, to, highlight, stops),
    };
    let Some(last) = stops.last() else {
        return;
    };
    let point = |p: &Pt| Point::new(p[0] as f32, p[1] as f32);
    let radius = (to[0] - from[0]).hypot(to[1] - from[1]) as f32;
    if stops.len() == 1 || radius <= 0.0 {
        return solid(paint, last.1);
    }
    let colors: Vec<Color4f> = stops.iter().map(|(_, [r, g, b, a])| Color4f::new(*r, *g, *b, *a)).collect();
    let offsets: Vec<f32> = stops.iter().map(|(offset, _)| *offset).collect();
    let ramp =
        Gradient::new(GradientColors::new(&colors, Some(&offsets), TileMode::Clamp, None), Interpolation::default());
    let shader = match highlight {
        None => shaders::linear_gradient((point(from), point(to)), &ramp, None),
        Some(focus) if focus == from => shaders::radial_gradient((point(from), radius), &ramp, None),
        Some(focus) => shaders::two_point_conical_gradient((point(focus), 0.0), (point(from), radius), &ramp, None),
    };
    paint.set_shader(shader);
    paint.set_alpha_f(unit(opacity) as f32);
}

pub(super) fn dash_effect(intervals: &[f64], offset: f64) -> Option<PathEffect> {
    let mut intervals: Vec<f32> =
        intervals.iter().map(|value| if value.is_finite() { value.max(0.0) as f32 } else { 0.0 }).collect();
    if intervals.len() % 2 == 1 {
        intervals.extend_from_within(..);
    }
    let gaps: f32 = intervals.iter().skip(1).step_by(2).sum();
    if gaps <= 0.0 {
        return None;
    }
    PathEffect::dash(&intervals, if offset.is_finite() { offset as f32 } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_stops_between_colour_stops_are_kept() {
        let stops = gradient_stops(&[0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.5, 0.0, 1.0, 1.0], 2);
        assert_eq!(stops, [(0.0, [1.0, 0.0, 0.0, 1.0]), (0.5, [0.5, 0.0, 0.5, 0.0]), (1.0, [0.0, 0.0, 1.0, 1.0]),]);
    }

    #[test]
    fn a_hard_colour_step_keeps_both_sides() {
        let stops =
            gradient_stops(&[0.0, 1.0, 0.0, 0.0, 0.5, 1.0, 0.0, 0.0, 0.5, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0], 4);
        assert_eq!(stops.len(), 4);
        assert_eq!(stops[1], (0.5, [1.0, 0.0, 0.0, 1.0]));
        assert_eq!(stops[2], (0.5, [0.0, 0.0, 1.0, 1.0]));
    }

    #[test]
    fn gradient_channels_are_clamped() {
        assert_eq!(gradient_stops(&[0.0, 2.0, -1.0, 0.5], 1), [(0.0, [1.0, 0.0, 0.5, 1.0])]);
    }

    #[test]
    fn a_dash_without_gaps_is_a_solid_line() {
        assert!(dash_effect(&[], 0.0).is_none());
        assert!(dash_effect(&[10.0, 0.0], 0.0).is_none());
        assert!(dash_effect(&[f64::NAN, -2.0], 0.0).is_none());
        assert!(dash_effect(&[0.0, 4.0], 0.0).is_some());
        assert!(dash_effect(&[6.0], 0.0).is_some());
    }

    #[test]
    fn every_blender_compiles() {
        for blend in [Blend::HardMix, Blend::LargerCoverage, Blend::SmallerCoverage, Blend::CoverageDifference] {
            blend.apply(&mut SkPaint::default());
        }
        let _ = luma_filter();
    }
}
