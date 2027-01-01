//! Finds the same place again in a newer version of a file.
//!
//! A tag and a position are not enough: a developer who adds a button above another one shifts them all.
//! So a place is known by its surroundings. These have to match exactly one place in the old version and
//! exactly one in the new, or it counts as lost:
//! - the whole element, or the whole object in a list, handlers and other words included
//! - the opening tag of everything around it, and any code in between, such as a condition or a loop
//! - what comes just before and just after, at each level, unless its own code tells it from all others.
//!   Something new may follow what used to be last
//! - the component or the list it is in, by name
//!
//! Looks are left out, as no style says which of two buttons is which, and so are bare lines and gaps.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::*};
use oxc_ast_visit::Visit;
use oxc_span::{GetSpan, Span};

use crate::{
    ParseError, Policy,
    classify::masked,
    scan::{Cut, Place, Scan, Site, parse, scan, source_type},
};

type Range = (u32, u32);
fn range(s: Span) -> Range {
    (s.start, s.end)
}

/// One step outwards from a place.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    /// Code or an opening tag, which has to be the same.
    Code(Range),
    /// Number `at` in a run of siblings.
    Among(Rc<Vec<Range>>, usize),
    Name(String),
}

/// An element or an object, and how it is reached.
struct Spot {
    own: Range,
    steps: Vec<Step>,
}

/// One version of a file, ready to be compared with another.
pub(crate) struct Version<'s> {
    source: &'s str,
    pub scan: Scan,
    cuts: Vec<Cut>,
    /// Elements by number, and objects by where they start.
    elements: HashMap<u32, Spot>,
    objects: Vec<Spot>,
    texts: RefCell<HashMap<Range, Rc<Text>>>,
}

/// A stretch of source with its words and looks taken out, and the words by themselves.
struct Text {
    shape: String,
    words: Vec<usize>,
}

/// What a person is looking for: words by their number in the file, or an element's looks.
#[derive(Clone, Copy)]
pub(crate) enum Goal {
    Site(usize),
    Element(u32),
}

/// Words of the old version that the same person's list replaces, and with what. Finding those is no surprise.
pub(crate) type Mine = HashMap<usize, HashSet<String>>;

impl<'s> Version<'s> {
    pub fn new(source: &'s str, path: &str, policy: &Policy) -> Result<Self, ParseError> {
        let scan = scan(source, path, policy)?;
        let alloc = Allocator::default();
        let program = parse(&alloc, source, source_type(path))?;
        let mut w = Walk { source, stack: vec![], elements: HashMap::new(), objects: vec![], next: 0 };
        w.visit_program(&program);
        let cuts = scan.cuts();
        Ok(Self { source, scan, cuts, elements: w.elements, objects: w.objects, texts: RefCell::default() })
    }

    fn text(&self, r: Range) -> Rc<Text> {
        if let Some(t) = self.texts.borrow().get(&r) {
            return t.clone();
        }
        let raw = masked(self.source, &self.cuts, r.0, r.1);
        let shape = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let from = self.scan.sites.partition_point(|s| s.start < r.0);
        let words =
            (from..self.scan.sites.len()).take_while(|i| self.scan.sites[*i].end <= r.1).filter(|i| self.scan.sites[*i].place != Place::Class).collect();
        let t = Rc::new(Text { shape, words });
        self.texts.borrow_mut().insert(r, t.clone());
        t
    }

    fn said(&self, r: Range) -> Vec<&str> {
        self.text(r).words.iter().map(|i| self.scan.sites[*i].value.as_str()).collect()
    }

