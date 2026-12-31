//! Finds the editor where it shouldn't be: in a folder, or on the live address.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};

use crate::{
    auth::{Auth, Door, random},
    http::PAGE,
    origin,
};

/// Each is in every script, style and page of an editor build, or in what the gate adds to it.
const SIGNS: &[&str] = &["__LE__", "__LEQ__", "/__live/", "data-le=", "\"data-le\"", "`data-le`", "virtual:proteus", "$RefreshReg$"];
const MOST: u64 = 256 * 1024 * 1024;

fn signs(text: &str) -> Vec<&'static str> {
    let mut out: Vec<_> = SIGNS.iter().copied().filter(|s| text.contains(s)).collect();
    if text.contains("\"near\":[") && text.contains("\"files\":[") {
        out.push("a list of source files");
    }
    out
}

/// What gives a file away, by its name or by what it holds, compressed or not.
pub fn why(name: &str, bytes: &[u8]) -> Vec<String> {
    let mut out = vec![];
    if name.contains(PAGE) || name.contains("live-edit") {
        out.push("its name".into());
    }
    let plain = if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut b = vec![];
        flate2::read::MultiGzDecoder::new(bytes).take(MOST).read_to_end(&mut b).ok().map(|_| b)
    } else if name.ends_with(".br") {
        let mut b = vec![];
        brotli::Decompressor::new(bytes, 4096).take(MOST).read_to_end(&mut b).ok().map(|_| b)
    } else if [".zst", ".zip", ".tar", ".xz", ".bz2", ".7z"].iter().any(|x| name.ends_with(x)) {
        None
    } else {
        Some(bytes.to_vec())
    };
    match plain {
        Some(b) => out.extend(signs(&String::from_utf8_lossy(&b)).into_iter().map(String::from)),
        None => out.push("packed in a way that can't be checked".into()),
    }
    out
}

/// Every file under a folder, as a path from it.
pub fn files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut out = vec![];
    let mut todo = vec![PathBuf::new()];
    while let Some(dir) = todo.pop() {
        for e in fs::read_dir(root.join(&dir)).with_context(|| format!("reading {}", root.join(&dir).display()))? {
            let rel = dir.join(e?.file_name());
            if root.join(&rel).is_dir() { todo.push(rel) } else { out.push(rel) }
        }
    }
    out.sort();
    Ok(out)
}

/// Looks through a normal build. It has to look like one, or a wrong folder would pass as clean.
pub fn find(root: &Path) -> Result<Vec<String>> {
    ensure!(root.join("index.html").is_file(), "{} has no index.html, so it isn't a build of the site", root.display());
    let mut out = vec![];
    for f in files(root)? {
        let bytes = fs::read(root.join(&f)).with_context(|| format!("reading {}", f.display()))?;
        let why = why(&f.to_string_lossy(), &bytes);
        if !why.is_empty() {
            out.push(format!("{} ({})", f.display(), why.join(", ")));
        }
    }
    Ok(out)
}

/// Asks the live address as an editor and then as a visitor. It only ever asks for made-up addresses as
/// an editor, so a cache that breaks the rules is caught without filling it with the real page.
pub fn probe(auth: &Auth, app: &str, through: Option<&str>, routes: &[String]) -> Result<()> {
    struct Nobody<'a>(&'a Auth, String);
    impl Drop for Nobody<'_> {
        fn drop(&mut self) {
            if let Err(e) = self.0.remove_person(&self.1) {
                eprintln!("remove {} by hand: {e:#}", self.1);
            }
        }
    }
    let email = format!("probe-{}@localhost", random()[..12].replace(['-', '_'], "x").to_lowercase());
    auth.add_person(&email, "Probe")?;
    let made_up = Nobody(auth, email);
    let who = auth.person(&made_up.1).context("just added")?;
    let (cookie, _) = auth.session(&who, Door::App)?;
    let cookie = format!("{}={cookie}", Door::App.cookie(app.starts_with("https://")));

    let agent: ureq::Agent =
        ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(20))).max_redirects(0).build().into();
    let get = |path: &str, cookie: Option<&str>| -> Result<String> {
        let mut r = agent
            .get(format!("{}{path}", through.unwrap_or(app)))
            .header("host", origin::host(app))
            .header("accept", "text/html")
            .header("sec-fetch-site", "none")
            .header("sec-fetch-dest", "document");
        if let Some(c) = cookie {
            r = r.header("cookie", c);
        }
        let mut res = r.call().with_context(|| format!("asking for {app}{path}"))?;
        Ok(res.body_mut().with_config().limit(64 * 1024 * 1024).lossy_utf8(true).read_to_string()?)
    };
    let purge = "Something in front keeps answers it's told not to keep. Turn editing off, fix that, and empty its cache before anyone edits here again";
    let mut routes: Vec<String> = routes.iter().map(|r| format!("/{}", r.trim_matches('/'))).collect();
    routes.insert(0, "/".into());
    routes.dedup();
    // First, what visitors get now. A leak that's already there shows without us causing one.
    for r in &routes {
        ensure!(signs(&get(r, None)?).is_empty(), "a visitor to {r} is being sent the editor. {purge}");
    }
    for r in &routes {
        let path = format!("{}/{}", r.trim_end_matches('/'), random());
        ensure!(
            !signs(&get(&path, Some(&cookie))?).is_empty(),
            "the editor didn't get the editor build under {r}. Something in front keeps the cookie from the gate, or answers by itself"
        );
        for _ in 0..3 {
            if !signs(&get(&path, None)?).is_empty() {
                bail!("a visitor was sent a page an editor had just been given, under {r}. {purge}");
            }
        }
    }
    println!(
        "Checked {} and made-up pages under each. Visitors got none of the editor.\nA rule for one exact address isn't covered unless you name it with --route.",
        routes.join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn finds_the_editor_however_it_is_packed() {
        assert!(why("a.js", b"let a = 1").is_empty());
        for s in SIGNS {
            let text = format!("x{s}y");
            assert!(!why("a.js", text.as_bytes()).is_empty(), "{s}");
            let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
            gz.write_all(text.as_bytes()).unwrap();
            let gz = gz.finish().unwrap();
            // With or without a name that says so, as for files stored compressed.
            assert!(!why("a.js", &gz).is_empty() && !why("a.js.gz", &gz).is_empty());
            let mut br = vec![];
            brotli::CompressorWriter::new(&mut br, 4096, 5, 20).write_all(text.as_bytes()).unwrap();
            assert!(!why("a.js.br", &br).is_empty());
        }
        assert!(!why("index.html.editor", b"").is_empty() && !why("dist-live-edit/a.png", b"").is_empty());
        assert!(!why("a.zst", b"x").is_empty() && !why("a.js.br", b"not brotli at all").is_empty());
        assert!(!why("data.json", br#"{"files":["a.ts"],"near":[[]]}"#).is_empty());
    }
}
