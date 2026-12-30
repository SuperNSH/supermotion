use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use roxmltree::{Document, Node, ParsingOptions};

mod bounds;
mod clock;
mod css;
mod easing;
mod keyframes;
mod smil;
mod transform;
mod value;

use clock::Clock;
use css::{Sheet, split_top};
use keyframes::Animations;
use smil::{Bases, Smil};
use transform::{Matrix, matrix_text, product};
use value::{Lengths, Value, quantities};

pub const MOVED_SVG: &str = "supermotion-svg:";
const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const PRESENTATION: [&str; 34] = [
    "clip-path",
    "clip-rule",
    "color",
    "display",
    "fill",
    "fill-opacity",
    "fill-rule",
    "filter",
    "flood-color",
    "flood-opacity",
    "font-family",
    "font-size",
    "font-style",
    "font-variant",
    "font-weight",
    "letter-spacing",
    "lighting-color",
    "mask",
    "mix-blend-mode",
    "opacity",
    "paint-order",
    "stop-color",
    "stop-opacity",
    "stroke",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-width",
    "text-anchor",
    "visibility",
    "word-spacing",
];
const GEOMETRY: [&str; 10] = ["cx", "cy", "d", "height", "r", "rx", "ry", "width", "x", "y"];
const DEFAULT_SIZE: Lengths = Lengths { width: 300.0, height: 150.0 };

pub struct MovingSvg {
    source: String,
    clocks: Vec<Clock>,
    targets: Vec<Target>,
    still: Vec<String>,
}

struct Page<'a, 'input> {
    sheet: Sheet,
    lengths: Lengths,
    view_corner: (f64, f64),
    root_unit: f64,
    ids: BTreeMap<&'a str, Node<'a, 'input>>,
}

struct Target {
    whole: Range<usize>,
    name_end: usize,
    attributes: BTreeMap<String, Range<usize>>,
    style: String,
    contents: Option<Range<usize>>,
    smil: Vec<Smil>,
    bases: Bases,
    css: Option<Animations>,
}

#[derive(Default)]
struct Changes {
    attributes: BTreeMap<String, String>,
    style: BTreeMap<String, String>,
    placed: Option<Matrix>,
    removed: bool,
}

impl Changes {
    fn put(&mut self, name: &str, value: String) {
        let list = if PRESENTATION.contains(&name) { &mut self.style } else { &mut self.attributes };
        list.insert(name.to_owned(), value);
    }

    fn place(&mut self, matrix: Matrix) {
        self.placed = Some(match self.placed {
            Some(under) => product(under, matrix),
            None => matrix,
        });
    }
}

fn paints(property: &str) -> bool {
    PRESENTATION.contains(&property) || GEOMETRY.contains(&property)
}

fn base_value(node: Node, name: &str, page: &Page) -> Option<Value> {
    let usual = match name {
        "opacity" | "fill-opacity" | "stroke-opacity" | "stop-opacity" | "flood-opacity" | "stroke-width" => "1",
        "fill" | "color" | "stop-color" | "flood-color" => "#000",
        "lighting-color" => "#fff",
        "stroke" | "stroke-dasharray" | "filter" | "clip-path" | "mask" => "none",
        "visibility" => "visible",
        "display" => "inline",
        "stroke-miterlimit" => "4",
        "font-style" | "font-variant" | "mix-blend-mode" | "paint-order" => "normal",
        "x2" if node.tag_name().name() == "linearGradient" => "100%",
        "cx" | "cy" | "r" if node.tag_name().name() == "radialGradient" => "50%",
        "x" | "y" | "x1" | "y1" | "x2" | "y2" | "cx" | "cy" | "r" | "rx" | "ry" | "width" | "height" | "dx" | "dy"
        | "offset" | "stroke-dashoffset" => "0",
        _ => "",
    };
    let specified = page.sheet.specified(node, name);
    let text = specified.as_deref().unwrap_or(usual).trim();
    let text = if text.eq_ignore_ascii_case("currentcolor") {
        page.sheet.specified(node, "color").unwrap_or_else(|| "#000".to_owned())
    } else {
        text.to_owned()
    };
    (!text.is_empty()).then(|| Value::read(name, &text))
}

