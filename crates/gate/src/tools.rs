//! What an agent may look things up with, beside the files in its folder: MCP servers that whoever runs the
//! gate picked. The agent never gets a server's address, sign-in or program. It asks the gate, which passes on
//! calls to the tools that are allowed and no others. So it doesn't matter what the agent is talked into.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Path as Part, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use proteus_core::plain;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{acp::kill, auth::random, http::blocking};

/// How long one call may take, and what it may bring back.
const CALL: Duration = Duration::from_secs(120);
const ANSWER: usize = 256 * 1024;
const MESSAGE: usize = 4 * 1024 * 1024;
/// How many calls one request may make.
const CALLS: usize = 200;
/// How many of them are dealt with at once, and how many more may wait for that.
const AT_ONCE: usize = 8;
const WAITING: usize = 64;
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// One server, in the shape that Claude Code, Cursor and others keep theirs in, and with `tools` on top.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    r#type: Option<String>,
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    url: Option<String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    /// The tools it's for. Left out, they're the ones that the server says only read.
    tools: Option<Vec<String>>,
}

#[derive(Clone)]
pub struct Server {
    pub name: String,
    how: How,
    only: Option<Vec<String>>,
    secrets: Secrets,
}
/// What mustn't come back in an answer, each after the name of its setting.
type Secrets = Vec<(String, String)>;
#[derive(Clone)]
enum How {
    Http { url: String, headers: Vec<(String, String)> },
    Program { run: Vec<String>, env: BTreeMap<String, String> },
}

/// Reads a file with `mcpServers` in it. Nothing in it is ever shown or logged but names.
pub fn read(text: &[u8], env: &dyn Fn(&str) -> Option<String>) -> Result<Vec<Server>> {
    #[derive(Deserialize)]
    struct File {
        #[serde(rename = "mcpServers")]
        servers: BTreeMap<String, Value>,
    }
    let f: File = serde_json::from_slice(text).map_err(mild)?;
    f.servers.into_iter().map(|(name, v)| server(&name, v, env).with_context(|| format!("the MCP server {name:?}"))).collect()
}

fn server(name: &str, v: Value, env: &dyn Fn(&str) -> Option<String>) -> Result<Server> {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    ensure!(!name.is_empty() && name.len() <= 32 && name.chars().all(fine) && !name.contains("__"), "its name needs to be letters, digits and hyphens");
    let e: Entry = serde_json::from_value(v).map_err(mild)?;
    let used = std::cell::RefCell::new(vec![]);
    let fill = |text: &str, env: &dyn Fn(&str) -> Option<String>| {
        fill(text, &|k| {
            let v = env(k);
            used.borrow_mut().extend(v.clone().map(|v| (k.to_string(), v)));
            v
        })
    };
    let how = match (e.r#type.as_deref(), e.command, e.url) {
        (None | Some("stdio"), Some(c), None) => {
            let args = e.args.iter().map(|a| fill(a, env)).collect::<Result<Vec<_>>>()?;
            let vars = e.env.iter().map(|(k, v)| Ok((k.clone(), fill(v, env)?))).collect::<Result<_>>()?;
            How::Program { run: [fill(&c, env)?].into_iter().chain(args).collect(), env: vars }
        }
        (None | Some("http" | "streamable-http"), None, Some(u)) => {
            let url = fill(&u, env)?;
            let to: axum::http::Uri = url.parse().context("its url isn't an address")?;
            let here = matches!(to.host(), Some("127.0.0.1" | "localhost" | "[::1]"));
            ensure!(to.scheme_str() == Some("https") || (here && to.scheme_str() == Some("http")), "its url has to start with https://");
            How::Http { url, headers: e.headers.iter().map(|(k, v)| Ok((k.clone(), fill(v, env)?))).collect::<Result<_>>()? }
        }
        (Some("sse"), ..) => bail!("it uses the old SSE transport, which isn't supported. Ask its maker for its newer address"),
        _ => bail!("it needs either a \"command\" or a \"url\""),
    };
    let mut secrets = vec![];
    // What comes from a variable is one, unless it plainly isn't.
    for (k, v) in used.into_inner() {
        let word = v.chars().all(|c| c.is_ascii_lowercase());
        if !(v.starts_with('/') || word || host(&v) || v.contains("://")) {
            secrets.push((k.clone(), v.clone()));
        }
        find(&k, &v, &mut secrets);
    }
    match &how {
        How::Http { url, headers } => {
            headers.iter().for_each(|(k, v)| find(k, v, &mut secrets));
            find("url", url, &mut secrets);
            secrets.push(("url".into(), url.clone()));
        }
        How::Program { run, env } => {
            env.iter().for_each(|(k, v)| find(k, v, &mut secrets));
            let mut flag = "";
            for a in &run[1..] {
                find(flag, a, &mut secrets);
                flag = if a.starts_with('-') { a } else { "" };
            }
        }
    }
    // Shorter ones would be found in nearly any answer.
    secrets.retain(|x| x.1.len() >= 8);
    secrets.sort();
    secrets.dedup();
    Ok(Server { name: name.into(), how, only: e.tools, secrets })
}

