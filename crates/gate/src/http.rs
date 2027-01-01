//! Two addresses. The app's address serves the site and takes edits. The gate's own address is where
//! people sign in and press Send, because no script on the app's page can reach it.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Read,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::Result;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{ConnectInfo, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use proteus_core::{Build, Desk, Edit, EditError, Look, Policy, Tapped};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tower::ServiceExt;

use crate::{
    ask::{self, Ask, Asks, Step},
    auth::{Auth, Door, IDLE_MINUTES, Person, now},
    company::{self, Company},
    files::{self, Kind, Parts},
    log, origin,
    preview::{self, Previews},
    repo::{Snapshot, trouble},
    report,
    send::{Deployed, Done, Stop, Target},
    store::{List, Sent, Store},
    view,
};

pub struct Gate {
    pub auth: Auth,
    pub store: Store,
    pub build: Build,
    pub policy: Policy,
    pub base: Snapshot,
    pub allowed: Arc<HashSet<String>>,
    pub target: Option<Target>,
    /// Held for a moment while someone's list is read or changed.
    pub locks: Locks,
    /// Held for as long as one of their Sends takes, so the list stays free for their other tabs.
    pub sending: Locks,
    /// Folder of the editor build.
    pub editor: PathBuf,
    /// Folder of the normal build. Without one, everyone else gets a 404.
    pub site: Option<PathBuf>,
    pub overlay: String,
    /// `https://app.example`
    pub app_origin: String,
    pub gate_origin: String,
    pub proxy: Vec<(String, String)>,
    /// The most bytes a request to one of those may bring.
    pub proxy_body: usize,
    /// Extra header on app pages, for trying the editor under a site's own policy.
    pub app_csp: Option<String>,
    /// Local mode: reads the working folder, and can't send. Only ever set on a loopback address.
    pub local: bool,
    /// Whether an editor's page may record what happens on it.
    pub errors: bool,
    /// People sign in with an account there. Without one, they get links.
    pub company: Option<Company>,
    pub previews: Option<Previews>,
    pub asks: Option<Asks>,
    /// The approved styles this build has rules for. Nothing if the build doesn't say.
    pub classes: Option<HashSet<String>>,
    /// Local mode: the source isn't what this build was made from.
    pub stale: bool,
    /// Whether the log has said that there's a newer editor build than the one this gate read.
    pub behind: std::sync::atomic::AtomicBool,
}
pub type G = Arc<Gate>;

/// One lock for each person.
pub type Locks = Mutex<HashMap<String, Arc<Mutex<()>>>>;
fn lock_of(all: &Locks, who: &Person) -> Arc<Mutex<()>> {
    all.lock().expect("no panics while held").entry(who.key()).or_default().clone()
}

pub fn router(gate: G) -> Router {
    // Only reached by someone who is editing. Everyone else falls through to the site.
    let editor = Router::new()
        .route("/__live/start.js", get(start_js))
        .route("/__live/patch.js", get(patch_js))
        .route("/__live/overlay.js", get(overlay_js))
        .route("/__live/api/alive", post(alive))
        .route("/__live/api/{op}", post(api))
        .route("/__live/preview/{id}", get(preview::frame))
        .route("/__live/frame.css", get(|| async { ([(header::CONTENT_TYPE, "text/css")], preview::FRAME_STYLE) }))
        .route("/__live/look/{id}", get(look))
        .with_state(gate.clone());
    let own = Router::new()
        .route("/", get(home))
        .route("/signin", get(signin).post(signin_post))
        .route("/signin/company", get(company_start))
        .route("/signin/back", get(company_back))
        .route("/signout", post(signout))
        .route("/send", get(send_page).post(send_post))
        .route("/style.css", get(|| async { ([(header::CONTENT_TYPE, "text/css")], view::STYLE) }))
        .fallback(|State(g): State<G>| async move { nothing(&g) })
        .method_not_allowed_fallback(|State(g): State<G>| async move { nothing(&g) })
        .with_state(gate.clone());
    let locked = gate.previews.is_some().then(|| preview::router(gate.clone()));
    Router::new().fallback(move |req: Request| {
        let (gate, editor, own, locked) = (gate.clone(), editor.clone(), own.clone(), locked.clone());
        async move {
            let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
            if origin::is(&gate.app_origin, host) {
                app(gate, editor, req).await.into_response()
            } else if origin::is(&gate.gate_origin, host) {
                let cookie = gate.cookie(req.headers(), Door::Gate);
                let mut res = own.oneshot(req).await.into_response();
                gate.turn(cookie, Door::Gate, &mut res);
                let h = res.headers_mut();
                // Says that there is something here after all.
                h.remove(header::ALLOW);
                // Only the page for someone who is signed in has a form that opens the app. A stranger isn't told which app it is.
                h.entry(header::CONTENT_SECURITY_POLICY).or_insert_with(|| own_rules(""));
                h.insert("cross-origin-opener-policy", HeaderValue::from_static("same-origin"));
                // The app checks that this address opened it, so the address has to be sent along.
                h.insert(header::REFERRER_POLICY, HeaderValue::from_static("strict-origin"));
                h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
                private(h);
                res
            } else if let (Some(p), Some(locked)) = (&gate.previews, locked)
                && origin::is(&p.origin, host)
            {
                locked.oneshot(req).await.into_response()
            } else {
                StatusCode::NOT_FOUND.into_response()
            }
        }
    })
}

/// Nothing runs on the gate's own pages, nothing frames them, and their forms only post back to the gate, or to `app`.
fn own_rules(app: &str) -> HeaderValue {
    let csp = format!("default-src 'none'; style-src 'self'; img-src data:; form-action 'self'{app}; base-uri 'none'; frame-ancestors 'none'");
    HeaderValue::from_str(&csp).expect("plain text")
}

/// How long a request may take to arrive.
const BODY: Duration = Duration::from_secs(10);
/// How many requests may wait on servers behind this one, and how long each may take to start an answer.
static BEHIND: Semaphore = Semaphore::const_new(256);
const ANSWER: Duration = Duration::from_secs(30);
/// How many long answers may be under way, with places of their own, and how long each may take.
static LONG: Semaphore = Semaphore::const_new(256);
const ALL_OF_IT: Duration = Duration::from_secs(300);
/// An answer up to this size is taken in at once, so a slow visitor holds up nobody.
const AHEAD: usize = 1024 * 1024;
/// How many bodies may be on their way in, and how many requests one visitor may have under way.
static ARRIVING: Semaphore = Semaphore::const_new(256);
const EACH: usize = 64;
/// And at a sign-in with a company account, which makes the gate ask the provider.
const EACH_SIGNING_IN: usize = 4;
/// How much of a body that's too big is read before giving up on it.
const SPILL: usize = 64 * 1024 * 1024;

/// Never kept by the browser or by anything in between, whatever its usual rules are.
fn private(h: &mut HeaderMap) {
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    for k in ["cdn-cache-control", "surrogate-control"] {
        h.insert(k, HeaderValue::from_static("no-store"));
    }
    h.insert(header::VARY, HeaderValue::from_static("cookie"));
}

