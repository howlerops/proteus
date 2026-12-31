//! Two addresses. The app's address serves the site and takes edits. The gate's own address is where
//! people sign in and press Send, because no script on the app's page can reach it.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::Result;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Form, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use proteus_core::{Build, Desk, Edit, Policy, Tapped};
use serde::Deserialize;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::{
    auth::{Auth, Door, Person, now},
    repo::Snapshot,
    send::{Deployed, Stop, Target},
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
    /// Local mode: this person is always signed in. Only ever set on a loopback address.
    pub local: Option<Person>,
}
type G = Arc<Gate>;

fn host_of(origin: &str) -> &str {
    origin.split_once("://").map_or(origin, |x| x.1)
}

pub fn router(gate: G) -> Router {
    let app = Router::new()
        .route("/__live/start.js", get(start_js))
        .route("/__live/patch.js", get(patch_js))
        .route("/__live/overlay.js", get(overlay_js))
        .route("/__live/edit", get(edit))
        .route("/__live/enter", get(enter))
        .route("/__live/leave", get(leave))
        .route("/__live/api/state", get(state))
        .route("/__live/api/{op}", post(api))
        .route("/__live/{*rest}", get(|| async { StatusCode::NOT_FOUND }))
        .fallback(site)
        .with_state(gate.clone());
    let own = Router::new()
        .route("/", get(home))
        .route("/signin", get(signin).post(signin_post))
        .route("/open", get(open))
        .route("/send", get(send_page).post(send_post))
        .route("/style.css", get(|| async { ([(header::CONTENT_TYPE, "text/css")], view::STYLE) }))
        .with_state(gate.clone());
    Router::new().fallback(move |req: Request| {
        let (gate, app, own) = (gate.clone(), app.clone(), own.clone());
        async move {
            let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
            if host == host_of(&gate.app_origin) {
                app.oneshot(req).await.into_response()
            } else if host == host_of(&gate.gate_origin) {
                let mut res = own.oneshot(req).await.into_response();
                let h = res.headers_mut();
                let app = &gate.app_origin;
                // Nothing runs here, nothing frames it, and its forms only post back to it.
                let csp = format!("default-src 'none'; style-src 'self'; img-src data:; form-action 'self' {app}; base-uri 'none'; frame-ancestors 'none'");
                h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(&csp).expect("plain text"));
                h.insert("cross-origin-opener-policy", HeaderValue::from_static("same-origin"));
                h.insert(header::REFERRER_POLICY, HeaderValue::from_static("same-origin"));
                h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
                h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                res
            } else {
                StatusCode::MISDIRECTED_REQUEST.into_response()
            }
        }
    })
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
    fn who(&self, headers: &HeaderMap, door: Door) -> Option<Person> {
        self.local.clone().or_else(|| self.auth.check(&self.cookie(headers, door)?, door))
    }
    fn set_cookie(&self, door: Door, value: &str, life: u64) -> String {
        let secure = if self.secure() { "; Secure" } else { "" };
        format!("{}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={life}{secure}", door.cookie(self.secure()))
    }
    fn desk(&self) -> Desk<'_, Snapshot> {
        Desk { build: &self.build, base: &self.base, policy: &self.policy }
    }

    /// One person's list, moved to this release if it was made on an older one.
    fn with_list<T>(&self, who: &Person, f: impl FnOnce(&mut List) -> Result<T>) -> Result<T> {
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
            .map(|s| json!({ "id": s.id, "at": s.at, "url": s.url, "count": s.changes.len(), "live": !list.set.changes.iter().any(|c| c.sent.as_deref() == Some(&s.id)) }))
            .collect();
        json!({
            "version": list.set.version,
            "name": who.name,
            "changes": changes,
            "sends": sends,
            "looks": self.policy.looks,
            "send": self.target.as_ref().map(|_| format!("{}/send", self.gate_origin)),
            "local": self.local.is_some(),
        })
    }
}

type Reply = Result<Response, Oops>;
/// Anything unexpected. The person sees a plain line, the log gets the reason.
struct Oops(anyhow::Error);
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
/// Git and parsing block, so they run off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await?
}

