use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use roxmltree::Node;

pub(super) struct Declaration {
    pub(super) name: String,
    pub(super) value: String,
    important: bool,
}

pub(super) struct Keyframe {
    pub(super) offset: f64,
    pub(super) declarations: Rc<Vec<Declaration>>,
}

struct Rule {
    selector: Selector,
    declarations: Rc<Vec<Declaration>>,
}

#[derive(Default)]
pub(super) struct Sheet {
    rules: Vec<Rule>,
    keyframes: BTreeMap<String, Keyframes>,
}

struct Keyframes {
    prefixed: bool,
    frames: Vec<Keyframe>,
}

const INHERITED: [&str; 25] = [
    "clip-rule",
    "color",
    "fill",
    "fill-opacity",
    "fill-rule",
    "font-family",
    "font-size",
    "font-style",
    "font-variant",
    "font-weight",
    "letter-spacing",
    "marker-end",
    "marker-mid",
    "marker-start",
    "paint-order",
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
];

const MAX_VAR_DEPTH: usize = 16;

impl Sheet {
    pub(super) fn read(root: Node) -> Self {
        let mut sheet = Self::default();
        for style in root.descendants().filter(|node| node.tag_name().name() == "style") {
            let text: String = style.descendants().filter(Node::is_text).filter_map(|node| node.text()).collect();
            sheet.add(&without_comments(&text));
        }
        sheet.rules.sort_by_key(|rule| rule.selector.specificity);
        sheet
    }

    fn add(&mut self, css: &str) {
        let mut rest = css.trim_start();
        while !rest.is_empty() {
            let Some(at) = find_outside_strings(rest, |c| c == '{' || c == ';' || c == '}') else {
                return;
            };
            let prelude = rest[..at].trim();
            if !rest[at..].starts_with('{') {
                rest = rest[at + 1..].trim_start();
                continue;
            }
            let (block, after) = block_of(&rest[at + 1..]);
            match prelude.strip_prefix('@') {
                Some(rule) => self.add_at_rule(rule, block),
                None => self.add_rule(prelude, block),
            }
            rest = after.trim_start();
        }
    }

    fn add_at_rule(&mut self, rule: &str, block: &str) {
        let (name, prelude) = rule.split_once(|c: char| c.is_ascii_whitespace()).unwrap_or((rule, ""));
        match name.to_ascii_lowercase().as_str() {
            "keyframes" => self.add_keyframes(prelude, block, false),
            "-webkit-keyframes" => self.add_keyframes(prelude, block, true),
            "media" if media_applies(prelude) => self.add(block),
            "supports" | "layer" => self.add(block),
            _ => {}
        }
    }

    fn add_keyframes(&mut self, name: &str, block: &str, prefixed: bool) {
        let name = unquoted(name.trim());
        if prefixed && self.keyframes.get(name).is_some_and(|known| !known.prefixed) {
            return;
        }
        let mut frames = Vec::new();
        let mut rest = block;
        while let Some(at) = rest.find('{') {
            let (body, after) = block_of(&rest[at + 1..]);
            let declarations = Rc::new(declarations(body));
            for selector in rest[..at].split(',') {
                let offset = match selector.trim().to_ascii_lowercase().as_str() {
                    "from" => Some(0.0),
                    "to" => Some(1.0),
                    percent => percent.strip_suffix('%').and_then(|n| n.trim().parse::<f64>().ok()).map(|n| n / 100.0),
                };
                if let Some(offset) = offset.filter(|offset| (0.0..=1.0).contains(offset)) {
                    frames.push(Keyframe { offset, declarations: Rc::clone(&declarations) });
                }
            }
            rest = after;
        }
        frames.sort_by(|a, b| a.offset.total_cmp(&b.offset));
        self.keyframes.insert(name.to_owned(), Keyframes { prefixed, frames });
    }

    fn add_rule(&mut self, prelude: &str, block: &str) {
        let declarations = Rc::new(declarations(block));
        for selector in split_top(prelude, ',').into_iter().filter_map(Selector::parse) {
            self.rules.push(Rule { selector, declarations: Rc::clone(&declarations) });
        }
    }

    pub(super) fn keyframes(&self, name: &str) -> Option<&[Keyframe]> {
        self.keyframes.get(name).map(|known| known.frames.as_slice())
    }

