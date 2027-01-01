//! One walk over a file that lists its JSX elements and every plain string a person can see.

use std::{borrow::Cow, path::Path};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use serde::{Deserialize, Serialize};

use crate::{
    ParseError, Policy,
    text::{cooked, entities},
};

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
    /// Worked out by code, written twice, or on something that isn't drawn.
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
    /// What React renders.
    pub text: String,
    /// The bytes that disappear when comparing two versions of the file, and what stands in for them.
    pub(crate) blank: Cut,
    /// A `className` whose whole attribute can go or come without touching anything else.
    pub(crate) whole: bool,
}

/// From, to, and what stands in.
pub(crate) type Cut = (u32, u32, Cow<'static, str>);
const WORDS: Cow<'static, str> = Cow::Borrowed("\u{1}T\u{1}");
const CLASS: Cow<'static, str> = Cow::Borrowed("\u{1}C\u{1}");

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
    /// JSX text with no words in it. Most of it only formats the code.
    pub(crate) layout: Vec<Cut>,
}

impl Scan {
    pub fn element(&self, ord: u32) -> Option<&Element> {
        self.elements.get(ord as usize)
    }
    /// The plain class strings on an element.
    pub(crate) fn classes(&self, ord: u32) -> impl Iterator<Item = &Site> {
        self.sites.iter().filter(move |s| s.ord == Some(ord) && s.place == Place::Class)
    }
    /// Everything words and looks edits may touch, in order. What's left of the file has to stay the same.
    pub(crate) fn cuts(&self) -> Vec<Cut> {
        // An element that could be given a `className` shows where, so that adding one changes nothing else.
        let free = self.elements.iter().filter(|e| e.class == ClassName::Missing).map(|e| (e.name_end, e.name_end, CLASS));
        let mut cuts: Vec<Cut> = self.sites.iter().map(|s| s.blank.clone()).chain(self.layout.iter().cloned()).chain(free).collect();
        cuts.sort_unstable();
        cuts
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
        self.find(loc).map(|i| &self.sites[i])
    }
    /// The same, by its number.
    pub(crate) fn find(&self, loc: &Loc) -> Option<usize> {
        if loc.ord.and_then(|o| self.element(o)).map(|e| &e.name) != loc.tag.as_ref() {
            return None;
        }
        self.sites.iter().position(|s| s.ord == loc.ord && s.place == loc.place && s.slot == loc.slot)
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
    let mut v = Scanner { source, policy, alloc: &alloc, out: Scan::default(), stack: vec![], next: 0, braces: vec![], quiet: 0, data: 0 };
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
    /// Above zero inside anything whose strings a browser runs or styles with, rather than shows.
    quiet: u32,
    /// Above zero inside an element whose text is also what a form sends.
    data: u32,
}

/// Elements that hold code, or nothing a person sees.
fn runs(name: &str) -> bool {
    let last = name.rsplit(['.', ':']).next().unwrap_or(name).to_ascii_lowercase();
    matches!(last.as_str(), "style" | "script" | "template" | "noscript" | "link" | "meta" | "base")
}

/// Keys whose value is styling, markup, an address or a name for code, however the strings inside it are labelled.
fn silent(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(k.as_str(), "dangerouslysetinnerhtml" | "__html" | "srcdoc" | "css" | "sx" | "href" | "src" | "key" | "ref" | "id")
        || ["class", "classname", "classnames", "classes", "style", "styles"].iter().any(|x| k.ends_with(x))
}

impl<'p, 'a> Scanner<'p, 'a> {
    fn push(&mut self, place: Place, quote: Quote, span: Span, text: &str, blank: Cut) {
        if self.quiet > 0 || (self.data > 0 && (place == Place::Child || place == Place::Attr("children".into()))) {
            return;
        }
        let ord = self.stack.last().copied();
        let whole = quote == Quote::JsxAttr && place == Place::Class && blank.0 != span.start;
        self.out.sites.push(Site { ord, place, slot: 0, start: span.start, end: span.end, quote, value: text.trim().into(), text: text.into(), blank, whole });
    }

