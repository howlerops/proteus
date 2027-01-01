//! Compiles only the top-level pieces of a file that changed, to run inside the page's copy of that module.

use std::collections::{HashMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::{Semantic, SemanticBuilder};
use oxc_span::{GetSpan, SourceType, Span};

use crate::{
    ParseError,
    cold::{Uses, component, own_jsx},
    instrument::top_level,
    js::{Step, print, transform},
    mark,
    mark::splice,
    scan::{parse, source_type},
};

/// Code to run inside the page's copy of a module, as the body of `(S) => {...}`, where `S` is
/// that module's own scope. It returns the new values by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Patch {
    pub names: Vec<String>,
    /// A plain value changed, so everything on the page should draw again.
    pub data: bool,
    pub code: String,
    /// Changed parts that can't be swapped while the page is open. They show after a new build.
    pub cold: Vec<String>,
    /// Those of `names` that other code reads as plain values, so a copy made earlier would go on showing the old one.
    pub(crate) values: Vec<String>,
}

struct Piece {
    names: Vec<String>,
    /// Text without `export`.
    text: String,
    span: Span,
    swap: Swap,
}
#[derive(PartialEq, Eq)]
enum Swap {
    Component,
    Data,
    No,
}

/// `also` names parts to send even if they match `before`: the page may be showing an edit that was since undone.
pub fn patch(before: &str, after: &str, path: &str, file: u32, also: &[String]) -> Result<Patch, ParseError> {
    let (before, after) = (mark(before, path, file)?, mark(after, path, file)?);
    let alloc = Allocator::default();
    let old = parse(&alloc, &before, source_type(path))?;
    let new = parse(&alloc, &after, source_type(path))?;
    let known: HashSet<String> = top_level(&old).into_iter().map(|n| n.0).collect();
    let was: HashMap<Vec<String>, String> = pieces(&before, &old).into_iter().map(|p| (p.names, p.text)).collect();
    let mut out = Patch::default();
    let imports = |src: &str, p: &Program| -> Vec<String> {
        p.body.iter().filter(|s| matches!(s, Statement::ImportDeclaration(_))).map(|s| text(src, s.span())).collect()
    };
    if imports(&before, &old) != imports(&after, &new) {
        out.cold.push("imports".into());
        return Ok(out);
    }

    // Module syntax, so JSX compiles to an import rather than a `require`.
    let mut source = String::from("export {};\n");
    let mut uses = None;
    for p in pieces(&after, &new) {
        let changed = was.get(&p.names) != Some(&p.text);
        if !changed && !p.names.iter().any(|n| also.contains(n)) {
            continue;
        }
        let uses = uses.get_or_insert_with(|| if own_jsx(&new, &after) { None } else { Some(Uses::of(&new)) });
        let value = |n: &String| p.swap == Swap::Data || !component(n);
        let fits = p.swap != Swap::No && uses.as_ref().is_some_and(|u| !u.foreign(p.span) && !p.names.iter().any(|n| u.kept(n, value(n))));
        if !fits {
            if changed {
                out.cold.push(if p.names.is_empty() { "code that runs at start".into() } else { p.names.join(", ") });
            }
            continue;
        }
        // React finds the parts that draw a component. Whoever reads anything else has to draw again.
        out.values.extend(p.names.iter().filter(|n| value(n)).cloned());
        out.data |= p.names.iter().any(value);
        source.push_str(&p.text);
        source.push('\n');
        out.names.extend(p.names);
    }
    if out.names.is_empty() {
        return Ok(out);
    }

    let lowered = lower(&source, path, file)?;
    let refreshed = {
        // React's bookkeeping treats a hook it can't see as a new one, and would throw away what the
        // person has open. So the module's other names stand here as imports while it runs.
        let others: Vec<&str> = known.iter().filter(|n| !out.names.contains(n)).map(String::as_str).collect();
        let source = format!("import {{{}}} from \"{STAND_IN}\";\n{}", others.join(","), lowered.body);
        let a = Allocator::default();
        let mut p = parse(&a, &source, SourceType::mjs())?;
        transform(&a, &mut p, path, Step::Refresh)?;
        print(&p)
    };
    let body = into_scope(&without_imports(&refreshed)?, &known)?;
    // Anything new that the page's copy has no name for stays local to the patch.
    out.names.retain(|n| known.contains(n));
    out.values.retain(|n| known.contains(n));
    out.code = format!("{}const $RefreshReg$=(t,n)=>__LE__.r(t,\"{file} \"+n),$RefreshSig$=__LE__.s;\n{body}\nreturn {{{}}}", lowered.jsx, out.names.join(","));
    // A plain script is what the page runs. Anything that isn't one would stop all of it.
    if parse(&Allocator::default(), &format!("(S)=>{{{}\n}}", out.code), SourceType::script()).is_err() {
        return Ok(Patch { cold: out.names, ..Patch::default() });
    }
    Ok(out)
}

