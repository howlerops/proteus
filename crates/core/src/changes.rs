//! A person's list of changes that nobody else has seen yet.
//!
//! Each change says what it does to which string, not which bytes it replaced. Rebuilding the
//! list from the deployed files is how undo, sending some, and moving to a new release all work.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{EditError, Level, Loc, Place, Policy, classify, scan, set_look, set_words};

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

/// Applies one edit, then proves from the two versions that it did no more than it said.
fn apply(source: &str, edit: &Edit, policy: &Policy) -> Result<String, EditError> {
    let path = &edit.at().path;
    let s = scan(source, path, policy)?;
    let out = match edit {
        Edit::Words { at, from, to } => {
            let site = s.at(at).filter(|x| x.value == *from).ok_or(EditError::Gone)?;
            set_words(source, site, to)?
        }
        Edit::Look { at, look, to, .. } => {
            let ord = at.ord.ok_or(EditError::Gone)?;
            if s.element(ord).map(|e| &e.name) != at.tag.as_ref() {
                return Err(EditError::Gone);
            }
            set_look(source, &s, ord, policy, look, to.as_deref())?
        }
    };
    if classify(source, &out, path, policy)?.level > edit.level() {
        return Err(EditError::NotAllowed);
    }
    Ok(out)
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
        for c in &self.changes {
            if c.status != Status::Ready || pick.is_some_and(|p| !p.contains(&c.id)) {
                continue;
            }
            let path = &c.edit.at().path;
            let Some(src) = out.files.get(path).cloned().or_else(|| base.read(path)) else {
                out.skipped.push((c.id, EditError::Gone));
                continue;
            };
            match apply(&src, &c.edit, policy) {
                Ok(next) => _ = out.files.insert(path.clone(), next),
                Err(e) => out.skipped.push((c.id, e)),
            }
        }
        out
    }

    /// Adds an edit made on the version the person is looking at. A second edit of the same text
    /// replaces the first, and putting the original back removes it. Returns the change, if one is left.
    pub fn add(&mut self, mut edit: Edit, route: &str, base: &impl Files, policy: &Policy) -> Result<Option<u32>, EditError> {
        let shown = self.render(base, policy, None);
        let src = shown.over(base).read(&edit.at().path).ok_or(EditError::Gone)?;
        // `from` is what the page says is there now. Never take it on trust.
        let s = scan(&src, &edit.at().path, policy)?;
        match &mut edit {
            Edit::Words { at, from, to } => {
                let site = s.at(at).filter(|x| x.value == *from).ok_or(EditError::Gone)?;
                *to = to.split_whitespace().collect::<Vec<_>>().join(" ");
                if site.value == *to {
                    return Ok(None);
                }
            }
            Edit::Look { at, look, from, .. } => {
                let look = policy.look(look).ok_or(EditError::NotAllowed)?;
                let on: Vec<&str> = s.sites.iter().filter(|x| x.ord == at.ord && x.place == Place::Class).flat_map(|x| x.value.split_whitespace()).collect();
                *from = look.options.iter().rev().find(|o| on.contains(&o.class.as_str())).map(|o| o.class.clone());
            }
        }
        apply(&src, &edit, policy)?;

        let twin = self.changes.iter().position(|c| c.status == Status::Ready && c.edit.same_target(&edit));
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
            return Ok(Some(self.changes[i].id));
        }
        if matches!(&edit, Edit::Look { from, to, .. } if from == to) {
            return Ok(None);
        }
        let id = self.next.max(1);
        self.next = id + 1;
        self.changes.push(Change { id, edit, route: route.into(), status: Status::Ready, sent: None });
        Ok(Some(id))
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
        self.changes.retain_mut(|c| {
            let sent = c.sent.is_some();
            let path = c.edit.at().path.clone();
            let src = new.read(&path);
            let s = src.as_deref().and_then(|t| scan(t, &path, policy).ok());
            let was = old.read(&path).and_then(|t| scan(&t, &path, policy).ok());
            let Some(s) = s else {
                c.status = Status::Clash { now: None };
                return !sent;
            };
            match &mut c.edit {
                Edit::Words { at, from, to } => {
                    // Follow the text if other code moved around it.
                    let mut like = s.sites.iter().filter(|x| x.place == at.place && x.ord.and_then(|o| s.element(o)).map(|e| &e.name) == at.tag.as_ref());
                    let here = s.at(at);
                    let unmoved = was.as_ref().is_some_and(|w| w.sites.len() == s.sites.len() && w.elements.len() == s.elements.len());
                    let exact = |v: &str| {
                        let mut m = like.clone().filter(|x| x.value == v);
                        m.next().filter(|_| m.next().is_none())
                    };
                    if let Some(x) = here.filter(|x| x.value == *from).or_else(|| exact(from)) {
                        *at = s.loc(&path, x);
                        c.status = Status::Ready;
                        return true;
                    }
                    if here.is_some_and(|x| x.value == *to) || like.any(|x| x.value == *to) {
                        return false;
                    }
                    c.status = Status::Clash { now: here.filter(|_| unmoved).map(|x| x.value.clone()) };
                }
                Edit::Look { at, look, from, to } => {
                    let same = at.ord.and_then(|o| s.element(o)).is_some_and(|e| Some(&e.name) == at.tag.as_ref());
                    let shape = was.as_ref().is_some_and(|w| w.elements.iter().map(|e| &e.name).eq(s.elements.iter().map(|e| &e.name)));
                    if !same || !shape {
                        c.status = Status::Clash { now: None };
                        return !sent;
                    }
                    let on: Vec<&str> =
                        s.sites.iter().filter(|x| x.ord == at.ord && x.place == Place::Class).flat_map(|x| x.value.split_whitespace()).collect();
                    let now = policy.look(look).and_then(|l| l.options.iter().rev().find(|o| on.contains(&o.class.as_str()))).map(|o| o.class.clone());
                    if now == *to {
                        return false;
                    }
                    c.status = if now == *from { Status::Ready } else { Status::Clash { now } };
                }
            }
            // A reviewer may merge other words than the ones sent. Theirs are the last word.
            !(sent && c.status != Status::Ready)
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
        self.version += 1;
        true
    }
}
