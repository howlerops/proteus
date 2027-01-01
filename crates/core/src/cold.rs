//! What can't be swapped on the open page. Such a change is saved, and shows once a new build has it.
//!
//! A part of a module can be put in place while the page runs if it means the same there as in the build,
//! and if nothing has kept a copy of what it was. Both are read from the code. When in doubt it's cold.

use std::collections::{HashMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::{Scoping, SemanticBuilder};
use oxc_span::Span;
use oxc_syntax::{operator::UnaryOperator, scope::ScopeFlags};

use crate::{
    Build, Files,
    links::{From, Links},
    scan::{parse, source_type},
};

/// Names every page has. Any other name that nothing declares was put there by the app's own build.
const STANDARD: &str = "undefined NaN Infinity arguments globalThis window self document navigator location history screen console \
    Object Array String Number Boolean Symbol BigInt Math JSON Date RegExp Map Set WeakMap WeakSet WeakRef Promise Proxy Reflect Intl Function Iterator \
    Error TypeError RangeError SyntaxError ReferenceError EvalError URIError AggregateError DOMException \
    ArrayBuffer SharedArrayBuffer DataView Atomics Int8Array Uint8Array Uint8ClampedArray Int16Array Uint16Array Int32Array Uint32Array Float32Array Float64Array \
    BigInt64Array BigUint64Array FinalizationRegistry TextEncoder TextDecoder \
    parseInt parseFloat isNaN isFinite encodeURIComponent decodeURIComponent encodeURI decodeURI structuredClone atob btoa \
    setTimeout clearTimeout setInterval clearInterval queueMicrotask requestAnimationFrame cancelAnimationFrame requestIdleCallback cancelIdleCallback \
    fetch Request Response Headers AbortController AbortSignal URL URLSearchParams FormData Blob File FileReader WebSocket EventSource XMLHttpRequest \
    localStorage sessionStorage indexedDB caches crypto performance alert confirm prompt open close print scrollTo scrollBy scroll getComputedStyle matchMedia getSelection \
    innerWidth innerHeight outerWidth outerHeight scrollX scrollY devicePixelRatio visualViewport addEventListener removeEventListener dispatchEvent postMessage \
    Event CustomEvent EventTarget MouseEvent PointerEvent KeyboardEvent TouchEvent InputEvent FocusEvent DragEvent ClipboardEvent WheelEvent MessageEvent \
    Node Element HTMLElement SVGElement HTMLInputElement HTMLTextAreaElement HTMLSelectElement HTMLButtonElement HTMLAnchorElement HTMLImageElement HTMLFormElement \
    HTMLDivElement HTMLCanvasElement HTMLVideoElement HTMLAudioElement HTMLDialogElement Document DocumentFragment ShadowRoot Text Range Selection NodeList DOMRect DOMParser \
    MutationObserver IntersectionObserver ResizeObserver PerformanceObserver Image Audio Option Notification Worker SharedWorker MessageChannel MessagePort BroadcastChannel \
    CSS ReadableStream WritableStream TransformStream Clipboard ClipboardItem DataTransfer customElements";

/// Whether the file asks for its JSX to be compiled in a way of its own.
pub(crate) fn own_jsx(program: &Program, source: &str) -> bool {
    program.comments.iter().any(|c| {
        let text = &source[c.span.start as usize..c.span.end as usize];
        let mut words = text.split(|c: char| c.is_whitespace() || c == '*').filter(|w| !w.is_empty()).peekable();
        while let Some(w) = words.next() {
            let usual = match w {
                "@jsxImportSource" => words.peek() == Some(&"react"),
                "@jsxRuntime" => words.peek() == Some(&"automatic"),
                "@jsx" | "@jsxFrag" => false,
                _ => continue,
            };
            if !usual {
                return true;
            }
        }
        false
    })
}

/// How the names at the top of a module are used.
#[derive(Default)]
pub(crate) struct Uses {
    /// Read, called or changed while the module starts.
    read: HashSet<String>,
    called: HashSet<String>,
    /// Given new contents by code, at any time.
    changed: HashSet<String>,
    /// Where something stands that only the app's own build can fill in.
    foreign: Vec<u32>,
}

impl Uses {
    pub fn of(program: &Program) -> Self {
        let scoping = SemanticBuilder::new().build(program).semantic.into_scoping();
        let mut v =
            Finder { scoping: &scoping, lazy: 0, now: HashSet::new(), kind: HashMap::new(), refs: vec![], bodies: HashMap::new(), out: Self::default() };
        v.visit_program(program);
        let mut out = v.out;
        let mut queue: Vec<&Ref> = v.refs.iter().filter(|r| !r.lazy).collect();
        let mut seen = HashSet::new();
        while let Some(r) = queue.pop() {
            if r.kind == Kind::Read {
                out.read.insert(r.name.clone());
                continue;
            }
            out.called.insert(r.name.clone());
            // Whatever a function does happens now too.
            if let Some(body) = v.bodies.get(&r.name).filter(|_| seen.insert(r.name.clone())) {
                queue.extend(v.refs.iter().filter(|x| body.start <= x.at && x.at < body.end));
            }
        }
        out
    }

    /// Whether something may have kept what this name stood for. React finds a component's newest version by itself.
    pub fn kept(&self, name: &str, value: bool) -> bool {
        self.called.contains(name) || (value && (self.read.contains(name) || self.changed.contains(name)))
    }
    pub fn foreign(&self, span: Span) -> bool {
        self.foreign.iter().any(|at| span.start <= *at && *at < span.end)
    }
}

/// A function React draws, going by its name, as React's own tools do.
pub(crate) fn component(name: &str) -> bool {
    name.starts_with(|c: char| c.is_uppercase())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Read,
    Call,
}
struct Ref {
    name: String,
    at: u32,
    lazy: bool,
    kind: Kind,
}
struct Finder<'s> {
    scoping: &'s Scoping,
    /// How many functions deep this is, not counting those that run where they stand.
    lazy: u32,
    now: HashSet<u32>,
    kind: HashMap<u32, Kind>,
    refs: Vec<Ref>,
    bodies: HashMap<String, Span>,
    out: Uses,
}

