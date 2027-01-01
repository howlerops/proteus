//! Finds the editor where it shouldn't be: in a folder, or on the live address.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use sha2::Digest;

use crate::{
    auth::{Auth, Door, random},
    files::{self, PAGE},
    origin,
};

/// Each is in every script, style and page of an editor build, or in what the gate adds to it.
const SIGNS: &[&str] = &["__LE__", "__LEQ__", "/__live/", "virtual:proteus", "$RefreshReg$"];
/// More than this is never unpacked or held in memory.
const MOST: u64 = 256 * 1024 * 1024;
/// How many times something may be packed in something else.
const DEEP: u8 = 5;

fn signs(text: &str) -> Vec<&'static str> {
    let mut out: Vec<_> = SIGNS.iter().copied().filter(|s| text.contains(s)).collect();
    // Written in many ways, in any quotes. `data-left` and the like are someone else's.
    if text.match_indices("data-le").any(|(i, m)| !text[i + m.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_')) {
        out.push("data-le");
    }
    let list =
        |name: &str| text.match_indices(name).any(|(i, m)| text[i + m.len()..].trim_start().strip_prefix(':').is_some_and(|t| t.trim_start().starts_with('[')));
    if list("\"near\"") && list("\"files\"") {
        out.push("a list of source files");
    }
    out
}

/// The same text with what bundlers and page makers write in place of plain characters put back:
/// `\u002f`, `\x2f`, `\/`, `%2F` and `&#x2F;`.
fn plain(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let hex = |from: usize, to: usize| b.get(from..to).and_then(|h| u32::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()).and_then(char::from_u32);
    let mut out = String::new();
    let (mut kept, mut i) = (0, 0);
    while i < b.len() {
        let (c, end) = match (b[i], b.get(i + 1)) {
            (b'\\', Some(b'u')) if b.get(i + 2) == Some(&b'{') => {
                let end = b[i..].iter().take(12).position(|c| *c == b'}').map_or(i, |n| i + n);
                (hex(i + 3, end), end + 1)
            }
            (b'\\', Some(b'u')) => (hex(i + 2, i + 6), i + 6),
            (b'\\', Some(b'x')) => (hex(i + 2, i + 4), i + 4),
            (b'\\', Some(b'/' | b'"' | b'\'' | b'`')) => (Some(b[i + 1] as char), i + 2),
            (b'%', _) => (hex(i + 1, i + 3).filter(char::is_ascii), i + 3),
            (b'&', Some(b'#')) => {
                let end = b[i..].iter().take(10).position(|c| *c == b';').map_or(i, |n| i + n);
                let n = b.get(i + 2..end).and_then(|t| std::str::from_utf8(t).ok()).unwrap_or("");
                let n = n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok());
                (n.and_then(char::from_u32), end + 1)
            }
            _ => (None, 0),
        };
        match c {
            Some(c) => {
                out.push_str(&text[kept..i]);
                out.push(c);
                (kept, i) = (end, end);
            }
            None => i += 1,
        }
    }
    (kept > 0).then(|| out + &text[kept..])
}

/// How far a file could be read, on top of any signs that were seen in it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    /// All of it is text, or unpacks into text.
    Text,
    /// Unknown bytes, such as a picture's.
    Bytes,
    /// Packed in a way that isn't read here, or too big or too deep to.
    Shut,
}

fn add(out: &mut Vec<String>, more: Vec<&'static str>) {
    for s in more {
        if !out.iter().any(|o| o == s) {
            out.push(s.into());
        }
    }
}

