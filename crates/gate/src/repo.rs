//! The gate's own copy of the repo. Nothing in it is ever run from here.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, bail, ensure};
use proteus_core::Files;

#[derive(Debug, Clone)]
pub struct Repo {
    pub dir: PathBuf,
}

impl Repo {
    fn run(&self, args: &[&str], input: Option<&[u8]>, env: &[(&str, &str)]) -> Result<Vec<u8>> {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.dir);
        // Hooks and file filters in the repo are other people's code.
        cmd.args(["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgSign=false"]);
        cmd.args(args).envs(env.iter().copied()).env("GIT_TERMINAL_PROMPT", "0");
        cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn()?;
        if let Some(i) = input {
            child.stdin.take().expect("piped").write_all(i)?;
        }
        let done = Arc::new(AtomicBool::new(false));
        if matches!(args.first(), Some(&"fetch" | &"push")) {
            give_up(child.id(), done.clone());
        }
        let out = child.wait_with_output();
        done.store(true, Ordering::Relaxed);
        let out = out?;
        if !out.status.success() {
            bail!("git {}: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(out.stdout)
    }
    fn text(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8(self.run(args, None, &[])?)?.trim().to_string())
    }

    pub fn resolve(&self, name: &str) -> Result<String> {
        ensure!(!name.starts_with('-'), "not a commit");
        self.text(&["rev-parse", "--verify", "--end-of-options", &format!("{name}^{{commit}}")])
    }

    pub fn read(&self, commit: &str, path: &str) -> Option<String> {
        String::from_utf8(self.run(&["cat-file", "blob", &format!("{commit}:{path}")], None, &[]).ok()?).ok()
    }