/// The app's address. Whether the editor is there is decided here, for every request, and nowhere else.
async fn app(g: G, editor: Router, req: Request) -> Reply {
    let live = req.uri().path().starts_with("/__live/");
    let who = g.editing(&req);
    let cookie = who.as_ref().and_then(|_| g.cookie(req.headers(), Door::App));
    if live && who.is_some() {
        let mut res = editor.oneshot(req).await.into_response();
        g.turn(cookie, Door::App, &mut res);
        private(res.headers_mut());
        res.headers_mut().insert("cross-origin-resource-policy", HeaderValue::from_static("same-origin"));
        return Ok(res);
    }
    if reads(&req) || g.passes_on(req.uri().path()).is_some() {
        return site(g, req, who.is_some()).await;
    }
    // Whatever the address, and whoever asks. One that waited for the rest where another didn't would say what's here.
    let (parts, body) = req.into_parts();
    let sent = some_of(body, 1024).await.unwrap_or_default();
    if parts.method == Method::POST
        && parts.uri.path() == "/__live/enter"
        && parts.headers.get(header::ORIGIN).is_some_and(|o| o == g.gate_origin.as_str())
        && let Some(res) = enter(&g, &sent)
    {
        return Ok(res);
    }
    site(g, Request::from_parts(parts, Body::empty()), who.is_some()).await
}

fn reads(req: &Request) -> bool {
    req.method() == Method::GET || req.method() == Method::HEAD
}
/// A short body, if it's here in time.
async fn some_of(body: Body, most: usize) -> Option<axum::body::Bytes> {
    tokio::time::timeout(BODY, to_bytes(body, most)).await.ok()?.ok()
}

impl Gate {
    /// The server that has this path, if the gate only passes it on.
    fn passes_on(&self, path: &str) -> Option<&String> {
        self.proxy.iter().find(|(p, _)| path == *p || path.starts_with(&format!("{p}/"))).map(|(_, to)| to)
    }
    fn secure(&self) -> bool {
        self.app_origin.starts_with("https://")
    }
    fn cookie(&self, headers: &HeaderMap, door: Door) -> Option<String> {
        let name = door.cookie(self.secure());
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .find_map(|c| c.trim().strip_prefix(name)?.strip_prefix('=').map(String::from))
    }
    pub fn who(&self, headers: &HeaderMap, door: Door) -> Option<Person> {
        self.auth.check(&self.cookie(headers, door)?, door, true)
    }
    /// The person editing, if this request comes from their own page. Another site, even one under
    /// the same domain, can't use their cookie to load the editor or their changes.
    fn editing(&self, req: &Request) -> Option<Person> {
        let get = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok());
        let own = match (get("sec-fetch-site"), get("sec-fetch-dest")) {
            (Some("same-origin" | "none"), _) => true,
            // Following a link here, though never into a frame.
            (Some(_), Some("document")) => !req.uri().path().starts_with("/__live/"),
            (Some(_), _) => false,
            // Every browser we support sends these over https.
            (None, _) => !self.secure(),
        };
        let watching = watching(req.uri());
        own.then(|| self.auth.check(&self.cookie(req.headers(), Door::App)?, Door::App, !watching))?
    }
    /// The styles people can pick: approved, and with a rule in this build, or picking one would do nothing.
    fn looks(&self) -> Vec<Look> {
        let mut out = self.policy.looks.clone();
        for l in &mut out {
            l.options.retain(|o| self.classes.as_ref().is_none_or(|c| c.contains(&o.class)));
        }
        out.retain(|l| !l.options.is_empty());
        out
    }
    fn set_cookie(&self, door: Door, value: &str, life: u64) -> String {
        let secure = if self.secure() { "; Secure" } else { "" };
        format!("{}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={life}{secure}", door.cookie(self.secure()))
    }
    /// Hands out the next cookie with an answer, when it's time. Never over one the answer sets itself.
    fn turn(&self, cookie: Option<String>, door: Door, res: &mut Response) {
        if !res.headers().contains_key(header::SET_COOKIE)
            && let Some((value, life)) = cookie.and_then(|c| self.auth.renew(&c, door))
            && let Ok(v) = HeaderValue::from_str(&self.set_cookie(door, &value, life))
        {
            res.headers_mut().insert(header::SET_COOKIE, v);
        }
    }
    fn desk(&self) -> Desk<'_, Snapshot> {
        Desk { build: &self.build, base: &self.base, policy: &self.policy }
    }

    /// One person's list, moved to this release if it was made on an older one.
    pub fn with_list<T>(&self, who: &Person, f: impl FnOnce(&mut List) -> Result<T>) -> Result<T> {
        let lock = lock_of(&self.locks, who);
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        // Left by something on this thread that stopped before it asked.
        let _ = trouble();
        let mut list = self.store.load(who)?;
        let before = serde_json::to_vec(&list)?;
        if list.set.base != self.build.commit {
            if list.set.base.is_empty() {
                list.set.base = self.build.commit.clone();
                list.set.next = 1;
            } else {
                let old = self.base.at(&list.set.base);
                list.set.rebase(&self.build.commit, &old, &self.base, &self.policy);
                // A request that was sent stays in the list until this release has all of it.
                list.asks.retain(|a| a.sent.is_none() || a.pieces.iter().any(|p| self.base.repo.read(&self.build.commit, &p.path) != p.after));
            }
        }
        self.desk().settle(&mut list.set);
        // A file that couldn't be read looks like one that isn't there. Nothing decided on that is kept.
        trouble()?;
        // Cut off by a restart.
        for a in list.asks.iter_mut().filter(|a| a.step == Step::Working) {
            if !self.asks.as_ref().is_some_and(|x| x.is_running(who, a.id)) {
                (a.step, a.note) = (Step::Failed, "This one was cut off. Ask again.".into());
            }
        }
        let out = f(&mut list);
        trouble()?;
        let out = out?;
        if serde_json::to_vec(&list)? != before {
            self.store.save(who, &list)?;
        }
        Ok(out)
    }

    fn state(&self, who: &Person, list: &List) -> Value {
        let changes: Vec<Value> = self
            .desk()
            .views(&list.set)
            .into_iter()
            .map(|v| {
                let mut v = json!(v);
                v.as_object_mut().expect("a struct").remove("path");
                v
            })
            .collect();
        let sends: Vec<Value> = list
            .sends
            .iter()
            .map(|s| json!({ "id": s.id, "at": s.at, "url": s.url, "count": s.changes.len() + s.asks.len(), "items": s.items(), "live": list.live(s) }))
            .collect();
        json!({
            "version": list.set.version,
            "name": who.name,
            "changes": changes,
            "sends": sends,
            "ask": self.asks.is_some(),
            "errors": self.errors,
            "harnesses": self.asks.iter().flat_map(|a| &a.harnesses).map(|h| json!({ "id": h.id, "name": h.name })).collect::<Vec<_>>(),
            "asks": list.asks.iter().map(Ask::view).collect::<Vec<_>>(),
            "looks": self.looks(),
            "send": self.target.as_ref().map(|_| format!("{}/send", self.gate_origin)),
            // With a company account, one press there starts the next two hours.
            "home": if self.company.is_some() { format!("{}/signin/company", self.gate_origin) } else { self.gate_origin.clone() },
            "idle": IDLE_MINUTES * 60,
            "local": self.local,
            "stale": self.stale,
        })
    }

    /// Whether the editor build was replaced since this gate started. A reload won't help then: the gate has to
    /// start again, which reads the new one.
    fn behind(&self) -> bool {
        #[derive(Deserialize)]
        struct Id {
            id: String,
        }
        let mut path = self.editor.clone().into_os_string();
        path.push(".manifest.json");
        let now = std::fs::read(path).ok().and_then(|t| serde_json::from_slice::<Id>(&t).ok());
        let behind = now.is_some_and(|m| m.id != self.build.id);
        if behind && !self.behind.swap(true, std::sync::atomic::Ordering::Relaxed) {
            eprintln!(
                "The editor build was replaced while the gate was running. Restart the gate to use the new one. Until then, editors who open a page are told to wait"
            );
        }
        behind
    }
}