// ---- the app's address ----

async fn start_js(State(g): State<G>, headers: HeaderMap) -> Reply {
    let Some(who) = g.who(&headers, Door::App) else { return Ok(StatusCode::NOT_FOUND.into_response()) };
    let code = blocking(move || g.with_list(&who, |l| g.desk().script(&l.set, &BTreeMap::new(), None).map(|r| r.0).map_err(anyhow::Error::msg))).await?;
    Ok(script(code))
}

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

async fn overlay_js(State(g): State<G>, headers: HeaderMap) -> Response {
    if g.who(&headers, Door::App).is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    script(g.overlay.clone())
}

async fn state(State(g): State<G>, headers: HeaderMap) -> Reply {
    let Some(who) = g.who(&headers, Door::App) else { return Ok(refuse(StatusCode::UNAUTHORIZED, "Sign in again to keep editing.")) };
    let v = blocking(move || g.with_list(&who, |l| Ok(g.state(&who, l)))).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], axum::Json(v)).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Added {
    edit: Edit,
    route: String,
    version: u64,
}
#[derive(Deserialize)]
struct One {
    id: u32,
}

/// Work on one person's list. The inner error is a sentence for them.
type Step = Box<dyn FnOnce(&Gate, &mut List) -> Result<Result<Value, String>> + Send>;

async fn api(State(g): State<G>, axum::extract::Path(op): axum::extract::Path<String>, headers: HeaderMap, body: Body) -> Reply {
    let Some(who) = g.who(&headers, Door::App) else { return Ok(refuse(StatusCode::UNAUTHORIZED, "Sign in again to keep editing.")) };
    // Only the app's own page may ask, and only in a way a plain form can't.
    let same = headers.get(header::ORIGIN).is_some_and(|o| o == g.app_origin.as_str());
    let json = headers.get(header::CONTENT_TYPE).is_some_and(|c| c.as_bytes().starts_with(b"application/json"));
    if !same || !json {
        return Ok(refuse(StatusCode::FORBIDDEN, "That request didn't come from this page."));
    }
    let Ok(body) = to_bytes(body, 64 * 1024).await else { return Ok(refuse(StatusCode::PAYLOAD_TOO_LARGE, "That's too much at once.")) };
    let bad = || Ok(refuse(StatusCode::BAD_REQUEST, "That request didn't make sense."));
    let run = move |f: Step| async move {
        blocking(move || {
            g.with_list(&who, |l| {
                Ok(match f(&g, l)? {
                    Ok(mut v) => {
                        v["state"] = g.state(&who, l);
                        Ok(v)
                    }
                    Err(e) => Err(e),
                })
            })
        })
        .await
    };
    let out = match op.as_str() {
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
                let route: String = a.route.chars().filter(|c| !c.is_control()).take(300).collect();
                Ok(l.set.add(a.edit, &route, &g.base, &g.policy).map(|id| json!({ "id": id })).map_err(|e| sentence(&e.to_string())))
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
        _ => return Ok(StatusCode::NOT_FOUND.into_response()),
    };
    Ok(match out {
        Ok(v) => ([(header::CACHE_CONTROL, "no-store")], axum::Json(v)).into_response(),
        Err(e) => refuse(StatusCode::CONFLICT, &e),
    })
}

fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| format!("{}{}.", f.to_uppercase(), c.as_str()))
}

