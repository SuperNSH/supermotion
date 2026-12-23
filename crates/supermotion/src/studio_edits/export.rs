use nsh_core::BlendMode;
use nsh_render::SkiaTextEngine;

use super::{
    eval::{BLUR_SIGMA, box_size},
    model::*,
    tree::Tree,
};
use component::{Component, Uses};
use content::children;
use frame::{
    CSS_BLUR_RADIUS_PER_SIGMA, Frame, TsxClip, badge_jsx, box_props, filters, layer_jsx, mask, percentages, reindented,
};
use value::{Value, literal, num, quoted};

mod component;
mod content;
mod frame;
mod value;

const TSX_INDENT: &str = "    ";
const EXTRA_EASINGS: [(&str, &str); 3] = [
    ("hold", "(t: number) => (t < 1 ? 0 : 1)"),
    ("bounceOut", "Easing.bounce"),
    (
        "elasticOut",
        "(t: number) => (t <= 0 ? 0 : t >= 1 ? 1 : Math.pow(2, -10 * t) * Math.sin(((10 * t - 0.75) * 2 * Math.PI) / 3) + 1)",
    ),
];
const HELD: &str = "const held = (at: (frame: number) => number, min: number, max: number) => (frame: number) => Math.min(max, Math.max(min, at(frame)));\n";

pub fn component_names(layers: &[&Layer]) -> Vec<String> {
    let mut names: Vec<String> = Vec::with_capacity(layers.len());
    for layer in layers {
        let stem: String = format!(
            "Layer_{}",
            layer
                .name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect::<String>()
                .trim_end_matches('_')
                .to_owned()
        );
        let stem = if stem == "Layer_" { "Layer_Unnamed".to_owned() } else { stem };
        let mut name = stem.clone();
        let mut suffix = 2u32;
        while names.contains(&name) {
            name = format!("{stem}_{suffix}");
            suffix += 1;
        }
        names.push(name);
    }
    names
}

pub fn to_tsx(document: &EditDocument, width: u32, height: u32, engine: &SkiaTextEngine) -> String {
    let layers: Vec<&Layer> = document.layers.iter().collect();
    if layers.is_empty() {
        return "export function StudioOverlay() {\n  return null;\n}\n".to_owned();
    }
    let tree = Tree::of(document);
    let mut module = Module {
        document,
        tree: &tree,
        names: component_names(&layers),
        silent: silenced(document, &tree),
        canvas: (width as f32, height as f32),
        engine,
        uses: Uses::default(),
    };
    let body: String = (0..layers.len()).map(|index| module.component(index)).collect();
    let mut out = module.imports(&body);
    if module.uses.kit.contains("Easing") {
        out.push_str("\nconst EASE = {\n  linear: Easing.linear,\n  easeIn: Easing.in(Easing.cubic),\n  easeOut: Easing.out(Easing.cubic),\n  easeInOut: Easing.inOut(Easing.cubic),\n  spring: (t: number) => 1 - Math.exp(-6 * t) * Math.cos(2.5 * Math.PI * t),\n");
        for (name, code) in EXTRA_EASINGS.iter().filter(|(name, _)| body.contains(&format!("EASE.{name}"))) {
            out.push_str(&format!("  {name}: {code},\n"));
        }
        out.push_str("};\n");
    }
    if module.uses.held {
        out.push('\n');
        out.push_str(HELD);
    }
    out.push('\n');
    out.push_str(&body);
    out.push_str("export function StudioOverlay() {\n  return (\n    <AbsoluteFill>\n");
    for index in tree.roots() {
        out.push_str(&format!("{}\n", reindented(&module.sequence(*index), "      ")));
    }
    out.push_str("    </AbsoluteFill>\n  );\n}\n");
    out
}

fn silenced(document: &EditDocument, tree: &Tree) -> Vec<bool> {
    let mut silent = vec![false; document.layers.len()];
    let mut open: Vec<(usize, bool)> = tree.roots().iter().map(|index| (*index, false)).collect();
    while let Some((index, above)) = open.pop() {
        silent[index] = above || !document.layers[index].visible;
        open.extend(tree.children(index).iter().map(|child| (*child, silent[index])));
    }
    silent
}

struct Module<'a> {
    document: &'a EditDocument,
    tree: &'a Tree,
    names: Vec<String>,
    silent: Vec<bool>,
    canvas: (f32, f32),
    engine: &'a SkiaTextEngine,
    uses: Uses,
}

