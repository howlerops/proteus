//! One walk over a file that lists its JSX elements and every plain string a person can see.

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use oxc_syntax::xml_entities::decode_entities;
use serde::{Deserialize, Serialize};

use crate::{ParseError, Policy};

/// A JSX element. `ord` counts elements in source order, so word and style edits never shift it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub ord: u32,
    pub name: String,
    /// Renders a real DOM node, rather than another component.
    pub host: bool,
    pub start: u32,
    pub end: u32,
    /// Where new attributes go.
    pub name_end: u32,
    /// Sits directly between JSX tags, or directly after `attr=`, so an expression there needs braces.
    pub braces: bool,
    pub fragment: bool,
    pub class: ClassName,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassName {
    /// No `className`, and nothing spread that could carry one.
    Missing,
    /// Has at least one plain string. The first one is what looks edit.
    Plain,
    /// Worked out by code.
    Code,
}

/// Where a string sits in the source.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "in", content = "key")]
pub enum Place {
    Child,
    Attr(String),
    /// A string property of an object, such as `{ label: 'Jobs' }`.
    Prop(String),
    Class,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quote {
    JsxText,
    JsxAttr,
    Js(char),
}

/// A string literal that is only words or only class names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    /// The element it belongs to, if it is inside JSX.
    pub ord: Option<u32>,
    pub place: Place,
    /// Position among sites with the same element and place.
    pub slot: u32,
    pub start: u32,
    pub end: u32,
    pub quote: Quote,
    /// What React renders, with outer spaces trimmed.
    pub value: String,
    /// The bytes that disappear when comparing two versions of the file, and what stands in for them.
    pub(crate) blank: (u32, u32, &'static str),
}

/// A stable way to name a site or an element across versions of a file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Loc {
    pub path: String,
    pub ord: Option<u32>,
    /// Tag or component name, to notice when an ordinal now points at something else.
    pub tag: Option<String>,
    pub place: Place,
    pub slot: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Scan {
    pub elements: Vec<Element>,
    pub sites: Vec<Site>,
    /// Blank JSX text that only formats the code.
    pub(crate) layout: Vec<(u32, u32, &'static str)>,
}

impl Scan {
    pub fn element(&self, ord: u32) -> Option<&Element> {
        self.elements.iter().find(|e| e.ord == ord)
    }
    pub fn loc(&self, path: &str, site: &Site) -> Loc {
        Loc {
            path: path.into(),
            ord: site.ord,
            tag: site.ord.and_then(|o| self.element(o)).map(|e| e.name.clone()),
            place: site.place.clone(),
            slot: site.slot,
        }
    }
    pub fn at(&self, loc: &Loc) -> Option<&Site> {
        if loc.ord.and_then(|o| self.element(o)).map(|e| &e.name) != loc.tag.as_ref() {
            return None;
        }
        self.sites.iter().find(|s| s.ord == loc.ord && s.place == loc.place && s.slot == loc.slot)
    }
}

pub(crate) fn source_type(path: &str) -> SourceType {
    SourceType::from_path(Path::new(path)).unwrap_or_else(|_| SourceType::tsx())
}

pub(crate) fn parse<'a>(alloc: &'a Allocator, source: &'a str, ty: SourceType) -> Result<Program<'a>, ParseError> {
    let ret = Parser::new(alloc, source, ty).parse();
    if !ret.diagnostics.is_empty() {
        let first = ret.diagnostics.iter().next().map_or_else(|| "unknown".into(), ToString::to_string);
        return Err(ParseError(first));
    }
    Ok(ret.program)
}

pub fn scan(source: &str, path: &str, policy: &Policy) -> Result<Scan, ParseError> {
    let alloc = Allocator::default();
    let program = parse(&alloc, source, source_type(path))?;
    let mut v = Scanner { source, policy, alloc: &alloc, out: Scan::default(), stack: vec![], next: 0, braces: vec![] };
    v.visit_program(&program);
    let mut out = v.out;
    out.sites.sort_by_key(|s| s.start);
    let mut seen = std::collections::HashMap::<(Option<u32>, Place), u32>::new();
    for s in &mut out.sites {
        let n = seen.entry((s.ord, s.place.clone())).or_default();
        s.slot = *n;
        *n += 1;
    }
    out.elements.sort_by_key(|e| e.ord);
    Ok(out)
}

struct Scanner<'p, 'a> {
    source: &'p str,
    policy: &'p Policy,
    alloc: &'a Allocator,
    out: Scan,
    stack: Vec<u32>,
    next: u32,
    braces: Vec<u32>,
}

impl<'p, 'a> Scanner<'p, 'a> {
    fn push(&mut self, place: Place, quote: Quote, span: Span, value: &str, blank: (u32, u32, &'static str)) {
        let value = value.trim().to_string();
        let ord = self.stack.last().copied();
        self.out.sites.push(Site { ord, place, slot: 0, start: span.start, end: span.end, quote, value, blank });
    }

    /// Plain strings an expression can evaluate to. Conditions are never included, only outcomes.
    fn strings(&mut self, e: &Expression<'a>, place: &Place) {
        match e.without_parentheses() {
            Expression::StringLiteral(s) => {
                let (Some(v), q) = (s.value.as_str(), self.source.as_bytes()[s.span.start as usize] as char) else { return };
                self.push(place.clone(), Quote::Js(q), s.span, v, (s.span.start, s.span.end, "\u{1}T\u{1}"));
            }
            Expression::TemplateLiteral(t) if t.expressions.is_empty() => {
                let Some(v) = t.quasis[0].value.cooked.and_then(|c| c.as_str()) else { return };
                self.push(place.clone(), Quote::Js('`'), t.span, v, (t.span.start, t.span.end, "\u{1}T\u{1}"));
            }
            Expression::ConditionalExpression(c) => {
                self.strings(&c.consequent, place);
                self.strings(&c.alternate, place);
            }
            Expression::LogicalExpression(l) => self.strings(&l.right, place),
            _ => {}
        }
    }

    fn class_strings(&mut self, e: &Expression<'a>) -> bool {
        match e.without_parentheses() {
            Expression::StringLiteral(s) => {
                let (Some(v), q) = (s.value.as_str(), self.source.as_bytes()[s.span.start as usize] as char) else { return false };
                self.push(Place::Class, Quote::Js(q), s.span, v, (s.span.start, s.span.end, "\u{1}C\u{1}"));
                true
            }
            Expression::CallExpression(c) => {
                let Expression::Identifier(f) = &c.callee else { return false };
                if !self.policy.is_class_function(f.name.as_str()) {
                    return false;
                }
                let mut any = false;
                for a in &c.arguments {
                    if let Some(a @ Expression::StringLiteral(_)) = a.as_expression() {
                        any |= self.class_strings(a);
                    }
                }
                any
            }
            _ => false,
        }
    }

    fn cooked(&self, raw: &str) -> String {
        // The same rules React's JSX transform uses: trim each line, drop empty ones, join with a space.
        let mut out = String::new();
        let lines: Vec<&str> = raw.split(['\n', '\r', '\u{2028}', '\u{2029}']).collect();
        let last = lines.len() - 1;
        for (i, line) in lines.iter().enumerate() {
            let ws = |c: char| c != '\u{a0}' && c.is_whitespace();
            let mut l = *line;
            if i != 0 {
                l = l.trim_start_matches(ws);
            }
            if i != last {
                l = l.trim_end_matches(ws);
            }
            if l.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&self.entities(l));
        }
        out
    }

    fn entities(&self, s: &str) -> String {
        if !s.contains('&') {
            return s.into();
        }
        let mut acc = None;
        decode_entities(s, &mut acc, s.len(), self.alloc);
        acc.map_or_else(|| s.to_string(), |b| b.into_js_str().display().to_string())
    }
}

fn attr_name(n: &JSXAttributeName) -> String {
    match n {
        JSXAttributeName::Identifier(i) => i.name.to_string(),
        JSXAttributeName::NamespacedName(n) => format!("{}:{}", n.namespace.name, n.name.name),
    }
}

impl<'a> Visit<'a> for Scanner<'_, 'a> {
    fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
        let ord = self.next;
        self.next += 1;
        let o = &it.opening_element;
        let name_span = o.name.span();
        let name = self.source[name_span.start as usize..name_span.end as usize].to_string();
        let host = matches!(&o.name, JSXElementName::Identifier(_));
        let name_end = o.type_arguments.as_ref().map_or(name_span.end, |t| t.span.end);
        let fragment = name == "Fragment" || name.ends_with(".Fragment");
        let braces = self.braces.pop_if(|p| *p == it.span.start).is_some();
        let spread = o.attributes.iter().any(|a| matches!(a, JSXAttributeItem::SpreadAttribute(_)));
        let i = self.out.elements.len();
        let class = if spread { ClassName::Code } else { ClassName::Missing };
        self.out.elements.push(Element { ord, name, host, start: it.span.start, end: it.span.end, name_end, braces, fragment, class });

        self.stack.push(ord);
        for a in &o.attributes {
            if let JSXAttributeItem::Attribute(a) = a {
                let key = attr_name(&a.name);
                if key == "className" {
                    let plain = match &a.value {
                        Some(JSXAttributeValue::StringLiteral(s)) => {
                            let v = self.entities(s.value.as_str().unwrap_or_default());
                            // Whole attribute, with the space before it, so adding one compares equal to none.
                            let before = &self.source[..a.span.start as usize];
                            let lead = before.len() - before.trim_end().len();
                            self.push(Place::Class, Quote::JsxAttr, s.span, &v, (a.span.start - lead as u32, a.span.end, ""));
                            true
                        }
                        Some(JSXAttributeValue::ExpressionContainer(c)) => c.expression.as_expression().is_some_and(|e| self.class_strings(e)),
                        _ => false,
                    };
                    self.out.elements[i].class = if plain { ClassName::Plain } else { ClassName::Code };
                } else if self.policy.is_word_key(&key) {
                    match &a.value {
                        Some(JSXAttributeValue::StringLiteral(s)) => {
                            let v = self.entities(s.value.as_str().unwrap_or_default());
                            self.push(Place::Attr(key), Quote::JsxAttr, s.span, &v, (s.span.start, s.span.end, "\u{1}T\u{1}"));
                        }
                        Some(JSXAttributeValue::ExpressionContainer(c)) => {
                            if let Some(e) = c.expression.as_expression() {
                                self.strings(e, &Place::Attr(key));
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(JSXAttributeValue::Element(e)) = &a.value {
                    self.braces.push(e.span.start);
                }
            }
            self.visit_jsx_attribute_item(a);
        }
        self.visit_jsx_children(&it.children);
        self.stack.pop();
    }

    fn visit_jsx_child(&mut self, it: &JSXChild<'a>) {
        match it {
            JSXChild::Text(t) => {
                let raw = &self.source[t.span.start as usize..t.span.end as usize];
                let cooked = self.cooked(raw);
                if cooked.is_empty() {
                    self.out.layout.push((t.span.start, t.span.end, ""));
                } else if cooked.trim().is_empty() {
                    self.out.layout.push((t.span.start, t.span.end, "\u{1}S\u{1}"));
                } else {
                    self.push(Place::Child, Quote::JsxText, t.span, &cooked, (t.span.start, t.span.end, "\u{1}T\u{1}"));
                }
            }
            JSXChild::Element(e) => self.braces.push(e.span.start),
            JSXChild::ExpressionContainer(c) => {
                if let Some(e) = c.expression.as_expression() {
                    let n = self.out.sites.len();
                    self.strings(e, &Place::Child);
                    // `{"text"}` and bare text are the same thing to React, so they compare equal.
                    if matches!(e, Expression::StringLiteral(_)) && self.out.sites.len() > n {
                        let s = &mut self.out.sites[n];
                        if s.value.is_empty() {
                            let at = c.span;
                            self.out.sites.pop();
                            self.out.layout.push((at.start, at.end, "\u{1}S\u{1}"));
                        } else {
                            s.blank = (c.span.start, c.span.end, "\u{1}T\u{1}");
                        }
                    }
                }
            }
            _ => {}
        }
        walk::walk_jsx_child(self, it);
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        if let Some(key) = it.key.static_name()
            && let Some(key) = key.as_str()
            && self.policy.is_word_key(key)
        {
            self.strings(&it.value, &Place::Prop(key.into()));
        }
        walk::walk_object_property(self, it);
    }
}
