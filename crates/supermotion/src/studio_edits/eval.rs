use std::{borrow::Cow, collections::BTreeMap, ops::Range};

use nsh_core::{TextEngine, geometry::px};
use nsh_render::SkiaTextEngine;

use super::{
    easing::{Easing, ease},
    model::*,
    text::attributed,
};

pub(super) const BLUR_SIGMA: f32 = 24.0;
pub(super) const UNIT_TRAVEL_EM: f32 = 0.5;
pub(super) const UNIT_BLUR_EM: f32 = 0.25;
pub(super) const WORD_POP: f32 = 0.15;
const WORD_POP_LETTERS: f32 = 0.5;
const BACK_TENSION: f32 = 1.70158;

trait Timed {
    fn frame(&self) -> u32;
    fn easing(&self) -> Easing;
}

impl Timed for Keyframe {
    fn frame(&self) -> u32 {
        self.frame
    }

    fn easing(&self) -> Easing {
        self.easing
    }
}

impl Timed for ColorKeyframe {
    fn frame(&self) -> u32 {
        self.frame
    }

    fn easing(&self) -> Easing {
        self.easing
    }
}

enum Between<'a, K> {
    At(&'a K),
    Mix(&'a K, &'a K, f32),
}

fn between<K: Timed>(keyframes: &[K], frame: u32) -> Option<Between<'_, K>> {
    let (first, last) = (keyframes.first()?, keyframes.last()?);
    if frame <= first.frame() {
        return Some(Between::At(first));
    }
    if frame >= last.frame() {
        return Some(Between::At(last));
    }
    let index = keyframes.partition_point(|keyframe| keyframe.frame() <= frame) - 1;
    let (from, to) = (&keyframes[index], &keyframes[index + 1]);
    let p = (frame - from.frame()) as f32 / (to.frame() - from.frame()) as f32;
    Some(Between::Mix(from, to, ease(from.easing(), p)))
}

pub fn sample(keyframes: &[Keyframe], frame: u32, fallback: f32) -> f32 {
    match between(keyframes, frame) {
        None => fallback,
        Some(Between::At(keyframe)) => keyframe.value,
        Some(Between::Mix(from, to, eased)) => from.value + (to.value - from.value) * eased,
    }
}

pub fn sample_color(keyframes: &[ColorKeyframe], frame: u32) -> Option<Color> {
    Some(match between(keyframes, frame)? {
        Between::At(keyframe) => keyframe.value,
        Between::Mix(from, to, eased) => mix_premultiplied(from.value, to.value, f64::from(eased)),
    })
}

fn mix_premultiplied(from: Color, to: Color, eased: f64) -> Color {
    let channels = |color: Color| color.0.to_be_bytes().map(f64::from);
    let (from, to) = (channels(from), channels(to));
    let (from_alpha, to_alpha) = (from[3] / 255.0, to[3] / 255.0);
    let alpha = from_alpha + (to_alpha - from_alpha) * eased;
    if alpha <= 0.0 {
        return Color(0);
    }
    let byte = |value: f64| (value + 0.5).floor().clamp(0.0, 255.0) as u8;
    let channel = |index: usize| {
        let (start, end) = (from[index] * from_alpha, to[index] * to_alpha);
        byte((start + (end - start) * eased) / alpha)
    };
    Color(u32::from_be_bytes([channel(0), channel(1), channel(2), byte(alpha * 255.0)]))
}

fn sample_within(layer: &Layer, property: Property, local: u32, fallback: f32) -> f32 {
    let keyframes = layer.keyframes.of(property);
    if keyframes.is_empty() {
        return fallback;
    }
    let (min, max) = property.range(layer.kind);
    sample(keyframes, local, fallback).clamp(min, max)
}

const LOOK_PROPERTIES: [Property; 17] = [
    Property::Width,
    Property::Height,
    Property::Radius,
    Property::StrokeWidth,
    Property::FontSize,
    Property::LetterSpacing,
    Property::Brightness,
    Property::Contrast,
    Property::Saturate,
    Property::Hue,
    Property::RadiusTopLeft,
    Property::RadiusTopRight,
    Property::RadiusBottomRight,
    Property::RadiusBottomLeft,
    Property::FramingX,
    Property::FramingY,
    Property::FramingZoom,
];
const REVERSE_INSET_SECONDS: f64 = 0.0005;

