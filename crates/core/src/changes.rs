//! A person's list of changes that nobody else has seen yet.
//!
//! Each change says what it does to which string, not which bytes it replaced. Rebuilding the
//! list from the deployed files is how undo, sending some, and moving to a new release all work.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
};

use serde::{Deserialize, Serialize};

use crate::{
    EditError, Level, Loc, Place, Policy, Scan,
    classify::compare,
    edit::{Classes, new_words, splice},
    place::{Goal, Mine, Version},
    scan,
    text::{carry, plain, same},
};

/// Read access to one version of the source.
pub trait Files {
    fn read(&self, path: &str) -> Option<String>;
}

impl Files for BTreeMap<String, String> {
    fn read(&self, path: &str) -> Option<String> {
        self.get(path).cloned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Edit {
    Words { at: Loc, from: String, to: String },
    Look { at: Loc, look: String, from: Option<String>, to: Option<String> },
}

impl Edit {
    pub fn at(&self) -> &Loc {
        match self {
            Self::Words { at, .. } | Self::Look { at, .. } => at,
        }
    }
    pub fn level(&self) -> Level {
        match self {
            Self::Words { .. } => Level::Words,
            Self::Look { .. } => Level::Looks,
        }
    }
    fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Words { at: a, .. }, Self::Words { at: b, .. }) => a == b,
            (Self::Look { at: a, look: x, .. }, Self::Look { at: b, look: y, .. }) => a.path == b.path && a.ord == b.ord && x == y,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "is")]
pub enum Status {
    Ready,
    /// The deployed version now says something else here.
    Clash {
        now: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub id: u32,
    pub edit: Edit,
    /// The page it was made on.
    pub route: String,
    pub status: Status,
    /// Set once it is in a pull request. It keeps showing to the person until the release has it.
    #[serde(default)]
    pub sent: Option<String>,
    /// Can't show in place. Nothing while nobody has worked it out, as in lists from before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cold: Option<bool>,
    /// What the element says, for a change to how it looks. The page's word for it, so only ever shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChangeSet {
    /// The deployed commit these were made on.
    pub base: String,
    /// Goes up with every edit, so the page and the gate can tell when they disagree.
    pub version: u64,
    pub next: u32,
    pub changes: Vec<Change>,
}

/// The files a list of changes produces, and any changes that no longer fit.
#[derive(Debug, Default)]
pub struct Rendered {
    pub files: BTreeMap<String, String>,
    pub skipped: Vec<(u32, EditError)>,
}

impl Rendered {
    pub fn over<'a, F: Files>(&'a self, base: &'a F) -> impl Files + 'a {
        struct Over<'a, F>(&'a BTreeMap<String, String>, &'a F);
        impl<F: Files> Files for Over<'_, F> {
            fn read(&self, path: &str) -> Option<String> {
                self.0.get(path).cloned().or_else(|| self.1.read(path))
            }
        }
        Over(&self.files, base)
    }
}

/// Applies edits to one file, then proves from the two versions that they did no more than they said.
/// Edits that no longer fit are left out and listed.
fn apply<'e>(source: &str, path: &str, edits: &[(u32, &'e Edit)], policy: &Policy) -> Result<(String, Vec<(u32, EditError)>), EditError> {
    let before = scan(source, path, policy)?;
    let mut skipped = vec![];
    // What each piece of the file is to become. Later edits build on earlier ones.
    let mut words: BTreeMap<usize, &'e str> = BTreeMap::new();
    let mut looks: BTreeMap<u32, Classes> = BTreeMap::new();
    let mut level = Level::None;
    for (id, edit) in edits {
        let mut one = || -> Result<(), EditError> {
            match edit {
                Edit::Words { at, from, to } => {
                    let i = before.find(at).ok_or(EditError::Gone)?;
                    if words.get(&i).copied().unwrap_or(&before.sites[i].value) != from {
                        return Err(EditError::Gone);
                    }
                    new_words(source, &before.sites[i], to)?;
                    words.insert(i, to);
                }
                Edit::Look { at, look, to, .. } => {
                    let ord = at.ord.ok_or(EditError::Gone)?;
                    if before.element(ord).map(|e| &e.name) != at.tag.as_ref() {
                        return Err(EditError::Gone);
                    }
                    let classes = match looks.remove(&ord) {
                        Some(c) => looks.entry(ord).or_insert(c),
                        None => looks.entry(ord).or_insert(Classes::of(&before, ord)?),
                    };
                    classes.set(policy, look, to.as_deref())?;
                }
            }
            Ok(())
        };
        match one() {
            Ok(()) => level = level.max(edit.level()),
            Err(e) => skipped.push((*id, e)),
        }
    }
    let mut with: Vec<(u32, u32, String)> = looks.values().flat_map(|c| c.write(source, &before)).collect();
    for (i, to) in &words {
        let s = &before.sites[*i];
        with.push((s.start, s.end, new_words(source, s, to)?));
    }
    let out = splice(source, with);
    let after = scan(&out, path, policy)?;
    if !proven((source, &before), (&out, &after), &words, &looks, level, policy) {
        // One of them did something else than it said. Taking them one by one shows which.
        if let [_] = edits {
            return Err(EditError::NotAllowed);
        }
        let (mut out, mut skipped) = (source.to_string(), vec![]);
        for e in edits {
            match apply(&out, path, &[*e], policy) {
                Ok((next, bad)) => (out, _) = (next, skipped.extend(bad)),
                Err(why) => skipped.push((e.0, why)),
            }
        }
        return Ok((out, skipped));
    }
    Ok((out, skipped))
}

