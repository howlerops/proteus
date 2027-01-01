//! Where the text of an element can come from: which values, lists and props its code reads, followed
//! outwards through the components around it and into the files they import from.
//!
//! It takes in too much rather than too little within one expression, and is only ever used to rule places
//! out: a label that equals what is on the page, but that this element never reads, isn't what was tapped.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::{Scoping, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;

use crate::{
    ParseError,
    links::{From, Links},
    scan::{parse, source_type},
};

type Range = (u32, u32);
fn range(s: Span) -> Range {
    (s.start, s.end)
}

/// Where a value was made.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Origin {
    Code(Range),
    /// Handed to the component that is this function. One prop by name, or any.
    Prop(Range, Option<String>),
    /// Handed to this function where it is called.
    Called(Range),
}

struct Tag {
    whole: Range,
    /// Attributes by name. One with no name was spread.
    attributes: Vec<(Option<String>, Range)>,
    children: Vec<Range>,
}

/// One file, as far as it matters for this.
#[derive(Default)]
pub(crate) struct Flow {
    links: Links,
    tags: Vec<Tag>,
    /// Uses of a name, in order.
    uses: Vec<(u32, SymbolId)>,
    /// Properties read, in order.
    keys: Vec<(u32, String)>,
    /// What each name stands for, and the property it was taken from.
    origins: HashMap<SymbolId, Vec<(Option<String>, Origin)>>,
    /// Functions by where they are, with their names, and what each name is called with.
    names: HashMap<Range, SymbolId>,
    calls: HashMap<SymbolId, Vec<Range>>,
    imports: HashMap<SymbolId, String>,
    top: HashMap<String, SymbolId>,
}

impl Flow {
    pub fn of(source: &str, path: &str) -> Result<Self, ParseError> {
        let alloc = Allocator::default();
        let program = parse(&alloc, source, source_type(path))?;
        let scoping = SemanticBuilder::new().build(&program).semantic.into_scoping();
        let mut v = Reader { scoping: &scoping, out: Self { links: Links::of(&program), ..Self::default() }, given: HashMap::new() };
        v.visit_program(&program);
        let mut out = v.out;
        for s in scoping.iter_bindings_in(scoping.root_scope_id()) {
            out.top.insert(scoping.symbol_name(s).into(), s);
        }
        for (here, there) in &out.links.imports {
            out.imports.extend(out.top.get(here).map(|s| (*s, there.clone())));
        }
        out.uses.sort_unstable();
        out.keys.sort_unstable();
        Ok(out)
    }

    /// Where else to look for what a module offers under this name.
    fn offers(&self, name: &str) -> (Vec<Origin>, Vec<String>) {
        let (mut here, mut on) = (vec![], vec![]);
        for (n, from) in &self.links.exports {
            if n != name && n != "*" && name != "*" {
                continue;
            }
            match from {
                From::Here(l) => {
                    let Some(s) = self.top.get(l) else { continue };
                    here.extend(self.origins.get(s).into_iter().flatten().map(|o| o.1.clone()));
                    on.extend(self.imports.get(s).cloned());
                }
                From::Value(a, b) => here.push(Origin::Code((*a, *b))),
                From::There(m) => on.push(if m == "*" && n == "*" { name.into() } else { m.clone() }),
            }
        }
        (here, on)
    }
}

/// What reading one element's text comes down to.
#[derive(Default)]
pub(crate) struct Reach {
    code: HashSet<(usize, Range)>,
    keys: HashSet<String>,
    /// Drawn by a library, so there is no telling which properties it reads.
    unseen: bool,
}

impl Reach {
    pub fn has(&self, file: usize, at: u32, key: &str) -> bool {
        (self.unseen || self.keys.contains(key)) && self.code.iter().any(|(f, r)| *f == file && r.0 <= at && at < r.1)
    }
    pub fn files(&self) -> HashSet<usize> {
        self.code.iter().map(|c| c.0).collect()
    }
}

/// How many places to look before giving up.
const STEPS: usize = 2000;

/// Files by number.
pub(crate) trait Modules {
    fn flow(&mut self, file: usize) -> Option<Rc<Flow>>;
    /// The files it imports from.
    fn near(&mut self, file: usize) -> Vec<usize>;
}