    /// Plain strings an expression can evaluate to. Conditions are never included, only outcomes.
    fn strings(&mut self, e: &Expression<'a>, place: &Place) {
        match e.without_parentheses() {
            Expression::StringLiteral(s) => {
                let (Some(v), q) = (s.value.as_str(), self.source.as_bytes()[s.span.start as usize] as char) else { return };
                self.push(place.clone(), Quote::Js(q), s.span, v, (s.span.start, s.span.end, WORDS));
            }
            Expression::TemplateLiteral(t) if t.expressions.is_empty() => {
                let Some(v) = t.quasis[0].value.cooked.and_then(|c| c.as_str()) else { return };
                self.push(place.clone(), Quote::Js('`'), t.span, v, (t.span.start, t.span.end, WORDS));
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
                self.push(Place::Class, Quote::Js(q), s.span, v, (s.span.start, s.span.end, CLASS));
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

    fn hush(&mut self, quiet: bool, f: impl FnOnce(&mut Self)) {
        self.quiet += u32::from(quiet);
        f(self);
        self.quiet -= u32::from(quiet);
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
        let named = |key: &str| o.attributes.iter().filter(|a| matches!(a, JSXAttributeItem::Attribute(a) if attr_name(&a.name) == key)).count();
        let classes = named("className");
        // Without a value of its own, an option sends the words it shows.
        let data = name == "textarea" || (name == "option" && (spread || named("value") == 0));
        let runs = runs(&name);
        let quiet = runs || self.quiet > 0;
        let i = self.out.elements.len();
        let class = if spread || quiet { ClassName::Code } else { ClassName::Missing };
        self.out.elements.push(Element { ord, name, host, start: it.span.start, end: it.span.end, name_end, braces, fragment, class });

        self.stack.push(ord);
        self.quiet += u32::from(runs);
        self.data += u32::from(data);
        for a in &o.attributes {
            let mut key = String::new();
            if let JSXAttributeItem::Attribute(a) = a {
                key = attr_name(&a.name);
                if key == "className" {
                    let plain = match &a.value {
                        Some(JSXAttributeValue::StringLiteral(s)) => {
                            let v = entities(s.value.as_str().unwrap_or_default(), self.alloc);
                            // Straight after the name, with only spaces between, the whole attribute can come and go.
                            // Anywhere else a comment or a spread may be next to it, so only its value can change.
                            let alone = classes == 1 && !spread && self.source[name_end as usize..a.span.start as usize].trim().is_empty();
                            let from = if alone { name_end } else { s.span.start };
                            self.push(Place::Class, Quote::JsxAttr, s.span, &v, (from, s.span.end, CLASS));
                            true
                        }
                        Some(JSXAttributeValue::ExpressionContainer(c)) => c.expression.as_expression().is_some_and(|e| self.class_strings(e)),
                        _ => false,
                    };
                    self.out.elements[i].class = if plain && classes == 1 && !quiet { ClassName::Plain } else { ClassName::Code };
                } else if self.policy.is_word_key(&key) && !silent(&key) {
                    match &a.value {
                        Some(JSXAttributeValue::StringLiteral(s)) => {
                            let v = entities(s.value.as_str().unwrap_or_default(), self.alloc);
                            self.push(Place::Attr(key.clone()), Quote::JsxAttr, s.span, &v, (s.span.start, s.span.end, WORDS));
                        }
                        Some(JSXAttributeValue::ExpressionContainer(c)) => {
                            if let Some(e) = c.expression.as_expression() {
                                self.strings(e, &Place::Attr(key.clone()));
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(JSXAttributeValue::Element(e)) = &a.value {
                    self.braces.push(e.span.start);
                }
            }
            self.hush(silent(&key), |v| v.visit_jsx_attribute_item(a));
        }
        self.visit_jsx_children(&it.children);
        self.quiet -= u32::from(runs);
        self.data -= u32::from(data);
        self.stack.pop();
    }

    fn visit_jsx_child(&mut self, it: &JSXChild<'a>) {
        match it {
            JSXChild::Text(t) => {
                let raw = &self.source[t.span.start as usize..t.span.end as usize];
                let text = cooked(raw, self.alloc);
                if !text.trim().is_empty() {
                    self.push(Place::Child, Quote::JsxText, t.span, &text, (t.span.start, t.span.end, WORDS));
                } else if self.quiet == 0 && self.data == 0 {
                    self.out.layout.push((t.span.start, t.span.end, blank(&text)));
                }
            }
            JSXChild::Element(e) => self.braces.push(e.span.start),
            JSXChild::ExpressionContainer(c) => {
                if let Some(e) = c.expression.as_expression() {
                    let n = self.out.sites.len();
                    self.strings(e, &Place::Child);
                    // `{"text"}` and bare text are the same thing to React, so they compare equal, unless there's a comment beside it.
                    if let Expression::StringLiteral(l) = e
                        && self.out.sites.len() > n
                    {
                        let alone = self.source[c.span.start as usize + 1..l.span.start as usize].trim().is_empty()
                            && self.source[l.span.end as usize..c.span.end as usize - 1].trim().is_empty();
                        if self.out.sites[n].value.is_empty() {
                            let s = self.out.sites.remove(n);
                            if alone {
                                self.out.layout.push((c.span.start, c.span.end, blank(&s.text)));
                            }
                        } else if alone {
                            self.out.sites[n].blank = (c.span.start, c.span.end, WORDS);
                        }
                    }
                }
            }
            _ => {}
        }
        walk::walk_jsx_child(self, it);
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        let key = it.key.static_name().and_then(|k| k.as_str().map(String::from)).unwrap_or_default();
        let quiet = silent(&key);
        // `children` in a plain object could be going to any element, a `<style>` included.
        if !quiet && key != "children" && self.policy.is_word_key(&key) {
            self.strings(&it.value, &Place::Prop(key));
        }
        self.hush(quiet, |v| walk::walk_object_property(v, it));
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        // What's handed to these is class names, or an element made without JSX.
        let styles =
            matches!(&it.callee, Expression::Identifier(f) if self.policy.is_class_function(&f.name) || matches!(f.name.as_str(), "cva" | "tv" | "css"));
        let made = matches!(it.arguments.first().and_then(|a| a.as_expression()), Some(Expression::StringLiteral(s)) if s.value.as_str().is_some_and(runs));
        self.hush(styles || made, |v| walk::walk_call_expression(v, it));
    }
}

/// What stands in for JSX text with no words. A space that shows is kept as it is, so it can't become another kind.
fn blank(text: &str) -> Cow<'static, str> {
    if text.is_empty() { Cow::Borrowed("") } else { format!("\u{1}S{text}\u{1}").into() }
}
