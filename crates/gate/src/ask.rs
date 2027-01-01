//! A request in plain words: an agent changes a copy of the code, the change is checked and built,
//! and the person looks at the result in the locked preview.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt::Write as _,
    fs,
    io::{Read, Seek, SeekFrom},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use proteus_core::{Files, Spot, describe};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    acp::{Agent, kill},
    auth::{Person, now, random},
    confine::{self, Bounds},
    http::Gate,
    repo::{Repo, trouble},
    send::Stop,
    store::List,
};

/// Set by whoever runs the gate, in a file outside the repo, because it names commands to run.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    /// Any agent that speaks the Agent Client Protocol over its input and output.
    pub agent: Vec<String>,
    /// Gets a fresh copy of the main branch ready, once per release. This is your own code, so it isn't confined.
    #[serde(default)]
    pub setup: Vec<String>,
    /// Builds the app with the change in it.
    pub build: Vec<String>,
    /// Where that build ends up, from the repo's root.
    pub out: PathBuf,
    /// More folders both may read, such as where Node and its packages live.
    #[serde(default)]
    pub read: Vec<PathBuf>,
    /// More variables for both. Everything else is kept from them.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// TCP ports the agent may connect to. The build gets none.
    #[serde(default = "https")]
    pub ports: Vec<u16>,
    /// Lets the agent use UDP, to anywhere. Only for agents that can't look up names without it.
    #[serde(default)]
    pub udp: bool,
    /// Memory for one agent or build, with everything it starts.
    #[serde(default = "four_gigabytes")]
    pub megabytes: u64,
    /// Turn off only if these commands start a container or machine of their own.
    #[serde(default = "yes")]
    pub confine: bool,
    #[serde(default = "ten")]
    pub minutes: f64,
    /// How many requests run together.
    #[serde(default = "two")]
    pub at_once: usize,
}
fn https() -> Vec<u16> {
    vec![443]
}
fn yes() -> bool {
    true
}
fn four_gigabytes() -> u64 {
    4096
}
fn ten() -> f64 {
    10.0
}
fn two() -> usize {
    2
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    Working,
    /// Built, and waiting for the person to look.
    Ready,
    /// In their list, to go with the next Send.
    Kept,
    Failed,
}

/// One file, before and after. Nothing on a side means it wasn't there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ask {
    pub id: u32,
    pub text: String,
    /// What they said after looking at earlier results, oldest first.
    #[serde(default)]
    pub replies: Vec<String>,
    /// The result the last reply is about. This one takes its place once it's ready.
    #[serde(default)]
    pub after: Option<u32>,
    pub route: String,
    pub at: u64,
    pub step: Step,
    /// Why it failed, or what the agent said about it.
    pub note: String,
    #[serde(default)]
    pub pieces: Vec<Piece>,
    #[serde(default)]
    pub sent: Option<String>,
    /// The person opened its preview.
    #[serde(default)]
    pub seen: bool,
}

impl Ask {
    /// In their list, to go with the next Send.
    pub fn to_go(&self) -> bool {
        self.step == Step::Kept && self.seen && self.sent.is_none()
    }
    pub fn view(&self) -> Value {
        json!({ "id": self.id, "text": self.text, "replies": self.replies, "after": self.after, "route": self.route, "step": self.step, "note": self.note, "files": self.pieces.len(), "sent": self.sent, "seen": self.seen })
    }
}

pub struct Asks {
    pub config: Config,
    dir: PathBuf,
    /// Requests being worked on, by person and number, with a way to stop each.
    running: Mutex<HashMap<(String, u32), Arc<AtomicBool>>>,
    slots: (Mutex<usize>, Condvar),
    /// Held while a release is being got ready.
    ready: Mutex<()>,
    /// Where the kernel can hold each run to its memory, if this machine lets the gate set that.
    group: Option<PathBuf>,
}

/// Folders that are made, not written, so changes there mean nothing.
const MADE: &[&str] = &["node_modules", ".git", "dist", "build", ".turbo", ".tanstack", ".cache", ".vite", "coverage"];
const KINDS: &[&str] = &["ts", "tsx", "js", "jsx", "mts", "mjs", "css", "graphql", "gql", "svg"];
/// What an agent may keep in its home folder between requests.
const HOME: u64 = 2 << 30;
const FILES: usize = 40;
const BYTES: usize = 512 * 1024;

