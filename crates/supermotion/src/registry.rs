use std::collections::BTreeSet;

use serde_json::Value;

use crate::{
    Error,
    tsx_scan::{self, Import},
};

const MIB: usize = 1 << 20;
const MAX_FILES: usize = 32;
const EXTENSIONS: [&str; 4] = ["tsx", "ts", "json", "svg"];
const LICENSES: [&str; 8] =
    ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "0BSD", "CC0-1.0", "Unlicense"];

// why: "nsh" also exports files, storage, clipboard, network and native modules, which an item has no need to reach.
const NSH_UI: [&str; 34] = [
    "Animated",
    "AnimatedNode",
    "AnimatedValue",
    "Canvas",
    "CanvasGradient",
    "CanvasRenderingContext2D",
    "Easing",
    "ErrorBoundary",
    "Image",
    "LayoutAnimation",
    "List",
    "Loading",
    "OffscreenCanvas",
    "Overlay",
    "Path2D",
    "ScreenEffect",
    "ScreenTransition",
    "Scroll",
    "Shader",
    "ShaderEffect",
    "ShaderTransition",
    "Text",
    "View",
    "batch",
    "cleanup",
    "computed",
    "context",
    "createAnimatedValue",
    "effect",
    "linkedSignal",
    "signal",
    "split",
    "untracked",
    "createMotion",
];

