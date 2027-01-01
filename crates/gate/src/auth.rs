//! Who is asking. A cookie names a session kept here, so it can't be made up, and ending the session or
//! taking the person off the list works on the very next request. While someone works, the cookie is
//! swapped for a new one every few minutes. An old one coming back means there are two copies, so
//! everything that person has open ends.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hmac::{Hmac, KeyInit, Mac};
use proteus_core::plain;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{company::Who, log};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub email: String,
    pub name: String,
    /// New each time someone is added, so nothing from before they were removed works again.
    #[serde(default)]
    pub since: String,
    /// Their company accounts, once they're known: one at each provider this gate has used. An address can
    /// pass to someone else. An account can't.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<Account>,
}
impl Person {
    /// What their things are kept under. An address can pass to someone else, who must not find them there.
    pub fn key(&self) -> String {
        digest(&format!("{}\n{}", self.email, self.since))
    }
    /// Someone typed into the list by hand can't be told from the next person with that address until they're invited.
    pub fn invited(&self) -> bool {
        !self.since.is_empty()
    }
    fn at(&self, issuer: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.issuer == issuer)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub issuer: String,
    pub id: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Session {
    email: String,
    since: String,
    /// Changes when they sign out, which ends every session made before.
    epoch: String,
    /// The app address it was made for, so a staging gate on the same folder opens nothing else.
    app: String,
    door: String,
    /// Ends then, whatever happens.
    ends: u64,
    /// Ends then if it isn't used.
    idle: u64,
    /// How many times the browser has moved on to a new cookie, and when it last did.
    turn: u64,
    turned: u64,
    /// The session on the gate's address that opened this one. Working in the app keeps that going too.
    #[serde(default)]
    parent: Option<String>,
    /// Who vouched for them: a provider, or nobody but a link of ours. A change of ways in ends the sessions
    /// from before.
    #[serde(default)]
    from: String,
}

/// Which address a cookie is for. The app's own code can use the app cookie, so it opens fewer doors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    App,
    Gate,
}
impl Door {
    pub fn cookie(self, secure: bool) -> &'static str {
        match (self, secure) {
            // Browsers that know this prefix refuse such a cookie from a script or a sibling address.
            (Self::App, true) => "__Host-Http-live",
            (Self::App, false) => "live",
            (Self::Gate, true) => "__Host-Http-live-gate",
            (Self::Gate, false) => "live-gate",
        }
    }
    fn tag(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Gate => "gate",
        }
    }
}

/// The app's cookie is within reach of more code, so it lasts less. A press of a button on the gate's
/// page starts it again.
const APP_HOURS: u64 = 2;
const GATE_HOURS: u64 = 8;
pub const IDLE_MINUTES: u64 = 30;
/// How old a cookie gets before the next one is handed out.
const TURN_MINUTES: u64 = 5;
/// Requests that left just before the browser got its new cookie still count this long, in seconds.
const OVERLAP: u64 = 60;
const INVITE_MINUTES: u64 = 15;
/// How long the button on the gate's page works.
const PASS_MINUTES: u64 = 10;

pub struct Auth {
    key: [u8; 32],
    pub dir: PathBuf,
    app: String,
    /// The provider people sign in with, and below it what it has to say of them. Empty if they get links.
    company: String,
    /// One-time passes from the gate's address to the app's.
    passes: Mutex<HashMap<String, Pass>>,
    /// The same for a preview's address, by preview.
    tickets: Mutex<HashMap<String, (String, u64)>>,
    /// Held while a session's file is changed.
    turning: Mutex<()>,
}

struct Pass {
    who: Person,
    parent: String,
    epoch: String,
    ends: u64,
}

/// People type addresses in all sorts of ways. There is only one of each person.
pub fn address(email: &str) -> String {
    email.trim().to_lowercase()
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn random() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("the system has randomness");
    B64.encode(b)
}

pub fn digest(s: &str) -> String {
    B64.encode(Sha256::digest(s.as_bytes()))
}

pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    put(path, bytes, false)
}
/// The same, and it's still so after a power cut.
fn write_for_good(path: &Path, bytes: &[u8]) -> Result<()> {
    put(path, bytes, true)?;
    Ok(fs::File::open(path.parent().context("a file is in a folder")?)?.sync_all()?)
}
fn put(path: &Path, bytes: &[u8], sync: bool) -> Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let tmp = path.with_extension(format!("tmp-{}", &random()[..8]));
    let write = || {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(bytes)?;
        // Made by root, such as with sudo, it would be one the gate can't read.
        alike(&tmp, if path.exists() { path } else { path.parent().unwrap_or(path) })?;
        if sync {
            f.sync_all()?;
        }
        fs::rename(&tmp, path)
    };
    Ok(write().inspect_err(|_| _ = fs::remove_file(&tmp))?)
}
/// Gives a file or folder the owner that another one has.
fn alike(new: &Path, old: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, chown};
    let (is, want) = (fs::metadata(new)?, fs::metadata(old)?);
    if is.uid() == want.uid() { Ok(()) } else { chown(new, Some(want.uid()), Some(want.gid())) }
}
/// Writes less over more, which takes no room. Cut off in the middle, it leaves a list that lets nobody in.
fn write_over(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut f = fs::OpenOptions::new().write(true).open(path)?;
    let size = f.metadata()?.len() as usize;
    ensure!(bytes.len() <= size, "it doesn't fit");
    let mut all = bytes.to_vec();
    all.resize(size, b' ');
    f.write_all(&all)?;
    Ok(f.sync_all()?)
}

/// A folder only the gate's own user can open, whoever could before.
pub fn private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if !dir.exists() {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        if let Some(up) = dir.parent().filter(|p| p.join("key").exists()) {
            alike(dir, up)?;
        }
    }
    Ok(fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?)
}

