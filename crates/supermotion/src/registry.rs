use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Component, Path, PathBuf},
};

use imara_diff::{Algorithm, Diff, InternedInput, Interner, Token, UnifiedDiffConfig, UnifiedDiffPrinter};
use serde_json::{Map, Value, json};

use crate::{
    Error, remote, suggest,
    tsx_scan::{self, Import},
};

const LOCK: &str = "supermotion.lock.json";

const MIB: usize = 1 << 20;
const MAX_FILES: usize = 32;
const MAX_ITEMS: usize = 64;
const OFFICIAL: &str = "official";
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemFile {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug)]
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
    Error::invalid(format!("add: {}", printable(&message.to_string())))
}

fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn printable(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        if is_hidden(c) && c != '\t' {
            shown.extend(c.escape_default());
        } else {
            shown.push(c);
        }
    }
    shown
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
    !path.contains(|c: char| matches!(c, '\\' | ':') || is_hidden(c))
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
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
    if !above.is_empty() && is_path(name) {
        return Err(refusal(format!("{name:?}: an item may depend only on an official item or an address")));
    }
    if above.len() + set.len() >= MAX_ITEMS {
        return Err(refusal(format!("more than {MAX_ITEMS} items are needed")));
    }
    let item = load(name)?.ok_or_else(|| refusal(format!("no item {name:?}")))?;
    if let Some(taken) = set.iter().find(|taken| taken.name == item.name) {
        if taken.files != item.files {
            return Err(refusal(format!("two different items are named {}", item.name)));
        }
        return Ok(());
    }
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

pub(crate) fn is_path(spec: &str) -> bool {
    !remote::is_remote(spec)
        && (spec.starts_with('.') || spec.ends_with(".json") || spec.contains(std::path::is_separator))
}

fn fetch_item(url: &str, allowed_licenses: &[String]) -> Result<Item, Error> {
    let fetch = |url: &str| {
        let found = remote::fetch_fresh(url, MIB as u64)?;
        let text = String::from_utf8(found.bytes).map_err(|_| format!("{url} is not UTF-8 text"))?;
        Ok::<_, String>((found.url, text))
    };
    let (base, json) = fetch(url).map_err(refusal)?;
    let read = |file: &str| {
        let url = remote::resolve_location(&base, file).ok_or_else(|| "not an address".to_owned())?;
        Ok(fetch(&url)?.1)
    };
    parse(&json, &read, allowed_licenses)
}

fn read_item(path: &Path, allowed_licenses: &[String]) -> Result<Item, Error> {
    let manifest = if path.is_dir() { path.join("item.json") } else { path.to_path_buf() };
    let failed = |error: std::io::Error| refusal(format!("{}: {error}", manifest.display()));
    let manifest_file = manifest.canonicalize().map_err(failed)?;
    let folder = manifest_file.parent().unwrap_or(&manifest_file);
    let read = |file: &str| read_within(folder, &folder.join(file));
    let json =
        read_within(folder, &manifest_file).map_err(|error| refusal(format!("{}: {error}", manifest.display())))?;
    parse(&json, &read, allowed_licenses)
}

fn read_within(folder: &Path, file: &Path) -> Result<String, String> {
    let real = file.canonicalize().map_err(|error| error.to_string())?;
    if !real.starts_with(folder) {
        return Err("leaves the item's folder through a link".to_owned());
    }
    let mut text = String::new();
    let read = std::fs::File::open(real).and_then(|file| file.take(MIB as u64 + 1).read_to_string(&mut text));
    read.map_err(|error| error.to_string())?;
    if text.len() > MIB {
        return Err("larger than 1 MiB".to_owned());
    }
    Ok(text)
}

fn unified(path: &str, local: Option<&str>, incoming: &str) -> String {
    let input = InternedInput::new(local.unwrap_or_default(), incoming);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let printer = Lines(&input.interner);
    let hunks = diff.unified_diff(&printer, UnifiedDiffConfig::default(), &input);
    let before = if local.is_some() { path } else { "/dev/null" };
    format!("--- {before}\n+++ {path} (incoming)\n{hunks}")
}

struct Lines<'a, 'text>(&'a Interner<&'text str>);

impl Lines<'_, '_> {
    fn line(&self, mut out: impl std::fmt::Write, mark: char, token: Token) -> std::fmt::Result {
        let line = self.0[token];
        match line.strip_suffix('\n') {
            Some(line) => writeln!(out, "{mark}{}", printable(line)),
            None => writeln!(out, "{mark}{}\n\\ No newline at end of file", printable(line)),
        }
    }
}

impl UnifiedDiffPrinter for Lines<'_, '_> {
    // why: unified diff numbers an empty side by the line before it, so a new file starts at 0.
    fn display_header(
        &self,
        mut out: impl std::fmt::Write,
        start_before: u32,
        start_after: u32,
        len_before: u32,
        len_after: u32,
    ) -> std::fmt::Result {
        let from = start_before + u32::from(len_before > 0);
        let to = start_after + u32::from(len_after > 0);
        writeln!(out, "@@ -{from},{len_before} +{to},{len_after} @@")
    }