include!(concat!(env!("OUT_DIR"), "/registry_files.rs"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemType {
    Component,
    Block,
    Hook,
    Theme,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ItemFile {
    pub path: String,
    pub content: String,
}

#[derive(Debug)]
pub struct Item {
    pub name: String,
    pub kind: ItemType,
    pub title: Option<String>,
    pub description: String,
    pub files: Vec<ItemFile>,
    pub registry_dependencies: Vec<String>,
    pub version: String,
    pub license: String,
    pub maintainer: String,
    pub released: String,
    pub engine: String,
    pub plain: Vec<String>,
    pub technical: Vec<String>,
    pub example: Option<String>,
}

pub fn parse(
    json: &str,
    read: &dyn Fn(&str) -> Result<String, String>,
    allowed_licenses: &[String],
) -> Result<Item, Error> {
    if json.len() > MIB {
        return Err(refusal("item.json is larger than 1 MiB"));
    }
    let manifest: Value = serde_json::from_str(json).map_err(|error| refusal(format!("item.json: {error}")))?;
    let name = manifest["name"].as_str().ok_or_else(|| refusal("item.json has no name"))?.to_owned();
    if !name
        .split('-')
        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
    {
        return Err(refusal(format!("{name:?} is not an item name: use lower-case words joined by hyphens")));
    }
    let fields = Fields { item: &name, manifest: &manifest };
    let license = fields.text("meta.license")?;
    if !LICENSES.contains(&license.as_str()) && !allowed_licenses.contains(&license) {
        return Err(refusal(format!("{name} is licensed {license}; pass --allow-license {license} to accept it")));
    }
    let engine = fields.text("meta.engine")?;
    let needed = release(&engine).ok_or_else(|| refusal(format!("{name}: meta.engine is not x.y.z: {engine}")))?;
    let current = env!("CARGO_PKG_VERSION");
    if release(current).is_some_and(|current| needed > current) {
        return Err(refusal(format!("{name} needs engine >= {engine}, this is {current}")));
    }
    let released = fields.text("meta.released")?;
    if !is_date(&released) {
        return Err(refusal(format!("{name}: meta.released is not YYYY-MM-DD: {released}")));
    }
    for key in ["dependencies", "devDependencies"] {
        if manifest[key].as_array().is_some_and(|list| !list.is_empty()) {
            return Err(refusal(format!("{name} has {key}; npm packages cannot be installed")));
        }
    }
    let kind = item_type(&name, &fields.text("type")?)?;
    let listed = manifest["files"].as_array().filter(|list| !list.is_empty());
    let listed = listed.ok_or_else(|| refusal(format!("{name} has no files")))?;
    if listed.len() > MAX_FILES {
        return Err(refusal(format!("{name} has more than {MAX_FILES} files")));
    }
    let mut files: Vec<ItemFile> = Vec::with_capacity(listed.len());
    for entry in listed {
        let path = entry["path"].as_str().ok_or_else(|| refusal(format!("{name} has a file with no path")))?;
        if !is_inside(path) {
            return Err(refusal(format!("{name}: unsafe file path {path:?}")));
        }
        if !path.rsplit_once('.').is_some_and(|(_, extension)| EXTENSIONS.contains(&extension)) {
            return Err(refusal(format!("{name}: {path} is not a .tsx, .ts, .json or .svg file")));
        }
        if files.iter().any(|file| file.path == path) {
            return Err(refusal(format!("{name} lists {path} twice")));
        }
        item_type(&name, entry["type"].as_str().unwrap_or_default())?;
        let content = match entry["content"].as_str() {
            Some(content) => content.to_owned(),
            None => read(path).map_err(|error| refusal(format!("{name}: {path}: {error}")))?,
        };
        if content.len() > MIB {
            return Err(refusal(format!("{name}: {path} is larger than 1 MiB")));
        }
        files.push(ItemFile { path: path.to_owned(), content });
    }
    let registry_dependencies = match &manifest["registryDependencies"] {
        Value::Null => Vec::new(),
        value => {
            strings(value).ok_or_else(|| refusal(format!("{name}: registryDependencies is not a list of names")))?
        }
    };
    Ok(Item {
        kind,
        title: manifest["title"].as_str().map(str::to_owned),
        description: fields.text("description")?,
        files,
        registry_dependencies,
        version: fields.text("meta.version")?,
        license,
        maintainer: fields.text("meta.maintainer")?,
        released,
        engine,
        plain: fields.words("meta.plain")?,
        technical: fields.words("meta.technical")?,
        example: manifest["meta"]["example"].as_str().map(str::to_owned),
        name,
    })
}

struct Fields<'a> {
    item: &'a str,
    manifest: &'a Value,
}

impl Fields<'_> {
    fn value(&self, field: &str) -> &Value {
        field.split('.').fold(self.manifest, |value, key| &value[key])
    }

    fn missing(&self, field: &str) -> Error {
        refusal(format!("{} has no {field}", self.item))
    }

    fn text(&self, field: &str) -> Result<String, Error> {
        let text = self.value(field).as_str().filter(|text| !text.is_empty());
        text.map(str::to_owned).ok_or_else(|| self.missing(field))
    }

    fn words(&self, field: &str) -> Result<Vec<String>, Error> {
        strings(self.value(field)).filter(|list| !list.is_empty()).ok_or_else(|| self.missing(field))
    }
}

fn strings(value: &Value) -> Option<Vec<String>> {
    value.as_array()?.iter().map(|entry| entry.as_str().filter(|text| !text.is_empty()).map(str::to_owned)).collect()
}

fn refusal(message: impl std::fmt::Display) -> Error {
    Error::invalid(format!("add: {message}"))
}

fn item_type(item: &str, text: &str) -> Result<ItemType, Error> {
    match text {
        "registry:component" => Ok(ItemType::Component),
        "registry:block" => Ok(ItemType::Block),
        "registry:hook" => Ok(ItemType::Hook),
        "registry:theme" => Ok(ItemType::Theme),
        other => Err(refusal(format!(
            "{item}: type {other:?} is not registry:component, registry:block, registry:hook or registry:theme"
        ))),
    }
}

fn release(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|part| part.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn is_date(text: &str) -> bool {
    let shaped = text.len() == 10
        && text.bytes().enumerate().all(|(at, b)| if at == 4 || at == 7 { b == b'-' } else { b.is_ascii_digit() });
    shaped && ("01"..="12").contains(&&text[5..7]) && ("01"..="31").contains(&&text[8..])
}

// why: Windows reads a backslash as a separator and a colon as a drive or stream, so both can leave the folder.
fn is_inside(path: &str) -> bool {
    !path.contains(['\\', ':']) && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

pub fn official() -> Result<Vec<Item>, Error> {
    FILES
        .iter()
        .filter_map(|(path, json)| Some((path.strip_suffix("/item.json")?, json)))
        .map(|(folder, json)| {
            let read = |file: &str| {
                let wanted = format!("{folder}/{file}");
                let found = FILES.iter().find(|(path, _)| *path == wanted);
                found.map(|(_, content)| (*content).to_owned()).ok_or_else(|| "no such file".to_owned())
            };
            let item = parse(json, &read, &[])?;
            if item.name != folder {
                return Err(refusal(format!("registry/{folder} is named {}", item.name)));
            }
            Ok(item)
        })
        .collect()
}

pub fn install_set(
    names: &[&str],
    load: &mut dyn FnMut(&str) -> Result<Option<Item>, Error>,
) -> Result<Vec<Item>, Error> {
    let mut set = Vec::new();
    for name in names {
        gather(name, load, &mut Vec::new(), &mut set)?;
    }
    check_sources(&set)?;
    Ok(set)
}

fn gather(
    name: &str,
    load: &mut dyn FnMut(&str) -> Result<Option<Item>, Error>,
    above: &mut Vec<String>,
    set: &mut Vec<Item>,
) -> Result<(), Error> {
    if let Some(start) = above.iter().position(|parent| parent == name) {
        return Err(refusal(format!("dependency cycle: {} -> {name}", above[start..].join(" -> "))));
    }
    if set.iter().any(|item| item.name == name) {
        return Ok(());
    }
    let item = load(name)?.ok_or_else(|| refusal(format!("no item {name:?}")))?;
    above.push(name.to_owned());
    for dependency in &item.registry_dependencies {
        gather(dependency, load, above, set)?;
    }
    above.pop();
    set.push(item);
    Ok(())
}

fn check_sources(set: &[Item]) -> Result<(), Error> {
    let mut paths = BTreeSet::new();
    for file in set.iter().flat_map(|item| &item.files) {
        if !paths.insert(file.path.as_str()) {
            return Err(refusal(format!("two items write {}", file.path)));
        }
    }
    for file in set.iter().flat_map(|item| &item.files) {
        if !(file.path.ends_with(".ts") || file.path.ends_with(".tsx")) {
            continue;
        }
        let path = &file.path;
        let imports =
            tsx_scan::imports(path, &file.content).ok_or_else(|| refusal(format!("{path} does not parse")))?;
        for import in imports {
            if let Some(refused) = refused_import(path, &import, &paths) {
                return Err(refusal(format!(
                    "{path} imports {refused}; items may import only \"supermotion\", \"nsh\" and their own files"
                )));
            }
        }
    }
    Ok(())
}

fn refused_import(from: &str, import: &Import, own: &BTreeSet<&str>) -> Option<String> {
    let Some(specifier) = import.specifier.as_deref() else {
        return Some("a module chosen at run time".to_owned());
    };
    match specifier {
        "supermotion" => None,
        "nsh" => match &import.names {
            None => Some("all of \"nsh\"".to_owned()),
            Some(names) => {
                names.iter().find(|name| !NSH_UI.contains(&name.as_str())).map(|name| format!("{name} from \"nsh\""))
            }
        },
        _ => (!is_own_file(from, specifier, own)).then(|| format!("{specifier:?}")),
    }
}

fn is_own_file(from: &str, specifier: &str, own: &BTreeSet<&str>) -> bool {
    if !(specifier.starts_with("./") || specifier.starts_with("../")) {
        return false;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in specifier.split('/') {
        match part {
            "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return false;
                }
            }
            part => parts.push(part),
        }
    }
    let target = parts.join("/");
    ["", ".tsx", ".ts", "/index.tsx", "/index.ts"]
        .iter()
        .any(|suffix| own.contains(format!("{target}{suffix}").as_str()))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn manifest() -> Value {
        json!({
            "name": "card",
            "type": "registry:component",
            "description": "A card.",
            "files": [{"path": "card.tsx", "type": "registry:component"}],
            "meta": {
                "version": "1.0.0", "license": "MIT", "maintainer": "someone", "released": "2026-12-24",
                "engine": "0.1.0", "plain": ["a box"], "technical": ["card"]
            }
        })
    }

    const CARD: &str = "import { View } from \"nsh\";\nexport const Card = () => <View />;\n";

    fn parsed(manifest: &Value, source: &str) -> Result<Item, String> {
        parse(&manifest.to_string(), &|_| Ok(source.to_owned()), &[]).map_err(|error| error.to_string())
    }

    fn refused(manifest: &Value, source: &str) -> String {
        parsed(manifest, source).expect_err("the item is refused")
    }

    fn changed(pointer: &str, value: Value) -> Value {
        let mut manifest = manifest();
        *manifest.pointer_mut(pointer).expect("a field of the manifest") = value;
        manifest
    }

    #[test]
    fn a_complete_item_is_read() {
        let item = parsed(&manifest(), CARD).unwrap();
        assert_eq!((item.name.as_str(), item.kind, item.license.as_str()), ("card", ItemType::Component, "MIT"));
        assert_eq!(item.files, [ItemFile { path: "card.tsx".to_owned(), content: CARD.to_owned() }]);
    }

    #[test]
    fn inline_content_wins_over_reading_the_path() {
        let mut manifest = manifest();
        manifest["files"][0]["content"] = json!(CARD);
        let item = parse(&manifest.to_string(), &|_| Err("not read".to_owned()), &[]).unwrap();
        assert_eq!(item.files[0].content, CARD);
    }

    #[test]
    fn a_missing_licence_is_refused_even_when_licences_are_allowed() {
        let mut manifest = manifest();
        manifest["meta"].as_object_mut().unwrap().remove("license");
        let error = parse(&manifest.to_string(), &|_| Ok(CARD.to_owned()), &["GPL-3.0-only".to_owned()])
            .unwrap_err()
            .to_string();
        assert!(error.contains("add: card has no meta.license"), "{error}");
    }

    #[test]
    fn every_required_field_is_asked_for() {
        for field in ["name", "type", "description", "files"] {
            let mut manifest = manifest();
            manifest.as_object_mut().unwrap().remove(field);
            let error = refused(&manifest, CARD);
            assert!(error.contains(&format!("has no {field}")), "{field}: {error}");
        }
        for field in ["version", "maintainer", "released", "engine", "plain", "technical"] {
            let mut manifest = manifest();
            manifest["meta"].as_object_mut().unwrap().remove(field);
            let error = refused(&manifest, CARD);
            assert!(error.contains(&format!("has no meta.{field}")), "{field}: {error}");
        }
    }

    #[test]
    fn a_licence_outside_the_list_needs_to_be_allowed() {
        let manifest = changed("/meta/license", json!("GPL-3.0-only"));
        let error = refused(&manifest, CARD);
        assert!(error.contains("GPL-3.0-only") && error.contains("--allow-license"), "{error}");
        parse(&manifest.to_string(), &|_| Ok(CARD.to_owned()), &["GPL-3.0-only".to_owned()]).unwrap();
    }

    #[test]
    fn a_path_that_leaves_the_folder_is_refused() {
        for path in ["../x.tsx", "a/../../x.tsx", "/etc/x.tsx", "C:/x.tsx", "a\\x.tsx", "./x.tsx", ""] {
            let error = refused(&changed("/files/0/path", json!(path)), CARD);
            assert!(error.contains("unsafe file path"), "{path:?}: {error}");
        }
    }

    #[test]
    fn files_are_limited_in_kind_size_and_number() {
        let error = refused(&changed("/files/0/path", json!("run.sh")), CARD);
        assert!(error.contains("run.sh"), "{error}");
        let error = refused(&manifest(), &" ".repeat(MIB + 1));
        assert!(error.contains("1 MiB"), "{error}");
        let files: Vec<Value> =
            (0..33).map(|i| json!({"path": format!("f{i}.tsx"), "type": "registry:component"})).collect();
        let error = refused(&changed("/files", json!(files)), CARD);
        assert!(error.contains("32 files"), "{error}");
        let twice = json!({"path": "card.tsx", "type": "registry:component"});
        let error = refused(&changed("/files", json!([twice, twice])), CARD);
        assert!(error.contains("twice"), "{error}");
    }

    #[test]
    fn bad_names_types_dates_and_npm_dependencies_are_refused() {
        for (pointer, value) in [
            ("/name", json!("../card")),
            ("/type", json!("registry:page")),
            ("/files/0/type", json!("registry:file")),
            ("/meta/released", json!("24 December")),
            ("/meta/engine", json!("new")),
        ] {
            refused(&changed(pointer, value), CARD);
        }
        let mut manifest = manifest();
        manifest["dependencies"] = json!(["left-pad"]);
        let error = refused(&manifest, CARD);
        assert!(error.contains("npm"), "{error}");
    }

    #[test]
    fn an_item_for_a_newer_engine_is_refused() {
        let error = refused(&changed("/meta/engine", json!("99.0.0")), CARD);
        assert!(error.contains("add: card needs engine >= 99.0.0, this is "), "{error}");
    }

    fn item(name: &str, dependencies: &[&str], source: &str) -> Item {
        let mut manifest = manifest();
        manifest["name"] = json!(name);
        manifest["files"][0]["path"] = json!(format!("{name}.tsx"));
        manifest["registryDependencies"] = json!(dependencies);
        parsed(&manifest, source).unwrap()
    }

    fn installed(items: &[(&str, &[&str], &str)]) -> Result<Vec<String>, String> {
        let mut load = |wanted: &str| {
            Ok(items.iter().find(|(name, ..)| *name == wanted).map(|(name, needs, source)| item(name, needs, source)))
        };
        let set = install_set(&[items[0].0], &mut load).map_err(|error| error.to_string())?;
        Ok(set.into_iter().map(|item| item.name).collect())
    }

    #[test]
    fn dependencies_come_first_and_once() {
        let set = installed(&[("a", &["b", "c"], CARD), ("b", &["c"], CARD), ("c", &[], CARD)]).unwrap();
        assert_eq!(set, ["c", "b", "a"]);
    }

    #[test]
    fn a_dependency_cycle_is_an_error() {
        let error = installed(&[("a", &["b"], CARD), ("b", &["a"], CARD)]).unwrap_err();
        assert!(error.contains("add: dependency cycle: a -> b -> a"), "{error}");
        let error = installed(&[("a", &["gone"], CARD)]).unwrap_err();
        assert!(error.contains("add: no item \"gone\""), "{error}");
    }

    #[test]
    fn an_item_imports_only_the_libraries_and_its_own_files() {
        for source in [
            "import { readFile } from \"nsh:fs\";",
            "export * from \"nsh:fs\";",
            "export { readFile } from \"nsh:fs\";",
            "const fs = () => import(\"nsh:fs\");",
            "const fs = require(\"nsh:fs\");",
            "import fs = require(\"nsh:fs\");",
            "import x from \"left-pad\";",
            "import { x } from \"./missing\";",
            "import { x } from \"../card\";",
        ] {
            let error = installed(&[("card", &[], source)]).unwrap_err();
            assert!(error.contains("add: card.tsx "), "{source}: {error}");
            assert!(error.contains("only \"supermotion\", \"nsh\" and their own files"), "{source}: {error}");
        }
        let own =
            "import { View } from \"nsh\";\nimport { spring } from \"supermotion\";\nimport { b } from \"./b\";\n";
        installed(&[("a", &["b"], own), ("b", &[], CARD)]).unwrap();
    }

    #[test]
    fn host_access_from_nsh_is_refused_but_its_types_are_not() {
        for source in [
            "import { Storage } from \"nsh\";",
            "import { host as h } from \"nsh\";",
            "import * as all from \"nsh\";",
            "export * from \"nsh\";",
            "export { openUrl } from \"nsh\";",
        ] {
            let error = installed(&[("card", &[], source)]).unwrap_err();
            assert!(error.contains("add: card.tsx "), "{source}: {error}");
        }
        let types = "import type { Storage } from \"nsh\";\nimport { type ViewStyle, View, signal } from \"nsh\";\n";
        installed(&[("card", &[], types)]).unwrap();
    }

    #[test]
    fn two_items_cannot_write_the_same_file() {
        let mut load = |wanted: &str| {
            let mut found = item("a", if wanted == "a" { &["b"] } else { &[] }, CARD);
            found.name = wanted.to_owned();
            Ok(Some(found))
        };
        let error = install_set(&["a"], &mut load).unwrap_err().to_string();
        assert!(error.contains("add: two items write a.tsx"), "{error}");
    }

    #[test]
    fn a_source_that_does_not_parse_is_refused() {
        let error = installed(&[("card", &[], "import {")]).unwrap_err();
        assert!(error.contains("card.tsx does not parse"), "{error}");
    }

    #[test]
    fn every_embedded_item_passes() {
        let items = official().unwrap();
        assert!(items.iter().any(|item| item.name == "divider"), "the seed item is embedded");
        let folders: BTreeSet<&str> = FILES.iter().filter_map(|(path, _)| Some(path.split_once('/')?.0)).collect();
        assert_eq!(folders, items.iter().map(|item| item.name.as_str()).collect::<BTreeSet<_>>());
        for item in &items {
            let mut load = |wanted: &str| Ok(official()?.into_iter().find(|item| item.name == wanted));
            install_set(&[&item.name], &mut load).unwrap();
            for (path, _) in
                FILES.iter().filter(|(path, _)| path.split_once('/').is_some_and(|(at, _)| at == item.name))
            {
                let file = path.split_once('/').unwrap().1;
                assert!(
                    file == "item.json" || item.files.iter().any(|listed| listed.path == file),
                    "registry/{path} is not listed in its item.json"
                );
            }
        }
    }
}