/// What's wrong with a file, without what stands there, which could be a sign-in.
fn mild(e: serde_json::Error) -> anyhow::Error {
    let said = e.to_string();
    match said.split_once("unknown field `").and_then(|x| x.1.split_once('`')) {
        Some((name, _)) => anyhow::anyhow!("unknown field `{}`", plain(name, 40)),
        None if e.is_data() => anyhow::anyhow!("one of its settings isn't of the kind it should be, such as text in place of a list"),
        None => anyhow::anyhow!("it isn't valid JSON, in line {}", e.line()),
    }
}

fn host(v: &str) -> bool {
    v.contains('.') && v.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || ".-:".contains(c))
}

/// Whether a setting is a sign-in, by its name or by its looks.
fn secret(name: &str, value: &str) -> bool {
    const SURE: [&str; 12] = ["key", "apikey", "token", "secret", "password", "passwd", "pass", "pwd", "credential", "credentials", "pat", "signature"];
    const MAYBE: [&str; 7] = ["auth", "authorization", "cookie", "session", "dsn", "private", "bearer"];
    let parts: Vec<String> = name.split(|c: char| !c.is_ascii_alphanumeric()).map(str::to_lowercase).collect();
    let named = |all: &[&str]| parts.iter().any(|p| all.contains(&p.as_str()));
    // Such as "password" for the kind of sign-in.
    let word = value.chars().all(|c| c.is_ascii_lowercase());
    let id = value.len() == 36 && value.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    let looks = value.len() >= 20
        && !id
        && !host(value)
        && value.chars().all(|c| c.is_ascii_alphanumeric() || "_-.~+=".contains(c))
        && value.contains(|c: char| c.is_ascii_digit())
        && value.contains(|c: char| c.is_ascii_alphabetic());
    named(&SURE) || (named(&MAYBE) && !word) || looks
}
/// Finds the sign-ins in a setting: itself, a part of an address in it, a password in front of a host or behind
/// "Basic", or a header written as one text.
fn find(name: &str, value: &str, out: &mut Secrets) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut add = |v: &str| out.push((if name.is_empty() { "args" } else { name }.into(), v.into()));
    if let Some((_, to)) = value.split_once("://") {
        let (to, query) = to.split_once('?').unwrap_or((to, ""));
        let (host, path) = to.split_once('/').unwrap_or((to, ""));
        if let Some((who, _)) = host.rsplit_once('@') {
            add(value);
            add(who.split_once(':').map_or(who, |x| x.1));
        }
        path.split('/').filter(|p| secret("", p)).for_each(&mut add);
        query.split('&').filter_map(|p| p.split_once('=')).for_each(|(k, v)| find(k, v, out));
        return;
    }
    if secret(name, value) {
        add(value);
        let last = value.rsplit(' ').next().unwrap_or(value);
        add(last);
        if let Some(b) = value.strip_prefix("Basic ").and_then(|b| STANDARD.decode(b.trim()).ok()).and_then(|b| String::from_utf8(b).ok()) {
            b.split_once(':').into_iter().for_each(|x| add(x.1));
        }
    }
    if let Some((k, v)) = value.split_once(": ").or_else(|| value.split_once('=')) {
        find(k, v, out);
    }
}
/// The setting that something in an answer comes from, if any, also in its names.
fn holds<'a>(v: &Value, secrets: &'a Secrets) -> Option<&'a str> {
    let has = |t: &str| secrets.iter().find(|s| t.contains(s.1.as_str())).map(|s| s.0.as_str());
    match v {
        Value::String(t) => has(t),
        Value::Array(a) => a.iter().find_map(|x| holds(x, secrets)),
        Value::Object(o) => o.iter().find_map(|(k, x)| has(k).or_else(|| holds(x, secrets))),
        _ => None,
    }
}

/// Puts in `${NAME}` and `${NAME:-otherwise}`, as Claude Code does. One that isn't set stops the gate, or a
/// server would be asked without its sign-in.
fn fill(text: &str, env: &dyn Fn(&str) -> Option<String>) -> Result<String> {
    let (mut out, mut rest) = (String::new(), text);
    while let Some((before, after)) = rest.split_once("${") {
        out.push_str(before);
        let (name, next) = after.split_once('}').context("a ${ in it isn't closed")?;
        let (name, or) = name.split_once(":-").map_or((name, None), |(n, o)| (n, Some(o)));
        let set = env(name).filter(|v| !v.is_empty()).or(or.map(Into::into));
        out.push_str(&set.with_context(|| format!("it uses the variable {}, which isn't set where the gate runs", plain(name, 60)))?);
        rest = next;
    }
    Ok(out + rest)
}

/// Starts a server's program under the same limits as an agent. Given by whoever knows the limits.
pub type Hold<'a> = &'a dyn Fn(&str, &[String], &BTreeMap<String, String>) -> Result<Command>;

