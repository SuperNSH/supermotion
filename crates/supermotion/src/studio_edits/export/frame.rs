use super::{
    component::Component,
    value::{Offset, Value, as_written, literal, num, smaller},
};
use crate::studio_edits::{eval::empty_text, model::*};

pub(super) const CSS_BLUR_RADIUS_PER_SIGMA: f32 = 1.0;
const FEATHER_REACH: f64 = 1.5;
const INVERTED_MASK_MARGIN: f64 = INVERTED_MASK_REACH as f64;

pub(super) enum TsxClip {
    Wipe(String),
    Iris(String, String),
}

pub(super) struct TsxMask {
    left: Value,
    top: Value,
    width: Value,
    height: Value,
    matte: String,
}

pub(super) struct Frame {
    pub(super) style: Vec<String>,
    pub(super) filter: Option<String>,
    pub(super) casts: bool,
    pub(super) blend: Option<String>,
    pub(super) clips: Vec<TsxClip>,
    pub(super) mask: Option<TsxMask>,
    pub(super) size: (Value, Value),
}

pub(super) fn shadow_css(shadow: Shadow) -> String {
    let side = if shadow.inset { "inset " } else { "" };
    format!("{side}{}px {}px {}px {}", num(shadow.x), num(shadow.y), num(shadow.blur), shadow.color.hex())
}

pub(super) fn box_shadow(shadows: impl Iterator<Item = Shadow>) -> Option<String> {
    let list: Vec<String> = shadows.map(shadow_css).collect();
    (!list.is_empty()).then(|| format!("boxShadow: \"{}\"", list.join(", ")))
}

pub(super) fn percentages(x: &Value, y: &Value) -> String {
    let percent = |value: &Value| match value {
        Value::Fixed(value) => format!("{}%", num((as_written(*value) * 100.0) as f32)),
        Value::Code(code) => format!("${{{code} * 100}}%"),
    };
    let both = format!("{} {}", percent(x), percent(y));
    let quote = if both.contains("${") { '`' } else { '"' };
    format!("{quote}{both}{quote}")
}

fn gradient_css(gradient: &Gradient) -> String {
    let stops: Vec<String> =
        gradient.stops.iter().map(|stop| format!("{} {}%", stop.color.hex(), num(stop.at * 100.0))).collect();
    format!("linear-gradient({}deg, {})", num(gradient.angle), stops.join(", "))
}

pub(super) fn radius_props(code: &Component<'_>, border: &Value) -> Vec<String> {
    let Some(style) = code.layer.box_style.as_ref().filter(|style| style.radius.is_some()) else { return Vec::new() };
    let inside = |radius: Value| match (radius, border) {
        (radius, Value::Fixed(0.0)) => radius.code(),
        (Value::Fixed(radius), Value::Fixed(border)) => num((as_written(radius) - as_written(*border)).max(0.0) as f32),
        (radius, border) => format!("Math.max({} - {}, 0)", radius.code(), border.code()),
    };
    if style.corners.iter().all(Option::is_none) && !Property::CORNERS.into_iter().any(|corner| code.moves(corner)) {
        return vec![format!("borderRadius: {}", inside(radius(code)))];
    }
    ["borderTopLeftRadius", "borderTopRightRadius", "borderBottomRightRadius", "borderBottomLeftRadius"]
        .into_iter()
        .zip(Property::CORNERS)
        .map(|(name, corner)| format!("{name}: {}", inside(code.value(corner))))
        .collect()
}

fn radius(code: &Component<'_>) -> Value {
    smaller(&[code.value(Property::Radius), code.value(Property::Width).half(), code.value(Property::Height).half()])
}

fn align(layer: &Layer) -> Option<String> {
    if matches!(layer.kind, Kind::Shape | Kind::Group) {
        return None;
    }
    let align = match &layer.text {
        Some(text) if layer.kind != Kind::Badge => text.vertical_align,
        _ => VerticalAlign::Middle,
    };
    let place = match align {
        VerticalAlign::Top => "flex-start",
        VerticalAlign::Middle => "center",
        VerticalAlign::Bottom => "flex-end",
    };
    Some(format!("justifyContent: \"{place}\""))
}