impl Asks {
    pub fn open(config: Config, data: &Path) -> Result<Self> {
        ensure!(!config.agent.is_empty() && !config.build.is_empty(), "the ask file needs an agent and a build command");
        ensure!(config.out.is_relative() && !config.out.starts_with(".."), "`out` is a folder in the repo");
        ensure!(config.minutes > 0.0 && config.minutes <= 24.0 * 60.0, "`minutes` is more than none and less than a day");
        let dir = data.join("ask");
        crate::auth::private_dir(&dir)?;
        let dir = dir.canonicalize()?;
        let group = if config.confine { confine::group() } else { None };
        if config.confine {
            let b = Bounds { write: vec![], read: vec![], ports: vec![], udp: false, megabytes: config.megabytes, group: group.clone() };
            let ok = confine::command(&b, &["true".into()])?.stdin(Stdio::null()).status()?.success();
            ensure!(ok, "agents can't be confined on this machine, so requests stay off");
        }
        let slots = (Mutex::new(config.at_once.max(1)), Condvar::new());
        Ok(Self { config, dir, running: Mutex::default(), slots, ready: Mutex::default(), group })
    }

    /// Clears what's left over from a run that was cut off. Only for the one gate that is running.
    pub fn tidy(&self) {
        let _ = fs::remove_dir_all(self.dir.join("jobs"));
    }

    /// Looking up names takes a port too.
    fn agent_ports(&self) -> Vec<u16> {
        let p = &self.config.ports;
        if p.is_empty() { vec![] } else { p.iter().copied().chain([53]).collect() }
    }

    pub fn built(&self, who: &Person, id: u32) -> PathBuf {
        self.dir.join("out").join(format!("{}-{id}", who.key()))
    }
    /// The person's own home folder for the agent, which holds their own sign-in.
    pub fn home(&self, who: &Person) -> PathBuf {
        self.dir.join("home").join(who.key())
    }
    pub fn is_running(&self, who: &Person, id: u32) -> bool {
        self.running.lock().expect("no panics while held").contains_key(&(who.key(), id))
    }
    pub fn stop(&self, who: &Person, id: u32) {
        if let Some(s) = self.running.lock().expect("no panics while held").get(&(who.key(), id)) {
            s.store(true, Ordering::Relaxed);
        }
        let _ = fs::remove_dir_all(self.built(who, id));
    }

    /// Clean variables, and the limits. `write` is on top of the job's own folder for scratch files.
    fn command(&self, run: &[String], home: &Path, tmp: &Path, write: &Path, read: Option<&Path>, ports: Vec<u16>) -> Result<Command> {
        let mut c = if self.config.confine {
            let write = vec![write.to_path_buf(), home.to_path_buf(), tmp.to_path_buf()];
            let read = self.config.read.iter().cloned().chain(read.map(Path::to_path_buf)).collect();
            confine::command(
                &Bounds { write, read, udp: self.config.udp && !ports.is_empty(), ports, megabytes: self.config.megabytes, group: self.group.clone() },
                run,
            )?
        } else {
            let mut c = Command::new(&run[0]);
            c.args(&run[1..]);
            c
        };
        c.env_clear().env("HOME", home).env("TMPDIR", tmp).env("LANG", "C.UTF-8").env("CI", "1");
        // Names over TCP, which the limits cover.
        c.env("RES_OPTIONS", "use-vc");
        if let Some(p) = std::env::var_os("PATH") {
            c.env("PATH", p);
        }
        c.envs(&self.config.env);
        Ok(c)
    }

    /// A clean copy of one commit with its packages in place. Made once, then copied.
    fn base(&self, repo: &Repo, commit: &str) -> Result<PathBuf> {
        let _held = self.ready.lock().unwrap_or_else(|e| e.into_inner());
        let dir = self.dir.join("base").join(commit);
        let mark = dir.with_extension("ready");
        if mark.exists() {
            return Ok(dir);
        }
        // Only the newest release is worth keeping.
        let _ = fs::remove_dir_all(self.dir.join("base"));
        fs::create_dir_all(&dir)?;
        repo.write_out(commit, &dir)?;
        if let Some((name, args)) = self.config.setup.split_first() {
            let out = Command::new(name).args(args).current_dir(&dir).stdin(Stdio::null()).output().context("starting the setup command")?;
            ensure!(out.status.success(), "the setup command failed: {}", tail(&[out.stdout, out.stderr].concat()));
        }
        fs::write(mark, "")?;
        Ok(dir)
    }
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    let ok = Command::new("cp").args(["-a", "--reflink=auto", "--"]).args([from, to]).status()?.success();
    ensure!(ok, "copying {} failed", from.display());
    Ok(())
}