/// Removes a folder an agent could write to, also when it shut parts of it. Whatever an agent left there, and
/// even if it's still at work, this changes nothing outside the folder. `rm` takes folders of any depth, where
/// Rust's own way needs room for each.
pub fn clear(dir: &Path) {
    let rm = || {
        let _ = Command::new("rm").arg("-rf").arg("--").arg(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        fs::symlink_metadata(dir).is_err()
    };
    if fs::symlink_metadata(dir).is_err() || rm() {
        return;
    }
    #[cfg(target_os = "linux")]
    if let Ok(top) = folder(rustix::fs::CWD, dir.as_os_str()) {
        open_up(&top, 0);
    }
    if !rm() {
        eprintln!("{} couldn't be removed", dir.display());
    }
}
/// A folder itself, and never what a link in its place leads to.
#[cfg(target_os = "linux")]
fn folder(at: impl std::os::fd::AsFd, name: &std::ffi::OsStr) -> rustix::io::Result<std::os::fd::OwnedFd> {
    use rustix::fs::{Mode, OFlags};
    rustix::fs::openat(at, name, OFlags::PATH | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())
}
/// Goes by the open folder and not by its path, where an agent could put something else in the meantime.
#[cfg(target_os = "linux")]
fn open_up(dir: &std::os::fd::OwnedFd, deep: u32) {
    use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};
    let here = format!("/proc/self/fd/{}", dir.as_raw_fd());
    let _ = fs::set_permissions(&here, fs::Permissions::from_mode(0o700));
    for e in fs::read_dir(&here).into_iter().flatten().flatten().filter(|_| deep < 500) {
        if let Ok(next) = folder(dir, &e.file_name()) {
            open_up(&next, deep + 1);
        }
    }
}

impl Auth {
    /// `app` is the address sessions are good for. Commands that make none leave it empty.
    pub fn open(dir: &Path, app: &str) -> Result<Self> {
        for sub in ["invites", "sessions", "epochs", "lists", "previews", "ask"] {
            private_dir(&dir.join(sub))?;
        }
        let file = dir.join("key");
        if !file.exists() {
            let mut b = [0u8; 32];
            getrandom::fill(&mut b)?;
            write_private(&file, &b)?;
        }
        let key = fs::read(&file)?.try_into().ok().context("the key file is damaged")?;
        let company = fs::read_to_string(dir.join("company")).unwrap_or_default();
        Ok(Self { key, dir: dir.into(), app: app.into(), company, passes: Mutex::default(), tickets: Mutex::default(), turning: Mutex::default() })
    }
    /// From now on people sign in with this provider, or with links if there is none. It's written down for
    /// the commands that work on the same folder.
    pub fn sign_in_with(&mut self, company: Option<String>) -> Result<()> {
        let company = company.unwrap_or_default();
        if company != self.company {
            self.each_session(|_| true)?;
            for e in fs::read_dir(self.dir.join("invites"))? {
                let _ = fs::remove_file(e?.path());
            }
            let issuer = company.lines().next().unwrap_or_default();
            let (was, is) = (self.company.lines().collect::<Vec<_>>(), company.lines().collect::<Vec<_>>());
            if was.first() == is.first() && was.get(1) != is.get(1) && self.people().iter().any(|p| p.at(issuer).is_some()) {
                eprintln!(
                    "This is another client id than before. Some providers give everyone another account id for each client. If people are refused now, remove them and invite them again."
                );
            }
            if !issuer.is_empty() && self.people().iter().any(|p| !p.accounts.is_empty() && p.at(issuer).is_none()) {
                eprintln!(
                    "This is another provider than before. The first account to sign in with someone's verified address becomes theirs, as when you started."
                );
            }
        }
        if company == self.company {
            return Ok(());
        }
        self.company = company;
        write_for_good(&self.dir.join("company"), self.company.as_bytes())
    }
    pub fn company(&self) -> Option<&str> {
        self.company.lines().next()
    }
    /// The same, for a folder a gate has already used. A mistyped folder must not look like an empty list.
    pub fn existing(dir: &Path, app: &str) -> Result<Self> {
        ensure!(dir.join("key").is_file(), "{} isn't a gate's data folder", dir.display());
        Self::open(dir, app)
    }

    fn mac(&self, text: &str) -> Hmac<Sha256> {
        let mut m = Hmac::<Sha256>::new_from_slice(&self.key).expect("any length works");
        m.update(text.as_bytes());
        m
    }

    pub fn sign(&self, text: &str) -> String {
        format!("{}.{}", B64.encode(text), B64.encode(self.mac(text).finalize().into_bytes()))
    }

    pub fn unsign(&self, token: &str) -> Option<String> {
        let (text, mac) = token.split_once('.')?;
        let text = String::from_utf8(B64.decode(text).ok()?).ok()?;
        self.mac(&text).verify_slice(&B64.decode(mac).ok()?).ok()?;
        Some(text)
    }

    /// The file with the list, which can be a link to one kept elsewhere.
    fn people_file(&self) -> PathBuf {
        let file = self.dir.join("people.json");
        fs::canonicalize(&file).unwrap_or(file)
    }
    /// For requests. A list that can't be read lets nobody in.
    pub fn people(&self) -> Vec<Person> {
        let all = self.list().inspect_err(|e| log::limited("the list of people", &format!("{e:#}")));
        all.unwrap_or_default().into_iter().filter(Person::invited).collect()
    }
    /// For commands, and for anything that writes the list back. Taking one that can't be read for an empty one
    /// would lose everybody on it, and whose account is whose.
    pub fn list(&self) -> Result<Vec<Person>> {
        let file = self.dir.join("people.json");
        let text = match fs::read(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && fs::symlink_metadata(&file).is_err() => return Ok(vec![]),
            t => t.map_err(anyhow::Error::from),
        };
        let all = text.and_then(|t| Ok(serde_json::from_slice::<Vec<Person>>(&t)?));
        let all = all.map(|all| all.into_iter().map(|p| Person { email: address(&p.email), ..p }).collect());
        all.with_context(|| format!("{} can't be read, so nobody can edit. Put it right, or put back a copy", file.display()))
    }

