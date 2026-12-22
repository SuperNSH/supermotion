use std::collections::BTreeMap;

use nsh_core::{BlendMode, TextTransform};
use serde_json::{Map, Value, json};

use super::{LATEST_SIDECAR_FORMAT, SIDECAR_FORMAT, easing::Easing, model::*};

pub(super) fn f32_value(number: f32) -> Value {
    let shortest = format!("{}", if number == 0.0 { 0.0 } else { number });
    let value: f64 = shortest.parse().unwrap_or(0.0);
    if value.fract() == 0.0 && value.abs() < 9.0e15 { json!(value as i64) } else { json!(value) }
}

fn f64_value(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 9.0e15 { json!(number as i64) } else { json!(number) }
}

fn set<T: PartialEq>(out: &mut Map<String, Value>, name: &str, value: T, default: T, write: impl Fn(T) -> Value) {
    if value != default {
        out.insert(name.to_owned(), write(value));
    }
}

fn hex(color: Color) -> Value {
    json!(color.hex())
}

impl Fill {
    pub(super) fn value(&self) -> Value {
        match self {
            Self::Solid(color) => json!(color.hex()),
            Self::Gradient(gradient) => json!({
                "angle": f32_value(gradient.angle),
                "stops": gradient.stops.iter().map(|stop| json!({ "at": f32_value(stop.at), "color": stop.color.hex() })).collect::<Vec<_>>(),
            }),
        }
    }
}

impl Marker {
    pub(super) fn to_value(&self) -> Value {
        let mut marker = json!({ "frame": self.frame, "label": self.label });
        if let Some(color) = self.color {
            marker["color"] = json!(color.name());
        }
        marker
    }
}

impl Filters {
    fn value(self) -> Value {
        let default = Self::default();
        let mut out = Map::new();
        for (name, value, default) in [
            ("brightness", self.brightness, default.brightness),
            ("contrast", self.contrast, default.contrast),
            ("saturate", self.saturate, default.saturate),
            ("hue", self.hue, default.hue),
            ("grayscale", self.grayscale, default.grayscale),
            ("sepia", self.sepia, default.sepia),
            ("invert", self.invert, default.invert),
        ] {
            set(&mut out, name, value, default, f32_value);
        }
        Value::Object(out)
    }
}

impl Mask {
    fn value(self) -> Value {
        let mut out = Map::new();
        out.insert("shape".to_owned(), json!(self.shape.name()));
        for (name, value) in [("x", self.x), ("y", self.y), ("width", self.width), ("height", self.height)] {
            out.insert(name.to_owned(), f32_value(value));
        }
        set(&mut out, "radius", self.radius, 0.0, f32_value);
        set(&mut out, "feather", self.feather, 0.0, f32_value);
        set(&mut out, "invert", self.invert, false, Value::Bool);
        Value::Object(out)
    }
}

impl UnitAnimation {
    fn value(self) -> Value {
        json!({
            "kind": self.kind.name(),
            "unit": self.unit.name(),
            "duration": self.duration,
            "stagger": self.stagger,
            "easing": self.easing.text(),
        })
    }
}

impl TextAnimation {
    fn value(self) -> Value {
        let mut out = Map::new();
        for (name, animation) in [("in", self.enter), ("out", self.exit)] {
            if let Some(animation) = animation {
                out.insert(name.to_owned(), animation.value());
            }
        }
        Value::Object(out)
    }
}

impl Cue {
    fn value(&self) -> Value {
        let mut cue = json!({ "from": self.from, "to": self.to, "text": self.text });
        if !self.words.is_empty() {
            cue["words"] =
                self.words.iter().map(|word| json!({ "from": word.from, "to": word.to, "text": word.text })).collect();
        }
        cue
    }
}