/// List methods, which run the function they're given at once.
const AT_ONCE: [&str; 20] = [
    "map",
    "filter",
    "flatMap",
    "forEach",
    "reduce",
    "reduceRight",
    "find",
    "findIndex",
    "findLast",
    "some",
    "every",
    "sort",
    "toSorted",
    "from",
    "fromEntries",
    "replace",
    "replaceAll",
    "groupBy",
    "call",
    "apply",
];
/// Methods that change what they're called on.
const CHANGES: [&str; 13] = ["push", "pop", "shift", "unshift", "splice", "sort", "reverse", "fill", "copyWithin", "set", "add", "delete", "clear"];

fn root<'e, 'a>(mut e: &'e Expression<'a>) -> Option<&'e IdentifierReference<'a>> {
    loop {
        e = match e.get_inner_expression() {
            Expression::Identifier(i) => return Some(i),
            Expression::StaticMemberExpression(m) => &m.object,
            Expression::ComputedMemberExpression(m) => &m.object,
            _ => return None,
        }
    }
}

impl<'a> Finder<'_> {
    fn top(&self, i: &IdentifierReference<'a>) -> Option<String> {
        let s = self.scoping.get_reference(i.reference_id.get()?).symbol_id()?;
        (self.scoping.symbol_scope_id(s) == self.scoping.root_scope_id()).then(|| i.name.to_string())
    }
    fn change(&mut self, i: Option<&IdentifierReference<'a>>) {
        if let Some(n) = i.and_then(|i| self.top(i)) {
            self.out.changed.insert(n);
        }
    }
    fn function(&mut self, at: u32, walk: impl FnOnce(&mut Self)) {
        let later = u32::from(!self.now.contains(&at));
        self.lazy += later;
        walk(self);
        self.lazy -= later;
    }
    fn target(&mut self, t: &SimpleAssignmentTarget<'a>) {
        match t {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(i) => self.change(Some(i)),
            SimpleAssignmentTarget::StaticMemberExpression(m) => self.change(root(&m.object)),
            SimpleAssignmentTarget::ComputedMemberExpression(m) => self.change(root(&m.object)),
            _ => {}
        }
    }
}

