//! Runs code nobody has reviewed. It gets its own site, no sign-in, and no way to reach anything but
//! this server, which reads the API on its behalf and never lets it write.

use std::{path::PathBuf, time::Duration};

use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    auth::{Auth, now, random, write_private},
    http::{G, Kind, Reply, blocking, file, script_free},
    query,
};

/// The first Chromium that enforces `Connection-Allowlist`, which also closes WebRTC.
const CHROMIUM: u32 = 152;
const COOKIE: &str = "__Host-live-preview";
const HOURS: u64 = 2;

pub struct Previews {
    pub origin: String,
    /// Full address of the GraphQL endpoint.
    pub api: String,
    /// Where the page asks for it.
    pub path: String,
    /// Added on the server. Never sent to the page.
    pub token: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Preview {
    pub owner: String,
    /// It ends when they sign out or are taken off the list.
    since: String,
    epoch: String,
    pub dir: PathBuf,
    pub ends: u64,
}

impl Auth {
    pub fn add_preview(&self, owner: &str, dir: PathBuf) -> Result<String> {
        ensure!(dir.join("index.html").is_file(), "{} has no index.html", dir.display());
        let who = self.person(owner).with_context(|| format!("{owner} isn't an editor"))?;
        let id = random();
        std::fs::create_dir_all(self.dir.join("previews"))?;
        let p = Preview { epoch: self.epoch(&who.email), owner: who.email, since: who.since, dir: dir.canonicalize()?, ends: now() + HOURS * 3600 };
        write_private(&self.dir.join("previews").join(&id), &serde_json::to_vec(&p)?)?;
        Ok(id)
    }
    fn preview(&self, id: &str) -> Option<Preview> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) {
            return None;
        }
        let p: Preview = serde_json::from_slice(&std::fs::read(self.dir.join("previews").join(id)).ok()?).ok()?;
        (p.ends > now() && self.person(&p.owner).is_some_and(|x| x.since == p.since) && self.epoch(&p.owner) == p.epoch).then_some(p)
    }
}

/// The bare page on the app's address that holds the frame. It has no scripts, so it can't be talked to.
pub async fn frame(State(g): State<G>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let (Some(p), Some(who)) = (&g.previews, g.who(&headers, crate::auth::Door::App)) else { return StatusCode::NOT_FOUND.into_response() };
    if !g.auth.preview(&id).is_some_and(|x| x.owner == who.email) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if chromium(&headers).is_none_or(|v| v < CHROMIUM) {
        let html = "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Preview</title><link rel=\"icon\" href=\"data:,\"><link rel=\"stylesheet\" href=\"/__live/frame.css\"><p>Open this in Chrome or Edge on a computer or an Android phone. Other browsers can't lock a preview tightly enough yet.</p></html>";
        return script_free(html.into(), "default-src 'none'; style-src 'self'; img-src data:; base-uri 'none'; frame-ancestors 'none'");
    }
    let pass = g.auth.ticket(&id);
    let html = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Preview</title><link rel=\"icon\" href=\"data:,\"><link rel=\"stylesheet\" href=\"/__live/frame.css\"><p>Locked preview. Nothing saves here.</p><iframe title=\"Preview\" sandbox=\"allow-scripts allow-same-origin allow-forms\" allow=\"\" referrerpolicy=\"no-referrer\" src=\"{}/__enter?pass={pass}\"></iframe></html>",
        p.origin
    );
    let csp =
        format!("default-src 'none'; style-src 'self'; img-src data:; frame-src {}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'", p.origin);
    script_free(html, &csp)
}

pub const FRAME_STYLE: &str = "html,body{height:100%;margin:0}body{display:flex;flex-direction:column;font:14px/1.5 system-ui,sans-serif}p{margin:0;padding:8px 16px;border-bottom:1px solid #8884}iframe{flex:1;border:0;width:100%}";

pub fn router(gate: G) -> Router {
    Router::new().route("/__enter", get(enter)).fallback(serve).layer(from_fn_with_state(gate.clone(), guard)).with_state(gate)
}

/// Goes on every answer, errors and API replies included.
fn lock(h: &mut HeaderMap, app: &str) {
    let csp = format!(
        "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; form-action 'none'; base-uri 'none'; worker-src 'none'; frame-src 'none'; frame-ancestors {app}"
    );
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(&csp).expect("plain text"));
    for (k, v) in [
        ("connection-allowlist", "(response-origin)"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        ("cache-control", "no-store"),
        ("cross-origin-resource-policy", "same-origin"),
        (
            "permissions-policy",
            "camera=(), microphone=(), geolocation=(), display-capture=(), clipboard-read=(), clipboard-write=(), payment=(), usb=(), serial=(), hid=(), bluetooth=(), local-network-access=()",
        ),
        ("x-dns-prefetch-control", "off"),
    ] {
        h.insert(k, HeaderValue::from_static(v));
    }
}

fn refuse(status: StatusCode, why: &str) -> Response {
    (status, axum::Json(json!({ "errors": [{ "message": why }] }))).into_response()
}

fn chromium(headers: &HeaderMap) -> Option<u32> {
    let v = headers.get("sec-ch-ua")?.to_str().ok()?;
    v.split(',').find_map(|b| b.trim().strip_prefix("\"Chromium\";v=\"")?.trim_end_matches('"').parse().ok())
}