fn parsed(svg: &str) -> Option<Document<'_>> {
    const MARKS: [&str; 4] = ["animate", "set", "discard", "keyframes"];
    if !MARKS.iter().any(|mark| svg.contains(mark)) {
        return None;
    }
    Document::parse_with_options(svg, ParsingOptions { allow_dtd: true, ..ParsingOptions::default() }).ok()
}

fn is_drawn(node: &Node) -> bool {
    node.is_element() && node.tag_name().namespace().is_none_or(|space| space == SVG_NAMESPACE)
}

pub fn is_animated(svg: &str) -> bool {
    parsed(svg).is_some_and(|document| moves(&document))
}

fn moves(document: &Document) -> bool {
    document.descendants().filter(is_drawn).any(|node| match node.tag_name().name() {
        "style" => node.descendants().filter_map(|child| child.text()).any(has_keyframes),
        name => smil::TIMED.contains(&name),
    })
}

fn has_keyframes(css: &str) -> bool {
    css.contains("@keyframes") || css.contains("@-webkit-keyframes")
}

impl<'a, 'input> Page<'a, 'input> {
    fn read(root: Node<'a, 'input>) -> Self {
        let view: Option<Vec<f64>> =
            root.attribute("viewBox").and_then(quantities).map(|found| found.iter().map(|part| part.number).collect());
        let side = |name| {
            let found = quantities(root.attribute(name)?)?;
            found.first().filter(|side| side.unit.is_empty() && side.number > 0.0).map(|side| side.number)
        };
        let (width, height) = (side("width"), side("height"));
        let (view_corner, lengths) = match view.as_deref() {
            Some([x, y, width, height]) => ((*x, *y), Lengths { width: *width, height: *height }),
            _ => (
                (0.0, 0.0),
                Lengths { width: width.unwrap_or(DEFAULT_SIZE.width), height: height.unwrap_or(DEFAULT_SIZE.height) },
            ),
        };
        let root_unit = match (width, height) {
            (Some(width), Some(height)) => (lengths.width / width).max(lengths.height / height),
            (Some(width), None) => lengths.width / width,
            (None, Some(height)) => lengths.height / height,
            (None, None) => 1.0,
        };
        let ids = root.descendants().filter_map(|node| Some((node.attribute("id")?, node))).collect();
        let root_unit = if root_unit.is_finite() && root_unit > 0.0 { root_unit } else { 1.0 };
        Self { sheet: Sheet::read(root), lengths, view_corner, root_unit, ids }
    }

    fn linked(&self, node: Node) -> Option<Node<'a, 'input>> {
        let link = node.attributes().find(|attribute| attribute.name() == "href")?.value();
        self.ids.get(link.trim().strip_prefix('#')?).copied()
    }
}

fn unzipped(bytes: &[u8]) -> Option<Cow<'_, str>> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let text = crate::canvas::decompress_svgz(bytes).ok()?;
        return String::from_utf8(text).ok().map(Cow::Owned);
    }
    std::str::from_utf8(bytes).ok().map(Cow::Borrowed)
}

