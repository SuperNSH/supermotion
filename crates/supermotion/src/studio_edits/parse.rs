use std::{collections::BTreeMap, sync::Arc};

use nsh_core::{BlendMode, TextTransform};
use serde_json::{Map, Value};

use super::{
    DEFAULT_TRANSITION, LATEST_SIDECAR_FORMAT, MAX_DOCUMENT_BYTES, MAX_KEYFRAMES, MAX_LAYERS, MAX_MARKER_LABEL,
    MAX_TRANSITION, SIDECAR_FORMAT,
    easing::{EASINGS, Easing, FORMAT_1_EASINGS},
    media::MediaKind,
    model::*,
    valid_layer_id,
};

const MAX_COORDINATE: f32 = 100_000.0;
const MAX_ROTATION: f32 = 36_000.0;
const MAX_FRAMES: u32 = 10_000_000;
const MAX_SOURCE_PATH: usize = 512;
const MAX_TRIM_SECONDS: f64 = 1_000_000.0;
const MAX_CUES: usize = 4096;
const MAX_GUIDES: usize = 64;
const MAX_NESTING: usize = 8;
const MAX_TEXT: usize = 4000;
const MAX_SHADOWS: usize = 8;
const MAX_SHADOW_BLUR: f32 = 200.0;
const MAX_ANCHOR: f32 = 10.0;
const MIN_CUTOFF: f32 = 20.0;
const MAX_CUTOFF: f32 = 20_000.0;
const FILTERS: &str = "brightness, contrast, saturate, hue, grayscale, sepia or invert";
const DEFAULT_UNIT_DURATION: u32 = 12;
const DEFAULT_UNIT_STAGGER: u32 = 2;

const FORMAT_1_FIELDS: [&str; 25] = [
    "text",
    "fontFamily",
    "fontSize",
    "fontWeight",
    "letterSpacing",
    "lineHeight",
    "align",
    "color",
    "fill",
    "stroke",
    "strokeWidth",
    "radius",
    "shape",
    "padding",
    "src",
    "fit",
    "starPoints",
    "starInner",
    "headLength",
    "headAngle",
    "fontStyle",
    "textTransform",
    "textDecoration",
    "maxWidth",
    "backdropBlur",
];
const FORMAT_2_FIELDS: [&str; 31] = [
    "parent",
    "label",
    "scaleX",
    "scaleY",
    "anchor",
    "corners",
    "shadows",
    "filters",
    "filterOrder",
    "framing",
    "mask",
    "colorKeyframes",
    "textStroke",
    "textStrokeWidth",
    "verticalAlign",
    "textAnimation",
    "cues",
    "captionStyle",
    "activeColor",
    "trim",
    "rate",
    "loop",
    "volume",
    "muted",
    "fadeIn",
    "fadeOut",
    "pan",
    "lowpass",
    "highpass",
    "reverse",
    "toneMapping",
];
const LABELS: &str = "red, orange, yellow, green, teal, blue, violet or pink";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    One,
    Two,
}

impl Format {
    fn admit(self, two: bool, at: &str) -> Result<(), String> {
        if two && self == Self::One { Err(format!("{at} needs \"format\": {LATEST_SIDECAR_FORMAT}")) } else { Ok(()) }
    }
}

fn object<'a>(value: &'a Value, at: &str) -> Result<&'a Map<String, Value>, String> {
    value.as_object().ok_or_else(|| format!("{at} must be a JSON object"))
}

fn number(value: &Value, at: &str) -> Result<f32, String> {
    let raw = value.as_f64().ok_or_else(|| format!("{at} must be a number"))?;
    let number = raw as f32;
    if !raw.is_finite() || !number.is_finite() {
        return Err(format!("{at} must be a finite number"));
    }
    Ok(number)
}

fn ranged(value: &Value, at: &str, min: f32, max: f32) -> Result<f32, String> {
    let number = number(value, at)?;
    if number < min || number > max {
        return Err(format!("{at} must be between {min} and {max}, got {number}"));
    }
    Ok(number)
}

fn positive(value: &Value, at: &str) -> Result<f32, String> {
    let number = number(value, at)?;
    if number <= 0.0 {
        return Err(format!("{at} must be above 0, got {number}"));
    }
    Ok(number)
}

fn unsigned(value: &Value, at: &str) -> Result<u32, String> {
    value
        .as_u64()
        .filter(|value| *value <= u64::from(u32::MAX))
        .map(|value| value as u32)
        .ok_or_else(|| format!("{at} must be a whole number"))
}

fn frames_value(value: &Value, at: &str) -> Result<u32, String> {
    let frames = unsigned(value, at)?;
    if frames > MAX_FRAMES {
        return Err(format!("{at} must be at most {MAX_FRAMES}, got {frames}"));
    }
    Ok(frames)
}

fn boolean(value: &Value, at: &str) -> Result<bool, String> {
    value.as_bool().ok_or_else(|| format!("{at} must be true or false"))
}

fn text(value: &Value, at: &str, min: usize, max: usize) -> Result<String, String> {
    let text = value.as_str().ok_or_else(|| format!("{at} must be a string"))?;
    let length = text.chars().count();
    if !(min..=max).contains(&length) {
        return Err(format!("{at} must be {min} to {max} characters, got {length}"));
    }
    Ok(text.to_owned())
}

fn printable(value: &Value, at: &str, max: usize) -> Result<String, String> {
    let text = text(value, at, 1, max)?;
    if text.chars().any(char::is_control) {
        return Err(format!("{at} must hold printable characters only"));
    }
    Ok(text)
}

fn color_value(value: &Value, at: &str) -> Result<Color, String> {
    let text = value.as_str().ok_or_else(|| format!("{at} must be a color"))?;
    Color::parse(text).ok_or_else(|| format!("{at} must be #RRGGBB or #RRGGBBAA, got {text:?}"))
}

