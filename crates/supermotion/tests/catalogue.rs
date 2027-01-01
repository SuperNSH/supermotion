use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use oxc::allocator::Allocator;
use oxc::ast::ast::{
    BindingPattern, Declaration, Expression, ImportOrExportKind, ModuleExportName, ObjectPropertyKind, Program,
    Statement, TSLiteral, TSSignature, TSType, TSTypeName,
};
use oxc::parser::Parser;
use oxc::span::SourceType;
use supermotion::catalogue::{self, Absent, Entry, Term};
use supermotion::find::stems;
use supermotion::init::Template;

const MEMBER_OBJECTS: &[(&str, &str)] = &[
    ("effects.tsx", "Fx"),
    ("timeline.ts", "Tl"),
    ("schema.ts", "Schema"),
    ("easing.ts", "Ease"),
    ("math.ts", "Easing"),
    ("three.tsx", "sdf"),
    ("three.tsx", "materials"),
];

const SETTING_TYPES: &[(&str, &str)] = &[
    ("material", "Material3D"),
    ("fog", "Fog3D"),
    ("bloom", "Bloom3D"),
    ("ssao", "Ssao3D"),
    ("dof", "Dof3D"),
    ("godRays", "GodRays3D"),
    ("post", "PostFx3D"),
    ("motionBlur", "MotionBlur3D"),
    ("Camera3D", "Camera3D"),
    ("Scene3D", "Scene3DProps"),
    ("SceneOutput", "SceneOutputProps"),
    ("Mesh", "MeshProps"),
    ("Light", "LightProps"),
    ("Group3D", "GroupProps"),
    ("Lathe3D", "Lathe3DProps"),
    ("Ring3D", "Ring3DProps"),
    ("Polygon3D", "Polygon3DProps"),
    ("Tube3D", "Tube3DProps"),
    ("Extrude3D", "Extrude3DProps"),
    ("Sdf3D", "Sdf3DProps"),
    ("CustomMesh3D", "CustomMesh3DProps"),
    ("Surface3D", "Surface3DProps"),
    ("Fluid3D", "Fluid3DProps"),
    ("Water3D", "Water3DProps"),
    ("Volume3D", "Volume3DProps"),
    ("Line3D", "Line3DProps"),
    ("LineSegments3D", "LineSegments3DProps"),
    ("ContactShadows3D", "ContactShadows3DProps"),
    ("GridHelper3D", "GridHelper3DProps"),
    ("AxesHelper3D", "AxesHelper3DProps"),
    ("Points3D", "Points3DProps"),
    ("Emitter3D", "Emitter3DProps"),
    ("Sprite3D", "Sprite3DProps"),
    ("LensFlare3D", "LensFlare3DProps"),
    ("Reflector3D", "Reflector3DProps"),
    ("Edges3D", "Edges3DProps"),
    ("Text3D", "Text3DProps"),
    ("LightProbe3D", "LightProbe3DProps"),
];

