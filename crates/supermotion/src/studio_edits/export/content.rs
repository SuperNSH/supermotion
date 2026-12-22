use nsh_core::TextTransform;

use super::{
    component::{Component, Paint},
    frame::{box_shadow, percentages, radius_props, shadow_css},
    value::{Value, literal, num, quoted, smaller},
};
use crate::studio_edits::{model::*, write::transform_name};

pub(super) fn children(code: &mut Component<'_>, nested: Vec<String>) -> Vec<String> {
    let layer = code.layer;
    match layer.kind {
        Kind::Shape if layer.shape == Some(Shape::Rect) => Vec::new(),
        Kind::Shape => vec![shape(code)],
        Kind::Image => framed(code, image),
        Kind::Video => framed(code, video),
        Kind::Audio => vec![audio(code)],
        Kind::Caption => vec![caption(code)],
        Kind::Group => nested,
        Kind::Text | Kind::Badge => vec![text(code)],
    }
}

fn text_props(code: &Component<'_>, wraps: bool) -> String {
    let layer = code.layer;
    let text = layer.text.as_ref().expect("a text");
    let mut props = Vec::new();
    // why: the painter lays a text out at its max width inside the layer's own box and transforms that box.
    if wraps {
        let width = code.value(Property::Width);
        let width = text.max_width.map_or(width.clone(), |max| smaller(&[width, Value::Fixed(max)]));
        props.push(format!("width: {}", width.code()));
    }
    let size = code.value(Property::FontSize);
    props.extend([
        format!("fontSize: {}", size.code()),
        format!("fontFamily: {}", quoted(&text.font_family)),
        format!("fontWeight: {}", text.font_weight),
    ]);
    if text.style != FontStyle::Normal {
        props.push(format!("fontStyle: \"{}\"", text.style.name()));
    }
    if text.transform != TextTransform::None {
        props.push(format!("textTransform: \"{}\"", transform_name(text.transform)));
    }
    if text.decoration != Decoration::None {
        props.push(format!("textDecorationLine: \"{}\"", text.decoration.name()));
    }
    let spacing = code.value(Property::LetterSpacing);
    if !spacing.is(0.0) {
        props.push(format!("letterSpacing: {}", spacing.code()));
    }
    // why: nsh reads a numeric lineHeight as points (nsh-core's line_height_numbers_are_points), not as a multiple of the font size.
    props.push(match size {
        Value::Fixed(size) => format!("lineHeight: {}", num(size * text.line_height)),
        Value::Code(size) => format!("lineHeight: {size} * {}", num(text.line_height)),
    });
    props.push(format!("textAlign: \"{}\"", text.align.name()));
    props.push(format!("color: {}", code.color(ColorProperty::Color).expect("a text colour").css()));
    if let Some(shadow) = layer.own_shadow() {
        props.push(format!("textShadow: \"{}\"", shadow_css(shadow)));
    }
    props.join(", ")
}

fn outline(code: &Component<'_>) -> String {
    let outline = if code.layer.kind.has_box() {
        let text = code.layer.text.as_ref().and_then(TextStyle::outline);
        text.map(|(color, width)| (Paint::Fixed(color), Value::Fixed(width)))
    } else {
        code.border()
    };
    outline
        .map(|(color, width)| format!(" outline={{{{ color: {}, width: {} }}}}", color.css(), width.code()))
        .unwrap_or_default()
}

fn motion(name: &str, motion: Option<UnitAnimation>) -> String {
    let Some(motion) = motion else { return String::new() };
    format!(
        " {name}={{{{ kind: \"{}\", unit: \"{}\", duration: {}, stagger: {}, easing: {} }}}}",
        motion.kind.name(),
        motion.unit.name(),
        motion.duration,
        motion.stagger,
        motion.easing.code()
    )
}

fn text(code: &mut Component<'_>) -> String {
    let layer = code.layer;
    let own = layer.text.as_ref().expect("a text");
    let words = quoted(&own.text);
    let free = layer.kind == Kind::Text;
    let outline = outline(code);
    let TextAnimation { enter, exit } = own.animation;
    let moves = motion("enter", enter) + &motion("leave", exit);
    if outline.is_empty() && moves.is_empty() {
        let props = text_props(code, free && own.max_width.is_some());
        return format!("<Text style={{{{ {props} }}}}>{{{words}}}</Text>");
    }
    code.uses.kit.insert("MotionText");
    if !moves.is_empty() {
        code.uses.kit.insert("Easing");
    }
    let length = exit.map(|_| format!(" durationInFrames={{{}}}", layer.duration)).unwrap_or_default();
    let props = text_props(code, free);
    format!("<MotionText style={{{{ {props} }}}}{outline}{moves}{length}>{{{words}}}</MotionText>")
}

fn timed(from: u32, to: u32, text: &str) -> String {
    format!("from: {from}, to: {to}, text: {}", quoted(text))
}