/// The same without the packages, which can be most of it: links to the ones already there take their
/// place. Only for a program the kernel keeps from writing there, or it could change them for everyone.
/// Never for a build, because the app's own packages are among them and must come from the copy.
fn copy_code(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let (kind, here, there) = (e.file_type()?, e.path(), to.join(e.file_name()));
        if kind.is_dir() && e.file_name() == "node_modules" {
            std::os::unix::fs::symlink(&here, there)?;
        } else if kind.is_dir() {
            copy_code(&here, &there)?;
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&here)?, there)?;
        } else {
            fs::copy(&here, there)?;
        }
    }
    Ok(())
}

fn tail(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    s.lines().rev().take(60).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")
}

/// Every written file below a folder, without following links.
fn walk(root: &Path) -> Result<BTreeMap<String, [u8; 32]>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        for e in fs::read_dir(root.join(&rel))? {
            let e = e?;
            let name = e.file_name();
            let path = rel.join(&name);
            let kind = e.file_type()?;
            if MADE.iter().any(|m| name == *m) {
                continue;
            }
            let shown = path.to_str().with_context(|| format!("{} has an odd name", path.display()))?.to_string();
            if kind.is_dir() {
                todo.push(path);
            } else if kind.is_file() {
                out.insert(shown, Sha256::digest(fs::read(root.join(&path))?).into());
            } else {
                // A link or a pipe. Marked so that a new one is noticed and refused.
                out.insert(shown, [0; 32]);
            }
            ensure!(out.len() < 200_000, "too many files");
        }
    }
    Ok(out)
}

/// The folders people's code lives in: each `src` the editor build was made from.
fn roots(files: &[String]) -> BTreeSet<String> {
    files
        .iter()
        .map(|f| {
            let parts: Vec<&str> = f.split('/').collect();
            let end = parts.iter().position(|p| *p == "src").map_or(parts.len() - 1, |i| i + 1);
            parts[..end].iter().map(|p| format!("{p}/")).collect::<String>()
        })
        // A file at the very top of the repo would otherwise open all of it.
        .filter(|r| !r.is_empty())
        .collect()
}

/// Why an agent may not change this file, if it may not.
fn off_limits(path: &str, roots: &BTreeSet<String>) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let kind = name.rsplit_once('.').map_or("", |x| x.1);
    !roots.iter().any(|r| path.starts_with(r.as_str()))
        || proteus_core::plain(path, 1000) != path
        || !KINDS.contains(&kind)
        || path.split('/').any(|p| p.starts_with('.') || p.is_empty())
        || name.contains(".config.")
        || name == "package.json"
}

/// Lines in a stylesheet that make the build load something else.
fn loads(css: &str) -> BTreeSet<&str> {
    css.split([';', '{', '}', '\n'])
        .map(str::trim)
        .filter(|l| ["@plugin", "@config", "@import", "@source", "@reference"].iter().any(|k| l.contains(k)))
        .collect()
}

/// What changed between two walks of the same folder, if all of it is allowed.
fn collect(dir: &Path, before: &BTreeMap<String, [u8; 32]>, texts: &dyn Fn(&str) -> Option<String>, roots: &BTreeSet<String>) -> Result<Vec<Piece>> {
    let after = walk(dir)?;
    let paths: BTreeSet<&String> = before.keys().chain(after.keys()).filter(|p| before.get(*p) != after.get(*p)).collect();
    // Made again by every build, so whatever an agent did to them doesn't matter.
    let paths: Vec<&String> = paths.into_iter().filter(|p| !p.contains(".gen.") && !p.ends_with(".tsbuildinfo")).collect();
    let refuse = |p: &str| Stop("This one needs a developer. Nothing changed.".into()).because(format!("only developers may change {p}"));
    ensure!(paths.len() <= FILES, Stop(BIG.into()).because(format!("it changed too many files: {}", paths.len())));
    let mut out = vec![];
    for p in paths {
        if off_limits(p, roots) || after.get(p).is_some_and(|h| *h == [0; 32]) || before.get(p).is_some_and(|h| *h == [0; 32]) {
            bail!(refuse(p));
        }
        let new = match after.get(p) {
            None => None,
            Some(_) => {
                let b = read_plain(&dir.join(p))?;
                ensure!(b.len() <= BYTES, Stop(BIG.into()).because(format!("it made {p} too big")));
                Some(String::from_utf8(b).map_err(|_| refuse(p))?)
            }
        };
        let old = if before.contains_key(p) { Some(texts(p).with_context(|| format!("{p} couldn't be read"))?) } else { None };
        if p.ends_with(".css") && !loads(new.as_deref().unwrap_or("")).is_subset(&loads(old.as_deref().unwrap_or(""))) {
            bail!(refuse(p));
        }
        if old != new {
            out.push(Piece { path: p.clone(), before: old, after: new });
        }
    }
    Ok(out)
}