    pub(super) fn cascade(&self, node: Node) -> Vec<(String, String)> {
        let inline = node.attribute("style").map(|style| declarations(&without_comments(style))).unwrap_or_default();
        let matched: Vec<&Declaration> = self
            .rules
            .iter()
            .filter(|rule| rule.selector.matches(node))
            .flat_map(|rule| rule.declarations.iter())
            .chain(inline.iter())
            .collect();
        let (important, normal): (Vec<&Declaration>, Vec<&Declaration>) =
            matched.into_iter().partition(|declaration| declaration.important);
        normal.into_iter().chain(important).map(|found| (found.name.clone(), found.value.clone())).collect()
    }

    fn own(&self, node: Node, name: &str) -> Option<String> {
        let styled = self.cascade(node).into_iter().rev().find(|(known, _)| known == name).map(|(_, value)| value);
        styled.or_else(|| {
            node.attributes().find(|attribute| attribute.name() == name).map(|attribute| attribute.value().to_owned())
        })
    }

    pub(super) fn specified(&self, node: Node, name: &str) -> Option<String> {
        let inherits = name.starts_with("--") || INHERITED.contains(&name);
        for element in node.ancestors().filter(Node::is_element) {
            match self.own(element, name) {
                Some(value) if value.trim() == "inherit" => {}
                Some(value) => return Some(self.with_variables(element, &value)),
                None if inherits => {}
                None => return None,
            }
        }
        None
    }

    pub(super) fn with_variables(&self, node: Node, value: &str) -> String {
        self.substituted(node, value, 0)
    }

    fn substituted(&self, node: Node, value: &str, depth: usize) -> String {
        let Some(at) = value.find("var(").filter(|_| depth < MAX_VAR_DEPTH) else {
            return value.to_owned();
        };
        let (inside, after) = arguments_of(&value[at + 4..]);
        let (name, fallback) = match inside.split_once(',') {
            Some((name, fallback)) => (name.trim(), Some(fallback.trim())),
            None => (inside.trim(), None),
        };
        let found = node.ancestors().filter(Node::is_element).find_map(|element| self.own(element, name));
        let put = found.or(fallback.map(str::to_owned)).unwrap_or_default();
        self.substituted(node, &format!("{}{}{after}", &value[..at], put.trim()), depth + 1)
    }
}

fn media_applies(query: &str) -> bool {
    query.split(',').any(|part| {
        part.to_ascii_lowercase().split(" and ").all(|term| {
            matches!(
                term.trim().replace(' ', "").as_str(),
                "all"
                    | "screen"
                    | "onlyscreen"
                    | "(prefers-reduced-motion:no-preference)"
                    | "(prefers-color-scheme:light)"
            )
        })
    })
}

pub(super) fn unquoted(text: &str) -> &str {
    let inner = |quote| text.strip_prefix(quote).and_then(|text| text.strip_suffix(quote));
    inner('"').or_else(|| inner('\'')).unwrap_or(text)
}

pub(super) fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        out.push(' ');
        rest = rest[start + 2..].split_once("*/").map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    out
}

fn find_outside_strings(text: &str, wanted: impl Fn(char) -> bool) -> Option<usize> {
    let mut quote = None;
    let mut depth = 0usize;
    for (at, c) in text.char_indices() {
        match quote {
            Some(open) if open == c => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if depth == 0 && wanted(c) => return Some(at),
            None if c == '(' => depth += 1,
            None if c == ')' => depth = depth.saturating_sub(1),
            None => {}
        }
    }
    None
}

fn block_of(text: &str) -> (&str, &str) {
    let mut from = 0;
    let mut depth = 1usize;
    while let Some(at) = find_outside_strings(&text[from..], |c| c == '{' || c == '}') {
        let at = from + at;
        depth = if text[at..].starts_with('{') { depth + 1 } else { depth - 1 };
        if depth == 0 {
            return (&text[..at], &text[at + 1..]);
        }
        from = at + 1;
    }
    (text, "")
}

pub(super) fn arguments_of(text: &str) -> (&str, &str) {
    let mut depth = 0usize;
    for (at, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return (&text[..at], &text[at + 1..]),
            ')' => depth -= 1,
            _ => {}
        }
    }
    (text, "")
}

