//! Turns chosen changes into one branch and one pull request.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use proteus_core::{Change, ChangeSet, Edit, Files, Level, Policy, Rendered, Status, View, classify, plain};
use serde_json::{Value, json};

use crate::{
    ask::{Ask, apply},
    auth::{Person, random},
    repo::{Repo, Snapshot, Step as Commit, trouble},
    store::{Left, List, branch},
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
impl Stop {
    /// With what a developer needs to know, which only goes to the log.
    pub fn because(self, why: impl std::fmt::Display + Send + Sync + 'static) -> anyhow::Error {
        anyhow::Error::new(self).context(why)
    }
}

const ALREADY: &str = "Someone has already made these changes. You'll see them once they're live.";

pub struct Done {
    pub id: String,
    pub branch: String,
    /// The pull request. Without a code host there is only the branch.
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
    /// someone has changed the same words. `keep` notes the branch once it's there, before anyone is
    /// asked to look at it, so that trying again doesn't leave another one behind.
    #[allow(clippy::too_many_arguments)]
    pub fn send(
        &self,
        live: &Deployed,
        list: &List,
        pick: &[u32],
        views: &[View],
        who: &Person,
        still: &dyn Fn() -> bool,
        keep: &dyn Fn(Left) -> Result<()>,
    ) -> Result<Done> {
        let mut set = list.set.clone();
        set.changes.retain(|c| pick.contains(&c.id) && c.sent.is_none());
        let asks: Vec<&Ask> = list.asks.iter().filter(|a| pick.contains(&a.id) && a.to_go()).collect();
        ensure!(!set.changes.is_empty() || !asks.is_empty(), Stop("Pick at least one change to send.".into()));
        ensure!(
            set.changes.iter().all(|c| c.status == Status::Ready),
            Stop("Someone else changed one of these too. Choose which to use on the site first.".into())
        );

        let picked = set.changes.len() + asks.len();
        let tip = self.repo.fetch(&self.remote, &self.branch).context("the newest code couldn't be fetched")?;
        let newest = Snapshot::new(self.repo.clone(), tip.clone(), live.allowed.clone());
        let paths = set.changes.iter().map(|c| c.edit.at().path.as_str()).collect();
        newest.warm(&paths)?;
        live.base.warm(&paths)?;
        trouble()?;
        set.rebase(&tip, live.base, &newest, live.policy);
        ensure!(!set.changes.is_empty() || !asks.is_empty(), Stop(ALREADY.into()));
        if let Some(c) = set.changes.iter().find(|c| c.status != Status::Ready) {
            let mine = match &c.edit {
                Edit::Words { to, .. } => format!("“{}”", short(to)),
                Edit::Look { look, .. } => format!("your {}", look.to_lowercase()),
            };
            // Without anything there now, it was something around it that changed.
            let same = match (&c.status, &c.edit) {
                (Status::Clash { now: Some(_) }, Edit::Words { .. }) => "the same words",
                (Status::Clash { now: Some(_) }, _) => "the same style",
                _ => "that part of the page",
            };
            let next = if picked > 1 { "Untick it to send the rest." } else { "You'll be asked about it once theirs is live." };
            bail!(Stop(format!("A developer just changed {same}, so {mine} can't go yet. {next}")));
        }

        // Each step starts from the one before, so a long list costs no more for each change than a short one.
        let mut shown = Rendered::default();
        let mut steps = vec![];
        for c in &set.changes {
            let one = ChangeSet { changes: vec![c.clone()], ..ChangeSet::new(&*tip) }.render(&shown.over(&newest), live.policy, None);
            ensure!(one.skipped.is_empty(), Stop(format!("A developer just changed that part too, so this can't go yet: {}.", title(c))));
            let files = one.files.iter().filter(|(p, t)| shown.over(&newest).read(p).as_ref() != Some(t)).map(|(p, t)| (p.clone(), Some(t.clone()))).collect();
            steps.push(Commit { files, message: inert(&format!("{}\n\nMade on {} with Proteus.\n", title(c), line(&c.route))) });
            shown.files.extend(one.files);
        }
        // Requests go on last, one commit each, so a reviewer can tell an AI's work from the rest.
        let words = steps.len();
        let mut now: BTreeMap<String, Option<String>> = shown.files.into_iter().map(|(p, t)| (p, Some(t))).collect();
        for a in &asks {
            let read = |p: &str| now.get(p).cloned().unwrap_or_else(|| self.repo.read(&tip, p));
            let mut files = BTreeMap::new();
            apply(&a.pieces, &mut files, &read)?;
            files.retain(|p, t| read(p) != *t);
            if files.is_empty() {
                continue;
            }
            now.extend(files.clone());
            let then: String = a.replies.iter().map(|r| format!("Then: {}\n", line(r))).collect();
            let message = inert(&format!("{}\n\n{then}Asked for on {} with Proteus. An AI agent wrote this change.\n", short(&a.text), line(&a.route)));
            steps.push(Commit { files, message });
        }
        ensure!(!steps.is_empty(), Stop(ALREADY.into()));
        // Nothing worked out from a file that couldn't be read goes any further.
        trouble()?;
        let made = self.repo.commits(&tip, &steps, (&who.name, &who.email))?;

        // Check the finished branch from Git itself, not from what we meant to write.
        let end = if words == 0 { &tip } else { &made[words - 1] };
        let level = check(&self.repo, &tip, end, live.policy)?;
        ensure!(level.level <= Level::Looks, "the branch holds more than words and styles: {}", level.why.unwrap_or_default());
        for i in words..steps.len() {
            let before = if i == 0 { &tip } else { &made[i - 1] };
            let real: BTreeSet<String> = self.repo.changed(before, &made[i])?.into_iter().map(|x| x.0).collect();
            ensure!(real.iter().eq(steps[i].files.keys()), "the branch holds more than the request changed");
        }
        trouble()?;

        // Fetching can take a while. Someone removed in the meantime sends nothing.
        ensure!(still(), "{} may no longer send", who.email);
        let commit = made.last().context("checked above")?.clone();
        let id = match &list.left {
            Some(l) if self.repo.push(&self.remote, &commit, &branch(&l.id), Some(&l.commit)).context("the branch couldn't be pushed")? => l.id.clone(),
            _ => {
                let id = random().chars().filter(char::is_ascii_alphanumeric).take(8).collect::<String>().to_lowercase();
                ensure!(
                    self.repo.push(&self.remote, &commit, &branch(&id), None).context("the branch couldn't be pushed")?,
                    "there already is a branch {}",
                    branch(&id)
                );
                id
            }
        };
        let name = branch(&id);
        if !still() {
            self.repo.unpush(&self.remote, &name)?;
            bail!("{} was removed while sending", who.email);
        }
        if let Err(e) = keep(Left { id: id.clone(), commit }) {
            // Or each try would leave one more that nobody knows of.
            self.repo.unpush(&self.remote, &name)?;
            return Err(e);
        }
        let picked = self.named(live, views, views.iter().filter(|v| set.changes.iter().any(|c| c.id == v.id)))?;
        let url = match &self.host {
            Host::None => None,
            Host::Github { api, repo, token } => {
                let title = match (&picked[..], &asks[..]) {
                    ([_], []) => title(&set.changes[0]),
                    ([], [a]) => short(&a.text),
                    (_, []) => format!("{} changes to words and looks", picked.len()),
                    _ => format!("{} changes, some written by an AI", picked.len() + asks.len()),
                };
                Some(open_pull_request(api, repo, token, &inert(&title), &name, &self.branch, &body(&picked, &asks, who))?)
            }
        };
        Ok(Done { id, branch: name, url })
    }

    /// What goes in the pull request. The page says what an element says, and that may be a customer's
    /// name, so only words that are in the code, or that this person wrote, go any further.
    fn named<'a>(&self, live: &Deployed, all: &[View], picked: impl Iterator<Item = &'a View>) -> Result<Vec<View>> {
        let mut picked: Vec<View> = picked.cloned().collect();
        if picked.iter().any(|v| v.label.is_some()) {
            let paths: Vec<&str> = live.allowed.iter().map(String::as_str).collect();
            let code = self.repo.read_all(&live.base.commit, &paths)?;
            let code: Vec<String> = code.into_iter().flatten().map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
            for v in &mut picked {
                v.label = v.label.take().filter(|l| {
                    let l = l.trim_end_matches('…');
                    code.iter().any(|t| t.contains(l)) || all.iter().any(|x| plain(&x.to, 2000).contains(l))
                });
            }
        }
        Ok(picked)
    }
}