/// Why this request can't be served at all, whatever it asks for.
fn stop(origin: &str, method: &Method, headers: &HeaderMap) -> Option<&'static str> {
    let get = |n: &str| headers.get(n).and_then(|v| v.to_str().ok());
    let document = method == Method::GET && !matches!(get("sec-fetch-dest"), Some("script" | "style" | "image" | "font" | "empty"));
    if get("origin").is_some_and(|o| o != origin) {
        Some("not from this preview")
    } else if document && get("sec-fetch-dest") != Some("iframe") {
        Some("previews only open inside the editor")
    } else if document && chromium(headers).is_none_or(|v| v < CHROMIUM) {
        Some("previews need a current Chrome or Edge, because other browsers can't lock them")
    } else {
        None
    }
}

async fn guard(State(g): State<G>, req: Request, next: Next) -> Response {
    let p = g.previews.as_ref().expect("only routed with previews on");
    let why = stop(&p.origin, req.method(), req.headers());
    let mut res = match why {
        Some(why) => refuse(StatusCode::FORBIDDEN, why),
        None => next.run(req).await,
    };
    lock(res.headers_mut(), &g.app_origin);
    res
}

#[derive(Deserialize)]
struct Pass {
    pass: String,
}
async fn enter(State(g): State<G>, Query(q): Query<Pass>) -> Response {
    let Some(id) = g.auth.use_ticket(&q.pass) else { return refuse(StatusCode::GONE, "open the preview again from the editor") };
    let value = g.auth.sign(&format!("preview\n{id}"));
    let mut res = axum::response::Redirect::to("/").into_response();
    // Partitioned: it exists only inside this frame on this site.
    let cookie = format!("{COOKIE}={value}; Path=/; HttpOnly; Secure; SameSite=None; Partitioned; Max-Age={}", HOURS * 3600);
    res.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).expect("plain text"));
    res
}

fn current(g: &G, headers: &HeaderMap) -> Option<Preview> {
    let all = headers.get(header::COOKIE)?.to_str().ok()?;
    let value = all.split(';').find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))?;
    let text = g.auth.unsign(value)?;
    g.auth.preview(text.strip_prefix("preview\n")?)
}

async fn serve(State(g): State<G>, req: Request) -> Reply {
    let Some(preview) = current(&g, req.headers()) else { return Ok(refuse(StatusCode::UNAUTHORIZED, "open the preview again from the editor")) };
    let p = g.previews.as_ref().expect("only routed with previews on");
    let path = req.uri().path().to_string();
    if path == p.path {
        return api(g.clone(), preview.owner, req).await;
    }
    if req.method() != Method::GET {
        return Ok(refuse(StatusCode::METHOD_NOT_ALLOWED, "previews can't send anything"));
    }
    if let Some(r) = file(&preview.dir, &path, Kind::Preview).await {
        return Ok(r);
    }
    let page = req.headers().get("sec-fetch-dest").is_some_and(|d| d == "iframe");
    Ok(match if page { file(&preview.dir, "/index.html", Kind::Preview).await } else { None } {
        Some(r) => r,
        None => refuse(StatusCode::NOT_FOUND, "not found"),
    })
}

async fn api(g: G, _owner: String, req: Request) -> Reply {
    let json = req.headers().get(header::CONTENT_TYPE).and_then(|c| c.to_str().ok()).is_some_and(|c| c.split(';').next() == Some("application/json"));
    // `Origin` is always sent with a POST, so a missing one is not a browser page.
    if req.method() != Method::POST || !json || !req.headers().contains_key(header::ORIGIN) {
        return Ok(refuse(StatusCode::METHOD_NOT_ALLOWED, "previews can only read from the API"));
    }
    let limits = query::Limits::default();
    let Ok(body) = to_bytes(req.into_body(), limits.bytes + 1).await else { return Ok(refuse(StatusCode::PAYLOAD_TOO_LARGE, "that request is too large")) };
    let ask = match query::allow(&body, limits) {
        Ok(a) => a,
        Err(why) => return Ok(refuse(StatusCode::FORBIDDEN, why)),
    };
    // A new request, from the parts that were checked. No headers from the page go with it.
    let (status, bytes) = blocking(move || {
        let p = g.previews.as_ref().expect("only routed with previews on");
        let token = std::fs::read_to_string(&p.token).context("reading the preview token")?;
        let token = token.trim();
        ensure!(token.len() >= 8, "the preview token is missing");
        let agent: ureq::Agent =
            ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(Duration::from_secs(15))).build().into();
        let mut res = agent
            .post(&p.api)
            .header("authorization", format!("Bearer {token}"))
            .send_json(json!({ "query": ask.query, "variables": ask.variables, "operationName": ask.operation_name }))?;
        let bytes = res.body_mut().with_config().limit(4 * 1024 * 1024).read_to_vec()?;
        ensure!(!bytes.windows(token.len()).any(|w| w == token.as_bytes()), "the API's answer held the token, so it was not passed on");
        serde_json::from_slice::<serde::de::IgnoredAny>(&bytes).context("the API's answer wasn't JSON")?;
        Ok((res.status(), bytes))
    })
    .await?;
    Ok((status, [(header::CONTENT_TYPE, "application/json")], Body::from(bytes)).into_response())
}