pub(super) fn settled(layer: &Layer, local: u32) -> Cow<'_, Layer> {
    let still = layer.color_keyframes.is_empty()
        && LOOK_PROPERTIES.iter().all(|property| layer.keyframes.of(*property).is_empty());
    if still {
        return Cow::Borrowed(layer);
    }
    let at = |property: Property, fallback: f32| sample_within(layer, property, local, fallback);
    let color = |property: ColorProperty| sample_color(layer.color_keyframes.of(property), local);
    let mut out = layer.clone();
    out.width = at(Property::Width, layer.width);
    out.height = at(Property::Height, layer.height);
    out.filters.brightness = at(Property::Brightness, layer.filters.brightness);
    out.filters.contrast = at(Property::Contrast, layer.filters.contrast);
    out.filters.saturate = at(Property::Saturate, layer.filters.saturate);
    out.filters.hue = at(Property::Hue, layer.filters.hue);
    out.framing.at.x = at(Property::FramingX, layer.framing.at.x);
    out.framing.at.y = at(Property::FramingY, layer.framing.at.y);
    out.framing.zoom = at(Property::FramingZoom, layer.framing.zoom);
    if let Some(style) = out.box_style.as_mut() {
        style.radius = style.radius.map(|radius| at(Property::Radius, radius));
        for (corner, property) in style.corners.iter_mut().zip(Property::CORNERS) {
            if !layer.keyframes.of(property).is_empty() {
                *corner = Some(at(property, corner.unwrap_or(0.0)));
            }
        }
        style.stroke_width = at(Property::StrokeWidth, style.stroke_width);
        style.stroke = color(ColorProperty::Stroke).or(style.stroke);
        if let Some(fill) = color(ColorProperty::Fill) {
            style.fill = Some(Fill::Solid(fill));
        }
    } else if let Some(text) = out.text.as_mut() {
        text.stroke_width = at(Property::StrokeWidth, text.stroke_width);
        text.stroke = color(ColorProperty::Stroke).or(text.stroke);
    }
    if let Some(text) = out.text.as_mut() {
        text.font_size = at(Property::FontSize, text.font_size);
        text.letter_spacing = at(Property::LetterSpacing, text.letter_spacing);
        text.color = color(ColorProperty::Color).unwrap_or(text.color);
    }
    Cow::Owned(out)
}