    fn display_context_token(&self, out: impl std::fmt::Write, token: Token) -> std::fmt::Result {
        self.line(out, ' ', token)
    }

    fn display_hunk(&self, mut out: impl std::fmt::Write, before: &[Token], after: &[Token]) -> std::fmt::Result {
        before.iter().try_for_each(|&token| self.line(&mut out, '-', token))?;
        after.iter().try_for_each(|&token| self.line(&mut out, '+', token))
    }
}

pub struct Request<'a> {
    pub names: &'a [String],
    pub dir: &'a str,
    pub allowed_licenses: &'a [String],
    pub force: bool,
    pub dry_run: bool,
    pub diff: bool,
}

#[derive(Debug)]
pub struct Added {
    pub items: Vec<String>,
    pub files: Vec<AddedFile>,
    pub unofficial: Vec<String>,
    pub imports: Vec<ImportLine>,
}

#[derive(Debug)]
pub struct AddedFile {
    pub path: String,
    pub changed: bool,
    pub diff: Option<String>,
}

#[derive(Debug)]
pub struct ImportLine {
    pub from: String,
    pub names: Vec<String>,
}

pub fn add(project: &Path, request: &Request) -> Result<Added, Error> {
    let &Request { names, dir, allowed_licenses, force, dry_run, diff } = request;
    let official = official()?;
    let mut wanted: Vec<&str> = Vec::new();
    for name in names {
        if !remote::is_remote(name) && !is_path(name) && !official.iter().any(|item| item.name == *name) {
            let hint = hint(name, official.iter().map(|item| item.name.as_str()));
            return Err(refusal(format!("no item {name:?}; {hint}")));
        }
        if !wanted.contains(&name.as_str()) {
            wanted.push(name);
        }
    }
    let mut named = BTreeMap::new();
    let mut sources = BTreeMap::new();
    let set = install_set(&wanted, &mut |spec| {
        let (item, source) = if remote::is_remote(spec) {
            (fetch_item(spec, allowed_licenses)?, spec)
        } else if is_path(spec) {
            (read_item(&project.join(spec), allowed_licenses)?, spec)
        } else {
            let Some(item) = official.iter().find(|item| item.name == spec) else { return Ok(None) };
            (item.clone(), OFFICIAL)
        };
        named.insert(spec.to_owned(), item.name.clone());
        sources.entry(item.name.clone()).or_insert_with(|| source.to_owned());
        Ok(Some(item))
    })?;

    let folder = folder(dir)?;
    let lock_path = inside(project, LOCK)?;
    let mut lock = read_lock(&lock_path)?;
    let mut files = Vec::new();
    let mut unofficial = Vec::new();
    let mut writes = Vec::new();
    for item in &set {
        let source = sources.get(&item.name).map_or(OFFICIAL, String::as_str);
        let previous = &lock["items"][&item.name];
        let mut hashes = (previous["source"] == source).then(|| previous["files"].as_object().cloned()).flatten();
        let hashes = hashes.get_or_insert_default();
        for file in &item.files {
            let path = format!("{folder}{}", file.path);
            if path.eq_ignore_ascii_case(LOCK) {
                return Err(refusal(format!("{} may not write {LOCK}", item.name)));
            }
            let target = inside(project, &path)?;
            let current = read_existing(&target)?;
            let changed = current.as_deref() != Some(file.content.as_bytes());
            let incoming = hash(file.content.as_bytes());
            if let Some((owner, from)) = other_owner(&lock, &path, &item.name, source, &incoming)
                && !force
                && !diff
            {
                return Err(refusal(format!(
                    "{path} was installed by {owner} from {from}; pass --force to replace it, or --diff to compare"
                )));
            }
            let edited = changed && current.as_deref().is_some_and(|current| !is_locked(&lock, &path, current));
            if edited && !force && !diff {
                return Err(refusal(format!(
                    "{path} has your changes; pass --force to replace it, or --diff to compare"
                )));
            }
            let shown = (diff && changed).then(|| {
                let local = current.as_deref().map(String::from_utf8_lossy);
                unified(&path, local.as_deref(), &file.content)
            });
            disown(&mut lock, &path, &item.name, &incoming);
            hashes.insert(path.clone(), incoming.into());
            if changed {
                writes.push((target, &file.content));
            }
            if source != OFFICIAL {
                unofficial.push(path.clone());
            }
            files.push(AddedFile { path, changed, diff: shown });
        }
        lock["items"][&item.name] = json!({
            "source": source,
            "version": item.version,
            "license": item.license,
            "maintainer": item.maintainer,
            "released": item.released,
            "files": hashes,
        });
    }
    let mut roots: Vec<&String> = Vec::new();
    for name in wanted.iter().filter_map(|spec| named.get(*spec)) {
        if !roots.contains(&name) {
            roots.push(name);
        }
    }
    let imports = roots.into_iter().filter_map(|name| import_line(&set, name, &folder)).collect();
    if !dry_run && !diff {
        for (target, content) in writes {
            write(&target, content)?;
        }
        write(&lock_path, &format!("{lock:#}\n"))?;
    }
    Ok(Added { items: set.into_iter().map(|item| item.name).collect(), files, unofficial, imports })
}

