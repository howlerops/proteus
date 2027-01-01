//! Serves the editor build to signed-in people, keeps their changes, and sends them for review.

mod acp;
mod ask;
mod auth;
mod company;
mod confine;
mod files;
mod harness;
mod http;
mod log;
mod origin;
mod preview;
mod query;
mod repo;
mod report;
mod send;
mod serve;
mod store;
mod tools;
mod trace;
mod tree;
mod view;

use std::{
    collections::HashSet,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine;
use clap::{Args, Parser, Subcommand};
use proteus_core::{Build, Level, Policy, SCAN};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{
    ask::Asks,
    auth::Auth,
    company::Company,
    http::Gate,
    preview::Previews,
    repo::{Repo, Snapshot, on_disk, trouble},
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
    /// Try the editor on this machine only, with one sign-in link and no list of people. Nothing can be sent.
    Local(Box<Local>),
    /// Let someone edit, and print their sign-in link. It works once, for 15 minutes. With company accounts
    /// there's no link: they sign in at the gate's address.
    Invite {
        /// The gate's data folder.
        #[arg(long)]
        data: PathBuf,
        /// The gate's own address, with https://.
        #[arg(long)]
        gate_origin: String,
        email: String,
        /// How they're named in pull requests.
        #[arg(long)]
        name: String,
        /// Their account's id at the provider, if it doesn't vouch for email addresses. The gate's log has it
        /// once they've tried to sign in.
        #[arg(long)]
        account: Option<String>,
    },
    /// Stop someone editing, straight away.
    Remove {
        /// The gate's data folder.
        #[arg(long)]
        data: PathBuf,
        email: String,
    },
    /// Say who can edit.
    People {
        /// The gate's data folder.
        #[arg(long)]
        data: PathBuf,
    },
    /// Look for any sign of the editor in a folder that's about to go online. Fails if there is one.
    Trace { folder: PathBuf },
    /// Ask the live address for pages as an editor and then as a visitor, and fail if the visitor gets
    /// anything meant for the editor. Run it after every change to a CDN or front server.
    Probe {
        /// The gate's data folder, to sign in with.
        #[arg(long)]
        data: PathBuf,
        /// The app's address, with https://.
        #[arg(long)]
        app_origin: String,
        /// Also try under this page, for a front server with rules of its own there.
        #[arg(long)]
        route: Vec<String>,
        /// Ask this server instead of looking the address up, such as one CDN location or the gate itself.
        /// Write it with http:// or https://.
        #[arg(long)]
        through: Option<String>,
    },
    /// Make a build openable in the locked preview, and print its id. It lasts two hours.
    Preview {
        /// The gate's data folder.
        #[arg(long)]
        data: PathBuf,
        /// Who may open it.
        #[arg(long)]
        owner: String,
        dir: PathBuf,
    },
    /// Run a command with the home folder that someone's agent uses, to sign that agent in. The limits on agents
    /// don't hold here, so run nothing else this way.
    As {
        /// The gate's data folder.
        #[arg(long)]
        data: PathBuf,
        email: String,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Say which coding agents people could ask, whether each is on this machine, and how to sign someone in.
    Harnesses {
        /// Start each one that this ask file names, as a request would, and say how it went. No model is asked.
        #[arg(long)]
        ask: Option<PathBuf>,
    },
    /// Say which tools the agents may use, by asking each MCP server in the file that the ask file's "tools"
    /// names. With --from, say which servers a coding agent on this machine has, or copy the ones you name.
    Tools {
        #[arg(long)]
        ask: PathBuf,
        /// claude, codex, omp, teumi, or a file with "mcpServers" in it.
        #[arg(long)]
        from: Option<String>,
        /// The project whose own servers count too.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// The servers to copy.
        #[arg(requires = "from")]
        names: Vec<String>,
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
        #[arg(long)]
        group: Option<PathBuf>,
        /// The second of the two programs this starts: the one that is held.
        #[arg(long)]
        held: bool,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Say what kind of change lies between two commits. Fails if it is more than words and styles.
    Check {
        /// A clone with its whole history.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// The branch it would be merged into. Only what happened since the two parted counts.
        base: String,
        /// The change.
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
    /// The most a request to one of those may bring, in megabytes.
    #[arg(long, default_value_t = 1)]
    proxy_body: usize,
    /// Send this Content-Security-Policy with the app's pages.
    #[arg(long)]
    app_csp: Option<String>,
}

#[derive(Args)]
struct Serve {
    #[command(flatten)]
    common: Common,
    /// Where the gate listens. Your own web server comes in front, with https.
    #[arg(long, default_value = "127.0.0.1:4400")]
    listen: SocketAddr,
    /// Folder of the normal build, for everyone who isn't editing. Without it they get nothing.
    #[arg(long)]
    site: Option<PathBuf>,
    /// The app's address, with https://.
    #[arg(long)]
    app_origin: String,
    /// The gate's own address. It must not share a site with the app.
    #[arg(long)]
    gate_origin: String,
    /// Where changes are sent, as Git in that clone knows it.
    #[arg(long, default_value = "origin")]
    remote: String,
    /// The branch that changes start from.
    #[arg(long, default_value = "main")]
    branch: String,
    /// `owner/name`, to open pull requests there.
    #[arg(long, requires = "github_token_file")]
    github: Option<String>,
    /// A file with a token for that repo, for contents and pull requests. Git's own sign-in is used to push.
    #[arg(long)]
    github_token_file: Option<PathBuf>,
    /// Another address for GitHub's API.
    #[arg(long, default_value = "https://api.github.com")]
    github_api: String,
    /// Let people sign in with their company account, by OpenID Connect, in place of links. This is the address
    /// of the provider, as it writes it. Register GATE_ORIGIN/signin/back with it.
    #[arg(long, requires_all = ["oidc_client", "oidc_secret_file"])]
    oidc_issuer: Option<String>,
    /// The client id that the provider gave the gate.
    #[arg(long, requires = "oidc_issuer")]
    oidc_client: Option<String>,
    /// A file with the client secret.
    #[arg(long, requires = "oidc_issuer")]
    oidc_secret_file: Option<PathBuf>,
    /// Something every ID token has to say, as name=value, such as hd=example.com. For a provider where people from
    /// outside your company can have accounts too.
    #[arg(long, requires = "oidc_issuer")]
    oidc_claim: Vec<String>,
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
    /// The port on localhost. Your dev server's usual one keeps the app's own sign-in working.
    #[arg(long, default_value_t = 4400)]
    port: u16,
    /// Keep what happens on the page, in its memory, to copy for a coding agent when something goes wrong.
    #[arg(long)]
    errors: bool,
}

#[derive(Deserialize)]
struct Manifest {
    version: u32,
    dirty: bool,
    /// How the plugin counted elements and texts. Builds from before this was written down count differently.
    #[serde(default)]
    scan: u32,
    /// The approved styles its CSS has rules for.
    classes: Option<HashSet<String>>,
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
        Cmd::Invite { data, gate_origin, email, name, account } => {
            let auth = Auth::open(&data, "")?;
            auth.add_person(&email, &name, account.as_deref())?;
            let gate = gate_origin.trim_end_matches('/');
            match auth.company() {
                Some(_) => println!("{name} can sign in at {gate} with the company account of {}.", auth::address(&email)),
                None => println!("{gate}/signin?token={}", auth.invite(&email)?),
            }
        }
        Cmd::Remove { data, email } => {
            let auth = Auth::existing(&data, "")?;
            auth.remove_person(&email)?;
            println!("Removed. {}", left(&auth)?);
        }
        Cmd::People { data } => println!("{}", left(&Auth::existing(&data, "")?)?),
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
            let home = data.canonicalize()?.join("ask/home").join(who.key());
            fs::create_dir_all(&home)?;
            let s = std::process::Command::new(&command[0]).args(&command[1..]).env("HOME", home).status();
            let s = s.with_context(|| format!("starting {}", command[0]))?;
            return Ok(if s.success() { ExitCode::SUCCESS } else { ExitCode::FAILURE });
        }
        Cmd::Harnesses { ask } => return harnesses(ask.as_deref()),
        Cmd::Tools { ask, from, repo, names } => return tools(&ask, from.as_deref(), &repo, &names),
        Cmd::Confined { write, read, port, udp, megabytes, group, held, command } => {
            let b = confine::Bounds { write, read, ports: port, udp, megabytes, group };
            if held {
                confine::enter(&b, &command)?;
            }
            return Ok(ExitCode::from(tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(confine::hold(&b, &command))? as u8));
        }
        Cmd::Preview { data, owner, dir } => println!("{}", Auth::existing(&data, "")?.add_preview(&owner, dir, None, None)?),
        Cmd::Check { repo, base, head } => {
            let repo = Repo { dir: repo };
            let (base, head) = (repo.resolve(&base)?, repo.resolve(&head)?);
            // The rules come from before the change, so a change can't loosen them.
            let rules = repo.read(&base, "proteus.json");
            trouble()?;
            let c = send::check(&repo, &base, &head, &policy(rules)?)?;
            trouble()?;
            println!("{}", serde_json::json!({ "level": c.level, "why": c.why }));
            return Ok(if c.level <= Level::Looks { ExitCode::SUCCESS } else { ExitCode::from(2) });
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn left(auth: &Auth) -> Result<String> {
    let all: Vec<String> = auth.list()?.into_iter().map(|p| if p.invited() { p.email } else { format!("{} (not before you invite them)", p.email) }).collect();
    Ok(if all.is_empty() { "Nobody can edit.".into() } else { format!("Can edit: {}", all.join(", ")) })
}

fn policy(text: Option<String>) -> Result<Policy> {
    text.map_or_else(|| Ok(Policy::default()), |t| serde_json::from_str(&t).context("proteus.json"))
}

struct Loaded {
    build: Build,
    classes: Option<HashSet<String>>,
    policy: Policy,
    base: Snapshot,
    allowed: Arc<HashSet<String>>,
    overlay: String,
    proxy: Vec<(String, String)>,
    /// The working folder isn't what the build was made from.
    stale: bool,
}

const BUILD: &str = "PROTEUS_EDITOR_BUILD=yes vite build --mode live-edit";

/// Everything that can be found wrong before anyone opens a page.
///
/// `from` is the remote and branch to get the commit from, if the clone doesn't have it yet.
fn load(c: &Common, from: Option<(&str, &str)>) -> Result<Loaded> {
    let working = from.is_none();
    let mut path = c.editor.clone().into_os_string();
    path.push(".manifest.json");
    let path = Path::new(&path);
    let text = match fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("reading {}: it isn't there. Make the editor build first, with {BUILD}, and point --editor at the folder it writes", path.display())
        }
        t => t.with_context(|| format!("reading {}", path.display()))?,
    };
    let m: Manifest = serde_json::from_slice(&text).with_context(|| format!("reading {}", path.display()))?;
    ensure!(m.version == 1 && !m.build.id.is_empty(), "this editor build needs a different version of the gate");
    ensure!(
        m.scan == SCAN,
        "this editor build and this gate count the parts of a page differently ({} and {SCAN}). Update the plugin and the gate to the same version, and build again",
        m.scan
    );
    ensure!(c.editor.join(format!("index.html{}", files::PAGE)).is_file(), "{} isn't an editor build", c.editor.display());
    let overlay = fs::read_to_string(&c.overlay).with_context(|| {
        format!("reading the overlay, {}. It's packages/overlay/dist/overlay.js in Proteus, once pnpm build has run there", c.overlay.display())
    })?;
    let proxy = proxies(c)?;

    let repo = Repo { dir: c.repo.clone() };
    ensure!(c.repo.is_dir(), "there is no folder {}", c.repo.display());
    let commit = if let Some((remote, branch)) = from {
        ensure!(!m.dirty, "the editor build was made from uncommitted code, so its source can't be looked up");
        let here = repo.resolve(&m.build.commit).or_else(|_| repo.fetch(remote, branch).and_then(|_| repo.resolve(&m.build.commit)));
        here.with_context(|| format!("the editor build's commit isn't in this clone, or on {branch} at {remote}"))?
    } else {
        String::new()
    };
    // A few can be missing, such as code that a tool writes and Git ignores.
    let missing =
        if working { m.build.files.iter().map(String::as_str).filter(|f| !c.repo.join(f).is_file()).collect() } else { repo.missing(&commit, &m.build.files)? };
    if let Some(one) = missing.first().filter(|_| missing.len() * 2 > m.build.files.len()) {
        let top = repo.top().filter(|t| t.canonicalize().ok() != c.repo.canonicalize().ok());
        let hint = top.map_or("It has to be the repo that the editor build was made from".into(), |t| {
            format!("It has to be the folder that holds .git, which is {}", t.display())
        });
        bail!("the source of this editor build isn't in --repo {}: there is no {one}. {hint}", c.repo.display());
    }
    let stale = working && fingerprint(&c.repo, &m.build.files)? != m.build.id;
    if stale {
        eprintln!("The code has changed since this editor build was made, so some words will count as records, or can't be changed. Build again: {BUILD}");
    }
    let text = if working { on_disk(&c.repo.join("proteus.json"))? } else { repo.read(&commit, "proteus.json") };
    // The defaults would let through what this team ruled out.
    trouble()?;
    let allowed = Arc::new(m.build.files.iter().cloned().collect::<HashSet<_>>());
    Ok(Loaded { policy: policy(text)?, base: Snapshot::new(repo, commit, allowed.clone()), allowed, build: m.build, classes: m.classes, overlay, proxy, stale })
}

/// The id the plugin gives a build made from what these files hold now.
fn fingerprint(root: &Path, files: &[String]) -> Result<String> {
    let mut all = vec![];
    for f in files {
        let text = on_disk(&root.join(f))?;
        all.push((f, text.map(|t| base64::engine::general_purpose::STANDARD.encode(Sha256::digest(t)))));
    }
    Ok(Sha256::digest(serde_json::to_vec(&all)?)[..8].iter().map(|b| format!("{b:02x}")).collect())
}

fn proxies(c: &Common) -> Result<Vec<(String, String)>> {
    c.proxy
        .iter()
        .map(|p| {
            let fine = |(path, to): (&str, &str)| {
                let u: axum::http::Uri = to.parse().ok()?;
                let ok = path.len() > 1
                    && path.starts_with('/')
                    && !path.starts_with("/__live")
                    && matches!(u.scheme_str(), Some("http" | "https"))
                    && u.host().is_some_and(|h| !h.is_empty())
                    && u.query().is_none();
                ok.then(|| (path.trim_end_matches('/').to_string(), to.trim_end_matches('/').to_string()))
            };
            p.split_once('=').and_then(fine).ok_or_else(|| anyhow!("--proxy {p} isn't an address. Write it as /path=http://host:port"))
        })
        .collect()
}

/// The ask file, with the file it names taken from where it is itself.
fn ask_file(file: &Path) -> Result<ask::Config> {
    let text = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let mut c: ask::Config = serde_json::from_slice(&text).with_context(|| file.display().to_string())?;
    if let Some(t) = &mut c.tools {
        *t = file.parent().unwrap_or(Path::new(".")).join(&t);
    }
    Ok(c)
}

fn harnesses(ask: Option<&Path>) -> Result<ExitCode> {
    let path = std::env::var("PATH").unwrap_or_default();
    let Some(file) = ask else {
        for k in harness::KNOWN {
            println!("{} ({})", k.id, k.name);
            match k.found(&path) {
                Some(p) => println!("  here: {}", p.display()),
                None => println!("  not here. To install it: {}", k.install),
            }
            println!("  to sign someone in: proteus-gate as --data DATA EMAIL -- {}", k.sign_in);
        }
        println!("\nAny other that speaks the Agent Client Protocol can be added to \"harnesses\" in the ask file.");
        return Ok(ExitCode::SUCCESS);
    };
    // A folder of its own, so this can run next to a gate and leaves nothing behind.
    let scratch = std::env::temp_dir().join(format!("proteus-{}", auth::random()));
    auth::private_dir(&scratch)?;
    let fine = Asks::open(ask_file(file)?, &scratch).map(|a| {
        let mut fine = true;
        for h in &a.harnesses {
            let said = a.try_out(h);
            fine &= said.is_ok();
            println!("{} ({}): {}", h.id, h.name, said.unwrap_or_else(|e| format!("didn't work: {e:#}")));
        }
        fine
    });
    tree::clear(&scratch);
    Ok(if fine? { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn tools(ask: &Path, from: Option<&str>, repo: &Path, names: &[String]) -> Result<ExitCode> {
    let config = ask_file(ask)?;
    let file = config.tools.clone().with_context(|| format!("{} names no file for this. Add \"tools\": \"tools.json\" to it", ask.display()))?;
    if let Some(from) = from {
        let home = std::env::home_dir().context("there is no home folder")?;
        let found = tools::local(from, &home, repo)?;
        if found.is_empty() {
            println!("No MCP servers found there.");
        }
        if names.is_empty() {
            for (name, v) in &found {
                println!("{name}{}", v.as_ref().err().map(|e| format!(" (can't be copied: {e})")).unwrap_or_default());
            }
            return Ok(ExitCode::SUCCESS);
        }
        let mut pick = std::collections::BTreeMap::new();
        for n in names {
            let v = found.get(n).with_context(|| format!("there's no MCP server {n} there"))?;
            pick.insert(n.clone(), v.clone().map_err(|e| anyhow!("{n} can't be copied: {e}"))?);
        }
        let new = tools::add(&file, pick)?;
        println!("{} now has {}.", file.display(), names.join(", "));
        if new.len() < names.len() {
            println!("The ones that were there before weren't changed.");
        }
        println!("Anything secret in them is in that file now. Look at which tools they offer with: proteus-gate tools --ask {}", ask.display());
        return Ok(ExitCode::SUCCESS);
    }
    let scratch = std::env::temp_dir().join(format!("proteus-{}", auth::random()));
    auth::private_dir(&scratch)?;
    let fine = Asks::open(config, &scratch).and_then(|a| tools::list(&a.tools.servers, &|n, run, env| a.hold(n, run, env)));
    tree::clear(&scratch);
    Ok(if fine? { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn serve(s: Serve) -> Result<()> {
    let l = load(&s.common, Some((&s.remote, &s.branch)))?;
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
            Some(Asks::open(ask_file(file)?, &s.common.data)?)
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
    let company = match (s.oidc_issuer, s.oidc_client, s.oidc_secret_file) {
        (Some(issuer), Some(client), Some(secret)) => {
            let must = s.oidc_claim.iter().map(|c| c.split_once('=').filter(|(k, v)| !k.is_empty() && !v.is_empty()).map(|(k, v)| (k.into(), v.into())));
            let must = must.collect::<Option<_>>().context("--oidc-claim is name=value")?;
            Some(Company::new(&issuer, client, secret, must, &gate_origin)?)
        }
        _ => None,
    };
    let auth = Auth::open(&s.common.data, &app_origin)?;
    if let Err(e) = auth.list() {
        eprintln!("{e:#}");
    }
    let target = Target { repo: Repo { dir: s.common.repo.clone() }, remote: s.remote, branch: s.branch, host };
    start(
        s.listen,
        Gate {
            auth,
            company,
            store: Store(s.common.data.clone()),
            overlay: l.overlay,
            proxy: l.proxy,
            proxy_body: s.common.proxy_body << 20,
            app_csp: s.common.app_csp,
            editor: s.common.editor,
            site: s.site,
            build: l.build,
            policy: l.policy,
            base: l.base,
            allowed: l.allowed,
            target: Some(target),
            locks: Mutex::default(),
            sending: Mutex::default(),
            app_origin,
            gate_origin,
            local: false,
            errors: asks.as_ref().is_some_and(|a| a.config.errors),
            previews,
            asks,
            classes: l.classes,
            stale: false,
            behind: Default::default(),
        },
        "",
    )
}

fn local(l: Local) -> Result<()> {
    let loaded = load(&l.common, None)?;
    let origin = format!("http://localhost:{}", l.port);
    let own = format!("http://127.0.0.1:{}", l.port);
    // Apart from any real list, so this person can never sign in there.
    let data = l.common.data.join("local");
    let auth = Auth::open(&data, &origin)?;
    auth.add_person("you@localhost", "You", None)?;
    let open = format!("Open {own}/signin?token={}\nOnly this machine can. The link works once, for 15 minutes.", auth.invite("you@localhost")?);
    start(
        SocketAddr::from(([127, 0, 0, 1], l.port)),
        Gate {
            auth,
            store: Store(data),
            overlay: loaded.overlay,
            proxy: loaded.proxy,
            proxy_body: l.common.proxy_body << 20,
            app_csp: l.common.app_csp,
            editor: l.common.editor,
            site: None,
            build: loaded.build,
            policy: loaded.policy,
            base: loaded.base,
            allowed: loaded.allowed,
            target: None,
            locks: Mutex::default(),
            sending: Mutex::default(),
            app_origin: origin,
            gate_origin: own,
            local: true,
            errors: l.errors,
            previews: None,
            asks: None,
            company: None,
            classes: loaded.classes,
            stale: loaded.stale,
            behind: Default::default(),
        },
        &open,
    )
}

/// `ready` is said last, once it's true.
fn start(listen: SocketAddr, mut gate: Gate, ready: &str) -> Result<()> {
    if gate.local && !listen.ip().is_loopback() {
        bail!("local mode only listens on this machine");
    }
    // Each answer that is passed on slowly has a thread while it waits for more.
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).max_blocking_threads(1024).enable_all().build()?;
    let done = rt.block_on(async {
        let l = tokio::net::TcpListener::bind(listen).await.map_err(|e| match e.kind() {
            std::io::ErrorKind::AddrInUse => anyhow!("something else is using port {}. Stop that, or pick another port", listen.port()),
            _ => anyhow!("listening on {listen}: {e}"),
        })?;
        // Only now. A second gate that is started by mistake must change nothing for the first. It would also keep
        // its own count of who is changing which list.
        use std::os::unix::fs::OpenOptionsExt;
        let lock = fs::File::options().create(true).append(true).mode(0o600).open(gate.auth.dir.join("gate.lock"))?;
        ensure!(lock.try_lock().is_ok(), "another gate is running on the data folder {}. Give each its own", gate.auth.dir.display());
        gate.auth.sign_in_with(gate.company.as_ref().map(Company::way))?;
        if let Some(a) = &gate.asks {
            a.tidy();
            if !a.tools.servers.is_empty() {
                a.tools.open().await?;
            }
        }
        eprintln!("listening on {}", l.local_addr()?);
        if !ready.is_empty() {
            println!("{ready}");
        }
        serve::run(l, http::router(Arc::new(gate))).await;
        http::let_sends_finish(Duration::from_secs(60));
        drop(lock);
        Ok(())
    });
    // For what has a thread and nobody waiting, such as a quiet stream.
    rt.shutdown_timeout(Duration::from_secs(10));
    done
}