fn text(src: &str, s: Span) -> String {
    src[s.start as usize..s.end as usize].into()
}

fn pieces(src: &str, p: &Program) -> Vec<Piece> {
    let mut out = vec![];
    let mut decl = |d: &Declaration, whole: Span| {
        out.push(match d {
            Declaration::FunctionDeclaration(f) => {
                Piece { names: f.id.iter().map(|i| i.name.to_string()).collect(), text: text(src, f.span), span: whole, swap: Swap::Component }
            }
            Declaration::VariableDeclaration(v) => {
                let names: Vec<String> = v.declarations.iter().flat_map(|d| d.id.get_binding_identifiers()).map(|i| i.name.to_string()).collect();
                let kinds: Vec<Swap> = v.declarations.iter().map(|d| d.init.as_ref().map_or(Swap::No, swap_of)).collect();
                let swap = if kinds.iter().any(|k| matches!(k, Swap::No)) {
                    Swap::No
                } else if kinds.iter().any(|k| matches!(k, Swap::Data)) {
                    Swap::Data
                } else {
                    Swap::Component
                };
                Piece { names, text: text(src, v.span), span: whole, swap }
            }
            Declaration::TSEnumDeclaration(_) | Declaration::ClassDeclaration(_) => {
                Piece { names: d.id().iter().map(|i| i.name.to_string()).collect(), text: text(src, whole), span: whole, swap: Swap::No }
            }
            // Types disappear.
            _ => return,
        });
    };
    let mut rest = vec![];
    for s in &p.body {
        match s {
            Statement::ImportDeclaration(_) => {}
            Statement::ExportDeclaration(e) => decl(&e.declaration, e.declaration.span()),
            Statement::ExportDefaultDeclaration(e) => rest.push(match &e.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(f) if f.id.is_some() => {
                    Piece { names: f.id.iter().map(|i| i.name.to_string()).collect(), text: text(src, f.span), span: f.span, swap: Swap::Component }
                }
                _ => Piece { names: vec!["default".into()], text: text(src, e.span), span: e.span, swap: Swap::No },
            }),
            s if s.as_declaration().is_some() => {
                let d = s.as_declaration().expect("checked");
                decl(d, d.span());
            }
            s => rest.push(Piece { names: vec![], text: text(src, s.span()), span: s.span(), swap: Swap::No }),
        }
    }
    // Nameless statements all share a key, so fold them into one piece.
    let nameless: Vec<String> = rest.iter().filter(|p| p.names.is_empty()).map(|p| p.text.clone()).collect();
    out.extend(rest.into_iter().filter(|p| !p.names.is_empty()));
    if !nameless.is_empty() {
        out.push(Piece { names: vec![], text: nameless.join("\n"), span: Span::empty(0), swap: Swap::No });
    }
    out
}

fn swap_of(e: &Expression) -> Swap {
    match e.without_parentheses().get_inner_expression() {
        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => Swap::Component,
        Expression::CallExpression(c) => {
            let name = match &c.callee {
                Expression::Identifier(i) => i.name.as_str(),
                Expression::StaticMemberExpression(m) => m.property.name.as_str(),
                _ => return Swap::No,
            };
            let first = c.arguments.first().and_then(|a| a.as_expression());
            match first {
                Some(f) if matches!(name, "memo" | "forwardRef") && !matches!(swap_of(f), Swap::No) => Swap::Component,
                _ => Swap::No,
            }
        }
        e if plain(e) => Swap::Data,
        _ => Swap::No,
    }
}

/// Safe to work out again: builds a value and calls nothing.
fn plain(e: &Expression) -> bool {
    struct Calls(bool);
    impl<'a> Visit<'a> for Calls {
        fn visit_call_expression(&mut self, _: &CallExpression<'a>) {
            self.0 = true;
        }
        fn visit_new_expression(&mut self, _: &NewExpression<'a>) {
            self.0 = true;
        }
        fn visit_assignment_expression(&mut self, _: &AssignmentExpression<'a>) {
            self.0 = true;
        }
        fn visit_update_expression(&mut self, _: &UpdateExpression<'a>) {
            self.0 = true;
        }
        fn visit_await_expression(&mut self, _: &AwaitExpression<'a>) {
            self.0 = true;
        }
        // Not run now, so what's inside doesn't matter.
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
        fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
            walk::walk_jsx_element(self, it);
        }
    }
    let mut c = Calls(false);
    // `__LE__.c(...)` is our own mark. Marks only wrap JSX, which is plain.
    if let Expression::CallExpression(call) = e {
        return is_mark(call);
    }
    c.visit_expression(e);
    !c.0 || only_marks(e)
}