/// `chain` is the elements from the tapped one outwards: file, number, and whether it's one of the page's own.
pub(crate) fn reach(chain: &[(usize, u32, bool)], from: &mut impl Modules) -> Reach {
    let mut out = Reach::default();
    let Some(&(file, ord, host)) = chain.first() else { return out };
    out.unseen = !host;
    let mut queue: Vec<(usize, Origin, usize)> = vec![];
    let mut seen: HashSet<(usize, Origin)> = HashSet::new();
    if let Some(t) = from.flow(file).as_ref().and_then(|f| f.tags.get(ord as usize)) {
        queue.extend(t.attributes.iter().map(|a| a.1).chain(t.children.iter().copied()).map(|r| (file, Origin::Code(r), 0)));
    }
    while let Some((i, origin, depth)) = queue.pop() {
        if seen.len() > STEPS || !seen.insert((i, origin.clone())) {
            continue;
        }
        let Some(f) = from.flow(i) else { continue };
        match origin {
            Origin::Code(r) => {
                out.code.insert((i, r));
                let within = |at: u32| r.0 <= at && at < r.1;
                out.keys.extend(f.keys[f.keys.partition_point(|k| k.0 < r.0)..].iter().take_while(|k| within(k.0)).map(|k| k.1.clone()));
                for (_, s) in f.uses[f.uses.partition_point(|u| u.0 < r.0)..].iter().take_while(|u| within(u.0)) {
                    for (key, o) in f.origins.get(s).into_iter().flatten() {
                        out.keys.extend(key.clone());
                        queue.push((i, o.clone(), depth));
                    }
                    let mut names: Vec<(usize, String)> = f.imports.get(s).map(|n| (i, n.clone())).into_iter().collect();
                    let mut asked = HashSet::new();
                    while let Some((file, name)) = names.pop() {
                        if !asked.insert((file, name.clone())) || asked.len() > 50 {
                            continue;
                        }
                        for j in from.near(file) {
                            let Some(g) = from.flow(j) else { continue };
                            let (here, on) = g.offers(&name);
                            queue.extend(here.into_iter().map(|o| (j, o, depth)));
                            names.extend(on.into_iter().map(|n| (j, n)));
                        }
                    }
                }
            }
            Origin::Called(function) => {
                let calls = f.names.get(&function).and_then(|s| f.calls.get(s));
                queue.extend(calls.into_iter().flatten().map(|r| (i, Origin::Code(*r), depth)));
            }
            Origin::Prop(function, key) => {
                queue.push((i, Origin::Called(function), depth));
                // The next component outwards that isn't written inside this one is the one that drew it.
                let outer = chain.iter().enumerate().skip(depth + 1).find(|(_, (file, ord, host))| {
                    !host && !(*file == i && f.tags.get(*ord as usize).is_some_and(|t| function.0 <= t.whole.0 && t.whole.1 <= function.1))
                });
                let Some((at, &(file, ord, _))) = outer else { continue };
                let g = from.flow(file);
                let Some(t) = g.as_ref().and_then(|g| g.tags.get(ord as usize)) else { continue };
                for (name, r) in &t.attributes {
                    if name.is_none() {
                        out.keys.extend(key.clone());
                    }
                    if name.is_none() || key.is_none() || *name == key {
                        queue.push((file, Origin::Code(*r), at));
                    }
                }
                if key.as_deref().is_none_or(|k| k == "children") {
                    queue.extend(t.children.iter().map(|r| (file, Origin::Code(*r), at)));
                }
            }
        }
    }
    out
}

struct Reader<'s> {
    scoping: &'s Scoping,
    out: Flow,
    /// Functions given to a call, by where they start: what they may be given in turn, and whether it's a list's own method.
    given: HashMap<u32, (Vec<Range>, bool)>,
}

impl<'a> Reader<'_> {
    fn bind(&mut self, p: &BindingPattern<'a>, key: Option<&str>, origin: &dyn Fn(Option<&str>) -> Vec<Origin>) {
        match p {
            BindingPattern::BindingIdentifier(i) => {
                if let Some(s) = i.symbol_id.get() {
                    self.out.origins.entry(s).or_default().extend(origin(key).into_iter().map(|o| (key.map(String::from), o)));
                }
            }
            BindingPattern::ObjectPattern(o) => {
                for p in &o.properties {
                    let name = p.key.static_name().and_then(|k| k.as_str().map(String::from));
                    // The first name says which prop it is. Any deeper one is read from that.
                    let first = key.map(String::from).or_else(|| name.clone());
                    self.bind(&p.value, first.as_deref(), origin);
                    self.out.keys.extend(name.map(|n| (p.span.start, n)));
                }
                if let Some(r) = &o.rest {
                    self.bind(&r.argument, None, origin);
                }
            }
            BindingPattern::ArrayPattern(a) => {
                for p in a.elements.iter().filter_map(ArrayPatternElement::as_binding_pattern) {
                    self.bind(p, key, origin);
                }
                if let Some(r) = &a.rest {
                    self.bind(&r.argument, key, origin);
                }
            }
            BindingPattern::AssignmentPattern(a) => {
                self.bind(&a.left, key, origin);
                let or = range(a.right.span());
                self.bind(&a.left, key, &|_| vec![Origin::Code(or)]);
            }
        }
    }