/// Reads a file only if it still is one: the agent may have left something running.
fn read_plain(path: &Path) -> Result<Vec<u8>> {
    use std::os::unix::fs::OpenOptionsExt;
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let f = fs::OpenOptions::new().read(true).custom_flags(flags.bits() as i32).open(path)?;
    ensure!(f.metadata()?.is_file(), "{} isn't a plain file", path.display());
    let mut out = vec![];
    f.take(BYTES as u64 + 1).read_to_end(&mut out)?;
    Ok(out)
}

fn write_pieces(dir: &Path, pieces: &[Piece]) -> Result<()> {
    for p in pieces {
        let to = dir.join(&p.path);
        match &p.after {
            Some(t) => {
                fs::create_dir_all(to.parent().expect("inside dir"))?;
                fs::write(to, t)?;
            }
            None => fs::remove_file(to)?,
        }
    }
    Ok(())
}

pub struct Request {
    pub text: String,
    /// An earlier result that this is a reply to.
    pub after: Option<u32>,
    pub route: String,
    /// What they tapped, from the inside out.
    pub marks: Vec<String>,
    /// What is on the screen, top to bottom.
    pub seen: Vec<String>,
}

fn spot(s: &Spot) -> String {
    let words = if s.words.is_empty() { String::new() } else { format!(" with the words {:?}", s.words) };
    format!("<{}> at {}:{}{words}", s.name, s.path, s.line)
}

/// `first` is the result they're replying to, with all they said before.
fn brief(r: &Request, first: Option<&Ask>, marks: &[Spot], seen: &[Spot], roots: &BTreeSet<String>) -> String {
    let mut t = String::from("Someone who uses this web app, and doesn't write code, asked for a change to it.\n\n");
    let quote = |s: &str| format!("\"\"\"\n{}\n\"\"\"", s.trim());
    if let Some(a) = first {
        let _ = writeln!(t, "What they asked for first, in their own words:\n{}\n", quote(&a.text));
        for s in &a.replies {
            let _ = writeln!(t, "Then, after looking at a first result:\n{}\n", quote(s));
        }
        t.push_str("An AI made a change for that, and it's in the code you have now. It touches these files:\n");
        for p in &a.pieces {
            let _ = writeln!(t, "- {}", p.path);
        }
        let _ = writeln!(
            t,
            "\nThey looked at the result. It's nearly right, but they want this to be different:\n{}\n\nThey are on the page {}.",
            quote(&r.text),
            r.route
        );
        t.push_str("Keep the rest of that change as it is.\n");
    } else {
        let _ = writeln!(t, "Their request, in their own words:\n{}\n\nThey are on the page {}.", quote(&r.text), r.route);
    }
    if let Some((first, rest)) = marks.split_first() {
        let _ = writeln!(t, "They pointed at {}.", spot(first));
        for s in rest.iter().take(8) {
            let _ = writeln!(t, "  which is inside {}", spot(s));
        }
    }
    if !seen.is_empty() {
        t.push_str("\nWhat is on their screen, top to bottom. Values from the app's data are left out on purpose:\n");
        let mut last = None;
        for s in seen.iter().take(150) {
            if last != Some(s) {
                let _ = writeln!(t, "- {}", spot(s));
            }
            last = Some(s);
        }
    }
    let _ = write!(
        t,
        "\nMake the smallest change that does what they asked, in the style of the code around it.\n\
         - Only change files under: {}.\n\
         - Don't change package files, build settings, generated files or anything in a dot folder, and don't add packages. If the request needs that, change nothing and say so.\n\
         - Don't add calls to other sites, and don't collect or send data anywhere new.\n\
         - You can't run commands. The app is built after you finish, and you'll see the errors if it fails.\n\
         - When you're done, say in one or two short sentences what changed for the person using the page. No code and no file names.\n",
        roots.iter().cloned().collect::<Vec<_>>().join(", ")
    );
    t
}

struct End<'a>(&'a AtomicBool, &'a std::thread::Thread);
impl Drop for End<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        self.1.unpark();
    }
}