fn enum_value<T>(value: &Value, at: &str, parse: fn(&str) -> Option<T>, names: &str) -> Result<T, String> {
    let text = value.as_str().ok_or_else(|| format!("{at} must be one of {names}"))?;
    parse(text).ok_or_else(|| format!("{at} must be one of {names}, got {text:?}"))
}

fn no_unknown(object: &Map<String, Value>, allowed: &[&str], at: &str) -> Result<(), String> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("{at}.{key} is not a studio document field"));
        }
    }
    Ok(())
}

fn precise(value: &Value, at: &str, min: f64, max: f64) -> Result<f64, String> {
    let number = value.as_f64().ok_or_else(|| format!("{at} must be a number"))?;
    if !(min..=max).contains(&number) {
        return Err(format!("{at} must be between {min} and {max}, got {number}"));
    }
    Ok(number)
}

fn array<'a>(value: &'a Value, at: &str, what: &str) -> Result<&'a [Value], String> {
    value.as_array().map(Vec::as_slice).ok_or_else(|| format!("{at} must be an array of {what}"))
}

fn required<'a>(fields: &'a Map<String, Value>, name: &str, at: &str) -> Result<(&'a Value, String), String> {
    let path = format!("{at}.{name}");
    match fields.get(name) {
        Some(value) => Ok((value, path)),
        None => Err(format!("{path} is required")),
    }
}

fn optional<'a>(fields: &'a Map<String, Value>, name: &str, at: &str) -> Option<(&'a Value, String)> {
    fields.get(name).filter(|value| !value.is_null()).map(|value| (value, format!("{at}.{name}")))
}

fn whole_between(value: &Value, at: &str, min: u32, max: u32, unit: &str) -> Result<u32, String> {
    let number = unsigned(value, at)?;
    if !(min..=max).contains(&number) {
        return Err(format!("{at} must be {min} to {max}{unit}, got {number}"));
    }
    Ok(number)
}

fn mirror(value: &Value, at: &str) -> Result<f32, String> {
    let factor = ranged(value, at, -100.0, 100.0)?;
    if factor == 0.0 { Err(format!("{at} must not be 0")) } else { Ok(factor) }
}

fn easing_value(value: &Value, at: &str, format: Format) -> Result<Easing, String> {
    let names = if format == Format::One { FORMAT_1_EASINGS } else { EASINGS };
    let easing = enum_value(value, at, Easing::parse, names)?;
    format.admit(!easing.in_format_1(), &format!("{at} {:?}", easing.text()))?;
    Ok(easing)
}

fn label_value(value: &Value, at: &str) -> Result<Option<Label>, String> {
    if value.is_null() { Ok(None) } else { enum_value(value, at, Label::parse, LABELS).map(Some) }
}

impl Fill {
    fn parse(value: &Value, at: &str) -> Result<Self, String> {
        if value.is_string() {
            return color_value(value, at).map(Self::Solid);
        }
        let fields = object(value, at)?;
        no_unknown(fields, &["angle", "stops"], at)?;
        let angle = ranged(
            fields.get("angle").ok_or_else(|| format!("{at}.angle is required"))?,
            &format!("{at}.angle"),
            0.0,
            360.0,
        )?;
        let stops = fields
            .get("stops")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{at}.stops must be an array of 2 to 8 stops"))?;
        if !(2..=8).contains(&stops.len()) {
            return Err(format!("{at}.stops must hold 2 to 8 stops, got {}", stops.len()));
        }
        let mut parsed = Vec::with_capacity(stops.len());
        for (index, stop) in stops.iter().enumerate() {
            let at = format!("{at}.stops[{index}]");
            let fields = object(stop, &at)?;
            no_unknown(fields, &["at", "color"], &at)?;
            let position =
                ranged(fields.get("at").ok_or_else(|| format!("{at}.at is required"))?, &format!("{at}.at"), 0.0, 1.0)?;
            let color = color_value(
                fields.get("color").ok_or_else(|| format!("{at}.color is required"))?,
                &format!("{at}.color"),
            )?;
            parsed.push(Stop { at: position, color });
        }
        if parsed.first().is_some_and(|stop| stop.at != 0.0) || parsed.last().is_some_and(|stop| stop.at != 1.0) {
            return Err(format!("{at}.stops must start at 0 and end at 1"));
        }
        if parsed.windows(2).any(|pair| pair[0].at >= pair[1].at) {
            return Err(format!("{at}.stops must increase from 0 to 1"));
        }
        Ok(Self::Gradient(Gradient { angle, stops: parsed }))
    }
}

impl Marker {
    fn from_value(value: &Value, at: &str, format: Format) -> Result<Self, String> {
        let fields = object(value, at)?;
        no_unknown(fields, &["frame", "label", "color"], at)?;
        format.admit(fields.contains_key("color"), &format!("{at}.color"))?;
        let (frame, path) = required(fields, "frame", at)?;
        let frame = frames_value(frame, &path)?;
        let label = match optional(fields, "label", at) {
            None => String::new(),
            Some((value, path)) => {
                let label = text(value, &path, 0, MAX_MARKER_LABEL)?;
                if label.chars().any(char::is_control) {
                    return Err(format!("{path} must hold no control characters"));
                }
                label
            }
        };
        let color = fields.get("color").map_or(Ok(None), |value| label_value(value, &format!("{at}.color")))?;
        Ok(Self { frame, label, color })
    }
}

