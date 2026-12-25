use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::OnceLock,
};

use oxc::{
    allocator::Allocator,
    ast::ast::{
        ArrowFunctionExpression, BindingPattern, Declaration, Expression, FormalParameters, Function,
        ImportDeclarationSpecifier, ObjectExpression, ObjectPropertyKind, Program, Statement, TSInterfaceDeclaration,
        TSLiteral, TSSignature, TSType, TSTypeAliasDeclaration, TSTypeAnnotation, TSTypeName, TSTypeOperatorOperator,
        TSTypeParameterDeclaration,
    },
    parser::Parser,
    span::{GetSpan, SourceType, Span},
};

use crate::tsx_scan::export_name;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    Scalar,
    Open,
    Object(Keys),
}

pub type Keys = BTreeMap<String, Prop>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prop {
    pub type_text: String,
    pub shape: Shape,
}

pub fn components() -> &'static BTreeMap<String, Shape> {
    static TABLE: OnceLock<BTreeMap<String, Shape>> = OnceLock::new();
    TABLE.get_or_init(|| read(crate::bundle::TSX_FILES))
}

pub(crate) fn signatures() -> &'static BTreeMap<String, Vec<String>> {
    static SIGNATURES: OnceLock<BTreeMap<String, Vec<String>>> = OnceLock::new();
    SIGNATURES.get_or_init(|| {
        with_index(crate::bundle::TSX_FILES, |table, index| {
            let exported = table.exported(index, &mut BTreeSet::new());
            exported.iter().flat_map(|name| table.signatures(index, name)).collect()
        })
    })
}

pub(crate) fn values() -> &'static BTreeSet<String> {
    static VALUES: OnceLock<BTreeSet<String>> = OnceLock::new();
    VALUES.get_or_init(|| {
        with_index(crate::bundle::TSX_FILES, |table, index| {
            let exported = table.exported(index, &mut BTreeSet::new());
            let is_value = |name: &String| {
                let origin = table.origin(index, name, 0);
                origin.is_some_and(|(module, local)| table.modules[module].values.contains_key(local))
            };
            exported.into_iter().filter(is_value).collect()
        })
    })
}

fn with_index<T: Default>(files: &[(&str, &str)], ask: impl FnOnce(&Table<'_, '_>, usize) -> T) -> T {
    let allocator = Allocator::default();
    let programs: Vec<Program<'_>> = files
        .iter()
        .map(|(name, source)| {
            let kind = SourceType::from_path(name).unwrap_or_else(|_| SourceType::tsx());
            Parser::new(&allocator, source, kind).parse().program
        })
        .collect();
    let modules = files.iter().zip(&programs).map(|((_, source), program)| Module::new(files, source, program));
    let table = Table { modules: modules.collect() };
    module_of(files, "./index").map_or_else(T::default, |index| ask(&table, index))
}

fn read(files: &[(&str, &str)]) -> BTreeMap<String, Shape> {
    with_index(files, |table, index| {
        let mut found = BTreeMap::new();
        for name in table.exported(index, &mut BTreeSet::new()) {
            let component = name.starts_with(|first: char| first.is_ascii_uppercase())
                && name.contains(|any: char| any.is_ascii_lowercase());
            if component && let Some(shape) = table.props(index, &name) {
                found.insert(name, shape);
            }
        }
        found
    })
}

fn module_of(files: &[(&str, &str)], specifier: &str) -> Option<usize> {
    let stem = specifier.strip_prefix("./")?;
    files.iter().position(|(name, _)| name.rsplit_once('.').is_some_and(|(found, _)| found == stem))
}

enum TypeDecl<'p, 'a> {
    Alias(&'p TSTypeAliasDeclaration<'a>),
    Interface(&'p TSInterfaceDeclaration<'a>),
}

#[derive(Clone, Copy)]
struct Signature<'p, 'a> {
    params: &'p FormalParameters<'a>,
    returns: Option<&'p TSTypeAnnotation<'a>>,
    bodied: bool,
}

