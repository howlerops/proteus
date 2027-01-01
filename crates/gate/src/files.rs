//! Hands out the files of a build. The normal site goes out as any static server would send it, so
//! browsers and CDNs can keep it. The editor's files go out whole, every time, and nothing about them
//! can be used to ask "is mine still good?", so no cache can ever take one for the other.

use std::{
    collections::HashMap,
    fs,
    future::Future,
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Context, Poll, ready},
};

use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use rustix::io::Errno;
use tokio::task::JoinHandle;

use crate::trace;

/// The editor build's pages have a name no web server would serve as a page by mistake.
pub const PAGE: &str = ".editor";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Site,
    Editor,
    Preview,
}

/// Up to here a file is read whole, and so can be compressed.
const SMALL: u64 = 4 * 1024 * 1024;
/// Not worth compressing under this.
const TINY: u64 = 1024;
/// How much compressed text is kept to be sent again.
const KEPT: usize = 64 * 1024 * 1024;
const PART: usize = 128 * 1024;
/// Anything over this is read as it's sent, so that visitors who take nothing don't each hold a whole file.
const WHOLE: u64 = 512 * 1024;

/// Changes whenever a file is written, even with the same size and an old date.
type Version = (u64, u64, u64, i64, i64, i64, i64);
fn version(f: &fs::File) -> io::Result<Version> {
    let m = f.metadata()?;
    Ok((m.dev(), m.ino(), m.size(), m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()))
}

/// What was found in one version of a file.
struct Known {
    version: Version,
    /// Why it isn't the normal site's, if it isn't.
    why: Vec<String>,
    said: AtomicBool,
    tag: String,
    packed: OnceLock<Bytes>,
}
static HELD: AtomicUsize = AtomicUsize::new(0);
impl Drop for Known {
    fn drop(&mut self) {
        HELD.fetch_sub(self.packed.get().map_or(0, Bytes::len), Ordering::Relaxed);
    }
}

/// Looks once at each version of a file. A deploy may write over the folder while the gate runs.
fn known(path: &Path, name: &str, file: &mut fs::File) -> io::Result<Arc<Known>> {
    type All = HashMap<PathBuf, Arc<Known>>;
    /// With how many there may be before the ones whose file is gone are cleared out.
    static KNOWN: Mutex<Option<(All, usize)>> = Mutex::new(None);
    static LOOKING: [Mutex<()>; 16] = [const { Mutex::new(()) }; 16];
    let hit = |v: Version| {
        let mut all = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        all.get_or_insert_default().0.get(path).filter(|k| k.version == v).cloned()
    };
    if let Some(k) = hit(version(file)?) {
        return Ok(k);
    }
    // One look, however many people ask at once.
    let spot = path.as_os_str().len() + path.as_os_str().as_encoded_bytes().iter().map(|b| *b as usize).sum::<usize>();
    let _held = LOOKING[spot % LOOKING.len()].lock().unwrap_or_else(|e| e.into_inner());
    for _ in 0..3 {
        let v = version(file)?;
        if let Some(k) = hit(v) {
            return Ok(k);
        }
        file.rewind()?;
        let (why, digest) = trace::look(name, file)?;
        if version(file)? != v {
            continue;
        }
        let k = Arc::new(Known { version: v, why, said: AtomicBool::new(false), tag: B64.encode(&digest[..15]), packed: OnceLock::new() });
        let mut all = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        let (all, most) = all.get_or_insert_default();
        all.insert(path.into(), k.clone());
        if all.len() > *most {
            all.retain(|p, _| p.exists());
            *most = (all.len() * 2).max(1000);
        }
        return Ok(k);
    }
    Err(io::Error::other("it is being written to"))
}

/// What gives a file of the normal site away as the editor's.
pub fn why(path: &Path, name: &str) -> io::Result<Vec<String>> {
    Ok(known(path, name, &mut fs::File::open(path)?)?.why.clone())
}

/// The answer for one address, if there is a file for it. `page` is for a browser that wants a page:
/// an address with no file of its own is one the app's router handles.
pub async fn get(root: PathBuf, url: String, kind: Kind, headers: HeaderMap, page: bool) -> Option<Response> {
    let job = move || {
        let rel = url.trim_start_matches('/');
        let folder = format!("{}/index.html", rel.trim_end_matches('/'));
        let mut all = vec![folder.trim_start_matches('/')];
        if !rel.is_empty() && !rel.ends_with('/') {
            all.insert(0, rel);
        }
        if page {
            all.push("index.html");
        }
        all.into_iter().find_map(|name| one(&root, name, kind, &headers))
    };
    tokio::task::spawn_blocking(job).await.ok()?
}

