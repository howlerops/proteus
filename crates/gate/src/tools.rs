//! What an agent may look things up with, beside the files in its folder: MCP servers that whoever runs the
//! gate picked. The agent never gets a server's address, sign-in or program. It asks the gate, which passes on
//! calls to the tools that are allowed and no others. So it doesn't matter what the agent is talked into.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, channel},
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
}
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
    let f: File = serde_json::from_slice(text)?;
    f.servers.into_iter().map(|(name, v)| server(&name, v, env).with_context(|| format!("the MCP server {name:?}"))).collect()
}

fn server(name: &str, v: Value, env: &dyn Fn(&str) -> Option<String>) -> Result<Server> {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    ensure!(!name.is_empty() && name.len() <= 32 && name.chars().all(fine) && !name.contains("__"), "its name needs to be letters, digits and hyphens");
    let e: Entry = serde_json::from_value(v)?;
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
    Ok(Server { name: name.into(), how, only: e.tools })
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
    links: HashMap<String, Mutex<Link>>,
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
    /// Whether this is what a harness calls one of the allowed tools when it asks for permission.
    pub fn names(&self, title: &str) -> bool {
        let t = title.strip_prefix("Tool: ").or_else(|| title.strip_prefix("mcp__")).unwrap_or(title);
        self.job.offered.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(server, tools)| {
            let Some(rest) = t.strip_prefix(server.as_str()) else { return false };
            let Some(rest) = ["__", "/", " ", ".", ": "].iter().find_map(|s| rest.strip_prefix(s)) else { return false };
            let tool = rest.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("");
            tools.iter().any(|t| t == tool)
        })
    }
}
impl Drop for Pass<'_> {
    fn drop(&mut self) {
        self.tools.passes.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
        self.job.over.store(true, Ordering::Relaxed);
        // A call may still be waiting for a server, and the request needn't.
        let job = self.job.clone();
        std::thread::spawn(move || job.links.values().for_each(|l| l.lock().unwrap_or_else(|e| e.into_inner()).end()));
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
        let links = self.servers.iter().map(|s| Ok((s.name.clone(), Mutex::new(Link::new(s, hold, over.clone())?)))).collect::<Result<_>>()?;
        let (key, job) = (random(), Arc::new(Job { links, offered: Mutex::default(), left: AtomicUsize::new(CALLS), over }));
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
            let counted = job.clone();
            let out = in_line(&job, &name, move |l| {
                let tool = params["name"].as_str().unwrap_or_default();
                ensure!(l.allowed()?.iter().any(|t| t["name"] == tool), Told("that tool isn't offered here"));
                let room = counted.left.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
                ensure!(room.is_ok(), Told("that was the last call for this request"));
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
    let (job, n) = (job.clone(), name.to_string());
    let out = blocking(move || f(&mut job.links[&n].lock().unwrap_or_else(|e| e.into_inner())));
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
    secrets: Vec<String>,
    /// What it offers of what's allowed, once it was asked.
    tools: Option<Vec<Value>>,
    /// What it has besides, and why that isn't offered.
    kept_back: Vec<(String, &'static str)>,
    next: u64,
    over: Arc<AtomicBool>,
}
enum To {
    Http { url: String, headers: Vec<(String, String)>, session: Option<String>, version: Option<String> },
    Program { start: Option<Command>, run: Option<Running> },
}
struct Running {
    child: Child,
    input: ChildStdin,
    lines: Receiver<String>,
}

impl Link {
    fn new(s: &Server, hold: Hold, over: Arc<AtomicBool>) -> Result<Self> {
        let secret = |k: &str| ["key", "token", "secret", "pass", "auth", "cookie"].iter().any(|x| k.to_lowercase().contains(x));
        let of = |all: &mut dyn Iterator<Item = (&String, &String)>| -> Vec<String> {
            all.filter(|(k, _)| secret(k)).map(|(_, v)| v.rsplit(' ').next().unwrap_or(v).to_string()).filter(|v| v.len() >= 8).collect()
        };
        let (to, secrets) = match &s.how {
            How::Http { url, headers } => {
                let secrets = of(&mut headers.iter().map(|(k, v)| (k, v)));
                (To::Http { url: url.clone(), headers: headers.clone(), session: None, version: None }, secrets)
            }
            How::Program { run, env } => (To::Program { start: Some(hold(&s.name, run, env)?), run: None }, of(&mut env.iter())),
        };
        Ok(Self { name: s.name.clone(), only: s.only.clone(), to, secrets, tools: None, kept_back: vec![], next: 1, over })
    }

    fn end(&mut self) {
        self.over.store(true, Ordering::Relaxed);
        if let To::Program { run, start } = &mut self.to {
            *start = None;
            if let Some(mut r) = run.take() {
                kill(&mut r.child);
            }
        }
    }

    /// Says hello the first time, and finds out what it has.
    fn allowed(&mut self) -> Result<&[Value]> {
        if self.tools.is_none() {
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
                let why = refused(t, self.only.as_deref());
                if let Some(why) = why {
                    self.kept_back.push((t["name"].as_str().unwrap_or("?").into(), why));
                }
                why.is_none()
            });
            self.tools = Some(all);
        }
        Ok(self.tools.as_deref().expect("just set"))
    }

    fn tool(&mut self, name: &str, arguments: &Value) -> Result<Value> {
        let args = if arguments.is_null() { json!({}) } else { arguments.clone() };
        let out = self.call("tools/call", json!({ "name": name, "arguments": args }))?;
        let text = out.to_string();
        ensure!(text.len() <= ANSWER, Told("that answer was too long. Ask for less"));
        ensure!(!self.secrets.iter().any(|s| text.contains(s.as_str())), Told("that answer held a sign-in, so it wasn't passed on"));
        Ok(out)
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next;
        self.next += 1;
        let m = self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }), Some(id))?;
        if let Some(e) = m.get("error").filter(|e| !e.is_null()) {
            let e = e.to_string();
            bail!("it answered {method} with {}", if self.secrets.iter().any(|s| e.contains(s.as_str())) { "an error that holds its own sign-in" } else { &e });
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
            To::Program { start, run } => {
                if run.is_none() {
                    let mut c = start.take().context("its program has stopped")?;
                    std::os::unix::process::CommandExt::process_group(&mut c, 0);
                    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context("starting its program")?;
                    let (input, out) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));
                    let (tx, lines) = channel();
                    std::thread::spawn(move || {
                        let mut out = BufReader::new(out);
                        loop {
                            let mut line = String::new();
                            match out.by_ref().take(MESSAGE as u64).read_line(&mut line) {
                                Ok(n) if n > 0 && line.ends_with('\n') && tx.send(line).is_ok() => {}
                                _ => break,
                            }
                        }
                    });
                    *run = Some(Running { child, input, lines });
                }
                let r = run.as_mut().expect("just started");
                writeln!(r.input, "{m}")?;
                r.input.flush()?;
                let Some(id) = id else { return Ok(Value::Null) };
                loop {
                    ensure!(!self.over.load(Ordering::Relaxed), "the request is over");
                    ensure!(Instant::now() < until, "its program took too long");
                    let line = match r.lines.recv_timeout(Duration::from_millis(250)) {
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
                        writeln!(r.input, "{}", json!({ "jsonrpc": "2.0", "id": v["id"], "error": { "code": -32601, "message": "not offered here" } }))?;
                    }
                }
            }
        }
    }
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
        l.end();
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
