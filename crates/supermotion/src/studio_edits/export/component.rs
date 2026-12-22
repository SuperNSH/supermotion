use std::collections::BTreeSet;

use super::value::{Value, num, quoted};
use crate::studio_edits::{easing::Easing, model::*};

#[derive(Default)]
pub(super) struct Uses {
    pub(super) kit: BTreeSet<&'static str>,
    pub(super) held: bool,
}

pub(super) struct Component<'a> {
    pub(super) layer: &'a Layer,
    pub(super) uses: &'a mut Uses,
    pub(super) consts: String,
    pub(super) needs_frame: bool,
    silent: bool,
}

pub(super) enum Paint {
    Fixed(Color),
    Code(String),
    None,
}

impl Paint {
    pub(super) fn css(&self) -> String {
        match self {
            Self::Fixed(color) => format!("\"{}\"", color.hex()),
            Self::Code(code) => code.clone(),
            Self::None => "\"none\"".to_owned(),
        }
    }

    pub(super) fn attribute(&self) -> String {
        if let Self::Code(code) = self { format!("{{{code}}}") } else { self.css() }
    }
}

impl Easing {
    fn overshoots(self) -> bool {
        matches!(self, Self::Spring | Self::ElasticOut | Self::Bezier(_))
    }

    pub(super) fn code(self) -> String {
        if let Self::Bezier(bezier) = self {
            let [x1, y1, x2, y2] = bezier.points();
            return format!("Easing.bezier({x1}, {y1}, {x2}, {y2})");
        }
        format!("EASE.{}", self.text())
    }
}

fn keyframes(frames: impl Iterator<Item = (u32, String, Easing)>) -> String {
    let items: Vec<String> = frames
        .map(|(frame, value, easing)| {
            let easing = if easing == Easing::Linear { String::new() } else { format!(", easing: {}", easing.code()) };
            format!("{{ at: {frame}, value: {value}{easing} }}")
        })
        .collect();
    format!("keyframes([{}])", items.join(", "))
}

fn limit(value: f32) -> String {
    if value == f32::MAX { "Infinity".to_owned() } else { num(value) }
}

// why: NSH runs component bodies untracked, so frame-dependent values are read through closures inside the JSX.
impl<'a> Component<'a> {
    pub(super) fn new(layer: &'a Layer, uses: &'a mut Uses, silent: bool) -> Self {
        let mut out = Self { layer, uses, consts: String::new(), needs_frame: false, silent };
        for (property, frames) in layer.keyframes.iter() {
            if !out.reads(property) {
                continue;
            }
            let mut read = keyframes(frames.iter().map(|at| (at.frame, num(at.value), at.easing)));
            if !property.in_format_1() && frames.iter().any(|at| at.easing.overshoots()) {
                out.uses.held = true;
                let (min, max) = property.range(layer.kind);
                read = format!("held({read}, {}, {})", num(min), limit(max));
            }
            out.sampler(property.name(), &read);
            out.needs_frame |= property != Property::Volume;
        }
        for (property, frames) in layer.color_keyframes.iter() {
            let read = keyframes(frames.iter().map(|at| (at.frame, quoted(&at.value.hex()), at.easing)));
            out.sampler(property.name(), &read);
            out.needs_frame = true;
        }
        if out.needs_frame {
            out.uses.kit.insert("useCurrentFrame");
        }
        out
    }

    fn sampler(&mut self, name: &str, read: &str) {
        self.uses.kit.extend(["keyframes", "Easing"]);
        self.consts.push_str(&format!("  const {name}At = {read};\n"));
    }

    fn reads(&self, property: Property) -> bool {
        self.moves(property) && !(self.silent && property == Property::Volume)
    }

    pub(super) fn silent(&self) -> bool {
        self.silent
    }

    pub(super) fn moves(&self, property: Property) -> bool {
        !self.layer.keyframes.of(property).is_empty()
    }

    pub(super) fn value(&self, property: Property) -> Value {
        if self.reads(property) {
            return Value::Code(format!("{}At(frame())", property.name()));
        }
        let layer = self.layer;
        let (style, text) = (layer.box_style.as_ref(), layer.text.as_ref());
        if let Some(index) = Property::CORNERS.iter().position(|corner| *corner == property) {
            let own = style.and_then(|style| style.corners[index]);
            return own.map_or_else(|| self.value(Property::Radius), Value::Fixed);
        }
        Value::Fixed(match property {
            Property::X => layer.x,
            Property::Y => layer.y,
            Property::Scale => layer.scale,
            Property::Rotation => layer.rotation,
            Property::Opacity => layer.opacity,
            Property::Width => layer.width,
            Property::Height => layer.height,
            Property::ScaleX => layer.scale_x,
            Property::ScaleY => layer.scale_y,
            Property::Blur => layer.blur,
            Property::Radius
            | Property::RadiusTopLeft
            | Property::RadiusTopRight
            | Property::RadiusBottomRight
            | Property::RadiusBottomLeft => style.and_then(|style| style.radius).unwrap_or(0.0),
            Property::FramingX => layer.framing.at.x,
            Property::FramingY => layer.framing.at.y,
            Property::FramingZoom => layer.framing.zoom,
            Property::StrokeWidth => {
                style.map(|style| style.stroke_width).or(text.map(|text| text.stroke_width)).unwrap_or(0.0)
            }
            Property::FontSize => text.map_or(0.0, |text| text.font_size),
            Property::LetterSpacing => text.map_or(0.0, |text| text.letter_spacing),
            Property::Volume => layer.media.as_ref().map_or(1.0, |media| media.volume),
            Property::Brightness => layer.filters.brightness,
            Property::Contrast => layer.filters.contrast,
            Property::Saturate => layer.filters.saturate,
            Property::Hue => layer.filters.hue,
        })
    }

    pub(super) fn color(&self, property: ColorProperty) -> Option<Paint> {
        if !self.layer.color_keyframes.of(property).is_empty() {
            return Some(Paint::Code(format!("{}At(frame())", property.name())));
        }
        let (style, text) = (self.layer.box_style.as_ref(), self.layer.text.as_ref());
        match property {
            ColorProperty::Fill => style?.fill.as_ref()?.solid(),
            ColorProperty::Stroke => style.map_or_else(|| text.and_then(|text| text.stroke), |style| style.stroke),
            ColorProperty::Color => text.map(|text| text.color),
        }
        .map(Paint::Fixed)
    }

    pub(super) fn border(&self) -> Option<(Paint, Value)> {
        let color = self.color(ColorProperty::Stroke)?;
        let width = self.value(Property::StrokeWidth);
        (!width.is(0.0)).then_some((color, width))
    }

    pub(super) fn progress(&mut self, transition: &Transition, out: bool) -> String {
        let length = self.layer.duration;
        let delay = transition.delay.min(length.saturating_sub(1));
        let window = transition.duration.min(length - delay);
        let (start, name) = if out { (length - delay - window, "leave") } else { (delay, "enter") };
        self.needs_frame = true;
        self.uses.kit.extend(["interpolate", "Easing", "useCurrentFrame"]);
        let eased = format!(
            "{{ easing: {}, extrapolateLeft: \"clamp\", extrapolateRight: \"clamp\" }}",
            transition.easing.code()
        );
        let call = format!("interpolate(frame(), [{start}, {}], [0, 1], {eased})", start + window);
        self.consts.push_str(&format!("  const {name} = () => {}{call};\n", if out { "1 - " } else { "" }));
        format!("{name}()")
    }
}