fn one(root: &Path, name: &str, kind: Kind, headers: &HeaderMap) -> Option<Response> {
    let mut path = root.to_path_buf();
    for part in Path::new(name).components() {
        match part {
            Component::Normal(p) if !p.to_string_lossy().starts_with('.') => path.push(p),
            _ => return None,
        }
    }
    let kind_of = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if kind == Kind::Editor && matches!(kind_of.as_str(), "html" | "htm") {
        path.as_mut_os_string().push(PAGE);
    }
    let mut file = match fs::File::open(&path) {
        Ok(f) => f,
        // It's there, and the machine is out of files. A "not found" could be kept, and would be wrong.
        Err(e) if matches!(Errno::from_io_error(&e), Some(Errno::MFILE | Errno::NFILE)) => return Some(StatusCode::SERVICE_UNAVAILABLE.into_response()),
        Err(_) => return None,
    };
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let (mime, text) = mime(&kind_of);
    let out = if kind == Kind::Site { site(&path, name, file, text, headers) } else { whole(&mut file, None).map(|b| b.into_response()) };
    let mut res = match out {
        Ok(r) => r,
        Err(e) => {
            if e.kind() != io::ErrorKind::PermissionDenied {
                eprintln!("not served: {}: {e}", path.display());
            }
            return None;
        }
    };
    let has = res.status().is_success();
    let h = res.headers_mut();
    if has {
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    }
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Some(res)
}

/// A file from its start, or a part of it. If it must still be some version, it's checked after every read.
fn whole(file: &mut fs::File, must: Option<Version>) -> io::Result<Body> {
    let size = file.metadata()?.len();
    part(file, 0, size, must)
}
fn part(file: &mut fs::File, from: u64, len: u64, must: Option<Version>) -> io::Result<Body> {
    file.seek(SeekFrom::Start(from))?;
    let mut read = Same { file: file.try_clone()?, must }.take(len);
    if len > WHOLE {
        return Ok(Body::new(Parts::new(read, Some(len), ())));
    }
    let mut all = Vec::with_capacity(len as usize);
    read.read_to_end(&mut all)?;
    Ok(all.into())
}
struct Same {
    file: fs::File,
    must: Option<Version>,
}
impl Read for Same {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        if let Some(v) = self.must
            && version(&self.file)? != v
        {
            return Err(io::Error::other("it was written over while it was being sent"));
        }
        Ok(n)
    }
}

/// What a visitor gets. The tag comes from what the file holds, so it's the same from every machine.
fn site(path: &Path, name: &str, mut file: fs::File, text: bool, headers: &HeaderMap) -> io::Result<Response> {
    let k = known(path, name, &mut file)?;
    if !k.why.is_empty() {
        // Said once, because anyone can ask for it any number of times.
        if !k.said.swap(true, Ordering::Relaxed) {
            eprintln!("NOT SERVED: {} belongs to an editor build ({}). The site folder was written over", path.display(), k.why.join(", "));
        }
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let must = Some(k.version);
    let size = k.version.2;
    let get = |n: header::HeaderName| headers.get(n).and_then(|v| v.to_str().ok());
    let tag = format!("\"{}\"", k.tag);
    let can_pack = text && (TINY..=SMALL).contains(&size);
    let pack = can_pack && !headers.contains_key(header::RANGE) && get(header::ACCEPT_ENCODING).is_some_and(takes_gzip);
    let same = headers.get_all(header::IF_NONE_MATCH).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(','));
    let same = same.map(str::trim).any(|t| t == "*" || t.strip_prefix("W/").unwrap_or(t) == tag);

    let mut res = if same {
        StatusCode::NOT_MODIFIED.into_response()
    } else if pack {
        let bytes = match k.packed.get() {
            Some(b) => b.clone(),
            None => {
                file.rewind()?;
                let mut all = vec![];
                Same { file: file.try_clone()?, must }.take(size).read_to_end(&mut all)?;
                let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
                gz.write_all(&all)?;
                let b = Bytes::from(gz.finish()?);
                if HELD.load(Ordering::Relaxed) < KEPT && k.packed.set(b.clone()).is_ok() {
                    HELD.fetch_add(b.len(), Ordering::Relaxed);
                }
                b
            }
        };
        ([(header::CONTENT_ENCODING, "gzip")], bytes).into_response()
    } else {
        // Only a tag that names these exact bytes may ask to go on from the middle.
        let fresh = get(header::IF_RANGE).is_none_or(|t| t == tag);
        match get(header::RANGE).filter(|_| fresh).and_then(|r| range(r, size)) {
            Some(Some((from, to))) => {
                let mut r = (StatusCode::PARTIAL_CONTENT, part(&mut file, from, to - from + 1, must)?).into_response();
                r.headers_mut().insert(header::CONTENT_RANGE, HeaderValue::from_str(&format!("bytes {from}-{to}/{size}")).expect("numbers"));
                r
            }
            Some(None) => {
                let mut r = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
                r.headers_mut().insert(header::CONTENT_RANGE, HeaderValue::from_str(&format!("bytes */{size}")).expect("numbers"));
                r
            }
            None => whole(&mut file, must)?.into_response(),
        }
    };
    let h = res.headers_mut();
    // Compressed bytes aren't the file's own, which the weak form says.
    h.insert(header::ETAG, HeaderValue::from_str(&if pack { format!("W/{tag}") } else { tag }).expect("plain text"));
    if can_pack {
        h.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    } else {
        h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(if hashed(name) { "public, max-age=31536000, immutable" } else { "no-cache" }));
    Ok(res)
}