pub type Reply = Result<Response, Oops>;
/// Anything unexpected. The person sees a plain line, the log gets the reason.
pub struct Oops(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for Oops {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}
impl IntoResponse for Oops {
    fn into_response(self) -> Response {
        eprintln!("error: {:#}", self.0);
        refuse(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong here, and nothing changed. Try again.")
    }
}
fn refuse(status: StatusCode, why: &str) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], axum::Json(json!({ "error": why }))).into_response()
}
fn script(code: String) -> Response {
    ([(header::CONTENT_TYPE, "text/javascript"), (header::CACHE_CONTROL, "no-store"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], code).into_response()
}
pub fn script_free(html: String, csp: &str) -> Response {
    let mut res = axum::response::Html(html).into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(csp).expect("plain text"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    res
}
/// Git and parsing block, so they run off the async threads.
pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await?
}

// ---- the app's address ----

/// A page that only keeps watch, or a timer in it, isn't someone at work, so it doesn't keep them signed in.
fn watching(uri: &axum::http::Uri) -> bool {
    uri.path() == "/__live/api/alive" || (uri.path() == "/__live/api/state" && uri.query() == Some("watch"))
}

#[derive(Deserialize)]
struct Start {
    #[serde(default)]
    build: String,
}
async fn start_js(State(g): State<G>, Query(q): Query<Start>, headers: HeaderMap) -> Reply {
    // The page is from another release. It won't start, and a reload gets the right one.
    if q.build != g.build.id {
        if g.who(&headers, Door::App).is_some() {
            g.behind();
        }
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    if g.who(&headers, Door::App).is_none() {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    // Before the app's own code runs, or the first thing to go wrong would be missed.
    let record = if g.errors { "globalThis.__LER__=true;\n" } else { "" };
    Ok(script(format!("{WORKERS}{record}{}", g.desk().start())))
}

/// A service worker from the normal build could keep an editor's page and show it to whoever uses this
/// browser next. So it goes, and so does everything it kept that was marked as not to be kept.
const WORKERS: &str = r"(async()=>{const r=(await navigator.serviceWorker?.getRegistrations())??[];await Promise.all(r.map((x)=>x.unregister()));if('caches' in self)for(const k of await caches.keys()){const c=await caches.open(k);for(const q of await c.keys())if(/no-store/.test((await c.match(q,{ignoreVary:true}))?.headers.get('cache-control')??''))await c.delete(q,{ignoreVary:true})}if(r.length)location.reload()})().catch(()=>{});
";

#[derive(Deserialize)]
struct PatchQuery {
    /// The page's own first request names its build. The toolbar's don't.
    build: Option<String>,
    #[serde(default)]
    have: String,
    without: Option<u32>,
}
async fn patch_js(State(g): State<G>, Query(q): Query<PatchQuery>, headers: HeaderMap) -> Reply {
    if q.build.is_some_and(|b| b != g.build.id) {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    let Some(who) = g.who(&headers, Door::App) else { return Ok(StatusCode::NOT_FOUND.into_response()) };
    let Ok(have) = serde_json::from_str::<BTreeMap<u32, Vec<String>>>(if q.have.is_empty() { "{}" } else { &q.have }) else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };
    let code = blocking(move || g.with_list(&who, |l| g.desk().script(&l.set, &have, q.without).map(|r| r.0).map_err(anyhow::Error::msg))).await?;
    Ok(script(code))
}

async fn overlay_js(State(g): State<G>) -> Response {
    script(g.overlay.clone())
}

/// Answers when someone stops being an editor, or after a while if they still are. An open page keeps
/// asking, so the toolbar goes within a second of their access.
async fn alive(State(g): State<G>, headers: HeaderMap) -> StatusCode {
    let Some(cookie) = g.cookie(&headers, Door::App) else { return StatusCode::NOT_FOUND };
    for _ in 0..25 {
        if !g.auth.still(&cookie, Door::App) {
            return StatusCode::NOT_FOUND;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Added {
    edit: Edit,
    route: String,
    version: u64,
    /// What the element of a style change says, as the page shows it.
    label: Option<String>,
}
#[derive(Deserialize)]
struct Asked {
    text: String,
    #[serde(default)]
    after: Option<u32>,
    route: String,
    marks: Vec<String>,
    seen: Vec<String>,
    #[serde(default)]
    by: Option<String>,
    #[serde(default)]
    report: Option<String>,
}
/// A recording to take along, for someone's own agent or a developer.
#[derive(Deserialize)]
struct Taken {
    #[serde(default)]
    text: String,
    route: String,
    report: String,
}
#[derive(Deserialize)]
struct One {
    id: u32,
}

/// Work on one person's list. The inner error is a sentence for them.
type Work = Box<dyn FnOnce(&Gate, &mut List) -> Result<Result<Value, String>> + Send>;

async fn api(State(g): State<G>, axum::extract::Path(op): axum::extract::Path<String>, uri: axum::http::Uri, headers: HeaderMap, body: Body) -> Reply {
    // Only the app's own page may ask, and only in a way a plain form can't.
    let same = headers.get(header::ORIGIN).is_some_and(|o| o == g.app_origin.as_str());
    let json = headers.get(header::CONTENT_TYPE).is_some_and(|c| c.as_bytes().starts_with(b"application/json"));
    if !same || !json {
        return Ok(refuse(StatusCode::FORBIDDEN, "That request didn't come from this page."));
    }
    let Ok(Ok(body)) = tokio::time::timeout(BODY, to_bytes(body, 64 * 1024)).await else {
        return Ok(refuse(StatusCode::PAYLOAD_TOO_LARGE, "That's too much at once."));
    };
    // Checked again now that all of it is here, and once more when it's this request's turn.
    let Some(cookie) = g.cookie(&headers, Door::App) else { return Ok(StatusCode::NOT_FOUND.into_response()) };
    let Some(who) = g.auth.check(&cookie, Door::App, !watching(&uri)) else { return Ok(StatusCode::NOT_FOUND.into_response()) };
    let bad = || Ok(refuse(StatusCode::BAD_REQUEST, "Something went wrong, and nothing changed. Reload the page and try again."));
    #[derive(Deserialize)]
    struct Page {
        build: String,
    }
    // Marks only mean something to the build they came from.
    if !serde_json::from_slice::<Page>(&body).is_ok_and(|p| p.build == g.build.id) {
        let why = match g.behind() {
            true => "The site was updated, and the editor isn't ready for it yet. Your changes are safe. Try again later, or tell a developer.",
            false => "The site was updated. Reload the page to keep editing. Your changes are safe.",
        };
        return Ok(refuse(StatusCode::CONFLICT, why));
    }
    let (me, who2) = (g.clone(), who.clone());
    let run = move |f: Work| async move {
        blocking(move || {
            g.with_list(&who, |l| {
                if !g.auth.still(&cookie, Door::App) {
                    return Ok(Err(String::new()));
                }
                Ok(match f(&g, l)? {
                    Ok(mut v) => {
                        v["state"] = g.state(&who, l);
                        v["state"]["left"] = json!(g.auth.left(&cookie, Door::App));
                        Ok(v)
                    }
                    Err(e) => Err(e),
                })
            })
        })
        .await
    };
    let out = match op.as_str() {
        "state" => run(Box::new(|_, _| Ok(Ok(json!({}))))).await?,
        "inspect" => {
            let Ok(tap) = serde_json::from_slice::<Tapped>(&body) else { return bad() };
            run(Box::new(move |g, l| Ok(g.desk().inspect(&l.set, &tap)))).await?
        }
        "change" => {
            let Ok(a) = serde_json::from_slice::<Added>(&body) else { return bad() };
            run(Box::new(move |g, l| {
                if a.version != l.set.version {
                    return Ok(Err("Your list changed in another window. Try that again.".into()));
                }
                if let Edit::Look { to: Some(to), .. } = &a.edit
                    && !g.looks().iter().flat_map(|l| &l.options).any(|o| o.class == *to)
                {
                    return Ok(Err("That style can't be used here.".into()));
                }
                let at = a.edit.at().path.clone();
                let id = l.set.add(a.edit, &route(&a.route), &g.base, &g.policy);
                match (&id, a.label) {
                    (Ok(Some(id)), Some(label)) => l.set.label(*id, &label),
                    (Err(why @ (EditError::NotAllowed | EditError::BadWords(_) | EditError::Parse(_))), _) => {
                        eprintln!("an edit was turned away: {why:?} in {at:?}")
                    }
                    _ => {}
                }
                g.desk().settle(&mut l.set);
                Ok(id.map(|id| json!({ "id": id })).map_err(|e| sentence(&e.to_string())))
            }))
            .await?
        }
        "undo" | "keep" => {
            let Ok(One { id }) = serde_json::from_slice::<One>(&body) else { return bad() };
            let undo = op == "undo";
            run(Box::new(move |_, l| {
                if undo && l.set.get(id).is_some_and(|c| c.sent.is_some()) {
                    return Ok(Err("You've already sent that one.".into()));
                }
                Ok(if if undo { l.set.undo(id) } else { l.set.keep_mine(id) } { Ok(json!({})) } else { Err("That change isn't in your list any more.".into()) })
            }))
            .await?
        }
        "back" => {
            let Ok(One { id }) = serde_json::from_slice::<One>(&body) else { return bad() };
            run(Box::new(move |g, l| {
                let asked = l.asks.iter().any(|a| a.id == id);
                if !l.back(id) {
                    return Ok(Err("That one isn't with a developer any more.".into()));
                }
                if let Some(a) = g.asks.as_ref().filter(|_| asked) {
                    a.stop(&who2, id);
                }
                Ok(Ok(json!({})))
            }))
            .await?
        }
        "ask" => {
            let Ok(a) = serde_json::from_slice::<Asked>(&body) else { return bad() };
            let me = me.clone();
            run(Box::new(move |g, l| {
                let r = ask::Request {
                    text: a.text,
                    after: a.after,
                    route: route(&a.route),
                    marks: a.marks.into_iter().take(64).collect(),
                    seen: a.seen.into_iter().take(400).collect(),
                    by: a.by,
                    report: a.report.filter(|t| !t.trim().is_empty()),
                };
                Ok(ask::start(&me, &who2, l, r).map(|id| json!({ "id": id })).inspect_err(|_| _ = g))
            }))
            .await?
        }
        "report" => {
            let Ok(t) = serde_json::from_slice::<Taken>(&body) else { return bad() };
            run(Box::new(move |g, _| {
                if !g.errors {
                    return Ok(Err("Errors aren't recorded here.".into()));
                }
                let said: String = t.text.chars().take(2000).collect();
                let report = report::read(&t.report, &g.base, &g.build.files, &g.policy);
                Ok(Ok(json!({ "text": report::handoff(said.trim(), &route(&t.route), &report) })))
            }))
            .await?
        }
        "accept" | "drop" => {
            let Ok(One { id }) = serde_json::from_slice::<One>(&body) else { return bad() };
            let accept = op == "accept";
            run(Box::new(move |g, l| {
                let Some(i) = l.asks.iter().position(|a| a.id == id && a.sent.is_none()) else {
                    return Ok(Err("That request isn't in your list any more.".into()));
                };
                if accept {
                    if l.asks[i].step != Step::Ready {
                        return Ok(Err("That request isn't ready.".into()));
                    }
                    // The preview says so itself, and only when it's opened as a page of its own.
                    if !l.asks[i].seen {
                        return Ok(Err("Look at it first. Press Try it, and then you can add it.".into()));
                    }
                    l.asks[i].step = Step::Kept;
                } else {
                    l.asks.remove(i);
                    if let Some(a) = &g.asks {
                        a.stop(&who2, id);
                    }
                }
                l.set.version += 1;
                Ok(Ok(json!({})))
            }))
            .await?
        }
        // Not a 404, which the toolbar would take for being signed out.
        _ => return bad(),
    };
    Ok(match out {
        Ok(v) => ([(header::CACHE_CONTROL, "no-store")], axum::Json(v)).into_response(),
        Err(e) if e.is_empty() => StatusCode::NOT_FOUND.into_response(),
        Err(e) => refuse(StatusCode::CONFLICT, &e),
    })
}

fn route(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(300).collect()
}
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| format!("{}{}.", f.to_uppercase(), c.as_str()))
}

/// Opens a finished request in the locked preview.
async fn look(State(g): State<G>, axum::extract::Path(id): axum::extract::Path<u32>, headers: HeaderMap) -> Reply {
    let (Some(who), Some(asks)) = (g.who(&headers, Door::App), &g.asks) else { return Ok(StatusCode::NOT_FOUND.into_response()) };
    let ends = g.cookie(&headers, Door::App).and_then(|c| g.auth.ends(&c, Door::App));
    let dir = asks.built(&who, id);
    let (g2, who2) = (g.clone(), who.clone());
    let ask = blocking(move || g2.with_list(&who2, |l| Ok(l.asks.iter().find(|a| a.id == id && matches!(a.step, Step::Ready | Step::Kept)).cloned()))).await?;
    let Some(ask) = ask.filter(|_| dir.join("index.html").is_file()) else { return Ok(StatusCode::NOT_FOUND.into_response()) };
    let id = g.auth.add_preview(&who.email, dir, Some(preview::Asked { id, text: ask.text, route: ask.route }), ends)?;
    Ok(Redirect::to(&format!("/__live/preview/{id}")).into_response())
}

/// Opens the editor, for a form on the gate's own page. A link or form from anyone else doesn't count,
/// or they could sign a visitor in as themselves. Any miss looks like a missing page.
fn enter(g: &Gate, body: &[u8]) -> Option<Response> {
    let (value, life) = g.auth.use_pass(std::str::from_utf8(body).ok()?.strip_prefix("pass=")?)?;
    // A page that moves on by itself, not a redirect: the browser would still count the gate as the
    // one asking for the next page, and a site's own service worker can't pass such a request on as ours.
    let html = "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"0;url=/\"><title>Opening the site</title><link rel=\"icon\" href=\"data:,\"><main><h1>Opening the site</h1><p><a href=\"/\">Open it now</a></p></main></html>";
    let mut res = script_free(html.into(), "default-src 'none'; img-src data:; base-uri 'none'; frame-ancestors 'none'");
    let h = res.headers_mut();
    private(h);
    h.insert(header::SET_COOKIE, HeaderValue::from_str(&g.set_cookie(Door::App, &value, life)).ok()?);
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    Some(res)
}

/// Everyone gets the normal site. Someone who is editing gets the editor build at the same address.
async fn site(g: G, req: Request, editing: bool) -> Reply {
    let path = req.uri().path().to_string();
    if let Some(to) = g.passes_on(&path) {
        return Ok(proxy(to.clone(), g.proxy_body, ours(g.secure()), req).await);
    }
    let get = reads(&req);
    // A service worker from the editor build would stay in this browser after signing out.
    let worker = editing && req.headers().contains_key("service-worker");
    let root = if editing { Some(&g.editor) } else { g.site.as_ref() }.filter(|_| get && !worker);
    let page = req.headers().get(header::ACCEPT).and_then(|a| a.to_str().ok()).is_some_and(|a| a.contains("text/html"));
    // Its marks mean nothing to this gate, so the new page would stay blank.
    if root.is_some() && editing && page && g.behind() {
        let next = if g.local { "Restart the gate to use the new editor build." } else { "The editor isn't ready for it yet. Your changes are safe." };
        let mut res = preview::waiting("The site was just updated", next, &origin::path(&path), &g.gate_origin);
        private(res.headers_mut());
        return Ok(res);
    }
    let kind = if editing { Kind::Editor } else { Kind::Site };
    let found = match root {
        // A missing page is one the app's router handles. A missing script must stay missing.
        Some(root) => files::get(root.clone(), path, kind, req.headers().clone(), page).await,
        None => None,
    };
    let there = found.is_some();
    let mut res = found.unwrap_or_else(|| StatusCode::NOT_FOUND.into_response());
    let h = res.headers_mut();
    if editing {
        private(h);
        h.insert("cross-origin-resource-policy", HeaderValue::from_static("same-origin"));
        h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN"));
    } else if !there {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    if let Some(csp) = &g.app_csp {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(csp)?);
    }
    Ok(res)
}

/// Who is asking, as far as that can be told. Something in front that ends https adds the visitor's
/// address last, and anything before that is only what the visitor says. Without it, and from this
/// machine, nobody knows. What isn't an address at all is one visitor, whoever sent it.
fn visitor(req: &Request) -> Option<Visitor> {
    let from = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
    match req.headers().get_all("x-forwarded-for").iter().next_back() {
        Some(v) => {
            let last = v.as_bytes().rsplit(|b| *b == b',').next().unwrap_or_default();
            let v = network(last).map_or_else(|| Visitor(vec![String::new()]), Visitor::at);
            Some(Visitor(v.0.into_iter().map(|n| format!("{from:?} {n}")).collect()))
        }
        None => from.filter(|ip| !ip.is_loopback()).map(Visitor::at),
    }
}
/// The address in the last part of that header, with or without a port.
fn network(part: &[u8]) -> Option<IpAddr> {
    let t = std::str::from_utf8(part).ok()?.trim();
    t.trim_start_matches('[').trim_end_matches(']').parse().or_else(|_| t.parse::<SocketAddr>().map(|a| a.ip())).ok()
}
/// Everything one visitor counts as, the narrowest first. With IPv6, a phone has one network to itself, a home
/// has up to 256, and a rented server up to 256 times that. Each wider one has room for one more visitor's
/// worth, so that nobody gets everyone's share by moving, and a neighbour can't use up yours alone.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Visitor(Vec<String>);
impl Visitor {
    fn at(ip: IpAddr) -> Self {
        match ip.to_canonical() {
            IpAddr::V4(ip) => Self(vec![ip.to_string()]),
            IpAddr::V6(ip) => {
                let [a, b, c, d, ..] = ip.segments();
                Self(vec![format!("{a:x}:{b:x}:{c:x}:{d:x}/64"), format!("{a:x}:{b:x}:{c:x}:{:x}/56", d & 0xff00), format!("{a:x}:{b:x}:{c:x}/48")])
            }
        }
    }
    /// Each of them, with how many times one visitor's share it has.
    fn shares(&self) -> impl Iterator<Item = (&String, u32)> {
        self.0.iter().zip(1..)
    }
}
/// Places by visitor, so that one of them can't take everyone's.
struct Places(Mutex<Option<HashMap<String, Arc<Semaphore>>>>);
static PASSING: Places = Places(Mutex::new(None));
static SIGNING_IN: Places = Places(Mutex::new(None));
impl Places {
    /// One of this visitor's places. They wait for one like anyone else.
    async fn one(&self, who: Option<Visitor>, each: usize) -> Option<Vec<OwnedSemaphorePermit>> {
        let Some(who) = who else { return Some(vec![]) };
        let places: Vec<_> = {
            let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let all = all.get_or_insert_default();
            if all.len() > 10_000 {
                all.retain(|_, s| Arc::strong_count(s) > 1);
            }
            who.shares().map(|(k, n)| all.entry(k.clone()).or_insert_with(|| Arc::new(Semaphore::new(each * n as usize))).clone()).collect()
        };
        let take = async {
            let mut held = vec![];
            for p in places {
                held.push(p.acquire_owned().await.ok()?);
            }
            Some(held)
        };
        tokio::time::timeout(Duration::from_secs(2), take).await.ok()?
    }
}

/// How often a visitor's answers from the provider were no good this minute. Each costs a question to the
/// provider, which has limits of its own for the whole gate.
struct Misses(Mutex<Option<HashMap<String, (u64, u32)>>>);
static MISSES: Misses = Misses(Mutex::new(None));
const MISSES_A_MINUTE: u32 = 10;
impl Misses {
    fn many(&self, who: &Visitor, minute: u64) -> bool {
        let all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let had = |k: &String| all.as_ref().and_then(|a| a.get(k)).filter(|(m, _)| *m == minute).map_or(0, |(_, n)| *n);
        who.shares().any(|(k, n)| had(k) >= MISSES_A_MINUTE * n)
    }
    fn add(&self, who: &Visitor, minute: u64) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let all = all.get_or_insert_default();
        if all.len() > 10_000 {
            all.retain(|_, (m, _)| *m == minute);
        }
        for k in &who.0 {
            let one = all.entry(k.clone()).or_default();
            *one = if one.0 == minute { (minute, one.1 + 1) } else { (minute, 1) };
        }
    }
}

/// A body, if it's no bigger than that. One that is gets read a while longer and thrown away, because a
/// browser that is cut off in the middle of sending never sees the answer that says why.
async fn all_of(mut body: Body, most: usize) -> Option<Vec<u8>> {
    use axum::body::HttpBody;
    let (mut all, mut size) = (vec![], 0);
    while let Some(part) = std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx)).await {
        let Ok(part) = part.ok()?.into_data() else { continue };
        size += part.len();
        if size <= most {
            all.extend_from_slice(&part);
        } else if size > most + SPILL {
            break;
        } else {
            all = vec![];
        }
    }
    (size <= most).then_some(all)
}

/// Passes a request on to the app's API, for a site with nothing else in front. Whatever goes wrong,
/// the answer is a bare status, because anyone can cause one.
async fn proxy(to: String, most: usize, ours: [&str; 3], req: Request) -> Response {
    let soon = Duration::from_secs(2);
    let busy = || StatusCode::SERVICE_UNAVAILABLE.into_response();
    let who = visitor(&req);
    let (parts, body) = req.into_parts();
    // Neither is about a path, and one of them would be sent without it.
    if [Method::CONNECT, Method::TRACE].contains(&parts.method) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    if climbs(parts.uri.path()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(own) = PASSING.one(who, EACH).await else { return busy() };
    // All of it first, because a slow visitor must not hold a place that others wait for.
    let body = if axum::body::HttpBody::is_end_stream(&body) {
        vec![]
    } else {
        let Ok(_turn) = tokio::time::timeout(soon, ARRIVING.acquire()).await else { return busy() };
        match tokio::time::timeout(BODY, all_of(body, most)).await {
            Ok(Some(b)) => b,
            Ok(None) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
            Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
        }
    };
    let hop = ["host", "connection", "content-length", "transfer-encoding", "upgrade", "keep-alive", "te", "trailer", "expect", "accept-encoding"];
    // A visitor can write these themselves, and the API may believe them. Some servers take `_` for `-`.
    let claims = |k: &str| {
        let who = ["x-real-ip", "x-client-ip", "true-client-ip", "cf-connecting-ip", "x-cluster-client-ip", "fastly-client-ip", "remote-user", "remote-addr"];
        k.starts_with("x-forwarded-") || who.contains(&k) || ["forwarded", "via", "x-original-url", "x-original-uri", "x-rewrite-url"].contains(&k)
    };
    // Ones that are only for the gate, as the visitor's side says itself.
    let named = named(&parts.headers);
    let kept = |k: &str| {
        let plain = k.replace('_', "-");
        !hop.contains(&&*plain) && !claims(&plain) && !named.iter().any(|n| n == k)
    };
    let mut out = axum::http::Request::builder().method(parts.method).uri(format!("{to}{path}"));
    for (k, v) in parts.headers.iter().filter(|(k, _)| kept(k.as_str())) {
        // The app's API has no business seeing the editor's cookie.
        let v = if k == header::COOKIE {
            HeaderValue::from_str(&without_ours(&String::from_utf8_lossy(v.as_bytes()), &ours)).unwrap_or(HeaderValue::from_static(""))
        } else {
            v.clone()
        };
        if !v.is_empty() {
            out = out.header(k, v);
        }
    }
    let Ok(out) = out.body(body) else { return StatusCode::BAD_REQUEST.into_response() };
    let Ok(Ok(turn)) = tokio::time::timeout(soon, BEHIND.acquire()).await else { return busy() };
    let answer = blocking(move || {
        // Both held for as long as this thread is, whether or not anyone still waits for it.
        let _turn = turn;
        let own = own;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .allow_non_standard_methods(true)
            .timeout_connect(Some(ANSWER))
            .timeout_send_body(Some(ANSWER))
            .timeout_recv_response(Some(ANSWER))
            .timeout_recv_body(Some(ALL_OF_IT))
            .timeout_per_read(Some(ANSWER))
            .build()
            .into();
        let (head, body) = agent.run(out)?.into_parts();
        let mut body = body.into_reader();
        // Events and answers in parts are wanted as they come.
        let live =
            head.headers.get(header::CONTENT_TYPE).is_some_and(|c| [&b"text/event-stream"[..], b"multipart/mixed"].iter().any(|t| c.as_bytes().starts_with(t)));
        let mut first = vec![];
        if !live {
            body.by_ref().take(AHEAD as u64).read_to_end(&mut first)?;
        }
        let more = live || first.len() == AHEAD;
        Ok((head, first, more.then_some((body, own))))
    })
    .await;
    let (head, first, rest) = match answer {
        Ok(a) => a,
        Err(e) => {
            log::limited("passing on a request failed", &format!("{e:#}"));
            return StatusCode::BAD_GATEWAY.into_response();
        }
    };
    let body = match rest {
        None => Body::from(first),
        Some((rest, own)) => {
            let Ok(Ok(long)) = tokio::time::timeout(soon, LONG.acquire()).await else { return busy() };
            Body::new(Parts::new(std::io::Cursor::new(first).chain(rest), None, (own, long)))
        }
    };
    let mut res = Response::new(body);
    *res.status_mut() = head.status;
    let named = self::named(&head.headers);
    for (k, v) in &head.headers {
        // A cookie with one of our names would take the place of the editor's.
        let name = |v: &HeaderValue| v.as_bytes().split(|b| *b == b'=' || *b == b';').next().map(|n| n.trim_ascii().to_vec()).unwrap_or_default();
        let ours = *k == header::SET_COOKIE && ours.iter().any(|n| name(v).eq_ignore_ascii_case(n.as_bytes()));
        if !hop.contains(&k.as_str()) && *k != header::CONTENT_ENCODING && !ours && !named.iter().any(|n| n == k.as_str()) {
            res.headers_mut().append(k, v.clone());
        }
    }
    res
}

/// Whether a path could lead out of the one that was opened, by the reading of any server behind this one:
/// some read names twice, and some leave out what follows a `;`. One that still isn't plain after a few
/// readings is refused, so a long one costs no more than a few looks at it.
fn climbs(path: &str) -> bool {
    let hex = |b: Option<&u8>| b.and_then(|b| (*b as char).to_digit(16)).map(|d| d as u8);
    let mut p = path.as_bytes().to_vec();
    for reading in 0..4 {
        // A slash that was written as a number is one that the address didn't show.
        let slashes = |p: &[u8]| p.iter().filter(|b| **b == b'/').count();
        if p.contains(&b'\\') || p.split(|b| *b == b'/').any(|s| matches!(s.split(|b| *b == b';').next(), Some(b"." | b".."))) {
            return true;
        }
        let (mut next, mut i) = (Vec::with_capacity(p.len()), 0);
        while i < p.len() {
            match (p[i], hex(p.get(i + 1)), hex(p.get(i + 2))) {
                (b'%', Some(a), Some(b)) => {
                    next.push(a << 4 | b);
                    i += 3;
                }
                (b, ..) => {
                    next.push(b);
                    i += 1;
                }
            }
        }
        if next.len() == p.len() {
            return false;
        }
        if slashes(&next) > slashes(&p) || reading == 3 {
            return true;
        }
        p = next;
    }
    true
}
/// The headers that `Connection` says are only for the next server.
fn named(h: &HeaderMap) -> Vec<String> {
    h.get_all(header::CONNECTION).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).map(|n| n.trim().to_lowercase()).collect()
}

/// The names of our cookies. The app may have one of its own called `live`, where ours has the longer name.
fn ours(secure: bool) -> [&'static str; 3] {
    [Door::App.cookie(secure), Door::Gate.cookie(secure), trip_name(secure)]
}
fn without_ours(cookies: &str, ours: &[&str]) -> String {
    let name = |c: &str| c.split('=').next().unwrap_or_default().trim().to_string();
    cookies.split(';').map(str::trim).filter(|c| !ours.iter().any(|n| name(c).eq_ignore_ascii_case(n))).collect::<Vec<_>>().join("; ")
}

// ---- the gate's own address ----

/// What anyone sees here without a good link. It doesn't say what this address is for.
fn nothing(g: &Gate) -> Response {
    (StatusCode::NOT_FOUND, view::page("Nothing here", view::nothing(g.company.is_some()))).into_response()
}

async fn home(State(g): State<G>, headers: HeaderMap) -> Reply {
    let cookie = g.cookie(&headers, Door::Gate).unwrap_or_default();
    let Some(who) = g.who(&headers, Door::Gate) else {
        return Ok(if g.company.is_some() { view::page("Sign in", view::company(None)).into_response() } else { nothing(&g) });
    };
    let list = {
        let (g, who) = (g.clone(), who.clone());
        blocking(move || g.with_list(&who, |l| Ok((l.clone(), g.desk().views(&l.set))))).await?
    };
    let mut res =
        view::page("Your changes", view::home(&who, &list.0, &list.1, g.target.is_some(), &g.app_origin, &g.auth.pass(&who, &cookie))).into_response();
    res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, own_rules(&format!(" {}", g.app_origin)));
    Ok(res)
}