    pub fn fetch(&self, remote: &str, branch: &str) -> Result<String> {
        self.run(&["fetch", "--quiet", "--no-tags", "--end-of-options", remote, &format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}")], None, &[])?;
        self.resolve(&format!("refs/remotes/{remote}/{branch}"))
    }

    /// Files that differ between two commits, with the mode each has afterwards.
    pub fn changed(&self, a: &str, b: &str) -> Result<Vec<(String, String)>> {
        let raw = String::from_utf8(self.run(&["diff", "--raw", "--no-renames", "--no-abbrev", "-z", "--end-of-options", a, b, "--"], None, &[])?)?;
        let mut parts = raw.split('\0');
        let mut out = vec![];
        while let (Some(meta), Some(path)) = (parts.next().filter(|m| !m.is_empty()), parts.next()) {
            let mut f = meta.split(' ');
            let (old, new) = (f.next().unwrap_or("").trim_start_matches(':'), f.next().unwrap_or(""));
            out.push((path.to_string(), if old == new { new.to_string() } else { format!("{old}>{new}") }));
        }
        Ok(out)
    }

    /// Writes every file of a commit into an empty folder.
    pub fn write_out(&self, commit: &str, to: &Path) -> Result<()> {
        let tmp = tempdir()?;
        let (index, to) = (tmp.0.join("index"), to.to_string_lossy());
        let index = index.to_string_lossy();
        self.run(&["read-tree", commit], None, &[("GIT_INDEX_FILE", index.as_ref())])?;
        self.run(
            &["checkout-index", "--all", "--force", &format!("--prefix={to}/")],
            None,
            &[("GIT_INDEX_FILE", index.as_ref()), ("GIT_WORK_TREE", to.as_ref())],
        )?;
        Ok(())
    }

    /// Combines two versions of a text that both started from `base`. Nothing if they touch the same lines.
    pub fn merge(a: &str, base: &str, b: &str) -> Result<Option<String>> {
        let tmp = tempdir()?;
        for (name, text) in [("a", a), ("base", base), ("b", b)] {
            std::fs::write(tmp.0.join(name), text)?;
        }
        let out = Command::new("git").args(["merge-file", "-p", "a", "base", "b"]).current_dir(&tmp.0).output()?;
        match out.status.code() {
            Some(0) => Ok(Some(String::from_utf8(out.stdout)?)),
            Some(n) if n < 128 => Ok(None),
            _ => bail!("git merge-file: {}", String::from_utf8_lossy(&out.stderr).trim()),
        }
    }

    /// A commit on top of `parent`. Files with no text are removed. Only plain files can be touched.
    pub fn commit(&self, parent: &str, files: &BTreeMap<String, Option<String>>, message: &str, who: (&str, &str)) -> Result<String> {
        let tmp = tempdir()?;
        let index = tmp.0.join("index");
        let index = index.to_string_lossy();
        let env = [("GIT_INDEX_FILE", index.as_ref())];
        self.run(&["read-tree", parent], None, &env)?;
        for (path, text) in files {
            let entry = self.text(&["ls-tree", parent, "--", path])?;
            let mode = entry.split(' ').next().filter(|m| !m.is_empty()).unwrap_or("100644");
            ensure!(mode == "100644" || mode == "100755", "{path} isn't a plain file");
            let Some(text) = text else {
                self.run(&["update-index", "--force-remove", "--", path], None, &env)?;
                continue;
            };
            let blob = String::from_utf8(self.run(&["hash-object", "-w", "--stdin"], Some(text.as_bytes()), &[])?)?;
            self.run(&["update-index", "--add", "--cacheinfo", &format!("{mode},{},{path}", blob.trim())], None, &env)?;
        }
        let tree = String::from_utf8(self.run(&["write-tree"], None, &env)?)?;
        let id = [("GIT_AUTHOR_NAME", who.0), ("GIT_AUTHOR_EMAIL", who.1), ("GIT_COMMITTER_NAME", "Proteus"), ("GIT_COMMITTER_EMAIL", "proteus@localhost")];
        Ok(String::from_utf8(self.run(&["commit-tree", tree.trim(), "-p", parent, "-F", "-"], Some(message.as_bytes()), &id)?)?.trim().to_string())
    }

    /// Creates a branch on the remote. Refuses if one with that name is already there.
    pub fn push(&self, remote: &str, commit: &str, branch: &str) -> Result<()> {
        let to = format!("refs/heads/{branch}");
        self.run(&["push", "--quiet", &format!("--force-with-lease={to}:"), "--end-of-options", remote, &format!("{commit}:{to}")], None, &[])?;
        Ok(())
    }

    /// Takes back a branch that was pushed a moment ago.
    pub fn unpush(&self, remote: &str, branch: &str) -> Result<()> {
        self.run(&["push", "--quiet", "--end-of-options", remote, &format!(":refs/heads/{branch}")], None, &[])?;
        Ok(())
    }
}

/// A remote that doesn't answer must not hold a person's list for good.
fn give_up(pid: u32, done: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        for _ in 0..600 {
            std::thread::sleep(Duration::from_millis(100));
            if done.load(Ordering::Relaxed) {
                return;
            }
        }
        if let Some(p) = rustix::process::Pid::from_raw(pid as i32) {
            let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
        }
    });
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn tempdir() -> Result<Temp> {
    let d = std::env::temp_dir().join(format!("proteus-{}", crate::auth::random()));
    std::fs::create_dir(&d)?;
    Ok(Temp(d))
}

/// The files of one commit, limited to those the editor build was made from.
pub struct Snapshot {
    pub repo: Repo,
    /// Empty when reading the working folder, which only local mode does.
    pub commit: String,
    allowed: Arc<HashSet<String>>,
    cache: RwLock<HashMap<String, Option<String>>>,
}

impl Snapshot {
    pub fn new(repo: Repo, commit: String, allowed: Arc<HashSet<String>>) -> Self {
        Self { repo, commit, allowed, cache: RwLock::default() }
    }
    /// The same files as they were in another commit. A file the new build dropped can still be asked for.
    pub fn at(&self, commit: &str) -> Self {
        Self::new(self.repo.clone(), commit.into(), self.allowed.clone())
    }
}

impl Files for Snapshot {
    fn read(&self, path: &str) -> Option<String> {
        if !self.allowed.contains(path) {
            return None;
        }
        if let Some(hit) = self.cache.read().expect("no panics while held").get(path) {
            return hit.clone();
        }
        let text = if self.commit.is_empty() { std::fs::read_to_string(self.repo.dir.join(path)).ok() } else { self.repo.read(&self.commit, path) };
        self.cache.write().expect("no panics while held").insert(path.into(), text.clone());
        text
    }
}
