//! From a tap on the page to the string in the source.

use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    rc::Rc,
};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::operator::BinaryOperator;
use serde::{Deserialize, Serialize};

use crate::{
    Files, Loc, ParseError, Policy, Scan,
    flow::{Flow, Modules, reach},
    scan::{ClassName, Place, Site, parse, scan, source_type},
    text::{cooked, entities, same},
};

/// `file.element`, as written by [`crate::mark`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MarkId {
    pub file: u32,
    pub ord: u32,
}

impl std::str::FromStr for MarkId {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        let (f, o) = s.split_once('.').ok_or(())?;
        Ok(Self { file: f.parse().map_err(|_| ())?, ord: o.parse().map_err(|_| ())? })
    }
}

/// What the page knows about a tap: marks from the element outwards, and the text it shows.
#[derive(Debug, Clone, Deserialize)]
pub struct Tapped {
    pub marks: Vec<String>,
    #[serde(default)]
    pub texts: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspect {
    pub texts: Vec<TextState>,
    pub looks: Vec<LookState>,
    /// The element whose looks can change.
    pub look_at: Option<Loc>,
    /// Folder of the file the element lives in, for telling shared parts from this app's own.
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum TextState {
    /// Written in the source as exactly these words.
    Words { text: String, at: Loc },
    /// Not in the source: it comes from data, or code puts it together.
    Data { text: String },
    /// The same words sit in more than one place this could have come from, or in one that may have nothing to do with it.
    Unsure { text: String },
    /// Written in the source, but not where it can be changed as words.
    Code { text: String },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LookState {
    pub name: String,
    pub now: Option<String>,
}

/// The files a tap leads to, each read and scanned once.
struct Open<'o, F> {
    files: &'o F,
    policy: &'o Policy,
    near: &'o dyn Fn(&str) -> Vec<String>,
    /// Path, source and scan.
    list: Vec<(String, String, Scan)>,
    flows: HashMap<usize, Option<Rc<Flow>>>,
}

impl<F: Files> Modules for Open<'_, F> {
    fn flow(&mut self, file: usize) -> Option<Rc<Flow>> {
        let (path, source, _) = &self.list[file];
        self.flows.entry(file).or_insert_with(|| Flow::of(source, path).ok().map(Rc::new)).clone()
    }
    fn near(&mut self, file: usize) -> Vec<usize> {
        // One that doesn't parse has nothing to offer here.
        (self.near)(&self.list[file].0.clone()).iter().filter_map(|p| self.load(p).ok().flatten()).collect()
    }
}

impl<F: Files> Open<'_, F> {
    fn load(&mut self, path: &str) -> Result<Option<usize>, ParseError> {
        if let Some(i) = self.list.iter().position(|s| s.0 == path) {
            return Ok(Some(i));
        }
        let Some(src) = self.files.read(path) else { return Ok(None) };
        let s = scan(&src, path, self.policy)?;
        self.list.push((path.into(), src, s));
        Ok(Some(self.list.len() - 1))
    }
    fn hit(&self, i: usize, s: &Site, text: &str) -> TextState {
        TextState::Words { text: text.into(), at: self.list[i].2.loc(&self.list[i].0, s) }
    }
}

/// `files` holds the version the page is showing. `paths` is the build's file list, and `near` the files each one imports.
pub fn inspect(tap: &Tapped, files: &impl Files, paths: &[String], near: &impl Fn(&str) -> Vec<String>, policy: &Policy) -> Result<Inspect, ParseError> {
    let mut open = Open { files, policy, near, list: vec![], flows: HashMap::new() };
    let mut chain = vec![];
    for m in tap.marks.iter().take(64) {
        let Ok(id) = m.parse::<MarkId>() else { continue };
        let Some(path) = paths.get(id.file as usize) else { continue };
        if let Some(i) = open.load(path)?
            && let Some(e) = open.list[i].2.element(id.ord)
        {
            chain.push((i, id.ord, e.host));
        }
    }

    let mut texts = vec![];
    for text in tap.texts.iter().take(20) {
        texts.push(find(text, &chain, &mut open));
    }

    let mut out = Inspect { texts, looks: vec![], look_at: None, path: String::new() };
    if let Some(&(i, ord, _)) = chain.first() {
        let (path, _, s) = &open.list[i];
        out.path = path.clone();
        let el = s.element(ord).expect("checked above");
        if el.host && el.class != ClassName::Code {
            let on: Vec<&str> = s.classes(ord).flat_map(|x| x.value.split_whitespace()).collect();
            out.look_at = Some(Loc { path: path.clone(), ord: Some(ord), tag: Some(el.name.clone()), place: Place::Class, slot: 0 });
            out.looks = policy.looks.iter().map(|l| LookState { name: l.name.clone(), now: l.on(&on) }).collect();
        }
    }
    Ok(out)
}

