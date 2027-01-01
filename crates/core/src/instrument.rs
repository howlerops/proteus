//! Lets a built module be changed in place: its top-level names can be read and replaced from outside.

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;

use crate::{
    ParseError,
    js::{Step, print, transform},
    scan::parse,
};

/// Runs on plain JavaScript, after every other plugin. The page knows the module only by its file number.
///
/// Imports in other modules are live, so replacing a name here reaches everyone who uses it.
pub fn instrument(js: &str, path: &str, file: u32, runtime: &str) -> Result<String, ParseError> {
    let alloc = Allocator::default();
    let mut program = parse(&alloc, js, SourceType::mjs())?;
    let names = top_level(&program);
    // An app can have its JSX made by something else than React. What's swapped in later has to be made the same way.
    let jsx = program.body.iter().find_map(|s| match s {
        Statement::ImportDeclaration(i) => i.source.value.as_str().filter(|v| v.ends_with("/jsx-runtime") && *v != "react/jsx-runtime"),
        _ => None,
    });
    let (import, jsx) = jsx.map_or_else(Default::default, |j| (format!("import * as $LE_JSX$ from {};\n", json(j)), ",$LE_JSX$"));
    for s in &mut program.body {
        let d = match s {
            Statement::VariableDeclaration(d) => d,
            Statement::ExportDeclaration(e) => match &mut e.declaration {
                Declaration::VariableDeclaration(d) => d,
                _ => continue,
            },
            _ => continue,
        };
        if d.kind == VariableDeclarationKind::Const {
            d.kind = VariableDeclarationKind::Let;
        }
    }
    transform(&alloc, &mut program, path, Step::Refresh)?;
    let body = print(&program);
    let mut scope = String::new();
    for (n, import) in names {
        scope.push_str(&format!("get {n}(){{return {n}}},"));
        if !import {
            scope.push_str(&format!("set {n}(v){{{n}=v}},"));
        }
    }
    Ok(format!(
        "import {};\n{import}const $RefreshReg$=(t,n)=>__LE__.r(t,\"{file} \"+n),$RefreshSig$=__LE__.s;\n{body}\n__LE__.m({file},{{{scope}}}{jsx});\n",
        json(runtime)
    ))
}

fn json(s: &str) -> String {
    serde_json::to_string(s).expect("a string")
}

/// Names declared or imported at the top of a module, and whether each is an import.
pub(crate) fn top_level(program: &Program) -> Vec<(String, bool)> {
    let sem = SemanticBuilder::new().build(program).semantic;
    let sc = sem.scoping();
    let mut names: Vec<(String, bool)> =
        sc.iter_bindings_in(sc.root_scope_id()).map(|s| (sc.symbol_name(s).to_string(), sc.symbol_flags(s).is_import())).collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_the_module() {
        let out = instrument(
            "import { useState } from 'react';\nexport const a = 1;\nexport function Card() { const [x] = useState(0); return x }\n",
            "src/a.tsx",
            4,
            "rt",
        )
        .unwrap();
        assert!(out.contains("export let a = 1"), "{out}");
        assert!(out.contains("get Card(){return Card},set Card(v){Card=v}"), "{out}");
        assert!(out.contains("get useState(){return useState},}") || out.contains("get useState(){return useState},"), "{out}");
        assert!(out.contains("__LE__.m(4,") && !out.contains("src/a.tsx"), "{out}");
        assert!(!out.contains("set useState"), "{out}");
        assert!(out.contains("$RefreshReg$(_c, \"Card\")"), "{out}");
    }
}