impl Module<'_> {
    fn imports(&self, body: &str) -> String {
        let native: Vec<&str> = ["Text", "View"].into_iter().filter(|tag| body.contains(&format!("<{tag}"))).collect();
        let mut kit = vec!["AbsoluteFill", "Sequence"];
        if self.document.layers.iter().any(|layer| layer.kind == Kind::Image) {
            kit.push("Img");
        }
        kit.extend(self.uses.kit.iter().copied());
        let nsh = if native.is_empty() {
            String::new()
        } else {
            format!("import {{ {} }} from \"nsh\";\n", native.join(", "))
        };
        format!("{nsh}import {{ {} }} from \"supermotion\";\n", kit.join(", "))
    }

    fn sequence(&self, index: usize) -> String {
        let layer = &self.document.layers[index];
        format!(
            "<Sequence from={{{}}} durationInFrames={{{}}} name={{{}}}>\n  <{} />\n</Sequence>",
            layer.from,
            layer.duration,
            quoted(&layer.name),
            self.names[index]
        )
    }

    fn component(&mut self, index: usize) -> String {
        let layer = &self.document.layers[index];
        let nested: Vec<String> = self.tree.children(index).iter().map(|child| self.sequence(*child)).collect();
        let silent = self.silent[index] || layer.media.as_ref().is_some_and(Media::is_silent);
        let mut code = Component::new(layer, &mut self.uses, silent);
        let jsx = if layer.kind == Kind::Audio {
            format!("{TSX_INDENT}{}\n", children(&mut code, nested).concat())
        } else {
            layer_view(&mut code, self.canvas, self.engine, nested)
        };
        let frame = if code.needs_frame { "  const frame = useCurrentFrame();\n" } else { "" };
        format!("function {}() {{\n{frame}{}  return (\n{jsx}  );\n}}\n\n", self.names[index], code.consts)
    }
}

fn clamp(expression: &str) -> String {
    format!("Math.max(0, Math.min(1, {expression}))")
}

fn slide(offset: &str, extent: f32, progress: &str) -> String {
    if offset == "0" {
        format!("(1 - {progress}) * {}", num(extent))
    } else {
        format!("{offset} + (1 - {progress}) * ({} - {offset})", num(extent))
    }
}

fn slide_back(offset: &str, extent: &str, progress: &str) -> String {
    if offset == "0" {
        format!("-(1 - {progress}) * {extent}")
    } else {
        format!("{offset} - (1 - {progress}) * ({offset} + {extent})")
    }
}

fn changes_size(code: &Component<'_>) -> bool {
    [Property::Width, Property::Height, Property::FontSize, Property::LetterSpacing]
        .into_iter()
        .any(|property| code.moves(property))
}

struct Transitions {
    left: String,
    top: String,
    opacities: Vec<String>,
    scales: Vec<String>,
    blurs: Vec<String>,
    clips: [Option<TsxClip>; 2],
}

fn transitions(code: &mut Component<'_>, size: &(Value, Value), canvas: (f32, f32)) -> Transitions {
    let layer = code.layer;
    let mut out = Transitions {
        left: code.value(Property::X).code(),
        top: code.value(Property::Y).code(),
        opacities: Vec::new(),
        scales: Vec::new(),
        blurs: Vec::new(),
        clips: [None, None],
    };
    for (transition, leaving) in [(&layer.transition_in, false), (&layer.transition_out, true)] {
        let Some(transition) = transition else { continue };
        let p = code.progress(transition, leaving);
        let edge = if leaving { "Leave" } else { "Enter" };
        let clip = &mut out.clips[usize::from(leaving)];
        match transition.kind {
            TransitionKind::Fade => out.opacities.push(p),
            TransitionKind::SlideUp => {
                out.top = slide(&out.top, canvas.1, &p);
                out.opacities.push(clamp(&format!("2 * {p}")));
            }
            TransitionKind::SlideDown => {
                out.top = slide_back(&out.top, &size.1.code(), &p);
                out.opacities.push(clamp(&format!("2 * {p}")));
            }
            TransitionKind::SlideLeft => {
                out.left = slide(&out.left, canvas.0, &p);
                out.opacities.push(clamp(&format!("2 * {p}")));
            }
            TransitionKind::SlideRight => {
                out.left = slide_back(&out.left, &size.0.code(), &p);
                out.opacities.push(clamp(&format!("2 * {p}")));
            }
            TransitionKind::ScalePop => {
                code.consts.push_str(&format!(
                    "  const pop{edge} = () => 1 + 2.70158 * Math.pow({p} - 1, 3) + 1.70158 * Math.pow({p} - 1, 2);\n"
                ));
                out.scales.push(format!("pop{edge}()"));
                out.opacities.push(clamp(&format!("2.5 * {p}")));
            }
            TransitionKind::Blur => {
                out.blurs.push(format!("(1 - {p}) * {}", num(BLUR_SIGMA * CSS_BLUR_RADIUS_PER_SIGMA)));
                out.opacities.push(clamp(&format!("1.5 * {p}")));
            }
            TransitionKind::Wipe => {
                *clip = Some(TsxClip::Wipe(format!("{p} < 1 ? `inset(0 ${{(1 - {p}) * 100}}% 0 0)` : \"none\"")));
            }
            TransitionKind::CircleIris => {
                let (half_w, half_h) = (size.0.half().code(), size.1.half().code());
                code.consts.push_str(&format!("  const iris{edge} = () => {p} * Math.hypot({half_w}, {half_h});\n"));
                *clip = Some(TsxClip::Iris(format!("iris{edge}"), p));
            }
        }
    }
    out
}