    /// Two commands at once must not undo each other: a removed person could come back.
    fn alone(&self) -> Result<fs::File> {
        use std::os::unix::fs::OpenOptionsExt;
        let f = fs::File::options().create(true).append(true).mode(0o600).open(self.dir.join("people.lock"))?;
        f.lock()?;
        Ok(f)
    }

    /// With `account`, they're tied to that company account as well, for a provider that doesn't vouch for addresses.
    pub fn add_person(&self, email: &str, name: &str, account: Option<&str>) -> Result<()> {
        let email = &address(email);
        ensure!(email.contains('@') && !email.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"".contains(c)), "that isn't an email address");
        ensure!(!name.trim().is_empty() && !name.chars().any(|c| c.is_control() || "<>".contains(c)), "that name can't be used");
        let _held = self.alone()?;
        let mut all = self.list()?;
        let (since, mut accounts) =
            all.iter().find(|x| x.email == *email && x.invited()).map_or_else(|| (random(), vec![]), |x| (x.since.clone(), x.accounts.clone()));
        if let Some(id) = account {
            let issuer = self.company().context("this gate doesn't use company accounts. Start it with --oidc-issuer first")?;
            ensure!(!id.trim().is_empty(), "the account is empty");
            let account = Account { issuer: issuer.into(), id: id.trim().into() };
            ensure!(!all.iter().any(|p| p.accounts.contains(&account) && p.email != *email), "that account is someone else's on the list");
            match accounts.iter().find(|a| a.issuer == issuer) {
                Some(a) => ensure!(*a == account, "{email} has another account. Remove them first"),
                None => accounts.push(account),
            }
        }
        all.retain(|x| x.email != *email);
        all.push(Person { email: email.clone(), name: name.into(), since, accounts });
        write_for_good(&self.people_file(), &serde_json::to_vec_pretty(&all)?)
    }

    /// The person on the list that a company account belongs to. The first time, that goes by an address the
    /// provider has verified, and from then on by the account alone. So nobody gets in by taking over an
    /// address, and two accounts with one address aren't one person.
    pub fn known_as(&self, who: &Who) -> Result<Person> {
        let account = Account { issuer: who.issuer.clone(), id: who.id.clone() };
        // In quotes for a shell, because it's for pasting into a command.
        let id = if account.id.contains('\'') { format!("{:?}, which has an odd name", account.id) } else { format!("'{}'", account.id) };
        let _held = self.alone()?;
        let mut all = self.list()?;
        if let Some(p) = all.iter().find(|p| p.accounts.contains(&account) && p.invited()) {
            return Ok(p.clone());
        }
        let Some(email) = &who.email else {
            let claimed = who.claimed.as_ref().map_or_else(|| "none".into(), |c| format!("{:?}", plain(c, 200)));
            bail!(
                "the provider doesn't say that it has verified this account's address. The account says it is {claimed}, which may not be true. If you're sure who it is, run invite for them with --account {id}"
            );
        };
        // Some letters that aren't ASCII turn into ones that are when they're made small.
        ensure!(email.is_ascii(), "the address of account {id} has unusual letters in it");
        let email = email.to_lowercase();
        let p = all.iter_mut().find(|p| p.email == email && p.invited()).with_context(|| format!("{:?} isn't on the list", plain(&email, 100)))?;
        if p.at(&account.issuer).is_some() {
            let email = plain(&email, 100);
            bail!("{email:?} signed in with another account before, and now account {id} has that address. If it's them, remove them and invite them again");
        }
        p.accounts.push(account);
        let p = p.clone();
        write_for_good(&self.people_file(), &serde_json::to_vec_pretty(&all)?)?;
        Ok(p)
    }

    pub fn remove_person(&self, email: &str) -> Result<()> {
        let email = &address(email);
        let _held = self.alone()?;
        let (gone, all): (Vec<_>, Vec<_>) = self.list()?.into_iter().partition(|x| x.email == *email);
        ensure!(!gone.is_empty(), "{email} isn't on the list, so nobody was removed");
        let file = self.people_file();
        // With a full disk there's no room for a new list, and someone who has to go can't wait for that.
        write_for_good(&file, &serde_json::to_vec_pretty(&all)?).or_else(|e| write_over(&file, &serde_json::to_vec(&all)?).map_err(|_| e))?;
        // None of this opens anything by now. It's only that nobody needs it, and the agent's folder holds their sign-in.
        if let Err(e) = self.sign_out(email) {
            eprintln!("{email} is off the list, but not everything of theirs could be cleared away: {e:#}");
        }
        gone.iter().for_each(|p| self.forget(p));
        Ok(())
    }
    /// Clears what an agent kept for someone who is off the list. An agent that is still at work can write more,
    /// so the gate does this again when it has stopped.
    pub fn forget(&self, who: &Person) {
        let key = who.key();
        clear(&self.dir.join("ask/home").join(&key));
        for e in fs::read_dir(self.dir.join("ask/out")).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with(&key) {
                clear(&e.path());
            }
        }
    }
    /// Whether someone was taken off the list, as far as the list can be read.
    pub fn gone(&self, who: &Person) -> bool {
        self.list().is_ok_and(|all| !all.iter().any(|p| p.email == who.email && p.since == who.since))
    }

    pub fn person(&self, email: &str) -> Option<Person> {
        let email = address(email);
        self.people().into_iter().find(|p| p.email == email)
    }

    /// A cookie is the session's name, a turn, and proof that both came from here.
    fn cookie(&self, id: &str, turn: u64) -> String {
        format!("{id}.{turn}.{}", B64.encode(self.mac(&format!("cookie\n{id}\n{turn}")).finalize().into_bytes()))
    }
    fn open_cookie<'a>(&self, cookie: &'a str) -> Option<(&'a str, u64)> {
        let mut parts = cookie.splitn(3, '.');
        let (id, turn, mac) = (parts.next()?, parts.next()?.parse().ok()?, parts.next()?);
        self.mac(&format!("cookie\n{id}\n{turn}")).verify_slice(&B64.decode(mac).ok()?).ok()?;
        Some((id, turn))
    }
    /// Only a hash is kept, so reading this folder doesn't give anyone a cookie.
    fn session_name(cookie: &str) -> String {
        digest(cookie.split('.').next().unwrap_or(""))
    }
    fn session_file(&self, cookie: &str) -> PathBuf {
        self.dir.join("sessions").join(Self::session_name(cookie))
    }

    /// The value of a new cookie, and how long it can last in seconds.
    pub fn session(&self, who: &Person, door: Door) -> Result<(String, u64)> {
        self.make(who, door, None, self.epoch(&who.email))
    }
    /// `epoch` comes from whatever this session follows from. Read anew, a sign-out in the meantime would be missed.
    fn make(&self, who: &Person, door: Door, parent: Option<String>, epoch: String) -> Result<(String, u64)> {
        self.sweep();
        let company = !self.company.is_empty();
        // Nobody tells the gate when an account is closed, so it asks the provider again this often. For most
        // people that's one press. A session in the app ends with the one that opened it.
        let hours = if door == Door::App || company { APP_HOURS } else { GATE_HOURS };
        let mut life = 3600 * hours;
        if let Some(p) = &parent {
            let p = self.read_session(&self.dir.join("sessions").join(p), Door::Gate).context("the session that opened this one is over")?.0;
            ensure!(p.epoch == epoch && p.email == who.email, "the session that opened this one is over");
            // Past that, there would be no page left to sign out on.
            life = life.min(p.ends.saturating_sub(now()));
        }
        let cookie = self.cookie(&random(), 0);
        let s = Session {
            email: who.email.clone(),
            since: who.since.clone(),
            epoch,
            app: self.app.clone(),
            door: door.tag().into(),
            ends: now() + life,
            idle: now() + IDLE_MINUTES * 60,
            turn: 0,
            turned: now(),
            parent,
            from: self.company.clone(),
        };
        write_private(&self.session_file(&cookie), &serde_json::to_vec(&s)?)?;
        Ok((cookie, life))
    }

    fn read_session(&self, file: &Path, door: Door) -> Option<(Session, Person)> {
        let s: Session = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
        if s.door != door.tag() || s.app != self.app || s.from != self.company || s.ends <= now() || s.idle <= now() {
            return None;
        }
        let who = self.person(&s.email).filter(|p| p.since == s.since && self.epoch(&p.email) == s.epoch)?;
        Some((s, who))
    }

    /// Whether the session behind a cookie that was already checked is still going.
    pub fn still(&self, cookie: &str, door: Door) -> bool {
        self.open_cookie(cookie).is_some() && self.read_session(&self.session_file(cookie), door).is_some()
    }

    /// Seconds until a session ends if nothing more is done with it.
    pub fn left(&self, cookie: &str, door: Door) -> u64 {
        self.read_session(&self.session_file(cookie), door).map_or(0, |(s, _)| s.ends.min(s.idle).saturating_sub(now()))
    }

    /// `used` is false for a page that is only keeping watch, so an open tab doesn't stay signed in all day.
    pub fn check(&self, cookie: &str, door: Door, used: bool) -> Option<Person> {
        let (_, turn) = self.open_cookie(cookie)?;
        let file = self.session_file(cookie);
        let _held = self.turning.lock().unwrap_or_else(|e| e.into_inner());
        let (mut s, who) = self.read_session(&file, door)?;
        let mut changed = false;
        if turn == s.turn + 1 {
            (s.turn, s.turned, changed) = (turn, now(), true);
        } else if turn + 1 == s.turn && now() <= s.turned + OVERLAP {
        } else if turn != s.turn {
            match self.sign_out(&who.email) {
                Ok(()) => eprintln!("an old copy of {}'s cookie came back, so they were signed out everywhere", who.email),
                Err(e) => eprintln!("an old copy of {}'s cookie came back. Signing them out everywhere may not have worked: {e:#}", who.email),
            }
            return None;
        }
        let idle = now() + IDLE_MINUTES * 60;
        // Not on every request, and never for one that was ended in the meantime.
        if used && idle > s.idle + 60 {
            (s.idle, changed) = (idle, true);
            if let Some(p) = s.parent.as_ref().map(|p| self.dir.join("sessions").join(p))
                && let Some((mut p2, _)) = self.read_session(&p, Door::Gate)
            {
                p2.idle = idle;
                let _ = write_private(&p, &serde_json::to_vec(&p2).ok()?);
            }
        }
        if changed && file.exists() {
            let _ = write_private(&file, &serde_json::to_vec(&s).ok()?);
        }
        Some(who)
    }

    /// The cookie to hand out next, once this one has been in use for a while. It's the same one however
    /// many answers carry it, and the old one works until the browser first uses it.
    pub fn renew(&self, cookie: &str, door: Door) -> Option<(String, u64)> {
        let (id, turn) = self.open_cookie(cookie)?;
        let (s, _) = self.read_session(&self.session_file(cookie), door)?;
        (turn == s.turn && now() >= s.turned + TURN_MINUTES * 60).then(|| (self.cookie(id, turn + 1), s.ends.saturating_sub(now())))
    }

    pub fn epoch(&self, email: &str) -> String {
        fs::read_to_string(self.dir.join("epochs").join(digest(email))).unwrap_or_default()
    }

    fn each_session(&self, gone: impl Fn(&Session) -> bool) -> Result<()> {
        for e in fs::read_dir(self.dir.join("sessions"))? {
            let e = e?;
            let path = e.path();
            // Another request may be writing one right now. Only one that was left behind long ago goes.
            if e.file_name().to_string_lossy().contains('.') {
                let old = e.metadata().ok().and_then(|m| m.modified().ok()?.elapsed().ok()).is_some_and(|t| t.as_secs() > 3600);
                if old {
                    let _ = fs::remove_file(path);
                }
                continue;
            }
            let s = fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Session>(&b).ok());
            if s.is_none_or(|s| gone(&s)) {
                let _ = fs::remove_file(path);
            }
        }
        Ok(())
    }
    /// Ends every session someone has, on every device.
    pub fn sign_out(&self, email: &str) -> Result<()> {
        let email = &address(email);
        let file = self.dir.join("epochs").join(digest(email));
        let first = write_for_good(&file, random().as_bytes());
        self.each_session(|s| s.email == *email)?;
        // With a full disk, the sessions that just went have made some room.
        first.or_else(|_| write_for_good(&file, random().as_bytes()))
    }
    /// The same for whoever's cookie this is, without asking the list, which may be out of order just now.
    pub fn sign_out_with(&self, cookie: &str) -> Result<()> {
        let Some(s) = self.open_cookie(cookie).and_then(|_| serde_json::from_slice::<Session>(&fs::read(self.session_file(cookie)).ok()?).ok()) else {
            return Ok(());
        };
        self.sign_out(&s.email)
    }
    /// Makes a session end sooner.
    pub fn shorten(&self, cookie: &str, secs: u64) -> Result<()> {
        let file = self.session_file(cookie);
        let mut s: Session = serde_json::from_slice(&fs::read(&file)?)?;
        s.ends = s.ends.min(now() + secs);
        write_private(&file, &serde_json::to_vec(&s)?)
    }
    /// When a session ends, however much is done with it.
    pub fn ends(&self, cookie: &str, door: Door) -> Option<u64> {
        Some(self.read_session(&self.session_file(cookie), door)?.0.ends)
    }
    /// How people sign in here now.
    pub fn way(&self) -> &str {
        &self.company
    }
    fn sweep(&self) {
        let _ = self.each_session(|s| s.ends <= now() || s.idle <= now());
    }

    /// A token for forms, tied to the session it was shown to.
    pub fn form_token(&self, cookie: &str) -> String {
        B64.encode(self.mac(&format!("form\n{}", Self::session_name(cookie))).finalize().into_bytes())
    }
    pub fn check_form(&self, cookie: &str, token: &str) -> bool {
        B64.decode(token).is_ok_and(|t| self.mac(&format!("form\n{}", Self::session_name(cookie))).verify_slice(&t).is_ok())
    }

    /// A sign-in link's secret. Only its hash is kept, and it works once.
    pub fn invite(&self, email: &str) -> Result<String> {
        ensure!(self.company.is_empty(), "people sign in with their company accounts here, so links don't work");
        let email = &address(email);
        ensure!(self.person(email).is_some(), "add {email} first");
        let token = random();
        let since = self.person(email).map(|p| p.since).unwrap_or_default();
        write_private(
            &self.dir.join("invites").join(digest(&token)),
            format!("{}\n{since}\n{}\n{email}", now() + INVITE_MINUTES * 60, self.epoch(email)).as_bytes(),
        )?;
        Ok(token)
    }

    fn invited(&self, token: &str) -> Option<(Person, String)> {
        if !self.company.is_empty() {
            return None;
        }
        let text = fs::read_to_string(self.dir.join("invites").join(digest(token))).ok()?;
        let mut parts = text.splitn(4, '\n');
        let (ends, since, epoch, email) = (parts.next()?.parse::<u64>().ok()?, parts.next()?, parts.next()?, parts.next()?);
        let who = (ends > now()).then(|| self.person(email))?.filter(|p| p.since == since && self.epoch(email) == epoch)?;
        Some((who, epoch.into()))
    }
    /// Who a link is for, without using it up.
    pub fn peek(&self, token: &str) -> Option<Person> {
        Some(self.invited(token)?.0)
    }
    /// A new session on the gate's address, for whoever has the link.
    pub fn accept(&self, token: &str) -> Option<(String, u64)> {
        let got = self.invited(token);
        // Whoever removes the file is the one who used it.
        fs::remove_file(self.dir.join("invites").join(digest(token))).ok()?;
        let (who, epoch) = got?;
        self.make(&who, Door::Gate, None, epoch).ok()
    }

    /// `cookie` is the one on the gate's address that this was asked for with.
    pub fn pass(&self, who: &Person, cookie: &str) -> String {
        let token = random();
        let parent = Self::session_name(cookie);
        // As that session has it. If it was ended since, this opens nothing.
        let epoch = self.read_session(&self.dir.join("sessions").join(&parent), Door::Gate).map(|(s, _)| s.epoch);
        let mut all = self.passes.lock().expect("no panics while held");
        all.retain(|_, p| p.ends > now());
        if let Some(epoch) = epoch {
            all.insert(digest(&token), Pass { who: who.clone(), parent, epoch, ends: now() + PASS_MINUTES * 60 });
        }
        token
    }

    /// Opens one preview, once, on its own address.
    pub fn ticket(&self, preview: &str) -> String {
        let token = random();
        let mut all = self.tickets.lock().expect("no panics while held");
        all.retain(|_, (_, ends)| *ends > now());
        all.insert(digest(&token), (preview.into(), now() + 30));
        token
    }
    pub fn use_ticket(&self, token: &str) -> Option<String> {
        let (preview, ends) = self.tickets.lock().expect("no panics while held").remove(&digest(token))?;
        (ends > now()).then_some(preview)
    }

    /// A new session for the app's address.
    pub fn use_pass(&self, token: &str) -> Option<(String, u64)> {
        let p = self.passes.lock().expect("no panics while held").remove(&digest(token))?;
        let who = (p.ends > now()).then(|| self.person(&p.who.email))?.filter(|x| x.since == p.who.since)?;
        self.make(&who, Door::App, Some(p.parent), p.epoch).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> (tempfile::TempDir, Auth, Person) {
        let d = tempfile::tempdir().unwrap();
        let a = Auth::open(d.path(), "https://app.example").unwrap();
        a.add_person("ana@example.com", "Ana", None).unwrap();
        let p = a.person("ana@example.com").unwrap();
        (d, a, p)
    }

    #[test]
    fn nobody_can_edit_until_someone_is_added() {
        let d = tempfile::tempdir().unwrap();
        let a = Auth::open(d.path(), "https://app.example").unwrap();
        assert!(a.people().is_empty());
        assert!(a.invite("ana@example.com").is_err());
        // A damaged list lets nobody in, rather than everybody.
        a.add_person("ana@example.com", "Ana", None).unwrap();
        let (c, _) = a.session(&a.person("ana@example.com").unwrap(), Door::App).unwrap();
        fs::write(d.path().join("people.json"), "{").unwrap();
        assert!(a.check(&c, Door::App, true).is_none());
    }

    #[test]
    fn a_cookie_opens_one_door_and_cannot_be_made_up() {
        let (d, a, p) = auth();
        let (c, _) = a.session(&p, Door::App).unwrap();
        assert!(a.check(&c, Door::App, true).is_some());
        assert!(a.check(&c, Door::Gate, true).is_none());
        for bad in ["", ".", "..", "../people.json", &random(), &c[1..], &c.to_lowercase(), &digest(&c)] {
            assert!(a.check(bad, Door::App, true).is_none(), "{bad}");
        }
        // What is stored doesn't hold the cookie.
        let kept: Vec<_> = fs::read_dir(d.path().join("sessions")).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(kept.len(), 1);
        assert!(!kept[0].to_string_lossy().contains(&c) && !fs::read_to_string(&kept[0]).unwrap().contains(&c));
    }

    #[test]
    fn sessions_end() {
        let (_d, a, p) = auth();
        let (c, _) = a.session(&p, Door::App).unwrap();
        let file = a.session_file(&c);
        let set = |ends: u64, idle: u64| {
            let mut s: Session = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            (s.ends, s.idle) = (ends, idle);
            fs::write(&file, serde_json::to_vec(&s).unwrap()).unwrap();
        };
        set(now() - 1, now() + 99);
        assert!(a.check(&c, Door::App, true).is_none(), "after its last hour");
        set(now() + 99, now() - 1);
        assert!(a.check(&c, Door::App, true).is_none(), "unused for too long");
        // Use keeps it going, watching doesn't.
        let idle = || serde_json::from_slice::<Session>(&fs::read(&file).unwrap()).unwrap().idle;
        set(now() + 9999, now() + 100);
        assert!(a.check(&c, Door::App, false).is_some());
        assert!(idle() <= now() + 100);
        assert!(a.check(&c, Door::App, true).is_some());
        assert!(idle() > now() + 1000);
    }

    /// Moves a session's clock back.
    fn age(a: &Auth, cookie: &str, secs: u64) {
        let file = a.session_file(cookie);
        let mut s: Session = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        s.turned -= secs;
        fs::write(&file, serde_json::to_vec(&s).unwrap()).unwrap();
    }

    #[test]
    fn a_working_browser_moves_on_to_new_cookies() {
        let (_d, a, p) = auth();
        let (c0, _) = a.session(&p, Door::App).unwrap();
        assert!(a.renew(&c0, Door::App).is_none(), "too soon");
        age(&a, &c0, 6 * 60);
        let (c1, _) = a.renew(&c0, Door::App).unwrap();
        assert_eq!(a.renew(&c0, Door::App).unwrap().0, c1, "answers that cross give the same one");
        // An answer that never arrived does no harm: the old one goes on.
        assert!(a.check(&c0, Door::App, true).is_some());
        assert!(a.check(&c1, Door::App, true).is_some());
        assert!(a.check(&c0, Door::App, true).is_some(), "a request that left a moment before");
        assert!(a.renew(&c0, Door::App).is_none());
        assert!(a.check(&c1, Door::App, true).is_some());
        // Nobody can work out the next one, or skip ahead.
        let id = c1.split('.').next().unwrap();
        assert!(a.check(&format!("{id}.2.{}", c1.rsplit('.').next().unwrap()), Door::App, true).is_none());
        assert!(a.check(&c1, Door::App, true).is_some());
    }

    #[test]
    fn two_copies_of_a_cookie_end_both() {
        let (_d, a, p) = auth();
        let (copied, _) = a.session(&p, Door::App).unwrap();
        let (other, _) = a.session(&p, Door::Gate).unwrap();
        age(&a, &copied, 6 * 60);
        // Whoever moves on first, the owner or the thief, the other one is left with an old copy.
        let (next, _) = a.renew(&copied, Door::App).unwrap();
        assert!(a.check(&next, Door::App, true).is_some());
        age(&a, &next, 61);
        assert!(a.check(&copied, Door::App, true).is_none());
        assert!(a.check(&next, Door::App, true).is_none() && a.check(&other, Door::Gate, true).is_none());
    }

    #[test]
    fn working_in_the_app_keeps_the_way_to_send_open() {
        let (_d, a, p) = auth();
        let (g, _) = a.session(&p, Door::Gate).unwrap();
        let (c, life) = a.use_pass(&a.pass(&p, &g)).unwrap();
        assert!(life <= 2 * 3600);
        let set = |cookie: &str| {
            let file = a.session_file(cookie);
            let mut s: Session = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            s.idle = now() + 100;
            fs::write(&file, serde_json::to_vec(&s).unwrap()).unwrap();
        };
        let idle = |cookie: &str| serde_json::from_slice::<Session>(&fs::read(a.session_file(cookie)).unwrap()).unwrap().idle;
        set(&g);
        set(&c);
        a.check(&c, Door::App, false).unwrap();
        assert!(idle(&g) <= now() + 100, "an open tab isn't work");
        a.check(&c, Door::App, true).unwrap();
        assert!(idle(&g) > now() + 1000);
        // It keeps a session going. It never brings one back.
        a.sign_out(&p.email).unwrap();
        assert!(a.check(&c, Door::App, true).is_none() && a.check(&g, Door::Gate, true).is_none());
    }

    #[test]
    fn removing_someone_ends_everything_for_good() {
        let (_d, a, p) = auth();
        let (c, _) = a.session(&p, Door::App).unwrap();
        let (g, _) = a.session(&p, Door::Gate).unwrap();
        let link = a.invite("ana@example.com").unwrap();
        let saved = fs::read(a.session_file(&c)).unwrap();
        a.remove_person("ana@example.com").unwrap();
        assert!(a.check(&c, Door::App, true).is_none() && a.check(&g, Door::Gate, true).is_none());
        // Added back later: old cookies, links and even restored files stay dead.
        a.add_person("ana@example.com", "Ana", None).unwrap();
        fs::write(a.session_file(&c), saved).unwrap();
        assert!(a.check(&c, Door::App, true).is_none() && a.accept(&link).is_none());
    }

    #[test]
    fn signing_out_ends_every_copy_of_a_cookie() {
        let (_d, a, p) = auth();
        let (c, _) = a.session(&p, Door::App).unwrap();
        let saved = fs::read(a.session_file(&c)).unwrap();
        a.sign_out("ana@example.com").unwrap();
        assert!(a.check(&c, Door::App, true).is_none());
        // Even if a request that was under way writes its session back.
        fs::write(a.session_file(&c), saved).unwrap();
        assert!(a.check(&c, Door::App, true).is_none());
    }

    #[test]
    fn links_and_passes_work_once_and_not_for_long() {
        let (d, a, who) = auth();
        let t = a.invite("ana@example.com").unwrap();
        assert!(a.accept("nope").is_none());
        assert_eq!(a.peek(&t).unwrap().name, "Ana");
        assert!(a.accept(&t).is_some());
        assert!(a.peek(&t).is_none() && a.accept(&t).is_none());
        let (gate, _) = a.session(&who, Door::Gate).unwrap();
        let p = a.pass(&who, &gate);
        assert!(a.use_pass(&p).is_some());
        assert!(a.use_pass(&p).is_none());
        assert!(a.use_pass(&a.pass(&who, "")).is_none(), "only from a session that is open");
        assert!(a.invite("bob@example.com").is_err());
        let p = a.pass(&who, &gate);
        assert!(a.passes.lock().unwrap().values().all(|p| p.ends <= now() + 10 * 60));
        a.passes.lock().unwrap().values_mut().for_each(|p| p.ends = now());
        assert!(a.use_pass(&p).is_none(), "a pass is good for 10 minutes");
        let t = a.invite("ana@example.com").unwrap();
        let file = d.path().join("invites").join(digest(&t));
        let text = fs::read_to_string(&file).unwrap();
        let (ends, rest) = text.split_once('\n').unwrap();
        assert!(ends.parse::<u64>().unwrap() <= now() + 15 * 60);
        fs::write(&file, format!("{}\n{rest}", now())).unwrap();
        assert!(a.accept(&t).is_none(), "a link is good for 15 minutes");
    }

    #[test]
    fn a_previews_ticket_works_once_and_for_half_a_minute() {
        let (_d, a, _) = auth();
        let t = a.ticket("one");
        assert_eq!(a.use_ticket(&t).as_deref(), Some("one"));
        assert!(a.use_ticket(&t).is_none() && a.use_ticket("").is_none());
        let t = a.ticket("two");
        assert!(a.tickets.lock().unwrap().values().all(|(_, ends)| *ends <= now() + 30));
        a.tickets.lock().unwrap().values_mut().for_each(|t| t.1 = now());
        assert!(a.use_ticket(&t).is_none());
    }

    #[test]
    fn signing_out_or_removal_also_ends_what_was_on_its_way() {
        let (_d, a, who) = auth();
        let (gate, _) = a.session(&who, Door::Gate).unwrap();
        let (p, t) = (a.pass(&who, &gate), a.invite("ana@example.com").unwrap());
        a.sign_out("ana@example.com").unwrap();
        // One that is asked for with the old cookie just after counts for nothing either.
        let late = a.pass(&who, &gate);
        a.session(&who, Door::Gate).unwrap();
        assert!(a.use_pass(&p).is_none() && a.use_pass(&late).is_none() && a.accept(&t).is_none());
        let (gate, _) = a.session(&who, Door::Gate).unwrap();
        let p = a.pass(&who, &gate);
        a.remove_person("ana@example.com").unwrap();
        a.add_person("ana@example.com", "Ana", None).unwrap();
        assert!(a.use_pass(&p).is_none());
    }

    #[test]
    fn one_person_however_the_address_is_typed() {
        let (d, a, _) = auth();
        a.add_person(" Ana@Example.com ", "Ana", None).unwrap();
        assert_eq!(a.people().len(), 1);
        assert!(a.remove_person("anna@example.com").unwrap_err().to_string().contains("nobody was removed"));
        a.remove_person("ANA@example.com ").unwrap();
        assert!(a.people().is_empty());
        let typo = d.path().join("typo");
        assert!(Auth::existing(&typo, "").is_err() && !typo.exists());
    }

    #[test]
    fn a_session_is_for_one_address() {
        let (d, a, p) = auth();
        let (c, _) = a.session(&p, Door::App).unwrap();
        assert!(Auth::open(d.path(), "https://staging.example").unwrap().check(&c, Door::App, true).is_none());
    }

    #[test]
    fn only_this_user_can_read_the_folder() {
        use std::os::unix::fs::PermissionsExt;
        let (d, a, p) = auth();
        a.session(&p, Door::App).unwrap();
        a.invite("ana@example.com").unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        for sub in ["sessions", "invites", "epochs"] {
            assert_eq!(mode(&d.path().join(sub)), 0o700);
            for f in fs::read_dir(d.path().join(sub)).unwrap() {
                assert_eq!(mode(&f.unwrap().path()), 0o600);
            }
        }
        assert_eq!((mode(&d.path().join("key")), mode(&d.path().join("people.json"))), (0o600, 0o600));
    }

    #[test]
    fn commands_at_the_same_time_dont_undo_each_other() {
        let (d, a, _) = auth();
        std::thread::scope(|s| {
            for i in 0..8 {
                let d = &d;
                s.spawn(move || {
                    let a = Auth::open(d.path(), "").unwrap();
                    for n in 0..10 {
                        a.add_person(&format!("p{i}-{n}@example.com"), "P", None).unwrap();
                        if n % 2 == 0 {
                            a.remove_person(&format!("p{i}-{n}@example.com")).unwrap();
                        }
                    }
                });
            }
        });
        assert_eq!(a.people().len(), 1 + 8 * 5);
    }

    #[test]
    fn nothing_outlives_a_sign_out_that_it_crosses() {
        let (_d, a, who) = auth();
        for _ in 0..200 {
            let (gate, _) = a.session(&who, Door::Gate).unwrap();
            let passes: Vec<_> = (0..8).map(|_| a.pass(&who, &gate)).collect();
            let got = std::thread::scope(|s| {
                let thief = s.spawn(|| {
                    let old = passes.iter().filter_map(|p| a.use_pass(p)).collect::<Vec<_>>();
                    old.into_iter().chain((0..8).filter_map(|_| a.use_pass(&a.pass(&who, &gate)))).collect::<Vec<_>>()
                });
                a.sign_out("ana@example.com").unwrap();
                thief.join().unwrap()
            });
            assert!(got.iter().all(|(c, _)| a.check(c, Door::App, true).is_none()));
        }
    }

    #[test]
    fn a_damaged_list_is_never_written_over() {
        let (d, a, _) = auth();
        let file = d.path().join("people.json");
        let was = fs::read_to_string(&file).unwrap() + ",";
        fs::write(&file, &was).unwrap();
        let who = Who { issuer: "https://login.example".into(), id: "1".into(), email: Some("ana@example.com".into()), claimed: None };
        for e in [a.add_person("bob@example.com", "Bob", None).unwrap_err(), a.remove_person("ana@example.com").unwrap_err(), a.known_as(&who).unwrap_err()] {
            assert!(format!("{e:#}").contains("can't be read"), "{e:#}");
        }
        assert!(a.people().is_empty() && a.list().is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), was);
    }

    #[test]
    fn a_list_kept_elsewhere_stays_there() {
        let (d, a, _) = auth();
        let (file, real) = (d.path().join("people.json"), d.path().join("real.json"));
        fs::rename(&file, &real).unwrap();
        std::os::unix::fs::symlink(&real, &file).unwrap();
        a.add_person("bob@example.com", "Bob", None).unwrap();
        assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
        assert!(fs::read_to_string(&real).unwrap().contains("bob@"));
        fs::write(&real, "[]").unwrap();
        assert!(a.people().is_empty());
        // Gone for a moment isn't empty.
        fs::remove_file(&real).unwrap();
        assert!(a.add_person("bob@example.com", "Bob", None).is_err());
    }

    #[test]
    fn a_shorter_list_needs_no_room() {
        let (d, a, _) = auth();
        a.add_person("bob@example.com", "Bob", None).unwrap();
        let file = d.path().join("people.json");
        let bob = a.person("bob@example.com").unwrap();
        write_over(&file, &serde_json::to_vec(&[&bob]).unwrap()).unwrap();
        assert_eq!(a.list().unwrap(), [bob]);
        assert!(write_over(&file, &[b' '; 9999]).is_err());
    }

    #[test]
    fn someone_new_with_an_old_address_finds_nothing_there() {
        let (d, a, old) = auth();
        let home = d.path().join("ask/home").join(old.key());
        let out = d.path().join("ask/out").join(format!("{}-3", old.key()));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&out).unwrap();
        a.add_person("ana@example.com", "Ana B", None).unwrap();
        assert_eq!(a.person("ana@example.com").unwrap().key(), old.key(), "a new name is the same person");
        a.remove_person("ana@example.com").unwrap();
        assert!(!home.exists() && !out.exists());
        a.add_person("ana@example.com", "Ana", None).unwrap();
        assert_ne!(a.person("ana@example.com").unwrap().key(), old.key());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn clearing_a_folder_never_reaches_past_it() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let d = tempfile::tempdir().unwrap();
        let (own, other) = (d.path().join("own"), d.path().join("other"));
        fs::create_dir(&other).unwrap();
        fs::write(other.join("kept"), "x").unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o755)).unwrap();
        let mode = || fs::metadata(&other).unwrap().permissions().mode() & 0o777;
        for round in 0..40 {
            fs::create_dir_all(own.join("a/b")).unwrap();
            fs::create_dir(own.join("real")).unwrap();
            symlink(&other, own.join("link")).unwrap();
            fs::set_permissions(own.join("a"), fs::Permissions::from_mode(0o500)).unwrap();
            let over = std::sync::atomic::AtomicBool::new(false);
            std::thread::scope(|s| {
                // An agent that keeps putting a link where a folder was.
                s.spawn(|| {
                    while !over.load(std::sync::atomic::Ordering::Relaxed) {
                        let _ =
                            rustix::fs::renameat_with(rustix::fs::CWD, own.join("real"), rustix::fs::CWD, own.join("link"), rustix::fs::RenameFlags::EXCHANGE);
                    }
                });
                for _ in 0..50 {
                    open_up(&folder(rustix::fs::CWD, own.as_os_str()).unwrap(), 0);
                }
                over.store(true, std::sync::atomic::Ordering::Relaxed);
            });
            assert_eq!(mode(), 0o755, "round {round}");
            clear(&own);
            assert!(!own.exists());
        }
        symlink(&other, &own).unwrap();
        clear(&own);
        assert!(mode() == 0o755 && other.join("kept").exists() && !own.exists());
        // Deeper than any path can say.
        fs::create_dir(&own).unwrap();
        let mut at = folder(rustix::fs::CWD, own.as_os_str()).unwrap();
        for _ in 0..20_000 {
            rustix::fs::mkdirat(&at, "d", rustix::fs::Mode::from(0o700)).unwrap();
            at = folder(&at, "d".as_ref()).unwrap();
        }
        clear(&own);
        assert!(!own.exists());
    }

    #[test]
    fn a_second_gate_on_the_same_data_agrees() {
        let (d, a, p) = auth();
        let (c, _) = a.session(&p, Door::Gate).unwrap();
        assert!(Auth::open(d.path(), "https://app.example").unwrap().check(&c, Door::Gate, true).is_some());
    }
}
