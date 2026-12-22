use skia_safe::utils::parse_path;

use super::{css::arguments_of, easing::bezier};
use crate::runtime_shader::parse_color;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Numbers(Vec<Quantity>),
    Color([f64; 4]),
    Path(Vec<Command>),
    Word(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Quantity {
    pub(super) number: f64,
    pub(super) unit: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Command {
    letter: char,
    numbers: Vec<f64>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Lengths {
    pub(super) width: f64,
    pub(super) height: f64,
}

const COLORS: [&str; 6] = ["color", "fill", "flood-color", "lighting-color", "stop-color", "stroke"];
const FRACTIONS: [&str; 7] =
    ["fill-opacity", "flood-opacity", "offset", "opacity", "stop-opacity", "stroke-opacity", "stroke-miterlimit"];
const VERTICAL: [&str; 10] = ["cy", "dy", "fy", "height", "markerHeight", "refY", "ry", "y", "y1", "y2"];

pub(super) fn round(number: f64) -> f64 {
    let rounded = (number * 1e5).round() / 1e5;
    if rounded == 0.0 { 0.0 } else { rounded }
}

pub(super) fn mix(a: f64, b: f64, amount: f64) -> f64 {
    a + (b - a) * amount
}

impl Quantity {
    pub(super) fn plain(number: f64) -> Self {
        Self { number, unit: String::new() }
    }

    fn user_units(&self, reference: f64) -> Option<f64> {
        let scale = match self.unit.as_str() {
            "" => 1.0,
            "%" => reference / 100.0,
            unit => absolute_unit(unit)?,
        };
        Some(self.number * scale)
    }
}

pub(super) fn absolute_unit(unit: &str) -> Option<f64> {
    Some(match unit {
        "px" => 1.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        "mm" => 96.0 / 25.4,
        "cm" => 96.0 / 2.54,
        "in" => 96.0,
        _ => return None,
    })
}

pub(super) fn number_end(text: &str) -> usize {
    let bytes = text.as_bytes();
    let digits = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    };
    let start = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let whole = digits(start);
    let mut end = whole;
    if bytes.get(whole) == Some(&b'.') {
        end = digits(whole + 1);
        if end == whole + 1 && whole == start {
            return 0;
        }
    } else if whole == start {
        return 0;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent > end + 1 + sign {
            return exponent;
        }
    }
    end
}

pub(super) fn quantities(text: &str) -> Option<Vec<Quantity>> {
    let separator = |c: char| c.is_ascii_whitespace() || c == ',';
    let mut rest = text.trim();
    let mut found = Vec::new();
    while !rest.is_empty() {
        let end = number_end(rest);
        let number: f64 = rest[..end].parse().ok()?;
        rest = &rest[end..];
        let end =
            if rest.starts_with('%') { 1 } else { rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len()) };
        let unit = &rest[..end];
        found.push(Quantity { number, unit: if unit == "px" { String::new() } else { unit.to_ascii_lowercase() } });
        rest = rest[end..].trim_start_matches(separator);
    }
    (!found.is_empty()).then_some(found)
}

fn argument_count(letter: char) -> Option<usize> {
    Some(match letter.to_ascii_uppercase() {
        'M' | 'L' | 'T' => 2,
        'H' | 'V' => 1,
        'C' => 6,
        'S' | 'Q' => 4,
        'A' => 7,
        'Z' => 0,
        _ => return None,
    })
}

fn commands(text: &str) -> Option<Vec<Command>> {
    let separator = |c: char| c.is_ascii_whitespace() || c == ',';
    let mut rest = text.trim_start();
    let mut found: Vec<Command> = Vec::new();
    while let Some(first) = rest.chars().next() {
        let letter = if argument_count(first).is_some() {
            rest = &rest[1..];
            first
        } else {
            match found.last()?.letter {
                'M' => 'L',
                'm' => 'l',
                'Z' | 'z' => return None,
                letter => letter,
            }
        };
        let count = argument_count(letter)?;
        let mut numbers = Vec::with_capacity(count);
        for index in 0..count {
            rest = rest.trim_start_matches(separator);
            let flag = count == 7 && (index == 3 || index == 4);
            let end = if flag { usize::from(rest.starts_with(['0', '1'])) } else { number_end(rest) };
            numbers.push(rest[..end].parse().ok()?);
            rest = &rest[end..];
        }
        found.push(Command { letter, numbers });
        rest = rest.trim_start_matches(separator);
    }
    (!found.is_empty()).then_some(found)
}

fn path_text(commands: &[Command]) -> String {
    let words = commands.iter().map(|command| {
        let numbers: Vec<String> = command.numbers.iter().map(|number| round(*number).to_string()).collect();
        format!("{}{}", command.letter, numbers.join(" "))
    });
    words.collect::<Vec<_>>().join("")
}

impl Value {
    pub(super) fn read(name: &str, text: &str) -> Self {
        let text = text.trim();
        let word = || Self::Word(text.to_owned());
        if COLORS.contains(&name) {
            return parse_color(text).map_or_else(|_| word(), |color| Self::Color(color.map(f64::from)));
        }
        if name == "d" {
            let path = match text.strip_prefix("path(") {
                Some(inside) => super::css::unquoted(arguments_of(inside).0.trim()),
                None => text,
            };
            return commands(path).map_or_else(word, Self::Path);
        }
        let Some(mut numbers) = quantities(text) else {
            return word();
        };
        if FRACTIONS.contains(&name) {
            for quantity in numbers.iter_mut().filter(|quantity| quantity.unit == "%") {
                *quantity = Quantity::plain(quantity.number / 100.0);
            }
        }
        Self::Numbers(numbers)
    }

    pub(super) fn numbers(numbers: impl IntoIterator<Item = f64>) -> Self {
        Self::Numbers(numbers.into_iter().map(Quantity::plain).collect())
    }

    pub(super) fn text(&self) -> String {
        match self {
            Self::Numbers(numbers) => {
                let words = numbers.iter().map(|quantity| format!("{}{}", round(quantity.number), quantity.unit));
                words.collect::<Vec<_>>().join(" ")
            }
            Self::Color(color) => {
                let [r, g, b] = [0, 1, 2].map(|at| (color[at].clamp(0.0, 1.0) * 255.0).round() as u8);
                let alpha = color[3].clamp(0.0, 1.0);
                if alpha >= 1.0 {
                    format!("#{r:02x}{g:02x}{b:02x}")
                } else {
                    format!("rgba({r},{g},{b},{})", round(alpha))
                }
            }
            Self::Path(commands) => path_text(commands),
            Self::Word(word) => word.clone(),
        }
    }

    pub(super) fn toward(&self, other: &Self, amount: f64) -> Option<Self> {
        match (self, other) {
            (Self::Numbers(a), Self::Numbers(b)) => {
                let step = |(a, b): (&Quantity, &Quantity)| {
                    let unit = if a.unit == b.unit || b.number == 0.0 && b.unit.is_empty() {
                        &a.unit
                    } else if a.number == 0.0 && a.unit.is_empty() {
                        &b.unit
                    } else {
                        return None;
                    };
                    Some(Quantity { number: mix(a.number, b.number, amount), unit: unit.clone() })
                };
                (a.len() == b.len()).then(|| a.iter().zip(b).map(step).collect::<Option<_>>())?.map(Self::Numbers)
            }
            (Self::Color(a), Self::Color(b)) => {
                let alpha = mix(a[3], b[3], amount);
                let channel = |at: usize| {
                    if alpha > 0.0 {
                        mix(a[at] * a[3], b[at] * b[3], amount) / alpha
                    } else {
                        mix(a[at], b[at], amount)
                    }
                };
                Some(Self::Color([channel(0), channel(1), channel(2), alpha]))
            }
            (Self::Path(a), Self::Path(b)) => {
                if a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.letter == b.letter) {
                    let step = |(a, b): (&Command, &Command)| {
                        let numbers = a.numbers.iter().zip(&b.numbers).enumerate().map(|(at, (from, to))| {
                            if a.numbers.len() == 7 && (at == 3 || at == 4) {
                                if amount < 0.5 { *from } else { *to }
                            } else {
                                mix(*from, *to, amount)
                            }
                        });
                        Command { letter: a.letter, numbers: numbers.collect() }
                    };
                    return Some(Self::Path(a.iter().zip(b).map(step).collect()));
                }
                let (from, to) = (parse_path::from_svg(path_text(a))?, parse_path::from_svg(path_text(b))?);
                let mixed = from.is_interpolatable(&to).then(|| from.interpolate(&to, 1.0 - amount as f32))??;
                commands(&parse_path::to_svg(&mixed)).map(Self::Path)
            }
            _ => None,
        }
    }

    pub(super) fn plus(&self, other: &Self) -> Option<Self> {
        match (self, other) {
            (Self::Numbers(a), Self::Numbers(b)) => {
                let sum = |(a, b): (&Quantity, &Quantity)| {
                    let same = a.unit == b.unit || b.number == 0.0;
                    same.then(|| Quantity { number: a.number + b.number, unit: a.unit.clone() })
                };
                (a.len() == b.len()).then(|| a.iter().zip(b).map(sum).collect::<Option<_>>())?.map(Self::Numbers)
            }
            (Self::Color(a), Self::Color(b)) => Some(Self::Color([a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3]])),
            _ => None,
        }
    }

    pub(super) fn times(&self, factor: f64) -> Self {
        match self {
            Self::Numbers(numbers) => Self::Numbers(
                numbers.iter().map(|q| Quantity { number: q.number * factor, unit: q.unit.clone() }).collect(),
            ),
            Self::Color([r, g, b, a]) => Self::Color([r * factor, g * factor, b * factor, *a]),
            other => other.clone(),
        }
    }

    fn distance(&self, other: &Self) -> f64 {
        let length = |squares: f64| squares.sqrt();
        match (self, other) {
            (Self::Numbers(a), Self::Numbers(b)) => {
                length(a.iter().zip(b).map(|(a, b)| (a.number - b.number).powi(2)).sum())
            }
            (Self::Color(a), Self::Color(b)) => length(a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()),
            _ => 1.0,
        }
    }
}