fn find<F: Files>(text: &str, chain: &[(usize, u32, bool)], open: &mut Open<F>) -> TextState {
    let unsure = || TextState::Unsure { text: text.into() };
    // Outwards from the tap: the first element that holds these words wins.
    for (n, &(i, ord, host)) in chain.iter().enumerate() {
        let s = &open.list[i].2;
        if n > 0 {
            // What's written on an element of the page is that element's own, and can't have reached the tap.
            // Nor can the words of a component that the tapped element was written inside of.
            let around = |inner: u32| s.element(ord).zip(s.element(inner)).is_some_and(|(o, e)| o.start < e.start && e.end <= o.end);
            if host || (chain[0].0 == i && around(chain[0].1)) {
                continue;
            }
        }
        let own: Vec<&Site> =
            s.sites.iter().filter(|s| s.ord == Some(ord) && matches!(s.place, Place::Child | Place::Attr(_)) && same(&s.value, text)).collect();
        match own[..] {
            [] => {}
            [s] => return open.hit(i, s, text),
            _ => return unsure(),
        }
    }

    // Lists such as `const tabs = [{ label: 'Jobs' }]`, in the files involved and in what they import.
    let mut involved: BTreeSet<usize> = chain.iter().map(|c| c.0).collect();
    for i in involved.clone() {
        involved.extend(open.near(i));
    }
    let labels = |open: &Open<F>, i: usize| -> Vec<Site> {
        open.list[i].2.sites.iter().filter(|s| matches!(s.place, Place::Prop(_)) && same(&s.value, text)).cloned().collect()
    };
    if !involved.iter().any(|i| !labels(open, *i).is_empty()) {
        // Nothing in reach says this. It may still be in the code, further on or where it can't be changed.
        involved.extend(beyond(open, &involved, text));
    }
    if involved.iter().any(|i| !labels(open, *i).is_empty()) {
        // Only one that this element reads can be it. A record that says the same is not.
        let from = reach(chain, open);
        let mut found = vec![];
        for i in from.files() {
            found.extend(labels(open, i).into_iter().filter(|s| matches!(&s.place, Place::Prop(k) if from.has(i, s.start, k))).map(|s| (i, s)));
        }
        return match &found[..] {
            [(i, s)] => open.hit(*i, s, text),
            _ => unsure(),
        };
    }
    if involved.iter().any(|i| holds(&open.list[*i], text)) {
        return TextState::Code { text: text.into() };
    }
    TextState::Data { text: text.into() }
}

/// How many files to look through for words that weren't found where they should be.
const LOOK: usize = 200;

/// The files that the involved ones lead to and that could hold these words. Only those are looked at closely.
fn beyond<F: Files>(open: &mut Open<F>, involved: &BTreeSet<usize>, text: &str) -> Vec<usize> {
    let word = text.split(|c: char| !c.is_alphanumeric()).max_by_key(|w| w.len()).unwrap_or_default();
    if word.chars().count() < 2 || !word.contains(char::is_alphabetic) {
        return vec![];
    }
    let mut queue: VecDeque<String> = involved.iter().map(|i| open.list[*i].0.clone()).collect();
    let mut seen: HashSet<String> = queue.iter().cloned().collect();
    let mut out = vec![];
    while let Some(path) = queue.pop_front() {
        for p in (open.near)(&path) {
            if seen.len() < LOOK && seen.insert(p.clone()) {
                if open.files.read(&p).is_some_and(|s| s.contains(word)) {
                    out.extend(open.load(&p).ok().flatten());
                }
                queue.push_back(p);
            }
        }
    }
    out
}