#[derive(Deserialize)]
struct Token {
    #[serde(default)]
    token: String,
}
/// Opening the link doesn't use it up, because mail scanners open links too. Pressing the button does.
async fn signin(State(g): State<G>, uri: axum::http::Uri) -> Response {
    let q = Query::<Token>::try_from_uri(&uri).map_or_else(|_| Token { token: String::new() }, |q| q.0);
    match g.auth.peek(&q.token) {
        Some(who) => view::page("Sign in", view::signin(&who, &q.token)).into_response(),
        None => nothing(&g),
    }
}
async fn signin_post(State(g): State<G>, req: Request) -> Reply {
    if !own_form(&g, req.headers()) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let body = some_of(req.into_body(), 1024).await.unwrap_or_default();
    let token = std::str::from_utf8(&body).ok().and_then(|b| b.strip_prefix("token=")).unwrap_or("");
    let Some((value, life)) = g.auth.accept(token) else { return Ok(nothing(&g)) };
    let mut res = Redirect::to("/").into_response();
    res.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&g.set_cookie(Door::Gate, &value, life))?);
    Ok(res)
}

fn trip_name(secure: bool) -> &'static str {
    if secure { "__Host-Http-live-trip" } else { "live-trip" }
}
fn trip_cookie(g: &Gate, value: &str, life: u64) -> Result<HeaderValue> {
    let (name, secure) = (trip_name(g.secure()), if g.secure() { "; Secure" } else { "" });
    Ok(HeaderValue::from_str(&format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={life}{secure}"))?)
}

/// Off to the provider. What the browser has to bring back goes along in a cookie, so an answer that was
/// meant for one browser is no good in another.
async fn company_start(State(g): State<G>, req: Request) -> Reply {
    let Some(company) = &g.company else { return Ok(nothing(&g)) };
    let said =
        |r: Result<(String, company::Trip)>| r.inspect_err(|e| log::limited("nobody can be sent to sign in with a company account", &format!("{e:#}"))).ok();
    let me = g.clone();
    // Nearly always there is nobody to ask, so there is nothing to wait for.
    let started = match company.start_now() {
        Some(r) => Some(said(r)),
        None => few_at_a_time(&STARTING, visitor(&req), move || Ok(me.company.as_ref().and_then(|c| said(c.start())))).await?,
    };
    let Some((to, trip)) = started.flatten() else { return Ok(again()) };
    let mut res = (StatusCode::SEE_OTHER, [(header::LOCATION, HeaderValue::from_str(&to)?)]).into_response();
    let value = g.auth.sign(&format!("trip\n{}", serde_json::to_string(&trip)?));
    res.headers_mut().insert(header::SET_COOKIE, trip_cookie(&g, &value, company::MINUTES * 60)?);
    Ok(res)
}

/// Back from the provider. Someone who isn't on the list sees what any stranger sees, and the log says why.
async fn company_back(State(g): State<G>, req: Request) -> Reply {
    if g.company.is_none() {
        return Ok(nothing(&g));
    }
    let name = trip_name(g.secure());
    let Ok(Query(back)) = Query::<company::Back>::try_from_uri(req.uri()) else { return Ok(again()) };
    let cookies = req.headers().get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';'));
    let trip: Option<company::Trip> = cookies
        .filter_map(|c| c.trim().strip_prefix(name))
        .find_map(|v| serde_json::from_str(g.auth.unsign(v.strip_prefix('=')?)?.strip_prefix("trip\n")?).ok());
    let Some(trip) = trip else { return Ok(again()) };
    if !trip.fits(&back) {
        // The cookie may belong to a sign-in in another tab, so it stays.
        log::limited("an answer belongs to another sign-in", "the page was opened again, or the sign-in was started in another tab since");
        return Ok(again());
    }
    let from = visitor(&req);
    let me = g.clone();
    let done = few_at_a_time(&COMING_BACK, from.clone(), move || {
        // Only once it has a place, or a crowd sent at once would all be let through before the first has failed.
        if from.as_ref().is_some_and(|v| MISSES.many(v, now() / 60)) {
            log::limited("a sign-in with a company account was put off", "too many from the same place went wrong this minute");
            return Ok(None);
        }
        let miss = || from.iter().for_each(|v| MISSES.add(v, now() / 60));
        let who = match me.company.as_ref().expect("checked above").finish(&trip, &back) {
            Ok(who) => who,
            Err(e) => {
                log::limited("a sign-in with a company account didn't work", &format!("{e:#}"));
                miss();
                return Ok(None);
            }
        };
        Ok(Some(match me.auth.known_as(&who) {
            Ok(p) => Some(me.auth.session(&p, Door::Gate)?),
            Err(e) => {
                log::limited("a sign-in with a company account was refused", &format!("{e:#}"));
                miss();
                None
            }
        }))
    });
    let mut res = match done.await?.flatten() {
        None => again(),
        Some(None) => nothing(&g),
        Some(Some((value, life))) => {
            let mut res = Redirect::to("/").into_response();
            res.headers_mut().append(header::SET_COOKIE, HeaderValue::from_str(&g.set_cookie(Door::Gate, &value, life))?);
            res
        }
    };
    res.headers_mut().append(header::SET_COOKIE, trip_cookie(&g, "", 0)?);
    Ok(res)
}
fn again() -> Response {
    view::page("Sign in", view::company(Some("That didn't work. Try again."))).into_response()
}
/// Strangers can get this far, so they can't make the gate ask the provider more than a few things at once.
/// The two steps don't share places: a provider that is slow with one holds up nobody at the other.
static STARTING: Semaphore = Semaphore::const_new(4);
static COMING_BACK: Semaphore = Semaphore::const_new(32);
async fn few_at_a_time<T: Send + 'static>(
    places: &'static Semaphore,
    who: Option<Visitor>,
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<Option<T>> {
    let Some(own) = SIGNING_IN.one(who, EACH_SIGNING_IN).await else { return Ok(None) };
    let Ok(Ok(all)) = tokio::time::timeout(Duration::from_secs(5), places.acquire()).await else { return Ok(None) };
    // Held for as long as the thread is, also when whoever asked has hung up.
    blocking(move || {
        let _held = (own, all);
        f()
    })
    .await
    .map(Some)
}