#[derive(Deserialize)]
struct To {
    #[serde(default)]
    to: String,
}
/// A path on the app, or its front page.
fn safe_path(p: &str) -> &str {
    let ok = p.starts_with('/') && !p.starts_with("//") && !p.contains('\\') && !p.starts_with("/__live") && !p.chars().any(char::is_control);
    if ok { p } else { "/" }
}
fn query(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The one address an editor needs to remember.
async fn edit(State(g): State<G>, Query(q): Query<To>) -> Redirect {
    Redirect::to(&format!("{}/open?to={}", g.gate_origin, query(safe_path(&q.to))))
}

#[derive(Deserialize)]
struct Pass {
    pass: String,
    #[serde(default)]
    to: String,
}
async fn enter(State(g): State<G>, Query(q): Query<Pass>) -> Response {
    let Some(who) = g.auth.use_pass(&q.pass) else { return Redirect::to(&format!("{}/", g.gate_origin)).into_response() };
    let (value, life) = g.auth.session(&who.email, Door::App);
    let mut res = Redirect::to(safe_path(&q.to)).into_response();
    let h = res.headers_mut();
    h.insert(header::SET_COOKIE, HeaderValue::from_str(&g.set_cookie(Door::App, &value, life)).expect("plain text"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    res
}

async fn leave(State(g): State<G>, Query(q): Query<To>) -> Response {
    let mut res = Redirect::to(safe_path(&q.to)).into_response();
    res.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&g.set_cookie(Door::App, "", 0)).expect("plain text"));
    res
}

/// Everyone gets the normal site. Someone who is editing gets the editor build at the same address.
async fn site(State(g): State<G>, req: Request) -> Reply {
    let path = req.uri().path().to_string();
    if let Some((_, to)) = g.proxy.iter().find(|(p, _)| path == *p || path.starts_with(&format!("{p}/"))) {
        return proxy(to.clone(), req).await;
    }
    let editing = g.who(req.headers(), Door::App).is_some();
    let Some(root) = (if editing { Some(&g.editor) } else { g.site.as_ref() }) else { return Ok(StatusCode::NOT_FOUND.into_response()) };
    let mut res = match file(root, &path).await {
        Some(r) => r,
        // A page address the router handles. A missing script must stay missing.
        None if req.headers().get(header::ACCEPT).and_then(|a| a.to_str().ok()).is_some_and(|a| a.contains("text/html")) => {
            file(root, "/index.html").await.unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
        }
        None => StatusCode::NOT_FOUND.into_response(),
    };
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(if editing { "private, no-store" } else { "no-cache" }));
    h.insert(header::VARY, HeaderValue::from_static("cookie"));
    if let Some(csp) = &g.app_csp {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(csp)?);
    }
    Ok(res)
}

pub async fn file(root: &Path, url: &str) -> Option<Response> {
    let mut full = root.to_path_buf();
    let rel = url.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    for part in Path::new(rel).components() {
        match part {
            Component::Normal(p) if !p.to_string_lossy().starts_with('.') => full.push(p),
            _ => return None,
        }
    }
    let bytes = tokio::fs::read(&full).await.ok()?;
    let kind = match full.extension().and_then(|e| e.to_str()).unwrap_or("") {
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
    Some(([(header::CONTENT_TYPE, kind), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], bytes).into_response())
}

/// For trying things out on one machine. A real site keeps its own front door.
async fn proxy(to: String, req: Request) -> Reply {
    let (parts, body) = req.into_parts();
    let body = to_bytes(body, 16 * 1024 * 1024).await?;
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    let hop = ["host", "connection", "content-length", "transfer-encoding", "upgrade", "keep-alive", "te", "trailer", "accept-encoding"];
    let mut out = axum::http::Request::builder().method(parts.method).uri(format!("{to}{path}"));
    for (k, v) in parts.headers.iter().filter(|(k, _)| !hop.contains(&k.as_str())) {
        // The app's API has no business seeing the editor's cookie.
        let v = if k == header::COOKIE { HeaderValue::from_str(&without_ours(v.to_str().unwrap_or("")))? } else { v.clone() };
        if !v.is_empty() {
            out = out.header(k, v);
        }
    }
    let out = out.body(body.to_vec())?;
    let (head, bytes) = blocking(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).allow_non_standard_methods(true).build().into();
        let (head, mut body) = agent.run(out)?.into_parts();
        Ok((head, body.with_config().limit(64 * 1024 * 1024).read_to_vec()?))
    })
    .await?;
    let mut res = Response::new(Body::from(bytes));
    *res.status_mut() = head.status;
    for (k, v) in head.headers.iter().filter(|(k, _)| !hop.contains(&k.as_str()) && *k != header::CONTENT_ENCODING) {
        res.headers_mut().append(k, v.clone());
    }
    Ok(res)
}