impl<'p, 'a> Signature<'p, 'a> {
    fn of(function: &'p Function<'a>) -> Self {
        Self { params: &function.params, returns: function.return_type.as_deref(), bodied: function.body.is_some() }
    }

    fn arrow(arrow: &'p ArrowFunctionExpression<'a>) -> Self {
        Self { params: &arrow.params, returns: arrow.return_type.as_deref(), bodied: true }
    }
}

fn unwrapped<'p, 'a>(expression: &'p Expression<'a>) -> &'p Expression<'a> {
    match expression {
        Expression::TSAsExpression(inner) => unwrapped(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => unwrapped(&inner.expression),
        Expression::ParenthesizedExpression(inner) => unwrapped(&inner.expression),
        other => other,
    }
}

enum Value<'p, 'a> {
    Functions(Vec<Signature<'p, 'a>>),
    Object(&'p ObjectExpression<'a>),
    Unreadable,
    Plain,
}

enum Export<'p> {
    Local(&'p str),
    From(Option<usize>, &'p str),
}

struct Module<'p, 'a> {
    source: &'p str,
    types: HashMap<&'p str, TypeDecl<'p, 'a>>,
    values: HashMap<&'p str, Value<'p, 'a>>,
    imports: HashMap<&'p str, (Option<usize>, &'p str)>,
    exports: BTreeMap<&'p str, Export<'p>>,
    stars: Vec<usize>,
}

impl<'p, 'a> Module<'p, 'a> {
    fn new(files: &[(&str, &str)], source: &'p str, program: &'p Program<'a>) -> Self {
        let mut module = Self {
            source,
            types: HashMap::new(),
            values: HashMap::new(),
            imports: HashMap::new(),
            exports: BTreeMap::new(),
            stars: Vec::new(),
        };
        for statement in &program.body {
            match statement {
                Statement::ImportDeclaration(import) => {
                    let from = module_of(files, import.source.value.as_str());
                    for specifier in import.specifiers.iter().flatten() {
                        if let ImportDeclarationSpecifier::ImportSpecifier(named) = specifier {
                            let imported = export_name(&named.imported);
                            module.imports.insert(named.local.name.as_str(), (from, imported));
                        }
                    }
                }
                Statement::ExportDeclaration(export) => {
                    for name in module.declare(&export.declaration) {
                        module.exports.insert(name, Export::Local(name));
                    }
                }
                Statement::ExportNamedDeclaration(export) => {
                    for specifier in &export.specifiers {
                        let local = export_name(&specifier.local);
                        module.exports.insert(export_name(&specifier.exported), Export::Local(local));
                    }
                }
                Statement::ExportFromDeclaration(export) => {
                    let from = module_of(files, export.source.value.as_str());
                    for specifier in &export.specifiers {
                        let local = export_name(&specifier.local);
                        module.exports.insert(export_name(&specifier.exported), Export::From(from, local));
                    }
                }
                Statement::ExportAllDeclaration(export) => {
                    module.stars.extend(module_of(files, export.source.value.as_str()));
                }
                Statement::VariableDeclaration(variables) => {
                    for declarator in &variables.declarations {
                        if let BindingPattern::BindingIdentifier(id) = &declarator.id {
                            module.value(id.name.as_str(), declarator.init.as_ref());
                        }
                    }
                }
                Statement::FunctionDeclaration(function) => {
                    if let Some(id) = &function.id {
                        module.function(id.name.as_str(), Signature::of(function));
                    }
                }
                Statement::TSTypeAliasDeclaration(alias) => {
                    module.types.insert(alias.id.name.as_str(), TypeDecl::Alias(alias));
                }
                Statement::TSInterfaceDeclaration(interface) => {
                    module.types.insert(interface.id.name.as_str(), TypeDecl::Interface(interface));
                }
                _ => {}
            }
        }
        module
    }

    fn declare(&mut self, declaration: &'p Declaration<'a>) -> Vec<&'p str> {
        match declaration {
            Declaration::FunctionDeclaration(function) => {
                let Some(id) = &function.id else {
                    return Vec::new();
                };
                self.function(id.name.as_str(), Signature::of(function));
                vec![id.name.as_str()]
            }
            Declaration::VariableDeclaration(variables) => variables
                .declarations
                .iter()
                .filter_map(|declarator| {
                    let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                        return None;
                    };
                    self.value(id.name.as_str(), declarator.init.as_ref());
                    Some(id.name.as_str())
                })
                .collect(),
            Declaration::TSTypeAliasDeclaration(alias) => {
                self.types.insert(alias.id.name.as_str(), TypeDecl::Alias(alias));
                vec![alias.id.name.as_str()]
            }
            Declaration::TSInterfaceDeclaration(interface) => {
                self.types.insert(interface.id.name.as_str(), TypeDecl::Interface(interface));
                vec![interface.id.name.as_str()]
            }
            _ => Vec::new(),
        }
    }

    fn function(&mut self, name: &'p str, signature: Signature<'p, 'a>) {
        if let Value::Functions(all) = self.values.entry(name).or_insert_with(|| Value::Functions(Vec::new())) {
            all.push(signature);
        }
    }

    fn value(&mut self, name: &'p str, init: Option<&'p Expression<'a>>) {
        let value = match init {
            Some(Expression::ArrowFunctionExpression(arrow)) => Value::Functions(vec![Signature::arrow(arrow)]),
            Some(Expression::FunctionExpression(function)) => Value::Functions(vec![Signature::of(function)]),
            Some(Expression::CallExpression(_) | Expression::Identifier(_)) => Value::Unreadable,
            Some(other) => match unwrapped(other) {
                Expression::ObjectExpression(object) => Value::Object(object),
                _ => Value::Plain,
            },
            None => Value::Plain,
        };
        self.values.insert(name, value);
    }
}

