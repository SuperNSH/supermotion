use std::path::{Path, PathBuf};

use nsh_core::js::host::style_patch_prop;
use oxc::{
    allocator::Allocator,
    ast::ast::{
        AssignmentExpression, AssignmentTarget, BinaryOperator, BindingPattern, BlockStatement, CallExpression,
        Declaration, ExportAllDeclaration, ExportFromDeclaration, Expression, FormalParameters, Function,
        IdentifierReference, ImportDeclaration, ImportDeclarationSpecifier, ImportExpression, JSXAttribute,
        JSXAttributeItem, JSXAttributeName, JSXClosingElement, JSXElementName, JSXMemberExpressionObject,
        JSXOpeningElement, ModuleExportName, NewExpression, ObjectProperty, Program, Statement, StaticMemberExpression,
        TSExternalModuleReference, VariableDeclaration, VariableDeclarator,
    },
    ast_visit::{Visit, walk},
    parser::Parser,
    span::{GetSpan, SourceType, Span},
    syntax::{module_record::ExportExportName, scope::ScopeFlags},
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{props, suggest};

pub(crate) struct SourceFile {
    pub(crate) name: String,
    pub(crate) text: String,
    kind: SourceType,
}

impl SourceFile {
    pub(crate) fn read(path: &Path, root: &Path) -> Option<Self> {
        let kind = SourceType::from_path(path).ok()?;
        let text = std::fs::read_to_string(path).ok()?;
        let name = path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/");
        Some(Self { name, text, kind })
    }

    pub(crate) fn parse<T>(&self, visit: impl FnOnce(&Program<'_>) -> T) -> Option<T> {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &self.text, self.kind).parse();
        parsed.diagnostics.is_empty().then(|| visit(&parsed.program))
    }

    pub(crate) fn location(&self, span: Span) -> String {
        let (line, column, _) = self.line_at(span);
        format!("{}:{line}:{column}", self.name)
    }

    fn line_at(&self, span: Span) -> (usize, usize, &str) {
        let start = span.start as usize;
        let line_start = self.text[..start].rfind('\n').map_or(0, |at| at + 1);
        let number = self.text[..start].matches('\n').count() + 1;
        let column = self.text[line_start..start].chars().count() + 1;
        (number, column, self.text[line_start..].lines().next().unwrap_or_default())
    }

    fn framed(&self, span: Span) -> String {
        let (number, column, line) = self.line_at(span);
        let gutter = " ".repeat(number.to_string().len());
        let lead: String = line.chars().take(column - 1).map(|c| if c == '\t' { '\t' } else { ' ' }).collect();
        let marks = "^".repeat(self.text[span.start as usize..span.end as usize].chars().count().max(1));
        format!("  at {}\n {number} | {line}\n {gutter} | {lead}{marks}", self.location(span))
    }
}

pub(crate) fn read_all(files: &[PathBuf], root: &Path) -> Vec<SourceFile> {
    files.iter().filter_map(|path| SourceFile::read(path, root)).collect()
}

pub(crate) fn class_name_error(files: &[PathBuf], root: &Path) -> Option<String> {
    let messages: Vec<String> = files
        .iter()
        .filter_map(|path| SourceFile::read(path, root))
        .filter(|file| file.text.contains("className"))
        .flat_map(|file| {
            let found = file.parse(|program| {
                let mut scan = ClassNames { library: library_names(program), found: Vec::new() };
                scan.visit_program(program);
                scan.found
            });
            found
                .unwrap_or_default()
                .into_iter()
                .map(|(tag, span)| format!("<{tag}> has no `className` prop; write `class`\n{}", file.framed(span)))
                .collect::<Vec<_>>()
        })
        .collect();
    (!messages.is_empty()).then(|| messages.join("\n"))
}

fn is_library(specifier: &str) -> bool {
    matches!(specifier, "nsh" | "supermotion" | "supermotion/player" | "nsh-webgpu")
        || specifier.starts_with("nsh/")
        || specifier.starts_with("nsh:")
}

fn library_names(program: &Program<'_>) -> FxHashSet<String> {
    let mut names = FxHashSet::default();
    for statement in &program.body {
        if let Statement::ImportDeclaration(import) = statement
            && is_library(import.source.value.as_str())
        {
            for specifier in import.specifiers.iter().flatten() {
                names.insert(specifier.local().name.to_string());
            }
        }
    }
    names
}

struct ClassNames {
    library: FxHashSet<String>,
    found: Vec<(String, Span)>,
}

impl<'a> Visit<'a> for ClassNames {
    fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement<'a>) {
        let tag = match &element.name {
            JSXElementName::IdentifierReference(name) => Some((name.name.to_string(), name.name.to_string())),
            JSXElementName::MemberExpression(member) => match &member.object {
                JSXMemberExpressionObject::IdentifierReference(object) => {
                    Some((object.name.to_string(), format!("{}.{}", object.name, member.property.name)))
                }
                _ => None,
            },
            _ => None,
        };
        if let Some((binding, tag)) = tag
            && self.library.contains(&binding)
        {
            for item in &element.attributes {
                if let JSXAttributeItem::Attribute(attribute) = item
                    && attribute_name(attribute) == Some("className")
                {
                    self.found.push((tag.clone(), attribute.name.span()));
                }
            }
        }
        walk::walk_jsx_opening_element(self, element);
    }
}

pub(crate) fn attribute_name<'a>(attribute: &JSXAttribute<'a>) -> Option<&'a str> {
    match &attribute.name {
        JSXAttributeName::Identifier(name) => Some(name.name.as_str()),
        JSXAttributeName::NamespacedName(_) => None,
    }
}

#[derive(Debug)]
pub(crate) struct Import {
    pub(crate) specifier: Option<String>,
    pub(crate) names: Option<Vec<String>>,
}

pub(crate) fn imports(path: &str, text: &str) -> Option<Vec<Import>> {
    let kind = SourceType::from_path(path).ok()?;
    let file = SourceFile { name: path.to_owned(), text: text.to_owned(), kind };
    file.parse(|program| {
        let mut scan = Imports { found: Vec::new() };
        scan.visit_program(program);
        scan.found
    })
}

pub(crate) fn value_exports(path: &str, text: &str) -> Option<Vec<String>> {
    let kind = SourceType::from_path(path).ok()?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, kind).parse();
    if !parsed.diagnostics.is_empty() {
        return None;
    }
    let record = parsed.module_record;
    let entries = record.local_export_entries.iter().chain(record.indirect_export_entries.iter());
    let names = entries.filter(|entry| !entry.is_type).filter_map(|entry| match &entry.export_name {
        ExportExportName::Name(name) => Some(name.name.to_string()),
        _ => None,
    });
    Some(names.collect())
}

struct Imports {
    found: Vec<Import>,
}

impl Imports {
    fn push(&mut self, specifier: Option<&str>, names: Option<Vec<String>>) {
        self.found.push(Import { specifier: specifier.map(str::to_owned), names });
    }
}