struct Slot<'a>(&'a Asks);
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *self.0.slots.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        self.0.slots.1.notify_one();
    }
}

/// Adds the request to the person's list and starts on it.
pub fn start(g: &Arc<Gate>, who: &Person, list: &mut List, r: Request) -> Result<u32, String> {
    let Some(asks) = &g.asks else { return Err("Asking isn't set up here.".into()) };
    // What an agent is told is what everyone can see they asked for.
    let r = Request { text: r.text.lines().map(|l| proteus_core::plain(l, 2001)).collect::<Vec<_>>().join("\n").trim().into(), ..r };
    if r.text.is_empty() || r.text.chars().count() > 2000 {
        return Err("Say what you'd like in a few sentences.".into());
    }
    let first = match r.after {
        None => None,
        Some(x) => match list.asks.iter().find(|a| a.id == x && a.sent.is_none() && matches!(a.step, Step::Ready | Step::Kept)) {
            Some(a) => Some(a.clone()),
            None => return Err("That result isn't in your list any more.".into()),
        },
    };
    let id = list.set.next;
    {
        let mut running = asks.running.lock().expect("no panics while held");
        if running.keys().any(|k| k.0 == who.key()) {
            return Err("One request at a time. This one can start when the last is ready.".into());
        }
        running.insert((who.key(), id), Arc::default());
    }
    list.set.next += 1;
    list.set.version += 1;
    list.asks.push(Ask {
        id,
        text: first.as_ref().map_or_else(|| r.text.clone(), |a| a.text.clone()),
        replies: first.iter().flat_map(|a| a.replies.iter().chain([&r.text]).cloned()).collect(),
        after: r.after,
        route: first.as_ref().map_or_else(|| r.route.clone(), |a| a.route.clone()),
        at: now(),
        step: Step::Working,
        note: String::new(),
        pieces: vec![],
        sent: None,
        seen: false,
    });
    let start = list.clone();
    let (g, who) = (g.clone(), who.clone());
    std::thread::spawn(move || {
        let asks = g.asks.as_ref().expect("checked above");
        let key = (who.key(), id);
        let stop = asks.running.lock().expect("no panics while held")[&key].clone();
        let over = AtomicBool::new(false);
        let job = asks.dir.join("jobs").join(random());
        let gone = Gone(job.clone());
        let done = std::thread::scope(|s| {
            // Nothing keeps working for someone who was taken off the list.
            let watch = s.spawn(|| {
                while !over.load(Ordering::Relaxed) {
                    if g.auth.person(&who.email).is_none_or(|p| p.since != who.since) {
                        stop.store(true, Ordering::Relaxed);
                    }
                    std::thread::park_timeout(Duration::from_secs(1));
                }
            });
            let _end = End(&over, watch.thread());
            work(&g, asks, &who, id, &start, &r, &stop, &job)
        });
        let saved = g.with_list(&who, |l| {
            if let Some(a) = l.asks.iter_mut().find(|a| a.id == id) {
                let better = done.is_ok();
                match done {
                    Ok((pieces, said)) => (a.step, a.pieces, a.note) = (Step::Ready, pieces, said),
                    Err(e) => {
                        a.step = Step::Failed;
                        // Much of this may be an agent's own words, so nothing in it may pass for the gate's.
                        let why: String = format!("{e:#}").chars().filter(|c| *c == '\n' || !c.is_control()).take(8000).collect();
                        eprintln!("request {id} from {} failed: {}", who.email, why.replace('\n', "\n  | "));
                        a.note = e.downcast::<Stop>().map_or_else(|_| "Something went wrong with this one. Try again, or ask a developer.".into(), |s| s.0);
                    }
                }
                // It holds the earlier result too, so that one goes. If this failed, they still have it.
                if let Some(x) = r.after.filter(|_| better) {
                    let was = l.asks.len();
                    l.asks.retain(|a| a.id != x || a.sent.is_some());
                    if l.asks.len() < was {
                        let _ = fs::remove_dir_all(asks.built(&who, x));
                    }
                }
                l.set.version += 1;
            }
            Ok(())
        });
        if let Err(e) = saved {
            eprintln!("error: {e:#}");
        }
        asks.running.lock().expect("no panics while held").remove(&key);
        // Only now, because it can take a while, and a gate that stops in the middle would lose the work.
        drop(gone);
    });
    Ok(id)
}

