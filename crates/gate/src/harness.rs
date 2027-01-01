//! The coding agents people can ask. Each speaks the Agent Client Protocol, so one is a way to start it and
//! nothing else here knows which it is. Some are known by name. Anyone can add their own.

use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use serde::Deserialize;

/// What's needed to start one that is known by name.
pub struct Known {
    pub id: &'static str,
    pub name: &'static str,
    /// The first of these that is on the machine is used.
    start: &'static [&'static [&'static str]],
    env: &'static [(&'static str, &'static str)],
    pub install: &'static str,
    /// Signs one person in, run with `proteus-gate as`.
    pub sign_in: &'static str,
}

/// A new one, or a changed way to start one, is a row here.
pub const KNOWN: &[Known] = &[
    Known { id: "teumi", name: "Teumi", start: &[&["teumi", "acp"]], env: &[], install: "see https://github.com/howlerops/teumi", sign_in: "teumi auth login" },
    Known {
        id: "claude",
        name: "Claude Code",
        start: &[&["claude-agent-acp"]],
        // Its home folder is all it may write to, so it can't renew itself anyway.
        env: &[("DISABLE_AUTOUPDATER", "1"), ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")],
        install: "npm install -g @agentclientprotocol/claude-agent-acp",
        sign_in: "claude-agent-acp --cli auth login",
    },
    Known {
        id: "codex",
        name: "Codex",
        start: &[&["codex-acp"]],
        env: &[],
        install: "npm install -g @zed-industries/codex-acp @openai/codex",
        sign_in: "codex login --device-auth",
    },
    Known {
        id: "omp",
        name: "oh-my-pi",
        start: &[&["omp", "acp"]],
        env: &[],
        install: "npm install -g @oh-my-pi/pi-coding-agent, which needs Bun",
        sign_in: "omp login",
    },
];

/// One line of `harnesses` in the ask file: a name from the table, or one of their own.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Choice {
    Known(String),
    Own(Own),
}
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Own {
    /// For the list on disk and for the page. Never changes.
    pub id: String,
    /// What people see.
    #[serde(default)]
    pub name: String,
    /// Starts it, speaking the protocol over its input and output. One that is known can go without.
    #[serde(default)]
    pub command: Vec<String>,
    /// More variables, for this one alone.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// More folders it may read.
    #[serde(default)]
    pub read: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Harness {
    pub id: String,
    pub name: String,
    pub run: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub read: Vec<PathBuf>,
}

impl Harness {
    /// The one command an ask file could name before there were harnesses.
    pub fn plain(run: Vec<String>) -> Self {
        Self { id: "agent".into(), name: "AI agent".into(), run, env: BTreeMap::new(), read: vec![] }
    }
}

/// The harnesses of an ask file, in its order. Says what to install if one isn't there.
pub fn all(choices: &[Choice], path: &str) -> Result<Vec<Harness>> {
    let mut out: Vec<Harness> = vec![];
    for c in choices {
        let own = match c {
            Choice::Known(id) => Own { id: id.clone(), name: String::new(), command: vec![], env: BTreeMap::new(), read: vec![] },
            Choice::Own(o) => o.clone(),
        };
        ensure!(
            !own.id.is_empty() && own.id.len() <= 32 && own.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "the harness id {:?} isn't one: use small letters, digits and hyphens",
            own.id
        );
        ensure!(!out.iter().any(|h| h.id == own.id), "the harness {} is in the list twice", own.id);
        out.push(one(own, path)?);
    }
    Ok(out)
}

fn one(own: Own, path: &str) -> Result<Harness> {
    let known = KNOWN.iter().find(|k| k.id == own.id);
    let mut h = Harness { name: own.name, env: BTreeMap::new(), read: own.read, run: own.command, id: own.id };
    if let Some(k) = known {
        h.env.extend(k.env.iter().map(|(n, v)| (n.to_string(), v.to_string())));
        if h.name.is_empty() {
            h.name = k.name.into();
        }
        if h.run.is_empty() {
            let found = k.start.iter().find_map(|s| Some((find(s[0], path)?, &s[1..])));
            let Some((program, args)) = found else {
                anyhow::bail!("{} isn't on this machine: there's no {} on the PATH. To install it: {}", k.name, k.start[0][0], k.install)
            };
            h.read.extend(needs(&program, path));
            h.run = [program.to_string_lossy().into_owned()].into_iter().chain(args.iter().map(|a| a.to_string())).collect();
        }
    }
    ensure!(!h.run.is_empty(), "the harness {} isn't one that is known by name ({}), so it needs a \"command\"", h.id, names());
    if h.name.is_empty() {
        h.name.clone_from(&h.id);
    }
    h.name = proteus_core::plain(&h.name, 40);
    h.env.extend(own.env);
    Ok(h)
}

pub fn names() -> String {
    KNOWN.iter().map(|k| k.id).collect::<Vec<_>>().join(", ")
}

/// Where a program is on the PATH, as the shell would find it.
pub fn find(name: &str, path: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(path)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

impl Known {
    pub fn found(&self, path: &str) -> Option<PathBuf> {
        self.start.iter().find_map(|s| find(s[0], path))
    }
}

/// What a program needs to be read to start at all, wherever it was installed: itself, the packages next to
/// it, and what runs it if it's a script.
pub fn needs(program: &Path, path: &str) -> Vec<PathBuf> {
    let Ok(real) = program.canonicalize() else { return vec![] };
    let packages = real.ancestors().filter(|a| a.file_name().is_some_and(|n| n == "node_modules")).last();
    let mut out = vec![program.to_path_buf(), packages.unwrap_or(&real).to_path_buf()];
    let mut start = [0; 128];
    let n = fs::File::open(&real).and_then(|mut f| f.read(&mut start)).unwrap_or(0);
    let line = String::from_utf8_lossy(&start[..n]);
    if let Some(line) = line.lines().next().and_then(|l| l.strip_prefix("#!"))
        && let Some(by) = line.split_whitespace().find(|w| !w.ends_with("/env") && !w.starts_with('-'))
        && let Some(by) = if by.starts_with('/') { Some(by.into()) } else { find(by, path) }
    {
        out.extend(by.canonicalize());
        out.push(by);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    fn read(json: &str, path: &str) -> Result<Vec<Harness>> {
        all(&serde_json::from_str::<Vec<Choice>>(json).unwrap(), path)
    }

    #[test]
    fn known_ones_go_by_name_and_say_what_is_missing() {
        let d = tempfile::tempdir().unwrap();
        let put = |p: &str, text: &str| {
            let p = d.path().join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, text).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        };
        put("lib/node_modules/@zed-industries/codex-acp/bin/codex-acp.js", "#!/usr/bin/env -S runner --flag\n");
        put("other/runner", "");
        fs::create_dir(d.path().join("bin")).unwrap();
        symlink(d.path().join("lib/node_modules/@zed-industries/codex-acp/bin/codex-acp.js"), d.path().join("bin/codex-acp")).unwrap();
        let path = format!("relative:{0}/bin:{0}/other", d.path().display());
        let got = read(r#"["codex", { "id": "mine", "name": "My own", "command": ["mine", "--acp"], "env": { "A": "b" } }]"#, &path).unwrap();
        assert_eq!(got[0].name, "Codex");
        assert_eq!(got[0].run, [d.path().join("bin/codex-acp").to_str().unwrap()]);
        let real = d.path().canonicalize().unwrap();
        assert!(got[0].read.contains(&real.join("lib/node_modules")), "{:?}", got[0].read);
        assert!(got[0].read.contains(&real.join("other/runner")), "{:?}", got[0].read);
        assert_eq!((got[1].name.as_str(), &got[1].run[..], got[1].env["A"].as_str()), ("My own", &["mine".to_string(), "--acp".into()][..], "b"));
        let no = read(r#"["claude"]"#, &path).unwrap_err().to_string();
        assert!(no.contains("npm install -g @agentclientprotocol/claude-agent-acp"), "{no}");
    }

    #[test]
    fn a_known_one_can_be_started_another_way() {
        let got = read(r#"[{ "id": "claude", "command": ["/opt/x"], "env": { "DISABLE_AUTOUPDATER": "0" } }]"#, "").unwrap();
        assert_eq!((got[0].name.as_str(), &got[0].run[..]), ("Claude Code", &["/opt/x".to_string()][..]));
        assert_eq!(got[0].env["DISABLE_AUTOUPDATER"], "0");
        assert_eq!(got[0].env["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"], "1");
    }

    #[test]
    fn mistakes_are_named() {
        for (json, why) in [
            (r#"["gpt"]"#, "needs a \"command\""),
            (r#"[{ "id": "a", "command": ["x"] }, { "id": "a", "command": ["y"] }]"#, "twice"),
            (r#"[{ "id": "A b", "command": ["x"] }]"#, "small letters"),
        ] {
            let e = read(json, "").unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
        }
    }
}
