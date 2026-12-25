use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::{
    bundle,
    catalogue::Entry,
    find::Finder,
    props::{self, Prop, Shape},
    registry, skill, suggest,
};

pub(crate) struct Shown<'a> {
    entry: &'a Entry,
    import: Option<String>,
    add: Option<String>,
    type_text: Option<&'static str>,
    props: Vec<(&'static str, &'static str)>,
    template_props: Option<String>,
    guide: Option<&'static str>,
    signatures: &'static [String],
    credit: Option<Credit>,
}

struct Credit {
    author: &'static str,
    licence: &'static str,
}

fn shader(name: &str) -> Option<(Credit, Vec<(&'static str, &'static str)>)> {
    let table = bundle::TSX_FILES.iter().find(|(file, _)| *file == "gl-transitions.ts")?.1;
    let head = table.split_once(&format!("\n  {name}: {{\n"))?.1.split_once("\n    source: ")?.0;
    let field = |key: &str| head.lines().find_map(|line| line.trim_start().strip_prefix(key)?.strip_suffix("\","));
    let param = |line: &'static str| {
        let (key, value) = line.strip_prefix("      ")?.split_once(": { ")?;
        Some((key, value.strip_suffix(" },")?))
    };
    let credit = Credit { author: field("author: \"")?, licence: field("licence: \"")? };
    Some((credit, head.lines().filter_map(param).collect()))
}

fn shown<'a>(entry: &'a Entry, items: &BTreeSet<String>) -> Shown<'a> {
    let name = entry.name.as_str();
    let (head, keys) = name.split_once('.').map_or((name, None), |(head, keys)| (head, Some(keys)));
    let (carrier, keys) = match (head, keys) {
        ("material", Some(key)) => ("Mesh", vec!["material", key]),
        ("fog" | "bloom" | "ssao" | "dof" | "post" | "motionBlur", Some(key)) => ("Scene3D", vec![head, key]),
        ("Camera3D", Some(key)) => ("Scene3D", vec!["camera", key]),
        (_, keys) => (head, keys.into_iter().collect()),
    };
    let added = items.contains(name);
    let template_props = name.strip_prefix("template:").and_then(template_props);
    let guide = match name.split_once(':') {
        Some(("cli", command)) => skill::naming(&format!("supermotion {command}")),
        Some(("template", _)) => Some("review"),
        Some(("gl", _)) => skill::naming("glTransition"),
        Some(_) => None,
        None => skill::naming(name).or_else(|| skill::naming(carrier)),
    };
    let (type_text, props) = match prop(carrier, &keys) {
        Some(found) => (Some(found.type_text.as_str()), listed(&found.shape)),
        None if keys.is_empty() => (None, props::components().get(name).map(listed).unwrap_or_default()),
        None => (None, Vec::new()),
    };
    let (credit, props) = match name.strip_prefix("gl:").and_then(shader) {
        Some((credit, params)) => (Some(credit), params),
        None => (None, props),
    };
    Shown {
        entry,
        import: import(entry, carrier),
        add: added.then(|| format!("supermotion add {name}")),
        type_text: type_text.filter(|text| !text.is_empty()),
        props,
        template_props,
        guide,
        signatures: match props::components().contains_key(name) {
            true => &[],
            false => props::signatures().get(name).map_or(&[], Vec::as_slice),
        },
        credit,
    }
}

pub(crate) fn look_up<'a>(finder: &'a Finder, items: &BTreeSet<String>, asked: &str) -> Result<Shown<'a>, String> {
    finder
        .entries()
        .find(|entry| entry.name == asked)
        .or_else(|| finder.entries().find(|entry| entry.name.eq_ignore_ascii_case(asked)))
        .map(|entry| shown(entry, items))
        .ok_or_else(|| suggest::search_hint(asked, finder.entries().map(|entry| entry.name.as_str())))
}

pub(crate) fn result(asked: &str, answer: &Result<Shown<'_>, String>) -> Value {
    match answer {
        Ok(shown) => shown.json(),
        Err(hint) => json!({ "name": asked, "found": false, "hint": hint }),
    }
}

pub(crate) fn report(results: Vec<Value>) -> Value {
    json!({ "type": "show", "results": results })
}

pub(crate) fn items() -> Result<BTreeSet<String>, crate::Error> {
    Ok(registry::official()?.into_iter().map(|item| item.name).collect())
}