fn takes_gzip(accept: &str) -> bool {
    accept.split(',').any(|e| {
        let mut p = e.split(';').map(str::trim);
        let off = |q: &str| q.strip_prefix("q=").and_then(|n| n.parse::<f32>().ok()) == Some(0.0);
        p.next().is_some_and(|n| n.eq_ignore_ascii_case("gzip")) && !p.any(off)
    })
}

/// One part of a file, both ends included. The inner nothing is a part that isn't there. Several parts
/// at once, or anything odd, count as no question at all.
fn range(text: &str, size: u64) -> Option<Option<(u64, u64)>> {
    let (from, to) = text.strip_prefix("bytes=")?.split_once('-')?;
    let number = |s: &str| if s.bytes().all(|b| b.is_ascii_digit()) { s.parse::<u64>().ok() } else { None };
    if from.is_empty() {
        let n = number(to)?.min(size);
        return Some((n > 0).then(|| (size - n, size - 1)));
    }
    let from = number(from)?;
    let to = if to.is_empty() { u64::MAX } else { number(to)? };
    if to < from {
        return None;
    }
    Some((from < size).then(|| (from, to.min(size - 1))))
}

/// Whether a name holds a hash of its file, as in `assets/index-CQ8Grh5p.js`, so it never means anything
/// else. A plain name kept for a year would be far worse than a hash that's missed, so it has to sit in
/// a folder for such files and look nothing like a word or a number.
fn hashed(name: &str) -> bool {
    let mut parts: Vec<&str> = name.split('/').collect();
    let file = parts.pop().unwrap_or("");
    let Some((stem, _)) = file.rsplit_once('.') else { return false };
    let Some(cut) = stem.len().checked_sub(9).filter(|_| stem.is_ascii()) else { return false };
    let kind = |b: u8| match b {
        b'a'..=b'z' => 0,
        b'A'..=b'Z' => 1,
        b'0'..=b'9' => 2,
        _ => 3,
    };
    let hash = &stem.as_bytes()[cut + 1..];
    parts.iter().any(|p| matches!(*p, "assets" | "static"))
        && matches!(stem.as_bytes()[cut], b'-' | b'.')
        && hash.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && hash.windows(2).filter(|w| kind(w[0]) != kind(w[1])).count() >= 3
}

/// What a file is, and whether it's worth compressing.
fn mime(kind: &str) -> (&'static str, bool) {
    match kind {
        "html" | "htm" => ("text/html; charset=utf-8", true),
        "js" | "mjs" => ("text/javascript; charset=utf-8", true),
        "css" => ("text/css; charset=utf-8", true),
        "json" | "map" => ("application/json", true),
        "webmanifest" => ("application/manifest+json", true),
        "svg" => ("image/svg+xml", true),
        "xml" => ("application/xml", true),
        "txt" => ("text/plain; charset=utf-8", true),
        "wasm" => ("application/wasm", true),
        "png" => ("image/png", false),
        "jpg" | "jpeg" => ("image/jpeg", false),
        "gif" => ("image/gif", false),
        "webp" => ("image/webp", false),
        "avif" => ("image/avif", false),
        "ico" => ("image/x-icon", false),
        "woff" => ("font/woff", false),
        "woff2" => ("font/woff2", false),
        "ttf" => ("font/ttf", false),
        "mp4" => ("video/mp4", false),
        "webm" => ("video/webm", false),
        "mp3" => ("audio/mpeg", false),
        "pdf" => ("application/pdf", false),
        _ => ("application/octet-stream", false),
    }
}