/// Everything a file holds, however it's packed. A server can hand out compressed files under their
/// normal names, and a bundler can put one file inside another.
fn search(bytes: &[u8], deep: u8, out: &mut Vec<String>) -> How {
    let wide = |b: &[u8], one: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.as_chunks().0.iter().map(|c| one(*c)).collect::<Vec<_>>());
    let text = match bytes {
        [0xff, 0xfe, rest @ ..] => Some(wide(rest, u16::from_le_bytes)),
        [0xfe, 0xff, rest @ ..] => Some(wide(rest, u16::from_be_bytes)),
        _ => std::str::from_utf8(bytes).ok().map(String::from),
    };
    let odd = |c: char| c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\u{c}' | '\u{b}');
    let letters = text.is_some();
    let is_text = text.as_ref().is_some_and(|t| !t.contains(odd));
    let mut text = text.unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned());
    // Wide characters without the mark that says so.
    if text.contains('\0') {
        text.retain(|c| c != '\0');
    }
    add(out, signs(&text));
    if deep > 0 {
        inside(&text, deep, out);
    }
    for _ in 0..3 {
        let Some(t) = plain(&text) else { break };
        add(out, signs(&t));
        if deep > 0 {
            inside(&t, deep, out);
        }
        text = t;
    }
    if is_text {
        return How::Text;
    }
    const SHUT: &[&[u8]] = &[
        b"\x28\xb5\x2f\xfd",
        b"PK\x03\x04",
        b"\xfd7zXZ\0",
        b"BZh",
        b"7z\xbc\xaf\x27\x1c",
        b"Rar!",
        b"\x04\x22\x4d\x18",
        b"\xffDCB",
        b"\x5e\x2a\x4d\x18",
        b"\x1f\x9d",
    ];
    // Zstandard may start with a frame to skip, numbered from 0 to 15.
    if SHUT.iter().any(|m| bytes.starts_with(m)) || matches!(bytes, [0x50..=0x5f, 0x2a, 0x4d, 0x18, ..]) {
        return How::Shut;
    }
    if deep == 0 {
        return How::Shut;
    }
    let mut best = How::Bytes;
    for (whole, b) in unpacked(bytes) {
        if b.len() as u64 >= MOST {
            return How::Shut;
        }
        // Even half a file can hold a sign.
        let r = if b.is_empty() { How::Bytes } else { search(&b, deep - 1, out) };
        if whole && r != How::Bytes && best != How::Text {
            best = r;
        }
    }
    // Text with a stray control character in it, as minified code has, or in an old single-byte set.
    let old = !bytes.iter().any(|b| *b < 32 && !matches!(b, 9..=13)) && bytes.iter().filter(|b| b.is_ascii()).count() * 10 > bytes.len() * 7;
    if best == How::Bytes && (letters || old) { How::Text } else { best }
}

/// What each way of packing makes of these bytes, and whether that took all of them.
fn unpacked(bytes: &[u8]) -> Vec<(bool, Vec<u8>)> {
    fn all(r: impl Read) -> (bool, Vec<u8>) {
        let mut b = vec![];
        let whole = r.take(MOST).read_to_end(&mut b).is_ok();
        (whole, b)
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return vec![all(flate2::read::MultiGzDecoder::new(bytes))];
    }
    vec![all(brotli::Decompressor::new(bytes, 4096)), all(flate2::read::ZlibDecoder::new(bytes)), all(flate2::read::DeflateDecoder::new(bytes))]
}

/// Files a bundler wrote into this one as base64, such as a worker, a page or a source map.
fn inside(text: &str, deep: u8, out: &mut Vec<String>) {
    use base64::{Engine, alphabet, engine::DecodePaddingMode, engine::GeneralPurpose, engine::GeneralPurposeConfig};
    let loose = GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent).with_decode_allow_trailing_bits(true);
    for run in text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '-' | '_'))).filter(|r| r.len() >= 12) {
        let set = if run.contains(['-', '_']) { &alphabet::URL_SAFE } else { &alphabet::STANDARD };
        // One letter over is never the end of real base64.
        let run = if run.len() % 4 == 1 { &run[..run.len() - 1] } else { run };
        if let Ok(b) = GeneralPurpose::new(set, loose).decode(run) {
            // Only long ones can hold something packed. Most of the rest are names.
            if b.len() >= 48 {
                search(&b, deep - 1, out);
            } else {
                add(out, signs(&String::from_utf8_lossy(&b)));
            }
        }
    }
}

