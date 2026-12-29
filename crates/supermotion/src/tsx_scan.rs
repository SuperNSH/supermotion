use std::path::{Path, PathBuf};

use nsh_core::js::host::style_patch_prop;
use oxc::{
    allocator::Allocator,
    ast::ast::{
        AssignmentExpression, AssignmentTarget, CallExpression, Declaration, ExportAllDeclaration,
        ExportFromDeclaration, Expression, IdentifierReference, ImportDeclaration, ImportDeclarationSpecifier,
        ImportExpression, JSXAttribute, JSXAttributeItem, JSXAttributeName, JSXElementName, JSXMemberExpressionObject,
        JSXOpeningElement, ModuleExportName, ObjectProperty, Program, Statement, TSExternalModuleReference,
    },
    ast_visit::{Visit, walk},
    parser::Parser,
    span::{GetSpan, SourceType, Span},
    syntax::module_record::ExportExportName,
};
use rustc_hash::FxHashSet;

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
}
