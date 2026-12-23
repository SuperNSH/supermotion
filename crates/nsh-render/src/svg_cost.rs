use rustc_hash::FxHashMap;

const MAX_DEPTH: usize = 512;
const MAX_DRAWN: u64 = 1_000_000;
// why: Skia scales a pattern tile down by its area, so a thin tile still becomes one row of up to 2^29 pixels.
const MAX_TILE_RATIO: f64 = 1_000_000.0;
const SKIPPED: [(&str, &str); 4] = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>"), ("<!", ">")];
const LINKING: [&str; 5] = ["use", "pattern", "linearGradient", "radialGradient", "filter"];

#[derive(Default)]
struct Element<'a> {
    name: &'a str,
    parts: Vec<usize>,
    links: Vec<&'a str>,
    reads: Vec<&'a str>,
    size: [Option<f64>; 2],
    result: Option<&'a str>,
}

#[derive(Clone, Copy, Default)]
struct Cost {
    drawn: u64,
    depth: usize,
}

struct Page<'a> {
    elements: Vec<Element<'a>>,
    ids: FxHashMap<&'a str, usize>,
}

pub(crate) fn check(svg: &[u8]) -> Result<(), String> {
    let svg = String::from_utf8_lossy(svg);
    let page = Page::read(&svg);
    if page.elements.iter().any(Element::is_thin_tile) {
        return Err(format!("the SVG has a pattern over {MAX_TILE_RATIO} times as long as it is wide"));
    }
    let cost = page.cost();
    if cost.depth > MAX_DEPTH {
        return Err(format!("the SVG nests its elements deeper than {MAX_DEPTH}"));
    }
    if cost.drawn > MAX_DRAWN {
        return Err(format!("the SVG draws more than {MAX_DRAWN} elements, counting each use of a shared one"));
    }
    Ok(())
}

fn leading_number(value: &str) -> Option<f64> {
    let value = value.trim_start();
    let end = value.find(|c: char| !matches!(c, '0'..='9' | '.' | '+' | '-' | 'e' | 'E')).unwrap_or(value.len());
    value[..end].trim_end_matches(['e', 'E']).parse().ok()
}

impl Element<'_> {
    fn is_thin_tile(&self) -> bool {
        let [Some(width), Some(height)] = self.size else { return false };
        self.name == "pattern" && width.max(height) > width.min(height).max(f64::MIN_POSITIVE) * MAX_TILE_RATIO
    }
}