fn hint<'a>(typed: &str, known: impl Iterator<Item = &'a str> + Clone) -> String {
    if let Some(near) = suggest::nearest(typed, known.clone()) {
        return format!("did you mean {near}?");
    }
    let joined = |name: &str| name.replace('-', "").to_lowercase();
    let start = joined(typed);
    let mut family: Vec<&str> = known.filter(|name| start.len() >= 4 && joined(name).starts_with(&start)).collect();
    family.sort_unstable();
    match family.split_last() {
        None => "see `supermotion add --list`".to_owned(),
        Some((only, [])) => format!("did you mean {only}?"),
        Some((last, rest)) => format!("did you mean {} or {last}?", rest.join(", ")),
    }
}

fn import_line(set: &[Item], name: &str, folder: &str) -> Option<ImportLine> {
    let item = set.iter().find(|item| item.name == name)?;
    let file = item.files.iter().find(|file| file.path.ends_with(".tsx") || file.path.ends_with(".ts"))?;
    let mut names = tsx_scan::value_exports(&file.path, &file.content)?;
    // why: ECMAScript lets an export be named by any string, control characters included.
    names.retain(|name| !name.chars().any(is_hidden));
    if names.is_empty() {
        return None;
    }
    let (stem, _) = file.path.rsplit_once('.')?;
    Some(ImportLine { from: format!("./{folder}{stem}"), names })
}

fn folder(dir: &str) -> Result<String, Error> {
    let mut folder = String::new();
    for component in Path::new(dir).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) if part.to_str().is_some() => {
                folder.push_str(&part.to_string_lossy());
                folder.push('/');
            }
            _ => {
                return Err(refusal(format!("--dir {dir} is not inside the project; give a folder relative to it")));
            }
        }
    }
    Ok(folder)
}

fn inside(project: &Path, relative: &str) -> Result<PathBuf, Error> {
    let root = project.canonicalize().map_err(|error| Error::io(format!("reading {}", project.display()), error))?;
    let mut at = project.to_path_buf();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        at.push(part);
        let Ok(found) = at.symlink_metadata() else { continue };
        if found.is_symlink() && !at.canonicalize().is_ok_and(|real| real.starts_with(&root)) {
            return Err(refusal(format!("{relative} leaves the project through a link")));
        }
        if parts.peek().is_some() && !at.is_dir() {
            return Err(refusal(format!("{relative}: {part} is not a folder")));
        }
    }
    Ok(at)
}

fn read_existing(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::io(format!("reading {}", path.display()), error)),
    }
}

fn read_lock(path: &Path) -> Result<Value, Error> {
    let Some(bytes) = read_existing(path)? else { return Ok(json!({ "items": Map::new() })) };
    let lock: Value = serde_json::from_slice(&bytes).map_err(|error| refusal(format!("{LOCK}: {error}")))?;
    let entries = lock["items"].as_object().ok_or_else(|| refusal(format!("{LOCK} has no items")))?;
    if !entries.values().all(Value::is_object) {
        return Err(refusal(format!("{LOCK} has an item that is not an object")));
    }
    Ok(lock)
}

fn is_locked(lock: &Value, path: &str, current: &[u8]) -> bool {
    let hash = hash(current);
    lock["items"].as_object().is_some_and(|items| items.values().any(|item| item["files"][path] == hash.as_str()))
}

fn other_owner(lock: &Value, path: &str, name: &str, source: &str, incoming: &str) -> Option<(String, String)> {
    lock["items"].as_object()?.iter().find_map(|(owner, entry)| {
        let from = entry["source"].as_str().unwrap_or_default();
        let replaced = (owner != name || from != source)
            && entry["files"].as_object()?.iter().any(|(owned, at)| owned.eq_ignore_ascii_case(path) && at != incoming);
        replaced.then(|| (owner.clone(), from.to_owned()))
    })
}

fn disown(lock: &mut Value, path: &str, name: &str, incoming: &str) {
    let Some(items) = lock["items"].as_object_mut() else { return };
    items.retain(|owner, entry| {
        let Some(files) = entry["files"].as_object_mut().filter(|_| owner != name) else { return true };
        let owned = files.len();
        files.retain(|owned, at| !owned.eq_ignore_ascii_case(path) || at == incoming);
        files.len() == owned || !files.is_empty()
    });
}

fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn write(path: &Path, content: &str) -> Result<(), Error> {
    let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, content));
    written.map_err(|error| Error::io(format!("writing {}", path.display()), error))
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