    fn params(&mut self, whole: Range, params: &FormalParameters<'a>) {
        let (from, method) = self.given.remove(&whole.0).unwrap_or_default();
        for (n, p) in params.items.iter().enumerate() {
            self.bind(&p.pattern, None, &|key| {
                let mut all: Vec<Origin> = from.iter().map(|r| Origin::Code(*r)).collect();
                if !method {
                    all.push(if n == 0 { Origin::Prop(whole, key.map(String::from)) } else { Origin::Called(whole) });
                }
                all
            });
            if let Some(d) = &p.initializer {
                let or = range(d.span());
                self.bind(&p.pattern, None, &|_| vec![Origin::Code(or)]);
            }
        }
    }
    fn name(&mut self, i: Option<&BindingIdentifier<'a>>, whole: Range) {
        if let Some(s) = i.and_then(|i| i.symbol_id.get()) {
            self.out.origins.entry(s).or_default().push((None, Origin::Code(whole)));
        }
    }
}

fn function(e: &Expression) -> bool {
    matches!(e, Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))
}

impl<'a> Visit<'a> for Reader<'_> {
    fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
        let attributes = it
            .opening_element
            .attributes
            .iter()
            .map(|a| match a {
                JSXAttributeItem::Attribute(a) => (Some(a.name.get_identifier().name.to_string()), range(a.span)),
                JSXAttributeItem::SpreadAttribute(a) => (None, range(a.span)),
            })
            .collect();
        let children = it
            .children
            .iter()
            .filter(|c| matches!(c, JSXChild::ExpressionContainer(_) | JSXChild::Fragment(_) | JSXChild::Spread(_)))
            .map(|c| range(c.span()))
            .collect();
        self.out.tags.push(Tag { whole: range(it.span), attributes, children });
        for a in &it.opening_element.attributes {
            self.visit_jsx_attribute_item(a);
        }
        self.visit_jsx_children(&it.children);
    }
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if let Some(s) = it.reference_id.get().and_then(|r| self.scoping.get_reference(r).symbol_id()) {
            self.out.uses.push((it.span.start, s));
        }
    }
    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        self.out.keys.push((it.property.span.start, it.property.name.to_string()));
        walk::walk_static_member_expression(self, it);
    }
    fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
        if let Expression::StringLiteral(s) = &it.expression {
            self.out.keys.extend(s.value.as_str().map(|v| (s.span.start, v.to_string())));
        }
        walk::walk_computed_member_expression(self, it);
    }
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let Some(e) = &it.init {
            let r = range(e.span());
            self.bind(&it.id, None, &|_| vec![Origin::Code(r)]);
            if let (BindingPattern::BindingIdentifier(i), true) = (&it.id, function(e)) {
                self.out.names.extend(i.symbol_id.get().map(|s| (r, s)));
            }
        }
        walk::walk_variable_declarator(self, it);
    }
    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        if let ForStatementLeft::VariableDeclaration(v) = &it.left {
            let r = range(it.right.span());
            for d in &v.declarations {
                self.bind(&d.id, None, &|_| vec![Origin::Code(r)]);
            }
        }
        walk::walk_for_of_statement(self, it);
    }
    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if it.is_declaration() {
            self.name(it.id.as_ref(), range(it.span));
            self.out.names.extend(it.id.as_ref().and_then(|i| i.symbol_id.get()).map(|s| (range(it.span), s)));
        }
        self.params(range(it.span), &it.params);
        walk::walk_function(self, it, flags);
    }
    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.params(range(it.span), &it.params);
        walk::walk_arrow_function_expression(self, it);
    }
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        // `Card.defaultProps = {...}` is handed to it wherever nothing else is.
        if let AssignmentTarget::StaticMemberExpression(m) = &it.left
            && m.property.name == "defaultProps"
            && let Expression::Identifier(i) = &m.object
            && let Some(s) = i.reference_id.get().and_then(|r| self.scoping.get_reference(r).symbol_id())
        {
            self.out.calls.entry(s).or_default().push(range(it.right.span()));
        }
        walk::walk_assignment_expression(self, it);
    }
    fn visit_class(&mut self, it: &Class<'a>) {
        self.name(it.id.as_ref(), range(it.span));
        walk::walk_class(self, it);
    }
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Expression::Identifier(i) = &it.callee
            && let Some(s) = i.reference_id.get().and_then(|r| self.scoping.get_reference(r).symbol_id())
        {
            self.out.calls.entry(s).or_default().extend(it.arguments.iter().map(|a| range(a.span())));
        }
        let others: Vec<Range> =
            it.arguments.iter().filter_map(|a| a.as_expression()).filter(|e| !function(e)).map(|e| range(e.span())).chain([range(it.callee.span())]).collect();
        let method =
            matches!(it.callee.get_inner_expression(), Expression::StaticMemberExpression(m) if !matches!(m.property.name.as_str(), "memo" | "forwardRef"));
        for e in it.arguments.iter().filter_map(|a| a.as_expression()).filter(|e| function(e)) {
            self.given.insert(e.span().start, (others.clone(), method));
        }
        walk::walk_call_expression(self, it);
    }
}