fn prop(carrier: &str, keys: &[&str]) -> Option<&'static Prop> {
    let mut shape = props::components().get(carrier)?;
    let mut found = None;
    for key in keys {
        let Shape::Object(all) = shape else { return None };
        let prop = all.get(*key)?;
        shape = &prop.shape;
        found = Some(prop);
    }
    found
}

fn listed(shape: &'static Shape) -> Vec<(&'static str, &'static str)> {
    match shape {
        Shape::Object(keys) => keys.iter().map(|(key, prop)| (key.as_str(), prop.type_text.as_str())).collect(),
        Shape::Scalar | Shape::Open => Vec::new(),
    }
}

fn import(entry: &Entry, carrier: &str) -> Option<String> {
    let values = props::values();
    let names: BTreeSet<&str> = match entry.name.split_once(':') {
        Some(("recipe" | "style" | "transition" | "gl", _)) => {
            entry.example.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| values.contains(*word)).collect()
        }
        Some(_) => BTreeSet::new(),
        None => values.contains(carrier).then_some(carrier).into_iter().collect(),
    };
    let names: Vec<&str> = names.into_iter().collect();
    (!names.is_empty()).then(|| format!("import {{ {} }} from \"supermotion\";", names.join(", ")))
}

fn template_props(template: &str) -> Option<String> {
    let page = skill::reference("review").ok()?;
    let start = format!("| `{template}` |");
    let row = page.lines().find_map(|line| line.strip_prefix(&start))?;
    let props = row.trim_end_matches('|').split_once('|')?.1.trim();
    props.starts_with('`').then(|| props.replace("&lt;=", "<="))
}

impl Shown<'_> {
    pub(crate) fn text(&self) -> String {
        let entry = self.entry;
        let mut lines = vec![format!("{} ({}): {}", entry.name, entry.kind, entry.one_line)];
        lines.extend(self.credit.as_ref().map(|by| format!("author: {}, licence: {}", by.author, by.licence)));
        lines.extend(self.import.clone());
        lines.extend(self.add.as_ref().map(|add| format!("add: {add}")));
        lines.extend(self.signatures.iter().map(|signature| format!("signature: {signature}")));
        lines.extend(self.type_text.map(|text| format!("type: {text}")));
        if !self.props.is_empty() {
            let label = match (self.type_text, &self.credit) {
                (Some(_), _) => "keys:",
                (None, Some(_)) => "params:",
                (None, None) => "props:",
            };
            lines.push(label.to_owned());
            lines.extend(self.props.iter().map(|(name, text)| match *text {
                "" => format!("  {name}"),
                text => format!("  {name}: {text}"),
            }));
        }
        lines.extend(self.template_props.as_ref().map(|props| format!("template props: {props}")));
        lines.push("example:".to_owned());
        lines.extend(entry.example.lines().map(|line| format!("  {line}")));
        if !entry.related.is_empty() {
            lines.push(format!("see also: {}", entry.related.join(", ")));
        }
        lines.extend(self.guide.map(|area| format!("guide: supermotion skill {area}")));
        lines.join("\n")
    }

    pub(crate) fn json(&self) -> Value {
        let entry = self.entry;
        let mut fields = Map::new();
        fields.insert("name".into(), json!(entry.name));
        fields.insert("found".into(), json!(true));
        fields.insert("kind".into(), json!(entry.kind));
        fields.insert("one_line".into(), json!(entry.one_line));
        fields.insert("example".into(), json!(entry.example));
        fields.insert("related".into(), json!(entry.related));
        let optional = [
            ("author", self.credit.as_ref().map(|credit| credit.author)),
            ("licence", self.credit.as_ref().map(|credit| credit.licence)),
            ("import", self.import.as_deref()),
            ("add", self.add.as_deref()),
            ("type", self.type_text),
            ("template_props", self.template_props.as_deref()),
            ("skill", self.guide),
        ];
        for (key, value) in optional {
            if let Some(value) = value {
                fields.insert(key.into(), json!(value));
            }
        }
        if !self.signatures.is_empty() {
            fields.insert("signatures".into(), json!(self.signatures));
        }
        if !self.props.is_empty() {
            let props: Vec<_> = self.props.iter().map(|(name, text)| json!({ "name": name, "type": text })).collect();
            fields.insert("props".into(), Value::Array(props));
        }
        Value::Object(fields)
    }
}