impl Layer {
    fn format_2_fields(&self) -> Map<String, Value> {
        let mut out = Map::new();
        if let Some(parent) = &self.parent {
            out.insert("parent".to_owned(), json!(parent));
        }
        if let Some(label) = self.label {
            out.insert("label".to_owned(), json!(label.name()));
        }
        set(&mut out, "scaleX", self.scale_x, 1.0, f32_value);
        set(&mut out, "scaleY", self.scale_y, 1.0, f32_value);
        set(&mut out, "filters", self.filters, Filters::default(), Filters::value);
        if let Some(mask) = self.mask {
            out.insert("mask".to_owned(), mask.value());
        }
        if !self.color_keyframes.is_empty() {
            out.insert("colorKeyframes".to_owned(), color_keyframes_value(&self.color_keyframes));
        }
        if let Some(text) = &self.text {
            if let Some(stroke) = text.stroke {
                out.insert("textStroke".to_owned(), hex(stroke));
            }
            set(&mut out, "textStrokeWidth", text.stroke_width, 0.0, f32_value);
            set(&mut out, "verticalAlign", text.vertical_align, self.kind.default_vertical_align(), |align| {
                json!(align.name())
            });
            set(&mut out, "textAnimation", text.animation, TextAnimation::default(), TextAnimation::value);
        }
        if let Some(captions) = &self.captions {
            out.insert("cues".to_owned(), captions.cues.iter().map(Cue::value).collect());
            set(&mut out, "captionStyle", captions.style, CaptionStyle::Plain, |style| json!(style.name()));
            set(&mut out, "activeColor", captions.active_color, DEFAULT_ACTIVE_COLOR, hex);
        }
        if let Some(media) = &self.media {
            let default = Media::default();
            set(&mut out, "trim", media.trim, default.trim, f64_value);
            set(&mut out, "rate", media.rate, default.rate, f64_value);
            set(&mut out, "loop", media.looped, default.looped, Value::Bool);
            set(&mut out, "volume", media.volume, default.volume, f32_value);
            set(&mut out, "muted", media.muted, default.muted, Value::Bool);
            set(&mut out, "fadeIn", media.fade_in, default.fade_in, |frames| json!(frames));
            set(&mut out, "fadeOut", media.fade_out, default.fade_out, |frames| json!(frames));
            set(&mut out, "pan", media.pan, default.pan, f32_value);
        }
        out
    }

    fn fits_format_1(&self) -> bool {
        self.kind.in_format_1()
            && self.format_2_fields().is_empty()
            && [self.transition_in, self.transition_out].iter().flatten().all(|edge| edge.easing.in_format_1())
            && self.keyframes.0.iter().all(|(property, frames)| {
                property.in_format_1() && frames.iter().all(|keyframe| keyframe.easing.in_format_1())
            })
    }

    pub fn to_value(&self) -> Value {
        let mut layer = json!({
            "id": self.id,
            "kind": self.kind.name(),
            "name": self.name,
            "visible": self.visible,
            "locked": self.locked,
            "from": self.from,
            "duration": self.duration,
            "x": f32_value(self.x),
            "y": f32_value(self.y),
            "width": f32_value(self.width),
            "height": f32_value(self.height),
            "rotation": f32_value(self.rotation),
            "opacity": f32_value(self.opacity),
            "scale": f32_value(self.scale),
            "shadow": match self.shadow {
                Some(shadow) => json!({
                    "color": shadow.color.hex(),
                    "x": f32_value(shadow.x),
                    "y": f32_value(shadow.y),
                    "blur": f32_value(shadow.blur),
                }),
                None => Value::Null,
            },
            "keyframes": keyframes_value(&self.keyframes),
            "transitionIn": self.transition_in.map_or(Value::Null, transition_value),
            "transitionOut": self.transition_out.map_or(Value::Null, transition_value),
        });
        if self.blend != BlendMode::Normal {
            layer["blend"] = json!(self.blend.name());
        }
        if self.blur > 0.0 {
            layer["blur"] = f32_value(self.blur);
        }
        if self.backdrop_blur > 0.0 {
            layer["backdropBlur"] = f32_value(self.backdrop_blur);
        }
        if let Some(text) = &self.text {
            if self.kind.has_text() {
                layer["text"] = json!(text.text);
            }
            layer["fontFamily"] = json!(text.font_family);
            layer["fontSize"] = f32_value(text.font_size);
            layer["fontWeight"] = json!(text.font_weight);
            layer["letterSpacing"] = f32_value(text.letter_spacing);
            layer["lineHeight"] = f32_value(text.line_height);
            layer["align"] = json!(text.align.name());
            layer["color"] = json!(text.color.hex());
            if text.style != FontStyle::Normal {
                layer["fontStyle"] = json!(text.style.name());
            }
            if text.transform != TextTransform::None {
                layer["textTransform"] = json!(transform_name(text.transform));
            }
            if text.decoration != Decoration::None {
                layer["textDecoration"] = json!(text.decoration.name());
            }
            if let Some(max_width) = text.max_width {
                layer["maxWidth"] = f32_value(max_width);
            }
        }
        if let Some(style) = &self.box_style {
            layer["fill"] = style.fill.as_ref().map_or(Value::Null, Fill::value);
            layer["stroke"] = style.stroke.map_or(Value::Null, |color| json!(color.hex()));
            layer["strokeWidth"] = f32_value(style.stroke_width);
            if let Some(radius) = style.radius {
                layer["radius"] = f32_value(radius);
            }
        }
        if let Some(shape) = self.shape {
            layer["shape"] = json!(shape.name());
            match shape {
                Shape::Star => {
                    layer["starPoints"] = json!(self.star_points);
                    layer["starInner"] = f32_value(self.star_inner);
                }
                Shape::Arrow => {
                    layer["headLength"] = f32_value(self.head_length);
                    layer["headAngle"] = f32_value(self.head_angle);
                }
                _ => {}
            }
        }
        if let Some(padding) = self.padding {
            layer["padding"] = f32_value(padding);
        }
        if let Some(src) = &self.src {
            layer["src"] = json!(src);
            if self.kind.fits_media() {
                layer["fit"] = json!(self.fit.name());
            }
        }
        if let Value::Object(fields) = &mut layer {
            fields.extend(self.format_2_fields());
        }
        layer
    }
}

