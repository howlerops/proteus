//! Turns chosen changes into one branch and one pull request.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use proteus_core::{Change, Edit, Files, Level, Policy, Status, View, classify};
use serde_json::{Value, json};

use crate::{
    ask::{Ask, Step, apply},
    auth::{Person, random},
    repo::{Repo, Snapshot},
    store::List,
};

/// Where pull requests are opened.
#[derive(Debug, Clone)]
pub enum Host {
    /// Pushes the branch and stops there.
    None,
    Github {
        api: String,
        repo: String,
        token: PathBuf,
    },
}

pub struct Target {
    pub repo: Repo,
    pub remote: String,
    pub branch: String,
    pub host: Host,
}

/// Shown to the person as it is, so it says what to do next.
#[derive(Debug)]
pub struct Stop(pub String);
impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Stop {}

pub struct Done {
    pub id: String,
    pub branch: String,
    pub url: Option<String>,
}

/// The version people are editing.
pub struct Deployed<'a> {
    pub base: &'a Snapshot,
    pub allowed: &'a Arc<HashSet<String>>,
    pub policy: &'a Policy,
}

impl Target {
    /// The branch starts from the newest code, so the changes are moved there first, and stop if
    /// someone has changed the same words.
    pub fn send(&self, live: &Deployed, list: &List, pick: &[u32], views: &[View], who: &Person, still: &dyn Fn() -> bool) -> Result<Done> {
        let mut set = list.set.clone();
        set.changes.retain(|c| pick.contains(&c.id) && c.sent.is_none());
        let asks: Vec<&Ask> = list.asks.iter().filter(|a| pick.contains(&a.id) && a.step == Step::Kept && a.sent.is_none()).collect();
        ensure!(!set.changes.is_empty() || !asks.is_empty(), Stop("Pick at least one change to send.".into()));
        ensure!(set.changes.iter().all(|c| c.status == Status::Ready), Stop("Settle the flagged change first.".into()));

        let tip = self.repo.fetch(&self.remote, &self.branch).context("the newest code couldn't be fetched")?;
        let newest = Snapshot::new(self.repo.clone(), tip.clone(), live.allowed.clone());
        set.rebase(&tip, live.base, &newest, live.policy);
        ensure!(!set.changes.is_empty() || !asks.is_empty(), Stop("Someone has already made these changes. They'll show with the next release.".into()));
        if let Some(c) = set.changes.iter().find(|c| c.status != Status::Ready) {
            bail!(Stop(format!(
                "A developer has changed the same part since this version went live, so {} can't be sent yet. It will be flagged for you when the next version is out.",
                title(c)
            )));
        }

        let mut parent = tip.clone();
        let mut done = vec![];
        for c in &set.changes {
            let before = set.render(&newest, live.policy, Some(&done));
            done.push(c.id);
            let after = set.render(&newest, live.policy, Some(&done));
            ensure!(after.skipped.is_empty(), Stop(format!("{} doesn't fit the newest code.", title(c))));
            let files = after
                .files
                .into_iter()
                .filter(|(p, t)| before.files.get(p).cloned().or_else(|| newest.read(p)).as_ref() != Some(t))
                .map(|(p, t)| (p, Some(t)))
                .collect();
            let message = format!("{}\n\nMade on {} with Proteus.\n", title(c), line(&c.route));
            parent = self.repo.commit(&parent, &files, &message, (&who.name, &who.email))?;
        }
        // Check the finished branch from Git itself, not from what we meant to write.
        let level = check(&self.repo, &tip, &parent, live.policy)?;
        ensure!(level.level <= Level::Looks, "the branch holds more than words and styles: {}", level.why.unwrap_or_default());

        // Requests go on last, one commit each, so a reviewer can tell an AI's work from the rest.
        for a in &asks {
            let words = parent.clone();
            let read = |p: &str| self.repo.read(&words, p);
            let mut files = BTreeMap::new();
            apply(&a.pieces, &mut files, &read)?;
            files.retain(|p, t| read(p) != *t);
            if files.is_empty() {
                continue;
            }
            let message = format!("{}\n\nAsked for on {} with Proteus. An AI agent wrote this change.\n", short(&a.text), line(&a.route));
            parent = self.repo.commit(&words, &files, &message, (&who.name, &who.email))?;
            let made: BTreeSet<String> = self.repo.changed(&words, &parent)?.into_iter().map(|x| x.0).collect();
            ensure!(made.iter().eq(files.keys()), "the branch holds more than the request changed");
        }
        ensure!(parent != tip, Stop("Someone has already made these changes. They'll show with the next release.".into()));

        let id = random().chars().filter(char::is_ascii_alphanumeric).take(8).collect::<String>().to_lowercase();
        let branch = format!("proteus/{id}");
        // Fetching can take a while. Someone removed in the meantime sends nothing.
        ensure!(still(), "{} may no longer send", who.email);
        self.repo.push(&self.remote, &parent, &branch).context("the branch couldn't be pushed")?;
        if !still() {
            self.repo.unpush(&self.remote, &branch)?;
            bail!("{} was removed while sending", who.email);
        }
        let picked: Vec<&View> = views.iter().filter(|v| done.contains(&v.id)).collect();
        let url = match &self.host {
            Host::None => None,
            Host::Github { api, repo, token } => {
                let title = match (&picked[..], &asks[..]) {
                    ([_], []) => title(&set.changes[0]),
                    ([], [a]) => short(&a.text),
                    (_, []) => format!("{} changes to words and looks", picked.len()),
                    _ => format!("{} changes, some written by an AI", picked.len() + asks.len()),
                };
                Some(open_pull_request(api, repo, token, &title, &branch, &self.branch, &body(&picked, &asks, who))?)
            }
        };
        Ok(Done { id, branch, url })
    }
}