impl MovingSvg {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let source = unzipped(bytes)?;
        crate::svg_cost::check(source.as_bytes()).ok()?;
        let document = parsed(&source).filter(moves)?;
        let page = Page::read(document.root_element());
        let mut still = BTreeSet::new();
        let mut targets: BTreeMap<usize, Target> = BTreeMap::new();
        let timed: Vec<Node> = document
            .descendants()
            .filter(|node| is_drawn(node) && smil::TIMED.contains(&node.tag_name().name()))
            .collect();
        let numbers: BTreeMap<usize, usize> =
            timed.iter().enumerate().map(|(index, node)| (node.id().get_usize(), index)).collect();
        let named = |id: &str| numbers.get(&page.ids.get(id)?.id().get_usize()).copied();
        let mut clocks = Vec::with_capacity(timed.len());
        for (index, node) in timed.iter().enumerate() {
            let tag = node.tag_name().name();
            let (clock, waits) = smil::clock_of(*node, &named);
            clocks.push(clock);
            if !waits.is_empty() {
                still.insert(format!("<{tag}> that begins on {:?}", waits.join("; ")));
            }
            let linked = node.attributes().any(|attribute| attribute.name() == "href");
            let Some(moved) = (if linked { page.linked(*node) } else { node.parent_element() }) else {
                continue;
            };
            let Some(target) = target_of(&mut targets, moved, &source) else {
                still.insert(format!("<{tag}> inside a DTD entity"));
                continue;
            };
            if tag == "animateMotion" {
                target.bases.keep_transform(moved, &page);
            }
            match Smil::read(*node, moved, index, &page, &mut target.bases) {
                Ok(Some(smil)) => target.smil.push(smil),
                Ok(None) => {}
                Err(what) => drop(still.insert(what)),
            }
        }
        if has_keyframes(&source) {
            for node in document.descendants().filter(is_drawn) {
                let mut left = Vec::new();
                if let Some(css) = Animations::read(node, &page, &mut left)
                    && let Some(target) = target_of(&mut targets, node, &source)
                {
                    target.css = Some(css);
                }
                still.extend(left);
            }
        }
        let targets = targets.into_values().collect();
        let still = still.into_iter().collect();
        Some(Self { clocks, targets, still, source: source.into_owned() })
    }

    pub fn still_parts(&self) -> &[String] {
        &self.still
    }

    pub fn at(&self, seconds: f64) -> String {
        let intervals = clock::intervals(&self.clocks, seconds);
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        for target in &self.targets {
            let mut changes = Changes::default();
            smil::change(&target.smil, &target.bases, &self.clocks, &intervals, seconds, &mut changes);
            if let Some(css) = &target.css {
                css.change(seconds, &mut changes);
            }
            target.edit(changes, &mut edits);
        }
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        let mut out = String::with_capacity(self.source.len() + 256);
        let mut done = 0;
        for (range, text) in edits {
            if range.start < done {
                continue;
            }
            out.push_str(&self.source[done..range.start]);
            out.push_str(&text);
            done = range.end;
        }
        out.push_str(&self.source[done..]);
        out
    }
}

fn target_of<'t>(targets: &'t mut BTreeMap<usize, Target>, node: Node, source: &str) -> Option<&'t mut Target> {
    let whole = node.range();
    let tag = source.get(whole.clone())?;
    let name_end = 1 + tag.strip_prefix('<')?.find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')?;
    if !tag[1..name_end].ends_with(node.tag_name().name()) {
        return None;
    }
    Some(targets.entry(node.id().get_usize()).or_insert_with(|| Target {
        name_end: whole.start + name_end,
        attributes: node.attributes().map(|found| (found.name().to_owned(), found.range_value())).collect(),
        style: node.attribute("style").unwrap_or_default().to_owned(),
        contents: node.parent_element().is_none().then(|| contents(tag, whole.start)).flatten(),
        whole,
        smil: Vec::new(),
        bases: Bases::default(),
        css: None,
    }))
}

fn contents(tag: &str, start: usize) -> Option<Range<usize>> {
    let mut quote = None;
    let open = tag.char_indices().find_map(|(at, c)| {
        match quote {
            Some(mark) if mark == c => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => return Some(at + 1),
            None => {}
        }
        None
    })?;
    let close = tag.rfind("</")?;
    (open <= close).then(|| start + open..start + close)
}

pub(crate) fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;").replace('\'', "&apos;")
}

impl Target {
    fn edit(&self, mut changes: Changes, edits: &mut Vec<(Range<usize>, String)>) {
        if changes.removed {
            edits.push((self.whole.clone(), String::new()));
            return;
        }
        if let Some(placed) = changes.placed.take() {
            let placed = matrix_text(placed);
            match &self.contents {
                Some(inside) => {
                    edits.push((inside.start..inside.start, format!("<g transform=\"{placed}\">")));
                    edits.push((inside.end..inside.end, "</g>".to_owned()));
                }
                None => {
                    changes.style.insert("transform".to_owned(), placed.clone());
                    changes.style.insert("transform-origin".to_owned(), "0 0".to_owned());
                    changes.attributes.insert("transform".to_owned(), placed);
                }
            }
        }
        if !changes.style.is_empty() {
            let kept = split_top(&self.style, ';').into_iter().filter(|declaration| {
                let name = declaration.split(':').next().unwrap_or_default().trim().to_ascii_lowercase();
                !name.is_empty() && !changes.style.contains_key(&name)
            });
            let moved = changes.style.iter().map(|(name, value)| format!("{name}:{value}"));
            let style: Vec<String> = kept.map(str::to_owned).chain(moved).collect();
            changes.attributes.insert("style".to_owned(), style.join(";"));
        }
        let mut added = String::new();
        for (name, value) in &changes.attributes {
            match self.attributes.get(name) {
                Some(range) => edits.push((range.clone(), escaped(value))),
                None => added.push_str(&format!(" {name}=\"{}\"", escaped(value))),
            }
        }
        if !added.is_empty() {
            edits.push((self.name_end..self.name_end, added));
        }
    }
}