/// Where the agents of this gate ask. Each request has a pass of its own, which ends with it.
pub struct Tools {
    pub servers: Vec<Server>,
    port: OnceLock<u16>,
    passes: Arc<Mutex<HashMap<String, Arc<Job>>>>,
}

struct Job {
    links: HashMap<String, Arc<tokio::sync::Mutex<Link>>>,
    /// Programs that run for it, apart from the links, so that a busy one can be ended.
    running: Vec<Running>,
    places: tokio::sync::Semaphore,
    waiting: tokio::sync::Semaphore,
    /// The tools an agent was told of, by server.
    offered: Mutex<HashMap<String, Vec<String>>>,
    left: AtomicUsize,
    over: Arc<AtomicBool>,
}

/// One request's way to its tools. They're gone when this is.
pub struct Pass<'a> {
    tools: &'a Tools,
    key: String,
    job: Arc<Job>,
}
impl Pass<'_> {
    /// The name and address of each server, as far as the agent is concerned.
    pub fn servers(&self) -> Vec<(String, String)> {
        let port = self.tools.port.get().expect("open before any request");
        self.tools.servers.iter().map(|s| (s.name.clone(), format!("http://127.0.0.1:{port}/{}/{}", self.key, s.name))).collect()
    }
    /// Whether this is what a harness calls one of the allowed tools when it asks for permission. Nothing may
    /// come after the name: harnesses that run commands put those in the same place.
    pub fn names(&self, title: &str) -> bool {
        let t = title.strip_prefix("Tool: ").or_else(|| title.strip_prefix("mcp__")).unwrap_or(title);
        self.job.offered.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(server, tools)| {
            let rest = t.strip_prefix(server.as_str()).and_then(|r| ["__", "/", ".", ": "].iter().find_map(|s| r.strip_prefix(s)));
            rest.is_some_and(|r| tools.iter().any(|t| t == r))
        })
    }
}
impl Drop for Pass<'_> {
    fn drop(&mut self) {
        self.tools.passes.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
        self.job.over.store(true, Ordering::Relaxed);
        self.job.places.close();
        // Ending one politely takes a moment, and the request needn't wait.
        let job = self.job.clone();
        std::thread::spawn(move || job.running.iter().for_each(end));
    }
}

impl Tools {
    pub fn new(servers: Vec<Server>) -> Self {
        Self { servers, port: OnceLock::new(), passes: Arc::default() }
    }

    /// Listens on this machine only, for as long as the gate runs.
    pub async fn open(&self) -> Result<()> {
        let l = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let _ = self.port.set(l.local_addr()?.port());
        let app = Router::new().route("/{pass}/{server}", post(asked)).with_state(self.passes.clone());
        tokio::spawn(async move { axum::serve(l, app).await });
        Ok(())
    }
    pub fn port(&self) -> Option<u16> {
        self.port.get().copied()
    }

    pub fn pass(&self, hold: Hold) -> Result<Pass<'_>> {
        let over = Arc::new(AtomicBool::new(false));
        let links: Vec<Link> = self.servers.iter().map(|s| Link::new(s, hold, over.clone())).collect::<Result<_>>()?;
        let running = links.iter().map(|l| l.running.clone()).collect();
        let links = links.into_iter().map(|l| (l.name.clone(), Arc::new(tokio::sync::Mutex::new(l)))).collect();
        let [places, waiting] = [AT_ONCE, AT_ONCE + WAITING].map(tokio::sync::Semaphore::new);
        let (key, job) = (random(), Arc::new(Job { links, running, places, waiting, offered: Mutex::default(), left: AtomicUsize::new(CALLS), over }));
        self.passes.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone(), job.clone());
        Ok(Pass { tools: self, key, job })
    }
}

type Passes = Arc<Mutex<HashMap<String, Arc<Job>>>>;

