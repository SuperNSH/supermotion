use std::collections::BTreeMap;

use roxmltree::Node;

use super::{
    Changes, Page, base_value,
    bounds::bounds,
    clock::offset_value,
    css::split_top,
    easing::Easing,
    paints,
    transform::{IDENTITY, Length, Matrix, Step, length_of, moved, product, steps, toward, whole},
    value::{Lengths, Quantity, Value, alike, quantities},
};

const PLACED: [&str; 4] = ["translate", "rotate", "scale", "transform"];
const SILENT: [&str; 5] =
    ["animation-timing-function", "animation-composition", "will-change", "transform-origin", "transform-box"];
const SNAP: f64 = 1e-9;

#[derive(Clone, Debug)]
struct Timing {
    duration: f64,
    delay: f64,
    easing: Option<Easing>,
    turns: f64,
    direction: Direction,
    holds_before: bool,
    holds_after: bool,
    paused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Direction {
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

enum Track {
    Values(Vec<Stop<Value>>),
    Steps(Vec<Stop<Vec<Step>>>),
}

struct Stop<T> {
    offset: f64,
    easing: Easing,
    value: T,
}

struct Animation {
    timing: Timing,
    tracks: BTreeMap<String, Track>,
}

pub(super) struct Animations {
    list: Vec<Animation>,
    place: Option<Place>,
}

struct Place {
    corner: (f64, f64),
    lengths: Lengths,
    origin: (Length, Length),
    own: BTreeMap<&'static str, Vec<Step>>,
    unit: f64,
    view: (f64, f64),
}

const LISTS: [&str; 8] = [
    "animation-name",
    "animation-duration",
    "animation-delay",
    "animation-timing-function",
    "animation-iteration-count",
    "animation-direction",
    "animation-fill-mode",
    "animation-play-state",
];

fn words(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut depth = 0usize;
    let mut start = None;
    for (at, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c.is_ascii_whitespace() && depth == 0 => {
                found.extend(start.take().map(|start| &text[start..at]));
                continue;
            }
            _ => {}
        }
        start.get_or_insert(at);
    }
    found.extend(start.map(|start| &text[start..]));
    found
}

fn longhand_of(word: &str, taken: &[Option<&str>; 8]) -> usize {
    if offset_value(word).is_some() && word.ends_with('s') {
        return if taken[1].is_none() { 1 } else { 2 };
    }
    let known = match word.to_ascii_lowercase().as_str() {
        "infinite" => 4,
        "normal" | "reverse" | "alternate" | "alternate-reverse" => 5,
        "none" | "forwards" | "backwards" | "both" => 6,
        "running" | "paused" => 7,
        word if word.parse::<f64>().is_ok() => 4,
        word if word.contains('(') || Easing::parse(word).is_some() => 3,
        _ => 0,
    };
    if taken[known].is_none() { known } else { 0 }
}

fn lists_of(declared: &[(String, String)]) -> [Vec<String>; 8] {
    let mut lists: [Vec<String>; 8] = Default::default();
    for (name, value) in declared {
        let name = name.strip_prefix("-webkit-").unwrap_or(name);
        if name == "animation" {
            lists = Default::default();
            for part in split_top(value, ',') {
                let mut taken: [Option<&str>; 8] = [None; 8];
                for word in words(part) {
                    taken[longhand_of(word, &taken)] = Some(word);
                }
                let usual = ["none", "0s", "0s", "ease", "1", "normal", "none", "running"];
                for ((list, word), usual) in lists.iter_mut().zip(taken).zip(usual) {
                    list.push(word.unwrap_or(usual).to_owned());
                }
            }
        } else if let Some(at) = LISTS.iter().position(|known| *known == name) {
            lists[at] = split_top(value, ',').into_iter().map(str::to_owned).collect();
        }
    }
    lists
}

impl Timing {
    fn read(lists: &[Vec<String>; 8], index: usize) -> Self {
        let word = |list: usize| {
            let list = &lists[list];
            list.get(index % list.len().max(1)).map(|word| word.trim().to_ascii_lowercase()).unwrap_or_default()
        };
        let fill = word(6);
        Self {
            duration: offset_value(&word(1)).unwrap_or(0.0).max(0.0),
            delay: offset_value(&word(2)).unwrap_or(0.0),
            easing: if lists[3].is_empty() { Some(Easing::EASE) } else { Easing::parse(&word(3)) },
            turns: match word(4).as_str() {
                "infinite" => f64::INFINITY,
                count => count.parse().unwrap_or(1.0),
            },
            direction: match word(5).as_str() {
                "reverse" => Direction::Reverse,
                "alternate" => Direction::Alternate,
                "alternate-reverse" => Direction::AlternateReverse,
                _ => Direction::Normal,
            },
            holds_before: matches!(fill.as_str(), "backwards" | "both"),
            holds_after: matches!(fill.as_str(), "forwards" | "both"),
            paused: word(7) == "paused",
        }
    }