fn attributes(tag: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = tag;
    std::iter::from_fn(move || {
        let (name, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next().filter(|quote| matches!(quote, '"' | '\''))?;
        let (value, left) = after[1..].split_once(quote)?;
        rest = left;
        Some((name.trim(), value))
    })
}

fn tag_length(text: &str) -> usize {
    let mut quote = None;
    let end = text.bytes().position(|byte| {
        match quote {
            Some(open) if open == byte => quote = None,
            Some(_) => {}
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            None => return byte == b'>',
        }
        false
    });
    end.unwrap_or(text.len())
}

impl<'a> Page<'a> {
    fn read(svg: &'a str) -> Self {
        let mut page = Self { elements: vec![Element::default()], ids: FxHashMap::default() };
        let mut open = vec![0];
        let mut rest = svg;
        while let Some(at) = rest.find('<') {
            rest = &rest[at..];
            if let Some((_, end)) = SKIPPED.iter().find(|(start, _)| rest.starts_with(start)) {
                rest = rest.find(end).map_or("", |at| &rest[at + end.len()..]);
                continue;
            }
            let tag = &rest[1..tag_length(rest)];
            rest = rest.get(tag.len() + 2..).unwrap_or("");
            if tag.starts_with('/') {
                if open.len() > 1 {
                    open.pop();
                }
                continue;
            }
            let index = page.elements.len();
            page.elements[open[open.len() - 1]].parts.push(index);
            page.add(tag, index);
            if !tag.ends_with('/') {
                open.push(index);
            }
        }
        page
    }

    fn add(&mut self, tag: &'a str, index: usize) {
        let (name, rest) = tag.split_once(|c: char| c.is_ascii_whitespace()).unwrap_or((tag, ""));
        let mut element = Element { name: name.trim_end_matches('/'), ..Element::default() };
        for (name, value) in attributes(rest) {
            match name {
                "id" => drop(self.ids.entry(value).or_insert(index)),
                "in" | "in2" => element.reads.push(value),
                "result" => element.result = Some(value),
                "width" => element.size[0] = leading_number(value),
                "height" => element.size[1] = leading_number(value),
                "href" | "xlink:href" if LINKING.contains(&element.name) => {
                    element.links.extend(value.trim().strip_prefix('#'));
                }
                _ => element.links.extend(value.split("url(").skip(1).filter_map(|link| {
                    let link = link.split_once(')')?.0;
                    link.trim_matches(|c: char| c.is_ascii_whitespace() || matches!(c, '"' | '\'')).strip_prefix('#')
                })),
            }
        }
        self.elements.push(element);
    }

    fn cost(&self) -> Cost {
        let linked = |element: &Element| -> Vec<usize> {
            let links = element.links.iter().filter_map(|link| self.ids.get(link));
            element.parts.iter().chain(links).copied().collect()
        };
        let below: Vec<Vec<usize>> = self.elements.iter().map(linked).collect();
        let mut costs = vec![Cost::default(); below.len()];
        let mut is_seen = vec![false; below.len()];
        let mut open = vec![(0, 0)];
        while let Some((element, next)) = open.last_mut() {
            if let Some(&child) = below[*element].get(*next) {
                *next += 1;
                if !std::mem::replace(&mut is_seen[child], true) {
                    open.push((child, 0));
                }
                continue;
            }
            let element = *element;
            let mut cost = Cost { drawn: self.filter_steps(element).max(1), depth: 0 };
            for &child in &below[element] {
                cost.drawn = cost.drawn.saturating_add(costs[child].drawn);
                cost.depth = cost.depth.max(costs[child].depth);
            }
            cost.depth += 1;
            costs[element] = cost;
            open.pop();
        }
        costs[0]
    }

    fn filter_steps(&self, filter: usize) -> u64 {
        if self.elements[filter].name != "filter" {
            return 0;
        }
        let mut named: FxHashMap<&str, u64> = FxHashMap::default();
        let mut last = 1;
        for effect in self.elements[filter].parts.iter().map(|part| &self.elements[*part]) {
            let nodes = effect.parts.iter().map(|part| &self.elements[*part]).filter(|part| part.name == "feMergeNode");
            let nodes: Vec<&Element> = nodes.collect();
            let whole = std::slice::from_ref(&effect);
            let readers = if nodes.is_empty() { whole } else { nodes.as_slice() };
            let mut steps: u64 = 1;
            for reader in readers {
                if reader.reads.is_empty() {
                    steps = steps.saturating_add(last);
                }
                for read in &reader.reads {
                    steps = steps.saturating_add(named.get(read).copied().unwrap_or(1));
                }
            }
            last = steps;
            named.extend(effect.result.map(|name| (name, steps)));
        }
        last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(body: &str) -> Result<(), String> {
        check(format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>{body}</svg>").as_bytes())
    }

    fn doubling(steps: usize, link: impl Fn(usize) -> String) -> String {
        (0..steps).map(link).collect()
    }

    #[test]
    fn uses_that_multiply_are_refused_and_plain_ones_are_not() {
        let uses = |steps| {
            let group =
                |step: usize| format!("<g id='a{}'>{}</g>", step + 1, format!("<use href='#a{step}'/>").repeat(2));
            checked(&format!("<rect id='a0' width='1' height='1'/>{}", doubling(steps, group)))
        };
        uses(12).unwrap();
        assert!(uses(40).unwrap_err().contains("draws more than"));
        let masks = |step: usize| {
            format!(
                "<mask id='m{}'>{}</mask>",
                step + 1,
                format!("<rect style='mask: url( \"#m{step}\" )'/>").repeat(2)
            )
        };
        assert!(checked(&doubling(40, masks)).unwrap_err().contains("draws more than"));
    }

    #[test]
    fn filter_results_that_multiply_are_refused() {
        let filter = |steps| {
            let effect = |step: usize| format!("<feBlend in='r{step}' in2='r{step}' result='r{}'/>", step + 1);
            checked(&format!("<filter id='f'><feOffset result='r0'/>{}</filter>", doubling(steps, effect)))
        };
        filter(12).unwrap();
        assert!(filter(40).unwrap_err().contains("draws more than"));
        checked(&format!("<filter id='f'>{}</filter>", "<feOffset dx='1'/>".repeat(500))).unwrap();
    }

    #[test]
    fn a_pattern_with_a_thin_tile_is_refused() {
        let tile = |size: &str| checked(&format!("<pattern id='p' {size}><rect width='2' height='2'/></pattern>"));
        for size in ["width='4' height='4'", "width='100%' height='2'", "height='99999'", "width='1em' height='1000px'"]
        {
            tile(size).unwrap();
        }
        for size in ["width='4' height='99999999999'", "width='4294967295px' height='4'", "width='1e30' height='1'"] {
            assert!(tile(size).unwrap_err().contains("as long as"), "{size}");
        }
    }

    #[test]
    fn deep_nesting_is_refused_and_loops_end() {
        checked(&format!("{}{}", "<g>".repeat(400), "</g>".repeat(400))).unwrap();
        assert!(checked(&"<g>".repeat(20_000)).unwrap_err().contains("deeper than"));
        let chain: String =
            (0..20_000).map(|step| format!("<g id='c{step}'><use href='#c{}'/></g>", step + 1)).collect();
        assert!(checked(&chain).unwrap_err().contains("deeper than"));
        checked("<g id='a'><use xlink:href='#b'/></g><g id='b'><use xlink:href='#a'/></g>").unwrap();
    }

    #[test]
    fn marks_inside_comments_text_and_values_are_not_elements() {
        let noise = "<!-- <g> --><![CDATA[<g>]]><?note <g>?><text a='>' b=\"'<g\">1 &lt; 2</text>".repeat(2_000);
        checked(&noise).unwrap();
        for cut in 0..200 {
            let _ = check(&noise.as_bytes()[..cut]);
        }
    }
}