fn parse_markers(value: &Value, at: &str, format: Format) -> Result<Vec<Marker>, String> {
    let list = value.as_array().ok_or_else(|| format!("{at} must be an array of markers"))?;
    if list.len() > MAX_LAYERS {
        return Err(format!("{at} holds more than {MAX_LAYERS} markers"));
    }
    let mut markers = Vec::with_capacity(list.len());
    for (index, value) in list.iter().enumerate() {
        markers.push(Marker::from_value(value, &format!("{at}[{index}]"), format)?);
    }
    markers.sort_by_key(|marker| marker.frame);
    if let Some(pair) = markers.windows(2).position(|pair| pair[0].frame == pair[1].frame) {
        return Err(format!("{at}[{}] is on the frame of {at}[{}]", pair + 1, pair));
    }
    Ok(markers)
}

fn project_relative_path(value: &Value, at: &str, kind: MediaKind) -> Result<String, String> {
    let path = printable(value, at, MAX_SOURCE_PATH)?;
    let outside = path.starts_with('/')
        || path.contains(['\\', ':'])
        || path.split('/').any(|segment| matches!(segment, "" | "." | ".."));
    if outside || !kind.names(&path) {
        return Err(format!(
            "{at} must be a project-relative POSIX path to a {} file, got {path:?}",
            kind.extensions()
        ));
    }
    Ok(path)
}

impl Layer {
    fn from_value(value: &Value, at: &str, fps: f64, format: Format) -> Result<Self, String> {
        let fields = object(value, at)?;
        let kinds = match format {
            Format::One => "text, shape, badge or image",
            Format::Two => "text, shape, badge, image, video, audio, group or caption",
        };
        let kind = match fields.get("kind") {
            Some(Value::String(text)) => {
                Kind::parse(text).ok_or_else(|| format!("{at}.kind must be {kinds}, got {text:?}"))?
            }
            _ => return Err(format!("{at}.kind must be {kinds}")),
        };
        format.admit(!kind.in_format_1(), &format!("{at}.kind {:?}", kind.name()))?;
        let mut layer = Self::with_kind(kind, fps);
        let mut look = BoxLook::default();
        for (key, value) in fields {
            let field = format!("{at}.{key}");
            let of_format_2 = FORMAT_2_FIELDS.contains(&key.as_str());
            format.admit(of_format_2, &field)?;
            let taken = key == "kind"
                || layer.common_field(key, value, &field, format)?
                || layer.visual_field(key, value, &field, &mut look)?
                || layer.text_field(key, value, &field, format)?
                || layer.box_field(key, value, &field, &mut look)?
                || layer.shape_field(key, value, &field)?
                || layer.media_field(key, value, &field)?
                || layer.caption_field(key, value, &field)?;
            if taken || FORMAT_1_FIELDS.contains(&key.as_str()) {
                continue;
            }
            return Err(if of_format_2 {
                format!("{field} is not for {} layers", kind.name())
            } else {
                format!("{field} is not a layer field")
            });
        }
        layer.settle(look, at)?;
        Ok(layer)
    }

    fn settle(&mut self, look: BoxLook, at: &str) -> Result<(), String> {
        if self.id.is_empty() {
            return Err(format!("{at}.id is required"));
        }
        if self.kind.names_file() && self.src.is_none() {
            return Err(format!("{at}.src is required on {} {} layer", article(self.kind), self.kind.name()));
        }
        for (property, frames) in self.keyframes.0.iter() {
            let field = format!("{at}.keyframes.{}", property.name());
            within_duration(frames.iter().map(|keyframe| keyframe.frame), self.duration, &field)?;
            if !property.is_on(self.kind, self.shape) {
                return Err(format!("{field} is not for this {} layer", self.kind.name()));
            }
        }
        for (property, frames) in self.color_keyframes.0.iter() {
            let field = format!("{at}.colorKeyframes.{}", property.name());
            within_duration(frames.iter().map(|keyframe| keyframe.frame), self.duration, &field)?;
            if !property.is_on(self.kind) {
                return Err(format!("{field} is not for {} layers", self.kind.name()));
            }
        }
        let rounds = self.rounds();
        if look.shadow && look.shadows {
            return Err(format!("{at}.shadow and {at}.shadows cannot both be set"));
        }
        if !rounds {
            if let Some(index) = self.shadows.iter().position(|shadow| shadow.inset) {
                return Err(format!("{at}.shadows[{index}].inset is for rect, badge, image and video layers"));
            }
            if look.corners {
                return Err(format!("{at}.corners is not for this {} layer", self.kind.name()));
            }
        }
        if matches!(look.fill, Some(Some(Fill::Gradient(_)))) && !rounds {
            return Err(format!("{at}.fill gradients are for rect and badge"));
        }
        if let Some(style) = self.box_style.as_mut() {
            if let Some(fill) = look.fill {
                style.fill = fill;
            }
            style.radius = if rounds { look.radius.or(style.radius) } else { None };
        }
        if !rounds {
            self.backdrop_blur = 0.0;
        }
        Ok(())
    }