/// Signs out everywhere: this device, any other, and any copy of a cookie.
async fn signout(State(g): State<G>, headers: HeaderMap) -> Reply {
    if !own_form(&g, &headers) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    // Also when the list can't be read just now. Otherwise this would say nothing, and end nothing.
    if let Some(c) = g.cookie(&headers, Door::Gate) {
        g.auth.sign_out_with(&c)?;
    }
    Ok(Redirect::to("/").into_response())
}

fn own_form(g: &Gate, headers: &HeaderMap) -> bool {
    headers.get(header::ORIGIN).is_some_and(|o| o == g.gate_origin.as_str())
}

#[derive(Deserialize)]
struct Pick {
    pick: Option<String>,
}
fn numbers(s: &str) -> Vec<u32> {
    s.split(',').filter_map(|n| n.parse().ok()).collect()
}

async fn send_page(State(g): State<G>, uri: axum::http::Uri, headers: HeaderMap) -> Reply {
    let q = Query::<Pick>::try_from_uri(&uri).map_or(Pick { pick: None }, |q| q.0);
    let Some(who) = g.who(&headers, Door::Gate) else { return Ok(Redirect::to("/").into_response()) };
    let cookie = g.cookie(&headers, Door::Gate).unwrap_or_default();
    review(g, who, cookie, q.pick.as_deref().map(numbers), None).await
}