type Arguments = HashMap<String, Shape>;

const DEEPEST: usize = 24;

struct Scope<'s> {
    module: usize,
    arguments: &'s Arguments,
    depth: usize,
    expanding: Option<&'s Expanding<'s>>,
}

struct Expanding<'s> {
    module: usize,
    name: &'s str,
    outer: Option<&'s Expanding<'s>>,
}

impl Scope<'_> {
    fn is_expanding(&self, module: usize, name: &str) -> bool {
        std::iter::successors(self.expanding, |one| one.outer).any(|one| one.module == module && one.name == name)
    }
}

struct Table<'p, 'a> {
    modules: Vec<Module<'p, 'a>>,
}

impl<'p, 'a> Table<'p, 'a> {
    fn exported(&self, module: usize, seen: &mut BTreeSet<usize>) -> BTreeSet<String> {
        if !seen.insert(module) {
            return BTreeSet::new();
        }
        let module = &self.modules[module];
        let mut names: BTreeSet<String> = module.exports.keys().map(|name| (*name).to_owned()).collect();
        for star in &module.stars {
            names.extend(self.exported(*star, seen));
        }
        names
    }

    fn origin(&self, module: usize, name: &str, depth: usize) -> Option<(usize, &'p str)> {
        if depth > DEEPEST {
            return None;
        }
        let found = &self.modules[module];
        match found.exports.get(name) {
            Some(Export::Local(local)) => self.declaration(module, local, depth + 1),
            Some(Export::From(from, imported)) => self.origin((*from)?, imported, depth + 1),
            None => found.stars.iter().find_map(|star| self.origin(*star, name, depth + 1)),
        }
    }

    fn declaration(&self, module: usize, name: &str, depth: usize) -> Option<(usize, &'p str)> {
        let found = &self.modules[module];
        if let Some((local, _)) = found.types.get_key_value(name) {
            return Some((module, local));
        }
        if let Some((local, _)) = found.values.get_key_value(name) {
            return Some((module, local));
        }
        let (from, imported) = found.imports.get(name)?;
        self.origin((*from)?, imported, depth + 1)
    }