    fn spots(&self, list: bool) -> Box<dyn Iterator<Item = &Spot> + '_> {
        if list { Box::new(self.objects.iter()) } else { Box::new(self.elements.values()) }
    }

    /// Nothing but a line or a gap: it can't be what tells a reader which button is which.
    fn quiet(&self, r: Range) -> bool {
        let bare: String = self.text(r).shape.replace("\u{1}C\u{1}", "").split_whitespace().collect();
        matches!(bare.as_str(), "<hr/>" | "<br/>" | "<div/>" | "<div></div>" | "<span/>" | "<span></span>")
    }

    fn spot(&self, goal: Goal) -> Option<&Spot> {
        match goal {
            Goal::Element(ord) => self.elements.get(&ord),
            Goal::Site(i) => {
                let s = &self.scan.sites[i];
                if matches!(s.place, Place::Prop(_)) {
                    self.objects.iter().filter(|o| o.own.0 <= s.start && s.end <= o.own.1).min_by_key(|o| o.own.1 - o.own.0)
                } else {
                    self.elements.get(&s.ord?)
                }
            }
        }
    }

    /// The one place in `new` that is the same as `goal` here, or nothing if that isn't certain.
    pub fn find(&self, goal: Goal, new: &Version, mine: &Mine) -> Option<Goal> {
        let spot = self.spot(goal)?;
        let nth = match goal {
            Goal::Site(i) => Some(self.text(spot.own).words.iter().position(|w| *w == i)?),
            Goal::Element(_) => None,
        };
        let none = Mine::new();
        let list = matches!(goal, Goal::Site(i) if matches!(self.scan.sites[i].place, Place::Prop(_)));
        let all = |v: &'_ Version, near: Near| -> Vec<Range> {
            let m =
                Match { old: self, new: v, mine: if v.same_source(self) { &none } else { mine }, any: if let Goal::Site(i) = goal { Some(i) } else { None } };
            v.spots(list).filter(|s| m.same(spot.own, s.own) && m.steps(&spot.steps, &s.steps, near)).map(|s| s.own).collect()
        };
        let one = |near: Near| -> Option<Range> {
            let (here, there) = (all(self, near), all(new, near));
            (here.len() == 1 && there.len() == 1).then(|| there[0])
        };
        // In a row of the same thing, one more or one less leaves no telling which is which.
        let twin = |a: Range, b: Option<&Range>| b.is_some_and(|b| self.text(a).shape == self.text(*b).shape && self.said(a) == self.said(*b));
        let row =
            spot.steps.iter().any(|s| matches!(s, Step::Among(p, i) if twin(p[*i], p.get(i + 1)) || twin(p[*i], i.checked_sub(1).and_then(|i| p.get(i)))));
        if row && all(self, Near::Any).len() != all(new, Near::Any).len() {
            return None;
        }
        // Its neighbours say which one it is. Or its own code does, such as what a button does or where a link
        // goes, if nothing else in the file has the same. Then something new may stand between it and them.
        let shape = &self.text(spot.own).shape;
        let alone = |v: &Version| v.spots(list).filter(|s| v.text(s.own).shape == *shape).count() == 1;
        let own = one(Near::Next).or_else(|| one(Near::Side).filter(|_| coded(shape) && alone(self) && alone(new)))?;
        match nth {
            Some(n) => new.text(own).words.get(n).map(|i| Goal::Site(*i)),
            None => new.elements.iter().find(|(_, s)| s.own == own).map(|(ord, _)| Goal::Element(*ord)),
        }
    }

    pub fn same_source(&self, other: &Version) -> bool {
        self.source == other.source
    }

    pub fn site(&self, goal: Goal) -> Option<&Site> {
        if let Goal::Site(i) = goal { self.scan.sites.get(i) } else { None }
    }
}

/// Whether an element does something or leads somewhere, or an object holds more than words.
fn coded(shape: &str) -> bool {
    if shape.starts_with('<') {
        return ["{", "href=", " to="].iter().any(|c| shape.contains(c));
    }
    shape.matches(':').count() > [":\u{1}T", ": \u{1}T"].iter().map(|w| shape.matches(w).count()).sum::<usize>()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Near {
    /// The same things come right before and after it, or it is still the first, but for a line or a gap.
    Next,
    /// They still come before and after it, though not right there.
    Side,
    /// Whatever is there.
    Any,
}

struct Match<'a, 's, 't> {
    old: &'a Version<'s>,
    new: &'a Version<'t>,
    mine: &'a Mine,
    /// The words being looked for may say anything by now.
    any: Option<usize>,
}