async fn review(g: G, who: Person, cookie: String, pick: Option<Vec<u32>>, note: Option<String>) -> Reply {
    let token = g.auth.form_token(&cookie);
    let app = g.app_origin.clone();
    let (list, views) = blocking(move || g.with_list(&who, |l| Ok((l.clone(), g.desk().views(&l.set))))).await?;
    let open: Vec<_> = views.into_iter().filter(|v| v.sent.is_none()).collect();
    let asks: Vec<_> = list.asks.iter().filter(|a| a.to_go()).collect();
    let title = if note.is_some() { "Error: Send your changes" } else { "Send your changes" };
    Ok(view::page(title, view::send(&open, &asks, pick.as_deref(), list.set.version, &token, &app, note.as_deref())).into_response())
}

static SENDS: AtomicUsize = AtomicUsize::new(0);
/// Lets Sends finish before the gate stops. Cut off between pushing and writing that down, one would leave a
/// branch that nobody knows of. Only people who are signed in can hold this up.
pub fn let_sends_finish(most: Duration) {
    let until = std::time::Instant::now() + most;
    while SENDS.load(Ordering::SeqCst) > 0 && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// One Send, from the list that was on screen. The list itself is only held while it's read and while
/// the result is written down, because fetching, building the branch and asking GitHub take a while.
fn deliver(g: &Gate, who: &Person, pick: &[u32], version: u64, cookie: &str) -> Result<Result<(usize, usize, Done), Stop>> {
    struct One;
    impl Drop for One {
        fn drop(&mut self) {
            SENDS.fetch_sub(1, Ordering::SeqCst);
        }
    }
    SENDS.fetch_add(1, Ordering::SeqCst);
    let _one = One;
    // A second Send waits here, and then finds that the list has moved on.
    let turn = lock_of(&g.sending, who);
    let _held = turn.lock().unwrap_or_else(|e| e.into_inner());
    let list = g.with_list(who, |l| Ok(l.clone()))?;
    // What was on screen is what goes. Anything else needs another look.
    if list.set.version != version {
        return Ok(Err(Stop("Your list changed since you opened this page. Check it and send again.".into())));
    }
    let Some(target) = &g.target else { return Ok(Err(Stop("Sending isn't set up here.".into()))) };
    let views = g.desk().views(&list.set);
    let still = || g.auth.still(cookie, Door::Gate);
    let keep = |left| {
        g.with_list(who, |l| {
            l.left = Some(left);
            Ok(())
        })
    };
    let done = match target.send(&Deployed { base: &g.base, allowed: &g.allowed, policy: &g.policy }, &list, pick, &views, who, &still, &keep) {
        Ok(done) => done,
        Err(e) => return e.downcast::<Stop>().map(Err),
    };
    g.with_list(who, |l| {
        // Something they changed again in the meantime went as it was. What they have now is still theirs to send.
        for c in l.set.changes.iter_mut().filter(|c| pick.contains(&c.id) && c.sent.is_none() && list.set.get(c.id).is_some_and(|was| was.edit == c.edit)) {
            c.sent = Some(done.id.clone());
        }
        let mut asks = vec![];
        for a in list.asks.iter().filter(|a| pick.contains(&a.id) && a.to_go()) {
            asks.push(a.text.clone());
            if let Some(a) = l.asks.iter_mut().find(|x| x.id == a.id) {
                a.sent = Some(done.id.clone());
                a.report.clear();
            }
        }
        l.set.version += 1;
        l.left = None;
        let changes: Vec<_> = views.into_iter().filter(|v| pick.contains(&v.id) && v.sent.is_none()).collect();
        let (n, asked) = (changes.len() + asks.len(), asks.len());
        let went =
            l.set.changes.iter().filter(|c| c.sent.as_ref() == Some(&done.id)).count() + l.asks.iter().filter(|a| a.sent.as_ref() == Some(&done.id)).count();
        l.sends.push(Sent { id: done.id.clone(), at: now(), branch: done.branch.clone(), url: done.url.clone(), changes, asks, loose: went < n });
        Ok(Ok((n, asked, done)))
    })
}

async fn send_post(State(g): State<G>, req: Request) -> Reply {
    let (parts, body) = req.into_parts();
    let headers = parts.headers;
    if !own_form(&g, &headers) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let Some(who) = g.who(&headers, Door::Gate) else { return Ok(Redirect::to("/").into_response()) };
    let cookie = g.cookie(&headers, Door::Gate).unwrap_or_default();
    let body = some_of(body, 64 * 1024).await.unwrap_or_default();
    let body = String::from_utf8_lossy(&body);
    let mut pick = vec![];
    let (mut token, mut version) = (String::new(), 0);
    for (k, v) in body.split('&').filter_map(|p| p.split_once('=')) {
        match k {
            "pick" => pick.extend(v.parse::<u32>()),
            "token" => token = v.into(),
            "version" => version = v.parse().unwrap_or(0),
            _ => {}
        }
    }
    if !g.auth.check_form(&cookie, &token) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let (g2, who2, pick2, cookie2) = (g.clone(), who.clone(), pick.clone(), cookie.clone());
    let out = blocking(move || deliver(&g2, &who2, &pick2, version, &cookie2)).await;
    match out {
        Ok(Ok((n, asks, done))) => {
            let (title, body) = view::sent(n, asks, &done, &g.app_origin);
            Ok(view::page(title, body).into_response())
        }
        _ if !g.auth.still(&cookie, Door::Gate) => Ok(nothing(&g)),
        Ok(Err(stop)) => review(g, who, cookie, Some(pick), Some(stop.0)).await,
        Err(e) => {
            eprintln!("send failed: {e:#}");
            review(g, who, cookie, Some(pick), Some("That didn't go through, and your changes are still here. Try again, or tell a developer.".into())).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_counts_as_one_visitor() {
        let at = |s: &str| network(s.as_bytes()).map(Visitor::at);
        assert_eq!(at(" 192.0.2.1:443 "), at("::ffff:192.0.2.1"));
        assert_ne!(at("192.0.2.1"), at("192.0.2.2"));
        assert_eq!(at("2001:db8:1:2200::1"), at("[2001:db8:1:2200:9::1]:80"));
        // What two visitors have in common: a network in one home, a home in one block, and nothing.
        let same = |a: &str, b: &str| at(a).unwrap().0.iter().zip(&at(b).unwrap().0).filter(|(a, b)| a == b).count();
        assert_eq!(same("2001:db8:1:2200::1", "2001:db8:1:22ff::1"), 2);
        assert_eq!(same("2001:db8:1:2200::1", "2001:db8:1:2300::1"), 1);
        assert_eq!(same("2001:db8:1:2200::1", "2001:db8:2:2200::1"), 0);
        assert!(at("unknown").is_none() && at("").is_none());
    }

    #[test]
    fn a_visitor_gets_so_many_misses_a_minute() {
        let m = Misses(Mutex::new(None));
        let at = |s: &str| Visitor::at(s.parse().unwrap());
        for _ in 0..10 {
            assert!(!m.many(&at("192.0.2.1"), 5) && !m.many(&at("2001:db8:0:100::"), 5));
            m.add(&at("192.0.2.1"), 5);
            m.add(&at("2001:db8:0:100::"), 5);
        }
        assert!(m.many(&at("192.0.2.1"), 5) && !m.many(&at("192.0.2.2"), 5) && !m.many(&at("192.0.2.1"), 6));
        // One network can't use up its neighbours' share. Two can, in one home, and three in a block.
        assert!(m.many(&at("2001:db8:0:100::"), 5) && !m.many(&at("2001:db8:0:101::"), 5));
        (0..10).for_each(|_| m.add(&at("2001:db8:0:101::"), 5));
        assert!(m.many(&at("2001:db8:0:102::"), 5) && !m.many(&at("2001:db8:0:200::"), 5));
        (0..10).for_each(|_| m.add(&at("2001:db8:0:200::"), 5));
        assert!(m.many(&at("2001:db8:0:300::"), 5) && !m.many(&at("2001:db8:1:300::"), 5));
    }

    #[test]
    fn paths_that_climb() {
        for p in [
            "/api/..",
            "/api/./x",
            "/api/%2e%2e/x",
            "/api/%252e%252e/x",
            "/api/%25252E./x",
            "/api/..;/admin",
            "/api/..%3ba=b/x",
            "/api/a%2fb",
            "/api/%255c",
            "/api/%25%32%65%25%32%65/admin",
            "/api/%252%65%252%65/admin",
            "/api/%2%65%2%65/admin",
            "/api/%25%32%66x",
            "/api/%2e%2e%3bx/y",
            "/api/a\\b",
        ] {
            assert!(climbs(p), "{p}");
        }
        let long = format!("/api/%{}", "25".repeat(30_000));
        let t = std::time::Instant::now();
        assert!(climbs(&long) && t.elapsed() < Duration::from_millis(200));
        for p in ["/api/x", "/api/100%25", "/api/a..b", "/api/a;v=1/b", "/api/...", "/api/%41"] {
            assert!(!climbs(p), "{p}");
        }
    }
}
