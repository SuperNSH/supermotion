use std::collections::BTreeMap;

use roxmltree::Node;
use skia_safe::{ContourMeasureIter, Path, utils::parse_path};

use super::{
    Changes, Page, base_value,
    clock::{Clock, Interval, Moment, Phase, Restart, clock_value, named_moment, offset_value},
    transform::{IDENTITY, Matrix, matrix_text, moved, product, steps, turned, whole},
    value::{Keys, Lengths, Mode, Value, alike, quantities},
};

pub(super) const TIMED: [&str; 6] = ["animate", "animateColor", "animateTransform", "animateMotion", "set", "discard"];

pub(super) struct Smil {
    clock: usize,
    attribute: String,
    additive: bool,
    accumulate: bool,
    effect: Effect,
}

enum Effect {
    Values(Keys),
    Toward { amounts: Keys, to: Value, base: Option<Value> },
    Transform { kind: Kind, keys: Keys },
    Travel { path: Path, keys: Keys, turn: Turn },
    Removal,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Translate,
    Scale,
    Rotate,
    SkewX,
    SkewY,
}

#[derive(Clone, Copy)]
enum Turn {
    Fixed(f64),
    Along(f64),
}

#[derive(Default)]
pub(super) struct Bases {
    values: BTreeMap<String, Value>,
    matrices: BTreeMap<String, Matrix>,
}

fn list(node: Node, name: &str) -> Option<Vec<String>> {
    let mut parts: Vec<String> = node.attribute(name)?.split(';').map(|part| part.trim().to_owned()).collect();
    if parts.last().is_some_and(String::is_empty) {
        parts.pop();
    }
    (!parts.is_empty()).then_some(parts)
}

pub(super) fn clock_of(node: Node, clock_named: &impl Fn(&str) -> Option<usize>) -> (Clock, Vec<String>) {
    let mut waits = Vec::new();
    let mut moments = |name: &str| {
        list(node, name).map(|parts| {
            let read = |part: &String| match offset_value(part) {
                Some(time) => Some(Moment::At(time)),
                None => named_moment(part)
                    .and_then(|(id, edge, offset)| Some(Moment::After { clock: clock_named(id)?, edge, offset })),
            };
            let moments: Vec<Moment> = parts.iter().filter_map(read).collect();
            if name == "begin" && moments.is_empty() {
                waits.clone_from(&parts);
            }
            moments
        })
    };
    let begins = moments("begin").unwrap_or_else(|| vec![Moment::At(0.0)]);
    let ends = moments("end");
    let time = |name| node.attribute(name).and_then(clock_value);
    let endless = |name, read: fn(&str) -> Option<f64>| {
        let text = node.attribute(name)?.trim();
        if text == "indefinite" { Some(f64::INFINITY) } else { read(text).filter(|value| *value > 0.0) }
    };
    let clock = Clock {
        begins,
        ends,
        duration: time("dur").filter(|duration| *duration > 0.0),
        repeat_count: endless("repeatCount", |text| text.parse().ok()),
        repeat_duration: endless("repeatDur", clock_value),
        shortest: time("min").unwrap_or(0.0),
        longest: time("max").unwrap_or(f64::INFINITY),
        restart: match node.attribute("restart") {
            Some("never") => Restart::Never,
            Some("whenNotActive") => Restart::WhenNotActive,
            _ => Restart::Always,
        },
        freeze: node.attribute("fill") == Some("freeze"),
    };
    (clock, waits)
}

fn mode_of(node: Node, default: Mode) -> Mode {
    match node.attribute("calcMode") {
        Some("discrete") => Mode::Discrete,
        Some("linear") => Mode::Linear,
        Some("paced") => Mode::Paced,
        Some("spline") => Mode::Spline,
        _ => default,
    }
}

fn keys_of(node: Node, values: Vec<Value>, mode: Mode) -> Result<Keys, String> {
    let bad = || format!("<{}> whose keyTimes or keySplines do not fit its values", node.tag_name().name());
    let times = match list(node, "keyTimes") {
        Some(parts) => Some(parts.iter().map(|part| part.parse().ok()).collect::<Option<Vec<f64>>>().ok_or_else(bad)?),
        None => None,
    };
    let spline = |part: &String| -> Option<[f64; 4]> {
        let numbers: Vec<f64> = quantities(part)?.iter().map(|quantity| quantity.number).collect();
        numbers.try_into().ok()
    };
    let splines = list(node, "keySplines").unwrap_or_default();
    let splines = splines.iter().map(spline).collect::<Option<Vec<_>>>().ok_or_else(bad)?;
    Keys::new(values, mode, times, splines).ok_or_else(bad)
}