    fn common_field(&mut self, key: &str, value: &Value, field: &str, format: Format) -> Result<bool, String> {
        match key {
            "id" => {
                self.id = text(value, field, 1, 64)?;
                if !valid_layer_id(&self.id) {
                    return Err(format!("{field} may use letters, digits, _ and - only, got {:?}", self.id));
                }
            }
            "name" => self.name = text(value, field, 1, 80)?,
            "visible" => self.visible = boolean(value, field)?,
            "locked" => self.locked = boolean(value, field)?,
            "parent" => self.parent = if value.is_null() { None } else { Some(text(value, field, 1, 64)?) },
            "label" => self.label = label_value(value, field)?,
            "from" => self.from = frames_value(value, field)?,
            "duration" => {
                self.duration = frames_value(value, field)?;
                if self.duration < 1 {
                    return Err(format!("{field} must be at least 1"));
                }
            }
            "x" => self.x = ranged(value, field, -MAX_COORDINATE, MAX_COORDINATE)?,
            "y" => self.y = ranged(value, field, -MAX_COORDINATE, MAX_COORDINATE)?,
            "width" => self.width = positive(value, field)?,
            "height" => self.height = positive(value, field)?,
            "rotation" => self.rotation = ranged(value, field, -MAX_ROTATION, MAX_ROTATION)?,
            "opacity" => self.opacity = ranged(value, field, 0.0, 1.0)?,
            "scale" => self.scale = ranged(value, field, 0.01, 100.0)?,
            "blend" => self.blend = enum_value(value, field, BlendMode::parse, "a CSS mix-blend-mode name")?,
            "blur" => self.blur = ranged(value, field, 0.0, 100.0)?,
            "keyframes" => self.keyframes = parse_keyframes(value, field, self.kind, format)?,
            "colorKeyframes" => self.color_keyframes = parse_color_keyframes(value, field, format)?,
            "transitionIn" => self.transition_in = parse_transition(value, field, format)?,
            "transitionOut" => self.transition_out = parse_transition(value, field, format)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn visual_field(&mut self, key: &str, value: &Value, field: &str, look: &mut BoxLook) -> Result<bool, String> {
        match key {
            "shadow" if value.is_null() => {}
            "shadow" => {
                look.shadow = true;
                self.shadows = vec![parse_shadow(value, field, false)?];
            }
            _ if !self.kind.is_visual() => return Ok(false),
            "shadows" => {
                look.shadows = true;
                self.shadows = parse_shadows(value, field)?;
            }
            "anchor" => self.anchor = parse_point(value, field, (-MAX_ANCHOR, MAX_ANCHOR), &["x", "y"])?,
            "filterOrder" => self.filter_order = parse_filter_order(value, field)?,
            "scaleX" => self.scale_x = mirror(value, field)?,
            "scaleY" => self.scale_y = mirror(value, field)?,
            "filters" => self.filters = parse_filters(value, field)?,
            "mask" => self.mask = parse_mask(value, field)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn text_field(&mut self, key: &str, value: &Value, field: &str, format: Format) -> Result<bool, String> {
        let kind = self.kind;
        let Some(style) = self.text.as_mut() else { return Ok(false) };
        match key {
            "text" if kind.has_text() => style.text = text(value, field, 0, MAX_TEXT)?,
            "fontFamily" => style.font_family = printable(value, field, 40)?,
            "fontStyle" => style.style = enum_value(value, field, FontStyle::parse, "normal or italic")?,
            "textTransform" => {
                style.transform =
                    enum_value(value, field, parse_transform, "none, uppercase, lowercase or capitalize")?;
            }
            "textDecoration" => {
                style.decoration = enum_value(value, field, Decoration::parse, "none, underline or line-through")?;
            }
            "maxWidth" => style.max_width = Some(ranged(value, field, 1.0, 100_000.0)?),
            "fontSize" => style.font_size = ranged(value, field, 1.0, 2000.0)?,
            "fontWeight" => {
                let weight = unsigned(value, field)?;
                if !(100..=900).contains(&weight) || weight % 100 != 0 {
                    return Err(format!("{field} must be 100 to 900 in steps of 100, got {weight}"));
                }
                style.font_weight = weight as u16;
            }
            "letterSpacing" => style.letter_spacing = ranged(value, field, -20.0, 40.0)?,
            "lineHeight" => style.line_height = ranged(value, field, 0.5, 3.0)?,
            "align" => style.align = enum_value(value, field, Align::parse, "left, center or right")?,
            "color" => style.color = color_value(value, field)?,
            "textStroke" => style.stroke = if value.is_null() { None } else { Some(color_value(value, field)?) },
            "textStrokeWidth" => style.stroke_width = ranged(value, field, 0.0, 100.0)?,
            "verticalAlign" if kind != Kind::Badge => {
                style.vertical_align = enum_value(value, field, VerticalAlign::parse, "top, middle or bottom")?;
            }
            "textAnimation" if kind == Kind::Text => style.animation = parse_text_animation(value, field, format)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn box_field(&mut self, key: &str, value: &Value, field: &str, look: &mut BoxLook) -> Result<bool, String> {
        let filled = matches!(self.kind, Kind::Shape | Kind::Badge);
        let Some(style) = self.box_style.as_mut() else { return Ok(false) };
        match key {
            "fill" if filled => {
                look.fill = Some(if value.is_null() { None } else { Some(Fill::parse(value, field)?) });
            }
            "backdropBlur" if filled => self.backdrop_blur = ranged(value, field, 0.0, 100.0)?,
            "stroke" => style.stroke = if value.is_null() { None } else { Some(color_value(value, field)?) },
            "strokeWidth" => style.stroke_width = ranged(value, field, 0.0, 200.0)?,
            "radius" => look.radius = Some(if value.is_null() { 0.0 } else { ranged(value, field, 0.0, MAX_RADIUS)? }),
            "corners" => {
                look.corners = true;
                style.corners = parse_corners(value, field)?;
            }
            "padding" if self.kind == Kind::Badge => {
                self.padding = Some(if value.is_null() { 0.0 } else { ranged(value, field, 0.0, 400.0)? });
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn shape_field(&mut self, key: &str, value: &Value, field: &str) -> Result<bool, String> {
        match key {
            _ if self.kind != Kind::Shape => return Ok(false),
            "shape" => {
                self.shape =
                    Some(enum_value(value, field, Shape::parse, "rect, ellipse, triangle, star, line or arrow")?);
            }
            "starPoints" => self.star_points = whole_between(value, field, 3, 24, "")?,
            "starInner" => self.star_inner = ranged(value, field, 0.05, 0.95)?,
            "headLength" => self.head_length = ranged(value, field, 4.0, 120.0)?,
            "headAngle" => self.head_angle = ranged(value, field, 5.0, 80.0)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn media_field(&mut self, key: &str, value: &Value, field: &str) -> Result<bool, String> {
        if key == "fit" && self.kind.fits_media() {
            self.fit = enum_value(value, field, Fit::parse, "fill, cover, contain, none or scale-down")?;
            return Ok(true);
        }
        if key == "framing" && self.kind.fits_media() {
            self.framing = parse_framing(value, field)?;
            return Ok(true);
        }
        if key == "src"
            && let Some(kind) = MediaKind::of(self.kind)
        {
            self.src = Some(project_relative_path(value, field, kind)?);
            return Ok(true);
        }
        let filmed = self.kind == Kind::Video;
        let Some(media) = self.media.as_mut() else { return Ok(false) };
        match key {
            "trim" => media.trim = precise(value, field, 0.0, MAX_TRIM_SECONDS)?,
            "rate" => media.rate = precise(value, field, 0.0625, 16.0)?,
            "loop" => media.looped = boolean(value, field)?,
            "volume" => media.volume = ranged(value, field, 0.0, 4.0)?,
            "muted" => media.muted = boolean(value, field)?,
            "fadeIn" => media.fade_in = frames_value(value, field)?,
            "fadeOut" => media.fade_out = frames_value(value, field)?,
            "pan" => media.pan = ranged(value, field, -1.0, 1.0)?,
            "lowpass" => media.lowpass = Some(ranged(value, field, MIN_CUTOFF, MAX_CUTOFF)?),
            "highpass" => media.highpass = Some(ranged(value, field, MIN_CUTOFF, MAX_CUTOFF)?),
            "reverse" if filmed => media.reverse = boolean(value, field)?,
            "toneMapping" if filmed => media.tone = enum_value(value, field, Tone::parse, "auto or none")?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn caption_field(&mut self, key: &str, value: &Value, field: &str) -> Result<bool, String> {
        let Some(captions) = self.captions.as_mut() else { return Ok(false) };
        match key {
            "cues" => captions.cues = Arc::new(parse_cues(value, field)?),
            "captionStyle" => {
                captions.style = enum_value(value, field, CaptionStyle::parse, "plain, karaoke, word or pop")?;
            }
            "activeColor" => captions.active_color = color_value(value, field)?,
            _ => return Ok(false),
        }
        Ok(true)
    }
}

#[derive(Default)]
struct BoxLook {
    fill: Option<Option<Fill>>,
    radius: Option<f32>,
    corners: bool,
    shadow: bool,
    shadows: bool,
}

fn within_duration(mut frames: impl Iterator<Item = u32>, duration: u32, at: &str) -> Result<(), String> {
    match frames.position(|frame| frame >= duration) {
        Some(index) => Err(format!("{at}[{index}].frame is beyond the layer's duration")),
        None => Ok(()),
    }
}

fn article(kind: Kind) -> &'static str {
    if matches!(kind, Kind::Image | Kind::Audio) { "an" } else { "a" }
}

fn parse_transform(text: &str) -> Option<TextTransform> {
    match text {
        "none" => Some(TextTransform::None),
        "uppercase" => Some(TextTransform::Uppercase),
        "lowercase" => Some(TextTransform::Lowercase),
        "capitalize" => Some(TextTransform::Capitalize),
        _ => None,
    }
}

fn parse_shadow(value: &Value, at: &str, listed: bool) -> Result<Shadow, String> {
    let fields = object(value, at)?;
    let known = ["color", "x", "y", "blur", "inset"];
    no_unknown(fields, if listed { &known } else { &known[..4] }, at)?;
    let coordinate = |name: &str| -> Result<f32, String> {
        match fields.get(name) {
            None | Some(Value::Null) => Ok(0.0),
            Some(value) => ranged(value, &format!("{at}.{name}"), -MAX_COORDINATE, MAX_COORDINATE),
        }
    };
    let blur = coordinate("blur")?;
    if !(0.0..=MAX_SHADOW_BLUR).contains(&blur) {
        return Err(format!("{at}.blur must be between 0 and {MAX_SHADOW_BLUR}, got {blur}"));
    }
    Ok(Shadow {
        color: color_value(
            fields.get("color").ok_or_else(|| format!("{at}.color is required"))?,
            &format!("{at}.color"),
        )?,
        x: coordinate("x")?,
        y: coordinate("y")?,
        blur,
        inset: optional(fields, "inset", at).map_or(Ok(false), |(value, path)| boolean(value, &path))?,
    })
}

fn parse_shadows(value: &Value, at: &str) -> Result<Vec<Shadow>, String> {
    let list = array(value, at, "shadows")?;
    if !(1..=MAX_SHADOWS).contains(&list.len()) {
        return Err(format!("{at} must hold 1 to {MAX_SHADOWS} shadows, got {}", list.len()));
    }
    list.iter().enumerate().map(|(index, value)| parse_shadow(value, &format!("{at}[{index}]"), true)).collect()
}

fn parse_point(value: &Value, at: &str, (min, max): (f32, f32), known: &[&str]) -> Result<Point, String> {
    let fields = object(value, at)?;
    no_unknown(fields, known, at)?;
    let fraction =
        |name: &str| optional(fields, name, at).map_or(Ok(0.5), |(value, path)| ranged(value, &path, min, max));
    Ok(Point { x: fraction("x")?, y: fraction("y")? })
}

fn parse_framing(value: &Value, at: &str) -> Result<Framing, String> {
    let framed = parse_point(value, at, (0.0, 1.0), &["x", "y", "zoom"])?;
    let zoom = optional(object(value, at)?, "zoom", at)
        .map_or(Ok(1.0), |(value, path)| ranged(value, &path, MIN_FRAMING_ZOOM, MAX_FRAMING_ZOOM))?;
    Ok(Framing { at: framed, zoom })
}

fn parse_corners(value: &Value, at: &str) -> Result<[Option<f32>; 4], String> {
    let fields = object(value, at)?;
    no_unknown(fields, &CORNERS, at)?;
    let mut corners = [None; 4];
    for (corner, name) in corners.iter_mut().zip(CORNERS) {
        *corner = optional(fields, name, at).map(|(value, path)| ranged(value, &path, 0.0, MAX_RADIUS)).transpose()?;
    }
    Ok(corners)
}

fn parse_filter_order(value: &Value, at: &str) -> Result<FilterOrder, String> {
    let mut named = Vec::new();
    for (index, value) in array(value, at, "filter names")?.iter().enumerate() {
        let path = format!("{at}[{index}]");
        let name = enum_value(value, &path, FilterName::parse, FILTERS)?;
        if named.contains(&name) {
            return Err(format!("{path} names {} a second time", name.name()));
        }
        named.push(name);
    }
    Ok(FilterOrder::starting_with(&named))
}

fn parse_filters(value: &Value, at: &str) -> Result<Filters, String> {
    let fields = object(value, at)?;
    let mut filters = Filters::default();
    for (key, value) in fields {
        let field = format!("{at}.{key}");
        match key.as_str() {
            "brightness" => filters.brightness = ranged(value, &field, 0.0, 4.0)?,
            "contrast" => filters.contrast = ranged(value, &field, 0.0, 4.0)?,
            "saturate" => filters.saturate = ranged(value, &field, 0.0, 4.0)?,
            "hue" => filters.hue = ranged(value, &field, -360.0, 360.0)?,
            "grayscale" => filters.grayscale = ranged(value, &field, 0.0, 1.0)?,
            "sepia" => filters.sepia = ranged(value, &field, 0.0, 1.0)?,
            "invert" => filters.invert = ranged(value, &field, 0.0, 1.0)?,
            _ => return Err(format!("{field} is not a studio document field")),
        }
    }
    Ok(filters)
}

fn parse_mask(value: &Value, at: &str) -> Result<Option<Mask>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let fields = object(value, at)?;
    no_unknown(fields, &["shape", "x", "y", "width", "height", "radius", "feather", "invert"], at)?;
    let number = |name: &str, default: f32, min: f32, max: f32| match optional(fields, name, at) {
        None => Ok(default),
        Some((value, path)) => ranged(value, &path, min, max),
    };
    let size = |name: &str| {
        let size = number(name, 1.0, 0.0, 4.0)?;
        if size == 0.0 { Err(format!("{at}.{name} must be above 0, got 0")) } else { Ok(size) }
    };
    Ok(Some(Mask {
        shape: match optional(fields, "shape", at) {
            None => MaskShape::Rect,
            Some((value, path)) => enum_value(value, &path, MaskShape::parse, "rect or ellipse")?,
        },
        x: number("x", 0.0, -4.0, 4.0)?,
        y: number("y", 0.0, -4.0, 4.0)?,
        width: size("width")?,
        height: size("height")?,
        radius: number("radius", 0.0, 0.0, 100_000.0)?,
        feather: number("feather", 0.0, 0.0, 400.0)?,
        invert: optional(fields, "invert", at).map_or(Ok(false), |(value, path)| boolean(value, &path))?,
    }))
}

fn parse_text_animation(value: &Value, at: &str, format: Format) -> Result<TextAnimation, String> {
    if value.is_null() {
        return Ok(TextAnimation::default());
    }
    let fields = object(value, at)?;
    no_unknown(fields, &["in", "out"], at)?;
    let edge = |name: &str| {
        optional(fields, name, at).map(|(value, path)| parse_unit_animation(value, &path, format)).transpose()
    };
    Ok(TextAnimation { enter: edge("in")?, exit: edge("out")? })
}

fn parse_unit_animation(value: &Value, at: &str, format: Format) -> Result<UnitAnimation, String> {
    let fields = object(value, at)?;
    no_unknown(fields, &["kind", "unit", "duration", "stagger", "easing"], at)?;
    let (kind, path) = required(fields, "kind", at)?;
    let kind = enum_value(kind, &path, AnimationKind::parse, "typewriter, fade, rise, drop, pop or blur")?;
    Ok(UnitAnimation {
        kind,
        unit: optional(fields, "unit", at).map_or(Ok(TextUnit::Character), |(value, path)| {
            enum_value(value, &path, TextUnit::parse, "character, word or line")
        })?,
        duration: optional(fields, "duration", at)
            .map_or(Ok(DEFAULT_UNIT_DURATION), |(value, path)| whole_between(value, &path, 1, 240, " frames"))?,
        stagger: optional(fields, "stagger", at)
            .map_or(Ok(DEFAULT_UNIT_STAGGER), |(value, path)| whole_between(value, &path, 0, 60, " frames"))?,
        easing: optional(fields, "easing", at)
            .map_or(Ok(Easing::EaseOut), |(value, path)| easing_value(value, &path, format))?,
    })
}

fn parse_cues(value: &Value, at: &str) -> Result<Vec<Cue>, String> {
    let list = array(value, at, "cues")?;
    if list.len() > MAX_CUES {
        return Err(format!("{at} holds more than {MAX_CUES} cues"));
    }
    let mut cues: Vec<Cue> = Vec::with_capacity(list.len());
    for (index, value) in list.iter().enumerate() {
        let at_cue = format!("{at}[{index}]");
        let cue = parse_cue(value, &at_cue)?;
        if cues.last().is_some_and(|before| before.to > cue.from) {
            return Err(format!("{at_cue}.from is before the end of {at}[{}]", index - 1));
        }
        cues.push(cue);
    }
    Ok(cues)
}

fn span(fields: &Map<String, Value>, at: &str) -> Result<(u32, u32), String> {
    let (from, from_path) = required(fields, "from", at)?;
    let (to, to_path) = required(fields, "to", at)?;
    Ok((frames_value(from, &from_path)?, frames_value(to, &to_path)?))
}

fn parse_cue(value: &Value, at: &str) -> Result<Cue, String> {
    let fields = object(value, at)?;
    no_unknown(fields, &["from", "to", "text", "words"], at)?;
    let (from, to) = span(fields, at)?;
    if to <= from {
        return Err(format!("{at}.to must be after its from {from}, got {to}"));
    }
    let (content, path) = required(fields, "text", at)?;
    let content = text(content, &path, 0, MAX_TEXT)?;
    let mut words: Vec<CueWord> = Vec::new();
    let mut after = 0;
    let listed = optional(fields, "words", at).map(|(value, path)| array(value, &path, "words")).transpose()?;
    for (index, value) in listed.unwrap_or_default().iter().enumerate() {
        let at = format!("{at}.words[{index}]");
        let fields = object(value, &at)?;
        no_unknown(fields, &["from", "to", "text"], &at)?;
        let (starts, ends) = span(fields, &at)?;
        if ends < starts {
            return Err(format!("{at}.to must not be before its from {starts}, got {ends}"));
        }
        if starts < from || ends > to {
            return Err(format!("{at} must be inside its cue's frames {from} to {to}, got {starts} to {ends}"));
        }
        if words.last().is_some_and(|before| before.from > starts) {
            return Err(format!("{at}.from is before the word ahead of it"));
        }
        let (word, path) = required(fields, "text", &at)?;
        let word = text(word, &path, 1, MAX_TEXT)?;
        let found = content[after..]
            .find(&word)
            .ok_or_else(|| format!("{path} {word:?} is not in the cue's text after the words ahead of it"))?;
        after += found + word.len();
        words.push(CueWord { from: starts, to: ends, text: word });
    }
    Ok(Cue { from, to, text: content, words })
}

struct Entry<'a> {
    frame: u32,
    value: &'a Value,
    value_at: String,
    easing: Easing,
}

fn parse_track<'a>(value: &'a Value, at: &str, format: Format) -> Result<Vec<Entry<'a>>, String> {
    let list = value.as_array().ok_or_else(|| format!("{at} must be an array of keyframes"))?;
    if list.is_empty() || list.len() > MAX_KEYFRAMES {
        return Err(format!("{at} must hold 1 to {MAX_KEYFRAMES} keyframes, got {}", list.len()));
    }
    let mut entries = Vec::with_capacity(list.len());
    for (index, value) in list.iter().enumerate() {
        let at = format!("{at}[{index}]");
        let fields = object(value, &at)?;
        no_unknown(fields, &["frame", "value", "easing"], &at)?;
        let (frame, path) = required(fields, "frame", &at)?;
        let frame = frames_value(frame, &path)?;
        let (value, value_at) = required(fields, "value", &at)?;
        let easing = optional(fields, "easing", &at)
            .map_or(Ok(Easing::Linear), |(value, path)| easing_value(value, &path, format))?;
        entries.push(Entry { frame, value, value_at, easing });
    }
    entries.sort_by_key(|entry| entry.frame);
    if entries.windows(2).any(|pair| pair[0].frame == pair[1].frame) {
        return Err(format!("{at} holds two keyframes at one frame"));
    }
    Ok(entries)
}

fn parse_keyframes(value: &Value, at: &str, kind: Kind, format: Format) -> Result<Keyframes, String> {
    let mut tracks = Vec::new();
    for (key, value) in object(value, at)? {
        let field = format!("{at}.{key}");
        let property = Property::parse(key).ok_or_else(|| format!("{field} is not a keyframed property"))?;
        format.admit(!property.in_format_1(), &field)?;
        let (min, max) = property.range(kind);
        let mut keyframes = Vec::new();
        for entry in parse_track(value, &field, format)? {
            let value = number(entry.value, &entry.value_at)?;
            keyframes.push(Keyframe { frame: entry.frame, value, easing: entry.easing });
            if property.in_format_1() {
                continue;
            }
            if value < min || value > max {
                return Err(format!("{} must be between {min} and {max}, got {value}", entry.value_at));
            }
            if value == 0.0 && !property.takes_zero() {
                return Err(format!("{} must not be 0", entry.value_at));
            }
        }
        if property.in_format_1() && keyframes.iter().any(|keyframe| keyframe.value < min || keyframe.value > max) {
            return Err(format!("{field} values must be between {min} and {max}"));
        }
        tracks.push((property, keyframes));
    }
    Ok(Keyframes::new(tracks))
}

fn parse_color_keyframes(value: &Value, at: &str, format: Format) -> Result<ColorKeyframes, String> {
    let mut tracks = Vec::new();
    for (key, value) in object(value, at)? {
        let field = format!("{at}.{key}");
        let property = ColorProperty::parse(key).ok_or_else(|| format!("{field} is not a keyframed colour"))?;
        let keyframes = parse_track(value, &field, format)?
            .into_iter()
            .map(|entry| {
                let value = color_value(entry.value, &entry.value_at)?;
                Ok(ColorKeyframe { frame: entry.frame, value, easing: entry.easing })
            })
            .collect::<Result<_, String>>()?;
        tracks.push((property, keyframes));
    }
    Ok(ColorKeyframes::new(tracks))
}

fn parse_transition(value: &Value, at: &str, format: Format) -> Result<Option<Transition>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let fields = object(value, at)?;
    no_unknown(fields, &["kind", "duration", "easing", "delay"], at)?;
    format.admit(fields.contains_key("delay"), &format!("{at}.delay"))?;
    let (kind, path) = required(fields, "kind", at)?;
    let kind = enum_value(
        kind,
        &path,
        TransitionKind::parse,
        "fade, slideUp, slideDown, slideLeft, slideRight, scalePop, blur, wipe or circleIris",
    )?;
    let duration = optional(fields, "duration", at)
        .map_or(Ok(DEFAULT_TRANSITION), |(value, path)| whole_between(value, &path, 1, MAX_TRANSITION, " frames"))?;
    let easing = optional(fields, "easing", at)
        .map_or(Ok(Easing::EaseOut), |(value, path)| easing_value(value, &path, format))?;
    let delay = optional(fields, "delay", at)
        .map_or(Ok(0), |(value, path)| whole_between(value, &path, 0, MAX_TRANSITION, " frames"))?;
    Ok(Some(Transition { kind, duration, delay, easing }))
}

fn parse_guides(value: &Value, at: &str) -> Result<Guides, String> {
    let fields = object(value, at)?;
    no_unknown(fields, &["x", "y"], at)?;
    let axis = |name: &str| -> Result<Vec<f32>, String> {
        let Some((value, path)) = optional(fields, name, at) else { return Ok(Vec::new()) };
        let list = array(value, &path, "numbers")?;
        if list.len() > MAX_GUIDES {
            return Err(format!("{path} holds more than {MAX_GUIDES} guides"));
        }
        list.iter()
            .enumerate()
            .map(|(index, value)| ranged(value, &format!("{path}[{index}]"), -MAX_COORDINATE, MAX_COORDINATE))
            .collect()
    };
    Ok(Guides { x: axis("x")?, y: axis("y")? })
}

fn check_parents(layers: &[Layer]) -> Result<(), String> {
    let places: BTreeMap<&str, usize> =
        layers.iter().enumerate().map(|(index, layer)| (layer.id.as_str(), index)).collect();
    let parent_of = |index: usize| layers[index].parent.as_deref().and_then(|id| places.get(id).copied());
    for (index, layer) in layers.iter().enumerate() {
        let Some(parent) = &layer.parent else { continue };
        let at = format!("layers[{index}].parent");
        let Some(group) = parent_of(index) else { return Err(format!("{at} {parent:?} is not the id of a layer")) };
        if layers[group].kind != Kind::Group {
            return Err(format!("{at} {parent:?} is a {} layer, not a group", layers[group].kind.name()));
        }
        let above = |mut layer: usize| {
            let mut chain = 0;
            while let Some(parent) = parent_of(layer).filter(|parent| *parent > layer) {
                chain += 1;
                if parent == group {
                    return (true, chain);
                }
                layer = parent;
            }
            (false, chain)
        };
        if group <= index || !(index + 1 == group || above(index + 1).0) {
            return Err(format!("{at}: the layers of a group come directly before it, and layers[{index}] does not"));
        }
        let mut depth = 0;
        let mut at_layer = index;
        while let Some(parent) = parent_of(at_layer).filter(|parent| *parent > at_layer) {
            depth += 1;
            at_layer = parent;
        }
        if depth > MAX_NESTING {
            return Err(format!("{at} is {depth} groups deep; the limit is {MAX_NESTING}"));
        }
    }
    Ok(())
}

impl EditDocument {
    pub fn from_value(value: &Value, fps: f64) -> Result<Self, String> {
        Self::read(value, fps, Format::Two)
    }

    fn read(value: &Value, fps: f64, format: Format) -> Result<Self, String> {
        let fields = object(value, "document")?;
        no_unknown(fields, &["layers", "markers", "guides", "props"], "document")?;
        for name in ["guides", "props"] {
            format.admit(fields.contains_key(name), &format!("document.{name}"))?;
        }
        let layers = match fields.get("layers") {
            None | Some(Value::Null) => &[][..],
            Some(value) => value.as_array().ok_or("document.layers must be an array")?,
        };
        if layers.len() > MAX_LAYERS {
            return Err(format!("document.layers holds more than {MAX_LAYERS} layers"));
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut parsed = Vec::with_capacity(layers.len());
        for (index, value) in layers.iter().enumerate() {
            let layer = Layer::from_value(value, &format!("layers[{index}]"), fps, format)?;
            if !ids.insert(layer.id.clone()) {
                return Err(format!("layers[{index}].id {:?} is used by an earlier layer", layer.id));
            }
            parsed.push(layer);
        }
        check_parents(&parsed)?;
        Ok(Self {
            layers: parsed,
            markers: optional(fields, "markers", "document")
                .map_or(Ok(Vec::new()), |(value, path)| parse_markers(value, &path, format))?,
            guides: optional(fields, "guides", "document")
                .map_or(Ok(Guides::default()), |(value, path)| parse_guides(value, &path))?,
            props: optional(fields, "props", "document")
                .map_or(Ok(Map::new()), |(value, path)| object(value, &path).cloned())?,
        })
    }

    pub fn from_json(text: &str, fps: f64) -> Result<Self, String> {
        if text.len() > MAX_DOCUMENT_BYTES {
            return Err(format!("the document is larger than {MAX_DOCUMENT_BYTES} bytes"));
        }
        let value: Value = serde_json::from_str(text).map_err(|error| format!("the document is not JSON: {error}"))?;
        Self::from_value(&value, fps)
    }

    pub fn read_sidecar(text: &str, fps_of: impl Fn(&str) -> f64) -> Result<BTreeMap<String, EditDocument>, String> {
        let value: Value = serde_json::from_str(text).map_err(|error| format!("the sidecar is not JSON: {error}"))?;
        let fields = object(&value, "sidecar")?;
        let format = match fields.get("format").and_then(Value::as_u64) {
            Some(SIDECAR_FORMAT) => Format::One,
            Some(LATEST_SIDECAR_FORMAT) => Format::Two,
            _ => return Err(format!("the sidecar's format must be {SIDECAR_FORMAT} or {LATEST_SIDECAR_FORMAT}")),
        };
        let compositions =
            fields.get("compositions").and_then(Value::as_object).ok_or("the sidecar names no compositions")?;
        let mut out = BTreeMap::new();
        for (id, document) in compositions {
            let document =
                EditDocument::read(document, fps_of(id), format).map_err(|error| format!("{id}: {error}"))?;
            out.insert(id.clone(), document);
        }
        Ok(out)
    }
}