fn without_ours(cookies: &str) -> String {
    cookies
        .split(';')
        .map(str::trim)
        .filter(|c| !["live=", "live-gate=", "__Host-live=", "__Host-live-gate="].iter().any(|n| c.starts_with(n)))
        .collect::<Vec<_>>()
        .join("; ")
}

// ---- the gate's own address ----

async fn home(State(g): State<G>, headers: HeaderMap) -> Reply {
    let Some(who) = g.who(&headers, Door::Gate) else { return Ok((StatusCode::UNAUTHORIZED, view::page("Sign in", view::signed_out())).into_response()) };
    let list = {
        let (g, who) = (g.clone(), who.clone());
        blocking(move || g.with_list(&who, |l| Ok((l.clone(), g.desk().views(&l.set))))).await?
    };
    Ok(view::page("Your changes", view::home(&who, &list.0, &list.1)).into_response())
}

#[derive(Deserialize)]
struct Token {
    token: String,
}
/// Opening the link doesn't use it up, because mail scanners open links too. Pressing the button does.
async fn signin(Query(q): Query<Token>) -> Response {
    view::page("Sign in", view::signin(&q.token)).into_response()
}
async fn signin_post(State(g): State<G>, headers: HeaderMap, Form(q): Form<Token>) -> Response {
    if !own_form(&g, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(who) = g.auth.accept(&q.token) else { return (StatusCode::GONE, view::page("Link expired", view::expired())).into_response() };
    let (value, life) = g.auth.session(&who.email, Door::Gate);
    let mut res = Redirect::to("/open").into_response();
    res.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&g.set_cookie(Door::Gate, &value, life)).expect("plain text"));
    res
}

async fn open(State(g): State<G>, Query(q): Query<To>, headers: HeaderMap) -> Response {
    let Some(who) = g.who(&headers, Door::Gate) else { return Redirect::to("/").into_response() };
    if g.local.is_some() {
        return Redirect::to(&format!("{}{}", g.app_origin, safe_path(&q.to))).into_response();
    }
    Redirect::to(&format!("{}/__live/enter?pass={}&to={}", g.app_origin, g.auth.pass(&who.email), query(safe_path(&q.to)))).into_response()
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
    Ok(view::page("Send changes", view::send(&open, pick.as_deref(), list.set.version, &token, &app, note.as_deref())).into_response())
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
    let (g2, who2, pick2) = (g.clone(), who.clone(), pick.clone());
    let out = blocking(move || {
        let (g, who, pick) = (g2, who2, pick2);
        g.with_list(&who, |l| {
            // What was on screen is what goes. Anything else needs another look.
            if l.set.version != version {
                return Ok(Err(Stop("Your list changed since you opened this page. Check it and send again.".into())));
            }
            let Some(target) = &g.target else { return Ok(Err(Stop("Sending isn't set up here.".into()))) };
            let views = g.desk().views(&l.set);
            match target.send(&Deployed { base: &g.base, allowed: &g.allowed, policy: &g.policy }, l, &pick, &views, &who) {
                Ok(done) => {
                    for c in l.set.changes.iter_mut().filter(|c| pick.contains(&c.id) && c.sent.is_none()) {
                        c.sent = Some(done.id.clone());
                    }
                    l.set.version += 1;
                    let changes: Vec<_> = views.into_iter().filter(|v| pick.contains(&v.id)).collect();
                    let n = changes.len();
                    l.sends.push(Sent { id: done.id, at: now(), branch: done.branch.clone(), url: done.url.clone(), changes });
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
        Ok(Err(stop)) => review(g, who, cookie, Some(pick), Some(stop.0)).await,
        Err(e) => {
            eprintln!("send failed: {e:#}");
            review(g, who, cookie, Some(pick), Some("That didn't go through, and your changes are still here. Try again, or tell a developer.".into())).await
        }
    }
}
