//! Two addresses. The app's address serves the site and takes edits. The gate's own address is where
//! people sign in and press Send, because no script on the app's page can reach it.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use proteus_core::{Build, Desk, Edit, Policy, Tapped};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Digest;
use tower::ServiceExt;

use crate::{
    ask::{self, Ask, Asks, Step},
    auth::{Auth, Door, Person, now},
    origin,
    preview::{self, Previews},
    repo::Snapshot,
    send::{Deployed, Stop, Target},
    store::{List, Sent, Store},
    trace, view,
};

pub struct Gate {
    pub auth: Auth,
    pub store: Store,
    pub build: Build,
    pub policy: Policy,
    pub base: Snapshot,
    pub allowed: Arc<HashSet<String>>,
    pub target: Option<Target>,
    pub locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Folder of the editor build.
    pub editor: PathBuf,
    /// Folder of the normal build. Without one, everyone else gets a 404.
    pub site: Option<PathBuf>,
    pub overlay: String,
    /// `https://app.example`
    pub app_origin: String,
    pub gate_origin: String,
    pub proxy: Vec<(String, String)>,
    /// Extra header on app pages, for trying the editor under a site's own policy.
    pub app_csp: Option<String>,
    /// Local mode: reads the working folder, and can't send. Only ever set on a loopback address.
    pub local: bool,
    pub previews: Option<Previews>,
    pub asks: Option<Asks>,
}
pub type G = Arc<Gate>;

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
        .route("/signout", post(signout))
        .route("/send", get(send_page).post(send_post))
        .fallback(|| async { nothing() })
        .route("/style.css", get(|| async { ([(header::CONTENT_TYPE, "text/css")], view::STYLE) }))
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
                let app = &gate.app_origin;
                // Nothing runs here, nothing frames it, and its forms only post back to it or open the app.
                let csp = format!("default-src 'none'; style-src 'self'; img-src data:; form-action 'self' {app}; base-uri 'none'; frame-ancestors 'none'");
                h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(&csp).expect("plain text"));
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

/// How long a request may take to arrive.
const BODY: Duration = Duration::from_secs(10);
/// How many requests may wait on servers behind this one, and how long each may take.
static BEHIND: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(64);
const ANSWER: Duration = Duration::from_secs(30);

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
    if live
        && req.method() == Method::POST
        && req.uri().path() == "/__live/enter"
        && req.headers().get(header::ORIGIN).is_some_and(|o| o == g.gate_origin.as_str())
    {
        let (parts, body) = req.into_parts();
        let pass = tokio::time::timeout(BODY, to_bytes(body, 1024)).await.ok().and_then(Result::ok).unwrap_or_default();
        if let Some(res) = enter(&g, &pass) {
            return Ok(res);
        }
        return site(g, Request::from_parts(parts, Body::empty()), false).await;
    }
    site(g, req, who.is_some()).await
}