pub(super) fn split_top(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(at) = find_outside_strings(rest, |c| c == separator) {
        parts.push(rest[..at].trim());
        rest = &rest[at + separator.len_utf8()..];
    }
    parts.push(rest.trim());
    parts
}

pub(super) fn declarations(block: &str) -> Vec<Declaration> {
    split_top(block, ';')
        .into_iter()
        .filter_map(|text| {
            let (name, value) = text.split_once(':')?;
            let name = name.trim();
            let name = if name.starts_with("--") { name.to_owned() } else { name.to_ascii_lowercase() };
            let value = value.trim();
            let (value, important) = match value.rsplit_once('!') {
                Some((value, word)) if word.trim().eq_ignore_ascii_case("important") => (value.trim_end(), true),
                _ => (value, false),
            };
            (!name.is_empty() && !value.is_empty()).then(|| Declaration { name, value: value.to_owned(), important })
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Combinator {
    Descendant,
    Child,
    Next,
    Later,
}

struct Selector {
    parts: Vec<(Combinator, Compound)>,
    specificity: (usize, usize, usize),
}

#[derive(Default)]
struct Compound {
    tag: Option<String>,
    tests: Vec<Test>,
}

enum Test {
    Id(String),
    Class(String),
    Attribute(String, Option<(char, String)>),
    Root,
    Empty,
    Nth { step: i64, offset: i64, from_end: bool, of_type: bool },
    Not(Compound),
}

impl Selector {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = Vec::new();
        let mut rest = text.trim();
        let mut combinator = Combinator::Descendant;
        while !rest.is_empty() {
            let (compound, after) = Compound::parse(rest)?;
            parts.push((combinator, compound));
            let next = after.trim_start();
            let (joined, skip) = match next.chars().next() {
                Some('>') => (Combinator::Child, 1),
                Some('+') => (Combinator::Next, 1),
                Some('~') => (Combinator::Later, 1),
                _ => (Combinator::Descendant, 0),
            };
            combinator = joined;
            rest = next[skip..].trim_start();
            if skip == 1 && rest.is_empty() {
                return None;
            }
        }
        let specificity = parts.iter().fold((0, 0, 0), |sum, (_, compound)| added(sum, compound.specificity()));
        (!parts.is_empty()).then_some(Self { parts, specificity })
    }

    fn matches(&self, node: Node) -> bool {
        self.matches_up_to(self.parts.len() - 1, node, &mut BTreeSet::new())
    }

    fn matches_up_to(&self, last: usize, node: Node, failed: &mut BTreeSet<(usize, usize)>) -> bool {
        let (combinator, compound) = &self.parts[last];
        if !compound.matches(node) || failed.contains(&(last, node.id().get_usize())) {
            return false;
        }
        if last == 0 {
            return true;
        }
        let before = |node| self.matches_up_to(last - 1, node, failed);
        let is_found = match combinator {
            Combinator::Descendant => node.ancestors().skip(1).filter(Node::is_element).any(before),
            Combinator::Child => node.parent_element().is_some_and(before),
            Combinator::Next => node.prev_sibling_element().is_some_and(before),
            Combinator::Later => node.prev_siblings().skip(1).filter(Node::is_element).any(before),
        };
        if !is_found {
            failed.insert((last, node.id().get_usize()));
        }
        is_found
    }
}

fn added(a: (usize, usize, usize), b: (usize, usize, usize)) -> (usize, usize, usize) {
    (a.0 + b.0, a.1 + b.1, a.2 + b.2)
}

fn name_end(text: &str) -> usize {
    text.find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_')).unwrap_or(text.len())
}

impl Compound {
    fn parse(text: &str) -> Option<(Self, &str)> {
        let mut compound = Self::default();
        let mut rest = text;
        let end = name_end(rest);
        if end > 0 {
            compound.tag = Some(rest[..end].to_owned());
            rest = &rest[end..];
        } else if let Some(after) = rest.strip_prefix('*') {
            rest = after;
        }
        while let Some(mark) = rest.chars().next() {
            match mark {
                '#' | '.' => {
                    let end = 1 + name_end(&rest[1..]);
                    let name = rest[1..end].to_owned();
                    if name.is_empty() {
                        return None;
                    }
                    compound.tests.push(if mark == '#' { Test::Id(name) } else { Test::Class(name) });
                    rest = &rest[end..];
                }
                '[' => {
                    let (inside, after) = rest[1..].split_once(']')?;
                    compound.tests.push(attribute_test(inside)?);
                    rest = after;
                }
                ':' => {
                    let end = 1 + name_end(&rest[1..]);
                    let name = rest[1..end].to_ascii_lowercase();
                    rest = &rest[end..];
                    let argument = match rest.strip_prefix('(') {
                        Some(inside) => {
                            let (argument, after) = arguments_of(inside);
                            rest = after;
                            Some(argument.trim())
                        }
                        None => None,
                    };
                    compound.tests.push(pseudo_test(&name, argument)?);
                }
                c if c.is_ascii_whitespace() || matches!(c, '>' | '+' | '~') => break,
                _ => return None,
            }
        }
        (rest.len() < text.len()).then_some((compound, rest))
    }

    fn specificity(&self) -> (usize, usize, usize) {
        let own = (0, 0, usize::from(self.tag.is_some()));
        self.tests.iter().fold(own, |sum, test| {
            let more = match test {
                Test::Id(_) => (1, 0, 0),
                Test::Not(inside) => inside.specificity(),
                _ => (0, 1, 0),
            };
            added(sum, more)
        })
    }

    fn matches(&self, node: Node) -> bool {
        self.tag.as_deref().is_none_or(|tag| tag == node.tag_name().name())
            && self.tests.iter().all(|test| test.matches(node))
    }
}

fn attribute_test(inside: &str) -> Option<Test> {
    let Some((name, value)) = inside.split_once('=') else {
        return Some(Test::Attribute(inside.trim().to_owned(), None));
    };
    let (name, how) = match name.chars().last()? {
        how @ ('^' | '$' | '*' | '~' | '|') => (&name[..name.len() - 1], how),
        _ => (name, '='),
    };
    Some(Test::Attribute(name.trim().to_owned(), Some((how, unquoted(value.trim()).to_owned()))))
}

fn pseudo_test(name: &str, argument: Option<&str>) -> Option<Test> {
    let nth = |step, offset, from_end, of_type| Some(Test::Nth { step, offset, from_end, of_type });
    match (name, argument) {
        ("root", None) => Some(Test::Root),
        ("empty", None) => Some(Test::Empty),
        ("first-child", None) => nth(0, 1, false, false),
        ("last-child", None) => nth(0, 1, true, false),
        ("first-of-type", None) => nth(0, 1, false, true),
        ("last-of-type", None) => nth(0, 1, true, true),
        ("nth-child" | "nth-of-type" | "nth-last-child" | "nth-last-of-type", Some(argument)) => {
            let (step, offset) = step_and_offset(argument)?;
            nth(step, offset, name.contains("last"), name.ends_with("of-type"))
        }
        ("not", Some(argument)) => {
            let (inside, rest) = Compound::parse(argument)?;
            rest.is_empty().then_some(Test::Not(inside))
        }
        _ => None,
    }
}

fn step_and_offset(text: &str) -> Option<(i64, i64)> {
    let text: String = text.to_ascii_lowercase().split_ascii_whitespace().collect();
    match text.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some((step, offset)) = text.split_once('n') else {
        return Some((0, text.parse().ok()?));
    };
    let step = match step {
        "" | "+" => 1,
        "-" => -1,
        step => step.parse().ok()?,
    };
    Some((step, if offset.is_empty() { 0 } else { offset.parse().ok()? }))
}

impl Test {
    fn matches(&self, node: Node) -> bool {
        match self {
            Self::Id(id) => node.attribute("id") == Some(id),
            Self::Class(class) => {
                node.attribute("class").is_some_and(|names| names.split_ascii_whitespace().any(|name| name == class))
            }
            Self::Attribute(name, test) => {
                let Some(found) = node.attributes().find(|attribute| attribute.name() == name) else {
                    return false;
                };
                let found = found.value();
                test.as_ref().is_none_or(|(how, wanted)| match how {
                    '^' => found.starts_with(wanted.as_str()),
                    '$' => found.ends_with(wanted.as_str()),
                    '*' => found.contains(wanted.as_str()),
                    '~' => found.split_ascii_whitespace().any(|word| word == wanted),
                    '|' => found == wanted || found.strip_prefix(wanted.as_str()).is_some_and(|r| r.starts_with('-')),
                    _ => found == wanted,
                })
            }
            Self::Root => node.parent_element().is_none(),
            Self::Empty => !node.children().any(|child| child.is_element() || child.is_text()),
            Self::Nth { step, offset, from_end, of_type } => {
                let counts = |other: &Node| other.is_element() && (!of_type || other.tag_name() == node.tag_name());
                let index = if *from_end {
                    node.next_siblings().filter(counts).count()
                } else {
                    node.prev_siblings().filter(counts).count()
                } as i64;
                let past = index.saturating_sub(*offset);
                past == 0 || (past.checked_rem(*step) == Some(0) && (past > 0) == (*step > 0))
            }
            Self::Not(inside) => !inside.matches(node),
        }
    }
}

#[cfg(test)]
mod tests {
    use roxmltree::Document;

    use super::Sheet;

    fn fills(css: &str) -> Vec<Option<String>> {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><style>{css}</style><g id="row" fill="gray"><circle class="dot a"/><rect/><circle class="dot"/><circle data-n="3"/></g></svg>"#
        );
        let document = Document::parse(&svg).expect("an SVG");
        let sheet = Sheet::read(document.root_element());
        let row = document.descendants().find(|node| node.attribute("id") == Some("row")).expect("the row");
        row.children().map(|node| sheet.specified(node, "fill")).collect()
    }

    fn told(fills: &[Option<String>]) -> Vec<&str> {
        fills.iter().map(|fill| fill.as_deref().unwrap_or("-")).collect()
    }

    #[test]
    fn selectors_pick_the_elements_a_browser_picks() {
        for (selector, expected) in [
            ("circle", ["red", "gray", "red", "red"]),
            (".dot.a", ["red", "gray", "gray", "gray"]),
            ("#row > circle:nth-child(3)", ["gray", "gray", "red", "gray"]),
            ("circle:nth-of-type(2n+1)", ["red", "gray", "gray", "red"]),
            ("circle:not(.dot)", ["gray", "gray", "gray", "red"]),
            ("rect + circle", ["gray", "gray", "red", "gray"]),
            ("rect ~ circle", ["gray", "gray", "red", "red"]),
            ("svg [data-n='3']", ["gray", "gray", "gray", "red"]),
            ("g :last-child", ["gray", "gray", "gray", "red"]),
            ("circle:nth-child(-n-9223372036854775807)", ["gray", "gray", "gray", "gray"]),
            ("circle:hover", ["gray", "gray", "gray", "gray"]),
        ] {
            assert_eq!(told(&fills(&format!("{selector}{{fill:red}}").replace('>', "&gt;"))), expected, "{selector}");
        }
    }

    #[test]
    fn the_more_specific_the_later_and_the_important_rule_wins() {
        assert_eq!(told(&fills("#row .dot{fill:red}.dot{fill:blue}"))[0], "red");
        assert_eq!(told(&fills(".dot{fill:red}.dot{fill:blue}"))[0], "blue");
        assert_eq!(told(&fills(".dot{fill:red!important}#row .dot{fill:blue}"))[0], "red");
    }

    #[test]
    fn a_long_selector_that_never_matches_ends_quickly() {
        for (selector, body) in [
            (format!("text {}circle", "g ".repeat(12)), format!("{}<circle/>{}", "<g>".repeat(60), "</g>".repeat(60))),
            (format!("text ~ {}circle", "g ~ ".repeat(12)), format!("{}<circle/>", "<g/>".repeat(60))),
        ] {
            let source = format!("<svg><style>{selector}{{fill:red}}</style>{body}</svg>");
            let document = Document::parse(&source).expect("an SVG");
            let circle = document.descendants().find(|node| node.has_tag_name("circle")).expect("a circle");
            assert_eq!(Sheet::read(document.root_element()).specified(circle, "fill"), None);
        }
    }

    #[test]
    fn variables_and_the_media_a_render_has_are_applied() {
        assert_eq!(told(&fills("svg{--c:red}.dot{fill:var(--c)}rect{fill:var(--none, blue)}"))[..2], ["red", "blue"]);
        let media = "@media (prefers-reduced-motion: no-preference){.dot{fill:red}}\
                     @media (prefers-reduced-motion: reduce){.dot{fill:blue}}";
        assert_eq!(told(&fills(media))[0], "red");
    }
}