fn caption(code: &mut Component<'_>) -> String {
    code.uses.kit.insert("CueText");
    let captions = code.layer.captions.as_ref().expect("captions");
    let cues: Vec<String> = captions
        .cues
        .iter()
        .map(|cue| {
            let words: Vec<String> =
                cue.words.iter().map(|word| format!("{{ {} }}", timed(word.from, word.to, &word.text))).collect();
            let words = if words.is_empty() { String::new() } else { format!(", words: [{}]", words.join(", ")) };
            format!("{{ {}{words} }}", timed(cue.from, cue.to, &cue.text))
        })
        .collect();
    format!(
        "<CueText cues={{[{}]}} mode=\"{}\" activeColor=\"{}\" style={{{{ {} }}}}{} />",
        cues.join(", "),
        captions.style.name(),
        captions.active_color.hex(),
        text_props(code, true),
        outline(code)
    )
}

fn shape(code: &mut Component<'_>) -> String {
    let layer = code.layer;
    let shape = layer.shape.unwrap_or(Shape::Rect);
    code.uses.kit.insert(shape.tag());
    let fill = code.color(ColorProperty::Fill);
    let (line, fill) = if shape.is_stroke() {
        let border = code.border();
        let color = code.color(ColorProperty::Stroke).or(fill).unwrap_or(Paint::Fixed(DEFAULT_LINE_COLOR));
        let width = match border {
            None => Value::Fixed(DEFAULT_LINE_WIDTH),
            Some((_, Value::Code(width))) => Value::Code(format!("{width} || {}", num(DEFAULT_LINE_WIDTH))),
            Some((_, width)) => width,
        };
        (Some((color, width)), Paint::None)
    } else {
        (code.border(), fill.unwrap_or(Paint::None))
    };
    let (width, height) = (code.value(Property::Width), code.value(Property::Height));
    let (half_w, half_h) = (width.half().code(), height.half().code());
    let mut props = vec![format!("fill={}", fill.attribute())];
    match shape {
        Shape::Rect | Shape::Triangle => {
            props.push(format!("x={{0}} y={{0}} width={{{}}} height={{{}}}", width.code(), height.code()));
        }
        Shape::Ellipse => {
            props.push(format!("cx={{{half_w}}} cy={{{half_h}}} radiusX={{{half_w}}} radiusY={{{half_h}}}"));
        }
        Shape::Star => {
            let outer = smaller(&[width, height]).half();
            let inner = match &outer {
                Value::Fixed(outer) => num(outer * layer.star_inner),
                Value::Code(outer) => format!("({outer}) * {}", num(layer.star_inner)),
            };
            props.push(format!(
                "cx={{{half_w}}} cy={{{half_h}}} outerRadius={{{}}} innerRadius={{{inner}}}",
                outer.code()
            ));
            props.push(format!("points={{{}}}", layer.star_points));
        }
        Shape::Line | Shape::Arrow => props.push(format!("from={{[0, {half_h}]}} to={{[{}, {half_h}]}}", width.code())),
    }
    if shape == Shape::Arrow {
        props.push(format!("headLength={{{}}} headAngle={{{}}}", num(layer.head_length), num(layer.head_angle)));
    }
    match line {
        Some((color, width)) => {
            props.push(format!("stroke={}", color.attribute()));
            props.push(format!("strokeWidth={{{}}}", width.code()));
        }
        None => props.push("stroke=\"none\"".to_owned()),
    }
    if shape.is_stroke() {
        props.push("cap=\"round\"".to_owned());
    }
    if shape == Shape::Arrow {
        props.push("join=\"round\"".to_owned());
    }
    if let Some(shadow) = layer.own_shadow() {
        props.push(format!("style={{{{ filter: \"drop-shadow({})\" }}}}", shadow_css(shadow)));
    }
    format!("<{} {} />", shape.tag(), props.join(" "))
}

fn picture_radius(code: &Component<'_>) -> Vec<String> {
    radius_props(code, &code.border().map_or(Value::Fixed(0.0), |(_, width)| width))
}

struct Framed {
    style: Vec<String>,
    zoomed: bool,
}

impl Framed {
    fn of(code: &Component<'_>) -> Self {
        let (x, y) = (code.value(Property::FramingX), code.value(Property::FramingY));
        let zoom = code.value(Property::FramingZoom);
        let zoomed = !zoom.is(1.0);
        let mut style = if zoomed { Vec::new() } else { picture_radius(code) };
        let at = percentages(&x, &y);
        if !x.is(0.5) || !y.is(0.5) {
            style.push(format!("objectPosition: {at}"));
        }
        if zoomed {
            style.push(format!("transform: `scale({})`", literal(&zoom.code())));
            style.push(format!("transformOrigin: {at}"));
        }
        Self { style, zoomed }
    }
}

