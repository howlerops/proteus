//! Who is asking. A cookie is a random name for a session kept here, so it can't be made up, and ending
//! the session or taking the person off the list works on the very next request.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub email: String,
    pub name: String,
    /// New each time someone is added, so nothing from before they were removed works again.
    #[serde(default)]
    pub since: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Session {
    email: String,
    since: String,
    /// Changes when they sign out, which ends every session made before.
    epoch: String,
    door: String,
    /// Ends then, whatever happens.
    ends: u64,
    /// Ends then if it isn't used.
    idle: u64,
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

const HOURS: u64 = 8;
const IDLE_MINUTES: u64 = 60;
const INVITE_MINUTES: u64 = 15;

pub struct Auth {
    key: [u8; 32],
    dir: PathBuf,
    /// One-time passes from the gate's address to the app's.
    passes: Mutex<HashMap<String, (String, u64)>>,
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
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let tmp = path.with_extension(format!("tmp-{}", &random()[..8]));
    fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?.write_all(bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

impl Auth {
    pub fn open(dir: &Path) -> Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        for sub in ["invites", "sessions", "epochs"] {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join(sub))?;
        }
        let file = dir.join("key");
        if !file.exists() {
            let mut b = [0u8; 32];
            getrandom::fill(&mut b)?;
            write_private(&file, &b)?;
        }
        let key = fs::read(&file)?.try_into().ok().context("the key file is damaged")?;
        Ok(Self { key, dir: dir.into(), passes: Mutex::default() })
    }

    fn mac(&self, text: &str) -> Hmac<Sha256> {
        let mut m = Hmac::<Sha256>::new_from_slice(&self.key).expect("any length works");
        m.update(text.as_bytes());
        m
    }

    pub fn people(&self) -> Vec<Person> {
        fs::read(self.dir.join("people.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Two commands at once must not undo each other: a removed person could come back.
    fn alone(&self) -> Result<fs::File> {
        let f = fs::File::options().create(true).append(true).open(self.dir.join("people.lock"))?;
        f.lock()?;
        Ok(f)
    }

    pub fn add_person(&self, email: &str, name: &str) -> Result<()> {
        ensure!(email.contains('@') && !email.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"".contains(c)), "that isn't an email address");
        ensure!(!name.trim().is_empty() && !name.chars().any(|c| c.is_control() || "<>".contains(c)), "that name can't be used");
        let _held = self.alone()?;
        let mut all = self.people();
        let since = all.iter().find(|x| x.email == email).map_or_else(random, |x| x.since.clone());
        all.retain(|x| x.email != email);
        all.push(Person { email: email.into(), name: name.into(), since });
        write_private(&self.dir.join("people.json"), &serde_json::to_vec_pretty(&all)?)
    }

    pub fn remove_person(&self, email: &str) -> Result<()> {
        let _held = self.alone()?;
        let mut all = self.people();
        all.retain(|x| x.email != email);
        write_private(&self.dir.join("people.json"), &serde_json::to_vec_pretty(&all)?)?;
        self.sign_out(email)
    }

    fn person(&self, email: &str) -> Option<Person> {
        self.people().into_iter().find(|p| p.email == email)
    }

    fn session_file(&self, cookie: &str) -> PathBuf {
        // Only a hash is kept, so reading this folder doesn't give anyone a cookie.
        self.dir.join("sessions").join(digest(cookie))
    }

    /// The value of a new cookie, and how long it can last in seconds.
    pub fn session(&self, who: &Person, door: Door) -> Result<(String, u64)> {
        self.sweep();
        let (cookie, life) = (random(), HOURS * 3600);
        let s = Session {
            email: who.email.clone(),
            since: who.since.clone(),
            epoch: self.epoch(&who.email),
            door: door.tag().into(),
            ends: now() + life,
            idle: now() + IDLE_MINUTES * 60,
        };
        write_private(&self.session_file(&cookie), &serde_json::to_vec(&s)?)?;
        Ok((cookie, life))
    }

    /// `used` is false for a page that is only keeping watch, so an open tab doesn't stay signed in all day.
    pub fn check(&self, cookie: &str, door: Door, used: bool) -> Option<Person> {
        let file = self.session_file(cookie);
        let mut s: Session = serde_json::from_slice(&fs::read(&file).ok()?).ok()?;
        if s.door != door.tag() || s.ends <= now() || s.idle <= now() {
            return None;
        }
        let who = self.person(&s.email).filter(|p| p.since == s.since && self.epoch(&p.email) == s.epoch)?;
        let idle = now() + IDLE_MINUTES * 60;
        // Not on every request, and never for one that was ended in the meantime.
        if used && idle > s.idle + 60 && file.exists() {
            s.idle = idle;
            let _ = write_private(&file, &serde_json::to_vec(&s).ok()?);
        }
        Some(who)
    }

    fn epoch(&self, email: &str) -> String {
        fs::read_to_string(self.dir.join("epochs").join(digest(email))).unwrap_or_default()
    }

    fn each_session(&self, gone: impl Fn(&Session) -> bool) -> Result<()> {
        for e in fs::read_dir(self.dir.join("sessions"))? {
            let path = e?.path();
            let s = fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Session>(&b).ok());
            if s.is_none_or(|s| gone(&s)) {
                let _ = fs::remove_file(path);
            }
        }
        Ok(())
    }
    /// Ends every session someone has, on every device.
    pub fn sign_out(&self, email: &str) -> Result<()> {
        write_private(&self.dir.join("epochs").join(digest(email)), random().as_bytes())?;
        self.each_session(|s| s.email == email)
    }
    fn sweep(&self) {
        let _ = self.each_session(|s| s.ends <= now() || s.idle <= now());
    }

    /// A token for forms, tied to the cookie it was shown with.
    pub fn form_token(&self, cookie: &str) -> String {
        B64.encode(self.mac(&format!("form\n{cookie}")).finalize().into_bytes())
    }
    pub fn check_form(&self, cookie: &str, token: &str) -> bool {
        B64.decode(token).is_ok_and(|t| self.mac(&format!("form\n{cookie}")).verify_slice(&t).is_ok())
    }

    /// A sign-in link's secret. Only its hash is kept, and it works once.
    pub fn invite(&self, email: &str) -> Result<String> {
        ensure!(self.person(email).is_some(), "add {email} first");
        let token = random();
        let since = self.person(email).map(|p| p.since).unwrap_or_default();
        write_private(&self.dir.join("invites").join(digest(&token)), format!("{}\n{since}\n{email}", now() + INVITE_MINUTES * 60).as_bytes())?;
        Ok(token)
    }

    fn invited(&self, token: &str) -> Option<Person> {
        let text = fs::read_to_string(self.dir.join("invites").join(digest(token))).ok()?;
        let mut parts = text.splitn(3, '\n');
        let (ends, since, email) = (parts.next()?.parse::<u64>().ok()?, parts.next()?, parts.next()?);
        (ends > now()).then(|| self.person(email))?.filter(|p| p.since == since)
    }
    /// Who a link is for, without using it up.
    pub fn peek(&self, token: &str) -> Option<Person> {
        self.invited(token)
    }
    pub fn accept(&self, token: &str) -> Option<Person> {
        let who = self.invited(token);
        // Whoever removes the file is the one who used it.
        fs::remove_file(self.dir.join("invites").join(digest(token))).ok()?;
        who
    }

    pub fn pass(&self, email: &str) -> String {
        let token = random();
        let mut all = self.passes.lock().expect("no panics while held");
        all.retain(|_, (_, ends)| *ends > now());
        all.insert(digest(&token), (email.into(), now() + 30));
        token
    }

    pub fn use_pass(&self, token: &str) -> Option<Person> {
        let (email, ends) = self.passes.lock().expect("no panics while held").remove(&digest(token))?;
        (ends > now()).then(|| self.person(&email))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> (tempfile::TempDir, Auth, Person) {
        let d = tempfile::tempdir().unwrap();
        let a = Auth::open(d.path()).unwrap();
        a.add_person("ana@example.com", "Ana").unwrap();
        let p = a.person("ana@example.com").unwrap();
        (d, a, p)
    }

    #[test]
    fn nobody_can_edit_until_someone_is_added() {
        let d = tempfile::tempdir().unwrap();
        let a = Auth::open(d.path()).unwrap();
        assert!(a.people().is_empty());
        assert!(a.invite("ana@example.com").is_err());
        // A damaged list lets nobody in, rather than everybody.
        a.add_person("ana@example.com", "Ana").unwrap();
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
        a.add_person("ana@example.com", "Ana").unwrap();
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
    fn links_work_once() {
        let (_d, a, _) = auth();
        let t = a.invite("ana@example.com").unwrap();
        assert!(a.accept("nope").is_none());
        assert_eq!(a.peek(&t).unwrap().name, "Ana");
        assert!(a.accept(&t).is_some());
        assert!(a.peek(&t).is_none() && a.accept(&t).is_none());
        let p = a.pass("ana@example.com");
        assert!(a.use_pass(&p).is_some());
        assert!(a.use_pass(&p).is_none());
        assert!(a.invite("bob@example.com").is_err());
    }

    #[test]
    fn a_second_gate_on_the_same_data_agrees() {
        let (d, a, p) = auth();
        let (c, _) = a.session(&p, Door::Gate).unwrap();
        assert!(Auth::open(d.path()).unwrap().check(&c, Door::Gate, true).is_some());
    }
}
