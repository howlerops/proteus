//! Who is asking. Cookies are signed, name one person and one address, and are checked against the
//! list of people on every request, so taking someone off the list works at once.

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
            (Self::App, true) => "__Host-live",
            (Self::App, false) => "live",
            (Self::Gate, true) => "__Host-live-gate",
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

const APP_HOURS: u64 = 8;
const GATE_HOURS: u64 = 12;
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
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join("invites"))?;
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

    pub fn sign(&self, text: &str) -> String {
        format!("{}.{}", B64.encode(text), B64.encode(self.mac(text).finalize().into_bytes()))
    }

    fn unsign(&self, token: &str) -> Option<String> {
        let (text, mac) = token.split_once('.')?;
        let text = String::from_utf8(B64.decode(text).ok()?).ok()?;
        self.mac(&text).verify_slice(&B64.decode(mac).ok()?).ok()?;
        Some(text)
    }

    pub fn people(&self) -> Vec<Person> {
        fs::read(self.dir.join("people.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn add_person(&self, p: Person) -> Result<()> {
        ensure!(p.email.contains('@') && !p.email.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"".contains(c)), "that isn't an email address");
        ensure!(!p.name.trim().is_empty() && !p.name.chars().any(|c| c.is_control() || "<>".contains(c)), "that name can't be used");
        let mut all = self.people();
        all.retain(|x| x.email != p.email);
        all.push(p);
        write_private(&self.dir.join("people.json"), &serde_json::to_vec_pretty(&all)?)
    }

    pub fn remove_person(&self, email: &str) -> Result<()> {
        let mut all = self.people();
        all.retain(|x| x.email != email);
        write_private(&self.dir.join("people.json"), &serde_json::to_vec_pretty(&all)?)
    }

    fn person(&self, email: &str) -> Option<Person> {
        self.people().into_iter().find(|p| p.email == email)
    }

    /// The value of a new cookie, and how long it lasts in seconds.
    pub fn session(&self, email: &str, door: Door) -> (String, u64) {
        let life = 3600 * if door == Door::App { APP_HOURS } else { GATE_HOURS };
        (self.sign(&format!("{}\n{}\n{email}", door.tag(), now() + life)), life)
    }

    pub fn check(&self, cookie: &str, door: Door) -> Option<Person> {
        let text = self.unsign(cookie)?;
        let mut parts = text.splitn(3, '\n');
        let (tag, exp, email) = (parts.next()?, parts.next()?.parse::<u64>().ok()?, parts.next()?);
        if tag != door.tag() || exp <= now() {
            return None;
        }
        self.person(email)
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
        write_private(&self.dir.join("invites").join(digest(&token)), format!("{}\n{email}", now() + INVITE_MINUTES * 60).as_bytes())?;
        Ok(token)
    }

    pub fn accept(&self, token: &str) -> Option<Person> {
        let file = self.dir.join("invites").join(digest(token));
        let text = fs::read_to_string(&file).ok()?;
        // Whoever removes the file is the one who used it.
        fs::remove_file(&file).ok()?;
        let (exp, email) = text.split_once('\n')?;
        (exp.parse::<u64>().ok()? > now()).then(|| self.person(email))?
    }

    pub fn pass(&self, email: &str) -> String {
        let token = random();
        let mut all = self.passes.lock().expect("no panics while held");
        all.retain(|_, (_, exp)| *exp > now());
        all.insert(digest(&token), (email.into(), now() + 30));
        token
    }

    pub fn use_pass(&self, token: &str) -> Option<Person> {
        let (email, exp) = self.passes.lock().expect("no panics while held").remove(&digest(token))?;
        (exp > now()).then(|| self.person(&email))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> (tempfile::TempDir, Auth) {
        let d = tempfile::tempdir().unwrap();
        let a = Auth::open(d.path()).unwrap();
        a.add_person(Person { email: "ana@example.com".into(), name: "Ana".into() }).unwrap();
        (d, a)
    }

    #[test]
    fn cookies_fit_one_door_and_end_with_the_person() {
        let (_d, a) = auth();
        let (c, _) = a.session("ana@example.com", Door::App);
        assert!(a.check(&c, Door::App).is_some());
        assert!(a.check(&c, Door::Gate).is_none());
        let mut forged = c.clone();
        forged.replace_range(0..1, if c.starts_with('A') { "B" } else { "A" });
        assert!(a.check(&forged, Door::App).is_none());
        a.remove_person("ana@example.com").unwrap();
        assert!(a.check(&c, Door::App).is_none());
    }

    #[test]
    fn links_work_once() {
        let (_d, a) = auth();
        let t = a.invite("ana@example.com").unwrap();
        assert!(a.accept("nope").is_none());
        assert!(a.accept(&t).is_some());
        assert!(a.accept(&t).is_none());
        let p = a.pass("ana@example.com");
        assert!(a.use_pass(&p).is_some());
        assert!(a.use_pass(&p).is_none());
        assert!(a.invite("bob@example.com").is_err());
    }

    #[test]
    fn a_second_gate_on_the_same_data_agrees() {
        let (d, a) = auth();
        let (c, _) = a.session("ana@example.com", Door::Gate);
        assert!(Auth::open(d.path()).unwrap().check(&c, Door::Gate).is_some());
    }
}