pub(super) fn box_props(code: &Component<'_>) -> Vec<String> {
    let layer = code.layer;
    let mut props = Vec::new();
    let labelled = layer.kind == Kind::Badge && !empty_text(layer);
    let filled = labelled || (layer.kind == Kind::Shape && layer.shape == Some(Shape::Rect));
    let pictured = matches!(layer.kind, Kind::Image | Kind::Video);
    if filled {
        let fill = layer.box_style.as_ref().and_then(|style| style.fill.as_ref());
        if let Some(color) = code.color(ColorProperty::Fill) {
            props.push(format!("backgroundColor: {}", color.css()));
        } else if let Some(Fill::Gradient(gradient)) = fill {
            props.push(format!("backgroundImage: \"{}\"", gradient_css(gradient)));
        }
    }
    if pictured {
        props.push("overflow: \"hidden\"".to_owned());
    }
    if filled || pictured {
        props.extend(radius_props(code, &Value::Fixed(0.0)));
        if let Some((color, width)) = code.border() {
            props.push(format!("borderWidth: {}", width.code()));
            props.push(format!("borderColor: {}", color.css()));
        }
        props.extend(box_shadow(layer.shadows.iter().copied().filter(|shadow| filled || !shadow.inset)));
    }
    if filled && layer.backdrop_blur > 0.0 {
        props.push(format!("backdropFilter: \"blur({}px)\"", num(layer.backdrop_blur * CSS_BLUR_RADIUS_PER_SIGMA)));
    }
    if labelled {
        props.push(format!("padding: {}", num(layer.padding.unwrap_or(0.0))));
        if let Some(max_width) = layer.text.as_ref().and_then(|text| text.max_width) {
            props.push(format!("maxWidth: {}", num(max_width)));
        }
    }
    props.extend(align(layer));
    props
}

pub(super) fn filters(code: &Component<'_>) -> Vec<String> {
    let layer = code.layer;
    let mut parts = Vec::new();
    if layer.casts_as_a_whole() {
        parts.extend(layer.shadows.iter().map(|shadow| format!("drop-shadow({})", shadow_css(*shadow))));
    }
    let resting = Filters::default();
    for filter in layer.filter_order.0 {
        let value = match filter {
            FilterName::Brightness => code.value(Property::Brightness),
            FilterName::Contrast => code.value(Property::Contrast),
            FilterName::Saturate => code.value(Property::Saturate),
            FilterName::Hue => code.value(Property::Hue),
            FilterName::Grayscale | FilterName::Sepia | FilterName::Invert => Value::Fixed(layer.filters.of(filter)),
        };
        let (name, unit) = if filter == FilterName::Hue { ("hue-rotate", "deg") } else { (filter.name(), "") };
        if !value.is(resting.of(filter)) {
            parts.push(format!("{name}({}{unit})", literal(&value.code())));
        }
    }
    parts
}

struct Span {
    from: Value,
    length: Value,
    at: String,
    extent: Value,
}

fn mask_span(code: &mut Component<'_>, name: &str, (start, extent): (f32, f32), size: Value, mask: Mask) -> Span {
    let (start, extent) = (as_written(start), as_written(extent));
    let spread = as_written(mask.feather) * FEATHER_REACH;
    let single = |value: f64| num(value as f32);
    let size = match size {
        Value::Fixed(size) => {
            let size = as_written(size);
            let (from, to) = if mask.invert {
                (-INVERTED_MASK_MARGIN, size.ceil() + INVERTED_MASK_MARGIN)
            } else {
                ((size * start - spread).floor(), (size * (start + extent) + spread).ceil())
            };
            return Span {
                from: Value::Fixed(from as f32),
                length: Value::Fixed((to - from) as f32),
                at: single(size * start - from),
                extent: Value::Fixed((size * extent) as f32),
            };
        }
        Value::Code(size) => size,
    };
    let (from, to) = if mask.invert {
        (format!("-{INVERTED_MASK_MARGIN}"), format!("Math.ceil({size}) + {INVERTED_MASK_MARGIN}"))
    } else {
        (
            format!("Math.floor({size} * {} - {})", single(start), single(spread)),
            format!("Math.ceil({size} * {} + {})", single(start + extent), single(spread)),
        )
    };
    code.consts.push_str(&format!("  const mask{name}From = () => {from};\n"));
    code.consts.push_str(&format!("  const mask{name}Length = () => {to} - mask{name}From();\n"));
    Span {
        from: Value::Code(format!("mask{name}From()")),
        length: Value::Code(format!("mask{name}Length()")),
        at: format!("{size} * {} - mask{name}From()", single(start)),
        extent: Value::Code(format!("{size} * {}", single(extent))),
    }
}