/// One message from an agent. Only looking up and calling tools exists here.
async fn asked(State(passes): State<Passes>, Part((pass, name)): Part<(String, String)>, headers: HeaderMap, body: Body) -> Response {
    let job = passes.lock().unwrap_or_else(|e| e.into_inner()).get(&pass).cloned();
    // A browser always says where it comes from, and has no business here.
    let Some(job) = job.filter(|j| j.links.contains_key(&name) && !headers.contains_key(header::ORIGIN)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // Held until the answer is there. One agent can't keep more than these busy, whatever it sends.
    let Ok(_waits) = job.waiting.try_acquire() else { return StatusCode::TOO_MANY_REQUESTS.into_response() };
    let Ok(_held) = job.places.acquire().await else { return StatusCode::NOT_FOUND.into_response() };
    let Ok(Ok(body)) = tokio::time::timeout(Duration::from_secs(10), to_bytes(body, 1024 * 1024)).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let Ok(m) = serde_json::from_slice::<Value>(&body) else { return StatusCode::BAD_REQUEST.into_response() };
    let (Some(method), id) = (m["method"].as_str().map(String::from), m["id"].clone()) else { return StatusCode::BAD_REQUEST.into_response() };
    if id.is_null() {
        return StatusCode::ACCEPTED.into_response();
    }
    let params = m["params"].clone();
    let out = match method.as_str() {
        "initialize" => {
            let v = VERSIONS.iter().find(|v| params["protocolVersion"] == **v).unwrap_or(&VERSIONS[1]);
            Ok(json!({ "protocolVersion": v, "capabilities": { "tools": {} }, "serverInfo": { "name": name, "version": env!("CARGO_PKG_VERSION") } }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => {
            let out = in_line(&job, &name, |l| Ok(json!({ "tools": l.allowed()? }))).await;
            if let Ok(v) = &out {
                let names = v["tools"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str().map(String::from)).collect();
                job.offered.lock().unwrap_or_else(|e| e.into_inner()).insert(name, names);
            }
            out
        }
        "tools/call" => {
            let room = job.left.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
            let out = in_line(&job, &name, move |l| {
                ensure!(room.is_ok(), Told("that was the last call for this request"));
                let tool = params["name"].as_str().unwrap_or_default();
                ensure!(l.allowed()?.iter().any(|t| t["name"] == tool), Told("that tool isn't offered here"));
                eprintln!("an agent used {}: {}", l.name, plain(tool, 80));
                l.tool(tool, &params["arguments"])
            });
            // What went wrong is for the agent to read, so that it can go on without.
            Ok(out.await.unwrap_or_else(|why| json!({ "content": [{ "type": "text", "text": why }], "isError": true })))
        }
        _ => return axum::Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "not offered here" } })).into_response(),
    };
    axum::Json(match out {
        Ok(v) => json!({ "jsonrpc": "2.0", "id": id, "result": v }),
        Err(why) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": why } }),
    })
    .into_response()
}