#[cfg(test)]
mod tests {
    use roxmltree::Document;

    use super::{MovingSvg, is_animated};

    fn svg(body: &str) -> String {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">{body}</svg>"#)
    }

    #[test]
    fn every_kind_of_svg_animation_is_seen() {
        for body in [
            r#"<rect width="4" height="4"><animate attributeName="x" to="6" dur="1s"/></rect>"#,
            r#"<g><animateTransform attributeName="transform" type="rotate" to="90" dur="1s"/></g>"#,
            r#"<circle r="2"><animateMotion path="M0 0h4" dur="1s"/></circle>"#,
            r#"<rect width="4" height="4"><set attributeName="fill" to="red" begin="1s"/></rect>"#,
            "<style>@keyframes spin { to { opacity: 0 } }</style>",
            "<style><![CDATA[@-webkit-keyframes spin { to { opacity: 0 } }]]></style>",
        ] {
            assert!(is_animated(&svg(body)), "{body}");
        }
    }

    #[test]
    fn words_that_only_look_like_animation_are_not() {
        for body in [
            "<!-- <animate/> --><rect width=\"4\" height=\"4\"/>",
            r#"<rect id="animate" class="set" width="4" height="4"/>"#,
            "<text>@keyframes</text>",
            r#"<linearGradient id="a"><stop offset="0"/></linearGradient>"#,
        ] {
            assert!(!is_animated(&svg(body)), "{body}");
        }
    }

    fn moving(body: &str) -> MovingSvg {
        MovingSvg::read(svg(body).as_bytes()).expect("an animated SVG")
    }

    fn seen(moving: &MovingSvg, name: &str, seconds: f64) -> String {
        let still = moving.at(seconds);
        let document = Document::parse(&still).unwrap_or_else(|error| panic!("{error}: {still}"));
        let node = document.descendants().find(|node| node.attribute("id") == Some("a")).expect("the element");
        let styled = node.attribute("style").and_then(|style| {
            style.split(';').filter_map(|part| part.split_once(':')).find(|(known, _)| *known == name).map(|(_, v)| v)
        });
        styled.or(node.attribute(name)).unwrap_or("-").to_owned()
    }

    fn story(body: &str, name: &str, times: &[f64]) -> Vec<String> {
        let moving = moving(body);
        assert!(moving.still_parts().is_empty(), "{:?}", moving.still_parts());
        times.iter().map(|seconds| seen(&moving, name, *seconds)).collect()
    }

    #[test]
    fn smil_values_follow_their_timing() {
        for (body, name, times, expected) in [
            (
                r#"<rect id="a" x="2"><animate attributeName="x" from="0" to="10" dur="2s"/></rect>"#,
                "x",
                [0.0, 1.0, 2.0],
                ["0", "5", "2"],
            ),
            (
                r#"<rect id="a" x="2"><animate attributeName="x" to="10" dur="2s" fill="freeze"/></rect>"#,
                "x",
                [0.0, 1.0, 3.0],
                ["2", "6", "10"],
            ),
            (
                r#"<rect id="a" x="2"><animate attributeName="x" by="4" dur="2s" repeatCount="2" accumulate="sum" fill="freeze"/></rect>"#,
                "x",
                [1.0, 3.0, 9.0],
                ["4", "8", "10"],
            ),
            (
                r#"<circle id="a" style="fill:red;r:1"><animate attributeName="fill" values="red;blue" dur="1s" calcMode="discrete" repeatCount="indefinite"/></circle>"#,
                "fill",
                [0.25, 0.75, 1.25],
                ["#ff0000", "#0000ff", "#ff0000"],
            ),
            (
                r##"<rect id="a"/><set href="#a" attributeName="visibility" to="hidden" begin="1s" dur="1s"/>"##,
                "visibility",
                [0.5, 1.5, 2.5],
                ["-", "hidden", "-"],
            ),
            (
                r#"<path id="a" d="M0 0h4"><animate id="b" attributeName="d" to="M0 0h8" dur="1s" begin="0;b.end+1s"/></path>"#,
                "d",
                [0.5, 1.5, 2.5],
                ["M0 0h6", "M0 0h4", "M0 0h6"],
            ),
        ] {
            assert_eq!(story(body, name, &times), expected, "{body}");
        }
    }

