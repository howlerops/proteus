//! Each person's list, one small file per person.

use std::{fs, path::PathBuf};

use anyhow::{Context, Result};
use proteus_core::{ChangeSet, View};
use serde::{Deserialize, Serialize};

use crate::{
    ask::Ask,
    auth::{digest, write_private},
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct List {
    pub set: ChangeSet,
    pub sends: Vec<Sent>,
    pub asks: Vec<Ask>,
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
}

pub struct Store(pub PathBuf);

impl Store {
    fn file(&self, email: &str) -> PathBuf {
        self.0.join("lists").join(format!("{}.json", digest(email)))
    }
    pub fn load(&self, email: &str) -> Result<List> {
        match fs::read(self.file(email)) {
            Ok(b) => serde_json::from_slice(&b).context("a saved list is damaged"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(List::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn save(&self, email: &str, list: &List) -> Result<()> {
        fs::create_dir_all(self.0.join("lists"))?;
        write_private(&self.file(email), &serde_json::to_vec(list)?)
    }
}