impl<'a> Visit<'a> for Imports {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        let names = if import.import_kind.is_type() {
            Some(Vec::new())
        } else {
            import
                .specifiers
                .iter()
                .flatten()
                .filter_map(|specifier| match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(named) => {
                        (!named.import_kind.is_type()).then(|| Some(export_name(&named.imported).to_owned()))
                    }
                    _ => Some(None),
                })
                .collect()
        };
        self.push(Some(import.source.value.as_str()), names);
    }

    fn visit_export_from_declaration(&mut self, export: &ExportFromDeclaration<'a>) {
        let names = export
            .specifiers
            .iter()
            .filter(|specifier| !export.export_kind.is_type() && !specifier.export_kind.is_type())
            .map(|specifier| export_name(&specifier.local).to_owned())
            .collect();
        self.push(Some(export.source.value.as_str()), Some(names));
    }

    fn visit_export_all_declaration(&mut self, export: &ExportAllDeclaration<'a>) {
        let names = export.export_kind.is_type().then(Vec::new);
        self.push(Some(export.source.value.as_str()), names);
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        let specifier = match &import.source {
            Expression::StringLiteral(literal) => Some(literal.value.as_str()),
            _ => None,
        };
        self.push(specifier, None);
        walk::walk_import_expression(self, import);
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        if identifier.name == "require" {
            self.push(None, None);
        }
    }

    fn visit_ts_external_module_reference(&mut self, reference: &TSExternalModuleReference<'a>) {
        self.push(Some(reference.expression.value.as_str()), None);
    }
}

const MISSING_EXPORT: &str = "[MISSING_EXPORT] ";

// why: nsh-bundler 0.11.0 drops a value's binding with a type of the same name, then calls its tag unbound.
pub(crate) fn explain_type_named_like_a_tag(message: String, root: &Path) -> String {
    let Some(name) = message.split_once("> names nothing in scope").and_then(|(before, _)| before.rsplit_once('<'))
    else {
        return message;
    };
    let name = name.1.to_owned();
    let shared = message.split(['\n', ' ']).map(|word| Path::new(word.trim_end_matches(':'))).any(|path| {
        path.is_file()
            && SourceFile::read(path, root)
                .and_then(|file| file.parse(|program| declares_type_and_value(program, &name)))
                .unwrap_or(false)
    });
    if !shared {
        return message;
    }
    message.replacen(
        &format!("<{name}> names nothing in scope"),
        &format!(
            "<{name}>: NSH's JSX compiler cannot use a name that is both a type and a value in one file; rename the type {name}, for example to {name}Props"
        ),
        1,
    )
}

fn declares_type_and_value(program: &Program<'_>, name: &str) -> bool {
    let (mut types, mut values) = (false, false);
    for statement in &program.body {
        let declaration = match statement {
            Statement::ExportDeclaration(export) => &export.declaration,
            other => match other.as_declaration() {
                Some(declaration) => declaration,
                None => continue,
            },
        };
        match declaration {
            Declaration::TSTypeAliasDeclaration(alias) => types |= alias.id.name == name,
            Declaration::TSInterfaceDeclaration(interface) => types |= interface.id.name == name,
            Declaration::FunctionDeclaration(function) => {
                values |= function.id.as_ref().is_some_and(|id| id.name == name);
            }
            Declaration::ClassDeclaration(class) => values |= class.id.as_ref().is_some_and(|id| id.name == name),
            Declaration::VariableDeclaration(variables) => {
                values |= variables
                    .declarations
                    .iter()
                    .any(|one| one.id.get_binding_identifier().is_some_and(|id| id.name == name));
            }
            _ => {}
        }
    }
    types && values
}

pub(crate) fn locate_missing_exports(message: &str, root: &Path, resolve: impl Fn(&str) -> PathBuf) -> String {
    let mut blocks: Vec<String> = Vec::new();
    for line in message.lines() {
        match blocks.last_mut() {
            Some(block) if !line.starts_with('[') => {
                block.push('\n');
                block.push_str(line);
            }
            _ => blocks.push(line.to_owned()),
        }
    }
    let located: Vec<String> = blocks
        .into_iter()
        .map(|block| match located_missing_export(&block, root, &resolve) {
            Some(located) => located,
            None => block,
        })
        .collect();
    located.join("\n")
}

fn located_missing_export(block: &str, root: &Path, resolve: &impl Fn(&str) -> PathBuf) -> Option<String> {
    let (name, rest) = block.strip_prefix(MISSING_EXPORT)?.strip_prefix('"')?.split_once('"')?;
    let module = rest.split('"').nth(1)?;
    let importer = rest.lines().find_map(|line| line.split_once("─[ ")?.1.strip_suffix(" ]"))?;
    let importer = importer.rsplitn(3, ':').nth(2)?;
    let file = SourceFile::read(&resolve(importer), root)?;
    let candidates = file.parse(|program| import_sites(program, name))?;
    let (specifier, span) =
        candidates.iter().find(|(specifier, _)| names_module(specifier, module)).or_else(|| candidates.first())?;
    let mut located = format!("{MISSING_EXPORT}\"{name}\" is not exported by \"{specifier}\"\n{}", file.framed(*span));
    if specifier == "supermotion" {
        let hint = suggest::search_hint(name, props::values().iter().map(String::as_str));
        located = format!("{}\n  {hint}", located.trim_end());
    }
    Some(located)
}

fn names_module(specifier: &str, module: &str) -> bool {
    let bare = |path: &str| {
        let path = Path::new(path).with_extension("");
        let path =
            if path.ends_with("index") { path.parent().map(Path::to_path_buf).unwrap_or_default() } else { path };
        path.file_name().map(|name| name.to_string_lossy().into_owned())
    };
    bare(specifier) == bare(module)
}

fn import_sites(program: &Program<'_>, name: &str) -> Vec<(String, Span)> {
    let mut sites = Vec::new();
    for statement in &program.body {
        match statement {
            Statement::ImportDeclaration(import) => {
                for specifier in import.specifiers.iter().flatten() {
                    let span = match specifier {
                        ImportDeclarationSpecifier::ImportSpecifier(named)
                            if !named.import_kind.is_type() && export_name(&named.imported) == name =>
                        {
                            named.imported.span()
                        }
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(default) if name == "default" => {
                            default.span
                        }
                        _ => continue,
                    };
                    sites.push((import.source.value.to_string(), span));
                }
            }
            Statement::ExportFromDeclaration(export) => {
                for specifier in &export.specifiers {
                    if export_name(&specifier.local) == name {
                        sites.push((export.source.value.to_string(), specifier.local.span()));
                    }
                }
            }
            _ => {}
        }
    }
    sites
}