impl Match<'_, '_, '_> {
    fn word(&self, a: usize, b: usize) -> bool {
        let (x, y) = (&self.old.scan.sites[a], &self.new.scan.sites[b]);
        self.any == Some(a) || x.value == y.value || self.mine.get(&a).is_some_and(|m| m.contains(&y.value))
    }

    fn same(&self, a: Range, b: Range) -> bool {
        let (x, y) = (self.old.text(a), self.new.text(b));
        x.words.len() == y.words.len() && x.shape == y.shape && x.words.iter().zip(&y.words).all(|(i, j)| self.word(*i, *j))
    }

    /// The same, or a large part of the page of which little has changed.
    fn alike(&self, a: Range, b: Range) -> bool {
        if self.same(a, b) {
            return true;
        }
        let (x, y) = (self.old.text(a), self.new.text(b));
        let parts = |t: &Text| t.shape.split('<').map(String::from).collect::<Vec<_>>();
        let (p, q) = (parts(&x), parts(&y));
        // Its own opening tag comes first, and that has to be the same.
        if p.get(..2) != q.get(..2) || x.words.len() + p.len() < 12 {
            return false;
        }
        let mut left = q.clone();
        let kept = p.iter().filter(|s| left.iter().position(|l| l == *s).map(|i| left.swap_remove(i)).is_some()).count();
        let mut words = y.words.clone();
        let said = x.words.iter().filter(|i| words.iter().position(|j| self.word(**i, *j)).map(|k| words.swap_remove(k)).is_some()).count();
        (kept + said) * 4 >= (p.len().max(q.len()) + x.words.len().max(y.words.len())) * 3
    }

    fn steps(&self, a: &[Step], b: &[Step], near: Near) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|s| match s {
                (Step::Code(x), Step::Code(y)) => self.same(*x, *y),
                (Step::Name(x), Step::Name(y)) => x == y,
                (Step::Among(..), Step::Among(..)) if near == Near::Any => true,
                (Step::Among(p, i), Step::Among(q, j)) => {
                    let speaks = |v: &Version, r: &&Range| !v.quiet(**r);
                    let sides = [
                        (p[..*i].iter().rev().find(|r| speaks(self.old, r)), &q[..*j], q[..*j].iter().rev().find(|r| speaks(self.new, r))),
                        (p[i + 1..].iter().find(|r| speaks(self.old, r)), &q[j + 1..], q[j + 1..].iter().find(|r| speaks(self.new, r))),
                    ];
                    sides.into_iter().enumerate().all(|(n, (was, side, now))| match (near, was, now) {
                        // What stands before something often says what it is. What's added after the last one doesn't.
                        (_, None, None) | (Near::Side, None, _) => true,
                        (Near::Next, None, Some(_)) => n == 1,
                        (Near::Next, Some(x), Some(y)) => self.alike(*x, *y),
                        (Near::Side, Some(x), _) => side.iter().any(|y| self.alike(*x, *y)),
                        _ => false,
                    })
                }
                _ => false,
            })
    }
}

enum Frame {
    /// An element or a fragment: its opening tag, and its children.
    Tag {
        whole: Range,
        open: Range,
        children: Rc<Vec<Range>>,
    },
    Array {
        whole: Range,
        items: Rc<Vec<Range>>,
    },
    /// A function, and the statements of its body. An arrow with no braces has one.
    Function {
        whole: Range,
        name: Option<String>,
        body: Vec<Range>,
    },
    /// Something with a name: a constant, a class, or a part of a class.
    Named {
        whole: Range,
        name: String,
        value: Range,
    },
    /// A statement at the top of the file.
    Top(Range),
}

struct Walk<'s> {
    source: &'s str,
    stack: Vec<Frame>,
    elements: HashMap<u32, Spot>,
    objects: Vec<Spot>,
    next: u32,
}