    #[test]
    fn smil_transforms_and_motion_paths_become_matrices() {
        for (body, times, expected) in [
            (
                r#"<g id="a" transform="translate(5 0)"><animateTransform attributeName="transform" type="rotate" values="0;360" dur="4s" additive="sum" repeatCount="indefinite"/></g>"#,
                [0.0, 1.0],
                ["matrix(1 0 0 1 5 0)", "matrix(0 1 -1 0 5 0)"],
            ),
            (
                r#"<g id="a"><animateMotion path="M0 0H10V10" dur="2s" rotate="auto"/></g>"#,
                [0.5, 1.5],
                ["matrix(1 0 0 1 5 0)", "matrix(0 1 -1 0 10 5)"],
            ),
            (
                r##"<path id="p" d="M0 0H8"/><g id="a" transform="scale(2)"><animateMotion dur="1s" keyPoints="1;0" keyTimes="0;1" calcMode="linear"><mpath href="#p"/></animateMotion></g>"##,
                [0.0, 0.25],
                ["matrix(2 0 0 2 8 0)", "matrix(2 0 0 2 6 0)"],
            ),
        ] {
            assert_eq!(story(body, "transform", &times), expected, "{body}");
        }
    }

    #[test]
    fn css_keyframes_follow_the_animation_properties() {
        let css = |rules: &str, frames: &str| {
            format!(
                r#"<style>@keyframes k {{{frames}}} rect {{{rules}}}</style><rect id="a" x="2" y="4" width="4" height="2" opacity=".5"/>"#
            )
        };
        for (rules, frames, name, times, expected) in [
            (
                "animation: k 2s linear infinite alternate",
                "to{opacity:0}",
                "opacity",
                [0.0, 1.0, 3.0],
                ["0.5", "0.25", "0.25"],
            ),
            (
                "animation: k 1s linear 1s both",
                "from{opacity:1}to{opacity:0}",
                "opacity",
                [0.0, 1.25, 9.0],
                ["1", "0.75", "0"],
            ),
            ("animation: k 1s 1s", "from{opacity:1}", "opacity", [0.5, 1.0, 9.0], [".5", "1", ".5"]),
            (
                "animation: 4s steps(2) k reverse",
                "0%{fill:red}100%{fill:blue}",
                "fill",
                [0.5, 1.5, 3.5],
                ["#800080", "#800080", "#ff0000"],
            ),
            (
                "--t: 2s; animation: k var(--t) linear",
                "50%{stroke-dashoffset:8}",
                "stroke-dashoffset",
                [0.5, 1.0, 1.5],
                ["4", "8", "4"],
            ),
        ] {
            assert_eq!(story(&css(rules, frames), name, &times), expected, "{rules} {frames}");
        }
    }