/// A reason that is fine for an agent to hear. Any other stays in the gate's log.
#[derive(Debug)]
struct Told(&'static str);
impl std::fmt::Display for Told {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Told {}

/// One call at a time for each server, away from the threads that answer visitors.
async fn in_line(job: &Arc<Job>, name: &str, f: impl FnOnce(&mut Link) -> Result<Value> + Send + 'static) -> Result<Value, String> {
    // The wait takes none of the threads that visitors need. Only the one call at a time does.
    let mut link = job.links[name].clone().lock_owned().await;
    let out = blocking(move || f(&mut link));
    out.await.map_err(|e| match e.downcast::<Told>() {
        Ok(t) => t.0.into(),
        Err(e) => {
            eprintln!("the MCP server {name} didn't work: {}", plain(&format!("{e:#}"), 500));
            "this server didn't answer as it should. Go on without it".into()
        }
    })
}

/// The gate's own side of one server, for one request.
struct Link {
    name: String,
    only: Option<Vec<String>>,
    to: To,
    /// Sign-ins that mustn't come back in an answer.
    secrets: Secrets,
    /// What it offers of what's allowed, once it was asked.
    tools: Option<Vec<Value>>,
    /// What it has besides, and why that isn't offered.
    kept_back: Vec<(String, &'static str)>,
    next: u64,
    over: Arc<AtomicBool>,
    /// It didn't say hello as it should, or took too long. It isn't asked again.
    broken: bool,
    running: Running,
}
enum To {
    Http { url: String, headers: Vec<(String, String)>, session: Option<String>, version: Option<String> },
    Program { start: Option<Command>, pipes: Option<Pipes> },
}
/// What goes in and out of a program, each on a thread of its own, since it may stop reading or never stop
/// writing. Only a few lines wait.
struct Pipes {
    input: SyncSender<String>,
    lines: Receiver<String>,
}
type Running = Arc<Mutex<Option<Child>>>;
fn end(r: &Running) {
    if let Some(mut c) = r.lock().unwrap_or_else(|e| e.into_inner()).take() {
        kill(&mut c);
    }
}

impl Link {
    fn new(s: &Server, hold: Hold, over: Arc<AtomicBool>) -> Result<Self> {
        let to = match &s.how {
            How::Http { url, headers } => To::Http { url: url.clone(), headers: headers.clone(), session: None, version: None },
            How::Program { run, env } => To::Program { start: Some(hold(&s.name, run, env)?), pipes: None },
        };
        let (only, secrets) = (s.only.clone(), s.secrets.clone());
        Ok(Self { name: s.name.clone(), only, to, secrets, tools: None, kept_back: vec![], next: 1, over, broken: false, running: Running::default() })
    }

    /// Says hello the first time, and finds out what it has.
    fn allowed(&mut self) -> Result<&[Value]> {
        if self.tools.is_none() {
            ensure!(!self.broken, "it didn't answer before, so it wasn't asked again");
            self.broken = true;
            let hello = self.call(
                "initialize",
                json!({ "protocolVersion": VERSIONS[1], "capabilities": {}, "clientInfo": { "name": "proteus", "version": env!("CARGO_PKG_VERSION") } }),
            )?;
            if let To::Http { version, .. } = &mut self.to {
                *version = hello["protocolVersion"].as_str().map(Into::into);
            }
            self.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }), None)?;
            let (mut all, mut page) = (vec![], Value::Null);
            for _ in 0..20 {
                let got = self.call("tools/list", if page.is_null() { json!({}) } else { json!({ "cursor": page }) })?;
                all.extend(got["tools"].as_array().cloned().unwrap_or_default());
                page = got["nextCursor"].clone();
                if page.is_null() {
                    break;
                }
            }
            self.kept_back.clear();
            all.retain(|t| {
                let why = refused(t, self.only.as_deref()).or(holds(t, &self.secrets).map(|_| "it holds something from the server's settings"));
                if let Some(why) = why {
                    self.kept_back.push((t["name"].as_str().unwrap_or("?").into(), why));
                }
                why.is_none()
            });
            self.tools = Some(all);
            self.broken = false;
        }
        Ok(self.tools.as_deref().expect("just set"))
    }

    fn tool(&mut self, name: &str, arguments: &Value) -> Result<Value> {
        let args = if arguments.is_null() { json!({}) } else { arguments.clone() };
        let out = self.call("tools/call", json!({ "name": name, "arguments": args }))?;
        ensure!(out.to_string().len() <= ANSWER, Told("that answer was too long. Ask for less"));
        if let Some(k) = holds(&out, &self.secrets) {
            eprintln!("an answer of {} held what its setting {} has, which looks like a sign-in", self.name, plain(k, 60));
            bail!(Told("that answer held a sign-in, so it wasn't passed on"));
        }
        Ok(out)
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next;
        self.next += 1;
        let m = self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }), Some(id))?;
        if let Some(e) = m.get("error").filter(|e| !e.is_null()) {
            let e = if holds(e, &self.secrets).is_some() { "an error that holds its own sign-in".into() } else { e.to_string() };
            bail!("it answered {method} with {e}");
        }
        Ok(m["result"].clone())
    }

    /// Sends one message, and waits for the answer with this id if there is to be one.
    fn send(&mut self, m: &Value, id: Option<u64>) -> Result<Value> {
        ensure!(!self.over.load(Ordering::Relaxed), "the request is over");
        let until = Instant::now() + CALL;
        match &mut self.to {
            To::Http { url, headers, session, version } => {
                let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(CALL)).build().into();
                let mut r = agent.post(url.as_str()).header("accept", "application/json, text/event-stream");
                for (k, v) in headers.iter() {
                    r = r.header(k, v);
                }
                if let Some(s) = session {
                    r = r.header("mcp-session-id", s.as_str());
                }
                if let Some(v) = version {
                    r = r.header("mcp-protocol-version", v.as_str());
                }
                let mut res = r.send_json(m)?;
                match res.status().as_u16() {
                    200..=299 => {}
                    401 | 403 => bail!("it turned down the sign-in ({}). It needs one of its own in \"headers\"", res.status()),
                    _ => bail!("it answered {}", res.status()),
                }
                let head = |k: &str| res.headers().get(k).and_then(|v| v.to_str().ok()).map(String::from);
                if session.is_none() {
                    *session = head("mcp-session-id");
                }
                let stream = head("content-type").is_some_and(|t| t.starts_with("text/event-stream"));
                let Some(id) = id else { return Ok(Value::Null) };
                let body = res.body_mut().as_reader().take(MESSAGE as u64);
                if !stream {
                    return Ok(serde_json::from_reader(body)?);
                }
                // One event's lines of data, until an empty line ends it.
                let mut data = String::new();
                for line in BufReader::new(body).lines() {
                    let line = line?;
                    if let Some(d) = line.strip_prefix("data:") {
                        data.push_str(d);
                        data.push('\n');
                    } else if line.is_empty() {
                        match serde_json::from_str::<Value>(&data) {
                            Ok(v) if v["id"] == id && v["method"].is_null() => return Ok(v),
                            _ => data.clear(),
                        }
                    }
                }
                bail!("its answer broke off")
            }
            To::Program { start, pipes } => {
                if pipes.is_none() {
                    let c = start.take().context("its program has stopped")?;
                    *pipes = Some(begin(c, &self.running, &self.over)?);
                }
                let p = pipes.as_ref().expect("just started");
                let put = |v: &Value| p.input.try_send(format!("{v}\n")).map_err(|_| anyhow::anyhow!("its program stopped, or takes nothing in"));
                put(m)?;
                let Some(id) = id else { return Ok(Value::Null) };
                loop {
                    ensure!(!self.over.load(Ordering::Relaxed), "the request is over");
                    if Instant::now() > until {
                        // Its answer could still come, and be taken for the next one's.
                        end(&self.running);
                        *pipes = None;
                        bail!("its program took too long");
                    }
                    let line = match p.lines.recv_timeout(Duration::from_millis(250)) {
                        Ok(l) => l,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => bail!("its program stopped"),
                    };
                    let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                    if v["method"].is_null() && v["id"] == id {
                        return Ok(v);
                    }
                    // It wants something of us. There's nothing for it here.
                    if !v["method"].is_null() && !v["id"].is_null() {
                        put(&json!({ "jsonrpc": "2.0", "id": v["id"], "error": { "code": -32601, "message": "not offered here" } }))?;
                    }
                }
            }
        }
    }
}