    fn props(&self, module: usize, name: &str) -> Option<Shape> {
        let (module, local) = self.origin(module, name, 0)?;
        match self.modules[module].values.get(local)? {
            Value::Plain | Value::Object(_) => None,
            Value::Unreadable => Some(Shape::Open),
            Value::Functions(signatures) => {
                let arguments = Arguments::new();
                let scope = Scope { module, arguments: &arguments, depth: 0, expanding: None };
                let shape = signatures.iter().fold(Shape::Scalar, |all, signature| {
                    let props = match signature.params.items.first() {
                        None => Shape::Object(Keys::new()),
                        Some(first) => first
                            .type_annotation
                            .as_ref()
                            .map_or(Shape::Open, |annotation| self.shape(&annotation.type_annotation, &scope)),
                    };
                    merge(all, props)
                });
                Some(if shape == Shape::Scalar { Shape::Open } else { shape })
            }
        }
    }

    fn signatures(&self, module: usize, name: &str) -> Vec<(String, Vec<String>)> {
        let Some((module, local)) = self.origin(module, name, 0) else {
            return Vec::new();
        };
        match self.modules[module].values.get(local) {
            Some(Value::Functions(all)) => vec![(name.to_owned(), self.spelled(module, name, all))],
            Some(Value::Object(object)) => object
                .properties
                .iter()
                .filter_map(|property| {
                    let ObjectPropertyKind::ObjectProperty(property) = property else { return None };
                    let member = format!("{name}.{}", property.key.static_name()?);
                    let written = match unwrapped(&property.value) {
                        Expression::ArrowFunctionExpression(arrow) => {
                            self.spelled(module, &member, &[Signature::arrow(arrow)])
                        }
                        Expression::FunctionExpression(function) => {
                            self.spelled(module, &member, &[Signature::of(function)])
                        }
                        Expression::Identifier(value) => {
                            let (module, local) = self.declaration(module, value.name.as_str(), 0)?;
                            let Value::Functions(all) = self.modules[module].values.get(local)? else { return None };
                            self.spelled(module, &member, all)
                        }
                        _ => return None,
                    };
                    Some((member, written))
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    fn spelled(&self, module: usize, name: &str, all: &[Signature<'p, 'a>]) -> Vec<String> {
        // why: TypeScript callers see only the overloads, never the implementation that follows them.
        let overloaded = all.iter().any(|one| !one.bodied);
        all.iter()
            .filter(|one| !(overloaded && one.bodied))
            .map(|one| {
                let params = self.source_of(one.params.span, module);
                let returns = one.returns.map(|returns| self.source_of(returns.span, module)).unwrap_or_default();
                format!("{name}{params}{returns}")
            })
            .collect()
    }

    fn shape(&self, ty: &TSType<'a>, scope: &Scope<'_>) -> Shape {
        if scope.depth > DEEPEST {
            return Shape::Open;
        }
        let scope = &Scope { depth: scope.depth + 1, ..*scope };
        match ty {
            TSType::TSTypeLiteral(literal) => self.members(&literal.members, scope),
            TSType::TSUnionType(union) => {
                union.types.iter().fold(Shape::Scalar, |all, one| merge(all, self.shape(one, scope)))
            }
            TSType::TSIntersectionType(intersection) => {
                intersection.types.iter().fold(Shape::Scalar, |all, one| merge(all, self.shape(one, scope)))
            }
            TSType::TSParenthesizedType(inner) => self.shape(&inner.type_annotation, scope),
            TSType::TSTypeOperatorType(operator) => match operator.operator {
                TSTypeOperatorOperator::Readonly => self.shape(&operator.type_annotation, scope),
                _ => Shape::Scalar,
            },
            TSType::TSTypeReference(reference) => {
                let TSTypeName::IdentifierReference(name) = &reference.type_name else {
                    return Shape::Open;
                };
                let arguments: Vec<&TSType<'a>> =
                    reference.type_arguments.iter().flat_map(|all| all.params.iter()).collect();
                self.named(name.name.as_str(), &arguments, scope)
            }
            TSType::TSStringKeyword(_)
            | TSType::TSNumberKeyword(_)
            | TSType::TSBooleanKeyword(_)
            | TSType::TSBigIntKeyword(_)
            | TSType::TSNullKeyword(_)
            | TSType::TSUndefinedKeyword(_)
            | TSType::TSVoidKeyword(_)
            | TSType::TSNeverKeyword(_)
            | TSType::TSLiteralType(_)
            | TSType::TSTemplateLiteralType(_)
            | TSType::TSFunctionType(_)
            | TSType::TSArrayType(_)
            | TSType::TSTupleType(_) => Shape::Scalar,
            _ => Shape::Open,
        }
    }

    fn written(&self, ty: &TSType<'a>, scope: &Scope<'_>) -> String {
        match ty {
            TSType::TSUnionType(union) => {
                union.types.iter().map(|one| self.written(one, scope)).collect::<Vec<_>>().join(" | ")
            }
            TSType::TSTypeReference(reference) if reference.type_arguments.is_none() => {
                self.spelled_out(&reference.type_name, scope).unwrap_or_else(|| self.source_of(ty.span(), scope.module))
            }
            _ => self.source_of(ty.span(), scope.module),
        }
    }

    fn spelled_out(&self, name: &TSTypeName<'a>, scope: &Scope<'_>) -> Option<String> {
        let TSTypeName::IdentifierReference(name) = name else { return None };
        if scope.arguments.contains_key(name.name.as_str()) || scope.depth > DEEPEST {
            return None;
        }
        let (module, local) = self.declaration(scope.module, name.name.as_str(), 0)?;
        let Some(TypeDecl::Alias(alias)) = self.modules[module].types.get(local) else { return None };
        let union = matches!(alias.type_annotation, TSType::TSUnionType(_));
        if !union || alias.type_parameters.is_some() || scope.is_expanding(module, local) {
            return None;
        }
        let expanding = &Expanding { module, name: local, outer: scope.expanding };
        let inside = Scope { module, depth: scope.depth + 1, expanding: Some(expanding), ..*scope };
        Some(self.written(&alias.type_annotation, &inside))
    }

    fn source_of(&self, span: Span, module: usize) -> String {
        let written = &self.modules[module].source[span.start as usize..span.end as usize];
        written.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn members(&self, members: &[TSSignature<'a>], scope: &Scope<'_>) -> Shape {
        let mut keys = Keys::new();
        for member in members {
            let (key, annotation) = match member {
                TSSignature::TSPropertySignature(property) => {
                    (property.key.static_name(), property.type_annotation.as_ref())
                }
                TSSignature::TSMethodSignature(method) => (method.key.static_name(), None),
                _ => return Shape::Open,
            };
            let Some(key) = key else {
                return Shape::Open;
            };
            let prop = annotation.map_or_else(
                || Prop { type_text: String::new(), shape: Shape::Open },
                |annotation| {
                    let ty = &annotation.type_annotation;
                    Prop { type_text: self.written(ty, scope), shape: self.shape(ty, scope) }
                },
            );
            keys.insert(key.into_owned(), prop);
        }
        Shape::Object(keys)
    }

    fn named(&self, name: &str, arguments: &[&TSType<'a>], scope: &Scope<'_>) -> Shape {
        if let Some(shape) = scope.arguments.get(name) {
            return shape.clone();
        }
        match (name, arguments) {
            // why: these TypeScript mapped types keep every key of their argument.
            ("Reactive3D" | "Partial" | "Required" | "Readonly", [of]) => self.shape(of, scope),
            ("Omit" | "Pick", [of, chosen]) => {
                let (Shape::Object(mut keys), Some(chosen)) = (self.shape(of, scope), self.literals(chosen, scope))
                else {
                    return Shape::Open;
                };
                keys.retain(|key, _| chosen.contains(key) == (name == "Pick"));
                Shape::Object(keys)
            }
            ("Array" | "ReadonlyArray", _) => Shape::Scalar,
            _ => self.declared(name, arguments, scope),
        }
    }

    fn declared(&self, name: &str, arguments: &[&TSType<'a>], scope: &Scope<'_>) -> Shape {
        let Some((module, local)) = self.declaration(scope.module, name, 0) else {
            return Shape::Open;
        };
        if scope.is_expanding(module, local) {
            return Shape::Open;
        }
        let expanding = &Expanding { module, name: local, outer: scope.expanding };
        match self.modules[module].types.get(local) {
            Some(TypeDecl::Alias(alias)) => {
                let bound = self.bind(alias.type_parameters.as_deref(), arguments, module, scope);
                let inside = Scope { module, arguments: &bound, depth: scope.depth, expanding: Some(expanding) };
                self.shape(&alias.type_annotation, &inside)
            }
            Some(TypeDecl::Interface(interface)) => {
                let bound = self.bind(interface.type_parameters.as_deref(), arguments, module, scope);
                let inside = Scope { module, arguments: &bound, depth: scope.depth, expanding: Some(expanding) };
                let own = self.members(&interface.body.body, &inside);
                interface.extends.iter().fold(own, |all, heritage| {
                    let base = match &heritage.type_name {
                        TSTypeName::IdentifierReference(base) => {
                            let arguments: Vec<&TSType<'a>> =
                                heritage.type_arguments.iter().flat_map(|all| all.params.iter()).collect();
                            self.named(base.name.as_str(), &arguments, &inside)
                        }
                        _ => Shape::Open,
                    };
                    merge(all, base)
                })
            }
            None => Shape::Open,
        }
    }

    fn bind(
        &self,
        parameters: Option<&TSTypeParameterDeclaration<'a>>,
        arguments: &[&TSType<'a>],
        module: usize,
        scope: &Scope<'_>,
    ) -> Arguments {
        let mut bound = Arguments::new();
        for (at, parameter) in parameters.iter().flat_map(|all| all.params.iter()).enumerate() {
            let shape = match (arguments.get(at), &parameter.default) {
                (Some(given), _) => self.shape(given, scope),
                (None, Some(default)) => self.shape(default, &Scope { module, ..*scope }),
                (None, None) => Shape::Open,
            };
            bound.insert(parameter.name.name.to_string(), shape);
        }
        bound
    }

    fn literals(&self, ty: &TSType<'a>, scope: &Scope<'_>) -> Option<BTreeSet<String>> {
        match ty {
            TSType::TSLiteralType(literal) => match &literal.literal {
                TSLiteral::StringLiteral(text) => Some(BTreeSet::from([text.value.to_string()])),
                _ => None,
            },
            TSType::TSUnionType(union) => union.types.iter().try_fold(BTreeSet::new(), |mut all, one| {
                all.extend(self.literals(one, scope)?);
                Some(all)
            }),
            TSType::TSTypeOperatorType(operator) if operator.operator == TSTypeOperatorOperator::Keyof => {
                match self.shape(&operator.type_annotation, scope) {
                    Shape::Object(keys) => Some(keys.into_keys().collect()),
                    _ => None,
                }
            }
            TSType::TSTypeReference(reference) if scope.depth <= DEEPEST => {
                let TSTypeName::IdentifierReference(name) = &reference.type_name else {
                    return None;
                };
                let (module, local) = self.declaration(scope.module, name.name.as_str(), 0)?;
                let Some(TypeDecl::Alias(alias)) = self.modules[module].types.get(local) else {
                    return None;
                };
                self.literals(&alias.type_annotation, &Scope { module, depth: scope.depth + 1, ..*scope })
            }
            _ => None,
        }
    }
}

fn merge(left: Shape, right: Shape) -> Shape {
    match (left, right) {
        (Shape::Open, _) | (_, Shape::Open) => Shape::Open,
        (Shape::Scalar, other) | (other, Shape::Scalar) => other,
        (Shape::Object(mut keys), Shape::Object(more)) => {
            for (name, prop) in more {
                let merged = match keys.remove(&name) {
                    None => prop,
                    Some(known) => {
                        let type_text = if known.type_text == prop.type_text {
                            known.type_text
                        } else {
                            format!("{} | {}", known.type_text, prop.type_text)
                        };
                        Prop { type_text, shape: merge(known.shape, prop.shape) }
                    }
                };
                keys.insert(name, merged);
            }
            Shape::Object(keys)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(shape: &Shape) -> Vec<&str> {
        match shape {
            Shape::Object(keys) => keys.keys().map(String::as_str).collect(),
            other => panic!("not an object: {other:?}"),
        }
    }

    fn inside<'a>(shape: &'a Shape, name: &str) -> &'a Shape {
        match shape {
            Shape::Object(keys) => &keys[name].shape,
            other => panic!("not an object: {other:?}"),
        }
    }

    fn component(name: &str) -> &'static Shape {
        components().get(name).unwrap_or_else(|| panic!("no component {name}"))
    }

    #[test]
    fn a_lower_third_has_exactly_its_six_props() {
        assert_eq!(keys(component("LowerThird")), ["durationInFrames", "name", "side", "style", "theme", "title"]);
    }

    #[test]
    fn nested_objects_of_3d_props_are_known() {
        for (name, prop, key) in [
            ("Mesh", "material", "roughness"),
            ("Scene3D", "camera", "fov"),
            ("Scene3D", "dof", "focusDistance"),
            ("Scene3D", "ssao", "radius"),
            ("Scene3D", "bloom", "threshold"),
            ("Scene3D", "fog", "near"),
            ("Scene3D", "post", "vignette"),
        ] {
            let nested = keys(inside(component(name), prop));
            assert!(nested.contains(&key), "{name}.{prop} has {nested:?}");
        }
    }

    #[test]
    fn only_pinned_components_are_open() {
        let open: Vec<&str> =
            components().iter().filter(|(_, shape)| **shape == Shape::Open).map(|(name, _)| name.as_str()).collect();
        assert_eq!(open, Vec::<&str>::new());
        assert!(components().len() > 100, "{}", components().len());
    }

    #[test]
    fn values_that_are_not_components_are_left_out() {
        for name in ["Easing", "Ease", "Tl", "Schema", "DEFAULT_STYLE_ID", "STYLE_IDS", "spring"] {
            assert!(!components().contains_key(name), "{name}");
        }
    }

    #[test]
    fn types_are_followed_across_files_and_helpers() {
        let table = read(&[
            (
                "index.tsx",
                r#"export * from "./a";
                export { Other as Renamed } from "./b";"#,
            ),
            (
                "a.tsx",
                r#"import type { Base } from "./b";
                type Value<T> = T | (() => T);
                type Reactive3D<T> = { [K in keyof T]: Value<T[K]> };
                interface Named extends Base { name: string }
                type Keys = "gone" | "lost";
                type Wide = { gone?: 1; lost?: 2; kept?: { deep?: number } | boolean };
                export type AProps = Named & Omit<Wide, Keys> & Partial<Pick<Wide, "gone">>;
                export function Alpha(props: AProps) { return null; }
                export function Beta(props: Reactive3D<{ at?: { x: number } }> & { list?: string[] }) { return null; }
                export function Gamma({ one }: { one: number } | { two: number }) { return null; }
                export function Delta() { return null; }"#,
            ),
            (
                "b.tsx",
                r#"import type { ViewProps } from "nsh";
                export type Base = { id?: string };
                export function Other(props: Base & ViewProps) { return null; }"#,
            ),
        ]);
        assert_eq!(keys(&table["Alpha"]), ["gone", "id", "kept", "name"]);
        assert_eq!(keys(inside(&table["Alpha"], "kept")), ["deep"]);
        assert_eq!(keys(inside(&table["Beta"], "at")), ["x"]);
        assert_eq!(*inside(&table["Beta"], "list"), Shape::Scalar);
        assert_eq!(keys(&table["Gamma"]), ["one", "two"]);
        assert_eq!(keys(&table["Delta"]), Vec::<&str>::new());
        assert_eq!(table["Renamed"], Shape::Open);
    }

    #[test]
    fn a_type_text_is_the_one_written() {
        let Shape::Object(keys) = component("LowerThird") else { panic!("not an object") };
        assert_eq!(keys["side"].type_text, r#""left" | "right""#);
    }
}
