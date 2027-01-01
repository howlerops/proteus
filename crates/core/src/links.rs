//! What one module takes from others and offers them.

use oxc_ast::ast::*;
use oxc_span::GetSpan;

#[derive(Debug, Default)]
pub(crate) struct Links {
    /// The name here, and the name there: `default`, or `*` for all of it.
    pub imports: Vec<(String, String)>,
    /// The name others see. `*` passes on everything.
    pub exports: Vec<(String, From)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum From {
    /// A name in this module, which may itself be an import.
    Here(String),
    /// `export default` with a value of its own.
    Value(u32, u32),
    /// Passed straight on from another module.
    There(String),
}

impl Links {
    pub fn of(program: &Program) -> Self {
        let mut l = Self::default();
        for s in &program.body {
            match s {
                Statement::ImportDeclaration(i) => {
                    for s in i.specifiers.iter().flatten() {
                        let there = match s {
                            ImportDeclarationSpecifier::ImportSpecifier(s) => s.imported.name().to_string(),
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => "default".into(),
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => "*".into(),
                        };
                        l.imports.push((s.local().name.to_string(), there));
                    }
                }
                Statement::ExportDeclaration(e) => {
                    let names: Vec<String> = match &e.declaration {
                        Declaration::VariableDeclaration(v) => {
                            v.declarations.iter().flat_map(|d| d.id.get_binding_identifiers()).map(|i| i.name.to_string()).collect()
                        }
                        d => d.id().iter().map(|i| i.name.to_string()).collect(),
                    };
                    l.exports.extend(names.into_iter().map(|n| (n.clone(), From::Here(n))));
                }
                Statement::ExportNamedDeclaration(e) => {
                    l.exports.extend(e.specifiers.iter().map(|s| (s.exported.name().to_string(), From::Here(s.local.name().to_string()))));
                }
                Statement::ExportFromDeclaration(e) => {
                    l.exports.extend(e.specifiers.iter().map(|s| (s.exported.name().to_string(), From::There(s.local.name().to_string()))));
                }
                Statement::ExportAllDeclaration(e) => {
                    let name = e.exported.as_ref().map_or_else(|| "*".into(), |x| x.name().to_string());
                    l.exports.push((name, From::There("*".into())));
                }
                Statement::ExportDefaultDeclaration(e) => {
                    let from = match &e.declaration {
                        ExportDefaultDeclarationKind::FunctionDeclaration(f) if f.id.is_some() => {
                            From::Here(f.id.as_ref().map(|i| i.name.to_string()).unwrap_or_default())
                        }
                        ExportDefaultDeclarationKind::ClassDeclaration(c) if c.id.is_some() => {
                            From::Here(c.id.as_ref().map(|i| i.name.to_string()).unwrap_or_default())
                        }
                        ExportDefaultDeclarationKind::Identifier(i) => From::Here(i.name.to_string()),
                        d => From::Value(d.span().start, d.span().end),
                    };
                    l.exports.push(("default".into(), from));
                }
                _ => {}
            }
        }
        l
    }
}