pub(super) fn mask(code: &mut Component<'_>, mask: Mask) -> TsxMask {
    let (width, height) = (code.value(Property::Width), code.value(Property::Height));
    let x = mask_span(code, "X", (mask.x, mask.width), width, mask);
    let y = mask_span(code, "Y", (mask.y, mask.height), height, mask);
    code.uses.kit.insert("Layer");
    let mut style = vec![format!(
        "position: \"absolute\", left: {}, top: {}, width: {}, height: {}",
        x.at,
        y.at,
        x.extent.code(),
        y.extent.code()
    )];
    let blur = (mask.feather > 0.0)
        .then(|| format!("filter: \"blur({}px)\"", num(mask.feather / 2.0 * CSS_BLUR_RADIUS_PER_SIGMA)));
    let (half_w, half_h) = (x.extent.half(), y.extent.half());
    let element = match mask.shape {
        MaskShape::Ellipse => {
            code.uses.kit.insert("Ellipse");
            style.extend(blur);
            let (rx, ry) = (half_w.code(), half_h.code());
            format!(
                "<View style={{{{ {} }}}}><Ellipse cx={{{rx}}} cy={{{ry}}} radiusX={{{rx}}} radiusY={{{ry}}} fill=\"#ffffff\" stroke=\"none\" /></View>",
                style.join(", ")
            )
        }
        MaskShape::Rect => {
            style.push("backgroundColor: \"#ffffff\"".to_owned());
            if mask.radius > 0.0 {
                style.push(format!("borderRadius: {}", smaller(&[Value::Fixed(mask.radius), half_w, half_h]).code()));
            }
            style.extend(blur);
            format!("<View style={{{{ {} }}}} />", style.join(", "))
        }
    };
    let invert = if mask.invert { ", invert: true" } else { "" };
    TsxMask {
        left: x.from,
        top: y.from,
        width: x.length,
        height: y.length,
        matte: format!("{{ element: {element}{invert} }}"),
    }
}

pub(super) fn reindented(child: &str, indent: &str) -> String {
    child.split('\n').map(|line| format!("{indent}{line}")).collect::<Vec<_>>().join("\n")
}

fn view(indent: &str, props: &[String], children: &[String]) -> String {
    let mut out = format!("<View\n{indent}  style={{{{\n");
    for prop in props {
        out.push_str(&format!("{indent}    {prop},\n"));
    }
    out.push_str(&format!("{indent}  }}}}\n{indent}"));
    if children.is_empty() {
        return out + "/>";
    }
    out.push_str(">\n");
    for child in children {
        out.push_str(&format!("{}\n", reindented(child, &format!("{indent}  "))));
    }
    format!("{out}{indent}</View>")
}

impl TsxClip {
    fn open(&self, origin: &mut (Offset, Offset), (width, height): &(Value, Value)) -> String {
        match self {
            Self::Wipe(expression) => {
                let (left, top) = (origin.0.code(), origin.1.code());
                *origin = (Offset::at(0.0), Offset::at(0.0));
                format!(
                    "<View style={{{{ position: \"absolute\", left: {left}, top: {top}, width: {}, height: {}, clipPath: {expression} }}}}>",
                    width.code(),
                    height.code()
                )
            }
            Self::Iris(iris, progress) => {
                let call = format!("{iris}()");
                let centered = |origin: &Offset, extent: &Value| {
                    origin.clone().add(extent.half().offset()).add(Offset::term(false, call.clone())).code()
                };
                let (left, top) = (centered(&origin.0, width), centered(&origin.1, height));
                let back = |extent: &Value| extent.half().offset().negated().add(Offset::term(true, call.clone()));
                *origin = (back(width), back(height));
                format!(
                    "<View style={{{{ position: \"absolute\", left: {left}, top: {top}, borderRadius: {call}, width: {call} * 2, height: {call} * 2, overflow: {progress} < 1 ? \"hidden\" : \"visible\" }}}}>"
                )
            }
        }
    }
}

impl TsxMask {
    fn open(&self, left: &str, top: &str) -> String {
        format!(
            "<Layer style={{{{ position: \"absolute\", left: {left}, top: {top}, width: {}, height: {} }}}} matte={{{}}}>",
            self.width.code(),
            self.height.code(),
            self.matte
        )
    }

    fn back(&self) -> (Offset, Offset) {
        (self.left.offset().negated(), self.top.offset().negated())
    }
}

