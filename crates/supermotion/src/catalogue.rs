use serde_json::{Map, Value};

pub const FILES: &[(&str, &str)] = &[
    ("blocks-charts-geo.json", include_str!("../catalogue/blocks-charts-geo.json")),
    ("core-cli.json", include_str!("../catalogue/core-cli.json")),
    ("effects.json", include_str!("../catalogue/effects.json")),
    ("shapes.json", include_str!("../catalogue/shapes.json")),
    ("text-audio.json", include_str!("../catalogue/text-audio.json")),
    ("three.json", include_str!("../catalogue/three.json")),
];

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

pub fn load() -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for (file, text) in FILES {
        entries.extend(parse(text).map_err(|error| format!("{file}: {error}"))?);
    }
    Ok(entries)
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