/// Whether the new version holds exactly the words and looks that were asked for, and is otherwise the same.
fn proven(old: (&str, &Scan), new: (&str, &Scan), words: &BTreeMap<usize, &str>, looks: &BTreeMap<u32, Classes>, level: Level, policy: &Policy) -> bool {
    let (before, after) = (old.1, new.1);
    if old.0 != new.0 && compare(old, new, policy).level > level {
        return false;
    }
    let texts = |s: &Scan| -> Vec<usize> { (0..s.sites.len()).filter(|i| s.sites[*i].place != Place::Class).collect() };
    let (a, b) = (texts(before), texts(after));
    let said = a.len() == b.len()
        && a.iter().zip(&b).all(|(i, j)| {
            let (x, y) = (&before.sites[*i].text, &after.sites[*j].text);
            words.get(i).map_or(x == y, |to| {
                let (lead, trail) = (x.len() - x.trim_start().len(), x.trim_end().len());
                *y == format!("{}{}{}", &x[..lead], to.trim(), &x[trail..])
            })
        });
    let styled = before.elements.iter().all(|e| {
        let now = after.classes(e.ord).map(|s| s.value.split_whitespace().map(String::from).collect::<Vec<_>>());
        match looks.get(&e.ord) {
            Some(c) => now.filter(|t| !t.is_empty()).eq(c.strings.iter().filter(|t| !t.is_empty()).cloned()),
            None => now.eq(before.classes(e.ord).map(|s| s.value.split_whitespace().map(String::from).collect::<Vec<_>>())),
        }
    });
    said && styled
}

/// The files as a person's list has them, worked out one at a time as they're asked for.
pub(crate) struct Shown<'a, F> {
    pub set: &'a ChangeSet,
    pub base: &'a F,
    pub policy: &'a Policy,
    done: RefCell<HashMap<String, Option<String>>>,
}

impl<F: Files> Files for Shown<'_, F> {
    fn read(&self, path: &str) -> Option<String> {
        if let Some(hit) = self.done.borrow().get(path) {
            return hit.clone();
        }
        let text = self.set.render_file(path, self.base, self.policy, None).0.or_else(|| self.base.read(path));
        self.done.borrow_mut().insert(path.into(), text.clone());
        text
    }
}

impl ChangeSet {
    pub fn new(base: impl Into<String>) -> Self {
        Self { base: base.into(), next: 1, ..Self::default() }
    }

    pub fn get(&self, id: u32) -> Option<&Change> {
        self.changes.iter().find(|c| c.id == id)
    }

    /// Applies the ready changes, or only those in `pick`, to the deployed files.
    pub fn render(&self, base: &impl Files, policy: &Policy, pick: Option<&[u32]>) -> Rendered {
        let mut out = Rendered::default();
        let mut seen = HashSet::new();
        for c in &self.changes {
            let path = &c.edit.at().path;
            if seen.insert(path) {
                let (text, skipped) = self.render_file(path, base, policy, pick);
                out.files.extend(text.map(|t| (path.clone(), t)));
                out.skipped.extend(skipped);
            }
        }
        out
    }

    /// One file with its changes, if it has any.
    fn render_file(&self, path: &str, base: &impl Files, policy: &Policy, pick: Option<&[u32]>) -> (Option<String>, Vec<(u32, EditError)>) {
        let edits: Vec<(u32, &Edit)> = self
            .changes
            .iter()
            .filter(|c| c.edit.at().path == path && c.status == Status::Ready && pick.is_none_or(|p| p.contains(&c.id)))
            .map(|c| (c.id, &c.edit))
            .collect();
        if edits.is_empty() {
            return (None, vec![]);
        }
        let all = |e: EditError| (None, edits.iter().map(|(id, _)| (*id, e.clone())).collect());
        let Some(source) = base.read(path) else { return all(EditError::Gone) };
        match apply(&source, path, &edits, policy) {
            Ok((_, skipped)) if skipped.len() == edits.len() => (None, skipped),
            Ok((text, skipped)) => (Some(text), skipped),
            Err(e) => all(e),
        }
    }

