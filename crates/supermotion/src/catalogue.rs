use serde_json::{Map, Value};

pub const FILES: &[(&str, &str)] = &[
    ("blocks-charts-geo.json", include_str!("../catalogue/blocks-charts-geo.json")),
    ("core-cli.json", include_str!("../catalogue/core-cli.json")),
    ("effects.json", include_str!("../catalogue/effects.json")),
    ("recipes.json", include_str!("../catalogue/recipes.json")),
    ("shapes.json", include_str!("../catalogue/shapes.json")),
    ("text-audio.json", include_str!("../catalogue/text-audio.json")),
    ("three.json", include_str!("../catalogue/three.json")),
];

pub const GLOSSARY: (&str, &str) = ("glossary.json", include_str!("../catalogue/glossary.json"));

pub const ABSENT: (&str, &str) = ("absent.json", include_str!("../catalogue/absent.json"));

pub const KINDS: &[&str] =
    &["component", "function", "effect", "transition", "style", "template", "cli", "setting", "recipe"];

const FIELDS: &[&str] = &["name", "kind", "one_line", "plain", "technical", "related", "example", "hidden", "why"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: String,
    pub one_line: String,
    pub plain: Vec<String>,
    pub technical: Vec<String>,
    pub related: Vec<String>,
    pub example: String,
    pub hidden: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    pub term: String,
    pub aliases: Vec<String>,
    pub line: String,
    pub points_to: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Absent {
    pub absent: String,
    pub plain: Vec<String>,
    pub technical: Vec<String>,
    pub nearest: Vec<String>,
    pub note: String,
}

pub fn absent() -> Result<Vec<Absent>, String> {
    let (file, text) = ABSENT;
    parse_absent(text).map_err(|error| format!("{file}: {error}"))
}

pub fn parse_absent(text: &str) -> Result<Vec<Absent>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let items = value.as_array().ok_or("expected a JSON array of missing features")?;
    items.iter().map(missing).collect()
}

fn missing(value: &Value) -> Result<Absent, String> {
    let object = value.as_object().ok_or("a missing feature is not an object")?;
    let absent = text(object, "absent").map_err(|error| format!("a missing feature: {error}"))?;
    let fail = |error: String| format!("{absent}: {error}");
    let fields = ["absent", "plain", "technical", "nearest", "note"];
    if let Some(key) = object.keys().find(|key| !fields.contains(&key.as_str())) {
        return Err(fail(format!("unknown field {key}")));
    }
    Ok(Absent {
        plain: list(object, "plain").map_err(fail)?,
        technical: list(object, "technical").map_err(fail)?,
        nearest: list(object, "nearest").map_err(fail)?,
        note: text(object, "note").map_err(fail)?,
        absent,
    })
}

pub fn load() -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for (file, text) in FILES {
        entries.extend(parse(text).map_err(|error| format!("{file}: {error}"))?);
    }
    Ok(entries)
}

pub fn glossary() -> Result<Vec<Term>, String> {
    let (file, text) = GLOSSARY;
    parse_glossary(text).map_err(|error| format!("{file}: {error}"))
}

fn parse_glossary(text: &str) -> Result<Vec<Term>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let items = value.as_array().ok_or("expected a JSON array of terms")?;
    items.iter().map(term).collect()
}

fn term(value: &Value) -> Result<Term, String> {
    let object = value.as_object().ok_or("a term is not an object")?;
    let term = text(object, "term").map_err(|error| format!("a term: {error}"))?;
    let fail = |error: String| format!("{term}: {error}");
    if let Some(key) = object.keys().find(|key| !["term", "aliases", "line", "points_to"].contains(&key.as_str())) {
        return Err(fail(format!("unknown field {key}")));
    }
    Ok(Term {
        aliases: list(object, "aliases").map_err(fail)?,
        line: text(object, "line").map_err(fail)?,
        points_to: list(object, "points_to").map_err(fail)?,
        term,
    })
}

pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let items = value.as_array().ok_or("expected a JSON array of entries")?;
    items.iter().map(entry).collect()
}

fn entry(value: &Value) -> Result<Entry, String> {
    let object = value.as_object().ok_or("an entry is not an object")?;
    let name = text(object, "name").map_err(|error| format!("an entry: {error}"))?;
    let fail = |error: String| format!("{name}: {error}");
    if let Some(key) = object.keys().find(|key| !FIELDS.contains(&key.as_str())) {
        return Err(fail(format!("unknown field {key}")));
    }
    let kind = text(object, "kind").map_err(fail)?;
    if !KINDS.contains(&kind.as_str()) {
        return Err(fail(format!("unknown kind {kind}")));
    }
    let hidden = match object.get("hidden") {
        None | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(text(object, "why").map_err(fail)?),
        Some(_) => return Err(fail("hidden must be true or false".into())),
    };
    Ok(Entry {
        kind,
        one_line: text(object, "one_line").map_err(fail)?,
        plain: list(object, "plain").map_err(fail)?,
        technical: list(object, "technical").map_err(fail)?,
        related: list(object, "related").map_err(fail)?,
        example: text(object, "example").map_err(fail)?,
        hidden,
        name,
    })
}

fn text(object: &Map<String, Value>, key: &str) -> Result<String, String> {
    match object.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value.to_owned()),
        _ => Err(format!("{key} must be a non-empty string")),
    }
}

fn list(object: &Map<String, Value>, key: &str) -> Result<Vec<String>, String> {
    let items = object.get(key).and_then(Value::as_array);
    items
        .and_then(|items| items.iter().map(|item| item.as_str().map(str::to_owned)).collect())
        .ok_or_else(|| format!("{key} must be a list of strings"))
}
