//! What the editor in the page asks for, answered from the deployed files and one person's list.
//! The gate serves this over HTTP. The phone demo calls it directly.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::*;

/// Written by the Vite plugin next to the editor build.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Build {
    /// Differs between any two builds whose marks could mean different things.
    #[serde(default)]
    pub id: String,
    pub commit: String,
    /// The app's folder in the repo. Files outside it are shared with other apps.
    pub app: String,
    /// A mark's file number is its place in this list.
    pub files: Vec<String>,
    /// For each file, the files it imports.
    pub near: Vec<Vec<u32>>,
}

pub struct Desk<'a, F: Files> {
    pub build: &'a Build,
    pub base: &'a F,
    pub policy: &'a Policy,
}

/// One change, in words for the person who made it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub id: u32,
    pub kind: Level,
    pub from: String,
    pub to: String,
    pub look: Option<String>,
    pub route: String,
    /// Other apps use this file too.
    pub shared: bool,
    pub clash: Option<String>,
    pub path: String,
    pub sent: Option<String>,
    /// Can't show in place. It appears once a new build has it.
    pub cold: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Unshown {
    pub path: String,
    pub parts: Vec<String>,
}

impl<F: Files> Desk<'_, F> {
    fn shared(&self, path: &str) -> bool {
        !self.build.app.is_empty() && !path.starts_with(&format!("{}/", self.build.app))
    }

    pub fn inspect(&self, set: &ChangeSet, tap: &Tapped) -> Result<Value, String> {
        let shown = set.render(self.base, self.policy, None);
        let near = |p: &str| -> Vec<String> {
            let Some(i) = self.build.files.iter().position(|f| f == p) else { return vec![] };
            self.build.near.get(i).into_iter().flatten().filter_map(|j| self.build.files.get(*j as usize).cloned()).collect()
        };
        let i = inspect(tap, &shown.over(self.base), &self.build.files, &near, self.policy).map_err(|e| e.to_string())?;
        let shared = self.shared(&i.path);
        let mut v = serde_json::to_value(&i).map_err(|e| e.to_string())?;
        v["shared"] = shared.into();
        for (t, s) in v["texts"].as_array_mut().into_iter().flatten().zip(&i.texts) {
            if let TextState::Words { at, .. } = s {
                t["shared"] = self.shared(&at.path).into();
            }
        }
        Ok(v)
    }

    fn cold(&self, set: &ChangeSet, id: u32) -> bool {
        let alone = set.render(self.base, self.policy, Some(&[id]));
        alone.files.iter().any(|(path, after)| self.base.read(path).is_some_and(|b| patch(&b, after, path, 0, &[]).is_ok_and(|p| !p.cold.is_empty())))
    }

    pub fn views(&self, set: &ChangeSet) -> Vec<View> {
        set.changes
            .iter()
            .map(|c| {
                let path = c.edit.at().path.clone();
                let name = |look: &str, class: &Option<String>| -> String {
                    let l = self.policy.look(look);
                    class.as_ref().map_or_else(
                        || "None".into(),
                        |c| l.and_then(|l| l.options.iter().find(|o| o.class == *c)).map_or_else(|| c.clone(), |o| o.name.clone()),
                    )
                };
                let (from, to, look) = match &c.edit {
                    Edit::Words { from, to, .. } => (from.clone(), to.clone(), None),
                    Edit::Look { look, from, to, .. } => (name(look, from), name(look, to), Some(look.clone())),
                };
                let clash = match &c.status {
                    Status::Ready => None,
                    Status::Clash { now } => Some(now.clone().unwrap_or_default()),
                };
                View {
                    id: c.id,
                    kind: c.edit.level(),
                    from,
                    to,
                    look,
                    route: c.route.clone(),
                    shared: self.shared(&path),
                    clash,
                    path,
                    sent: c.sent.clone(),
                    cold: self.cold(set, c.id),
                }
            })
            .collect()
    }

    /// A script that brings a page showing the deployed version up to the person's own.
    /// `have` lists what the page has already swapped, by file, so undone edits are put back.
    pub fn script(&self, set: &ChangeSet, have: &BTreeMap<u32, Vec<String>>, without: Option<u32>) -> Result<(String, Vec<Unshown>), String> {
        let pick: Option<Vec<u32>> = without.map(|w| set.changes.iter().map(|c| c.id).filter(|i| *i != w).collect());
        let shown = set.render(self.base, self.policy, pick.as_deref());
        let number = |p: &String| self.build.files.iter().position(|f| f == p).map(|i| i as u32);
        let files: BTreeSet<u32> = shown.files.keys().filter_map(number).chain(have.keys().copied()).collect();
        let mut list = String::new();
        let mut cold = vec![];
        for i in files {
            let Some(path) = self.build.files.get(i as usize) else { continue };
            let Some(before) = self.base.read(path) else { continue };
            let after = shown.files.get(path).unwrap_or(&before);
            let p = patch(&before, after, path, i, have.get(&i).map_or(&[], Vec::as_slice)).map_err(|e| e.to_string())?;
            if !p.cold.is_empty() {
                cold.push(Unshown { path: path.clone(), parts: p.cold });
            }
            if !p.names.is_empty() {
                list.push_str(&format!("[{i},{},{},(S)=>{{{}\n}}],\n", json!(p.names), p.data, p.code));
            }
        }
        Ok((format!("(globalThis.__LEQ__??=[]).push([{},[{list}],{}]);globalThis.__LE__?.drain();\n", set.version, json!(self.build.id)), cold))
    }
}