pub(crate) fn export_name<'a>(name: &'a ModuleExportName<'_>) -> &'a str {
    match name {
        ModuleExportName::IdentifierName(name) => name.name.as_str(),
        ModuleExportName::IdentifierReference(name) => name.name.as_str(),
        ModuleExportName::StringLiteral(name) => name.value.as_str(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StyleSite {
    pub(crate) location: String,
    pub(crate) value: String,
}

pub(crate) fn style_sites(files: &[SourceFile], key: &str, value: Option<&str>) -> Vec<StyleSite> {
    let mut in_style = Vec::new();
    let mut elsewhere = Vec::new();
    for file in files.iter().filter(|file| file.text.contains(key)) {
        let found = file.parse(|program| {
            let mut scan = StyleKeys { key, styles: 0, found: Vec::new() };
            scan.visit_program(program);
            scan.found
        });
        for (styled, key_span, value_span) in found.unwrap_or_default() {
            let text = &file.text[value_span.start as usize..value_span.end as usize];
            if value.is_none_or(|value| text.contains(value)) {
                let site = StyleSite { location: file.location(key_span), value: text.to_owned() };
                if styled { in_style.push(site) } else { elsewhere.push(site) }
            }
        }
    }
    if in_style.is_empty() { elsewhere } else { in_style }
}

struct StyleKeys<'k> {
    key: &'k str,
    styles: usize,
    found: Vec<(bool, Span, Span)>,
}

impl<'a> Visit<'a> for StyleKeys<'_> {
    fn visit_jsx_attribute(&mut self, attribute: &JSXAttribute<'a>) {
        let style = attribute_name(attribute).is_some_and(|name| name == "style" || style_patch_prop(name).is_some());
        self.styles += usize::from(style);
        walk::walk_jsx_attribute(self, attribute);
        self.styles -= usize::from(style);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if !property.computed && property.key.static_name().as_deref() == Some(self.key) {
            self.found.push((self.styles > 0, property.key.span(), property.value.span()));
        }
        walk::walk_object_property(self, property);
    }
}

pub(crate) fn canvas_compat_warnings(source: &str, path: &Path) -> Vec<String> {
    let kind = SourceType::from_path(path).unwrap_or_else(|_| SourceType::tsx());
    let name = path.to_string_lossy().replace('\\', "/");
    let file = SourceFile { name, text: source.to_owned(), kind };
    file.parse(|program| {
        let mut scan = CanvasCompat { file: &file, warnings: Vec::new() };
        scan.visit_program(program);
        scan.warnings
    })
    .unwrap_or_default()
}

struct CanvasCompat<'a> {
    file: &'a SourceFile,
    warnings: Vec<String>,
}

fn is_likely_canvas_ctx(expr: &Expression<'_>) -> bool {
    match expr {
        Expression::Identifier(id) => {
            let lower = id.name.to_ascii_lowercase();
            lower == "ctx"
                || lower == "context"
                || lower.ends_with("ctx")
                || lower.ends_with("context")
                || lower.contains("canvas")
        }
        Expression::StaticMemberExpression(member) => {
            let lower = member.property.name.to_ascii_lowercase();
            lower == "ctx"
                || lower == "context"
                || lower.ends_with("ctx")
                || lower.ends_with("context")
                || lower.contains("canvas")
        }
        Expression::CallExpression(call) => matches!(
            &call.callee,
            Expression::StaticMemberExpression(member) if member.property.name == "getContext"
        ),
        _ => false,
    }
}

fn is_likely_canvas_source(expr: &Expression<'_>) -> bool {
    match expr {
        Expression::NewExpression(new_expr) => matches!(
            &new_expr.callee,
            Expression::Identifier(id) if id.name == "OffscreenCanvas"
        ),
        Expression::Identifier(id) => {
            let lower = id.name.to_ascii_lowercase();
            lower == "canvas" || lower == "offscreen" || lower.ends_with("canvas") || lower.ends_with("offscreen")
        }
        _ => false,
    }
}

impl<'a> Visit<'a> for CanvasCompat<'_> {
    fn visit_assignment_expression(&mut self, expr: &AssignmentExpression<'a>) {
        if let AssignmentTarget::StaticMemberExpression(member) = &expr.left
            && is_likely_canvas_ctx(&member.object)
        {
            let prop = member.property.name.as_str();
            if prop == "filter" || prop == "letterSpacing" {
                self.warnings.push(format!(
                    "{}: canvas context `.{prop}` assignment is not supported in headless rendering",
                    self.file.location(member.property.span)
                ));
            }
        }
        walk::walk_assignment_expression(self, expr);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = &call.callee
            && member.property.name == "drawImage"
            && let Some(arg_expr) = call.arguments.first().and_then(|arg| arg.as_expression())
            && is_likely_canvas_source(arg_expr)
        {
            self.warnings.push(format!(
                "{}: `.drawImage(...)` with a canvas or OffscreenCanvas source is not supported in headless rendering",
                self.file.location(call.span)
            ));
        }
        walk::walk_call_expression(self, call);
    }
}

pub(crate) const ERR_LEGACY_THREEJS_UNSUPPORTED: &str = "ERR_LEGACY_THREEJS_UNSUPPORTED";

const THREE_NAMESPACE_SYMBOLS: &[&str] = &[
    "AmbientLight",
    "BoxGeometry",
    "BufferGeometry",
    "Clock",
    "DirectionalLight",
    "EffectComposer",
    "Group",
    "Mesh",
    "MeshBasicMaterial",
    "MeshPhysicalMaterial",
    "MeshStandardMaterial",
    "OrbitControls",
    "OrthographicCamera",
    "PerspectiveCamera",
    "PlaneGeometry",
    "PointLight",
    "Scene",
    "ShaderMaterial",
    "SphereGeometry",
    "SpotLight",
    "TextureLoader",
    "WebGLRenderTarget",
    "WebGLRenderer",
];

pub(crate) struct LegacyThreeJsScan {
    pub(crate) error: Option<String>,
    pub(crate) specifiers: Vec<String>,
    pub(crate) exported_strings: FxHashMap<String, Vec<String>>,
    pub(crate) imported_bindings: Vec<(String, String, String)>,
    pub(crate) has_unresolved_dynamic_import: bool,
}

fn first_diagnostic_line_start(text: &str, diagnostics: &[oxc::diagnostics::OxcDiagnostic]) -> Option<usize> {
    let offset = diagnostics.iter().filter_map(|diag| diag.labels.first().map(|label| label.offset())).min()?;
    let clamped = (offset as usize).min(text.len());
    let mut safe = clamped;
    while safe > 0 && !text.is_char_boundary(safe) {
        safe -= 1;
    }
    let line_start = text[..safe].rfind('\n').map_or(0, |at| at + 1);
    (line_start > 0).then_some(line_start)
}