pub struct Checked {
    pub level: Level,
    pub why: Option<String>,
}

/// The same check a pipeline runs with `proteus-gate check`: what merging `b` into `a` would change.
/// Whatever was merged into `a` in the meantime isn't part of it.
pub fn check(repo: &Repo, a: &str, b: &str, policy: &Policy) -> Result<Checked> {
    let mut level = Level::None;
    let Some(a) = repo.fork(a, b)? else {
        return Ok(Checked { level: Level::Code, why: Some("there's no single commit these two branched from. Bring the branch up to date first".into()) });
    };
    for (path, mode) in repo.changed(&a, b)? {
        let code = |why: &str| Ok(Checked { level: Level::Code, why: Some(format!("{path}: {why}")) });
        if mode.contains('>') {
            return code("a file was added, removed or changed type");
        }
        // A link and a submodule keep their mode when they're pointed somewhere else.
        if mode != "100644" && mode != "100755" {
            return code("not a plain file");
        }
        if !["ts", "tsx", "js", "jsx", "mjs", "mts"].iter().any(|x| path.ends_with(&format!(".{x}"))) {
            return code("not a source file");
        }
        let (Some(x), Some(y)) = (repo.read(&a, &path), repo.read(b, &path)) else { return code("not text") };
        match classify(&x, &y, &path, policy) {
            Ok(d) if d.level == Level::Code => return code(d.why.unwrap_or("code changed")),
            Ok(d) => level = level.max(d.level),
            Err(e) => return code(&e.to_string()),
        }
    }
    Ok(Checked { level, why: None })
}

