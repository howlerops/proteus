//! Talks to a coding agent over the Agent Client Protocol, version 1: JSON-RPC, one message a line.
//! The agent only gets what it can do inside its own folder. It isn't offered our files or a terminal.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, channel},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use crate::{ask::BIG, send::Stop, tools::Pass};

const LINE: u64 = 4 * 1024 * 1024;
const SAID: usize = 4000;
const NO_START: &str = "Your AI agent didn't start, and may need signing in. Ask whoever looks after the site.";
pub const SIGN_IN: &str = "Your AI account needs signing in again. Ask whoever looks after the site.";

pub struct Agent<'a> {
    child: Child,
    input: ChildStdin,
    lines: Receiver<String>,
    next: u64,
    session: String,
    /// What each tool call is for, as the agent described it.
    kinds: HashMap<String, String>,
    said: String,
    until: Instant,
    stop: Arc<AtomicBool>,
    tools: Option<&'a Pass<'a>>,
    /// Whether it can use MCP servers over HTTP, and whether it was given any.
    pub http: bool,
    pub equipped: bool,
}

impl<'a> Agent<'a> {
    pub fn start(mut cmd: Command, dir: &Path, until: Instant, stop: Arc<AtomicBool>, tools: Option<&'a Pass<'a>>) -> Result<Self> {
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().context("starting the agent")?;
        let input = child.stdin.take().expect("piped");
        let mut out = BufReader::new(child.stdout.take().expect("piped"));
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            loop {
                let mut line = String::new();
                match out.by_ref().take(LINE).read_line(&mut line) {
                    Ok(n) if n > 0 && line.ends_with('\n') => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        });
        let mut a = Self {
            child,
            input,
            lines,
            next: 0,
            session: String::new(),
            kinds: HashMap::new(),
            said: String::new(),
            until,
            stop,
            tools,
            http: false,
            equipped: false,
        };
        let hello = a.call(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
                "clientInfo": { "name": "proteus", "version": env!("CARGO_PKG_VERSION") },
            }),
        )?;
        ensure!(hello["protocolVersion"] == 1, "the agent speaks a different version of the protocol");
        // Each asks the gate, over HTTP, which not every agent can do.
        a.http = hello["agentCapabilities"]["mcpCapabilities"]["http"] == true;
        a.equipped = tools.is_some() && a.http;
        if tools.is_some() && !a.equipped {
            eprintln!("this agent can't use MCP servers over HTTP, so it has to do without them");
        }
        let servers = tools.filter(|_| a.equipped).map(Pass::servers).unwrap_or_default();
        let servers: Vec<Value> = servers.into_iter().map(|(name, url)| json!({ "type": "http", "name": name, "url": url, "headers": [] })).collect();
        let new = a.call("session/new", json!({ "cwd": dir, "mcpServers": servers }))?;
        a.session = new["sessionId"].as_str().context("the agent gave no session")?.into();
        Ok(a)
    }

    /// One turn. Gives back what the agent said last.
    pub fn prompt(&mut self, text: &str) -> Result<String> {
        self.said.clear();
        let session = self.session.clone();
        let done = self.call("session/prompt", json!({ "sessionId": session, "prompt": [{ "type": "text", "text": text }] }))?;
        match done["stopReason"].as_str() {
            Some("end_turn") => Ok(self.said.trim().to_string()),
            Some("refusal") => bail!(Stop("The AI wouldn't do that one. Try asking another way.".into())),
            Some("max_tokens" | "max_turn_requests") => bail!(Stop(BIG.into()).because("the agent ran out of room")),
            other => bail!("the agent stopped with {other:?}"),
        }
    }

    fn write(&mut self, v: &Value) -> Result<()> {
        writeln!(self.input, "{v}")?;
        Ok(self.input.flush()?)
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next;
        self.next += 1;
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        loop {
            if self.stop.load(Ordering::Relaxed) {
                bail!(Stop("You stopped this one.".into()));
            }
            let left = self.until.saturating_duration_since(Instant::now());
            ensure!(!left.is_zero(), Stop(crate::ask::LATE.into()));
            let line = match self.lines.recv_timeout(left.min(Duration::from_millis(250))) {
                Ok(l) => l,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    let code = kill(&mut self.child);
                    ensure!(code != Some(crate::confine::TOO_MUCH), crate::ask::greedy());
                    // Some say that they need a sign-in by not starting.
                    ensure!(!self.session.is_empty(), Stop(NO_START.into()).because(format!("the agent stopped in the middle of {method}")));
                    bail!("the agent stopped in the middle of {method}")
                }
            };
            // Agents print the odd stray line. Only messages count.
            let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
            if let Some(name) = m["method"].as_str() {
                self.asked(name, &m)?;
            } else if m["id"] == id {
                if let Some(e) = m.get("error").filter(|e| !e.is_null()) {
                    // The protocol's own code for "sign in first".
                    ensure!(e["code"] != -32000, Stop(SIGN_IN.into()));
                    bail!("the agent answered {method} with {e}");
                }
                return Ok(m["result"].clone());
            }
        }
    }

    /// The agent wants something, or is saying how it's going.
    fn asked(&mut self, name: &str, m: &Value) -> Result<()> {
        let p = &m["params"];
        if name == "session/update" {
            let u = &p["update"];
            match u["sessionUpdate"].as_str() {
                Some("agent_message_chunk") => {
                    if let Some(t) = u["content"]["text"].as_str() {
                        self.said.push_str(t);
                        // Only the end matters, and only so much of it.
                        if self.said.len() > 2 * SAID {
                            let cut = self.said.ceil_char_boundary(self.said.len() - SAID);
                            self.said.drain(..cut);
                        }
                    }
                }
                Some("tool_call" | "tool_call_update") => {
                    // What came before a tool was thinking out loud. The last part is the answer.
                    self.said.clear();
                    if let (Some(id), Some(kind)) = (u["toolCallId"].as_str(), u["kind"].as_str()) {
                        self.kinds.insert(id.into(), kind.into());
                    }
                }
                _ => {}
            }
            return Ok(());
        }
        let Some(id) = m.get("id") else { return Ok(()) };
        let reply = if name == "session/request_permission" {
            let call = &p["toolCall"];
            let kind = call["kind"].as_str().or_else(|| self.kinds.get(call["toolCallId"].as_str()?).map(String::as_str));
            // Files in its own folder, and nothing that runs, fetches or changes its rules.
            // The tools it was given go through the gate, which decides again. Nothing else has their names.
            let given = matches!(kind, Some("other") | None) && self.tools.is_some_and(|t| call["title"].as_str().is_some_and(|n| t.names(n)));
            let ok = given || matches!(kind, Some("read" | "edit" | "delete" | "move" | "search" | "think"));
            let want = if ok { "allow_once" } else { "reject_once" };
            let pick = p["options"].as_array().into_iter().flatten().find(|o| o["kind"] == want).map(|o| o["optionId"].clone());
            let outcome = pick.map_or_else(|| json!({ "outcome": "cancelled" }), |o| json!({ "outcome": "selected", "optionId": o }));
            json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": outcome } })
        } else {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "not offered here" } })
        };
        self.write(&reply)
    }
}

impl Drop for Agent<'_> {
    fn drop(&mut self) {
        kill(&mut self.child);
    }
}

/// Ends a program and everything it started, and gives the code it ended with. What holds a confined
/// one hears the polite request, and clears up.
pub fn kill(child: &mut Child) -> Option<i32> {
    #[cfg(unix)]
    if let Some(p) = rustix::process::Pid::from_raw(child.id() as i32) {
        use rustix::process::{Signal, kill_process, kill_process_group};
        if let Ok(None) = child.try_wait() {
            let _ = kill_process(p, Signal::TERM);
        }
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(5) {
            if let Ok(Some(s)) = child.try_wait() {
                let _ = kill_process_group(p, Signal::KILL);
                return s.code();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = kill_process_group(p, Signal::KILL);
    }
    let _ = child.kill();
    child.wait().ok()?.code()
}