pub struct Checked {
    pub level: Level,
    pub why: Option<String>,
}

/// The same check a pipeline runs with `proteus-gate check`, on two commits.
pub fn check(repo: &Repo, a: &str, b: &str, policy: &Policy) -> Result<Checked> {
    let mut level = Level::None;
    for (path, mode) in repo.changed(a, b)? {
        let code = |why: &str| Ok(Checked { level: Level::Code, why: Some(format!("{path}: {why}")) });
        if mode.contains('>') {
            return code("a file was added, removed or changed type");
        }
        if !["ts", "tsx", "js", "jsx", "mjs", "mts"].iter().any(|x| path.ends_with(&format!(".{x}"))) {
            return code("not a source file");
        }
        let (Some(x), Some(y)) = (repo.read(a, &path), repo.read(b, &path)) else { return code("not text") };
        match classify(&x, &y, &path, policy) {
            Ok(d) if d.level == Level::Code => return code(d.why.unwrap_or("code changed")),
            Ok(d) => level = level.max(d.level),
            Err(e) => return code(&e.to_string()),
        }
    }
    Ok(Checked { level, why: None })
}

fn line(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}
fn short(s: &str) -> String {
    let s = line(s);
    if s.chars().count() > 40 { format!("{}…", s.chars().take(39).collect::<String>()) } else { s }
}

fn title(c: &Change) -> String {
    match &c.edit {
        Edit::Words { from, to, .. } => format!("Change “{}” to “{}”", short(from), short(to)),
        Edit::Look { look, to, .. } => match to {
            Some(t) => format!("Set {} to {t}", look.to_lowercase()),
            None => format!("Clear {}", look.to_lowercase()),
        },
    }
}

/// Other people's words go in code spans, so they can't tag anyone or draw links.
fn code_span(s: &str) -> String {
    let s = line(s).replace('|', "\\|");
    let longest = s.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if s.starts_with('`') || s.ends_with('`') { " " } else { "" };
    format!("{fence}{pad}{s}{pad}{fence}")
}

fn body(views: &[&View], asks: &[&Ask], who: &Person) -> String {
    let who = code_span(&who.name);
    let mut out = String::new();
    if !asks.is_empty() {
        out.push_str(&format!("{who} asked for this on the live page, and **an AI agent wrote the code**. They looked at the result in a locked preview, but nobody has read the code yet.\n\n"));
        for a in asks {
            out.push_str(&format!("- On {}: {}\n", code_span(&a.route), code_span(&a.text)));
            for p in &a.pieces {
                let what = match (&p.before, &p.after) {
                    (None, _) => "New file",
                    (_, None) => "Removes",
                    _ => "Changes",
                };
                out.push_str(&format!("  - {what} {}\n", code_span(&p.path)));
            }
        }
        out.push('\n');
    }
    if !views.is_empty() {
        out.push_str(&format!(
            "{who} made these on the live page. They change words and approved styles only, checked by comparing the code before and after.\n\n| Page | Before | After |\n| --- | --- | --- |\n"
        ));
        for v in views {
            let look = v.look.as_ref().map(|l| format!("{l}: ")).unwrap_or_default();
            let shared = if v.shared { " (shared with other apps)" } else { "" };
            out.push_str(&format!("| {} | {look}{} | {look}{}{shared} |\n", code_span(&v.route), code_span(&v.from), code_span(&v.to)));
        }
        out.push('\n');
    }
    out.push_str("One commit for each change. Sent with Proteus.\n");
    out
}

fn open_pull_request(api: &str, repo: &str, token: &PathBuf, title: &str, head: &str, base: &str, body: &str) -> Result<String> {
    let token = fs::read_to_string(token).context("the GitHub token couldn't be read")?;
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).max_redirects(0).build().into();
    let mut res = agent
        .post(format!("{}/repos/{repo}/pulls", api.trim_end_matches('/')))
        .header("authorization", format!("Bearer {}", token.trim()))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "proteus-gate")
        .send_json(json!({ "title": title, "head": head, "base": base, "body": body }))
        .context("the branch was pushed, but GitHub didn't open a pull request")?;
    let v: Value = res.body_mut().read_json()?;
    let url = v["html_url"].as_str().context("GitHub's answer had no link")?;
    ensure!(url.starts_with("https://") || url.starts_with("http://127.0.0.1"), "GitHub's answer had an odd link");
    Ok(url.into())
}

#[cfg(test)]
mod tests {
    use super::code_span;

    #[test]
    fn words_cannot_leave_their_code_span() {
        assert_eq!(code_span("hi"), "`hi`");
        assert_eq!(code_span("a ` b"), "``a ` b``");
        assert_eq!(code_span("`@someone`"), "`` `@someone` ``");
        assert_eq!(code_span("a|b\nc"), "`a\\|bc`");
    }
}