fn line(s: &str) -> String {
    plain(s, 200)
}
pub fn short(s: &str) -> String {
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

/// Titles and commits have no code spans. GitHub reads "fixes #12" there as an order to close it, and "@name" as
/// a call to that person, so a space goes after whatever starts one.
fn inert(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s.chars().peekable();
    while let Some(c) = rest.next() {
        out.push(c);
        let cut = match c {
            '@' | '#' => true,
            '-' => out.len() >= 3 && out.is_char_boundary(out.len() - 3) && out[out.len() - 3..].eq_ignore_ascii_case("gh-"),
            ':' => rest.peek() == Some(&'/'),
            _ => false,
        };
        if cut && rest.peek().is_some_and(|n| !n.is_whitespace()) {
            out.push(' ');
        }
    }
    out
}

/// Other people's words go in code spans, so they can't tag anyone or draw links.
fn code_span(s: &str) -> String {
    let s = line(s).replace('|', "\\|");
    let longest = s.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if s.starts_with('`') || s.ends_with('`') { " " } else { "" };
    format!("{fence}{pad}{s}{pad}{fence}")
}

fn body(views: &[View], asks: &[&Ask], who: &Person) -> String {
    let who = code_span(&who.name);
    let mut out = String::new();
    if !asks.is_empty() {
        out.push_str(&format!("{who} asked for this on the live page, and **an AI agent wrote the code**. Nobody has read the code yet.\n\n"));
        for a in asks {
            let then: String = a.replies.iter().map(|r| format!(", then {}", code_span(r))).collect();
            // Not what it said, which may hold something from a record after all.
            let error = if a.report.is_empty() { "" } else { "It's about an error that the page recorded. " };
            out.push_str(&format!("- On {}: {}{then}. {error}They looked at the result in a locked preview.\n", code_span(&a.route), code_span(&a.text)));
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
            let on = v.label.as_ref().map(|l| format!(" of {}", code_span(l))).unwrap_or_default();
            let look = v.look.as_ref().map(|l| format!("{l}{on}: ")).unwrap_or_default();
            let shared = if v.shared { " (shared with other apps)" } else { "" };
            out.push_str(&format!("| {} | {look}{} | {look}{}{shared} |\n", code_span(&v.route), code_span(&v.from), code_span(&v.to)));
        }
        out.push('\n');
    }
    out.push_str("One commit for each change. Sent with Proteus.\n");
    out
}

fn open_pull_request(api: &str, repo: &str, token: &PathBuf, title: &str, head: &str, base: &str, body: &str) -> Result<String> {
    // The log gets GitHub's own words. The person gets a true sentence, and what to do.
    let stop = |log: String, why: &str| {
        eprintln!("{head} was pushed, but there is no pull request for it: {log}");
        anyhow::Error::new(Stop(format!(
            "Nobody has been asked to check this yet, because {why}. Your changes are still in your list. Tell a developer, and press Send again once it's fixed."
        )))
    };
    let token = fs::read_to_string(token).map_err(|e| stop(format!("reading the GitHub token: {e}"), "this site's sign-in at GitHub is missing"))?;
    let agent: ureq::Agent =
        ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(20))).max_redirects(0).build().into();
    let pulls = format!("{}/repos/{repo}/pulls", api.trim_end_matches('/'));
    let bearer = format!("Bearer {}", token.trim());
    let away = |e: ureq::Error| stop(e.to_string(), "GitHub didn't answer");
    let read = |mut res: axum::http::Response<ureq::Body>| -> (u16, Value) {
        let v = res.body_mut().with_config().limit(1024 * 1024).read_json().unwrap_or_default();
        (res.status().as_u16(), v)
    };
    let (status, mut v) = read(
        agent
            .post(&pulls)
            .header("authorization", &bearer)
            .header("accept", "application/vnd.github+json")
            .header("user-agent", "proteus-gate")
            .send_json(json!({ "title": title, "head": head, "base": base, "body": body }))
            .map_err(away)?,
    );
    if !(200..300).contains(&status) {
        let said = format!("GitHub answered {status}: {}", told(&v));
        // It may have opened one before, and its answer got lost.
        if status == 422 {
            let owner = repo.split('/').next().unwrap_or("");
            let open = agent
                .get(format!("{pulls}?state=open&head={owner}:{head}"))
                .header("authorization", &bearer)
                .header("accept", "application/vnd.github+json")
                .header("user-agent", "proteus-gate");
            v = open.call().map(read).ok().filter(|(s, _)| *s == 200).map(|(_, v)| v[0].clone()).unwrap_or_default();
        }
        if status != 422 || v["head"]["ref"] != head {
            return Err(stop(
                said,
                match status {
                    401 => "GitHub no longer accepts this site's sign-in",
                    403 => "GitHub doesn't let this site open requests there",
                    404 => "GitHub can't find the project, or doesn't let this site see it",
                    422 => "GitHub turned the request down",
                    _ => "GitHub had a problem",
                },
            ));
        }
    }
    let url = v["html_url"].as_str().unwrap_or("");
    if !(url.starts_with("https://") || url.starts_with("http://127.0.0.1")) {
        return Err(stop("GitHub's answer had no link, or an odd one".into(), "GitHub's answer made no sense"));
    }
    Ok(url.into())
}

/// What GitHub said went wrong, on one short line.
fn told(v: &Value) -> String {
    let mut out = v["message"].as_str().unwrap_or("no reason given").to_string();
    if !v["errors"].is_null() {
        out += &format!(" {}", v["errors"]);
    }
    line(&out)
}

#[cfg(test)]
mod tests {
    use super::code_span;

    #[test]
    fn words_cannot_leave_their_code_span() {
        assert_eq!(code_span("hi"), "`hi`");
        assert_eq!(code_span("a ` b"), "``a ` b``");
        assert_eq!(code_span("`@someone`"), "`` `@someone` ``");
        assert_eq!(code_span("a|b\nc"), "`a\\|b c`");
    }
}
