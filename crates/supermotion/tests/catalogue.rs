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
    ("Water3D", "Water3DProps"),
    ("Line3D", "Line3DProps"),
    ("LineSegments3D", "LineSegments3DProps"),
    ("ContactShadows3D", "ContactShadows3DProps"),
    ("GridHelper3D", "GridHelper3DProps"),
    ("AxesHelper3D", "AxesHelper3DProps"),
    ("Points3D", "Points3DProps"),
    ("Sprite3D", "Sprite3DProps"),
    ("Reflector3D", "Reflector3DProps"),
    ("Edges3D", "Edges3DProps"),
    ("Text3D", "Text3DProps"),
];

const PENDING_3D_SETTINGS: &[&str] = &[
    "AxesHelper3D.lineWidth",
    "AxesHelper3D.position",
    "AxesHelper3D.rotation",
    "AxesHelper3D.scale",
    "AxesHelper3D.size",
    "Camera3D.far",
    "Camera3D.fov",
    "Camera3D.near",
    "Camera3D.orthoHeight",
    "Camera3D.position",
    "Camera3D.target",
    "Camera3D.up",
    "ContactShadows3D.blur",
    "ContactShadows3D.color",
    "ContactShadows3D.height",
    "ContactShadows3D.opacity",
    "ContactShadows3D.position",
    "ContactShadows3D.size",
    "CustomMesh3D.castShadow",
    "CustomMesh3D.colors",
    "CustomMesh3D.indices",
    "CustomMesh3D.instances",
    "CustomMesh3D.material",
    "CustomMesh3D.normals",
    "CustomMesh3D.position",
    "CustomMesh3D.positions",
    "CustomMesh3D.receiveShadow",
    "CustomMesh3D.rotation",
    "CustomMesh3D.scale",
    "CustomMesh3D.uvs",
    "Edges3D.args",
    "Edges3D.color",
    "Edges3D.geometry",
    "Edges3D.opacity",
    "Edges3D.position",
    "Edges3D.rotation",
    "Edges3D.scale",
    "Edges3D.src",
    "Edges3D.threshold",
    "Edges3D.width",
    "Extrude3D.bevelSegments",
    "Extrude3D.bevelSize",
    "Extrude3D.castShadow",
    "Extrude3D.contours",
    "Extrude3D.depth",
    "Extrude3D.instances",
    "Extrude3D.material",
    "Extrude3D.position",
    "Extrude3D.receiveShadow",
    "Extrude3D.rotation",
    "Extrude3D.scale",
    "GridHelper3D.colorCenter",
    "GridHelper3D.colorGrid",
    "GridHelper3D.divisions",
    "GridHelper3D.lineWidth",
    "GridHelper3D.position",
    "GridHelper3D.rotation",
    "GridHelper3D.scale",
    "GridHelper3D.size",
    "Group3D.position",
    "Group3D.rotation",
    "Group3D.scale",
    "Lathe3D.castShadow",
    "Lathe3D.colors",
    "Lathe3D.instances",
    "Lathe3D.material",
    "Lathe3D.phiLength",
    "Lathe3D.phiStart",
    "Lathe3D.points",
    "Lathe3D.position",
    "Lathe3D.receiveShadow",
    "Lathe3D.rotation",
    "Lathe3D.scale",
    "Lathe3D.segments",
    "Light.angle",
    "Light.castShadow",
    "Light.color",
    "Light.cone",
    "Light.distance",
    "Light.groundColor",
    "Light.height",
    "Light.intensity",
    "Light.penumbra",
    "Light.position",
    "Light.shadowBias",
    "Light.shadowBounds",
    "Light.shadowMapSize",
    "Light.shadowRadius",
    "Light.shadowSoftness",
    "Light.shadowStrength",
    "Light.target",
    "Light.type",
    "Light.width",
    "Line3D.color",
    "Line3D.points",
    "Line3D.position",
    "Line3D.rotation",
    "Line3D.scale",
    "Line3D.width",
    "LineSegments3D.color",
    "LineSegments3D.position",
    "LineSegments3D.rotation",
    "LineSegments3D.scale",
    "LineSegments3D.segments",
    "LineSegments3D.width",
    "Mesh.animation",
    "Mesh.animationLoop",
    "Mesh.animationTime",
    "Mesh.animations",
    "Mesh.args",
    "Mesh.castShadow",
    "Mesh.colors",
    "Mesh.decals",
    "Mesh.geometry",
    "Mesh.instances",
    "Mesh.lights",
    "Mesh.material",
    "Mesh.materialOverrides",
    "Mesh.nodeOverrides",
    "Mesh.position",
    "Mesh.receiveShadow",
    "Mesh.rotation",
    "Mesh.scale",
    "Mesh.src",
    "Mesh.variant",
    "Points3D.blending",
    "Points3D.color",
    "Points3D.colors",
    "Points3D.map",
    "Points3D.opacity",
    "Points3D.position",
    "Points3D.positions",
    "Points3D.rotation",
    "Points3D.scale",
    "Points3D.size",
    "Points3D.sizeAttenuation",
    "Points3D.sizes",
    "Polygon3D.castShadow",
    "Polygon3D.instances",
    "Polygon3D.material",
    "Polygon3D.points",
    "Polygon3D.position",
    "Polygon3D.receiveShadow",
    "Polygon3D.rotation",
    "Polygon3D.scale",
    "Reflector3D.color",
    "Reflector3D.depth",
    "Reflector3D.fresnel",
    "Reflector3D.position",
    "Reflector3D.reflectivity",
    "Reflector3D.rotation",
    "Reflector3D.roughness",
    "Reflector3D.scale",
    "Reflector3D.width",
    "Ring3D.castShadow",
    "Ring3D.innerRadius",
    "Ring3D.instances",
    "Ring3D.material",
    "Ring3D.outerRadius",
    "Ring3D.position",
    "Ring3D.receiveShadow",
    "Ring3D.rotation",
    "Ring3D.scale",
    "Ring3D.segments",
    "Sdf3D.bounds",
    "Sdf3D.castShadow",
    "Sdf3D.instances",
    "Sdf3D.material",
    "Sdf3D.node",
    "Sdf3D.position",
    "Sdf3D.receiveShadow",
    "Sdf3D.resolution",
    "Sdf3D.rotation",
    "Sdf3D.scale",
    "Sprite3D.blending",
    "Sprite3D.center",
    "Sprite3D.color",
    "Sprite3D.depthTest",
    "Sprite3D.map",
    "Sprite3D.opacity",
    "Sprite3D.position",
    "Sprite3D.rotation",
    "Sprite3D.scale",
    "Sprite3D.size",
    "Sprite3D.sizeAttenuation",
    "Surface3D.castShadow",
    "Surface3D.colorBy",
    "Surface3D.fn",
    "Surface3D.material",
    "Surface3D.position",
    "Surface3D.receiveShadow",
    "Surface3D.rotation",
    "Surface3D.scale",
    "Surface3D.steps",
    "Surface3D.u",
    "Surface3D.v",
    "Text3D.align",
    "Text3D.bevelSegments",
    "Text3D.bevelSize",
    "Text3D.castShadow",
    "Text3D.depth",
    "Text3D.font",
    "Text3D.fontData",
    "Text3D.fontFamily",
    "Text3D.fontPath",
    "Text3D.fontSrc",
    "Text3D.fontWeight",
    "Text3D.lineHeight",
    "Text3D.material",
    "Text3D.position",
    "Text3D.receiveShadow",
    "Text3D.rotation",
    "Text3D.scale",
    "Text3D.size",
    "Tube3D.castShadow",
    "Tube3D.closed",
    "Tube3D.instances",
    "Tube3D.material",
    "Tube3D.path",
    "Tube3D.position",
    "Tube3D.radialSegments",
    "Tube3D.radius",
    "Tube3D.receiveShadow",
    "Tube3D.rotation",
    "Tube3D.scale",
    "Tube3D.tubularSegments",
    "Water3D.castShadow",
    "Water3D.instances",
    "Water3D.material",
    "Water3D.position",
    "Water3D.receiveShadow",
    "Water3D.rotation",
    "Water3D.scale",
    "bloom.intensity",
    "bloom.radius",
    "bloom.threshold",
    "dof.aperture",
    "dof.focusDistance",
    "dof.maxBlur",
    "fog.baseY",
    "fog.color",
    "fog.density",
    "fog.falloff",
    "fog.far",
    "fog.near",
    "fog.type",
    "material.alphaCutoff",
    "material.alphaMode",
    "material.anisotropy",
    "material.anisotropyMap",
    "material.anisotropyRotation",
    "material.aoMap",
    "material.attenuationColor",
    "material.attenuationDistance",
    "material.blending",
    "material.bumpMap",
    "material.bumpScale",
    "material.clearcoat",
    "material.clearcoatMap",
    "material.clearcoatNormalMap",
    "material.clearcoatRoughness",
    "material.clearcoatRoughnessMap",
    "material.clipPlane",
    "material.color",
    "material.dispersion",
    "material.doubleSided",
    "material.emissive",
    "material.emissiveFromColor",
    "material.emissiveIntensity",
    "material.emissiveMap",
    "material.flatShading",
    "material.ior",
    "material.iridescence",
    "material.iridescenceIor",
    "material.iridescenceMap",
    "material.iridescenceThickness",
    "material.iridescenceThicknessMap",
    "material.iridescenceThicknessMin",
    "material.map",
    "material.metalRoughMap",
    "material.metalness",
    "material.normalMap",
    "material.opacity",
    "material.roughness",
    "material.roughnessMap",
    "material.shader",
    "material.shadowCatcher",
    "material.sheen",
    "material.sheenColor",
    "material.sheenColorMap",
    "material.sheenRoughness",
    "material.sheenRoughnessMap",
    "material.specular",
    "material.specularColor",
    "material.specularColorMap",
    "material.specularMap",
    "material.thickness",
    "material.thicknessMap",
    "material.toonSteps",
    "material.transmission",
    "material.transmissionMap",
    "material.unlit",
    "material.wireframe",
    "motionBlur.samples",
    "motionBlur.shutterAngle",
    "post.chromaticAberration",
    "post.contrast",
    "post.grain",
    "post.grainSeed",
    "post.halation",
    "post.halationThreshold",
    "post.lut",
    "post.lutIntensity",
    "post.saturation",
    "post.vignette",
    "ssao.bias",
    "ssao.intensity",
    "ssao.radius",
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
    items.extend(transition_types().into_iter().map(|name| format!("transition:{name}")));
    items.extend(style_ids().into_iter().map(|name| format!("style:{name}")));
    items.extend(Template::ALL.iter().map(|template| format!("template:{}", template.info().name)));
    commands(&supermotion::cli::command(), "", &mut items);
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
    let pending: BTreeSet<&str> = PENDING_3D_SETTINGS.iter().copied().collect();
    none(inventory().into_iter().filter(|item| !named.contains(item) && !pending.contains(item.as_str())).collect());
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
fn the_pending_3d_settings_are_real_and_still_missing() {
    let settings = settings();
    let named: BTreeSet<String> = entries().into_iter().map(|entry| entry.name).collect();
    none(
        PENDING_3D_SETTINGS
            .iter()
            .filter(|name| !settings.contains(**name) || named.contains(**name))
            .map(|name| (*name).to_owned())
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
    let examples: Vec<Entry> =
        entries().into_iter().filter(|entry| entry.kind != "recipe" && entry.example.starts_with("<Scene3D")).collect();
    assert!(examples.len() >= 20, "{} examples", examples.len());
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
        "import {{ AbsoluteFill, AxesHelper3D, Composition, Mesh, Scene3D, Sequence, useCurrentFrame }} from \"supermotion\";\n\
         import {{ mount }} from \"nsh\";\n\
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
                .args(["--frame", &frame.to_string(), "--size", "160x90", "--renderer", "cpu", "--out"])
                .arg(directory.join("example.png"))
                .output()
                .expect("supermotion runs");
            (!output.status.success())
                .then(|| format!("{}: {}", examples[frame].name, String::from_utf8_lossy(&output.stderr)))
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
        .args(["--frame", &frames.join(","), "--size", "480x270", "--renderer", "cpu", "--out"])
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