impl<'a> Visit<'a> for Finder<'_> {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        let Some(id) = it.reference_id.get() else { return };
        let r = self.scoping.get_reference(id);
        if !r.is_value() || r.flags().is_value_as_type() {
            return;
        }
        if r.symbol_id().is_none() {
            if it.name != "__LE__" && !STANDARD.split_whitespace().any(|n| n == it.name) {
                self.out.foreign.push(it.span.start);
            }
        } else if let Some(name) = self.top(it) {
            let kind = self.kind.get(&it.span.start).copied().unwrap_or(Kind::Read);
            self.refs.push(Ref { name, at: it.span.start, lazy: self.lazy > 0, kind });
        }
    }
    fn visit_import_meta(&mut self, it: &ImportMeta) {
        self.out.foreign.push(it.span.start);
    }
    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        self.out.foreign.push(it.span.start);
        walk::walk_import_expression(self, it);
    }
    /// Others read an exported name afresh each time.
    fn visit_export_specifier(&mut self, _: &ExportSpecifier<'a>) {}

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if let Some(i) = it.id.as_ref().filter(|_| it.is_declaration() && self.lazy == 0) {
            self.bodies.insert(i.name.to_string(), it.span);
        }
        self.function(it.span.start, |v| walk::walk_function(v, it, flags));
    }
    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.function(it.span.start, |v| walk::walk_arrow_function_expression(v, it));
    }
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if self.lazy == 0
            && let (BindingPattern::BindingIdentifier(i), Some(e)) = (&it.id, &it.init)
            && matches!(e.get_inner_expression(), Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))
        {
            self.bodies.insert(i.name.to_string(), it.span);
        }
        walk::walk_variable_declarator(self, it);
    }
    /// What a class sets up on itself runs at once. The rest waits.
    fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
        self.lazy += u32::from(!it.r#static);
        walk::walk_property_definition(self, it);
        self.lazy -= u32::from(!it.r#static);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let mut method = None;
        match it.callee.get_inner_expression() {
            Expression::Identifier(i) => _ = self.kind.insert(i.span.start, Kind::Call),
            Expression::ArrowFunctionExpression(f) => _ = self.now.insert(f.span.start),
            Expression::FunctionExpression(f) => _ = self.now.insert(f.span.start),
            Expression::StaticMemberExpression(m) => {
                method = Some(m.property.name.as_str());
                if CHANGES.contains(&m.property.name.as_str()) {
                    self.change(root(&m.object));
                }
                if matches!(&m.object, Expression::Identifier(o) if o.name == "Object")
                    && matches!(m.property.name.as_str(), "assign" | "defineProperty" | "defineProperties")
                {
                    self.change(it.arguments.first().and_then(|a| a.as_expression()).and_then(root));
                }
            }
            _ => {}
        }
        if method.is_some_and(|m| AT_ONCE.contains(&m)) {
            for a in it.arguments.iter().filter_map(|a| a.as_expression()) {
                match a.get_inner_expression() {
                    Expression::ArrowFunctionExpression(f) => _ = self.now.insert(f.span.start),
                    Expression::FunctionExpression(f) => _ = self.now.insert(f.span.start),
                    Expression::Identifier(i) => _ = self.kind.insert(i.span.start, Kind::Call),
                    _ => {}
                }
            }
        }
        walk::walk_call_expression(self, it);
    }
    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        if let Expression::Identifier(i) = &it.callee {
            self.kind.insert(i.span.start, Kind::Call);
        }
        walk::walk_new_expression(self, it);
    }
    fn visit_tagged_template_expression(&mut self, it: &TaggedTemplateExpression<'a>) {
        if let Expression::Identifier(i) = &it.tag {
            self.kind.insert(i.span.start, Kind::Call);
        }
        walk::walk_tagged_template_expression(self, it);
    }
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if let Some(t) = it.left.as_simple_assignment_target() {
            self.target(t);
        }
        walk::walk_assignment_expression(self, it);
    }
    fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
        self.target(&it.argument);
        walk::walk_update_expression(self, it);
    }
    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        if it.operator == UnaryOperator::Delete {
            self.change(root(&it.argument));
        }
        walk::walk_unary_expression(self, it);
    }
}

/// How many files to look through for copies of a changed value.
const READERS: usize = 100;

/// Whether another module may have kept a copy of these values when the page started, as in
/// `export const paths = tabs.map(...)`. Names that are only passed on are followed.
pub(crate) fn kept_elsewhere(build: &Build, base: &impl Files, path: &str, values: &[String]) -> bool {
    let Some(from) = build.files.iter().position(|f| f == path) else { return false };
    let links = |src: &str, path: &str| {
        let a = Allocator::default();
        parse(&a, src, source_type(path)).map(|p| Links::of(&p)).unwrap_or_default()
    };
    let outside = |l: &Links, name: &str| -> Vec<String> { l.exports.iter().filter(|e| e.1 == From::Here(name.into())).map(|e| e.0.clone()).collect() };
    let Some(src) = base.read(path) else { return false };
    let own = links(&src, path);
    let mut queue: Vec<(usize, String)> = values.iter().flat_map(|v| outside(&own, v)).map(|n| (from, n)).collect();
    let mut seen: HashSet<(usize, String)> = queue.iter().cloned().collect();
    let mut left = READERS;
    while let Some((file, name)) = queue.pop() {
        for (i, near) in build.near.iter().enumerate() {
            if !near.contains(&(file as u32)) {
                continue;
            }
            let Some((path, src)) = build.files.get(i).and_then(|p| Some((p, base.read(p)?))) else { continue };
            if !src.contains(&name) && !src.contains("* as") && !src.contains("* from") && name != "default" {
                continue;
            }
            left = match left.checked_sub(1) {
                Some(n) => n,
                // Too many to be sure.
                None => return true,
            };
            let a = Allocator::default();
            let Ok(p) = parse(&a, &src, source_type(path)) else { continue };
            let (l, uses) = (Links::of(&p), Uses::of(&p));
            let mut on = vec![];
            for (here, there) in &l.imports {
                if *there == name || there == "*" {
                    if uses.kept(here, true) {
                        return true;
                    }
                    on.extend(outside(&l, here));
                }
            }
            for (seen, from) in &l.exports {
                match from {
                    From::There(n) if *n == name => on.push(seen.clone()),
                    From::There(n) if n == "*" => on.push(if seen == "*" { name.clone() } else { seen.clone() }),
                    _ => {}
                }
            }
            queue.extend(on.into_iter().map(|n| (i, n)).filter(|x| seen.insert(x.clone())));
        }
    }
    false
}