fn framed(code: &mut Component<'_>, picture: fn(&mut Component<'_>, &[String]) -> String) -> Vec<String> {
    let Framed { style, zoomed } = Framed::of(code);
    let mut out = picture(code, &style);
    if zoomed {
        let clip = [
            vec!["width: \"100%\"".to_owned(), "height: \"100%\"".to_owned(), "overflow: \"hidden\"".to_owned()],
            picture_radius(code),
        ];
        out = format!("<View style={{{{ {} }}}}>{out}</View>", clip.concat().join(", "));
    }
    let over = box_shadow(code.layer.shadows.iter().copied().filter(|shadow| shadow.inset)).map(|shadow| {
        let place = ["position: \"absolute\", left: 0, top: 0, right: 0, bottom: 0".to_owned()];
        let style = [Vec::from(place), picture_radius(code), vec![shadow]].concat();
        format!("<View style={{{{ {} }}}} />", style.join(", "))
    });
    [out].into_iter().chain(over).collect()
}

fn source(layer: &Layer) -> String {
    quoted(&format!("asset:/{}", layer.src.as_deref().expect("a source")))
}

fn image(code: &mut Component<'_>, framing: &[String]) -> String {
    let size = ["width: \"100%\"".to_owned(), "height: \"100%\"".to_owned()];
    let style = [&size[..], &[format!("objectFit: \"{}\"", code.layer.fit.name())], framing].concat();
    format!("<Img src={} style={{{{ {} }}}} />", source(code.layer), style.join(", "))
}

fn fade(frames: &str, fade: u32) -> String {
    let inside = if frames.contains(' ') { format!("({frames})") } else { frames.to_owned() };
    format!(" * ({frames} < {fade} ? 0.5 - 0.5 * Math.cos((Math.PI * {inside}) / {fade}) : 1)")
}

fn sound(code: &mut Component<'_>) -> Vec<String> {
    let layer = code.layer;
    let media = layer.media.as_ref().expect("media");
    let mut props = Vec::new();
    if media.trim != 0.0 {
        props.push(format!("trimStart={{{}}}", num(media.trim as f32)));
    }
    if media.rate != 1.0 {
        props.push(format!("playbackRate={{{}}}", num(media.rate as f32)));
    }
    if media.looped {
        props.push("loop".to_owned());
    }
    if media.reverse {
        if !media.looped {
            code.uses.kit.insert("useVideoConfig");
            let start = if media.trim == 0.0 { String::new() } else { format!("{} + ", num(media.trim as f32)) };
            let played = num((f64::from(layer.duration) * media.rate) as f32);
            props.push(format!("trimEnd={{{start}{played} / useVideoConfig().fps}}"));
        }
        props.push("reverse".to_owned());
    }
    if code.silent() {
        props.push(if layer.kind == Kind::Video { "muted" } else { "volume={0}" }.to_owned());
        return props;
    }
    let moves = code.moves(Property::Volume);
    let level = if moves { "volumeAt(f)".to_owned() } else { num(media.volume) };
    let fades: String = [("f".to_owned(), media.fade_in), (format!("{} - f", layer.duration - 1), media.fade_out)]
        .iter()
        .filter(|(_, frames)| *frames > 0)
        .map(|(at, frames)| fade(at, *frames))
        .collect();
    if !fades.is_empty() {
        code.consts.push_str(&format!("  const volume = (f: number) => {level}{fades};\n"));
        props.push("volume={volume}".to_owned());
    } else if moves {
        props.push("volume={volumeAt}".to_owned());
    } else if media.volume != 1.0 {
        props.push(format!("volume={{{level}}}"));
    }
    if media.pan != 0.0 {
        props.push(format!("pan={{{}}}", num(media.pan)));
    }
    for (name, cutoff) in [("lowpass", media.lowpass), ("highpass", media.highpass)] {
        props.extend(cutoff.map(|cutoff| format!("{name}={{{}}}", num(cutoff))));
    }
    props
}

fn audio(code: &mut Component<'_>) -> String {
    code.uses.kit.insert("Audio");
    let props = sound(code);
    let props = [vec![format!("src={}", source(code.layer))], props].concat();
    format!("<Audio {} />", props.join(" "))
}

fn video(code: &mut Component<'_>, framing: &[String]) -> String {
    code.uses.kit.insert("Video");
    let mut props = vec![format!("src={}", source(code.layer))];
    props.extend(sound(code));
    props.push(format!("resizeMode=\"{}\"", code.layer.fit.name()));
    if code.layer.media.as_ref().is_some_and(|media| media.tone == Tone::None) {
        props.push("toneMapping=\"none\"".to_owned());
    }
    if !framing.is_empty() {
        props.push(format!("style={{{{ {} }}}}", framing.join(", ")));
    }
    format!("<Video {} />", props.join(" "))
}