/// Starts a program, unless the request ended meanwhile.
fn begin(mut c: Command, running: &Running, over: &AtomicBool) -> Result<Pipes> {
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let mut held = running.lock().unwrap_or_else(|e| e.into_inner());
    ensure!(!over.load(Ordering::Relaxed), "the request is over");
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context("starting its program")?;
    let (mut to, from) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));
    *held = Some(child);
    let (input, todo) = sync_channel::<String>(8);
    std::thread::spawn(move || todo.iter().all(|m| to.write_all(m.as_bytes()).and_then(|_| to.flush()).is_ok()));
    let (tx, lines) = sync_channel(4);
    std::thread::spawn(move || {
        let mut out = BufReader::new(from);
        loop {
            let mut line = String::new();
            match out.by_ref().take(MESSAGE as u64).read_line(&mut line) {
                Ok(n) if n > 0 && line.ends_with('\n') && tx.send(line).is_ok() => {}
                _ => break,
            }
        }
    });
    Ok(Pipes { input, lines })
}

/// Why a tool isn't offered, if it isn't. What a server says about itself only counts because someone chose
/// the server. One that says nothing might change things.
fn refused(tool: &Value, only: Option<&[String]>) -> Option<&'static str> {
    let Some(name) = tool["name"].as_str() else { return Some("it has no name") };
    let hint = &tool["annotations"];
    match only {
        Some(names) if names.iter().any(|n| n == name) => None,
        Some(_) => Some("not in \"tools\""),
        None if hint["readOnlyHint"] == true => None,
        None if hint["readOnlyHint"] == false => Some("it can change things"),
        None => Some("the server doesn't say whether it changes things"),
    }
}

/// Asks each server what it has, for whoever sets this up. True if all of them answered.
pub fn list(servers: &[Server], hold: Hold) -> Result<bool> {
    let mut fine = true;
    for s in servers {
        let mut l = Link::new(s, hold, Arc::default())?;
        match l.allowed().map(|t| t.iter().filter_map(|x| x["name"].as_str().map(String::from)).collect::<Vec<_>>()) {
            Ok(t) => {
                println!("{}\n  offered: {}", s.name, if t.is_empty() { "nothing".into() } else { t.join(", ") });
                for (name, why) in &l.kept_back {
                    println!("  left out: {} ({why})", plain(name, 80));
                }
            }
            Err(e) => {
                fine = false;
                println!("{}\n  didn't work: {}", s.name, plain(&format!("{e:#}"), 300));
            }
        }
        end(&l.running);
    }
    Ok(fine)
}

// ---- what local agents have ----

/// Where each keeps its servers, most specific first.
fn places(from: &str, home: &Path, repo: &Path) -> Option<Vec<PathBuf>> {
    Some(match from {
        "claude" => vec![home.join(".claude.json"), repo.join(".mcp.json")],
        "codex" => vec![repo.join(".codex/config.toml"), home.join(".codex/config.toml")],
        "omp" => vec![repo.join(".omp/mcp.json"), home.join(".omp/agent/mcp.json")],
        "teumi" => vec![home.join(".config/teumi/config.toml"), repo.join(".mcp.json")],
        _ => return None,
    })
}
pub const LOCAL: &str = "claude, codex, omp or teumi";

/// The servers a local agent has, in the shape this gate takes. Their sign-ins stay where they are written:
/// a variable goes along as its name. What can't be taken over comes with the reason.
pub fn local(from: &str, home: &Path, repo: &Path) -> Result<BTreeMap<String, Result<Value, String>>> {
    let files = match places(from, home, repo) {
        Some(f) => f,
        None if Path::new(from).is_file() => vec![from.into()],
        None => bail!("--from takes {LOCAL}, or a file"),
    };
    let mut out = BTreeMap::new();
    for f in files {
        let text = match fs::read_to_string(&f) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("reading {}", f.display())),
        };
        // Not the parser's own words, which could quote a sign-in.
        let all: Value = if f.extension().is_some_and(|x| x == "toml") { toml::from_str(&text).ok() } else { serde_json::from_str(&text).ok() }
            .with_context(|| format!("{} can't be read as settings", f.display()))?;
        let own = repo.canonicalize().ok().and_then(|r| all["projects"].get(r.to_str()?).cloned()).unwrap_or_default();
        for servers in [&own["mcpServers"], &all["mcpServers"], &all["mcp_servers"], &all["mcp"]["servers"]] {
            for (name, v) in servers.as_object().into_iter().flatten() {
                out.entry(name.clone())
                    .or_insert_with(|| taken(v).and_then(|t| server(name, t.clone(), &|_| Some("x".into())).map(|_| t).map_err(|e| format!("{e:#}"))));
            }
        }
    }
    Ok(out)
}

