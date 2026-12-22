#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Fixed(f32),
    Code(String),
}

pub(super) fn num(value: f32) -> String {
    if value == 0.0 { "0".to_owned() } else { format!("{value}") }
}

pub(super) fn as_written(value: f32) -> f64 {
    num(value).parse().expect("a printed number")
}

pub(super) fn literal(expression: &str) -> String {
    if expression.parse::<f32>().is_ok() { expression.to_owned() } else { format!("${{{expression}}}") }
}

pub(super) fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("text")
}

impl Value {
    pub(super) fn code(&self) -> String {
        match self {
            Self::Fixed(value) => num(*value),
            Self::Code(code) => code.clone(),
        }
    }

    pub(super) fn is(&self, value: f32) -> bool {
        *self == Self::Fixed(value)
    }

    pub(super) fn half(&self) -> Self {
        match self {
            Self::Fixed(value) => Self::Fixed(value / 2.0),
            Self::Code(code) => Self::Code(format!("{code} / 2")),
        }
    }

    pub(super) fn offset(&self) -> Offset {
        match self {
            Self::Fixed(value) => Offset::at(as_written(*value)),
            Self::Code(code) => Offset::term(true, code.clone()),
        }
    }
}

pub(super) fn smaller(values: &[Value]) -> Value {
    let fixed: Vec<f32> =
        values.iter().filter_map(|value| if let Value::Fixed(value) = value { Some(*value) } else { None }).collect();
    if fixed.len() == values.len() {
        return Value::Fixed(fixed.into_iter().fold(f32::INFINITY, f32::min));
    }
    let mut codes: Vec<String> = Vec::with_capacity(values.len());
    for code in values.iter().map(Value::code) {
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    Value::Code(format!("Math.min({})", codes.join(", ")))
}

#[derive(Clone)]
pub(super) struct Offset {
    constant: f64,
    terms: Vec<(bool, String)>,
}

impl Offset {
    pub(super) fn at(constant: f64) -> Self {
        Self { constant, terms: Vec::new() }
    }

    pub(super) fn term(plus: bool, term: String) -> Self {
        Self { constant: 0.0, terms: vec![(plus, term)] }
    }

    pub(super) fn add(mut self, other: Self) -> Self {
        self.constant += other.constant;
        self.terms.extend(other.terms);
        self
    }

    pub(super) fn negated(self) -> Self {
        Self { constant: -self.constant, terms: self.terms.into_iter().map(|(plus, term)| (!plus, term)).collect() }
    }

    pub(super) fn code(&self) -> String {
        let mut out =
            if self.constant == 0.0 && !self.terms.is_empty() { String::new() } else { num(self.constant as f32) };
        for (index, (plus, term)) in self.terms.iter().enumerate() {
            if index > 0 || self.constant != 0.0 {
                out.push_str(if *plus { " + " } else { " - " });
            } else if !plus {
                out.push('-');
            }
            out.push_str(term);
        }
        out
    }
}