    fn progress(&self, time: f64) -> Option<f64> {
        let since = if self.paused { 0.0 } else { time } - self.delay;
        let active = if self.duration > 0.0 { self.duration * self.turns } else { 0.0 };
        let turns = if since < 0.0 {
            self.holds_before.then_some(0.0)?
        } else if since >= active {
            self.holds_after.then_some(self.turns)?
        } else {
            since / self.duration
        };
        let nearest = turns.round();
        let snapped = if (turns - nearest).abs() < SNAP { nearest } else { turns };
        let ended = since >= active && since >= 0.0;
        let (turn, progress) = if ended && snapped.fract() == 0.0 && snapped > 0.0 {
            (snapped - 1.0, 1.0)
        } else {
            (snapped.floor(), snapped.fract())
        };
        let odd = turn.rem_euclid(2.0) == 1.0;
        let backwards = match self.direction {
            Direction::Normal => false,
            Direction::Reverse => true,
            Direction::Alternate => odd,
            Direction::AlternateReverse => !odd,
        };
        Some(if backwards { 1.0 - progress } else { progress })
    }
}

impl<T> Stop<T> {
    fn around(stops: &[Self], progress: f64) -> (&T, &T, f64) {
        let after = stops.partition_point(|stop| stop.offset <= progress).clamp(1, stops.len() - 1);
        let (from, to) = (&stops[after - 1], &stops[after]);
        let part = if to.offset > from.offset { (progress - from.offset) / (to.offset - from.offset) } else { 1.0 };
        (&from.value, &to.value, from.easing.at(part.clamp(0.0, 1.0)))
    }
}

fn value_at(name: &str, stops: &[Stop<Value>], progress: f64) -> Value {
    let (from, to, amount) = Stop::around(stops, progress);
    if let Some(value) = from.toward(to, amount) {
        return value;
    }
    let shown = |value: &Value| matches!(value, Value::Word(word) if word == "visible");
    if name == "visibility" && amount > 0.0 && amount < 1.0 && (shown(from) || shown(to)) {
        return Value::Word("visible".to_owned());
    }
    if amount < 0.5 { from.clone() } else { to.clone() }
}

impl Animations {
    pub(super) fn read(node: Node, page: &Page, still: &mut Vec<String>) -> Option<Self> {
        let declared: Vec<(String, String)> = page
            .sheet
            .cascade(node)
            .into_iter()
            .filter(|(name, _)| name.trim_start_matches("-webkit-").starts_with("animation"))
            .map(|(name, value)| (name, page.sheet.with_variables(node, &value)))
            .collect();
        let lists = lists_of(&declared);
        let mut list = Vec::new();
        for (index, name) in lists[0].iter().enumerate() {
            let name = super::css::unquoted(name);
            let Some(frames) = page.sheet.keyframes(name) else {
                continue;
            };
            let timing = Timing::read(&lists, index);
            let Some(easing) = timing.easing.clone() else {
                still.push(format!("@keyframes {name}, whose timing function cannot be read"));
                continue;
            };
            let mut animation = Animation { timing, tracks: BTreeMap::new() };
            let mut stops: BTreeMap<String, Vec<(f64, Easing, String)>> = BTreeMap::new();
            for frame in frames {
                let own =
                    frame.declarations.iter().rev().find(|found| found.name.ends_with("animation-timing-function"));
                let easing = own.and_then(|found| Easing::parse(&found.value)).unwrap_or_else(|| easing.clone());
                for found in frame.declarations.iter() {
                    let property = found.name.strip_prefix("-webkit-").unwrap_or(&found.name);
                    let list = stops.entry(property.to_owned()).or_default();
                    if list.last().is_some_and(|last| last.0 == frame.offset) {
                        list.pop();
                    }
                    list.push((frame.offset, easing.clone(), page.sheet.with_variables(node, &found.value)));
                }
            }
            for (property, stops) in stops {
                if SILENT.contains(&property.as_str()) {
                    continue;
                }
                match track(node, &property, stops, &easing, page) {
                    Some(track) => drop(animation.tracks.insert(property, track)),
                    None => still.push(format!("{property} in @keyframes {name}")),
                }
            }
            list.push(animation);
        }
        let places = list.iter().any(|animation| PLACED.iter().any(|name| animation.tracks.contains_key(*name)));
        (!list.is_empty()).then(|| Self { place: places.then(|| Place::of(node, page)), list })
    }