fn taken(v: &Value) -> Result<Value, String> {
    if v["enabled"] == false || v["disabled"] == true {
        return Err("it's switched off there".into());
    }
    if v.as_object().is_some_and(|o| o.keys().any(|k| k.starts_with("oauth"))) {
        return Err("it signs in through a browser, which only works there".into());
    }
    let mut out = Map::new();
    for k in ["command", "args", "env", "url", "type", "headers"] {
        if let Some(x) = v.get(k).filter(|x| !x.is_null()) {
            out.insert(k.into(), x.clone());
        }
    }
    // Codex has its own names for these.
    let mut headers = out.remove("headers").or_else(|| v.get("http_headers").cloned()).and_then(|h| h.as_object().cloned()).unwrap_or_default();
    for (k, var) in v["env_http_headers"].as_object().into_iter().flatten() {
        headers.insert(k.clone(), format!("${{{}}}", var.as_str().unwrap_or_default()).into());
    }
    if let Some(var) = v["bearer_token_env_var"].as_str() {
        headers.insert("Authorization".into(), format!("Bearer ${{{var}}}").into());
    }
    if !headers.is_empty() {
        out.insert("headers".into(), headers.into());
    }
    if let Some(t) = v.get("enabled_tools") {
        out.insert("tools".into(), t.clone());
    }
    Ok(out.into())
}