impl Walk<'_> {
    fn spot(&self, own: Range) -> Spot {
        let mut steps = vec![];
        let mut at = own;
        let around = |steps: &mut Vec<Step>, whole: Range, at: Range| {
            steps.push(Step::Code((whole.0, at.0)));
            steps.push(Step::Code((at.1, whole.1)));
        };
        let inside = |r: &Range, at: Range| r.0 <= at.0 && at.1 <= r.1;
        let outermost = self.stack.iter().position(|f| matches!(f, Frame::Function { .. }));
        for (depth, f) in self.stack.iter().enumerate().rev() {
            match f {
                Frame::Tag { whole, open, children } => {
                    if at == *whole {
                        continue;
                    }
                    match children.iter().position(|c| inside(c, at)) {
                        Some(i) => {
                            around(&mut steps, children[i], at);
                            steps.push(Step::Among(children.clone(), i));
                            steps.push(Step::Code(*open));
                        }
                        None => around(&mut steps, *open, at),
                    }
                    at = *whole;
                }
                Frame::Array { whole, items } => {
                    let Some(i) = items.iter().position(|c| inside(c, at)) else { continue };
                    around(&mut steps, items[i], at);
                    steps.push(Step::Among(items.clone(), i));
                    at = *whole;
                }
                // The parameters and the other statements of a component change often, and say little about which part of it this is.
                Frame::Function { whole, name, body } if Some(depth) == outermost => {
                    if let Some(s) = body.iter().find(|s| inside(s, at)) {
                        around(&mut steps, *s, at);
                    }
                    steps.extend(name.clone().map(Step::Name));
                    at = *whole;
                }
                Frame::Function { .. } => {}
                Frame::Named { whole, name, value } => {
                    if outermost.is_some_and(|o| depth > o) {
                        continue;
                    }
                    if inside(value, at) {
                        around(&mut steps, *value, at);
                    }
                    steps.push(Step::Name(name.clone()));
                    at = *whole;
                }
                // Whatever has no name is known by all of it.
                Frame::Top(whole) => {
                    if !steps.iter().any(|s| matches!(s, Step::Name(_))) {
                        around(&mut steps, *whole, at);
                    }
                }
            }
        }
        Spot { own, steps }
    }

    fn items<'a, 'b: 'a>(&self, children: impl Iterator<Item = &'a JSXChild<'b>>) -> Rc<Vec<Range>> {
        let blank = |c: &JSXChild| matches!(c, JSXChild::Text(t) if self.source[t.span.start as usize..t.span.end as usize].trim().is_empty());
        Rc::new(children.filter(|c| !blank(c)).map(|c| range(c.span())).collect())
    }

    fn frame(&self, kind: AstKind) -> Option<Frame> {
        let key = |k: &PropertyKey| self.source[k.span().start as usize..k.span().end as usize].to_string();
        Some(match kind {
            AstKind::JSXElement(e) => Frame::Tag { whole: range(e.span), open: range(e.opening_element.span), children: self.items(e.children.iter()) },
            AstKind::JSXFragment(e) => Frame::Tag { whole: range(e.span), open: range(e.opening_fragment.span), children: self.items(e.children.iter()) },
            AstKind::ArrayExpression(e) => Frame::Array { whole: range(e.span), items: Rc::new(e.elements.iter().map(|x| range(x.span())).collect()) },
            AstKind::Function(f) => Frame::Function {
                whole: range(f.span),
                name: f.id.as_ref().map(|i| i.name.to_string()),
                body: f.body.iter().flat_map(|b| b.statements.iter()).map(|s| range(s.span())).collect(),
            },
            AstKind::ArrowFunctionExpression(f) => Frame::Function {
                whole: range(f.span),
                name: None,
                body: match &f.body {
                    ArrowFunctionBody::FunctionBody(b) => b.statements.iter().map(|s| range(s.span())).collect(),
                    b => vec![range(b.span())],
                },
            },
            AstKind::VariableDeclarator(d) => {
                let init = d.init.as_ref()?;
                let name = d.id.get_binding_identifiers().iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(",");
                Frame::Named { whole: range(d.span), name, value: range(init.span()) }
            }
            AstKind::Class(c) => Frame::Named { whole: range(c.span), name: c.id.as_ref().map_or_else(String::new, |i| i.name.to_string()), value: (0, 0) },
            AstKind::MethodDefinition(m) => Frame::Named { whole: range(m.span), name: key(&m.key), value: range(m.value.span) },
            AstKind::PropertyDefinition(p) => Frame::Named { whole: range(p.span), name: key(&p.key), value: range(p.value.as_ref()?.span()) },
            _ => return None,
        })
    }
}

impl<'a> Visit<'a> for Walk<'_> {
    fn visit_program(&mut self, it: &Program<'a>) {
        for s in &it.body {
            self.stack.push(Frame::Top(range(s.span())));
            self.visit_statement(s);
            self.stack.pop();
        }
    }
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::JSXElement(e) => {
                let ord = self.next;
                self.next += 1;
                let s = self.spot(range(e.span));
                self.elements.insert(ord, s);
            }
            AstKind::ObjectExpression(o) => {
                let s = self.spot(range(o.span));
                self.objects.push(s);
            }
            _ => {}
        }
        if let Some(f) = self.frame(kind) {
            self.stack.push(f);
        }
    }
    fn leave_node(&mut self, kind: AstKind<'a>) {
        let framed = match kind {
            AstKind::JSXElement(_) | AstKind::JSXFragment(_) | AstKind::ArrayExpression(_) => true,
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) | AstKind::Class(_) | AstKind::MethodDefinition(_) => true,
            AstKind::VariableDeclarator(d) => d.init.is_some(),
            AstKind::PropertyDefinition(p) => p.value.is_some(),
            _ => false,
        };
        if framed {
            self.stack.pop();
        }
    }
}
