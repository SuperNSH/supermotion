use oxc::{
    ast::ast::{
        BindingIdentifier, Expression, ImportDeclarationSpecifier, JSXAttributeItem, JSXAttributeValue, JSXElementName,
        JSXMemberExpressionObject, JSXOpeningElement, ObjectPropertyKind, Program, Statement,
    },
    ast_visit::{Visit, walk},
    span::{GetSpan, Span},
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    props::{Keys, Shape, components},
    review::{Finding, Severity},
    suggest::nearest,
    tsx_scan::{SourceFile, attribute_name, export_name},
};

const E_PROP: &str = "MOTION_E008";

pub(crate) fn findings(files: &[SourceFile]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for file in files {
        let found = file.parse(|program| {
            let mut scan = Scan { names: Imports::read(program), found: Vec::new() };
            scan.visit_program(program);
            scan.found
        });
        findings.extend(found.into_iter().flatten().map(|unknown| unknown.finding(file)));
    }
    findings
}

struct Unknown {
    span: Span,
    name: String,
    message: String,
    known: String,
}

impl Unknown {
    fn new(span: Span, name: &str, subject: &str, kind: &str, keys: &Keys) -> Self {
        let hint = nearest(name, keys.keys().map(String::as_str))
            .map_or_else(String::new, |near| format!("; did you mean `{near}`?"));
        let known = keys.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
        Self {
            span,
            name: name.to_owned(),
            message: format!("{subject} has no {kind} `{name}`{hint}"),
            known: format!("{kind}s: {known}"),
        }
    }

    fn finding(self, file: &SourceFile) -> Finding {
        Finding::new(E_PROP, Severity::Error, None, self.message)
            .with_node(self.name)
            .with_fix(self.known)
            .with_location(file.location(self.span))
    }
}

#[derive(Default)]
struct Imports {
    named: FxHashMap<String, String>,
    namespaces: FxHashSet<String>,
}

impl Imports {
    fn read(program: &Program<'_>) -> Self {
        let mut imports = Self::default();
        for statement in &program.body {
            if let Statement::ImportDeclaration(import) = statement
                && import.source.value.as_str() == "supermotion"
            {
                for specifier in import.specifiers.iter().flatten() {
                    match specifier {
                        ImportDeclarationSpecifier::ImportSpecifier(named) => {
                            let imported = export_name(&named.imported).to_owned();
                            imports.named.insert(named.local.name.to_string(), imported);
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(all) => {
                            imports.namespaces.insert(all.local.name.to_string());
                        }
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => {}
                    }
                }
            }
        }
        let mut bindings = Bindings::default();
        bindings.visit_program(program);
        imports.named.retain(|local, _| !bindings.repeated.contains(local));
        imports.namespaces.retain(|local| !bindings.repeated.contains(local));
        imports
    }

    fn component(&self, name: &JSXElementName<'_>) -> Option<(String, &'static Keys)> {
        let (tag, exported) = match name {
            JSXElementName::IdentifierReference(name) => {
                (name.name.to_string(), self.named.get(name.name.as_str())?.as_str())
            }
            JSXElementName::MemberExpression(member) => {
                let JSXMemberExpressionObject::IdentifierReference(object) = &member.object else {
                    return None;
                };
                if !self.namespaces.contains(object.name.as_str()) {
                    return None;
                }
                (format!("{}.{}", object.name, member.property.name), member.property.name.as_str())
            }
            _ => return None,
        };
        match components().get(exported)? {
            Shape::Object(keys) => Some((tag, keys)),
            Shape::Scalar | Shape::Open => None,
        }
    }
}

// why: a name bound twice may be shadowed where it is used, so its element cannot be told apart from a user's.
#[derive(Default)]
struct Bindings {
    seen: FxHashSet<String>,
    repeated: FxHashSet<String>,
}

impl<'a> Visit<'a> for Bindings {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        if !self.seen.insert(id.name.to_string()) {
            self.repeated.insert(id.name.to_string());
        }
    }
}

struct Scan {
    names: Imports,
    found: Vec<Unknown>,
}

impl Scan {
    fn literal(&mut self, value: &Expression<'_>, shape: &Shape, path: &str, tag: &str) {
        let (Expression::ObjectExpression(object), Shape::Object(keys)) = (value.get_inner_expression(), shape) else {
            return;
        };
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                continue;
            };
            let Some(name) = property.key.static_name().filter(|_| !property.computed) else {
                continue;
            };
            match keys.get(name.as_ref()) {
                Some(prop) => self.literal(&property.value, &prop.shape, &format!("{path}.{name}"), tag),
                None => {
                    let subject = format!("`{path}` of <{tag}>");
                    self.found.push(Unknown::new(property.key.span(), &name, &subject, "key", keys));
                }
            }
        }
    }
}

impl<'a> Visit<'a> for Scan {
    fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement<'a>) {
        if let Some((tag, keys)) = self.names.component(&element.name) {
            for item in &element.attributes {
                let JSXAttributeItem::Attribute(attribute) = item else {
                    continue;
                };
                let Some(name) = attribute_name(attribute) else {
                    continue;
                };
                match keys.get(name) {
                    Some(prop) => {
                        if let Some(JSXAttributeValue::ExpressionContainer(container)) = &attribute.value
                            && let Some(value) = container.expression.as_expression()
                        {
                            self.literal(value, &prop.shape, name, &tag);
                        }
                    }
                    None if name != "key" && name != "children" => {
                        self.found.push(Unknown::new(attribute.name.span(), name, &format!("<{tag}>"), "prop", keys));
                    }
                    None => {}
                }
            }
        }
        walk::walk_jsx_opening_element(self, element);
    }
}