#[allow(clippy::too_many_arguments)]
fn work(g: &Gate, asks: &Asks, who: &Person, id: u32, list: &List, r: &Request, stop: &Arc<AtomicBool>, job: &Path) -> Result<(Vec<Piece>, String)> {
    let _slot = {
        let mut free = asks.slots.0.lock().unwrap_or_else(|e| e.into_inner());
        while *free == 0 {
            ensure!(!stop.load(Ordering::Relaxed), Stop("You stopped this one.".into()));
            free = asks.slots.1.wait_timeout(free, Duration::from_millis(500)).unwrap_or_else(|e| e.into_inner()).0;
        }
        *free -= 1;
        Slot(asks)
    };
    let until = Instant::now() + Duration::from_secs_f64(asks.config.minutes * 60.0);
    let base = asks.base(&g.base.repo, &g.build.commit)?;
    fs::create_dir_all(job)?;
    let home = asks.home(who);
    let tmp = job.join("tmp");
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&tmp)?;
    let _tidy = Tidy(home.clone());

    // The agent starts from what the person sees: the release, with their own list on top.
    let first = r.after.and_then(|x| list.asks.iter().find(|a| a.id == x));
    let shown = mine(g, list, r.after)?;
    let code = job.join("code");
    let lent = asks.config.confine.then_some(base.as_path());
    if lent.is_some() {
        copy_code(&base, &code)?
    } else {
        copy(&base, &code)?
    }
    write_pieces(&code, &shown)?;
    let before = walk(&code)?;
    let old = |p: &str| shown.iter().find(|x| x.path == p).map_or_else(|| g.base.repo.read(&g.build.commit, p), |x| x.after.clone());
    // A reply goes on from the earlier result. What comes out is still one change, all of it checked again.
    let mut earlier = vec![];
    if let Some(a) = first {
        let mut files = BTreeMap::new();
        apply(&a.pieces, &mut files, &old)?;
        earlier = files.into_iter().map(|(path, after)| Piece { before: old(&path), path, after }).filter(|p| p.before != p.after).collect();
        write_pieces(&code, &earlier)?;
    }

    let roots = roots(&g.build.files);
    let source = Now { gate: g, shown: &shown };
    let describe = |m: &[String]| describe(m, &source, &g.build.files, &g.policy);
    let mut ask = brief(r, first, &describe(&r.marks), &describe(&r.seen), &roots);
    trouble()?;
    let cmd = asks.command(&asks.config.agent, &home, &tmp, &code, lent, asks.agent_ports())?;
    let mut agent = Agent::start(cmd, &code, until, stop.clone())?;
    let mut tries = 0;
    loop {
        let said = agent.prompt(&ask)?;
        let pieces = collect(&code, &before, &old, &roots)?;
        if pieces.is_empty() || pieces == earlier {
            let why = if said.is_empty() { "The AI didn't change anything. Try saying more about what you'd like.".into() } else { said };
            bail!(Stop(why));
        }
        // Built from a clean copy, so only the files we checked can matter.
        let clean = job.join(format!("build-{tries}"));
        copy(&base, &clean)?;
        write_pieces(&clean, &shown)?;
        write_pieces(&clean, &pieces)?;
        // Nor shares any folder with the agent, which could leave settings there for the build to find.
        match build(asks, &clean, &job.join(format!("build-tmp-{tries}")), until, stop)? {
            Ok(()) => {
                let out = clean.join(&asks.config.out);
                ensure!(out.join("index.html").is_file(), "the build made no index.html in {}", asks.config.out.display());
                plain(&out)?;
                let to = asks.built(who, id);
                fs::create_dir_all(to.parent().expect("has one"))?;
                let _ = fs::remove_dir_all(&to);
                fs::rename(&out, &to)?;
                return Ok((pieces, said));
            }
            Err(log) => {
                ensure!(
                    tries < 2,
                    Stop("The AI couldn't get this to work. Nothing changed. Ask a developer for this one.".into())
                        .because(format!("the app didn't build:\n{log}"))
                );
                tries += 1;
                ask = format!("The app doesn't build with that change. Fix it, with the same rules as before. The end of the build's output:\n\n{log}");
            }
        }
    }
}