/// What a browser runs, draws or reads as text, so it must be possible to read it here too. Files with
/// no ending count, unless they start as a picture, a font or the like does.
const READ: &[&str] = &["js", "mjs", "cjs", "jsx", "css", "html", "htm", "xhtml", "shtml", "json", "map", "webmanifest", "svg", "xml", "txt", ""];
const PACKED: &[&str] = &["gz", "br"];
const SHUT: &[&str] = &["zst", "zip", "tar", "tgz", "xz", "bz2", "7z", "rar", "lz4", "zz", "deflate"];
/// Papers people download that happen to be zip files.
const PAPERS: &[&str] = &["docx", "xlsx", "pptx", "odt", "ods", "odp", "epub", "usdz", "pages", "numbers", "key"];

fn media(b: &[u8]) -> bool {
    const STARTS: &[&[u8]] = &[
        b"\x89PNG",
        b"\xff\xd8\xff",
        b"GIF8",
        b"RIFF",
        b"\0\0\x01\0",
        b"wOFF",
        b"wOF2",
        b"OTTO",
        b"\0\x01\0\0",
        b"true",
        b"ttcf",
        b"\0asm",
        b"OggS",
        b"fLaC",
        b"ID3",
        b"\x1a\x45\xdf\xa3",
        b"%PDF",
        b"\xff\x0a",
        b"\0\0\0\x0cJXL ",
        b"BM",
        b"\0\0\0\x01Bud1", // What macOS leaves in folders.
    ];
    STARTS.iter().any(|m| b.starts_with(m)) || b.get(4..8) == Some(b"ftyp")
}

/// The ending of a file's name in small letters, and the name without it.
fn ending(name: &str) -> (&str, String) {
    let file = name.rsplit('/').next().unwrap_or(name);
    match file.rsplit_once('.') {
        Some((stem, end)) if !stem.is_empty() => (&name[..name.len() - end.len() - 1], end.to_lowercase()),
        _ => (name, String::new()),
    }
}

fn odd_name(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains(PAGE) || name.contains("live-edit")
}

const CANT: &str = "packed in a way that can't be checked";

/// What gives a file away, by its name or by what it holds, compressed or not.
pub fn why(name: &str, bytes: &[u8]) -> Vec<String> {
    let mut out = vec![];
    if odd_name(name) {
        out.push("its name".into());
    }
    let (stem, end) = ending(name);
    let packed = PACKED.contains(&end.as_str());
    let inner = if packed { ending(stem).1 } else { end.clone() };
    let mut found = vec![];
    let mut read = search(bytes, DEEP, &mut found);
    // It says it's packed, so it has to unpack.
    if packed && !unpacked(bytes).iter().any(|(whole, _)| *whole) {
        read = How::Shut;
    }
    out.append(&mut found);
    if SHUT.contains(&end.as_str()) || (read == How::Shut && !PAPERS.contains(&inner.as_str()) && !media(bytes)) {
        out.push(CANT.into());
    } else if read == How::Bytes && READ.contains(&inner.as_str()) && !(inner.is_empty() && media(bytes)) {
        out.push(if packed { CANT } else { "it doesn't read as text" }.into());
    }
    out
}