    #[test]
    fn css_transforms_turn_about_their_origin_and_box() {
        let css = |rules: &str, frames: &str| {
            format!(
                r#"<style>@keyframes k {{{frames}}} rect {{animation: k 4s linear infinite; {rules}}}</style><rect id="a" x="2" y="4" width="4" height="2"/>"#
            )
        };
        for (rules, frames, expected) in [
            ("", "to{transform:rotate(360deg)}", "matrix(0 1 -1 0 0 0)"),
            ("transform-origin: 5px 50%", "to{transform:rotate(1turn)}", "matrix(0 1 -1 0 10 0)"),
            (
                "transform-box: fill-box; transform-origin: center",
                "to{transform:rotate(360deg)}",
                "matrix(0 1 -1 0 9 1)",
            ),
            ("transform-box: fill-box", "to{transform:translate(100%, 200%)}", "matrix(1 0 0 1 1 1)"),
            ("transform: scale(2)", "to{translate:8px 4px}", "matrix(2 0 0 2 2 1)"),
        ] {
            assert_eq!(story(&css(rules, frames), "transform", &[1.0]), [expected], "{rules} {frames}");
        }
        let root = r#"<style>@keyframes k {to{transform:rotate(360deg)}} svg{animation:k 4s linear infinite}</style>"#;
        assert!(moving(root).at(1.0).contains(r#"<g transform="matrix(0 1 -1 0 10 0)">"#), "{}", moving(root).at(1.0));
    }

    #[test]
    fn presentation_properties_animate_in_style() {
        let text = |frames: &str| {
            format!(r#"<style>@keyframes k {{{frames}}} text {{animation: k 2s linear}}</style><text id="a">hi</text>"#)
        };
        assert_eq!(story(&text("to{font-style:italic}"), "font-style", &[0.0, 1.5]), ["normal", "italic"]);
        assert_eq!(
            story(&text("from{font-family:serif}to{font-family:monospace}"), "font-family", &[0.25, 1.5]),
            ["serif", "monospace"]
        );
        let multi = text("to{font-variant:small-caps;paint-order:stroke;mix-blend-mode:multiply}");
        assert_eq!(story(&multi, "font-variant", &[1.5]), ["small-caps"]);
        assert_eq!(story(&multi, "paint-order", &[1.5]), ["stroke"]);
        assert_eq!(story(&multi, "mix-blend-mode", &[1.5]), ["multiply"]);
    }

    #[test]
    fn animate_motion_accumulates_translation_across_iterations() {
        assert_eq!(
            story(
                r#"<g id="a"><animateMotion path="M0 0H10" dur="1s" repeatCount="3" accumulate="sum"/></g>"#,
                "transform",
                &[0.5, 1.5, 2.5],
            ),
            ["matrix(1 0 0 1 5 0)", "matrix(1 0 0 1 15 0)", "matrix(1 0 0 1 25 0)"]
        );
        assert_eq!(
            story(
                r#"<g id="a"><animateMotion path="M0 0H10V10" dur="2s" rotate="auto" repeatCount="2" accumulate="sum"/></g>"#,
                "transform",
                &[3.5],
            ),
            ["matrix(0 1 -1 0 20 15)"]
        );
    }

    #[test]
    fn smil_and_css_transforms_preserve_and_compose() {
        let inactive_css = r#"<style>@keyframes k {to{transform:scale(2)}} g {animation:k 1s linear 2s}</style><g id="a"><animateTransform attributeName="transform" type="translate" from="0 0" to="10 0" dur="2s"/></g>"#;
        assert_eq!(story(inactive_css, "transform", &[1.0]), ["matrix(1 0 0 1 5 0)"]);

        let both_active = r#"<style>@keyframes k {to{transform:scale(2)}} g {animation:k 2s linear}</style><g id="a"><animateTransform attributeName="transform" type="translate" from="0 0" to="10 0" dur="2s"/></g>"#;
        assert_eq!(story(both_active, "transform", &[1.0]), ["matrix(1.5 0 0 1.5 5 0)"]);

        let base_not_doubled = r#"<style>@keyframes k {from{scale:2}to{scale:2}} g {animation:k 2s linear}</style><g id="a" transform="translate(5 0)"><animateTransform attributeName="transform" type="rotate" values="90;90" dur="2s" additive="sum"/></g>"#;
        assert_eq!(story(base_not_doubled, "transform", &[1.0]), ["matrix(0 2 -2 0 5 0)"]);
    }

    #[test]
    fn what_cannot_be_played_is_named() {
        for (body, named) in [
            (
                r#"<rect><animate attributeName="x" to="4" dur="1s" begin="click"/></rect>"#,
                r#"<animate> that begins on "click""#,
            ),
            ("<style>@keyframes k{to{filter:blur(4px)}} rect{animation:k 1s}</style><rect/>", "filter in @keyframes k"),
            (
                "<style>@keyframes k{to{transform:perspective(4px)}} rect{animation:k 1s}</style><rect/>",
                "transform in @keyframes k",
            ),
            (
                r#"<rect><animate attributeName="x" values="1;2;3" keyTimes="0;1" dur="1s"/></rect>"#,
                "<animate> whose keyTimes or keySplines do not fit its values",
            ),
        ] {
            assert_eq!(moving(body).still_parts(), [named], "{body}");
        }
    }
}