pub(super) fn alike(name: &str, values: &mut [Value], lengths: Lengths) {
    if name == "stroke-dasharray" {
        let counts = values.iter().map(|value| if let Value::Numbers(list) = value { list.len() } else { 1 });
        let common = counts.fold(1, least_common_multiple);
        for list in
            values.iter_mut().filter_map(|value| if let Value::Numbers(list) = value { Some(list) } else { None })
        {
            *list = list.iter().cycle().take(common).cloned().collect();
        }
    }
    if values.windows(2).all(|pair| pair[0].toward(&pair[1], 0.5).is_some()) {
        return;
    }
    let reference = if VERTICAL.contains(&name) {
        lengths.height
    } else if name.starts_with("stroke") || name == "r" {
        ((lengths.width.powi(2) + lengths.height.powi(2)) / 2.0).sqrt()
    } else {
        lengths.width
    };
    let in_user_units = |value: &Value| match value {
        Value::Numbers(list) => {
            list.iter().map(|quantity| quantity.user_units(reference)).collect::<Option<Vec<_>>>().map(Value::numbers)
        }
        _ => None,
    };
    if let Some(converted) = values.iter().map(in_user_units).collect::<Option<Vec<_>>>() {
        values.clone_from_slice(&converted);
    }
}

fn least_common_multiple(a: usize, b: usize) -> usize {
    let (mut x, mut y) = (a, b);
    while y > 0 {
        (x, y) = (y, x % y);
    }
    a / x * b
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mode {
    Discrete,
    Linear,
    Paced,
    Spline,
}

#[derive(Debug)]
pub(super) struct Keys {
    values: Vec<Value>,
    times: Vec<f64>,
    splines: Vec<[f64; 4]>,
    discrete: bool,
}

impl Keys {
    pub(super) fn new(values: Vec<Value>, mode: Mode, times: Option<Vec<f64>>, splines: Vec<[f64; 4]>) -> Option<Self> {
        let count = values.len();
        let last = count.checked_sub(1)?;
        let mixes = values.windows(2).all(|pair| pair[0].toward(&pair[1], 0.5).is_some());
        let discrete = mode == Mode::Discrete || !mixes;
        let times = match times.filter(|_| mode != Mode::Paced || !mixes) {
            Some(times) => {
                let ordered = times.len() == count && times.first() == Some(&0.0) && times.is_sorted();
                if !ordered || (!discrete && count > 1 && times[last] != 1.0) {
                    return None;
                }
                times
            }
            None if discrete => (0..count).map(|index| index as f64 / count as f64).collect(),
            None if mode == Mode::Paced => paced(&values),
            None => (0..count).map(|index| index as f64 / last.max(1) as f64).collect(),
        };
        if mode == Mode::Spline && !discrete && splines.len() != last {
            return None;
        }
        Some(Self { values, times, splines: if mode == Mode::Spline { splines } else { Vec::new() }, discrete })
    }

    pub(super) fn at(&self, progress: f64) -> Value {
        let last = self.values.len() - 1;
        let index = self.times.partition_point(|time| *time <= progress + 1e-9).clamp(1, last + 1) - 1;
        if self.discrete || index == last {
            return self.values[index].clone();
        }
        let (from, to) = (self.times[index], self.times[index + 1]);
        let part = ((progress - from) / (to - from)).clamp(0.0, 1.0);
        let part = self.splines.get(index).map_or(part, |spline| bezier(spline, part));
        self.values[index].toward(&self.values[index + 1], part).unwrap_or_else(|| self.values[index].clone())
    }

    pub(super) fn last(&self) -> &Value {
        &self.values[self.values.len() - 1]
    }
}

fn paced(values: &[Value]) -> Vec<f64> {
    let mut lengths = vec![0.0];
    let mut total = 0.0;
    for pair in values.windows(2) {
        total += pair[0].distance(&pair[1]);
        lengths.push(total);
    }
    let last = (values.len() - 1).max(1) as f64;
    let share = |(index, length): (usize, f64)| if total > 0.0 { length / total } else { index as f64 / last };
    lengths.into_iter().enumerate().map(share).collect()
}

#[cfg(test)]
mod tests {
    use super::{Keys, Lengths, Mode, Value, alike};

    fn between(name: &str, a: &str, b: &str, amount: f64) -> Option<String> {
        let mut values = [Value::read(name, a), Value::read(name, b)];
        alike(name, &mut values, Lengths { width: 200.0, height: 100.0 });
        values[0].toward(&values[1], amount).map(|value| value.text())
    }

    #[test]
    fn values_of_each_kind_mix() {
        for (name, a, b, expected) in [
            ("x", "10", "20px", "12.5"),
            ("width", "0", "100%", "25%"),
            ("width", "10%", "60", "30"),
            ("points", "0,0 10-10", "4 4,20 0", "1 1 12.5 -7.5"),
            ("fill", "red", "#00f", "#bf0040"),
            ("fill", "#f00", "transparent", "rgba(255,0,0,0.75)"),
            ("opacity", "50%", "1", "0.625"),
            ("d", "M0 0h4v.5.5", "M4,0h8v1 1", "M1 0h5v0.625v0.625"),
            ("d", "M0 0a1 1 0 01.5.5", "M0 0a3 3 0 11.5.5", "M0 0a1.5 1.5 0 0 1 0.5 0.5"),
            ("stroke-dasharray", "4", "8 0", "5 3"),
        ] {
            assert_eq!(between(name, a, b, 0.25).as_deref(), Some(expected), "{name}: {a} to {b}");
        }
        assert_eq!(between("d", "M0 0L8 0", "M0 0H16", 0.5).as_deref(), Some("M0 0L12 0"));
        assert_eq!(between("fill", "red", "url(#a)", 0.5), None);
        assert_eq!(between("d", "M0 0L8 0", "M0 0L8 0L4 4", 0.5), None);
    }

    fn keys(values: &[&str], mode: Mode, times: Option<Vec<f64>>, splines: Vec<[f64; 4]>) -> Option<Keys> {
        Keys::new(values.iter().map(|text| Value::read("x", text)).collect(), mode, times, splines)
    }

    #[test]
    fn calc_modes_place_the_values_in_time() {
        let at = |keys: Option<Keys>, progress: f64| keys.expect("keys").at(progress).text();
        let values = ["0", "10", "40"];
        assert_eq!(at(keys(&values, Mode::Linear, None, vec![]), 0.75), "25");
        assert_eq!(at(keys(&values, Mode::Paced, None, vec![]), 0.5), "20");
        assert_eq!(at(keys(&values, Mode::Discrete, None, vec![]), 0.34), "10");
        assert_eq!(at(keys(&values, Mode::Linear, Some(vec![0.0, 0.8, 1.0]), vec![]), 0.9), "25");
        let eased = vec![[0.0, 0.0, 1.0, 1.0], [0.5, 0.0, 0.5, 1.0]];
        assert_eq!(at(keys(&values, Mode::Spline, None, eased), 0.75), "25");
        assert_eq!(at(keys(&["a", "b"], Mode::Linear, None, vec![]), 0.5), "b");
        assert!(keys(&values, Mode::Linear, Some(vec![0.0, 1.0]), vec![]).is_none());
        assert!(keys(&values, Mode::Spline, None, vec![]).is_none());
    }
}