fn badge_clip_path(code: &mut Component<'_>, clip: TsxClip, size: &(Value, Value)) -> String {
    let (iris, p) = match clip {
        TsxClip::Wipe(expression) => return expression,
        TsxClip::Iris(iris, p) => (iris, p),
    };
    let (half_w, half_h) = (size.0.half().code(), size.1.half().code());
    let smaller = if half_w == half_h { half_w.clone() } else { format!("Math.min({half_w}, {half_h})") };
    let reach = format!("Math.hypot({half_w}, {half_h})");
    code.consts.push_str(&format!(
        "  const {iris}Round = () => {{ const r = {iris}(); const m = {smaller}; return Math.max(0, r <= m ? r : (m * ({reach} - r)) / ({reach} - m)); }};\n"
    ));
    let inset = |half: &str| format!("${{{half} - Math.min({half}, {iris}())}}px");
    let (x, y) = (inset(&half_w), inset(&half_h));
    format!("{p} < 1 ? `inset({y} {x} {y} {x} round ${{{iris}Round()}}px)` : \"none\"")
}

fn layer_view(code: &mut Component<'_>, canvas: (f32, f32), engine: &SkiaTextEngine, nested: Vec<String>) -> String {
    let layer = code.layer;
    let grows = layer.kind == Kind::Badge && changes_size(code);
    let size = if layer.kind == Kind::Badge && !grows {
        let (width, height) = box_size(layer, engine);
        (Value::Fixed(width), Value::Fixed(height))
    } else {
        (code.value(Property::Width), code.value(Property::Height))
    };
    let moved = transitions(code, &size, canvas);
    let mut style = vec!["position: \"absolute\"".to_owned()];
    if !layer.visible {
        style.push("display: \"none\"".to_owned());
    }
    style.extend([format!("left: {}", moved.left), format!("top: {}", moved.top)]);
    if !grows {
        style.extend([format!("width: {}", size.0.code()), format!("height: {}", size.1.code())]);
    }
    let mut opacities = moved.opacities;
    let opacity = code.value(Property::Opacity).code();
    if opacity != "1" || opacities.is_empty() {
        opacities.insert(0, opacity);
    }
    if opacities.iter().any(|part| part != "1") {
        style.push(format!("opacity: {}", opacities.join(" * ")));
    }
    let transform = transform(code, &moved.scales);
    if !transform.is_empty() {
        style.push(format!("transform: `{}`", transform.join(" ")));
        if layer.anchor != Point::CENTER {
            let anchor = (Value::Fixed(layer.anchor.x), Value::Fixed(layer.anchor.y));
            style.push(format!("transformOrigin: {}", percentages(&anchor.0, &anchor.1)));
        }
    }
    let filter = filter_style(code, moved.blurs);
    let mask = layer.mask.map(|own| mask(code, own));
    let blend = (layer.blend != BlendMode::Normal).then(|| format!("mixBlendMode: \"{}\"", layer.blend.name()));
    let mut clips = moved.clips;
    let frame = |clips: Vec<TsxClip>| Frame {
        style,
        filter,
        casts: layer.casts_as_a_whole(),
        blend,
        clips,
        mask,
        size: size.clone(),
    };
    if grows {
        let paths = clips.each_mut().map(|clip| clip.take().map(|clip| badge_clip_path(code, clip, &size)));
        let frame = frame(Vec::new());
        let plate = box_props(code);
        return badge_jsx(TSX_INDENT, frame, paths, plate, children(code, nested).concat());
    }
    let frame = frame(clips.into_iter().flatten().collect());
    let content = box_props(code);
    layer_jsx(TSX_INDENT, frame, content, &children(code, nested))
}

fn transform(code: &Component<'_>, pops: &[String]) -> Vec<String> {
    let mut parts = Vec::new();
    let rotation = code.value(Property::Rotation).code();
    if rotation != "0" {
        parts.push(format!("rotate({}deg)", literal(&rotation)));
    }
    let factors: Vec<String> = [code.value(Property::Scale).code()].into_iter().chain(pops.iter().cloned()).collect();
    let scale = factors.join(" * ");
    if scale != "1" {
        parts.push(format!("scale({})", literal(&scale)));
    }
    let (x, y) = (code.value(Property::ScaleX), code.value(Property::ScaleY));
    if !x.is(1.0) || !y.is(1.0) {
        parts.push(format!("scale({}, {})", literal(&x.code()), literal(&y.code())));
    }
    parts
}

fn filter_style(code: &Component<'_>, moving_blurs: Vec<String>) -> Option<String> {
    let mut parts = filters(code);
    let own = code.value(Property::Blur);
    let mut blurs: Vec<String> = match own {
        Value::Fixed(0.0) => Vec::new(),
        Value::Fixed(sigma) => vec![num(sigma * CSS_BLUR_RADIUS_PER_SIGMA)],
        Value::Code(code) => vec![code],
    };
    blurs.extend(moving_blurs);
    if !blurs.is_empty() {
        let sum = blurs.join(" + ");
        parts.push(if sum.contains('(') { format!("blur(${{{sum}}}px)") } else { format!("blur({sum}px)") });
    }
    if parts.is_empty() {
        return None;
    }
    let filter = parts.join(" ");
    let quote = if filter.contains("${") { '`' } else { '"' };
    Some(format!("filter: {quote}{filter}{quote}"))
}