pub(super) fn transform_name(transform: TextTransform) -> &'static str {
    match transform {
        TextTransform::None => "none",
        TextTransform::Uppercase => "uppercase",
        TextTransform::Lowercase => "lowercase",
        TextTransform::Capitalize => "capitalize",
    }
}

fn keyframe_value(frame: u32, value: Value, easing: Easing) -> Value {
    json!({ "frame": frame, "value": value, "easing": easing.text() })
}

fn keyframes_value(keyframes: &Keyframes) -> Value {
    let track = |frames: &[Keyframe]| -> Value {
        frames
            .iter()
            .map(|keyframe| keyframe_value(keyframe.frame, f32_value(keyframe.value), keyframe.easing))
            .collect()
    };
    Value::Object(keyframes.0.iter().map(|(property, frames)| (property.name().to_owned(), track(frames))).collect())
}

fn color_keyframes_value(keyframes: &ColorKeyframes) -> Value {
    let track = |frames: &[ColorKeyframe]| -> Value {
        frames.iter().map(|keyframe| keyframe_value(keyframe.frame, hex(keyframe.value), keyframe.easing)).collect()
    };
    Value::Object(keyframes.0.iter().map(|(property, frames)| (property.name().to_owned(), track(frames))).collect())
}

fn transition_value(transition: Transition) -> Value {
    json!({ "kind": transition.kind.name(), "duration": transition.duration, "easing": transition.easing.text() })
}

impl EditDocument {
    pub fn to_value(&self) -> Value {
        let mut document = json!({ "layers": self.layers.iter().map(Layer::to_value).collect::<Vec<_>>() });
        if !self.markers.is_empty() {
            document["markers"] = self.markers.iter().map(Marker::to_value).collect();
        }
        if self.guides != Guides::default() {
            let axis = |values: &[f32]| values.iter().map(|value| f32_value(*value)).collect::<Vec<_>>();
            document["guides"] = json!({ "x": axis(&self.guides.x), "y": axis(&self.guides.y) });
        }
        if !self.props.is_empty() {
            document["props"] = Value::Object(self.props.clone());
        }
        document
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn format(&self) -> u64 {
        let fits_format_1 = self.guides == Guides::default()
            && self.props.is_empty()
            && self.markers.iter().all(|marker| marker.color.is_none())
            && self.layers.iter().all(Layer::fits_format_1);
        if fits_format_1 { SIDECAR_FORMAT } else { LATEST_SIDECAR_FORMAT }
    }

    pub fn sidecar_value(compositions: &BTreeMap<String, EditDocument>) -> Value {
        json!({
            "format": compositions.values().map(Self::format).max().unwrap_or(SIDECAR_FORMAT),
            "compositions": compositions.iter().map(|(id, document)| (id, document.to_value())).collect::<BTreeMap<_, _>>(),
        })
    }
}