pub(super) fn layer_jsx(indent: &str, frame: Frame, content: Vec<String>, children: &[String]) -> String {
    let Frame { mut style, filter, casts, blend, clips, mask, size } = frame;
    if clips.is_empty() && mask.is_none() {
        style.extend(filter);
        style.extend(blend);
        style.extend(content);
        return format!("{indent}{}\n", view(indent, &style, children));
    }
    let (around, inside) = if mask.is_some() || casts { (None, filter) } else { (filter, None) };
    style.extend(around);
    style.extend(blend);
    let mut out = format!("{indent}<View\n{indent}  style={{{{\n");
    for prop in &style {
        out.push_str(&format!("{indent}    {prop},\n"));
    }
    out.push_str(&format!("{indent}  }}}}\n{indent}>\n"));
    let mut origin = (Offset::at(0.0), Offset::at(0.0));
    let mut level = indent.to_owned();
    let mut closing = Vec::new();
    for clip in &clips {
        out.push_str(&format!("{level}  {}\n", clip.open(&mut origin, &size)));
        level.push_str("    ");
        closing.push("</View>");
    }
    let mut deepest = vec!["position: \"absolute\"".to_owned()];
    if let Some(mask) = &mask {
        let at = |origin: Offset, start: &Value| origin.add(start.offset()).code();
        let (left, top) = (at(origin.0, &mask.left), at(origin.1, &mask.top));
        out.push_str(&format!("{level}  {}\n", mask.open(&left, &top)));
        level.push_str("    ");
        closing.push("</Layer>");
        origin = mask.back();
    }
    deepest.extend([
        format!("left: {}", origin.0.code()),
        format!("top: {}", origin.1.code()),
        format!("width: {}", size.0.code()),
        format!("height: {}", size.1.code()),
    ]);
    deepest.extend(inside);
    deepest.extend(content);
    let inner = format!("{level}  ");
    out.push_str(&format!("{inner}{}\n", view(&inner, &deepest, children)));
    for tag in closing.into_iter().rev() {
        level.truncate(level.len() - 2);
        out.push_str(&format!("{level}{tag}\n"));
    }
    format!("{out}{indent}</View>\n")
}

// why: only the painter measures a badge, so a badge that changes size grows its plate by layout and clips from the stored halves.
pub(super) fn badge_jsx(
    indent: &str,
    frame: Frame,
    clip_paths: [Option<String>; 2],
    plate: Vec<String>,
    text: String,
) -> String {
    let Frame { mut style, filter, blend, mask, size, .. } = frame;
    let [enter, leave] = clip_paths;
    let (outer, inner_clip) = if enter.is_some() { (enter, leave) } else { (leave, None) };
    if mask.is_none() {
        style.extend(filter.clone());
    } else {
        style.extend([format!("minWidth: {}", size.0.code()), format!("minHeight: {}", size.1.code())]);
    }
    style.extend(blend);
    style.extend(outer.map(|clip| format!("clipPath: {clip}")));
    let inner = format!("{indent}  ");
    let deep = if inner_clip.is_some() { format!("{inner}  ") } else { inner.clone() };
    let plate_indent = if mask.is_some() { format!("{deep}    ") } else { deep.clone() };
    let least = [format!("minWidth: {}", size.0.code()), format!("minHeight: {}", size.1.code())];
    let mut body = view(&plate_indent, &[Vec::from(least), plate].concat(), &[text]);
    if let Some(mask) = &mask {
        let (left, top) = mask.back();
        let mut at = vec!["position: \"absolute\"".to_owned(), format!("left: {}, top: {}", left.code(), top.code())];
        at.extend(filter);
        body = format!(
            "{}\n{deep}  <View style={{{{ {} }}}}>\n{plate_indent}{body}\n{deep}  </View>\n{deep}</Layer>",
            mask.open(&mask.left.code(), &mask.top.code()),
            at.join(", ")
        );
    }
    if let Some(clip) = inner_clip {
        let inner_style = if mask.is_some() {
            format!("position: \"absolute\", left: 0, top: 0, width: \"100%\", height: \"100%\", clipPath: {clip}")
        } else {
            format!("clipPath: {clip}")
        };
        body = format!("<View style={{{{ {inner_style} }}}}>\n{deep}{body}\n{inner}</View>");
    }
    let mut out = format!("{indent}<View\n{indent}  style={{{{\n");
    for prop in &style {
        out.push_str(&format!("{indent}    {prop},\n"));
    }
    format!("{out}{indent}  }}}}\n{indent}>\n{inner}{body}\n{indent}</View>\n")
}