    pub(super) fn change(&self, time: f64, changes: &mut Changes) {
        let mut values: BTreeMap<&str, Value> = BTreeMap::new();
        let mut matrices: BTreeMap<&str, Matrix> = BTreeMap::new();
        for animation in &self.list {
            let Some(progress) = animation.timing.progress(time) else {
                continue;
            };
            for (name, track) in &animation.tracks {
                match (track, &self.place) {
                    (Track::Values(stops), _) => drop(values.insert(name, value_at(name, stops, progress))),
                    (Track::Steps(stops), Some(place)) => {
                        let (from, to, amount) = Stop::around(stops, progress);
                        matrices.insert(name, toward(from, to, amount, place.lengths));
                    }
                    (Track::Steps(_), None) => {}
                }
            }
        }
        for (name, value) in values {
            changes.put(name, value.text());
        }
        if !matrices.is_empty()
            && let Some(place) = &self.place
        {
            changes.place(place.matrix(&matrices, changes.placed.is_some()));
        }
    }
}

fn track(node: Node, property: &str, stops: Vec<(f64, Easing, String)>, easing: &Easing, page: &Page) -> Option<Track> {
    if PLACED.contains(&property) {
        let own = own_steps(node, property, page).unwrap_or_default();
        let read = |text: &str| if text == "inherit" || text == "initial" { None } else { placed(property, text) };
        return filled(stops, easing, own, read).map(Track::Steps);
    }
    if !paints(property) {
        return None;
    }
    let base = base_value(node, property, page).unwrap_or_else(|| Value::Word("none".to_owned()));
    let effects = ["filter", "clip-path", "mask"].contains(&property);
    let read = |text: &str| {
        let value = Value::read(property, text);
        let refused = match &value {
            Value::Word(word) if effects => !(word == "none" || word.starts_with("url(")),
            Value::Word(word) => word.contains("calc("),
            _ => false,
        };
        (!refused).then_some(value)
    };
    let mut stops = filled(stops, easing, base, read)?;
    let mut values: Vec<Value> = stops.iter().map(|stop| stop.value.clone()).collect();
    alike(property, &mut values, page.lengths);
    for (stop, value) in stops.iter_mut().zip(values) {
        stop.value = value;
    }
    Some(Track::Values(stops))
}

fn filled<T: Clone>(
    stops: Vec<(f64, Easing, String)>,
    easing: &Easing,
    base: T,
    read: impl Fn(&str) -> Option<T>,
) -> Option<Vec<Stop<T>>> {
    let mut found = Vec::with_capacity(stops.len() + 2);
    for (offset, easing, text) in stops {
        found.push(Stop { offset, easing, value: read(text.trim())? });
    }
    if found.first().is_none_or(|first| first.offset > 0.0) {
        found.insert(0, Stop { offset: 0.0, easing: easing.clone(), value: base.clone() });
    }
    if found.last().is_none_or(|last| last.offset < 1.0) {
        found.push(Stop { offset: 1.0, easing: easing.clone(), value: base });
    }
    Some(found)
}

fn placed(property: &str, text: &str) -> Option<Vec<Step>> {
    if property == "transform" || text == "none" {
        return steps(text);
    }
    let arguments = words(text).join(",");
    steps(&format!("{property}({arguments})"))
}

fn own_steps(node: Node, property: &str, page: &Page) -> Option<Vec<Step>> {
    placed(property, page.sheet.specified(node, property)?.trim())
}

fn origin_of(text: &str) -> Option<(Length, Length)> {
    let parts = words(text);
    if parts.is_empty() {
        return None;
    }
    let mut across = None;
    let mut down = None;
    let mut free = Vec::new();
    for word in parts.into_iter().take(2) {
        match word.to_ascii_lowercase().as_str() {
            "left" => across = Some(Length::share(0.0)),
            "right" => across = Some(Length::share(1.0)),
            "top" => down = Some(Length::share(0.0)),
            "bottom" => down = Some(Length::share(1.0)),
            "center" => free.push(Length::share(0.5)),
            _ => free.push(length_of(quantities(word)?.first()?)?),
        }
    }
    let mut free = free.into_iter();
    let across = across.or_else(|| free.next()).unwrap_or(Length::share(0.5));
    Some((across, down.or_else(|| free.next()).unwrap_or(Length::share(0.5))))
}

impl Place {
    fn of(node: Node, page: &Page) -> Self {
        let root = node.parent_element().is_none();
        let kind = page.sheet.specified(node, "transform-box");
        let own_box = match kind.as_deref().map(str::trim) {
            Some("fill-box" | "content-box" | "stroke-box" | "border-box") if !root => bounds(node, page),
            _ => None,
        };
        let (corner, lengths) = match own_box {
            Some(found) => (
                (f64::from(found.left), f64::from(found.top)),
                Lengths { width: f64::from(found.width()), height: f64::from(found.height()) },
            ),
            None => ((0.0, 0.0), page.lengths),
        };
        let written = page.sheet.specified(node, "transform-origin").and_then(|text| origin_of(&text));
        let nothing = length_of(&Quantity::plain(0.0)).unwrap_or_default();
        let origin =
            written.unwrap_or(if root { (Length::share(0.5), Length::share(0.5)) } else { (nothing, nothing) });
        let own = PLACED.into_iter().filter_map(|name| Some((name, own_steps(node, name, page)?))).collect();
        let unit = if root { page.root_unit } else { 1.0 };
        let lengths = Lengths { width: lengths.width / unit, height: lengths.height / unit };
        Self { corner, lengths, origin, own, unit, view: if root { page.view_corner } else { (0.0, 0.0) } }
    }

