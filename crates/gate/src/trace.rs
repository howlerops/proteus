//! Finds the editor where it shouldn't be: in a folder, or on the live address.

use std::{fs, path::Path, time::Duration};

use anyhow::{Context, Result, bail, ensure};

use crate::{
    auth::{Auth, Door},
    http::PAGE,
};

/// Each is in every editor build or in the scripts the gate adds, and none belongs in a normal build.
const SIGNS: &[&str] = &["__LE__", "__LEQ__", "/__live/", "data-le=", "\"data-le\"", "`data-le`", "virtual:proteus", "$RefreshReg$"];

fn signs(text: &str) -> Vec<&'static str> {
    SIGNS.iter().copied().filter(|s| text.contains(s)).collect()
}

/// Every file under a folder that has something of the editor in it.
pub fn find(root: &Path) -> Result<Vec<String>> {
    let mut out = vec![];
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for e in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
            let path = e?.path();
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if path.is_dir() {
                todo.push(path);
                continue;
            }
            let text = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
            let mut why = signs(&String::from_utf8_lossy(&text));
            if name.ends_with(PAGE) || name.contains("live-edit") {
                why.push("its name");
            }
            if !why.is_empty() {
                out.push(format!("{} ({})", path.display(), why.join(", ")));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// An editor asks first, because a cache would then hold the wrong answer for the visitor.
pub fn probe(auth: &Auth, origin: &str, email: &str) -> Result<()> {
    let who = auth.people().into_iter().find(|p| p.email == email).with_context(|| format!("{email} isn't an editor"))?;
    let (cookie, _) = auth.session(&who, Door::App)?;
    let done = ask(origin, &format!("{}={cookie}", Door::App.cookie(origin.starts_with("https://"))));
    auth.sign_out(email)?;
    done
}

fn ask(origin: &str, cookie: &str) -> Result<()> {
    let agent: ureq::Agent =
        ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(20))).max_redirects(0).build().into();
    let get = |path: &str, page: bool, cookie: Option<&str>| -> Result<(u16, String)> {
        let mut r = agent.get(format!("{origin}{path}")).header("accept", if page { "text/html" } else { "*/*" }).header("sec-fetch-site", "same-origin");
        r = r.header("sec-fetch-dest", if page { "document" } else { "script" });
        if let Some(c) = cookie {
            r = r.header("cookie", c);
        }
        let mut res = r.call().with_context(|| format!("asking for {origin}{path}"))?;
        Ok((res.status().as_u16(), res.body_mut().with_config().limit(64 * 1024 * 1024).lossy_utf8(true).read_to_string()?))
    };
    let (_, page) = get("/", true, Some(cookie))?;
    ensure!(!signs(&page).is_empty(), "the editor didn't get the editor build. Something in front keeps the cookie from the gate, or answers by itself");
    // What the editor's page loads: the gate's own scripts and the build's files.
    let mut paths = vec!["/".to_string()];
    for part in page.split(['"', '\'']).filter(|p| p.starts_with('/') && !p.starts_with("//")) {
        if !paths.iter().any(|p| p == part) {
            paths.push(part.into());
        }
    }
    for p in &paths[1..] {
        get(p, false, Some(cookie))?;
    }
    let mut leaks = vec![];
    for p in &paths {
        let (status, body) = get(p, p == "/", None)?;
        if status < 400 && !signs(&body).is_empty() {
            leaks.push(p.clone());
        }
    }
    if !leaks.is_empty() {
        bail!(
            "a visitor was sent what an editor had just been given: {}. Something in front keeps answers it's told not to keep. Take the editor off this address until that's fixed",
            leaks.join(", ")
        );
    }
    println!("{} addresses checked. Visitors get none of the editor", paths.len());
    Ok(())
}