impl Gate {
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
        let watching = req.uri().path() == "/__live/api/alive";
        own.then(|| self.auth.check(&self.cookie(req.headers(), Door::App)?, Door::App, !watching))?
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
        let lock = self.locks.lock().expect("no panics while held").entry(who.email.clone()).or_default().clone();
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut list = self.store.load(&who.email)?;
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
        // Cut off by a restart.
        for a in list.asks.iter_mut().filter(|a| a.step == Step::Working) {
            if !self.asks.as_ref().is_some_and(|x| x.is_running(who, a.id)) {
                (a.step, a.note) = (Step::Failed, "This one was cut off. Ask again.".into());
            }
        }
        let out = f(&mut list)?;
        if serde_json::to_vec(&list)? != before {
            self.store.save(&who.email, &list)?;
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
            .map(|s| json!({ "id": s.id, "at": s.at, "url": s.url, "count": s.changes.len() + s.asks.len(), "live": !list.set.changes.iter().any(|c| c.sent.as_deref() == Some(&s.id)) && !list.asks.iter().any(|a| a.sent.as_deref() == Some(&s.id)) }))
            .collect();
        json!({
            "version": list.set.version,
            "name": who.name,
            "changes": changes,
            "sends": sends,
            "ask": self.asks.is_some(),
            "asks": list.asks.iter().map(Ask::view).collect::<Vec<_>>(),
            "looks": self.policy.looks,
            "send": self.target.as_ref().map(|_| format!("{}/send", self.gate_origin)),
            "home": self.gate_origin,
            "local": self.local,
        })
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

#[derive(Deserialize)]
struct Start {
    #[serde(default)]
    build: String,
}
async fn start_js(State(g): State<G>, Query(q): Query<Start>, headers: HeaderMap) -> Reply {
    // The page is from another release. It won't start, and a reload gets the right one.
    if q.build != g.build.id {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    let Some(who) = g.who(&headers, Door::App) else { return Ok(StatusCode::NOT_FOUND.into_response()) };
    let code = blocking(move || g.with_list(&who, |l| g.desk().script(&l.set, &BTreeMap::new(), None).map(|r| r.0).map_err(anyhow::Error::msg))).await?;
    Ok(script(format!("{WORKERS}{code}")))
}

/// A service worker from the normal build could keep an editor's page and show it to whoever uses this
/// browser next. So it goes, and so does everything it kept that was marked as not to be kept.
const WORKERS: &str = r"(async()=>{const r=(await navigator.serviceWorker?.getRegistrations())??[];await Promise.all(r.map((x)=>x.unregister()));if('caches' in self)for(const k of await caches.keys()){const c=await caches.open(k);for(const q of await c.keys())if(/no-store/.test((await c.match(q,{ignoreVary:true}))?.headers.get('cache-control')??''))await c.delete(q,{ignoreVary:true})}if(r.length)location.reload()})().catch(()=>{});
";

#[derive(Deserialize)]
struct PatchQuery {
    #[serde(default)]
    have: String,
    without: Option<u32>,
}
async fn patch_js(State(g): State<G>, Query(q): Query<PatchQuery>, headers: HeaderMap) -> Reply {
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
}
#[derive(Deserialize)]
struct Asked {
    text: String,
    route: String,
    marks: Vec<String>,
    seen: Vec<String>,
}
#[derive(Deserialize)]
struct One {
    id: u32,
}

/// Work on one person's list. The inner error is a sentence for them.
type Work = Box<dyn FnOnce(&Gate, &mut List) -> Result<Result<Value, String>> + Send>;

async fn api(State(g): State<G>, axum::extract::Path(op): axum::extract::Path<String>, headers: HeaderMap, body: Body) -> Reply {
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
    let Some(who) = g.auth.check(&cookie, Door::App, true) else { return Ok(StatusCode::NOT_FOUND.into_response()) };
    let bad = || Ok(refuse(StatusCode::BAD_REQUEST, "That request didn't make sense."));
    #[derive(Deserialize)]
    struct Page {
        build: String,
    }
    // Marks only mean something to the build they came from.
    if !serde_json::from_slice::<Page>(&body).is_ok_and(|p| p.build == g.build.id) {
        return Ok(refuse(StatusCode::CONFLICT, "The site was updated. Reload the page to keep editing. Your changes are safe."));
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
                Ok(l.set.add(a.edit, &route(&a.route), &g.base, &g.policy).map(|id| json!({ "id": id })).map_err(|e| sentence(&e.to_string())))
            }))
            .await?
        }
        "undo" | "keep" => {
            let Ok(One { id }) = serde_json::from_slice::<One>(&body) else { return bad() };
            let undo = op == "undo";
            run(Box::new(move |_, l| {
                Ok(if if undo { l.set.undo(id) } else { l.set.keep_mine(id) } { Ok(json!({})) } else { Err("That change isn't in your list any more.".into()) })
            }))
            .await?
        }
        "ask" => {
            let Ok(a) = serde_json::from_slice::<Asked>(&body) else { return bad() };
            let me = me.clone();
            run(Box::new(move |g, l| {
                let r = ask::Request {
                    text: a.text,
                    route: route(&a.route),
                    marks: a.marks.into_iter().take(64).collect(),
                    seen: a.seen.into_iter().take(400).collect(),
                };
                Ok(ask::start(&me, &who2, l, r).map(|id| json!({ "id": id })).inspect_err(|_| _ = g))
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
        _ => return Ok(StatusCode::NOT_FOUND.into_response()),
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
    let dir = asks.built(&who, id);
    if !dir.join("index.html").is_file() {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    let id = g.auth.add_preview(&who.email, dir)?;
    Ok(Redirect::to(&format!("/__live/preview/{id}")).into_response())
}

/// Opens the editor, for a form on the gate's own page. A link or form from anyone else doesn't count,
/// or they could sign a visitor in as themselves. Any miss looks like a missing page.
fn enter(g: &Gate, body: &[u8]) -> Option<Response> {
    let (value, life) = g.auth.use_pass(std::str::from_utf8(body).ok()?.strip_prefix("pass=")?)?;
    // A page that moves on by itself, not a redirect: the browser would still count the gate as the
    // one asking for the next page, and a site's own service worker can't pass such a request on as ours.
    let html = "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"0;url=/\"><title>Opening the site</title><link rel=\"icon\" href=\"data:,\"><p><a href=\"/\">Open the site</a></p></html>";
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
    if let Some((_, to)) = g.proxy.iter().find(|(p, _)| path == *p || path.starts_with(&format!("{p}/"))) {
        return Ok(proxy(to.clone(), req).await);
    }
    let get = req.method() == Method::GET || req.method() == Method::HEAD;
    // A service worker from the editor build would stay in this browser after signing out.
    let worker = editing && req.headers().contains_key("service-worker");
    let root = if editing { Some(&g.editor) } else { g.site.as_ref() }.filter(|_| get && !worker);
    let page = req.headers().get(header::ACCEPT).and_then(|a| a.to_str().ok()).is_some_and(|a| a.contains("text/html"));
    let kind = if editing { Kind::Editor } else { Kind::Site };
    let mut res = match root {
        None => None,
        Some(root) => match file(root, &path, kind).await {
            Some(r) => Some(r),
            // A page address the router handles. A missing script must stay missing.
            None if page => file(root, "/", kind).await,
            None => None,
        },
    }
    .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response());
    let h = res.headers_mut();
    if editing {
        private(h);
        h.insert("cross-origin-resource-policy", HeaderValue::from_static("same-origin"));
        h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN"));
    } else {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    if let Some(csp) = &g.app_csp {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(csp)?);
    }
    Ok(res)
}

/// The editor build's pages have a name no web server would serve as a page by mistake.
pub const PAGE: &str = ".editor";

/// Whether a file from the normal build is free of the editor. Looks once at each version of a file.
fn clean(path: &Path, name: &str, bytes: &[u8]) -> bool {
    type Seen = HashMap<PathBuf, ([u8; 32], bool)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let digest: [u8; 32] = sha2::Sha256::digest(bytes).into();
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_default();
    if let Some((_, ok)) = seen.get(path).filter(|s| s.0 == digest) {
        return *ok;
    }
    let why = trace::why(name, bytes);
    if !why.is_empty() {
        eprintln!("NOT SERVED: {} belongs to an editor build ({}). The site folder was written over", path.display(), why.join(", "));
    }
    seen.insert(path.into(), (digest, why.is_empty()));
    why.is_empty()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Site,
    Editor,
    Preview,
}
pub async fn file(root: &Path, url: &str, kind: Kind) -> Option<Response> {
    let mut full = root.to_path_buf();
    let rel = url.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    for part in Path::new(rel).components() {
        match part {
            Component::Normal(p) if !p.to_string_lossy().starts_with('.') => full.push(p),
            _ => return None,
        }
    }
    let on_disk = if kind == Kind::Editor && rel.ends_with(".html") { root.join(format!("{rel}{PAGE}")) } else { full.clone() };
    let bytes = tokio::fs::read(&on_disk).await.ok()?;
    // The folder was searched at the start, but a deploy may have written over it since.
    if kind == Kind::Site && !clean(&on_disk, rel, &bytes) {
        return None;
    }
    let mime = match full.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    Some(([(header::CONTENT_TYPE, mime), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], bytes).into_response())
}

/// Passes a request on to the app's API, for a site with nothing else in front. Whatever goes wrong,
/// the answer is a bare status, because anyone can cause one.
async fn proxy(to: String, req: Request) -> Response {
    let Ok(_turn) = tokio::time::timeout(Duration::from_secs(2), BEHIND.acquire()).await else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    let (parts, body) = req.into_parts();
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    // Only what's under the path that was opened.
    let climbs = |p: &str| {
        p.contains('\\')
            || p.split('/').any(|s| matches!(s.to_lowercase().replace("%2e", ".").as_str(), "." | ".."))
            || p.to_lowercase().contains("%2f")
            || p.to_lowercase().contains("%5c")
    };
    if climbs(parts.uri.path()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let body = match tokio::time::timeout(BODY, to_bytes(body, 16 * 1024 * 1024)).await {
        Ok(Ok(b)) => b,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let hop = ["host", "connection", "content-length", "transfer-encoding", "upgrade", "keep-alive", "te", "trailer", "accept-encoding"];
    // A visitor can write these themselves, and the API may believe them.
    let claims = |k: &str| k.starts_with("x-forwarded-") || ["forwarded", "x-real-ip", "via", "x-original-url", "x-rewrite-url"].contains(&k);
    let mut out = axum::http::Request::builder().method(parts.method).uri(format!("{to}{path}"));
    for (k, v) in parts.headers.iter().filter(|(k, _)| !hop.contains(&k.as_str()) && !claims(k.as_str())) {
        // The app's API has no business seeing the editor's cookie.
        let v = if k == header::COOKIE {
            HeaderValue::from_str(&without_ours(&String::from_utf8_lossy(v.as_bytes()))).unwrap_or(HeaderValue::from_static(""))
        } else {
            v.clone()
        };
        if !v.is_empty() {
            out = out.header(k, v);
        }
    }
    let Ok(out) = out.body(body.to_vec()) else { return StatusCode::BAD_REQUEST.into_response() };
    let answer = blocking(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .allow_non_standard_methods(true)
            .timeout_global(Some(ANSWER))
            .build()
            .into();
        let (head, mut body) = agent.run(out)?.into_parts();
        Ok((head, body.with_config().limit(64 * 1024 * 1024).read_to_vec()?))
    })
    .await;
    let (head, bytes) = match answer {
        Ok(a) => a,
        Err(e) => {
            eprintln!("passing on a request failed: {e:#}");
            return StatusCode::BAD_GATEWAY.into_response();
        }
    };
    let mut res = Response::new(Body::from(bytes));
    *res.status_mut() = head.status;
    for (k, v) in head.headers.iter().filter(|(k, _)| !hop.contains(&k.as_str()) && *k != header::CONTENT_ENCODING) {
        res.headers_mut().append(k, v.clone());
    }
    res
}

fn without_ours(cookies: &str) -> String {
    cookies
        .split(';')
        .map(str::trim)
        .filter(|c| !["live=", "live-gate=", "__Host-Http-live=", "__Host-Http-live-gate="].iter().any(|n| c.starts_with(n)))
        .collect::<Vec<_>>()
        .join("; ")
}

// ---- the gate's own address ----

/// What anyone sees here without a good link. It doesn't say what this address is for.
fn nothing() -> Response {
    (StatusCode::NOT_FOUND, view::page("Nothing here", view::nothing())).into_response()
}

async fn home(State(g): State<G>, headers: HeaderMap) -> Reply {
    let cookie = g.cookie(&headers, Door::Gate).unwrap_or_default();
    let Some(who) = g.who(&headers, Door::Gate) else { return Ok(nothing()) };
    let list = {
        let (g, who) = (g.clone(), who.clone());
        blocking(move || g.with_list(&who, |l| Ok((l.clone(), g.desk().views(&l.set))))).await?
    };
    Ok(view::page("Your changes", view::home(&who, &list.0, &list.1, &g.app_origin, &g.auth.pass(&who, &cookie))).into_response())
}

#[derive(Deserialize)]
struct Token {
    #[serde(default)]
    token: String,
}
/// Opening the link doesn't use it up, because mail scanners open links too. Pressing the button does.
async fn signin(State(g): State<G>, Query(q): Query<Token>) -> Response {
    match g.auth.peek(&q.token) {
        Some(who) => view::page("Sign in", view::signin(&who, &q.token)).into_response(),
        None => nothing(),
    }
}
async fn signin_post(State(g): State<G>, headers: HeaderMap, body: String) -> Reply {
    if !own_form(&g, &headers) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let token = body.strip_prefix("token=").unwrap_or("");
    let Some(who) = g.auth.accept(token) else { return Ok(nothing()) };
    let (value, life) = g.auth.session(&who, Door::Gate)?;
    let mut res = Redirect::to("/").into_response();
    res.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&g.set_cookie(Door::Gate, &value, life))?);
    Ok(res)
}

/// Signs out everywhere: this device, any other, and any copy of a cookie.
async fn signout(State(g): State<G>, headers: HeaderMap) -> Reply {
    if !own_form(&g, &headers) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    if let Some(who) = g.who(&headers, Door::Gate) {
        g.auth.sign_out(&who.email)?;
    }
    Ok(Redirect::to("/").into_response())
}

fn own_form(g: &Gate, headers: &HeaderMap) -> bool {
    headers.get(header::ORIGIN).is_some_and(|o| o == g.gate_origin.as_str())
}

#[derive(Deserialize)]
struct Pick {
    #[serde(default)]
    pick: String,
}
fn numbers(s: &str) -> Vec<u32> {
    s.split(',').filter_map(|n| n.parse().ok()).collect()
}

async fn send_page(State(g): State<G>, Query(q): Query<Pick>, headers: HeaderMap) -> Reply {
    let Some(who) = g.who(&headers, Door::Gate) else { return Ok(Redirect::to("/").into_response()) };
    let cookie = g.cookie(&headers, Door::Gate).unwrap_or_default();
    review(g, who, cookie, Some(numbers(&q.pick)).filter(|p| !p.is_empty()), None).await
}

async fn review(g: G, who: Person, cookie: String, pick: Option<Vec<u32>>, note: Option<String>) -> Reply {
    let token = g.auth.form_token(&cookie);
    let app = g.app_origin.clone();
    let (list, views) = blocking(move || g.with_list(&who, |l| Ok((l.clone(), g.desk().views(&l.set))))).await?;
    let open: Vec<_> = views.into_iter().filter(|v| v.sent.is_none()).collect();
    let asks: Vec<_> = list.asks.iter().filter(|a| a.step == Step::Kept && a.sent.is_none()).collect();
    Ok(view::page("Send changes", view::send(&open, &asks, pick.as_deref(), list.set.version, &token, &app, note.as_deref())).into_response())
}

async fn send_post(State(g): State<G>, headers: HeaderMap, body: String) -> Reply {
    if !own_form(&g, &headers) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let Some(who) = g.who(&headers, Door::Gate) else { return Ok(Redirect::to("/").into_response()) };
    let cookie = g.cookie(&headers, Door::Gate).unwrap_or_default();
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
    let out = blocking(move || {
        let (g, who, pick) = (g2, who2, pick2);
        g.with_list(&who, |l| {
            // What was on screen is what goes. Anything else needs another look.
            if l.set.version != version {
                return Ok(Err(Stop("Your list changed since you opened this page. Check it and send again.".into())));
            }
            let Some(target) = &g.target else { return Ok(Err(Stop("Sending isn't set up here.".into()))) };
            let views = g.desk().views(&l.set);
            let still = || g.auth.still(&cookie2, Door::Gate);
            match target.send(&Deployed { base: &g.base, allowed: &g.allowed, policy: &g.policy }, l, &pick, &views, &who, &still) {
                Ok(done) => {
                    for c in l.set.changes.iter_mut().filter(|c| pick.contains(&c.id) && c.sent.is_none()) {
                        c.sent = Some(done.id.clone());
                    }
                    let mut asks = vec![];
                    for a in l.asks.iter_mut().filter(|a| pick.contains(&a.id) && a.step == Step::Kept && a.sent.is_none()) {
                        a.sent = Some(done.id.clone());
                        asks.push(a.text.clone());
                    }
                    l.set.version += 1;
                    let changes: Vec<_> = views.into_iter().filter(|v| pick.contains(&v.id)).collect();
                    let n = changes.len() + asks.len();
                    l.sends.push(Sent { id: done.id, at: now(), branch: done.branch.clone(), url: done.url.clone(), changes, asks });
                    Ok(Ok((n, done.url)))
                }
                Err(e) => match e.downcast::<Stop>() {
                    Ok(s) => Ok(Err(s)),
                    Err(e) => Err(e),
                },
            }
        })
    })
    .await;
    match out {
        Ok(Ok((n, url))) => Ok(view::page("Sent", view::sent(n, url.as_deref(), &g.app_origin)).into_response()),
        _ if !g.auth.still(&cookie, Door::Gate) => Ok(nothing()),
        Ok(Err(stop)) => review(g, who, cookie, Some(pick), Some(stop.0)).await,
        Err(e) => {
            eprintln!("send failed: {e:#}");
            review(g, who, cookie, Some(pick), Some("That didn't go through, and your changes are still here. Try again, or tell a developer.".into())).await
        }
    }
}