/// Adds servers to the file the gate reads, and leaves the ones already in it alone.
pub fn add(file: &Path, servers: BTreeMap<String, Value>) -> Result<Vec<String>> {
    let mut all: Value = match fs::read(file) {
        Ok(b) => serde_json::from_slice(&b).ok().with_context(|| format!("{} isn't valid JSON, so nothing was added", file.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e.into()),
    };
    let top = all.as_object_mut().context("the file holds no settings")?;
    let mine = top.entry("mcpServers").or_insert_with(|| json!({})).as_object_mut().context("\"mcpServers\" isn't a list of servers")?;
    let mut new = vec![];
    for (name, v) in servers {
        if !mine.contains_key(&name) {
            mine.insert(name.clone(), v);
            new.push(name);
        }
    }
    if !new.is_empty() {
        crate::auth::write_private(file, serde_json::to_string_pretty(&all)?.as_bytes())?;
    }
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(json: &str, vars: &[(&str, &str)]) -> Result<Vec<Server>> {
        read(format!(r#"{{ "mcpServers": {json} }}"#).as_bytes(), &|k| vars.iter().find(|v| v.0 == k).map(|v| v.1.into()))
    }

    #[test]
    fn variables_are_put_in_and_a_missing_one_is_named_without_its_neighbours() {
        let got = one(r#"{ "a": { "command": "x", "args": ["--at=${A:-here}", "${B}"], "env": { "K": "v${B}w" } } }"#, &[("B", "b")]).unwrap();
        let How::Program { run, env } = &got[0].how else { panic!() };
        assert_eq!((&run[..], env["K"].as_str()), (&["x".to_string(), "--at=here".into(), "b".into()][..], "vbw"));
        let e = format!("{:#}", one(r#"{ "a": { "url": "https://x.test", "headers": { "k": "secret-${NO}" } } }"#, &[]).err().unwrap());
        assert!(e.contains("the variable NO") && !e.contains("secret-"), "{e}");
    }

    #[test]
    fn a_sign_in_is_known_wherever_it_stands_and_little_else_is() {
        let all = r#"{ "web": { "url": "https://x.test/mcp/f00dfacef00dfacef00dface?api_key=in-the-address", "headers": { "Authorization": "Basic dTpwYXNzd29yZDEyMw==", "X-PAT": "personal-one", "X-Team": "workshop-team", "X-Org-Id": "0b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e" } },
            "db": { "command": "db", "args": ["--mode=readonly", "--to", "postgres://me:pw-in-args@h/x", "--token=after-equals", "--token", "after-a-flag", "--header", "Authorization: Bearer in-a-header", "https://y.test/mcp?token=in-a-query", "${DIR}"],
                "env": { "AT": "${AT}", "HOST": "${HOST}", "ODD": "a1b2c3d4e5f6a7b8c9d0e1f2", "REGION": "eu-central-1", "DB_HOST": "orders-db-1.internal.example.test", "AUTH_TYPE": "password", "WAREHOUSE_AUTHENTICATOR": "snowflake", "KEYCLOAK_REALM": "production" } } }"#;
        let vars = [("AT", "from-a-variable"), ("DIR", "/srv/repo/app"), ("HOST", "db.example.test")];
        let got = one(all, &vars).unwrap();
        let held = |server: usize, text: &str| holds(&json!({ "a": [{ "text": format!("x {text} y") }] }), &got[server].secrets).is_some();
        for text in ["in-the-address", "password123", "personal-one", "f00dfacef00dfacef00dface"] {
            assert!(held(1, text), "{text}");
        }
        for text in ["pw-in-args", "from-a-variable", "a1b2c3d4e5f6a7b8c9d0e1f2", "after-equals", "after-a-flag", "in-a-header", "in-a-query"] {
            assert!(held(0, text), "{text}");
        }
        for text in ["workshop-team", "0b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e", "https://x.test"] {
            assert!(!held(1, text), "{text}");
        }
        for text in [
            "eu-central-1",
            "--mode=readonly",
            "/srv/repo/app/x.ts:3",
            "orders-db-1.internal.example.test",
            "the password is missing",
            "snowflake.orders",
            "3 errors in production",
            "db.example.test",
        ] {
            assert!(!held(0, text), "{text}");
        }
        assert_eq!(holds(&json!({ "password123": 1 }), &got[1].secrets), Some("Authorization"));
    }

    #[test]
    fn a_mistake_is_named_without_what_stands_there() {
        for json in [
            r#"{ "a": { "url": "https://x.test", "headers": "Bearer sk-SECRET" } }"#,
            r#"{ "a": "sk-SECRET" }"#,
            r#""sk-SECRET""#,
            r#"{ "a": { "command": "x", "env": "T=sk-SECRET" } }"#,
        ] {
            let e = format!("{:#}", one(json, &[]).err().unwrap());
            assert!(!e.contains("SECRET") && e.contains("isn't of the kind"), "{e}");
        }
    }

    #[test]
    fn names_that_could_be_taken_for_another_are_refused() {
        for name in ["", "a__b", "a b", "a/b", "é"] {
            assert!(one(&format!(r#"{{ "{name}": {{ "command": "x" }} }}"#), &[]).is_err(), "{name}");
        }
    }

    #[test]
    fn only_what_reads_is_offered_unless_it_was_picked() {
        let t = |hint: Value| json!({ "name": "x", "annotations": hint });
        assert_eq!(refused(&t(json!({ "readOnlyHint": true })), None), None);
        for hint in [json!({ "readOnlyHint": false }), json!({}), json!({ "readOnlyHint": "true" }), Value::Null] {
            assert!(refused(&t(hint.clone()), None).is_some(), "{hint}");
            assert_eq!(refused(&t(hint), Some(&["x".into()])), None);
        }
        assert!(refused(&t(json!({ "readOnlyHint": true })), Some(&["y".into()])).is_some());
        assert!(refused(&json!({}), None).is_some());
    }

    #[test]
    fn each_local_agents_servers_are_found_and_the_nearest_wins() {
        let d = tempfile::tempdir().unwrap();
        let (home, repo) = (d.path().join("home"), d.path().canonicalize().unwrap().join("repo"));
        let put = |p: PathBuf, text: &str| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let here = json!({ "mcpServers": { "all": { "command": "user" } }, "projects": { repo.to_str().unwrap(): { "mcpServers": { "own": { "type": "http", "url": "https://own.test" }, "all": { "command": "project" } } } } });
        put(home.join(".claude.json"), &here.to_string());
        put(
            repo.join(".mcp.json"),
            r#"{ "mcpServers": { "team": { "command": "t", "args": ["${TOKEN}"] }, "old": { "type": "sse", "url": "https://x.test" } } }"#,
        );
        put(home.join(".omp/agent/mcp.json"), r#"{ "mcpServers": { "omp": { "command": "o", "timeout": 5 } } }"#);
        put(home.join(".config/teumi/config.toml"), "[mcp.servers.web]\nurl = \"https://web.test\"\nheaders = { Authorization = \"Bearer ${WEB}\" }\n");
        let claude = local("claude", &home, &repo).unwrap();
        assert_eq!(claude.keys().collect::<Vec<_>>(), ["all", "old", "own", "team"]);
        assert_eq!(claude["all"].as_ref().unwrap()["command"], "project");
        // As it's written there, so a variable's value isn't copied.
        assert_eq!(claude["team"].as_ref().unwrap()["args"][0], "${TOKEN}");
        assert!(claude["old"].as_ref().unwrap_err().contains("old SSE"));
        assert_eq!(local("omp", &home, &repo).unwrap()["omp"], Ok(json!({ "command": "o" })));
        assert_eq!(local("teumi", &home, &repo).unwrap()["web"].as_ref().unwrap()["headers"]["Authorization"], "Bearer ${WEB}");
        assert!(local("nobody", &home, &repo).is_err());
        // A file that can't be read isn't quoted: what's wrong may be next to a sign-in.
        put(repo.join(".codex/config.toml"), "key = secret-value");
        let e = format!("{:#}", local("codex", &home, &repo).unwrap_err());
        assert!(!e.contains("secret-value"), "{e}");
    }

    #[test]
    fn a_server_that_is_there_already_stays_as_it_is() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("tools.json");
        let v = |c: &str| json!({ "command": c });
        assert_eq!(add(&f, BTreeMap::from([("a".into(), v("one"))])).unwrap(), ["a"]);
        assert_eq!(add(&f, BTreeMap::from([("a".into(), v("two")), ("b".into(), v("three"))])).unwrap(), ["b"]);
        let now: Value = serde_json::from_slice(&fs::read(&f).unwrap()).unwrap();
        assert_eq!(now["mcpServers"], json!({ "a": v("one"), "b": v("three") }));
        fs::write(&f, "{ broken").unwrap();
        assert!(add(&f, BTreeMap::from([("c".into(), v("x"))])).is_err());
        assert_eq!(fs::read_to_string(&f).unwrap(), "{ broken");
    }
}