fn is_mark(c: &CallExpression) -> bool {
    matches!(&c.callee, Expression::StaticMemberExpression(m) if matches!(&m.object, Expression::Identifier(i) if i.name == "__LE__"))
}

fn only_marks(e: &Expression) -> bool {
    struct Other(bool);
    impl<'a> Visit<'a> for Other {
        fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
            if is_mark(it) {
                walk::walk_call_expression(self, it);
            } else {
                self.0 = true;
            }
        }
        fn visit_new_expression(&mut self, _: &NewExpression<'a>) {
            self.0 = true;
        }
        fn visit_assignment_expression(&mut self, _: &AssignmentExpression<'a>) {
            self.0 = true;
        }
        fn visit_update_expression(&mut self, _: &UpdateExpression<'a>) {
            self.0 = true;
        }
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
        fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
    }
    let mut o = Other(false);
    o.visit_expression(e);
    !o.0
}

const STAND_IN: &str = "proteus:module";

fn without_imports(js: &str) -> Result<String, ParseError> {
    let a = Allocator::default();
    let p = parse(&a, js, SourceType::mjs())?;
    Ok(p.body.iter().filter(|s| !matches!(s, Statement::ImportDeclaration(_))).map(|s| text(js, s.span()) + "\n").collect())
}

struct Lowered {
    /// `const {jsx: _jsx} = __LE__.jsx(7);`, where 7 is the file.
    jsx: String,
    body: String,
}

fn lower(source: &str, path: &str, file: u32) -> Result<Lowered, ParseError> {
    let a = Allocator::default();
    let mut p = parse(&a, source, source_type(path))?;
    transform(&a, &mut p, path, Step::Lower)?;
    let js = print(&p);
    let b = Allocator::default();
    let q = parse(&b, &js, SourceType::mjs())?;
    let mut jsx = String::new();
    let mut body = String::new();
    for s in &q.body {
        if let Statement::ImportDeclaration(i) = s {
            for sp in i.specifiers.iter().flatten() {
                if let ImportDeclarationSpecifier::ImportSpecifier(sp) = sp {
                    jsx.push_str(&format!("const {{{}:{}}}=__LE__.jsx({file});\n", sp.imported.name(), sp.local.name));
                }
            }
        } else if !matches!(s, Statement::ExportNamedDeclaration(_)) {
            body.push_str(&js[s.span().start as usize..s.span().end as usize]);
            body.push('\n');
        }
    }
    Ok(Lowered { jsx, body })
}

/// Points every use of a name the module owns at `S.name`, so patches always see the newest value.
fn into_scope(js: &str, known: &HashSet<String>) -> Result<String, ParseError> {
    let a = Allocator::default();
    let p = parse(&a, js, SourceType::mjs())?;
    let sem = SemanticBuilder::new().build(&p).semantic;
    let mut v = Scoped { sem: &sem, known, add: vec![], done: HashSet::new() };
    v.visit_program(&p);
    Ok(splice(js, v.add))
}

struct Scoped<'s, 'a> {
    sem: &'s Semantic<'a>,
    known: &'s HashSet<String>,
    add: Vec<(u32, u8, String)>,
    done: HashSet<u32>,
}

impl<'a> Scoped<'_, 'a> {
    fn ours(&self, i: &IdentifierReference<'a>) -> bool {
        self.known.contains(i.name.as_str()) && self.sem.is_reference_to_global_variable(i)
    }
}

impl<'a> Visit<'a> for Scoped<'_, 'a> {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if self.ours(it) && self.done.insert(it.span.start) {
            self.add.push((it.span.start, 1, "S.".into()));
        }
    }
    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        if it.shorthand
            && let Expression::Identifier(i) = &it.value
            && self.ours(i)
            && self.done.insert(i.span.start)
        {
            self.add.push((i.span.start, 1, format!("{}:S.", i.name)));
            return;
        }
        walk::walk_object_property(self, it);
    }
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        // Keep `f()` from becoming a method call on `S`.
        if let Expression::Identifier(i) = &it.callee
            && self.ours(i)
            && self.done.insert(i.span.start)
        {
            self.add.push((i.span.start, 1, "(0,S.".into()));
            self.add.push((i.span.end, 0, ")".into()));
        }
        walk::walk_call_expression(self, it);
    }
}