    fn matrix(&self, moving: &BTreeMap<&str, Matrix>, has_smil: bool) -> Matrix {
        let x = self.corner.0 + self.origin.0.of(self.lengths.width);
        let y = self.corner.1 + self.origin.1.of(self.lengths.height);
        let placed = PLACED.iter().fold(moved(x, y), |matrix, name| {
            let own = || {
                if has_smil && *name == "transform" {
                    IDENTITY
                } else {
                    self.own.get(name).map_or(IDENTITY, |steps| whole(steps, self.lengths))
                }
            };
            product(matrix, moving.get(name).copied().unwrap_or_else(own))
        });
        let placed = product(placed, moved(-x, -y));
        let into_view = [self.unit, 0.0, 0.0, self.unit, self.view.0, self.view.1];
        let out_of_view =
            [1.0 / self.unit, 0.0, 0.0, 1.0 / self.unit, -self.view.0 / self.unit, -self.view.1 / self.unit];
        product(product(into_view, placed), out_of_view)
    }
}

#[cfg(test)]
mod tests {
    use super::{Length, origin_of};

    #[test]
    fn transform_origin_splits_outside_parentheses() {
        assert_eq!(origin_of("left top"), Some((Length::share(0.0), Length::share(0.0))));
        assert_eq!(origin_of("bottom right"), Some((Length::share(1.0), Length::share(1.0))));
        assert_eq!(origin_of("50% 50% 10px"), Some((Length::share(0.5), Length::share(0.5))));
        assert_eq!(origin_of("calc(50% + 10px) top"), None);
        assert_eq!(origin_of("left calc(50% + 10px)"), None);
        assert_eq!(origin_of(""), None);
    }
}