/// The home folder stays from one request to the next, so an agent could fill the disk bit by bit.
struct Tidy(PathBuf);
impl Drop for Tidy {
    fn drop(&mut self) {
        if size(&self.0) > HOME {
            eprintln!("an agent's home folder grew past {} MB, so it was emptied. They need to sign their agent in again: {}", HOME >> 20, self.0.display());
            clear(&self.0);
        }
    }
}
/// Removes a folder an agent could write to, also when it shut parts of it.
fn clear(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fn open_up(dir: &Path) {
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        for e in fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
            open_up(&e.path());
        }
    }
    if fs::remove_dir_all(dir).is_err() && dir.exists() {
        open_up(dir);
        if let Err(e) = fs::remove_dir_all(dir) {
            eprintln!("{} couldn't be removed: {e}", dir.display());
        }
    }
}
fn size(dir: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let files = fs::read_dir(dir).into_iter().flatten().flatten();
    files.filter_map(|e| e.metadata().ok().map(|m| if m.is_dir() { size(&e.path()) } else { m.blocks() * 512 })).sum()
}

struct Gone(PathBuf);
impl Drop for Gone {
    fn drop(&mut self) {
        clear(&self.0);
    }
}

/// The source as the person sees it.
struct Now<'a> {
    gate: &'a Gate,
    shown: &'a [Piece],
}
impl Files for Now<'_> {
    fn read(&self, path: &str) -> Option<String> {
        match self.shown.iter().find(|p| p.path == path) {
            Some(p) => p.after.clone(),
            None => self.gate.base.read(path),
        }
    }
}

/// Everything in the person's list so far, as whole files on top of the release.
fn mine(g: &Gate, list: &List, but: Option<u32>) -> Result<Vec<Piece>> {
    let read = |p: &str| g.base.repo.read(&g.build.commit, p);
    let mut files: BTreeMap<String, Option<String>> = list.set.render(&g.base, &g.policy, None).files.into_iter().map(|(p, t)| (p, Some(t))).collect();
    for a in list.asks.iter().filter(|a| a.step == Step::Kept && Some(a.id) != but) {
        apply(&a.pieces, &mut files, &read)?;
    }
    let all = files.into_iter().map(|(path, after)| Piece { before: read(&path), path, after }).filter(|p| p.before != p.after).collect();
    // A file that couldn't be read looks like one that isn't there.
    trouble()?;
    Ok(all)
}

/// Puts a kept request on top of other changes to the same files. Stops if they touch the same lines.
pub fn apply(pieces: &[Piece], files: &mut BTreeMap<String, Option<String>>, read: &dyn Fn(&str) -> Option<String>) -> Result<()> {
    for p in pieces {
        let now = files.get(&p.path).cloned().unwrap_or_else(|| read(&p.path));
        let next = if now == p.before || now == p.after {
            p.after.clone()
        } else {
            let (Some(a), Some(base), Some(b)) = (&now, &p.before, &p.after) else { bail!(clash()) };
            Some(Repo::merge(a, base, b)?.ok_or_else(clash)?)
        };
        files.insert(p.path.clone(), next);
    }
    Ok(())
}
fn clash() -> Stop {
    Stop("Something you asked for no longer fits, because the same part has changed since. Remove it and ask again.".into())
}

pub const BIG: &str = "That was too big for one go. Ask for a smaller part.";
pub fn greedy() -> anyhow::Error {
    Stop(BIG.into()).because("it used more of the machine than one request may")
}

/// Plain files and folders only. A link in what a build made could point at anything on the machine.
fn plain(dir: &Path) -> Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let kind = e.file_type()?;
        ensure!(kind.is_dir() || kind.is_file(), "the build made something that isn't a file: {}", e.path().display());
        if kind.is_dir() {
            plain(&e.path())?;
        }
    }
    Ok(())
}