const MAX_WORDS: usize = 6;
const MIN_PLAIN: usize = 4;
const MAX_SHARED: usize = 3;
const BLANK_PNG_BYTES: u64 = 3000;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn with_program<T>(source: &str, read: impl FnOnce(&Program<'_>) -> T) -> T {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::tsx()).parse();
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    read(&parsed.program)
}

fn tsx(file: &str) -> String {
    let path = root().join("tsx").join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn module_file(module: &str) -> String {
    let name = module.trim_start_matches("./");
    let ts = format!("{name}.ts");
    if root().join("tsx").join(&ts).exists() { ts } else { format!("{name}.tsx") }
}

fn export_name(name: &ModuleExportName<'_>) -> String {
    name.name().to_string()
}

fn runtime_exports(file: &str, names: &mut BTreeSet<String>) {
    let source = tsx(file);
    let stars = with_program(&source, |program| {
        let mut stars = Vec::new();
        for statement in &program.body {
            match statement {
                Statement::ExportAllDeclaration(all) if all.export_kind != ImportOrExportKind::Type => {
                    stars.push(all.source.value.to_string());
                }
                Statement::ExportNamedDeclaration(export) if export.export_kind != ImportOrExportKind::Type => {
                    for specifier in &export.specifiers {
                        if specifier.export_kind != ImportOrExportKind::Type {
                            names.insert(export_name(&specifier.exported));
                        }
                    }
                }
                Statement::ExportFromDeclaration(export) if export.export_kind != ImportOrExportKind::Type => {
                    for specifier in &export.specifiers {
                        if specifier.export_kind != ImportOrExportKind::Type {
                            names.insert(export_name(&specifier.exported));
                        }
                    }
                }
                Statement::ExportDeclaration(export) => match &export.declaration {
                    Declaration::FunctionDeclaration(function) if !function.declare => {
                        names.extend(function.id.iter().map(|id| id.name.to_string()));
                    }
                    Declaration::ClassDeclaration(class) if !class.declare => {
                        names.extend(class.id.iter().map(|id| id.name.to_string()));
                    }
                    Declaration::VariableDeclaration(variables) if !variables.declare => {
                        for declarator in &variables.declarations {
                            if let BindingPattern::BindingIdentifier(id) = &declarator.id {
                                names.insert(id.name.to_string());
                            }
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        stars
    });
    for module in stars {
        runtime_exports(&module_file(&module), names);
    }
}

fn initializer<T>(file: &str, constant: &str, read: impl FnOnce(&Expression<'_>) -> T) -> T {
    let source = tsx(file);
    with_program(&source, |program| {
        for statement in &program.body {
            let Statement::ExportDeclaration(export) = statement else { continue };
            let Declaration::VariableDeclaration(variables) = &export.declaration else { continue };
            for declarator in &variables.declarations {
                if let BindingPattern::BindingIdentifier(id) = &declarator.id
                    && id.name == constant
                    && let Some(init) = &declarator.init
                {
                    return read(init.get_inner_expression());
                }
            }
        }
        panic!("{file} has no constant {constant}")
    })
}

fn members(file: &str, object: &str) -> Vec<String> {
    initializer(file, object, |init| {
        let Expression::ObjectExpression(literal) = init else { panic!("{object} is not an object literal") };
        literal
            .properties
            .iter()
            .filter_map(|property| match property {
                ObjectPropertyKind::ObjectProperty(property) => {
                    Some(property.key.name().expect("a named key").to_string())
                }
                ObjectPropertyKind::SpreadProperty(spread) => {
                    let listed = matches!(&spread.argument, Expression::Identifier(other)
                        if MEMBER_OBJECTS.iter().any(|(_, name)| other.name == *name));
                    assert!(listed, "{object} spreads an object whose members this test does not list");
                    None
                }
            })
            .collect()
    })
}

fn style_ids() -> Vec<String> {
    initializer("styles.ts", "STYLE_IDS", |init| {
        let Expression::ArrayExpression(array) = init else { panic!("STYLE_IDS is not an array") };
        array
            .elements
            .iter()
            .map(|element| match element.as_expression() {
                Some(Expression::StringLiteral(text)) => text.value.to_string(),
                _ => panic!("STYLE_IDS holds something other than a string"),
            })
            .collect()
    })
}

fn type_aliases<T>(file: &str, read: impl FnOnce(&BTreeMap<String, &TSType<'_>>) -> T) -> T {
    let source = tsx(file);
    with_program(&source, |program| {
        let mut aliases = BTreeMap::new();
        for statement in &program.body {
            let alias = match statement {
                Statement::TSTypeAliasDeclaration(alias) => alias,
                Statement::ExportDeclaration(export) => match &export.declaration {
                    Declaration::TSTypeAliasDeclaration(alias) => alias,
                    _ => continue,
                },
                _ => continue,
            };
            aliases.insert(alias.id.name.to_string(), &alias.type_annotation);
        }
        read(&aliases)
    })
}

fn keys(kind: &TSType<'_>, aliases: &BTreeMap<String, &TSType<'_>>, found: &mut BTreeSet<String>) {
    match kind {
        TSType::TSTypeLiteral(literal) => {
            for member in &literal.members {
                if let TSSignature::TSPropertySignature(property) = member {
                    found.insert(property.key.name().expect("a named key").to_string());
                }
            }
        }
        TSType::TSIntersectionType(all) => all.types.iter().for_each(|kind| keys(kind, aliases, found)),
        TSType::TSUnionType(any) => any.types.iter().for_each(|kind| keys(kind, aliases, found)),
        TSType::TSParenthesizedType(inner) => keys(&inner.type_annotation, aliases, found),
        TSType::TSTypeReference(reference) => {
            let TSTypeName::IdentifierReference(name) = &reference.type_name else { panic!("a qualified type") };
            if name.name == "Reactive3D" {
                let arguments = reference.type_arguments.as_ref().expect("Reactive3D takes a type");
                keys(&arguments.params[0], aliases, found);
            } else {
                let alias = aliases.get(name.name.as_str()).unwrap_or_else(|| panic!("unknown type {}", name.name));
                keys(alias, aliases, found);
            }
        }
        _ => panic!("a setting type has a form this test does not read"),
    }
}

fn transition_types() -> Vec<String> {
    type_aliases("transitions.tsx", |aliases| {
        let TSType::TSUnionType(union) = aliases["TransitionType"] else { panic!("TransitionType is not a union") };
        union
            .types
            .iter()
            .map(|kind| match kind {
                TSType::TSLiteralType(literal) => match &literal.literal {
                    TSLiteral::StringLiteral(text) => text.value.to_string(),
                    _ => panic!("TransitionType holds something other than a string"),
                },
                _ => panic!("TransitionType holds something other than a string"),
            })
            .collect()
    })
}

fn settings() -> BTreeSet<String> {
    type_aliases("three.tsx", |aliases| {
        let mut all = BTreeSet::new();
        for (owner, type_name) in SETTING_TYPES {
            let mut found = BTreeSet::new();
            keys(aliases[*type_name], aliases, &mut found);
            found.remove("children");
            all.extend(found.into_iter().map(|key| format!("{owner}.{key}")));
        }
        all
    })
}

fn commands(command: &clap::Command, prefix: &str, found: &mut BTreeSet<String>) {
    for child in command.get_subcommands().filter(|child| !child.is_hide_set() && child.get_name() != "help") {
        let path = format!("{prefix}{}", child.get_name());
        found.insert(format!("cli:{path}"));
        commands(child, &format!("{path} "), found);
    }
}

fn inventory() -> BTreeSet<String> {
    let mut items = BTreeSet::new();
    runtime_exports("index.tsx", &mut items);
    let mut player = BTreeSet::new();
    runtime_exports("player.tsx", &mut player);
    items.extend(player.into_iter().map(|name| format!("player:{name}")));
    for (file, object) in MEMBER_OBJECTS {
        items.extend(members(file, object).into_iter().map(|key| format!("{object}.{key}")));
    }
    let shaders = members("gl-transitions.ts", "GL_TRANSITIONS");
    items.extend(shaders.into_iter().map(|name| format!("gl:{name}")));
    items.extend(transition_types().into_iter().map(|name| format!("transition:{name}")));
    items.extend(style_ids().into_iter().map(|name| format!("style:{name}")));
    items.extend(Template::ALL.iter().map(|template| format!("template:{}", template.info().name)));
    commands(&supermotion::cli::command(), "", &mut items);
    items.extend(supermotion::registry::official().expect("the registry").into_iter().map(|item| item.name));
    items.extend(settings());
    items
}

fn entries() -> Vec<Entry> {
    catalogue::load().unwrap_or_else(|error| panic!("{error}"))
}

fn none(problems: Vec<String>) {
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}

#[test]
fn every_catalogue_file_is_loaded() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("catalogue");
    let on_disk: BTreeSet<String> = std::fs::read_dir(directory)
        .expect("the catalogue directory")
        .map(|file| file.expect("a file").file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".json"))
        .collect();
    let mut loaded: BTreeSet<String> = catalogue::FILES.iter().map(|(name, _)| (*name).to_owned()).collect();
    loaded.insert(catalogue::GLOSSARY.0.to_owned());
    loaded.insert(catalogue::ABSENT.0.to_owned());
    assert_eq!(on_disk, loaded);
}

#[test]
fn every_item_has_an_entry() {
    let named: BTreeSet<String> = entries().into_iter().map(|entry| entry.name).collect();
    none(inventory().into_iter().filter(|item| !named.contains(item)).collect());
}

#[test]
fn every_entry_has_an_item() {
    let items = inventory();
    none(
        entries()
            .into_iter()
            .filter(|entry| entry.kind != "recipe" && !items.contains(&entry.name))
            .map(|entry| entry.name)
            .collect(),
    );
}

#[test]
fn every_3d_props_type_is_listed() {
    let listed: BTreeSet<&str> = SETTING_TYPES.iter().map(|(_, name)| *name).collect();
    none(type_aliases("three.tsx", |aliases| {
        aliases.keys().filter(|name| name.ends_with("Props") && !listed.contains(name.as_str())).cloned().collect()
    }));
}

#[test]
fn names_are_unique() {
    let mut seen = BTreeSet::new();
    none(entries().into_iter().filter(|entry| !seen.insert(entry.name.clone())).map(|entry| entry.name).collect());
}

#[test]
fn related_names_exist() {
    let entries = entries();
    let named: BTreeSet<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    none(
        entries
            .iter()
            .flat_map(|entry| {
                let named = &named;
                entry
                    .related
                    .iter()
                    .filter(move |other| !named.contains(other.as_str()))
                    .map(move |other| format!("{} -> {other}", entry.name))
            })
            .collect(),
    );
}

fn glossary() -> Vec<Term> {
    catalogue::glossary().unwrap_or_else(|error| panic!("{error}"))
}

fn spaced(text: &str) -> String {
    let words: Vec<String> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    format!(" {} ", words.join(" "))
}

#[test]
fn glossary_terms_are_unique() {
    let mut seen = BTreeSet::new();
    none(
        glossary()
            .into_iter()
            .flat_map(|term| [term.term].into_iter().chain(term.aliases))
            .filter(|word| !seen.insert(spaced(word)))
            .collect(),
    );
}

#[test]
fn glossary_terms_point_to_real_entries() {
    let named: BTreeSet<String> = entries().into_iter().map(|entry| entry.name).collect();
    none(
        glossary()
            .into_iter()
            .flat_map(|term| {
                let missing: Vec<String> =
                    term.points_to.iter().filter(|name| !named.contains(*name)).cloned().collect();
                let none_given = term.points_to.is_empty().then(|| "nothing".to_owned());
                missing.into_iter().chain(none_given).map(move |name| format!("{} -> {name}", term.term))
            })
            .collect(),
    );
}

#[test]
fn every_glossary_term_is_listed_by_an_entry() {
    let listed: Vec<String> = entries()
        .iter()
        .flat_map(|entry| [&entry.name].into_iter().chain(&entry.plain).chain(&entry.technical))
        .map(|phrase| spaced(phrase))
        .collect();
    none(
        glossary()
            .into_iter()
            .filter(|term| {
                ![&term.term].into_iter().chain(&term.aliases).any(|word| {
                    let word = spaced(word);
                    let plural = format!("{}s ", word.trim_end());
                    listed.iter().any(|phrase| phrase.contains(&word) || phrase.contains(&plural))
                })
            })
            .map(|term| term.term)
            .collect(),
    );
}

fn parses(source: &str) -> bool {
    let allocator = Allocator::default();
    Parser::new(&allocator, source, SourceType::tsx()).parse().diagnostics.is_empty()
}

#[test]
fn no_example_puts_an_escape_in_a_quoted_attribute() {
    let problems = entries()
        .into_iter()
        .filter(|entry| entry.example.split("=\"").skip(1).any(|rest| rest.split('"').next().unwrap().contains('\\')))
        .map(|entry| format!("{}: {}", entry.name, entry.example))
        .collect();
    none(problems);
}

#[test]
fn no_example_passes_the_frame_accessor_as_a_number() {
    let problems = entries()
        .into_iter()
        .filter(|entry| ["{ frame,", ", frame,"].iter().any(|passed| entry.example.contains(passed)))
        .map(|entry| format!("{}: {}", entry.name, entry.example))
        .collect();
    none(problems);
}

#[test]
fn examples_are_valid_syntax_or_real_commands() {
    let command = supermotion::cli::command();
    let mut problems = Vec::new();
    for entry in entries() {
        let example = &entry.example;
        let valid = if matches!(entry.kind.as_str(), "cli" | "template") {
            example.starts_with("supermotion ")
                && command.clone().try_get_matches_from(example.split_whitespace()).is_ok()
        } else {
            [
                example.clone(),
                format!("const x = <X {example} />;"),
                format!("const x = ({{\n{example}\n}});"),
                format!("const x = <>{example}</>;"),
            ]
            .iter()
            .any(|source| parses(source))
        };
        if !valid {
            problems.push(format!("{}: {example}", entry.name));
        }
    }
    none(problems);
}

fn squashed(text: &str) -> String {
    text.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

fn word_problems(entry: &Entry) -> Vec<String> {
    let mut problems = Vec::new();
    if entry.plain.len() < MIN_PLAIN {
        problems.push(format!("{}: {} plain phrases, needs {MIN_PLAIN}", entry.name, entry.plain.len()));
    }
    if entry.technical.is_empty() {
        problems.push(format!("{}: no technical term", entry.name));
    }
    for phrase in entry.plain.iter().chain(&entry.technical) {
        let words = phrase.split_whitespace().count();
        if words == 0 || words > MAX_WORDS {
            problems.push(format!("{}: {phrase:?} has {words} words", entry.name));
        }
        if *phrase != phrase.to_lowercase() {
            problems.push(format!("{}: {phrase:?} is not lower case", entry.name));
        }
        if squashed(phrase) == squashed(&entry.name) {
            problems.push(format!("{}: {phrase:?} is just the name", entry.name));
        }
    }
    problems
}

#[test]
fn a_missing_word_list_is_reported() {
    let entry = catalogue::parse(
        r#"[{"name":"Loupe","kind":"component","one_line":"x","plain":["a b","c d","e f","loupe"],
             "technical":[],"related":[],"example":"<Loupe />"}]"#,
    )
    .unwrap()
    .remove(0);
    assert_eq!(word_problems(&entry), ["Loupe: no technical term", "Loupe: \"loupe\" is just the name"]);
}

#[test]
fn hidden_needs_a_reason() {
    let hidden = r#"[{"name":"a","kind":"function","one_line":"x","plain":[],"technical":[],"related":[],
                    "example":"a()","hidden":true}]"#;
    assert_eq!(catalogue::parse(hidden).unwrap_err(), "a: why must be a non-empty string");
}

#[test]
fn every_entry_has_enough_words() {
    none(entries().iter().filter(|entry| entry.hidden.is_none()).flat_map(word_problems).collect());
}

#[test]
fn no_phrase_is_shared_by_more_than_three_entries() {
    let mut users: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for entry in entries() {
        for phrase in entry.plain.iter().chain(&entry.technical) {
            users.entry(phrase.to_lowercase()).or_default().insert(entry.name.clone());
        }
    }
    none(
        users
            .into_iter()
            .filter(|(_, names)| names.len() > MAX_SHARED)
            .map(|(phrase, names)| format!("{phrase:?}: {names:?}"))
            .collect(),
    );
}

fn absent() -> Vec<Absent> {
    catalogue::absent().unwrap_or_else(|error| panic!("{error}"))
}

fn overlaps(entries: &[Entry], absent: &[Absent]) -> Vec<String> {
    let mut problems = Vec::new();
    for missing in absent {
        for phrase in missing.plain.iter().chain(&missing.technical) {
            for entry in entries {
                if entry.plain.iter().chain(&entry.technical).any(|other| stems(other) == stems(phrase)) {
                    problems.push(format!("{}: {phrase:?} is also a phrase of {}", missing.absent, entry.name));
                }
            }
        }
    }
    problems
}

#[test]
fn a_feature_listed_as_missing_and_present_is_reported() {
    let entry = catalogue::parse(
        r#"[{"name":"Cloud","kind":"component","one_line":"x","plain":["Word Clouds"],
             "technical":[],"related":[],"example":"<Cloud />"}]"#,
    )
    .unwrap();
    let missing = catalogue::parse_absent(
        r#"[{"absent":"word cloud","plain":["word cloud"],"technical":[],"nearest":[],"note":"x"}]"#,
    )
    .unwrap();
    assert_eq!(overlaps(&entry, &missing), ["word cloud: \"word cloud\" is also a phrase of Cloud"]);
}

#[test]
fn no_missing_feature_is_also_offered() {
    none(overlaps(&entries(), &absent()));
}

#[test]
fn missing_features_name_real_neighbours() {
    let named: BTreeSet<String> = entries().into_iter().map(|entry| entry.name).collect();
    none(
        absent()
            .into_iter()
            .flat_map(|missing| {
                let unknown: Vec<String> =
                    missing.nearest.iter().filter(|name| !named.contains(*name)).cloned().collect();
                let none_given = missing.nearest.is_empty().then(|| "nothing".to_owned());
                unknown.into_iter().chain(none_given).map(move |name| format!("{} -> {name}", missing.absent))
            })
            .collect(),
    );
}

#[test]
fn every_3d_scene_example_renders() {
    let in_a_scene = |entry: &Entry| entry.example.starts_with("<Mesh ") && !entry.example.contains("src");
    let examples: Vec<Entry> = entries()
        .into_iter()
        .filter(|entry| entry.kind != "recipe" && (entry.example.starts_with("<Scene3D") || in_a_scene(entry)))
        .map(|mut entry| {
            if in_a_scene(&entry) {
                entry.example =
                    format!("<Scene3D width={{1920}} height={{1080}} camera={{cam}}>{}</Scene3D>", entry.example);
            }
            entry
        })
        .collect();
    assert!(examples.len() >= 40, "{} examples", examples.len());
    let scratch = tempfile::tempdir().expect("a scratch directory");
    let directory = scratch.path();
    let assets = directory.join("assets");
    std::fs::create_dir_all(&assets).expect("the example directory");
    let environment = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/three/studio.hdr");
    for name in ["studio.hdr", "sky.hdr"] {
        std::fs::copy(&environment, assets.join(name)).expect("an environment map");
    }
    let components: String = examples
        .iter()
        .enumerate()
        .map(|(frame, entry)| format!("function E{frame}() {{ return {}; }}\n", entry.example))
        .collect();
    let scenes: String = (0..examples.len())
        .map(|frame| {
            format!("<Sequence from={{{frame}}} durationInFrames={{1}}><AbsoluteFill><E{frame} /></AbsoluteFill></Sequence>\n")
        })
        .collect();
    let source = format!(
        "import {{ AbsoluteFill, AxesHelper3D, Composition, Mesh, Scene3D, SceneOutput, Sequence, depthMaterial, gridInstances, lambertMaterial, materials, normalMaterial, phongMaterial, proceduralTexture, ringInstances, shaderMaterial, surfaceMaterial, useCurrentFrame }} from \"supermotion\";\n\
         import {{ mount }} from \"nsh\";\n\
         const WGSL = `fn surface(input: CustomInput, s: Surface) -> Surface {{ return s; }}`;\n\
         const time = 0;\n\
         const cam = {{ position: [0, 1, 5], target: [0, 0, 0] }};\n\
         const children = () => <Mesh geometry=\"box\" />;\n\
         const frame = () => 0;\n\
         {components}\
         function Examples() {{ return <>{scenes}</>; }}\n\
         mount(() => <Composition id=\"examples\" component={{Examples}} width={{1920}} height={{1080}} fps={{30}} \
         durationInFrames={{{}}} />);\n",
        examples.len()
    );
    let entry = directory.join("examples.tsx");
    std::fs::write(&entry, source).expect("the example entry");
    let failed: Vec<String> = (0..examples.len())
        .filter_map(|frame| {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_supermotion"))
                .current_dir(directory)
                .arg("still")
                .arg(&entry)
                .args([
                    "--frame",
                    &frame.to_string(),
                    "--size",
                    "160x90",
                    "--renderer",
                    "cpu",
                    "--allow-slow-cpu",
                    "--out",
                ])
                .arg(directory.join("example.png"))
                .output()
                .expect("supermotion runs");
            let error = String::from_utf8_lossy(&output.stderr);
            (!output.status.success() && !error.contains("requires the GPU renderer"))
                .then(|| format!("{}: {error}", examples[frame].name))
        })
        .collect();
    none(failed);
}

#[test]
fn every_recipe_bundles_and_renders() {
    let recipes: Vec<Entry> = entries().into_iter().filter(|entry| entry.kind == "recipe").collect();
    assert!(recipes.len() >= 15, "{} recipes", recipes.len());
    let scenes: String = recipes
        .iter()
        .enumerate()
        .map(|(frame, recipe)| {
            let example = &recipe.example;
            let body = if example.starts_with("<Scene3D") {
                example.clone()
            } else {
                format!(
                    "<Scene3D width={{1920}} height={{1080}} \
                     camera={{{{ position: [0, 0, 4], target: [0, 0, 0], fov: 35 }}}}>{example}</Scene3D>"
                )
            };
            format!(
                "<Sequence from={{{frame}}} durationInFrames={{1}}><AbsoluteFill>{body}</AbsoluteFill></Sequence>\n"
            )
        })
        .collect();
    let source = format!(
        "import {{ AbsoluteFill, Composition, Light, Mesh, Scene3D, Sequence, materials }} from \"supermotion\";\n\
         import {{ mount }} from \"nsh\";\n\
         function Recipes() {{ return <>{scenes}</>; }}\n\
         mount(() => <Composition id=\"recipes\" component={{Recipes}} width={{1920}} height={{1080}} fps={{30}} \
         background=\"#1b1f2a\" durationInFrames={{{}}} />);\n",
        recipes.len()
    );
    let directory = root().join("target/tmp/recipes");
    std::fs::create_dir_all(&directory).expect("the recipe directory");
    let entry = directory.join("recipes.tsx");
    std::fs::write(&entry, source).expect("the recipe entry");
    let frames: Vec<String> = (0..recipes.len()).map(|frame| frame.to_string()).collect();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .arg("still")
        .arg(&entry)
        .args(["--frame", &frames.join(","), "--size", "480x270", "--renderer", "cpu", "--allow-slow-cpu", "--out"])
        .arg(directory.join("recipe.png"))
        .output()
        .expect("supermotion runs");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let blank: Vec<&str> = recipes
        .iter()
        .enumerate()
        .filter(|(frame, _)| {
            let still = directory.join(format!("recipe-{frame:05}.png"));
            std::fs::metadata(&still).expect("a still").len() < BLANK_PNG_BYTES
        })
        .map(|(_, recipe)| recipe.name.as_str())
        .collect();
    assert!(blank.is_empty(), "nothing visible: {blank:?}");
}

#[test]
fn material_examples_use_only_known_keys() {
    let examples: Vec<String> =
        entries().into_iter().map(|entry| entry.example).filter(|example| example.contains("material={{")).collect();
    let tags: BTreeSet<&str> = examples
        .iter()
        .flat_map(|example| example.split('<').skip(1))
        .map(|rest| rest.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default())
        .filter(|tag| tag.starts_with(|c: char| c.is_ascii_uppercase()))
        .chain(["Mesh"])
        .collect();
    let tags = tags.into_iter().collect::<Vec<_>>().join(", ");
    let meshes: String = examples
        .iter()
        .map(
            |example| {
                if example.starts_with('<') { format!("{example},\n") } else { format!("<Mesh {example} />,\n") }
            },
        )
        .collect();
    let source = format!(
        "import {{ AbsoluteFill, Composition, materials, shaderMaterial, {tags} }} from \"supermotion\";\n\
         import {{ mount }} from \"nsh\";\n\
         export const examples = () => [\n{meshes}];\n\
         mount(() => <Composition id=\"keys\" component={{AbsoluteFill}} width={{320}} height={{180}} fps={{30}} \
         durationInFrames={{1}} />);\n"
    );
    let scratch = tempfile::tempdir().expect("a scratch directory");
    let entry = scratch.path().join("keys.tsx");
    std::fs::write(&entry, source).expect("the key entry");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .arg("still")
        .arg(&entry)
        .args(["--renderer", "cpu", "--out"])
        .arg(scratch.path().join("keys.png"))
        .output()
        .expect("supermotion runs");
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{log}");
    assert!(!log.contains("MOTION_E008"), "{log}");
}