/// The same for a file on disk, with a fingerprint of what it held. Big pictures and films are never
/// held in memory whole.
pub fn look(name: &str, file: &mut fs::File) -> std::io::Result<(Vec<String>, [u8; 32])> {
    let size = file.metadata()?.len();
    let mut digest = sha2::Sha256::new();
    let mut part = vec![];
    file.by_ref().take(1 << 20).read_to_end(&mut part)?;
    let end = ending(name).1;
    if size > 1 << 20 && !READ.contains(&end.as_str()) && !PACKED.contains(&end.as_str()) && (media(&part) || size > MOST) {
        let mut out: Vec<String> = if odd_name(name) { vec!["its name".into()] } else { vec![] };
        let mut tail = vec![];
        while !part.is_empty() {
            digest.update(&part);
            tail.extend_from_slice(&part);
            add(&mut out, signs(&String::from_utf8_lossy(&tail)));
            // A sign may lie across two parts.
            tail.drain(..tail.len().saturating_sub(64));
            part.clear();
            file.by_ref().take(1 << 20).read_to_end(&mut part)?;
        }
        return Ok((out, digest.finalize().into()));
    }
    file.by_ref().take(MOST).read_to_end(&mut part)?;
    digest.update(&part);
    let out = if part.len() as u64 >= MOST { vec![CANT.into()] } else { why(name, &part) };
    Ok((out, digest.finalize().into()))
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
        let why = files::why(&root.join(&f), &f.to_string_lossy()).with_context(|| format!("reading {}", f.display()))?;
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
    // Left by one that was stopped in the middle. Its session is over by now, or will be in a few minutes.
    for p in auth.list()?.iter().filter(|p| p.email.starts_with("probe-") && p.email.ends_with("@localhost")) {
        auth.remove_person(&p.email)?;
    }
    let email = format!("probe-{}@localhost", random()[..12].replace(['-', '_'], "x").to_lowercase());
    auth.add_person(&email, "Probe", None)?;
    let made_up = Nobody(auth, email);
    let who = auth.person(&made_up.1).context("just added")?;
    let (cookie, _) = auth.session(&who, Door::App)?;
    auth.shorten(&cookie, 300)?;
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

    fn gzip(b: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        e.write_all(b).unwrap();
        e.finish().unwrap()
    }
    fn zlib(b: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
        e.write_all(b).unwrap();
        e.finish().unwrap()
    }
    fn deflate(b: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::default());
        e.write_all(b).unwrap();
        e.finish().unwrap()
    }
    fn brotli(b: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        brotli::CompressorWriter::new(&mut out, 4096, 5, 20).write_all(b).unwrap();
        out
    }
    fn base64(b: &[u8]) -> Vec<u8> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        format!("new Worker(\"data:text/javascript;base64,{}\")", STANDARD.encode(b)).into_bytes()
    }
    fn wide(b: &[u8]) -> Vec<u8> {
        b.iter().flat_map(|b| [*b, 0]).collect()
    }
    fn page() -> Vec<u8> {
        format!("/*__LE__*/{}", (0..200).map(|i| format!("function f{i}(a){{return a+{i}}}\n")).collect::<String>()).into_bytes()
    }

    #[test]
    fn finds_what_a_server_would_unpack_whatever_the_file_is_called() {
        let bad = page();
        let good: Vec<u8> = bad[10..].to_vec();
        type Pack = fn(&[u8]) -> Vec<u8>;
        let packs: [(&str, Pack); 10] = [
            ("gzip", gzip),
            ("brotli", brotli),
            ("zlib", zlib),
            ("deflate", deflate),
            ("base64", base64),
            ("wide", wide),
            ("wide, marked", |b| [&[0xff, 0xfe][..], &wide(b)].concat()),
            ("marked", |b| [&[0xef, 0xbb, 0xbf][..], b].concat()),
            ("brotli in gzip", |b| gzip(&brotli(b))),
            ("gzip in base64 in brotli", |b| brotli(&base64(&gzip(b)))),
        ];
        for (how, pack) in packs {
            for name in ["assets/a.js", "a.JS", "a.css", "index.html", "data.json", "worker", "logo.png", "film.mp4", "x.bin"] {
                let found = why(name, &pack(&bad));
                assert!(found.iter().any(|f| f == "__LE__"), "{how} {name}: {found:?}");
                assert_eq!(why(name, &pack(&good)), [""; 0], "{how} {name}");
            }
        }
    }

    #[test]
    fn what_cant_be_read_isnt_waved_through() {
        // The start of a Zstandard file, and of one that begins with a frame to skip.
        let zstd = [&[0x28, 0xb5, 0x2f, 0xfd, 0x04, 0x58][..], &[0x81; 60]].concat();
        let skips = [&[0x51, 0x2a, 0x4d, 0x18, 0, 0, 0, 0][..], &zstd].concat();
        let noise: Vec<u8> = (0..500u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let cut = gzip(&page())[..200].to_vec();
        for b in [&zstd, &skips, &noise, &cut, &gzip(&zstd)] {
            for name in ["assets/a.js", "a.css", "index.html", "data.json", "page", "a.js.gz", "A.HTM"] {
                assert!(!why(name, b).is_empty(), "{name} {:x?}", &b[..4]);
            }
        }
        assert!(!why("x.dat", &zstd).is_empty());
        assert!(why("x.dat", &noise).is_empty());
        let deep = (0..8).fold(page(), |b, _| gzip(&b));
        assert!(!why("a.js", &deep).is_empty());
    }

    #[test]
    fn finds_it_as_bundlers_and_page_makers_write_it() {
        for text in [
            r#""\/__live\/start.js""#,
            r#""\u002f__live\u002Fstart.js""#,
            r#""\x2f__live\x2fstart.js""#,
            r#""\u{2f}__live\u{2f}start.js""#,
            "<a href=\"&#x2F;__live&#47;start.js\">",
            "data:text/javascript,import(%22%2F__live%2Fstart.js%22)",
            "%255F%255FLE__",
            "el.getAttribute('data-le')",
            "[data-le]{}",
            r#"{\"data-le\":1}"#,
            "{ \"near\" : [ ], \"files\" : [\"a.ts\"] }",
        ] {
            assert!(!why("a.js", text.as_bytes()).is_empty(), "{text}");
        }
    }

    #[test]
    fn leaves_real_files_alone() {
        let noise: Vec<u8> = (0..3000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8).collect();
        for (name, start) in [
            ("a.png", &b"\x89PNG\r\n\x1a\n"[..]),
            ("a.jpg", b"\xff\xd8\xff\xe0"),
            ("a.woff2", b"wOF2"),
            ("a.ttf", b"\0\x01\0\0"),
            ("a.wasm", b"\0asm\x01\0\0\0"),
            ("a.mp4", b"\0\0\0\x20ftypisom"),
            ("a.webm", b"\x1a\x45\xdf\xa3"),
            ("a.pdf", b"%PDF-1.7"),
            ("terms.docx", b"PK\x03\x04"),
            // The same under a name with no ending, as some sites store them.
            ("avatars/7f3a", b"\x89PNG\r\n\x1a\n"),
            (".DS_Store", b"\0\0\0\x01Bud1"),
            ("model.glb", b"glTF"),
        ] {
            assert_eq!(why(name, &[start, &noise].concat()), [""; 0], "{name}");
        }
        assert_eq!(why("a.svg", b"<svg data-left='1' data-legend='x' data-le-x/>"), [""; 0]);
        assert_eq!(why("old.txt", b"Caf\xe9, na\xefve and other words of an older time"), [""; 0]);
        assert_eq!(why("a.js", b"let a='\x01\x7f\0'"), [""; 0]);
        assert_eq!(why("empty.js", b""), [""; 0]);
        assert_eq!(why("a.json", br#"{"files":3,"near":[1]}"#), [""; 0]);
    }

    #[test]
    fn a_big_film_is_read_in_parts_and_a_wrong_folder_is_refused() {
        let d = tempfile::tempdir().unwrap();
        assert!(find(d.path()).is_err() && find(&d.path().join("typo")).is_err());
        fs::write(d.path().join("index.html"), "<p>hi").unwrap();
        let mut film = [&b"\0\0\0\x20ftypisom"[..], &vec![7; 3 << 20]].concat();
        fs::write(d.path().join("a.mp4"), &film).unwrap();
        assert_eq!(find(d.path()).unwrap(), [""; 0]);
        // Across the edge between two parts.
        let at = (1 << 20) - 3;
        film[at..at + 6].copy_from_slice(b"__LE__");
        fs::write(d.path().join("a.mp4"), &film).unwrap();
        assert_eq!(find(d.path()).unwrap(), ["a.mp4 (__LE__)"]);
    }
}
