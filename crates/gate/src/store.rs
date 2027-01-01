//! Each person's list, one small file per person.

use std::{fs, path::PathBuf};

use anyhow::{Context, Result, ensure};
use proteus_core::{ChangeSet, View};
use serde::{Deserialize, Serialize};

use crate::{
    ask::{Ask, Step},
    auth::{digest, write_private},
    view,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct List {
    pub set: ChangeSet,
    pub sends: Vec<Sent>,
    pub asks: Vec<Ask>,
    /// A branch that was pushed and that nobody has been asked to look at yet. The next Send uses it again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<Left>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    pub id: String,
    pub commit: String,
}

pub fn branch(id: &str) -> String {
    format!("proteus/{id}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sent {
    pub id: String,
    pub at: u64,
    pub branch: String,
    /// The pull request, when a host opened one.
    pub url: Option<String>,
    pub changes: Vec<View>,
    /// Requests that went along, in the person's words.
    #[serde(default)]
    pub asks: Vec<String>,
    /// Something in it was changed again or taken back while it was on its way. Then nothing in the
    /// list says when all of it is live.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub loose: bool,
}
impl Sent {
    /// A short sentence for each thing in it.
    pub fn items(&self) -> Vec<String> {
        self.changes.iter().map(view::sentence).chain(self.asks.iter().map(|a| view::asked(a))).collect()
    }
}

impl List {
    /// Whether everything in a Send is on the site now.
    pub fn live(&self, s: &Sent) -> bool {
        let with = |sent: &Option<String>| sent.as_deref() == Some(&s.id);
        !s.loose && !self.set.changes.iter().any(|c| with(&c.sent)) && !self.asks.iter().any(|a| with(&a.sent))
    }
    /// Takes one thing that was sent, and isn't live, off the list. Its words can then be changed again.
    /// The pull request isn't touched: that's for whoever checks it.
    pub fn back(&mut self, id: u32) -> bool {
        let sent = if let Some(s) = self.set.get(id).and_then(|c| c.sent.clone()) {
            self.set.undo(id);
            s
        } else if let Some(i) = self.asks.iter().position(|a| a.id == id && a.sent.is_some()) {
            let a = self.asks.remove(i);
            self.set.version += 1;
            let s = a.sent.unwrap_or_default();
            if let Some(x) = self.sends.iter_mut().find(|x| x.id == s)
                && let Some(i) = x.asks.iter().position(|t| *t == a.text)
            {
                x.asks.remove(i);
            }
            s
        } else {
            return false;
        };
        if let Some(x) = self.sends.iter_mut().find(|x| x.id == sent) {
            x.changes.retain(|v| v.id != id);
        }
        self.sends.retain(|x| x.id != sent || !x.changes.is_empty() || !x.asks.is_empty());
        true
    }
}

pub struct Store(pub PathBuf);

impl Store {
    fn file(&self, email: &str) -> PathBuf {
        self.0.join("lists").join(format!("{}.json", digest(email)))
    }
    pub fn load(&self, email: &str) -> Result<List> {
        match fs::read(self.file(email)) {
            Ok(b) => {
                let v: serde_json::Value = serde_json::from_slice(&b).context("a saved list is damaged")?;
                // Parts may be missing from an older gate's list, though never the list itself.
                ensure!(v["set"].is_object(), "a saved list is damaged");
                let mut list: List = serde_json::from_value(v).context("a saved list is damaged")?;
                // An older gate let people add a result without looking at it.
                list.asks.iter_mut().filter(|a| a.step == Step::Kept && !a.seen && a.sent.is_none()).for_each(|a| a.step = Step::Ready);
                Ok(list)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(List::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn save(&self, email: &str, list: &List) -> Result<()> {
        crate::auth::private_dir(&self.0.join("lists"))?;
        write_private(&self.file(email), &serde_json::to_vec(list)?)
    }
}