fn parse_and_scan_legacy_threejs(
    file: &SourceFile,
    external_strings: &FxHashMap<String, Vec<String>>,
) -> LegacyThreeJsScan {
    let run_kind = |kind: SourceType| -> (bool, usize, LegacyThreeJsScan) {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &file.text, kind).parse();
        let diag_count = parsed.diagnostics.len();
        if !parsed.diagnostics.is_empty()
            && parsed.program.body.is_empty()
            && let Some(prefix_end) = first_diagnostic_line_start(&file.text, &parsed.diagnostics)
        {
            let prefix_alloc = Allocator::default();
            let prefix_parsed = Parser::new(&prefix_alloc, &file.text[..prefix_end], kind).parse();
            if !prefix_parsed.program.body.is_empty() {
                let mut scan = LegacyThreeJs::new(&prefix_parsed.program, external_strings);
                scan.visit_program(&prefix_parsed.program);
                return (false, diag_count, scan.into_result(file));
            }
        }
        let empty = parsed.program.body.is_empty() && !file.text.trim().is_empty();
        let mut scan = LegacyThreeJs::new(&parsed.program, external_strings);
        scan.visit_program(&parsed.program);
        (empty, diag_count, scan.into_result(file))
    };

    let (primary_empty, primary_diags, primary_result) = run_kind(file.kind);
    if !primary_empty && primary_diags == 0 {
        return primary_result;
    }
    let fallback_kind = if file.kind.is_javascript() && !file.kind.is_jsx() {
        Some(file.kind.with_jsx(true))
    } else if file.kind.is_typescript() && !file.kind.is_jsx() {
        Some(SourceType::tsx())
    } else {
        None
    };
    if let Some(kind) = fallback_kind {
        let (fallback_empty, fallback_diags, fallback_result) = run_kind(kind);
        if (!fallback_empty && primary_empty) || fallback_diags < primary_diags {
            return fallback_result;
        }
    }
    primary_result
}

pub(crate) fn scan_legacy_threejs(file: &SourceFile) -> LegacyThreeJsScan {
    parse_and_scan_legacy_threejs(file, &FxHashMap::default())
}

pub(crate) fn scan_legacy_threejs_with_imports(
    file: &SourceFile,
    external_strings: &FxHashMap<String, Vec<String>>,
) -> LegacyThreeJsScan {
    parse_and_scan_legacy_threejs(file, external_strings)
}

pub(crate) fn scan_legacy_threejs_bundle(text: &str) -> LegacyThreeJsScan {
    let file = SourceFile { name: "bundle.mjs".to_owned(), text: text.to_owned(), kind: SourceType::mjs() };
    scan_legacy_threejs(&file)
}

pub(crate) fn legacy_threejs_bundle_error(detail: &str) -> String {
    legacy_threejs_message(detail, None)
}

pub(crate) fn map_unresolved_threejs_bundle_error(raw: &str) -> Option<String> {
    let looks_unresolved = raw.contains("[UNRESOLVED_IMPORT]")
        || raw.contains("UnresolvedImport")
        || raw.contains("Could not resolve")
        || raw.contains("Cannot find module")
        || raw.contains("Can't resolve")
        || raw.contains("Unable to resolve")
        || raw.contains("Module not found")
        || raw.contains("unresolved import");
    if !looks_unresolved {
        return None;
    }
    let specifier = find_quoted_threejs_specifier(raw)?;
    Some(legacy_threejs_message(&format!("imports unresolved Three.js module \"{specifier}\""), None))
}

fn find_quoted_threejs_specifier(text: &str) -> Option<&str> {
    for (idx, quote) in text.match_indices(['"', '\'', '`']) {
        let rest = &text[idx + quote.len()..];
        let Some(end) = rest.find(quote) else {
            continue;
        };
        let candidate = &rest[..end];
        if !candidate.contains('\n') && !candidate.chars().any(char::is_whitespace) && is_threejs_specifier(candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_threejs_specifier(specifier: &str) -> bool {
    specifier == "three" || specifier.starts_with("three/")
}

fn is_three_namespace_symbol(name: &str) -> bool {
    THREE_NAMESPACE_SYMBOLS.binary_search(&name).is_ok()
}

fn legacy_threejs_message(detail: &str, framed: Option<&str>) -> String {
    match framed {
        Some(framed) => format!(
            "{ERR_LEGACY_THREEJS_UNSUPPORTED}: {detail}; unmodified imperative Three.js scripts are not supported\n\
             {framed}\n\
             help: port to declarative <Scene3D> (supermotion-3d) with Mesh, Points3D, shaderMaterial/surfaceMaterial, and canvasTexture; see skills/supermotion/reference/porting.md"
        ),
        None => format!(
            "{ERR_LEGACY_THREEJS_UNSUPPORTED}: {detail}; unmodified imperative Three.js scripts are not supported\n\
             help: port to declarative <Scene3D> (supermotion-3d) with Mesh, Points3D, shaderMaterial/surfaceMaterial, and canvasTexture; see skills/supermotion/reference/porting.md"
        ),
    }
}

const MAX_STRING_VALUES: usize = 16;

fn push_unique_strings(out: &mut Vec<String>, values: impl IntoIterator<Item = String>) -> bool {
    let mut changed = false;
    for value in values {
        if out.len() >= MAX_STRING_VALUES {
            break;
        }
        if !out.contains(&value) {
            out.push(value);
            changed = true;
        }
    }
    changed
}

fn unwrap_ts_and_parens<'a>(mut expr: &'a Expression<'a>) -> &'a Expression<'a> {
    loop {
        match expr {
            Expression::ParenthesizedExpression(p) => expr = &p.expression,
            Expression::TSAsExpression(e) => expr = &e.expression,
            Expression::TSSatisfiesExpression(e) => expr = &e.expression,
            Expression::TSNonNullExpression(e) => expr = &e.expression,
            Expression::TSTypeAssertion(e) => expr = &e.expression,
            _ => return expr,
        }
    }
}

fn possible_string_values(expr: &Expression<'_>, bindings: &FxHashMap<String, Vec<String>>) -> Vec<String> {
    match unwrap_ts_and_parens(expr) {
        Expression::StringLiteral(literal) => vec![literal.value.as_str().to_owned()],
        Expression::Identifier(id) => bindings.get(id.name.as_str()).cloned().unwrap_or_default(),
        Expression::ConditionalExpression(cond) => {
            let mut out = Vec::new();
            push_unique_strings(&mut out, possible_string_values(&cond.consequent, bindings));
            push_unique_strings(&mut out, possible_string_values(&cond.alternate, bindings));
            out
        }
        Expression::LogicalExpression(logical) => {
            let mut out = Vec::new();
            push_unique_strings(&mut out, possible_string_values(&logical.left, bindings));
            push_unique_strings(&mut out, possible_string_values(&logical.right, bindings));
            out
        }
        Expression::TemplateLiteral(template) => {
            if template.quasis.len() != template.expressions.len() + 1 {
                return Vec::new();
            }
            let mut acc = vec![String::new()];
            for (index, quasi) in template.quasis.iter().enumerate() {
                let value = &quasi.value;
                let part = value.cooked.as_ref().map_or(value.raw.as_str(), |cooked| cooked.as_str());
                for item in &mut acc {
                    item.push_str(part);
                }
                if let Some(sub) = template.expressions.get(index) {
                    let sub_vals = possible_string_values(sub, bindings);
                    if sub_vals.is_empty() {
                        return Vec::new();
                    }
                    let mut next = Vec::new();
                    for prefix in &acc {
                        for suffix in &sub_vals {
                            if next.len() >= MAX_STRING_VALUES {
                                break;
                            }
                            let mut combined = String::with_capacity(prefix.len() + suffix.len());
                            combined.push_str(prefix);
                            combined.push_str(suffix);
                            if !next.contains(&combined) {
                                next.push(combined);
                            }
                        }
                    }
                    acc = next;
                }
            }
            acc
        }
        Expression::BinaryExpression(bin) if bin.operator == BinaryOperator::Addition => {
            let lefts = possible_string_values(&bin.left, bindings);
            let rights = possible_string_values(&bin.right, bindings);
            if lefts.is_empty() || rights.is_empty() {
                return Vec::new();
            }
            let mut out = Vec::new();
            for left in &lefts {
                for right in &rights {
                    if out.len() >= MAX_STRING_VALUES {
                        return out;
                    }
                    let mut combined = String::with_capacity(left.len() + right.len());
                    combined.push_str(left);
                    combined.push_str(right);
                    if !out.contains(&combined) {
                        out.push(combined);
                    }
                }
            }
            out
        }
        Expression::ArrayExpression(arr) => {
            let mut out = Vec::new();
            for el in &arr.elements {
                if let Some(el_expr) = el.as_expression() {
                    push_unique_strings(&mut out, possible_string_values(el_expr, bindings));
                }
            }
            out
        }
        Expression::ComputedMemberExpression(member) => possible_string_values(&member.object, bindings),
        _ => Vec::new(),
    }
}

fn exact_string_expr(expr: &Expression<'_>, bindings: &FxHashMap<String, Vec<String>>) -> Option<String> {
    let values = possible_string_values(expr, bindings);
    if values.len() == 1 { values.into_iter().next() } else { None }
}

struct StringBindingPass<'c> {
    resolved: &'c mut FxHashMap<String, Vec<String>>,
    changed: bool,
}

impl<'a> Visit<'a> for StringBindingPass<'_> {
    fn visit_variable_declaration(&mut self, decl: &VariableDeclaration<'a>) {
        for declarator in &decl.declarations {
            if let Some(id) = declarator.id.get_binding_identifier()
                && let Some(init) = &declarator.init
            {
                let values = possible_string_values(init, self.resolved);
                if !values.is_empty() {
                    let entry = self.resolved.entry(id.name.to_string()).or_default();
                    if push_unique_strings(entry, values) {
                        self.changed = true;
                    }
                }
            }
        }
        walk::walk_variable_declaration(self, decl);
    }

    fn visit_assignment_expression(&mut self, assign: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &assign.left {
            let values = possible_string_values(&assign.right, self.resolved);
            if !values.is_empty() {
                let entry = self.resolved.entry(id.name.to_string()).or_default();
                if push_unique_strings(entry, values) {
                    self.changed = true;
                }
            }
        }
        walk::walk_assignment_expression(self, assign);
    }
}