/// Runs the build with no network. Gives its last lines if it fails.
fn build(asks: &Asks, dir: &Path, tmp: &Path, until: Instant, stop: &AtomicBool) -> Result<Result<(), String>> {
    let home = tmp.join("home");
    fs::create_dir_all(&home)?;
    let mut log = fs::File::options().create(true).truncate(true).read(true).write(true).open(tmp.with_extension("log"))?;
    let mut child = asks
        .command(&asks.config.build, &home, tmp, dir, None, vec![])?
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?)
        .process_group(0)
        .spawn()
        .context("starting the build")?;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        let late = Instant::now() > until;
        if late || stop.load(Ordering::Relaxed) {
            kill(&mut child);
            bail!(Stop(if late { "That took too long, so it was stopped. Ask for a smaller part." } else { "You stopped this one." }.into()));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    ensure!(status.code() != Some(confine::TOO_MUCH), greedy());
    if status.success() {
        return Ok(Ok(()));
    }
    let size = log.seek(SeekFrom::End(0))?;
    log.seek(SeekFrom::Start(size.saturating_sub(8192)))?;
    let mut text = vec![];
    log.read_to_end(&mut text)?;
    Ok(Err(tail(&text)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots_of() -> BTreeSet<String> {
        roots(&["apps/web/src/routes/index.tsx".into(), "packages/ui/src/card.tsx".into(), "tools/x.ts".into()])
    }

    #[test]
    fn a_shut_folder_is_removed_too_and_a_top_level_file_opens_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let top = d.path().join("job");
        fs::create_dir_all(top.join("a/b")).unwrap();
        fs::write(top.join("a/b/c"), "x").unwrap();
        fs::set_permissions(top.join("a"), fs::Permissions::from_mode(0o0)).unwrap();
        clear(&top);
        assert!(!top.exists());
        assert!(roots(&["main.tsx".into()]).is_empty());
        assert!(off_limits("scripts/x.ts", &roots(&["main.tsx".into()])));
        std::os::unix::fs::symlink("/etc/passwd", d.path().join("out")).unwrap();
        assert!(plain(d.path()).is_err());
    }

    #[test]
    fn agents_stay_in_the_apps_own_code() {
        let r = roots_of();
        for ok in ["apps/web/src/routes/index.tsx", "apps/web/src/new/thing.tsx", "packages/ui/src/theme.css", "apps/web/src/q.graphql"] {
            assert!(!off_limits(ok, &r), "{ok}");
        }
        for no in [
            "package.json",
            "apps/web/package.json",
            "apps/web/vite.config.ts",
            "apps/web/src/vite.config.ts",
            "apps/web/src/package.json",
            ".github/workflows/ci.yml",
            "apps/web/src/.env",
            "apps/web/src/.hidden/a.ts",
            "apps/web/src/run.sh",
            "packages/api/src/a.ts",
            "pnpm-lock.yaml",
        ] {
            assert!(off_limits(no, &r), "{no}");
        }
    }

    #[test]
    fn finds_what_changed_and_refuses_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let put = |p: &str, s: &str| {
            fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
            fs::write(d.join(p), s).unwrap();
        };
        put("apps/web/src/a.tsx", "one");
        put("apps/web/src/s.css", "@import 'tailwindcss';\nb{}");
        put("apps/web/vite.config.ts", "x");
        let before = walk(d).unwrap();
        let texts = |p: &str| Some(if p.ends_with("css") { "@import 'tailwindcss';\nb{}".to_string() } else { "one".into() });
        let go = || collect(d, &before, &texts, &roots_of());
        assert!(go().unwrap().is_empty());
        put("apps/web/src/a.tsx", "two");
        put("apps/web/src/b.tsx", "new");
        put("apps/web/node_modules/x/y.js", "ignored");
        put("apps/web/src/s.css", "@import 'tailwindcss';\nb{color:red}");
        let got = go().unwrap();
        assert_eq!(
            got.iter().map(|p| (p.path.as_str(), p.before.is_some())).collect::<Vec<_>>(),
            [("apps/web/src/a.tsx", true), ("apps/web/src/b.tsx", false), ("apps/web/src/s.css", true)]
        );
        // Tailwind would run this file while building.
        put("apps/web/src/s.css", "@import 'tailwindcss';b{}@plugin './x.js';");
        assert!(go().unwrap_err().downcast::<Stop>().is_ok());
        put("apps/web/src/s.css", "@import 'tailwindcss';\nb{}");
        std::os::unix::fs::symlink("/etc/passwd", d.join("apps/web/src/c.ts")).unwrap();
        assert!(go().unwrap_err().downcast::<Stop>().is_ok());
        fs::remove_file(d.join("apps/web/src/c.ts")).unwrap();
        put("apps/web/vite.config.ts", "y");
        assert!(go().unwrap_err().downcast::<Stop>().is_ok());
    }

    #[test]
    fn a_request_goes_on_top_of_later_edits() {
        let base = "a\nb\nc\nd\ne\nf\ng\n";
        let piece = Piece { path: "x".into(), before: Some(base.into()), after: Some(base.replace('b', "B")) };
        let mut files = BTreeMap::from([("x".to_string(), Some(base.replace('f', "F")))]);
        apply(std::slice::from_ref(&piece), &mut files, &|_| None).unwrap();
        assert_eq!(files["x"].as_deref(), Some("a\nB\nc\nd\ne\nF\ng\n"));
        let mut files = BTreeMap::from([("x".to_string(), Some(base.replace('b', "other")))]);
        assert!(apply(&[piece], &mut files, &|_| None).unwrap_err().downcast::<Stop>().is_ok());
    }
}
