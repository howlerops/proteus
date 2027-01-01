//! The gate's own copy of the repo. Nothing in it is ever run from here.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use proteus_core::Files;

thread_local! {
    static TROUBLE: RefCell<Option<anyhow::Error>> = const { RefCell::new(None) };
}
/// Whether any file asked for on this thread since the last call couldn't be read. Reading a file can
/// only answer "it isn't there", so whoever keeps or sends what was worked out from one asks here first.
pub fn trouble() -> Result<()> {
    TROUBLE.take().map_or(Ok(()), Err)
}
fn note(e: anyhow::Error) {
    TROUBLE.with_borrow_mut(|t| _ = t.get_or_insert(e));
}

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
        cmd.args(args).envs(env.iter().copied()).env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C");
        cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().context("starting git")?;
        let stdin = child.stdin.take();
        let done = Arc::new(AtomicBool::new(false));
        if matches!(args.first(), Some(&"fetch" | &"push")) {
            give_up(child.id(), done.clone());
        }
        // Written while the answer is read, or both sides could wait on each other. If git stops early,
        // its own words say more than the broken pipe.
        let out = std::thread::scope(|s| {
            if let (Some(mut to), Some(i)) = (stdin, input) {
                s.spawn(move || _ = to.write_all(i));
            }
            child.wait_with_output()
        });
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

    /// Nothing if the file isn't there or isn't text. [`trouble`] says whether it couldn't be read.
    pub fn read(&self, commit: &str, path: &str) -> Option<String> {
        self.read_all(commit, &[path]).map_err(note).ok()?.pop()?
    }

    /// Many files at once, in the order they were asked for.
    pub fn read_all(&self, commit: &str, paths: &[&str]) -> Result<Vec<Option<String>>> {
        let ask: String = paths.iter().map(|p| format!("{commit}:{}\n", p.replace('\n', "/"))).collect();
        let all = self.run(&["cat-file", "--batch"], Some(ask.as_bytes()), &[])?;
        let mut rest = &all[..];
        let odd = || anyhow!("git cat-file gave an odd answer");
        let mut out = vec![];
        for p in paths {
            let end = rest.iter().position(|b| *b == b'\n').ok_or_else(odd)?;
            let head = String::from_utf8_lossy(&rest[..end]).into_owned();
            rest = &rest[end + 1..];
            if head.ends_with(" missing") {
                out.push(None);
                continue;
            }
            let mut f = head.split(' ').skip(1);
            let (kind, size) = (f.next().ok_or_else(odd)?, f.next().and_then(|n| n.parse::<usize>().ok()).ok_or_else(odd)?);
            let body = rest.get(..size).ok_or_else(odd)?;
            rest = rest.get(size + 1..).ok_or_else(odd)?;
            out.push((kind == "blob" && !p.contains('\n')).then(|| String::from_utf8(body.to_vec()).ok()).flatten());
        }
        Ok(out)
    }

    /// Which of these a commit doesn't have.
    pub fn missing<'a>(&self, commit: &str, paths: &'a [String]) -> Result<Vec<&'a str>> {
        let all = String::from_utf8(self.run(&["ls-tree", "-r", "--name-only", "-z", "--full-tree", commit], None, &[])?)?;
        let all: HashSet<&str> = all.split('\0').collect();
        Ok(paths.iter().map(String::as_str).filter(|p| !all.contains(p)).collect())
    }

    /// The folder that holds `.git`, for a folder anywhere inside it.
    pub fn top(&self) -> Option<PathBuf> {
        self.text(&["rev-parse", "--show-toplevel"]).ok().filter(|t| !t.is_empty()).map(PathBuf::from)
    }

    pub fn fetch(&self, remote: &str, branch: &str) -> Result<String> {
        self.run(&["fetch", "--quiet", "--no-tags", "--end-of-options", remote, &format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}")], None, &[])?;
        self.resolve(&format!("refs/remotes/{remote}/{branch}"))
    }

    /// The commit that `b` left `a` at. Nothing if they share no history, or if there's more than one answer.
    pub fn fork(&self, a: &str, b: &str) -> Result<Option<String>> {
        let out = Command::new("git").arg("-C").arg(&self.dir).args(["merge-base", "--all", a, b]).output()?;
        // It says "none" with 1, and says nothing then. Anything else went wrong.
        ensure!(
            out.status.success() || (out.status.code() == Some(1) && out.stderr.is_empty()),
            "git merge-base: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        let all = String::from_utf8(out.stdout)?;
        let mut lines = all.lines();
        Ok(lines.next().filter(|_| lines.next().is_none()).map(String::from))
    }

    /// Files that differ between two commits, with the mode each has afterwards.
    pub fn changed(&self, a: &str, b: &str) -> Result<Vec<(String, String)>> {
        // Said in full, because the repo's own settings could hide a submodule that moved.
        let args = ["diff-tree", "-r", "--raw", "--no-renames", "--no-abbrev", "--ignore-submodules=none", "-z", "--end-of-options", a, b, "--"];
        let raw = String::from_utf8(self.run(&args, None, &[])?)?;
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

    /// A commit for each step, one on top of the other. Only plain files can be touched. One process
    /// makes them all, so the work grows with the changes and not with the size of the repo.
    pub fn commits(&self, parent: &str, steps: &[Step], who: (&str, &str)) -> Result<Vec<String>> {
        if steps.is_empty() {
            return Ok(vec![]);
        }
        let paths: BTreeSet<&str> = steps.iter().flat_map(|s| s.files.keys().map(String::as_str)).collect();
        // With every folder above, so that a link in place of one is noticed.
        let all: BTreeSet<&str> = paths.iter().flat_map(|p| p.match_indices('/').map(|(i, _)| &p[..i]).chain([*p])).collect();
        let mut modes = HashMap::new();
        for part in all.iter().copied().collect::<Vec<_>>().chunks(500) {
            let args: Vec<&str> = ["ls-tree", "-t", "-z", "--full-tree", parent, "--"].into_iter().chain(part.iter().copied()).collect();
            for e in String::from_utf8(self.run(&args, None, &[])?)?.split_terminator('\0') {
                let (meta, path) = e.split_once('\t').context("git ls-tree gave an odd answer")?;
                modes.insert(path.to_string(), meta.split(' ').next().unwrap_or("").to_string());
            }
        }
        for p in &all {
            let mode = modes.get(*p).map(String::as_str);
            let fine = if paths.contains(p) { matches!(mode, None | Some("100644" | "100755")) } else { matches!(mode, None | Some("040000")) };
            ensure!(fine, "{p} isn't a plain file");
        }

        let clean = |s: &str| s.chars().filter(|c| !c.is_control() && !"<>".contains(*c)).collect::<String>();
        let quoted = |p: &str| format!("\"{}\"", p.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"));
        // It needs a name to work on, which is gone again at the end.
        let name = format!("refs/proteus/{}", crate::auth::random());
        let mut say = String::new();
        for (i, s) in steps.iter().enumerate() {
            let n = i + 1;
            say += &format!(
                "commit {name}\nmark :{n}\nauthor {} <{}> now\ncommitter Proteus <proteus@localhost> now\ndata {}\n{}\n",
                clean(who.0),
                clean(who.1),
                s.message.len(),
                s.message
            );
            if i == 0 {
                say += &format!("from {parent}\n");
            }
            for (path, text) in &s.files {
                match text {
                    Some(t) => {
                        let mode = modes.get(path).map_or("100644", String::as_str);
                        say += &format!("M {mode} inline {}\ndata {}\n{t}\n", quoted(path), t.len());
                    }
                    None => say += &format!("D {}\n", quoted(path)),
                }
            }
            say += &format!("\nget-mark :{n}\n");
        }
        say += &format!("reset {name}\nfrom {}\n\ndone\n", "0".repeat(parent.len()));
        let made = String::from_utf8(self.run(&["fast-import", "--quiet", "--done", "--date-format=now"], Some(say.as_bytes()), &[])?)?;
        let made: Vec<String> = made.lines().map(String::from).collect();
        ensure!(made.len() == steps.len(), "git fast-import made {} commits instead of {}", made.len(), steps.len());
        Ok(made)
    }

    /// Creates a branch on the remote, or moves one of ours that still is at `was`. Says no if anyone
    /// else has made, moved or removed it.
    pub fn push(&self, remote: &str, commit: &str, branch: &str, was: Option<&str>) -> Result<bool> {
        let to = format!("refs/heads/{branch}");
        let lease = format!("--force-with-lease={to}:{}", was.unwrap_or(""));
        match self.run(&["push", "--quiet", &lease, "--end-of-options", remote, &format!("{commit}:{to}")], None, &[]) {
            Ok(_) => Ok(true),
            Err(e) if e.to_string().contains("(stale info)") => Ok(false),
            Err(e) => Err(e),
        }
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

/// Nothing if it isn't there or isn't text.
pub fn on_disk(path: &Path) -> Result<Option<String>> {
    use std::io::ErrorKind::{InvalidData, IsADirectory, NotADirectory, NotFound};
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if matches!(e.kind(), NotFound | NotADirectory | IsADirectory | InvalidData) => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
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

/// One commit to be made. Files with no text are removed.
pub struct Step {
    pub files: BTreeMap<String, Option<String>>,
    pub message: String,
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
    /// Reads these in one go, for a list with many files.
    pub fn warm(&self, paths: &BTreeSet<&str>) -> Result<()> {
        let mut cache = self.cache.write().expect("no panics while held");
        let need: Vec<&str> = paths.iter().copied().filter(|p| self.allowed.contains(*p) && !cache.contains_key(*p)).collect();
        if !self.commit.is_empty() && !need.is_empty() {
            let texts = self.repo.read_all(&self.commit, &need)?;
            cache.extend(need.iter().map(|p| p.to_string()).zip(texts));
        }
        Ok(())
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
        // An answer Git or the disk couldn't give is never kept, so the next request asks again.
        let text =
            if self.commit.is_empty() { on_disk(&self.repo.dir.join(path)) } else { self.repo.read_all(&self.commit, &[path]).map(|mut t| t.pop().flatten()) };
        let text = text.map_err(note).ok()?;
        self.cache.write().expect("no panics while held").insert(path.into(), text.clone());
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "user.name=Dev", "-c", "user.email=dev@example.com"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().into()
    }
    fn repo(files: &[(&str, &str)]) -> (tempfile::TempDir, Repo, String) {
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-q", "-b", "main"]);
        for (p, t) in files {
            std::fs::create_dir_all(d.path().join(p).parent().unwrap()).unwrap();
            std::fs::write(d.path().join(p), t).unwrap();
        }
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["commit", "-qm", "First"]);
        let r = Repo { dir: d.path().into() };
        let head = r.resolve("HEAD").unwrap();
        (d, r, head)
    }

    #[test]
    fn a_file_that_couldnt_be_read_isnt_one_that_is_missing() {
        let (d, r, head) = repo(&[("a.ts", "one\n"), ("b/c d.ts", "two"), ("pic", "")]);
        std::fs::write(d.path().join("pic"), [0xff, 0xfe, 0xfd]).unwrap();
        git(d.path(), &["commit", "-qam", "Second"]);
        let head2 = r.resolve("HEAD").unwrap();
        let got = r.read_all(&head2, &["a.ts", "none.ts", "b/c d.ts", "b", "pic", "a.ts\nb"]).unwrap();
        assert_eq!(got, [Some("one\n".into()), None, Some("two".into()), None, None, None]);
        assert!(trouble().is_ok());

        let all: Arc<HashSet<String>> = Arc::new(["a.ts".into(), "none.ts".into()].into());
        let snap = Snapshot::new(r.clone(), head.clone(), all.clone());
        // Git fails for a moment.
        let away = d.path().with_extension("away");
        std::fs::rename(d.path().join(".git"), &away).unwrap();
        assert_eq!((snap.read("a.ts"), snap.read("none.ts")), (None, None));
        assert!(trouble().is_err());
        assert!(trouble().is_ok(), "said once");
        assert!(r.read(&head, "a.ts").is_none() && trouble().is_err());
        std::fs::rename(&away, d.path().join(".git")).unwrap();
        // Nothing of that was kept.
        assert_eq!(snap.read("a.ts").as_deref(), Some("one\n"));
        assert!(snap.read("none.ts").is_none() && trouble().is_ok());
    }

    #[test]
    fn one_commit_for_each_step_and_plain_files_only() {
        let (d, r, head) = repo(&[("a.ts", "one\n"), ("run.sh", "x"), ("dir/b.ts", "b"), ("real/c.ts", "c")]);
        std::os::unix::fs::symlink("real", d.path().join("link")).unwrap();
        std::os::unix::fs::symlink("a.ts", d.path().join("l.ts")).unwrap();
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["update-index", "--chmod=+x", "run.sh"]);
        git(d.path(), &["commit", "-qm", "Links"]);
        let head = (r.resolve("HEAD").unwrap(), head).0;
        let step = |files: &[(&str, Option<&str>)], message: &str| Step {
            files: files.iter().map(|(p, t)| (p.to_string(), t.map(String::from))).collect(),
            message: message.into(),
        };
        let odd = "say \"hi\" \\ é.ts";
        let steps = [
            step(&[("a.ts", Some("two\n")), ("run.sh", Some("y"))], "First\n\nMore.\n"),
            step(&[("a.ts", Some("three, no end")), (odd, Some("")), ("dir/b.ts", None)], "Second\n"),
        ];
        let made = r.commits(&head, &steps, ("Ana Ní", "ana@example.com")).unwrap();
        assert_eq!(made.len(), 2);
        assert_eq!(
            git(d.path(), &["log", "--format=%s|%an|%ae|%cn", &format!("{head}..{}", made[1])]),
            "Second|Ana Ní|ana@example.com|Proteus\nFirst|Ana Ní|ana@example.com|Proteus"
        );
        assert_eq!(r.read_all(&made[0], &["a.ts", "run.sh", "dir/b.ts"]).unwrap(), [Some("two\n".into()), Some("y".into()), Some("b".into())]);
        assert_eq!(
            r.read_all(&made[1], &["a.ts", odd, "dir/b.ts", "real/c.ts"]).unwrap(),
            [Some("three, no end".into()), Some("".into()), None, Some("c".into())]
        );
        assert!(git(d.path(), &["ls-tree", &made[1], "run.sh"]).starts_with("100755"));
        assert_eq!(git(d.path(), &["for-each-ref", "--format=%(refname)"]), "refs/heads/main", "no name is left behind");
        assert!(r.commits(&head, &[], ("a", "b")).unwrap().is_empty());
        // Through a link, over one, or in place of a folder.
        for p in ["l.ts", "link/c.ts", "dir", "a.ts/x"] {
            assert!(r.commits(&head, &[step(&[(p, Some("x"))], "No")], ("a", "b")).is_err(), "{p}");
        }
    }

    #[test]
    fn a_branch_is_only_moved_from_where_we_left_it() {
        let (d, r, head) = repo(&[("a.ts", "one")]);
        let far = tempfile::tempdir().unwrap();
        git(far.path(), &["init", "-q", "--bare"]);
        git(d.path(), &["remote", "add", "origin", far.path().to_str().unwrap()]);
        let step = |t: &str| [Step { files: [("a.ts".to_string(), Some(t.to_string()))].into(), message: "x".into() }];
        let (one, two) = (r.commits(&head, &step("1"), ("a", "b")).unwrap().remove(0), r.commits(&head, &step("2"), ("a", "b")).unwrap().remove(0));
        assert!(r.push("origin", &one, "proteus/x", None).unwrap());
        assert!(!r.push("origin", &two, "proteus/x", None).unwrap(), "one with that name is there");
        assert!(!r.push("origin", &two, "proteus/x", Some(&two)).unwrap(), "someone moved it");
        assert!(r.push("origin", &two, "proteus/x", Some(&one)).unwrap());
        r.unpush("origin", "proteus/x").unwrap();
        assert!(!r.push("origin", &one, "proteus/x", Some(&two)).unwrap(), "someone removed it");
        std::fs::remove_dir_all(far.path()).unwrap();
        assert!(r.push("origin", &one, "proteus/x", None).is_err());
    }
}