fn collect_string_bindings(
    program: &Program<'_>,
    external: &FxHashMap<String, Vec<String>>,
) -> FxHashMap<String, Vec<String>> {
    let mut resolved = external.clone();
    for _ in 0..4 {
        let mut pass = StringBindingPass { resolved: &mut resolved, changed: false };
        pass.visit_program(program);
        if !pass.changed {
            break;
        }
    }
    resolved
}

fn collect_exported_strings(
    program: &Program<'_>,
    bindings: &FxHashMap<String, Vec<String>>,
) -> FxHashMap<String, Vec<String>> {
    let mut exported = FxHashMap::default();
    for statement in &program.body {
        match statement {
            Statement::ExportDeclaration(export) => {
                if let Declaration::VariableDeclaration(vars) = &export.declaration {
                    for declarator in &vars.declarations {
                        if let Some(id) = declarator.id.get_binding_identifier()
                            && let Some(values) = bindings.get(id.name.as_str())
                        {
                            exported.insert(id.name.to_string(), values.clone());
                        }
                    }
                }
            }
            Statement::ExportNamedDeclaration(export) => {
                for spec in &export.specifiers {
                    let local = export_name(&spec.local);
                    if let Some(values) = bindings.get(local) {
                        exported.insert(export_name(&spec.exported).to_owned(), values.clone());
                    }
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                if let Some(expr) = export.declaration.as_expression() {
                    let values = possible_string_values(expr, bindings);
                    if !values.is_empty() {
                        exported.insert("default".to_owned(), values);
                    }
                }
            }
            _ => {}
        }
    }
    exported
}

fn is_global_object(expr: &Expression<'_>) -> bool {
    matches!(expr, Expression::Identifier(id) if matches!(id.name.as_str(), "window" | "globalThis" | "self"))
}

fn is_raw_three_namespace(expr: &Expression<'_>) -> bool {
    match expr {
        Expression::Identifier(id) => id.name == "THREE",
        Expression::StaticMemberExpression(member) => {
            member.property.name == "THREE" && is_global_object(&member.object)
        }
        _ => false,
    }
}

fn is_require_callee(expr: &Expression<'_>) -> bool {
    match expr {
        Expression::Identifier(id) => id.name == "require",
        Expression::StaticMemberExpression(member) => {
            member.property.name == "require" && is_global_object(&member.object)
        }
        _ => false,
    }
}

fn is_threejs_loader_expr(expr: &Expression<'_>, bindings: &FxHashMap<String, Vec<String>>) -> bool {
    match unwrap_ts_and_parens(expr) {
        Expression::CallExpression(call) if is_require_callee(&call.callee) => call
            .arguments
            .first()
            .and_then(|arg| arg.as_expression())
            .is_some_and(|arg| possible_string_values(arg, bindings).iter().any(|s| is_threejs_specifier(s))),
        Expression::ImportExpression(import) => {
            possible_string_values(&import.source, bindings).iter().any(|s| is_threejs_specifier(s))
        }
        Expression::AwaitExpression(await_expr) => is_threejs_loader_expr(&await_expr.argument, bindings),
        _ => false,
    }
}

fn record_declaration_names(
    declaration: &Declaration<'_>,
    bindings: &FxHashMap<String, Vec<String>>,
    names: &mut FxHashSet<String>,
) {
    match declaration {
        Declaration::FunctionDeclaration(function) => {
            if let Some(id) = &function.id {
                names.insert(id.name.to_string());
            }
        }
        Declaration::ClassDeclaration(class) => {
            if let Some(id) = &class.id {
                names.insert(id.name.to_string());
            }
        }
        Declaration::TSTypeAliasDeclaration(alias) => {
            names.insert(alias.id.name.to_string());
        }
        Declaration::TSInterfaceDeclaration(interface) => {
            names.insert(interface.id.name.to_string());
        }
        Declaration::VariableDeclaration(variables) => {
            for declarator in &variables.declarations {
                let from_three = declarator
                    .init
                    .as_ref()
                    .is_some_and(|init| is_raw_three_namespace(init) || is_threejs_loader_expr(init, bindings));
                if !from_three {
                    for ident in declarator.id.get_binding_identifiers() {
                        names.insert(ident.name.to_string());
                    }
                }
            }
        }
        _ => {}
    }
}

fn collect_local_declarations(program: &Program<'_>, bindings: &FxHashMap<String, Vec<String>>) -> FxHashSet<String> {
    let mut names = FxHashSet::default();
    for statement in &program.body {
        match statement {
            Statement::ImportDeclaration(import) => {
                if !is_threejs_specifier(import.source.value.as_str()) {
                    for specifier in import.specifiers.iter().flatten() {
                        names.insert(specifier.local().name.to_string());
                    }
                }
            }
            _ => {
                let declaration = match statement {
                    Statement::ExportDeclaration(export) => Some(&export.declaration),
                    other => other.as_declaration(),
                };
                if let Some(declaration) = declaration {
                    record_declaration_names(declaration, bindings, &mut names);
                }
            }
        }
    }
    names
}

struct LegacyThreeJs {
    scopes: Vec<FxHashSet<String>>,
    string_bindings: FxHashMap<String, Vec<String>>,
    exported_strings: FxHashMap<String, Vec<String>>,
    imported_bindings: Vec<(String, String, String)>,
    skip_ident_spans: FxHashSet<Span>,
    specifiers: Vec<String>,
    findings: Vec<(String, Span)>,
    paired_candidates: Vec<(String, Span)>,
    has_three_import: bool,
    has_three_namespace: bool,
    has_unresolved_dynamic_import: bool,
}

impl LegacyThreeJs {
    fn new(program: &Program<'_>, external_strings: &FxHashMap<String, Vec<String>>) -> Self {
        let string_bindings = collect_string_bindings(program, external_strings);
        let exported_strings = collect_exported_strings(program, &string_bindings);
        let top_decls = collect_local_declarations(program, &string_bindings);
        Self {
            scopes: vec![top_decls],
            string_bindings,
            exported_strings,
            imported_bindings: Vec::new(),
            skip_ident_spans: FxHashSet::default(),
            specifiers: Vec::new(),
            findings: Vec::new(),
            paired_candidates: Vec::new(),
            has_three_import: false,
            has_three_namespace: false,
            has_unresolved_dynamic_import: false,
        }
    }

    fn is_locally_declared(&self, name: &str) -> bool {
        self.scopes.iter().rev().any(|scope| scope.contains(name))
    }

    fn is_three_namespace(&self, expr: &Expression<'_>) -> bool {
        match expr {
            Expression::Identifier(id) => id.name == "THREE" && !self.is_locally_declared("THREE"),
            Expression::StaticMemberExpression(member) => {
                member.property.name == "THREE" && is_global_object(&member.object)
            }
            _ => false,
        }
    }

    fn push_params_scope(&mut self, params: &FormalParameters<'_>) {
        let mut scope = FxHashSet::default();
        for item in &params.items {
            for ident in item.pattern.get_binding_identifiers() {
                scope.insert(ident.name.to_string());
            }
        }
        if let Some(rest) = &params.rest {
            for ident in rest.rest.argument.get_binding_identifiers() {
                scope.insert(ident.name.to_string());
            }
        }
        self.scopes.push(scope);
    }

    fn into_result(mut self, file: &SourceFile) -> LegacyThreeJsScan {
        if self.has_three_namespace || self.has_three_import {
            self.findings.extend(self.paired_candidates);
        }
        self.findings.sort_by_key(|(_, span)| (span.start, span.end));
        self.findings.dedup_by_key(|(_, span)| (span.start, span.end));
        let error = (!self.findings.is_empty()).then(|| {
            let detail = self.findings.iter().map(|(reason, _)| reason.as_str()).collect::<Vec<_>>().join("; ");
            let framed = self.findings.iter().map(|(_, span)| file.framed(*span)).collect::<Vec<_>>().join("\n");
            legacy_threejs_message(&detail, Some(&framed))
        });
        LegacyThreeJsScan {
            error,
            specifiers: self.specifiers,
            exported_strings: self.exported_strings,
            imported_bindings: self.imported_bindings,
            has_unresolved_dynamic_import: self.has_unresolved_dynamic_import,
        }
    }
}

impl<'a> Visit<'a> for LegacyThreeJs {
    fn visit_function(&mut self, func: &Function<'a>, flags: ScopeFlags) {
        self.push_params_scope(&func.params);
        if let Some(id) = &func.id
            && let Some(scope) = self.scopes.last_mut()
        {
            scope.insert(id.name.to_string());
        }
        walk::walk_function(self, func, flags);
        self.scopes.pop();
    }

    fn visit_arrow_function_expression(&mut self, arrow: &oxc::ast::ast::ArrowFunctionExpression<'a>) {
        self.push_params_scope(&arrow.params);
        walk::walk_arrow_function_expression(self, arrow);
        self.scopes.pop();
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        let mut scope = FxHashSet::default();
        for statement in &block.body {
            if let Some(decl) = statement.as_declaration() {
                record_declaration_names(decl, &self.string_bindings, &mut scope);
            }
        }
        self.scopes.push(scope);
        walk::walk_block_statement(self, block);
        self.scopes.pop();
    }

    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        let spec = import.source.value.as_str();
        self.specifiers.push(spec.to_owned());
        if is_threejs_specifier(spec) {
            self.has_three_import = true;
            self.findings.push((format!("imports \"{spec}\""), import.source.span));
            return;
        }
        for specifier in import.specifiers.iter().flatten() {
            match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(named) => {
                    self.imported_bindings.push((
                        named.local.name.to_string(),
                        spec.to_owned(),
                        export_name(&named.imported).to_owned(),
                    ));
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => {
                    self.imported_bindings.push((
                        default.local.name.to_string(),
                        spec.to_owned(),
                        "default".to_owned(),
                    ));
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => {}
            }
        }
    }

    fn visit_export_from_declaration(&mut self, export: &ExportFromDeclaration<'a>) {
        let spec = export.source.value.as_str();
        self.specifiers.push(spec.to_owned());
        if is_threejs_specifier(spec) {
            self.has_three_import = true;
            self.findings.push((format!("re-exports from \"{spec}\""), export.source.span));
        }
    }

    fn visit_export_all_declaration(&mut self, export: &ExportAllDeclaration<'a>) {
        let spec = export.source.value.as_str();
        self.specifiers.push(spec.to_owned());
        if is_threejs_specifier(spec) {
            self.has_three_import = true;
            self.findings.push((format!("re-exports from \"{spec}\""), export.source.span));
        }
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        let possible = possible_string_values(&import.source, &self.string_bindings);
        if let Some(three_spec) = possible.iter().find(|spec| is_threejs_specifier(spec)) {
            self.has_three_import = true;
            self.findings.push((format!("dynamically imports \"{three_spec}\""), import.span));
        } else if possible.is_empty() {
            self.has_unresolved_dynamic_import = true;
        }
        if let Some(spec) = exact_string_expr(&import.source, &self.string_bindings) {
            self.specifiers.push(spec);
        }
        walk::walk_import_expression(self, import);
    }

    fn visit_ts_external_module_reference(&mut self, reference: &TSExternalModuleReference<'a>) {
        let spec = reference.expression.value.as_str();
        self.specifiers.push(spec.to_owned());
        if is_threejs_specifier(spec) {
            self.has_three_import = true;
            self.findings.push((format!("imports \"{spec}\""), reference.span));
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if is_require_callee(&call.callee)
            && !self.is_locally_declared("require")
            && let Some(arg) = call.arguments.first().and_then(|arg| arg.as_expression())
        {
            let possible = possible_string_values(arg, &self.string_bindings);
            if let Some(three_spec) = possible.iter().find(|spec| is_threejs_specifier(spec)) {
                self.has_three_import = true;
                self.findings.push((format!("requires \"{three_spec}\""), call.span));
            } else if possible.is_empty() {
                self.has_unresolved_dynamic_import = true;
            }
            if let Some(spec) = exact_string_expr(arg, &self.string_bindings) {
                self.specifiers.push(spec);
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if declarator.init.as_ref().is_some_and(|init| self.is_three_namespace(init)) {
            self.has_three_namespace = true;
            if let BindingPattern::ObjectPattern(pattern) = &declarator.id {
                for property in &pattern.properties {
                    if let Some(name) = property.key.static_name()
                        && is_three_namespace_symbol(&name)
                    {
                        self.findings.push((
                            format!("destructures imperative Three.js symbol `{name}` from `THREE`"),
                            property.span,
                        ));
                    }
                }
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if self.is_three_namespace(&member.object) {
            self.has_three_namespace = true;
            let prop = member.property.name.as_str();
            if is_three_namespace_symbol(prop) {
                self.findings.push((format!("uses imperative Three.js symbol `THREE.{prop}`"), member.span));
            }
        } else if is_global_object(&member.object)
            && matches!(member.property.name.as_str(), "WebGLRenderer" | "EffectComposer" | "OrbitControls")
        {
            self.findings.push((format!("uses imperative Three.js symbol `{}`", member.property.name), member.span));
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_new_expression(&mut self, new_expr: &NewExpression<'a>) {
        if let Expression::Identifier(id) = &new_expr.callee
            && !self.is_locally_declared(id.name.as_str())
        {
            match id.name.as_str() {
                "WebGLRenderer" | "EffectComposer" | "OrbitControls" => {
                    self.findings.push((format!("uses imperative Three.js `new {}(...)`", id.name), new_expr.span));
                    self.skip_ident_spans.insert(id.span);
                }
                "PerspectiveCamera" | "Mesh" | "Scene" => {
                    self.paired_candidates
                        .push((format!("uses imperative Three.js `new {}(...)`", id.name), new_expr.span));
                    self.skip_ident_spans.insert(id.span);
                }
                _ => {}
            }
        }
        walk::walk_new_expression(self, new_expr);
    }

    fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement<'a>) {
        match &element.name {
            JSXElementName::IdentifierReference(id) => {
                self.skip_ident_spans.insert(id.span);
            }
            JSXElementName::MemberExpression(member) => {
                if let JSXMemberExpressionObject::IdentifierReference(obj) = &member.object
                    && obj.name == "THREE"
                    && !self.is_locally_declared("THREE")
                    && is_three_namespace_symbol(member.property.name.as_str())
                {
                    self.has_three_namespace = true;
                    self.findings.push((
                        format!("uses imperative Three.js symbol `THREE.{}`", member.property.name),
                        member.span,
                    ));
                }
            }
            _ => {}
        }
        walk::walk_jsx_opening_element(self, element);
    }

    fn visit_jsx_closing_element(&mut self, element: &JSXClosingElement<'a>) {
        if let JSXElementName::IdentifierReference(id) = &element.name {
            self.skip_ident_spans.insert(id.span);
        }
        walk::walk_jsx_closing_element(self, element);
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        if matches!(id.name.as_str(), "EffectComposer" | "OrbitControls")
            && !self.skip_ident_spans.contains(&id.span)
            && !self.is_locally_declared(id.name.as_str())
        {
            self.findings.push((format!("uses imperative Three.js symbol `{}`", id.name), id.span));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str) -> SourceFile {
        SourceFile { name: "video.tsx".to_owned(), text: text.to_owned(), kind: SourceType::tsx() }
    }

    #[test]
    fn a_style_site_prefers_a_style_attribute_over_an_object_of_the_same_key() {
        let source = "const data = { colr: 1 };\nconst a = <View style={{ colr: \"red\" }} />;\n";
        let sites = style_sites(&[file(source)], "colr", None);
        assert_eq!(sites, [StyleSite { location: "video.tsx:2:26".to_owned(), value: "\"red\"".to_owned() }]);
    }

    #[test]
    fn a_style_site_outside_a_style_attribute_is_found_by_key_and_value() {
        let source = "const base = { fontSize: 40 };\nconst big = { fontSize: wide ? \"40px\" : 20 };\n";
        let sites = style_sites(&[file(source)], "fontSize", Some("40px"));
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].location, "video.tsx:2:15");
    }

    #[test]
    fn a_frame_marks_the_span_under_its_line() {
        let file = file("one\n  two three\n");
        let framed = file.framed(Span::new(10, 15));
        assert_eq!(framed, "  at video.tsx:2:7\n 2 |   two three\n   |       ^^^^^");
    }

    #[test]
    fn canvas_compat_warns_on_filter_letter_spacing_and_canvas_draw_image() {
        let source = r#"
ctx.filter = "blur(4px)";
renderCtx.letterSpacing = "2px";
ctx.drawImage(offscreen, 0, 0);
ctx.drawImage(srcCanvas, 0, 0);
ctx.drawImage(new OffscreenCanvas(10, 10), 0, 0);
ctx.drawImage("hero.png", 0, 0);
img.filter = "none";
"#;
        let warnings = canvas_compat_warnings(source, Path::new("video.tsx"));
        assert_eq!(warnings.len(), 5, "{warnings:?}");
        assert!(warnings[0].contains(".filter"));
        assert!(warnings[1].contains(".letterSpacing"));
        assert!(warnings[2].contains(".drawImage"));
        assert!(warnings[3].contains(".drawImage"));
        assert!(warnings[4].contains(".drawImage"));
    }

    #[test]
    fn legacy_threejs_rejects_module_specifiers_and_runtime_symbols() {
        let samples = [
            r#"import "three";"#,
            r#"import * as THREE from "three";"#,
            r#"import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";"#,
            r#"export { Scene } from "three";"#,
            r#"export * from "three/addons/postprocessing/EffectComposer.js";"#,
            r#"const mod = await import("three");"#,
            r#"const three = require("three");"#,
            r#"const controls = require("three/examples/jsm/controls/OrbitControls");"#,
            r#"const renderer = new THREE.WebGLRenderer({ antialias: true });"#,
            r#"const renderer = new WebGLRenderer();"#,
            r#"const scene = new THREE.Scene();"#,
            r#"const composer = new EffectComposer(renderer);"#,
            r#"const controls = new OrbitControls(camera, dom);"#,
            r#"const cam = new THREE.PerspectiveCamera(45, 16 / 9, 0.1, 100);"#,
            r#"const mesh = new THREE.Mesh();"#,
            r#"const cam = new PerspectiveCamera(45, 1, 0.1, 10); const s = new THREE.Scene();"#,
            r#"const { Mesh, PerspectiveCamera } = THREE;"#,
        ];
        for source in samples {
            let scan = scan_legacy_threejs(&file(source));
            let err = scan.error.unwrap_or_else(|| panic!("expected rejection for: {source}"));
            assert!(err.contains(ERR_LEGACY_THREEJS_UNSUPPORTED), "{source}: {err}");
            assert!(err.contains("<Scene3D>"), "{source}: {err}");
            assert!(err.contains("supermotion-3d"), "{source}: {err}");
            assert!(err.contains("skills/supermotion/reference/porting.md"), "{source}: {err}");
        }
    }

    #[test]
    fn legacy_threejs_preserves_declarative_scene3d_and_non_three_symbols() {
        let declarative = r#"
import { mount } from "nsh";
import {
  Composition,
  Scene3D,
  Mesh,
  Points3D,
  Sdf3D,
  shaderMaterial,
  surfaceMaterial,
  canvasTexture,
  canvasCompat,
  usePixels,
} from "supermotion";
import { helper } from "./three";

const THREE = [{ id: "a" }, { id: "b" }];
const mapped = THREE.map((item) => item.id);
const mat = shaderMaterial({ wgsl: "fn shade() -> vec4f { return vec4f(1.0); }" });
const surf = surfaceMaterial({ wgsl: "fn shade() -> vec4f { return vec4f(1.0); }" });
const tex = canvasTexture("proc", 64, 64, (cx) => { canvasCompat(cx); });

function EffectComposer(props: { children?: unknown }) {
  return <Scene3D width={100} height={100} camera={{ position: [0, 0, 5], target: [0, 0, 0] }}><Mesh geometry="box" material={mat} /><Points3D points={[[0,0,0]]} /></Scene3D>;
}

mount(() => <Composition id="c" width={100} height={100} fps={30} durationInFrames={1} component={() => <EffectComposer />} />);
"#;
        let scan = scan_legacy_threejs(&file(declarative));
        assert!(scan.error.is_none(), "unexpected error: {:?}", scan.error);
        assert!(scan.specifiers.contains(&"./three".to_owned()));
        assert!(scan.specifiers.contains(&"supermotion".to_owned()));
    }

    #[test]
    fn unresolved_threejs_bundler_error_maps_to_legacy_error_code() {
        let raw = r#"[UNRESOLVED_IMPORT] "three/examples/jsm/postprocessing/EffectComposer.js" is imported by "video.tsx", but could not be resolved"#;
        let mapped = map_unresolved_threejs_bundle_error(raw).expect("maps unresolved three import");
        assert!(mapped.contains(ERR_LEGACY_THREEJS_UNSUPPORTED), "{mapped}");
        assert!(mapped.contains("skills/supermotion/reference/porting.md"), "{mapped}");

        let local_raw = r#"[UNRESOLVED_IMPORT] "./three" is imported by "video.tsx", but could not be resolved"#;
        assert!(map_unresolved_threejs_bundle_error(local_raw).is_none());
    }

    #[test]
    fn legacy_threejs_respects_local_decls_in_new_expressions_and_three_namespace() {
        let local_classes = r#"
class WebGLRenderer {}
class OrbitControls {}
class EffectComposer {}
const THREE = { Scene: class MyScene {}, Mesh: () => null, PerspectiveCamera: 1 };
const r = new WebGLRenderer();
const c = new OrbitControls();
const e = new EffectComposer();
const s = new THREE.Scene();
const { Mesh } = THREE;
const jsx = <THREE.Mesh />;
export { r, c, e, s, Mesh, jsx };
"#;
        let scan = scan_legacy_threejs(&file(local_classes));
        assert!(scan.error.is_none(), "local declarations must not trigger false positive: {:?}", scan.error);

        let scoped = r#"
export function run(WebGLRenderer: new () => unknown, THREE: { Scene: new () => unknown }) {
  return [new WebGLRenderer(), new THREE.Scene()];
}
"#;
        let scan = scan_legacy_threejs(&file(scoped));
        assert!(scan.error.is_none(), "parameter shadowing must not trigger false positive: {:?}", scan.error);

        let global_three = r#"
const THREE = { Scene: 1 };
const real = new globalThis.THREE.Scene();
export { THREE, real };
"#;
        let scan = scan_legacy_threejs(&file(global_three));
        assert!(scan.error.is_some(), "explicit globalThis.THREE must still be rejected");
    }

    #[test]
    fn legacy_threejs_handles_parse_diagnostics_and_branching_dynamic_imports() {
        let broken_with_three = SourceFile {
            name: "broken.tsx".to_owned(),
            text: "import * as THREE from \"three\";\nconst x = ;\n".to_owned(),
            kind: SourceType::tsx(),
        };
        let scan = scan_legacy_threejs(&broken_with_three);
        assert!(
            scan.error.as_deref().is_some_and(|e| e.contains(ERR_LEGACY_THREEJS_UNSUPPORTED)),
            "parse diagnostics must not bypass legacy Three.js rejection: {:?}",
            scan.error
        );

        let conditional = r#"
export async function load(flag: boolean) {
  const pkg = flag ? "three" : "./ok";
  return import(pkg);
}
"#;
        let scan = scan_legacy_threejs(&file(conditional));
        assert!(scan.error.is_some(), "conditional three import must be rejected");

        let unrelated = r#"
const word = "three";
export async function load(plugin: string) {
  void word;
  return import(plugin);
}
"#;
        let scan = scan_legacy_threejs(&file(unrelated));
        assert!(scan.error.is_none(), "unrelated string literal \"three\" + import(plugin) must not reject");
    }
}