    pub(crate) fn shown<'a, F: Files>(&'a self, base: &'a F, policy: &'a Policy) -> Shown<'a, F> {
        Shown { set: self, base, policy, done: RefCell::default() }
    }

    /// Adds an edit made on the version the person is looking at. A second edit of the same text
    /// replaces the first, and putting the original back removes it. Returns the change, if one is left.
    pub fn add(&mut self, mut edit: Edit, route: &str, base: &impl Files, policy: &Policy) -> Result<Option<u32>, EditError> {
        let path = edit.at().path.clone();
        let src = self.shown(base, policy).read(&path).ok_or(EditError::Gone)?;
        let twin = self.changes.iter().position(|c| c.status == Status::Ready && c.edit.same_target(&edit));
        // `from` is what the page says is there now. Never take it on trust.
        let s = scan(&src, &path, policy)?;
        match &mut edit {
            Edit::Words { at, from, to } => {
                // The page can't tell one kind of space from another, so the source's own words count.
                let site = s.at(at).filter(|x| same(&x.value, from)).ok_or(EditError::Gone)?;
                from.clone_from(&site.value);
                if same(from, to) {
                    return Ok(None);
                }
                let first = match twin.map(|i| &self.changes[i].edit) {
                    Some(Edit::Words { from, .. }) => from,
                    _ => &*from,
                };
                *to = if same(first, to) { first.clone() } else { carry(first, to) };
            }
            Edit::Look { at, look, from, .. } => {
                let look = policy.look(look).ok_or(EditError::NotAllowed)?;
                *from = at.ord.and_then(|o| look.on(&on(&s, o)));
            }
        }
        // It has to fit by itself, on what is there now.
        if let Some((_, why)) = apply(&src, &path, &[(0, &edit)], policy)?.1.pop() {
            return Err(why);
        }
        if twin.is_some_and(|i| self.changes[i].sent.is_some()) {
            return Err(EditError::OnItsWay);
        }
        self.version += 1;
        if let Some(i) = twin {
            let back = match (&mut self.changes[i].edit, edit) {
                (Edit::Words { from, to, .. }, Edit::Words { to: new, .. }) => {
                    *to = new;
                    from == to
                }
                (Edit::Look { from, to, .. }, Edit::Look { to: new, .. }) => {
                    *to = new;
                    from == to
                }
                _ => unreachable!("same_target matches kinds"),
            };
            if back {
                self.changes.remove(i);
                return Ok(None);
            }
            self.changes[i].cold = None;
            return Ok(Some(self.changes[i].id));
        }
        if matches!(&edit, Edit::Look { from, to, .. } if from == to) {
            return Ok(None);
        }
        let id = self.next.max(1);
        self.next = id + 1;
        self.changes.push(Change { id, edit, route: route.into(), status: Status::Ready, sent: None, cold: None, label: None });
        Ok(Some(id))
    }

    /// Notes what the element of a style change says, so that people can tell it from the others.
    pub fn label(&mut self, id: u32, text: &str) {
        let text = plain(text, 80);
        if let Some(c) = self.changes.iter_mut().find(|c| c.id == id && matches!(c.edit, Edit::Look { .. })).filter(|_| !text.is_empty()) {
            c.label = Some(text);
        }
    }

    pub fn undo(&mut self, id: u32) -> bool {
        let n = self.changes.len();
        self.changes.retain(|c| c.id != id);
        let gone = self.changes.len() != n;
        self.version += u64::from(gone);
        gone
    }

    /// Moves the list to a new release. Changes that already landed drop out, and ones whose
    /// text someone else has changed are kept aside until the person answers.
    pub fn rebase(&mut self, base: &str, old: &impl Files, new: &impl Files, policy: &Policy) {
        if self.base == base {
            return;
        }
        self.base = base.into();
        self.version += 1;
        let paths: HashSet<String> = self.changes.iter().map(|c| c.edit.at().path.clone()).collect();
        for path in paths {
            let (was, now) = (old.read(&path), new.read(&path));
            let was = was.as_deref().and_then(|t| Version::new(t, &path, policy).ok());
            let now = now.as_deref().and_then(|t| Version::new(t, &path, policy).ok());
            self.follow(&path, was.as_ref(), now.as_ref(), policy);
        }
    }

    /// Moves the changes in one file from its old version to its new one.
    fn follow(&mut self, path: &str, was: Option<&Version>, now: Option<&Version>, policy: &Policy) {
        // Some of this list may have landed while the rest hasn't.
        let mut mine = Mine::new();
        if let Some(was) = was {
            for c in &self.changes {
                if let Edit::Words { at, to, .. } = &c.edit
                    && at.path == path
                    && let Some(i) = was.scan.find(at)
                {
                    mine.entry(i).or_default().insert(to.clone());
                }
            }
        }
        self.changes.retain_mut(|c| {
            if c.edit.at().path != path {
                return true;
            }
            c.cold = None;
            let status = std::mem::replace(&mut c.status, Status::Clash { now: None });
            let landed = match (was, now) {
                // Lost once is lost for good: its position is from a version nobody has any more.
                (Some(was), Some(now)) if status != (Status::Clash { now: None }) => moved(c, &status, was, now, &mine, policy),
                _ => false,
            };
            // A reviewer may merge other words than the ones sent. Theirs are the last word.
            !landed && (c.sent.is_none() || c.status == Status::Ready)
        });
    }

    /// Answers a clash by putting the person's version on top of what is there now.
    pub fn keep_mine(&mut self, id: u32) -> bool {
        let Some(c) = self.changes.iter_mut().find(|c| c.id == id) else { return false };
        let Status::Clash { now } = &c.status else { return false };
        match (&mut c.edit, now.clone()) {
            (Edit::Words { from, .. }, Some(now)) => *from = now,
            (Edit::Look { from, .. }, now) if now.is_some() => *from = now,
            _ => return false,
        }
        c.status = Status::Ready;
        c.cold = None;
        self.version += 1;
        true
    }
}