impl Smil {
    pub(super) fn read(
        node: Node,
        target: Node,
        clock: usize,
        page: &Page,
        bases: &mut Bases,
    ) -> Result<Option<Self>, String> {
        let name = node.attribute("attributeName").unwrap_or_default().trim();
        let attribute = name.rsplit_once(':').map_or(name, |(_, local)| local).to_owned();
        let tag = node.tag_name().name();
        let by_alone = ["values", "from", "to"].iter().all(|name| node.attribute(*name).is_none());
        let effect = match tag {
            "discard" => Some(Effect::Removal),
            "animateMotion" => travel(node, page)?,
            _ if attribute.is_empty() => None,
            "animateTransform" => {
                let own = page.sheet.specified(target, &attribute).and_then(|text| steps(&text)).unwrap_or_default();
                bases.matrices.insert(attribute.clone(), whole(&own, page.lengths));
                transform(node)?
            }
            _ => {
                let base = base_value(target, &attribute, page);
                if let Some(base) = &base {
                    bases.values.insert(attribute.clone(), base.clone());
                }
                values(node, &attribute, base, page.lengths)?
            }
        };
        Ok(effect.map(|effect| Self {
            clock,
            attribute,
            additive: node.attribute("additive") == Some("sum") || (by_alone && node.attribute("by").is_some()),
            accumulate: node.attribute("accumulate") == Some("sum"),
            effect,
        }))
    }
}

fn values(node: Node, attribute: &str, base: Option<Value>, lengths: Lengths) -> Result<Option<Effect>, String> {
    let read = |name| node.attribute(name).map(|text| Value::read(attribute, text));
    let mode = mode_of(node, Mode::Linear);
    if node.tag_name().name() == "set" {
        return read("to").map(|to| keys_of(node, vec![to], Mode::Discrete).map(Effect::Values)).transpose();
    }
    let given = list(node, "values").map(|parts| parts.iter().map(|part| Value::read(attribute, part)).collect());
    let mut found: Vec<Value> = match (given, read("from"), read("to"), read("by")) {
        (Some(values), ..) => values,
        (None, Some(from), Some(to), _) => vec![from, to],
        (None, Some(from), None, Some(by)) => {
            let to = from.plus(&by).unwrap_or_else(|| from.clone());
            vec![from, to]
        }
        (None, None, Some(to), _) => {
            let mut ends = vec![base.clone().unwrap_or_else(|| to.clone()), to];
            alike(attribute, &mut ends, lengths);
            let to = ends.remove(1);
            let amounts = keys_of(node, vec![Value::numbers([0.0]), Value::numbers([1.0])], mode)?;
            return Ok(Some(Effect::Toward { amounts, to, base: base.and(ends.pop()) }));
        }
        (None, None, None, Some(by)) => vec![by.times(0.0), by],
        _ => return Ok(None),
    };
    alike(attribute, &mut found, lengths);
    keys_of(node, found, mode).map(|keys| Some(Effect::Values(keys)))
}

fn transform(node: Node) -> Result<Option<Effect>, String> {
    let kind = match node.attribute("type").unwrap_or("translate") {
        "translate" => Kind::Translate,
        "scale" => Kind::Scale,
        "rotate" => Kind::Rotate,
        "skewX" => Kind::SkewX,
        "skewY" => Kind::SkewY,
        _ => return Ok(None),
    };
    let read = |text: &str| -> Result<Vec<f64>, String> {
        let numbers: Option<Vec<f64>> =
            quantities(text).map(|found| found.iter().map(|quantity| quantity.number).collect());
        kind.filled(numbers.unwrap_or_default()).ok_or_else(|| format!("<animateTransform> to {text:?}"))
    };
    let given = |name| node.attribute(name).map(read).transpose();
    let found = match (list(node, "values"), given("from")?, given("to")?, given("by")?) {
        (Some(parts), ..) => parts.iter().map(|part| read(part)).collect::<Result<Vec<_>, _>>()?,
        (None, Some(from), Some(to), _) => vec![from, to],
        (None, Some(from), None, Some(by)) => {
            let to = from.iter().zip(&by).map(|(from, by)| from + by).collect();
            vec![from, to]
        }
        (None, None, Some(end), _) | (None, None, None, Some(end)) => vec![kind.nothing(&end), end],
        _ => return Ok(None),
    };
    let found = found.into_iter().map(Value::numbers).collect();
    keys_of(node, found, mode_of(node, Mode::Linear)).map(|keys| Some(Effect::Transform { kind, keys }))
}