type Job<R> = JoinHandle<io::Result<(R, Vec<u8>)>>;

/// Reads something piece by piece as it's sent, so nobody's slowness holds a thread or much memory.
pub struct Parts<R> {
    read: Option<R>,
    left: Option<u64>,
    job: Option<Job<R>>,
    /// Let go when all of it was sent, or nobody wants it any more.
    hold: Arc<dyn Send + Sync>,
}
impl<R> Parts<R> {
    pub fn new(read: R, left: Option<u64>, hold: impl Send + Sync + 'static) -> Self {
        Self { read: Some(read), left, job: None, hold: Arc::new(hold) }
    }
}
impl<R: Read + Send + Unpin + 'static> http_body::Body for Parts<R> {
    type Data = Bytes;
    type Error = io::Error;
    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<http_body::Frame<Bytes>, io::Error>>> {
        if self.left == Some(0) {
            return Poll::Ready(None);
        }
        if let Some(mut read) = self.read.take() {
            let hold = self.hold.clone();
            self.job = Some(tokio::task::spawn_blocking(move || {
                // The visitor may hang up, and this read still has its thread until it ends.
                let _hold = hold;
                let mut b = vec![0; PART];
                let n = read.read(&mut b)?;
                b.truncate(n);
                Ok((read, b))
            }));
        }
        let Some(job) = &mut self.job else { return Poll::Ready(None) };
        let done = ready!(Pin::new(job).poll(cx));
        self.job = None;
        let (read, b) = match done.map_err(io::Error::other).flatten() {
            Ok(x) => x,
            Err(e) => return Poll::Ready(Some(Err(e))),
        };
        if b.is_empty() {
            // Shorter than it said, which the other side has to hear about.
            return Poll::Ready(self.left.map(|_| Err(io::ErrorKind::UnexpectedEof.into())));
        }
        self.read = Some(read);
        if let Some(l) = &mut self.left {
            *l = l.saturating_sub(b.len() as u64);
        }
        Poll::Ready(Some(Ok(http_body::Frame::data(b.into()))))
    }
    fn size_hint(&self) -> http_body::SizeHint {
        self.left.map_or_else(http_body::SizeHint::default, http_body::SizeHint::with_exact)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_with_a_hash_are_kept_for_long() {
        for yes in ["assets/index-CQ8Grh5p.js", "assets/useQuery-BM5L-5jC.js", "assets/index-l-Hnqyhu.js", "x/static/main.3f2a1b9c.css"] {
            assert!(hashed(yes), "{yes}");
        }
        for no in [
            "index.html",
            "index-CQ8Grh5p.js",
            "assets/about-ourteams.js",
            "assets/photo-newYorks.jpg",
            "assets/report-20250101.pdf",
            "assets/photo-img00001.jpg",
            "assets/index.js",
            "assets/favicon-Original.png",
            "assets/CQ8Grh5p.js",
            "assets/é-CQ8Grh5.js",
        ] {
            assert!(!hashed(no), "{no}");
        }
    }

    #[test]
    fn parts_of_a_file() {
        assert_eq!(range("bytes=0-1", 10), Some(Some((0, 1))));
        assert_eq!(range("bytes=5-", 10), Some(Some((5, 9))));
        assert_eq!(range("bytes=5-99", 10), Some(Some((5, 9))));
        assert_eq!(range("bytes=-3", 10), Some(Some((7, 9))));
        assert_eq!(range("bytes=-30", 10), Some(Some((0, 9))));
        for gone in ["bytes=10-", "bytes=-0"] {
            assert_eq!(range(gone, 10), Some(None), "{gone}");
        }
        assert_eq!(range("bytes=0-", 0), Some(None));
        for odd in ["bytes=0-1,3-4", "bytes=3-1", "bytes=a-b", "items=0-1", "bytes=-", "bytes=+1-2", ""] {
            assert_eq!(range(odd, 10), None, "{odd}");
        }
    }

    #[test]
    fn gzip_only_for_those_who_take_it() {
        assert!(takes_gzip("gzip, br") && takes_gzip("br;q=1.0, GZIP;q=0.5"));
        assert!(!takes_gzip("br") && !takes_gzip("gzip;q=0") && !takes_gzip("gzip; q=0.0, br") && !takes_gzip(""));
    }
}