/// Whether a file has exactly these words in a string that isn't open to editing. Strings that code only
/// compares with don't count: they say what a record may hold, not where this one came from.
fn holds((path, source, scan): &(String, String, Scan), text: &str) -> bool {
    struct Strings<'t, 'a> {
        text: &'t str,
        source: &'t str,
        alloc: &'a Allocator,
        found: Vec<u32>,
    }
    impl<'a> Strings<'_, 'a> {
        fn see(&mut self, at: u32, value: &str) {
            if same(value, self.text) {
                self.found.push(at);
            }
        }
        fn compared(&mut self, e: &Expression<'a>) {
            if !matches!(e, Expression::StringLiteral(_)) {
                self.visit_expression(e);
            }
        }
    }
    impl<'a> Visit<'a> for Strings<'_, 'a> {
        fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
            let value = entities(it.value.as_str().unwrap_or_default(), self.alloc);
            self.see(it.span.start, &value);
        }
        fn visit_template_literal(&mut self, it: &TemplateLiteral<'a>) {
            if let ([one], []) = (&it.quasis[..], &it.expressions[..])
                && let Some(v) = one.value.cooked.and_then(|c| c.as_str().map(String::from))
            {
                self.see(it.span.start, &v);
            }
            let parts: Vec<&str> = it.quasis.iter().filter_map(|q| q.value.cooked.and_then(|c| c.as_str())).collect();
            if parts.len() > 1 && put_together(&parts, self.text) {
                self.found.push(it.span.start);
            }
            walk::walk_template_literal(self, it);
        }
        fn visit_jsx_text(&mut self, it: &JSXText<'a>) {
            let value = cooked(&self.source[it.span.start as usize..it.span.end as usize], self.alloc);
            self.see(it.span.start, &value);
        }
        fn visit_binary_expression(&mut self, it: &BinaryExpression<'a>) {
            if it.operator == BinaryOperator::Addition {
                let mut parts = vec![String::new()];
                added(&it.left, &mut parts);
                added(&it.right, &mut parts);
                if parts.len() > 1 && put_together(&parts.iter().map(String::as_str).collect::<Vec<_>>(), self.text) {
                    self.found.push(it.span.start);
                }
                return walk::walk_binary_expression(self, it);
            }
            self.compared(&it.left);
            self.compared(&it.right);
        }
        fn visit_switch_case(&mut self, it: &SwitchCase<'a>) {
            if let Some(t) = &it.test {
                self.compared(t);
            }
            self.visit_statements(&it.consequent);
        }
        fn visit_property_key(&mut self, _: &PropertyKey<'a>) {}
        fn visit_import_declaration(&mut self, _: &ImportDeclaration<'a>) {}
        fn visit_ts_type(&mut self, _: &TSType<'a>) {}
        fn visit_directive(&mut self, _: &Directive<'a>) {}
    }
    let alloc = Allocator::default();
    let Ok(program) = parse(&alloc, source, source_type(path)) else { return false };
    let mut v = Strings { text, source, alloc: &alloc, found: vec![] };
    v.visit_program(&program);
    v.found.iter().any(|at| !scan.sites.iter().any(|s| s.start == *at))
}

/// The written parts of a sum such as `'Late by ' + n + ' days'`, split where something else goes.
fn added(e: &Expression, parts: &mut Vec<String>) {
    match e.without_parentheses() {
        Expression::BinaryExpression(b) if b.operator == BinaryOperator::Addition => {
            added(&b.left, parts);
            added(&b.right, parts);
        }
        Expression::StringLiteral(s) => parts.last_mut().expect("starts with one").push_str(s.value.as_str().unwrap_or_default()),
        _ => parts.push(String::new()),
    }
}

/// Whether a text is these written parts with something else in between, as in `Late by ${n} days`. The
/// parts have to hold a word, or any record would fit.
fn put_together(parts: &[&str], text: &str) -> bool {
    let tidy = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts: Vec<String> = parts.iter().map(|p| tidy(p)).collect();
    if !parts.iter().any(|p| p.split(|c: char| !c.is_alphabetic()).any(|w| w.chars().count() > 1)) {
        return false;
    }
    let text = tidy(text);
    let (first, last) = (&parts[0], &parts[parts.len() - 1]);
    let Some(mut rest) = text.strip_prefix(first.as_str()).and_then(|t| t.strip_suffix(last.as_str())) else { return false };
    for p in &parts[1..parts.len() - 1] {
        let Some(i) = rest.find(p.as_str()) else { return false };
        rest = &rest[i + p.len()..];
    }
    true
}

/// One element on the screen, described from the source alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Spot {
    pub path: String,
    pub line: usize,
    pub name: String,
    /// Words written in the source. What comes from records is left out, and never asked for.
    pub words: Vec<String>,
}

/// Where these marks are in the source. Unknown marks are dropped.
pub fn describe(marks: &[String], files: &impl Files, paths: &[String], policy: &Policy) -> Vec<Spot> {
    let mut scans: std::collections::HashMap<u32, Option<(String, Scan)>> = std::collections::HashMap::new();
    marks
        .iter()
        .filter_map(|m| m.parse::<MarkId>().ok())
        .filter_map(|id| {
            let path = paths.get(id.file as usize)?;
            let (src, s) = scans
                .entry(id.file)
                .or_insert_with(|| {
                    let src = files.read(path)?;
                    let s = scan(&src, path, policy).ok()?;
                    Some((src, s))
                })
                .as_ref()?;
            let el = s.element(id.ord)?;
            let words = s.sites.iter().filter(|x| x.ord == Some(id.ord) && x.place != Place::Class && !x.value.is_empty()).map(|x| x.value.clone()).collect();
            Some(Spot { path: path.clone(), line: src[..el.start as usize].matches('\n').count() + 1, name: el.name.clone(), words })
        })
        .collect()
}