impl Kind {
    fn filled(self, mut numbers: Vec<f64>) -> Option<Vec<f64>> {
        match (self, numbers.len()) {
            (Self::Translate, 1) => numbers.push(0.0),
            (Self::Scale, 1) => numbers.push(numbers[0]),
            (Self::Rotate, 1) => numbers.extend([0.0, 0.0]),
            (Self::Translate | Self::Scale, 2) | (Self::Rotate, 3) | (Self::SkewX | Self::SkewY, 1) => {}
            _ => return None,
        }
        Some(numbers)
    }

    fn nothing(self, like: &[f64]) -> Vec<f64> {
        match self {
            Self::Scale => vec![1.0; like.len()],
            Self::Rotate => vec![0.0, like[1], like[2]],
            _ => vec![0.0; like.len()],
        }
    }

    fn matrix(self, value: &Value) -> Matrix {
        let Value::Numbers(numbers) = value else {
            return IDENTITY;
        };
        let at = |index: usize| numbers.get(index).map_or(0.0, |quantity| quantity.number);
        match self {
            Self::Translate => moved(at(0), at(1)),
            Self::Scale => [at(0), 0.0, 0.0, at(1), 0.0, 0.0],
            Self::Rotate => product(product(moved(at(1), at(2)), turned(at(0))), moved(-at(1), -at(2))),
            Self::SkewX => [1.0, 0.0, at(0).to_radians().tan(), 1.0, 0.0, 0.0],
            Self::SkewY => [1.0, at(0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
        }
    }
}

fn travel(node: Node, page: &Page) -> Result<Option<Effect>, String> {
    let point = |text: &str| -> Option<(f64, f64)> {
        let numbers = quantities(text)?;
        Some((numbers.first()?.number, numbers.get(1)?.number))
    };
    let linked = node.children().find(|child| child.tag_name().name() == "mpath").and_then(|link| page.linked(link));
    let drawn = linked.map(|path| path.attribute("d")).unwrap_or_else(|| node.attribute("path"));
    let (path, vertices) = match drawn {
        Some(d) => (d.to_owned(), None),
        None => {
            let given = |name| node.attribute(name).and_then(point);
            let points = match (list(node, "values"), given("from"), given("to"), given("by")) {
                (Some(parts), ..) => parts.iter().filter_map(|part| point(part)).collect(),
                (None, from, Some(to), _) => vec![from.unwrap_or_default(), to],
                (None, from, None, Some(by)) => {
                    let (x, y) = from.unwrap_or_default();
                    vec![(x, y), (x + by.0, y + by.1)]
                }
                _ => return Ok(None),
            };
            let words: Vec<String> = points.iter().map(|(x, y)| format!("{x} {y}")).collect();
            (format!("M{}", words.join("L")), Some(points))
        }
    };
    let path =
        parse_path::from_svg(&path).ok_or_else(|| "<animateMotion> along a path that cannot be read".to_owned())?;
    let stops: Vec<f64> = match (list(node, "keyPoints"), vertices) {
        (Some(parts), _) => parts.iter().filter_map(|part| part.parse().ok()).collect(),
        (None, Some(points)) => shares(&points),
        (None, None) => {
            let last = list(node, "keyTimes").map_or(2, |times| times.len()).max(2) - 1;
            (0..=last).map(|index| index as f64 / last as f64).collect()
        }
    };
    let turn = match node.attribute("rotate").map(str::trim) {
        Some("auto") => Turn::Along(0.0),
        Some("auto-reverse") => Turn::Along(180.0),
        Some(angle) => Turn::Fixed(angle.parse().unwrap_or(0.0)),
        None => Turn::Fixed(0.0),
    };
    let stops = stops.into_iter().map(|stop| Value::numbers([stop])).collect();
    let keys = keys_of(node, stops, mode_of(node, Mode::Paced))?;
    Ok(Some(Effect::Travel { path, keys, turn }))
}

fn shares(points: &[(f64, f64)]) -> Vec<f64> {
    let mut along = vec![0.0];
    for pair in points.windows(2) {
        along.push(along[along.len() - 1] + (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1));
    }
    let total = along[along.len() - 1];
    along.into_iter().map(|length| if total > 0.0 { length / total } else { 0.0 }).collect()
}

fn place(path: &Path, share: f64, turn: Turn) -> Matrix {
    let contours: Vec<_> = ContourMeasureIter::new(path, false, None).collect();
    let total: f64 = contours.iter().map(|contour| f64::from(contour.length())).sum();
    let mut left = total * share.clamp(0.0, 1.0);
    let mut found = path.points().first().map(|start| (*start, skia_safe::Point::new(1.0, 0.0)));
    for (index, contour) in contours.iter().enumerate() {
        let length = f64::from(contour.length());
        if left <= length || index + 1 == contours.len() {
            found = contour.pos_tan(left.min(length) as f32).or(found);
            break;
        }
        left -= length;
    }
    let Some((point, tangent)) = found else {
        return IDENTITY;
    };
    let angle = match turn {
        Turn::Fixed(angle) => angle,
        Turn::Along(more) => f64::from(tangent.y).atan2(f64::from(tangent.x)).to_degrees() + more,
    };
    product(moved(f64::from(point.x), f64::from(point.y)), turned(angle))
}

fn accumulated(keys: &Keys, phase: Phase, sums: bool) -> Value {
    let value = keys.at(phase.progress);
    if !sums || phase.iteration == 0.0 {
        return value;
    }
    value.plus(&keys.last().times(phase.iteration)).unwrap_or(value)
}

pub(super) fn change(
    animations: &[Smil],
    bases: &Bases,
    clocks: &[Clock],
    intervals: &[Vec<Interval>],
    time: f64,
    changes: &mut Changes,
) {
    let mut running: Vec<(&Smil, Phase)> = animations
        .iter()
        .filter_map(|smil| Some((smil, clocks[smil.clock].phase(&intervals[smil.clock], time)?)))
        .collect();
    running.sort_by(|(_, a), (_, b)| a.begin.total_cmp(&b.begin));
    let mut values: BTreeMap<&str, Value> = BTreeMap::new();
    let mut matrices: BTreeMap<&str, Matrix> = BTreeMap::new();
    let mut travelled: Option<Matrix> = None;
    for (smil, phase) in running {
        let name = smil.attribute.as_str();
        match &smil.effect {
            Effect::Removal => changes.removed = true,
            Effect::Values(keys) => {
                let value = accumulated(keys, phase, smil.accumulate);
                let under = values.get(name).or_else(|| bases.values.get(name)).filter(|_| smil.additive);
                let value = under.and_then(|under| under.plus(&value)).unwrap_or(value);
                values.insert(name, value);
            }
            Effect::Toward { amounts, to, base } => {
                let Value::Numbers(amount) = amounts.at(phase.progress) else {
                    continue;
                };
                let amount = amount[0].number;
                let under = values.get(name).or(base.as_ref());
                let value = under.and_then(|under| under.toward(to, amount));
                if let Some(value) = value.or_else(|| (amount >= 0.5).then(|| to.clone())) {
                    values.insert(name, value);
                }
            }
            Effect::Transform { kind, keys } => {
                let own = kind.matrix(&accumulated(keys, phase, smil.accumulate));
                let under = matrices.get(name).or_else(|| bases.matrices.get(name)).filter(|_| smil.additive);
                let matrix = under.map_or(own, |under| product(*under, own));
                matrices.insert(name, matrix);
            }
            Effect::Travel { path, keys, turn } => {
                let Value::Numbers(share) = accumulated(keys, phase, false) else {
                    continue;
                };
                let mut own = place(path, share[0].number, *turn);
                if smil.accumulate && phase.iteration > 0.0 {
                    let end_share = match keys.last() {
                        Value::Numbers(numbers) if !numbers.is_empty() => numbers[0].number,
                        _ => 1.0,
                    };
                    let end = place(path, end_share, Turn::Fixed(0.0));
                    own = product(moved(end[4] * phase.iteration, end[5] * phase.iteration), own);
                }
                travelled = Some(match travelled.filter(|_| smil.additive) {
                    Some(under) => product(under, own),
                    None => own,
                });
            }
        }
    }
    for (name, value) in values {
        changes.put(name, value.text());
    }
    if let Some(travelled) = travelled {
        let own = matrices.get("transform").or_else(|| bases.matrices.get("transform")).copied().unwrap_or(IDENTITY);
        matrices.insert("transform", product(travelled, own));
    }
    for (name, matrix) in matrices {
        if name == "transform" {
            changes.place(matrix);
        } else {
            changes.attributes.insert(name.to_owned(), matrix_text(matrix));
        }
    }
}

impl Bases {
    pub(super) fn keep_transform(&mut self, target: Node, page: &Page) {
        let own = page.sheet.specified(target, "transform").and_then(|text| steps(&text)).unwrap_or_default();
        self.matrices.insert("transform".to_owned(), whole(&own, page.lengths));
    }
}