/// The class names on an element.
fn on(s: &Scan, ord: u32) -> Vec<&str> {
    s.classes(ord).flat_map(|x| x.value.split_whitespace()).collect()
}

/// Points a change at the same place in a new version, and says what is there now. True if that is what was asked for.
fn moved(c: &mut Change, status: &Status, was: &Version, now: &Version, mine: &Mine, policy: &Policy) -> bool {
    let stays = was.same_source(now);
    let follow = |goal: Goal| if stays { Some(goal) } else { was.find(goal, now, mine) };
    let path = c.edit.at().path.clone();
    match &mut c.edit {
        Edit::Words { at, from, to } => {
            // What the list was last told stands there. If that's no longer so, the position can't be trusted either.
            let expected = if let Status::Clash { now: Some(n) } = status { n } else { &*from };
            let Some(i) = was.scan.find(at).filter(|i| was.scan.sites[*i].value == *expected) else { return false };
            let Some(site) = follow(Goal::Site(i)).and_then(|g| now.site(g)) else { return false };
            *at = now.scan.loc(&path, site);
            if site.value == *to {
                return true;
            }
            c.status = if site.value == *from { Status::Ready } else { Status::Clash { now: Some(site.value.clone()) } };
        }
        Edit::Look { at, look, from, to } => {
            let Some(look) = policy.look(look) else { return false };
            let Some(ord) = at.ord.filter(|o| was.scan.element(*o).map(|e| &e.name) == at.tag.as_ref()) else { return false };
            let expected = if let Status::Clash { now } = status { now } else { &*from };
            if look.on(&on(&was.scan, ord)) != *expected {
                return false;
            }
            let Some(Goal::Element(ord)) = follow(Goal::Element(ord)) else { return false };
            at.ord = Some(ord);
            let there = look.on(&on(&now.scan, ord));
            if there == *to {
                return true;
            }
            c.status = if there == *from { Status::Ready } else { Status::Clash { now: there } };
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// If the part that writes ever gets something wrong, the part that checks has to notice.
    #[test]
    fn a_result_that_is_not_what_was_said_is_refused() {
        let p = Policy::default();
        let src = "const A = () => <p title=\"One\" className=\"text-sm\">Two {n}</p>";
        let before = scan(src, "a.tsx", &p).unwrap();
        let two = before.sites.iter().position(|s| s.value == "Two").unwrap();
        let ok =
            |out: &str, level| proven((src, &before), (out, &scan(out, "a.tsx", &p).unwrap()), &BTreeMap::from([(two, "Three")]), &BTreeMap::new(), level, &p);
        assert!(ok(&src.replace("Two", "Three"), Level::Words));
        for bad in [
            src.replace("Two", "Tree"),
            src.replace("Two", "Three").replace("One", "Three"),
            src.replace("One", "Three"),
            src.replace("Two ", "Three"),
            src.replace("Two", "Three").replace("text-sm", "text-lg"),
            src.replace("Two", "Three").replace("{n}", "{m}"),
            src.replace("Two", "Three").replace("<p", "<b").replace("</p", "</b"),
            src.into(),
        ] {
            assert!(!ok(&bad, Level::Looks), "{bad}");
        }
    }
}
