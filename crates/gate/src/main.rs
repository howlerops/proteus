//! Serves the editor build to signed-in people, keeps their changes, and sends them for review.

mod acp;
mod ask;
mod auth;
mod confine;
mod http;
mod origin;
mod preview;
mod query;
mod repo;
mod send;
mod store;
mod trace;
mod view;

use std::{
    collections::{HashMap, HashSet},
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use proteus_core::{Build, Level, Policy};
use serde::Deserialize;

use crate::{
    ask::Asks,
    auth::Auth,
    http::Gate,
    preview::Previews,
    repo::{Repo, Snapshot},
    send::{Host, Target},
    store::Store,
};

#[derive(Parser)]
#[command(name = "proteus-gate", version, about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Serve the editor to signed-in people.
    Serve(Box<Serve>),
    /// Try the editor on this machine only. No sign-in, and nothing can be sent.
    Local(Box<Local>),
    /// Let someone edit, and print their sign-in link. It works once, for 15 minutes.
    Invite {
        #[arg(long)]
        data: PathBuf,
        #[arg(long)]
        gate_origin: String,
        email: String,
        #[arg(long)]
        name: String,
    },
    /// Stop someone editing, straight away.
    Remove {
        #[arg(long)]
        data: PathBuf,
        email: String,
    },
    /// Say who can edit.
    People {
        #[arg(long)]
        data: PathBuf,
    },
    /// Look for any sign of the editor in a folder that's about to go online. Fails if there is one.
    Trace { folder: PathBuf },
    /// Ask the live address for pages as an editor and then as a visitor, and fail if the visitor gets
    /// anything meant for the editor. Run it after every change to a CDN or front server.
    Probe {
        #[arg(long)]
        data: PathBuf,
        #[arg(long)]
        app_origin: String,
        /// Also try under this page, for a front server with rules of its own there.
        #[arg(long)]
        route: Vec<String>,
        /// Ask this server instead of looking the address up, such as one CDN location.
        #[arg(long)]
        through: Option<String>,
    },
    /// Make a build openable in the locked preview, and print its id. It lasts two hours.
    Preview {
        #[arg(long)]
        data: PathBuf,
        /// Who may open it.
        #[arg(long)]
        owner: String,
        dir: PathBuf,
    },
    /// Run a command as someone's agent would, in their own home folder. Use it once to sign their agent in.
    As {
        #[arg(long)]
        data: PathBuf,
        email: String,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Used by the gate itself.
    #[command(hide = true)]
    Confined {
        #[arg(long)]
        write: Vec<PathBuf>,
        #[arg(long)]
        read: Vec<PathBuf>,
        #[arg(long)]
        port: Vec<u16>,
        #[arg(long)]
        udp: bool,
        #[arg(long, default_value_t = 4096)]
        megabytes: u64,
        /// The second of the two programs this starts: the one that is held.
        #[arg(long)]
        held: bool,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Say what kind of change lies between two commits. Fails if it is more than words and styles.
    Check {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        base: String,
        head: String,
    },
}

#[derive(Args)]
struct Common {
    /// A clone of the repo. The gate only reads it and adds branches.
    #[arg(long)]
    repo: PathBuf,
    /// Folder of the editor build. Its manifest sits beside it.
    #[arg(long)]
    editor: PathBuf,
    /// The compiled overlay script.
    #[arg(long)]
    overlay: PathBuf,
    /// Where lists and keys are kept.
    #[arg(long)]
    data: PathBuf,
    /// Pass requests under a path to another server, as `/graphql=http://127.0.0.1:4401`.
    #[arg(long)]
    proxy: Vec<String>,
    /// Send this Content-Security-Policy with the app's pages.
    #[arg(long)]
    app_csp: Option<String>,
}

#[derive(Args)]
struct Serve {
    #[command(flatten)]
    common: Common,
    #[arg(long, default_value = "127.0.0.1:4400")]
    listen: SocketAddr,
    /// Folder of the normal build, for everyone who isn't editing.
    #[arg(long)]
    site: Option<PathBuf>,
    #[arg(long)]
    app_origin: String,
    /// The gate's own address. It must not share a site with the app.
    #[arg(long)]
    gate_origin: String,
    #[arg(long, default_value = "origin")]
    remote: String,
    #[arg(long, default_value = "main")]
    branch: String,
    /// `owner/name`, to open pull requests there.
    #[arg(long, requires = "github_token_file")]
    github: Option<String>,
    #[arg(long)]
    github_token_file: Option<PathBuf>,
    #[arg(long, default_value = "https://api.github.com")]
    github_api: String,
    /// Let people ask an AI agent for bigger changes, as this file sets out. Needs previews.
    #[arg(long)]
    ask: Option<PathBuf>,
    /// Address for locked previews. It must not share a site with the app or the gate.
    #[arg(long, requires_all = ["preview_api", "preview_token_file"])]
    preview_origin: Option<String>,
    /// The GraphQL endpoint previews read from.
    #[arg(long)]
    preview_api: Option<String>,
    /// A token for that endpoint. It is added here and never reaches the page.
    #[arg(long)]
    preview_token_file: Option<PathBuf>,
    /// Where the app asks for GraphQL.
    #[arg(long, default_value = "/graphql")]
    preview_path: String,
}

#[derive(Args)]
struct Local {
    #[command(flatten)]
    common: Common,
    #[arg(long, default_value_t = 4400)]
    port: u16,
}

#[derive(Deserialize)]
struct Manifest {
    version: u32,
    dirty: bool,
    #[serde(flatten)]
    build: Build,
}

fn main() -> ExitCode {
    match run(Cli::parse().cmd) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("proteus-gate: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cmd: Cmd) -> Result<ExitCode> {
    match cmd {
        Cmd::Serve(s) => serve(*s)?,
        Cmd::Local(l) => local(*l)?,
        Cmd::Invite { data, gate_origin, email, name } => {
            let auth = Auth::open(&data, "")?;
            auth.add_person(&email, &name)?;
            println!("{}/signin?token={}", gate_origin.trim_end_matches('/'), auth.invite(&email)?);
        }
        Cmd::Remove { data, email } => {
            let auth = Auth::existing(&data, "")?;
            auth.remove_person(&email)?;
            println!("Removed. {}", left(&auth));
        }
        Cmd::People { data } => println!("{}", left(&Auth::existing(&data, "")?)),
        Cmd::Trace { folder } => {
            let found = trace::find(&folder)?;
            for f in &found {
                println!("{f}");
            }
            if !found.is_empty() {
                eprintln!("the editor is in {}. Don't put this folder online", folder.display());
                return Ok(ExitCode::from(2));
            }
        }
        Cmd::Probe { data, app_origin, route, through } => {
            let origin = origin::read(&app_origin)?;
            trace::probe(&Auth::existing(&data, &origin)?, &origin, through.as_deref(), &route)?;
        }
        Cmd::As { data, email, command } => {
            let auth = Auth::existing(&data, "")?;
            let who = auth.person(&email).with_context(|| format!("{email} isn't an editor. Invite them first"))?;
            let home = data.canonicalize()?.join("ask/home").join(auth::digest(&who.email));
            fs::create_dir_all(&home)?;
            let s = std::process::Command::new(&command[0]).args(&command[1..]).env("HOME", home).status()?;
            return Ok(if s.success() { ExitCode::SUCCESS } else { ExitCode::FAILURE });
        }
        Cmd::Confined { write, read, port, udp, megabytes, held, command } => {
            let b = confine::Bounds { write, read, ports: port, udp, megabytes };
            if held {
                confine::enter(&b, &command)?;
            }
            return Ok(ExitCode::from(tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(confine::hold(&b, &command))? as u8));
        }
        Cmd::Preview { data, owner, dir } => println!("{}", Auth::existing(&data, "")?.add_preview(&owner, dir)?),
        Cmd::Check { repo, base, head } => {
            let repo = Repo { dir: repo };
            let (base, head) = (repo.resolve(&base)?, repo.resolve(&head)?);
            // The rules come from before the change, so a change can't loosen them.
            let c = send::check(&repo, &base, &head, &policy(repo.read(&base, "proteus.json"))?)?;
            println!("{}", serde_json::json!({ "level": c.level, "why": c.why }));
            return Ok(if c.level <= Level::Looks { ExitCode::SUCCESS } else { ExitCode::from(2) });
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn left(auth: &Auth) -> String {
    let all: Vec<String> = auth.people().into_iter().map(|p| p.email).collect();
    if all.is_empty() { "Nobody can edit.".into() } else { format!("Can edit: {}", all.join(", ")) }
}

fn policy(text: Option<String>) -> Result<Policy> {
    text.map_or_else(|| Ok(Policy::default()), |t| serde_json::from_str(&t).context("proteus.json"))
}

struct Loaded {
    build: Build,
    policy: Policy,
    base: Snapshot,
    allowed: Arc<HashSet<String>>,
}

fn load(c: &Common, working: bool) -> Result<Loaded> {
    let mut path = c.editor.clone().into_os_string();
    path.push(".manifest.json");
    let m: Manifest = serde_json::from_slice(&fs::read(&path).with_context(|| format!("reading {}", Path::new(&path).display()))?)?;
    ensure!(m.version == 1 && !m.build.id.is_empty(), "this editor build needs a different version of the gate");
    ensure!(c.editor.join(format!("index.html{}", http::PAGE)).is_file(), "{} isn't an editor build", c.editor.display());
    let repo = Repo { dir: c.repo.clone() };
    let commit = if working {
        String::new()
    } else {
        ensure!(!m.dirty, "the editor build was made from uncommitted code, so its source can't be looked up");
        repo.resolve(&m.build.commit).context("the editor build's commit isn't in this clone")?
    };
    let text = if working { fs::read_to_string(c.repo.join("proteus.json")).ok() } else { repo.read(&commit, "proteus.json") };
    let allowed = Arc::new(m.build.files.iter().cloned().collect::<HashSet<_>>());
    Ok(Loaded { policy: policy(text)?, base: Snapshot::new(repo, commit, allowed.clone()), allowed, build: m.build })
}

fn proxies(c: &Common) -> Result<Vec<(String, String)>> {
    c.proxy
        .iter()
        .map(|p| p.split_once('=').map(|(a, b)| (a.to_string(), b.trim_end_matches('/').to_string())).context("write --proxy as /path=http://host:port"))
        .collect()
}

fn serve(s: Serve) -> Result<()> {
    let l = load(&s.common, false)?;
    for f in trace::files(&s.common.editor)? {
        let name = f.to_string_lossy();
        ensure!(!name.ends_with(".html") && !name.ends_with(".map"), "{} is in the editor build, where a web server would show it", f.display());
    }
    if let Some(site) = &s.site {
        let found = trace::find(site)?;
        ensure!(found.is_empty(), "the editor is in {}, which everyone would get: {}", site.display(), found.join(", "));
    }
    let (app_origin, gate_origin) = (origin::read(&s.app_origin)?, origin::read(&s.gate_origin)?);
    ensure!(app_origin.starts_with("https://") || s.listen.ip().is_loopback(), "{app_origin} must use https");
    origin::apart(&app_origin, &gate_origin)?;
    let previews = match (s.preview_origin, s.preview_api, s.preview_token_file) {
        (Some(o), Some(api), Some(token)) => {
            let origin = origin::read(&o)?;
            for other in [&app_origin, &gate_origin] {
                origin::apart(other, &origin)?;
            }
            Some(Previews { origin, api, token, path: s.preview_path })
        }
        _ => None,
    };
    let asks = match &s.ask {
        Some(file) => {
            ensure!(previews.is_some(), "requests need previews, so people can look before they send");
            let config =
                serde_json::from_slice(&fs::read(file).with_context(|| format!("reading {}", file.display()))?).with_context(|| file.display().to_string())?;
            Some(Asks::open(config, &s.common.data)?)
        }
        None => None,
    };
    let host = match (s.github, s.github_token_file) {
        (Some(repo), Some(token)) => {
            ensure!(repo.split('/').count() == 2 && repo.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c)), "write --github as owner/name");
            Host::Github { api: s.github_api, repo, token }
        }
        _ => Host::None,
    };
    let target = Target { repo: Repo { dir: s.common.repo.clone() }, remote: s.remote, branch: s.branch, host };
    start(
        s.listen,
        Gate {
            auth: Auth::open(&s.common.data, &app_origin)?,
            store: Store(s.common.data.clone()),
            overlay: fs::read_to_string(&s.common.overlay).context("reading the overlay")?,
            proxy: proxies(&s.common)?,
            app_csp: s.common.app_csp,
            editor: s.common.editor,
            site: s.site,
            build: l.build,
            policy: l.policy,
            base: l.base,
            allowed: l.allowed,
            target: Some(target),
            locks: Mutex::new(HashMap::new()),
            app_origin,
            gate_origin,
            local: false,
            previews,
            asks,
        },
    )
}

fn local(l: Local) -> Result<()> {
    let loaded = load(&l.common, true)?;
    let origin = format!("http://localhost:{}", l.port);
    let own = format!("http://127.0.0.1:{}", l.port);
    // Apart from any real list, so this person can never sign in there.
    let data = l.common.data.join("local");
    let auth = Auth::open(&data, &origin)?;
    auth.add_person("you@localhost", "You")?;
    println!("Open {own}/signin?token={}\nOnly this machine can. The link works once, for 15 minutes.", auth.invite("you@localhost")?);
    start(
        SocketAddr::from(([127, 0, 0, 1], l.port)),
        Gate {
            auth,
            store: Store(data),
            overlay: fs::read_to_string(&l.common.overlay).context("reading the overlay")?,
            proxy: proxies(&l.common)?,
            app_csp: l.common.app_csp,
            editor: l.common.editor,
            site: None,
            build: loaded.build,
            policy: loaded.policy,
            base: loaded.base,
            allowed: loaded.allowed,
            target: None,
            locks: Mutex::new(HashMap::new()),
            app_origin: origin,
            gate_origin: own,
            local: true,
            previews: None,
            asks: None,
        },
    )
}

fn start(listen: SocketAddr, gate: Gate) -> Result<()> {
    if gate.local && !listen.ip().is_loopback() {
        bail!("local mode only listens on this machine");
    }
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?.block_on(async {
        let l = tokio::net::TcpListener::bind(listen).await.with_context(|| format!("listening on {listen}"))?;
        eprintln!("listening on {}", l.local_addr()?);
        axum::serve(l, http::router(Arc::new(gate))).with_graceful_shutdown(async { _ = tokio::signal::ctrl_c().await }).await?;
        Ok(())
    })
}