fn back(p: f32) -> f32 {
    let u = p - 1.0;
    1.0 + (BACK_TENSION + 1.0) * u * u * u + BACK_TENSION * u * u
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct UnitPose {
    pub(super) opacity: f32,
    pub(super) dy: f32,
    pub(super) scale: f32,
    pub(super) blur: f32,
}

impl UnitPose {
    pub(super) const RESTING: Self = Self { opacity: 1.0, dy: 0.0, scale: 1.0, blur: 0.0 };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge {
    In,
    Out,
}

pub(super) fn unit_pose(
    animation: &UnitAnimation,
    edge: Edge,
    local: u32,
    layer_duration: u32,
    (index, count): (usize, usize),
    font_size: f32,
) -> UnitPose {
    let stagger = f64::from(animation.stagger);
    let start = match edge {
        Edge::In => index as f64 * stagger,
        Edge::Out => f64::from(layer_duration) - f64::from(animation.duration) - (count - 1 - index) as f64 * stagger,
    };
    let since = f64::from(local) - start;
    if animation.kind == AnimationKind::Typewriter {
        let shown = (since >= 0.0) == (edge == Edge::In);
        return UnitPose { opacity: f32::from(u8::from(shown)), ..UnitPose::RESTING };
    }
    let eased = ease(animation.easing, (since / f64::from(animation.duration)).clamp(0.0, 1.0) as f32);
    let p = if edge == Edge::Out { 1.0 - eased } else { eased };
    let opacity = |speed: f32| (speed * p).clamp(0.0, 1.0);
    let travel = (1.0 - p) * UNIT_TRAVEL_EM * font_size;
    let resting = UnitPose::RESTING;
    match animation.kind {
        AnimationKind::Typewriter | AnimationKind::Fade => UnitPose { opacity: opacity(1.0), ..resting },
        AnimationKind::Rise => UnitPose { opacity: opacity(1.0), dy: travel, ..resting },
        AnimationKind::Drop => UnitPose { opacity: opacity(1.0), dy: -travel, ..resting },
        AnimationKind::Pop => UnitPose { opacity: opacity(2.5), scale: back(p), ..resting },
        AnimationKind::Blur => {
            UnitPose { opacity: opacity(1.5), blur: ((1.0 - p) * font_size * UNIT_BLUR_EM).max(0.0), ..resting }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct SpokenWord {
    pub(super) bytes: Range<usize>,
    pub(super) active: bool,
    pub(super) scale: f32,
}

pub(super) fn cue_at(captions: &Captions, local: u32) -> Option<usize> {
    let index = captions.cues.partition_point(|cue| cue.from <= local).checked_sub(1)?;
    (local < captions.cues[index].to).then_some(index)
}

pub(super) struct TimedWord {
    pub(super) bytes: Range<usize>,
    pub(super) from: f64,
    pub(super) to: f64,
}

pub(super) fn timed_words(cue: &Cue) -> Vec<TimedWord> {
    let mut after = 0;
    let mut place = |text: &str| {
        let start = after + cue.text[after..].find(text).unwrap_or(0);
        after = start + text.len();
        start..after
    };
    if !cue.words.is_empty() {
        return cue
            .words
            .iter()
            .map(|word| TimedWord { bytes: place(&word.text), from: f64::from(word.from), to: f64::from(word.to) })
            .collect();
    }
    let characters = |text: &str| text.chars().count();
    let total: usize = cue.text.split_whitespace().map(characters).sum();
    let time = |spoken: usize| f64::from(cue.from) + f64::from(cue.to - cue.from) * spoken as f64 / total as f64;
    let mut spoken = 0;
    cue.text
        .split_whitespace()
        .map(|word| {
            let from = time(spoken);
            spoken += characters(word);
            TimedWord { bytes: place(word), from, to: time(spoken) }
        })
        .collect()
}

pub(super) fn spoken_words(captions: &Captions, cue: usize, local: u32) -> Vec<SpokenWord> {
    let at = f64::from(local);
    let text = &captions.cues[cue].text;
    timed_words(&captions.cues[cue])
        .into_iter()
        .map(|word| {
            let spoken = word.from <= at && at < word.to;
            SpokenWord {
                active: match captions.style {
                    CaptionStyle::Plain => false,
                    CaptionStyle::Karaoke => word.from <= at,
                    CaptionStyle::Word | CaptionStyle::Pop => spoken,
                },
                scale: if spoken && captions.style == CaptionStyle::Pop {
                    let q = (at - word.from) / (word.to - word.from);
                    let growth = WORD_POP.min(WORD_POP_LETTERS / text[word.bytes.clone()].chars().count() as f32);
                    1.0 + growth * (std::f64::consts::PI * q).sin() as f32
                } else {
                    1.0
                },
                bytes: word.bytes,
            }
        })
        .collect()
}

pub(super) fn gain(layer: &Layer, local: u32) -> f32 {
    let Some(media) = layer.media.as_ref().filter(|media| !media.is_silent()) else { return 0.0 };
    let ramp = |frame: u32, frames: u32| {
        if frame < frames { 0.5 - 0.5 * (std::f32::consts::PI * frame as f32 / frames as f32).cos() } else { 1.0 }
    };
    sample_within(layer, Property::Volume, local, media.volume)
        * ramp(local, media.fade_in)
        * ramp(layer.duration.saturating_sub(1).saturating_sub(local), media.fade_out)
}

pub(super) fn source_seconds(media: &Media, (local, duration): (u32, u32), fps: f64, file_seconds: Option<f64>) -> f64 {
    let played = |frames: u32| f64::from(frames) * media.rate / fps;
    let elapsed = played(local);
    let span = file_seconds.map_or(0.0, |seconds| seconds - media.trim);
    let offset = if media.looped && span > 0.0 {
        // why: elapsed / span lands just under a whole number for a frame that starts a pass, as in the kit's <Video>.
        (elapsed - span * (elapsed / span + 1e-9).floor()).max(0.0)
    } else {
        elapsed
    };
    if media.reverse {
        let end = if media.looped && span > 0.0 { media.trim + span } else { media.trim + played(duration) };
        return (end - offset - REVERSE_INSET_SECONDS).max(media.trim);
    }
    media.trim + offset
}

pub fn transition_progress(transition: &Transition, local: u32, duration: u32, out: bool) -> Option<f32> {
    let delay = transition.delay.min(duration.saturating_sub(1));
    let window = transition.duration.min(duration - delay);
    let start = if out { duration - delay - window } else { delay };
    if local < start {
        return (!out).then_some(0.0);
    }
    if local - start >= window {
        return out.then_some(0.0);
    }
    let q = (local - start) as f32 / window as f32;
    Some(if out { 1.0 - ease(transition.easing, q) } else { ease(transition.easing, q) })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Clip {
    Wipe(f32),
    Iris(f32),
}

impl Clip {
    pub(super) fn is_empty(self) -> bool {
        matches!(self, Clip::Wipe(0.0) | Clip::Iris(0.0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub rotation: f32,
    pub scale: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub anchor: Point,
    pub opacity: f32,
    pub blur: f32,
    pub clips: [Option<Clip>; 2],
}

pub(super) fn empty_text(layer: &Layer) -> bool {
    layer.kind.has_text() && layer.text.as_ref().is_none_or(|text| text.text.is_empty())
}

pub fn place(layer: &Layer, local: u32, width: f32, height: f32, engine: &SkiaTextEngine) -> Option<Placed> {
    let layer = settled(layer, local);
    place_box(&layer, local, (width, height), box_size(&layer, engine))
}

pub(super) fn place_box(
    layer: &Layer,
    local: u32,
    (width, height): (f32, f32),
    (box_width, box_height): (f32, f32),
) -> Option<Placed> {
    let at = |property: Property, fallback: f32| sample(layer.keyframes.of(property), local, fallback);
    let x = at(Property::X, layer.x);
    let y = at(Property::Y, layer.y);
    let mut scale = at(Property::Scale, layer.scale);
    let rotation = at(Property::Rotation, layer.rotation);
    let mut opacity = at(Property::Opacity, layer.opacity);
    let (mut dx, mut dy, mut blur) = (0.0, 0.0, sample_within(layer, Property::Blur, local, layer.blur));
    let mut clips = [None, None];
    for (transition, out) in [(&layer.transition_in, false), (&layer.transition_out, true)] {
        let Some(transition) = transition else { continue };
        let Some(p) = transition_progress(transition, local, layer.duration, out) else { continue };
        let clip = &mut clips[usize::from(out)];
        match transition.kind {
            TransitionKind::Fade => opacity *= p,
            TransitionKind::SlideUp => {
                dy += (1.0 - p) * (height - y);
                opacity *= (2.0 * p).min(1.0);
            }
            TransitionKind::SlideDown => {
                dy -= (1.0 - p) * (y + box_height);
                opacity *= (2.0 * p).min(1.0);
            }
            TransitionKind::SlideLeft => {
                dx += (1.0 - p) * (width - x);
                opacity *= (2.0 * p).min(1.0);
            }
            TransitionKind::SlideRight => {
                dx -= (1.0 - p) * (x + box_width);
                opacity *= (2.0 * p).min(1.0);
            }
            TransitionKind::ScalePop => {
                scale *= back(p);
                opacity *= (2.5 * p).min(1.0);
            }
            TransitionKind::Blur => {
                blur += (1.0 - p) * BLUR_SIGMA;
                opacity *= (1.5 * p).min(1.0);
            }
            TransitionKind::Wipe => *clip = Some(Clip::Wipe(p)),
            TransitionKind::CircleIris => *clip = Some(Clip::Iris(p * (box_width / 2.0).hypot(box_height / 2.0))),
        }
    }
    // why: a wipe or iris at p = 0 clips to nothing, so the layer is left out rather than drawn empty.
    if clips.iter().flatten().any(|clip| clip.is_empty()) || opacity <= 0.0 || box_width <= 0.0 || box_height <= 0.0 {
        return None;
    }
    Some(Placed {
        left: x + dx,
        top: y + dy,
        width: box_width,
        height: box_height,
        rotation,
        scale,
        scale_x: at(Property::ScaleX, layer.scale_x),
        scale_y: at(Property::ScaleY, layer.scale_y),
        anchor: layer.anchor,
        opacity: opacity.clamp(0.0, 1.0),
        blur: blur.max(0.0),
        clips,
    })
}

pub(super) fn box_size(layer: &Layer, engine: &SkiaTextEngine) -> (f32, f32) {
    if layer.kind == Kind::Badge { badge_size(layer, engine) } else { (layer.width, layer.height) }
}

pub fn badge_size(layer: &Layer, engine: &SkiaTextEngine) -> (f32, f32) {
    let inset = layer.padding.unwrap_or(0.0) + layer.border().map_or(0.0, |(_, width)| width);
    let Some(text) = &layer.text else { return (layer.width, layer.height) };
    let attributed = attributed(text, &text.text, None);
    let prepared = engine.prepare(&attributed);
    let wrap = text.max_width.map(|max| (max - 2.0 * inset).max(1.0));
    let measured = engine.measure(&prepared, wrap.map(px));
    let width = layer.width.max(measured.width.0 + 2.0 * inset);
    (text.max_width.map_or(width, |max| width.min(max)), layer.height.max(measured.height.0 + 2.0 * inset))
}

pub fn measured(document: &EditDocument, engine: &SkiaTextEngine) -> BTreeMap<String, (f32, f32)> {
    document
        .layers
        .iter()
        .filter(|layer| layer.kind.has_text())
        .filter_map(|layer| {
            let text = layer.text.as_ref()?;
            let size = if layer.kind == Kind::Badge {
                badge_size(layer, engine)
            } else {
                let attributed = attributed(text, &text.text, None);
                let prepared = engine.prepare(&attributed);
                let width = text.max_width.map_or(layer.width, |max| layer.width.min(max));
                let size = engine.measure(&prepared, Some(px(width.max(1.0))));
                (size.width.0, size.height.0)
            };
            Some((layer.id.clone(), size))
        })
        .collect()
}
