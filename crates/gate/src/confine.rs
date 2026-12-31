//! Runs a command that can only touch the folders and ports it was given. The kernel holds it to
//! that, so it doesn't matter what the command is talked into trying.

use std::{path::PathBuf, process::Command};

use anyhow::{Result, bail};

/// What any program needs to start: system libraries, certificates and name lookup.
#[cfg(target_os = "linux")]
const SYSTEM: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib64",
    "/opt",
    "/nix/store",
    // This program's own entry, never another's: the gate's holds its variables.
    "/proc/self",
    "/proc/cpuinfo",
    "/proc/filesystems",
    "/proc/loadavg",
    "/proc/meminfo",
    "/proc/stat",
    "/proc/sys",
    "/proc/version",
    "/sys/devices/system/cpu",
    "/sys/fs/cgroup",
    "/run/systemd/resolve",
    "/etc/ssl",
    "/etc/pki",
    "/etc/ca-certificates",
    "/etc/alternatives",
    "/etc/ld.so.cache",
    "/etc/resolv.conf",
    "/etc/hosts",
    "/etc/nsswitch.conf",
    "/etc/passwd",
    "/etc/group",
    "/etc/localtime",
];
#[cfg(target_os = "linux")]
const DEVICES: &[&str] = &["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom", "/dev/full"];

pub struct Bounds {
    pub write: Vec<PathBuf>,
    pub read: Vec<PathBuf>,
    /// TCP ports it may connect to, on any machine.
    pub ports: Vec<u16>,
    /// UDP too, to anywhere. For programs that can only look names up that way.
    pub udp: bool,
    /// Memory for the command and everything it starts, together.
    pub megabytes: u64,
}
/// How many programs a command may have running at once.
const PROGRAMS: usize = 400;
/// It ends when this much of the disk is all that's left, so the gate can always write.
const SPARE: u64 = 1 << 30;
/// How the wrapper says that a limit ended it.
pub const TOO_MUCH: i32 = 97;

/// The gate starts itself again with this, so the limits are on before the command exists.
pub fn command(b: &Bounds, run: &[String]) -> Result<Command> {
    let mut c = Command::new(std::env::current_exe()?);
    c.arg("confined");
    for (flag, paths) in [("--write", &b.write), ("--read", &b.read)] {
        for p in paths {
            c.arg(flag).arg(p);
        }
    }
    for p in &b.ports {
        c.arg("--port").arg(p.to_string());
    }
    if b.udp {
        c.arg("--udp");
    }
    c.arg("--megabytes").arg(b.megabytes.to_string()).arg("--").args(run);
    Ok(c)
}

/// Stays beside the command while it runs, unconfined, and ends everything it started: when it's done,
/// when it uses too much, when the gate says so, and when the gate itself is gone. A program that slips
/// out of its group or its parent's hands still ends up as a child of this one.
#[cfg(target_os = "linux")]
pub async fn hold(b: &Bounds, run: &[String]) -> Result<i32> {
    use std::{os::unix::process::ExitStatusExt, time::Duration};
    use tokio::signal::unix::{SignalKind, signal};

    rustix::process::set_child_subreaper(Some(rustix::process::getpid()))?;
    let mut told = signal(SignalKind::terminate())?;
    let gate = rustix::process::getppid();
    let outer = command(b, run)?;
    let mut args = outer.get_args();
    let mut c = Command::new(outer.get_program());
    c.args(args.next()).arg("--held").args(args);
    let mut child = c.spawn()?;
    let code = loop {
        tokio::select! {
            _ = told.recv() => break 143,
            () = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
        if let Some(s) = child.try_wait()? {
            break s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0));
        }
        if rustix::process::getppid() != gate {
            break 143;
        }
        let all = below(std::process::id());
        let used: u64 = all.iter().map(|p| memory(*p)).sum();
        let low = b.write.iter().any(|w| rustix::fs::statvfs(w).is_ok_and(|v| v.f_bavail * v.f_frsize < SPARE));
        if all.len() > PROGRAMS || used > b.megabytes << 20 || low {
            eprintln!("stopped a request: {} programs, {} MB of memory{}", all.len(), used >> 20, if low { ", and the disk is nearly full" } else { "" });
            break TOO_MUCH;
        }
    };
    // Whatever is started while this runs is caught by the next round.
    for _ in 0..200 {
        let left = below(std::process::id());
        for p in &left {
            if let Some(p) = rustix::process::Pid::from_raw(*p as i32) {
                let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
            }
        }
        while let Ok(Some(_)) = rustix::process::wait(rustix::process::WaitOptions::NOHANG) {}
        if left.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(code)
}
#[cfg(not(target_os = "linux"))]
pub async fn hold(_: &Bounds, _: &[String]) -> Result<i32> {
    bail!("programs can only be confined on Linux")
}

/// Every process under this one, whatever group or session it moved to.
#[cfg(target_os = "linux")]
fn below(top: u32) -> Vec<u32> {
    let parents: Vec<(u32, u32)> = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let pid = e.ok()?.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            // The name comes first, in brackets, and may hold anything.
            Some((pid, stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()?))
        })
        .collect();
    let mut found = vec![top];
    let mut i = 0;
    while i < found.len() {
        let up = found[i];
        found.extend(parents.iter().filter(|p| p.1 == up).map(|p| p.0));
        i += 1;
    }
    found.split_off(1)
}
#[cfg(target_os = "linux")]
fn memory(pid: u32) -> u64 {
    let pages = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok().and_then(|s| {
        let mut n = s.split(' ').skip(1).map(|x| x.parse::<u64>().unwrap_or(0));
        // What several programs share would count again for each.
        Some(n.next()?.saturating_sub(n.next()?))
    });
    pages.unwrap_or(0) * rustix::param::page_size() as u64
}

/// Limits for each program on its own, which hold between two looks at the whole.
#[cfg(target_os = "linux")]
fn limits(megabytes: u64) -> Result<()> {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    for (what, most) in [(Resource::Core, 0), (Resource::Fsize, 1 << 30), (Resource::Data, megabytes << 20), (Resource::Nofile, 4096)] {
        let most = getrlimit(what).maximum.map_or(most, |m| m.min(most));
        setrlimit(what, Rlimit { current: Some(most), maximum: Some(most) })?;
    }
    // If the machine does run out, this goes first and the gate stays.
    std::fs::write("/proc/self/oom_score_adj", "1000")?;
    let _ = rustix::process::nice(10);
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn enter(b: &Bounds, run: &[String]) -> Result<()> {
    use std::os::unix::process::CommandExt;

    use anyhow::Context;
    use landlock::{ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, NetPort, Ruleset, RulesetAttr, RulesetCreatedAttr, Scope, path_beneath_rules};
    limits(b.megabytes)?;
    // Version 4 is the first that covers the network, and 6 the first that covers signals, without which
    // it could end the gate. Anything older is refused, not worked around.
    let abi = ABI::V6;
    let all = AccessFs::from_all(abi);
    let system = SYSTEM.iter().map(PathBuf::from).chain(b.read.iter().cloned());
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(all)
        .and_then(|r| r.handle_access(AccessNet::from_all(abi)))
        .and_then(|r| r.scope(Scope::from_all(abi)))
        .and_then(|r| r.create())
        .and_then(|r| r.add_rules(path_beneath_rules(system, AccessFs::from_read(abi))))
        .and_then(|r| r.add_rules(path_beneath_rules(DEVICES, AccessFs::ReadFile | AccessFs::WriteFile)))
        .and_then(|r| r.add_rules(path_beneath_rules(&b.write, all)))
        .and_then(|r| r.add_rules(b.ports.iter().map(|p| Ok::<_, landlock::RulesetError>(NetPort::new(*p, AccessNet::ConnectTcp)))))
        .and_then(|r| r.restrict_self())
        .context("this machine can't confine programs. It needs Linux 6.12 or later with Landlock on")?;
    seccompiler::apply_filter(&sockets(!b.ports.is_empty(), b.udp)).context("this machine can't confine programs. It needs seccomp")?;
    let Some((name, args)) = run.split_first() else { bail!("nothing to run") };
    Err(Command::new(name).args(args).exec()).with_context(|| format!("starting {name}"))
}

/// Landlock holds plain TCP to the ports it was given and says nothing of other kinds of socket: one
/// file could lead to Docker, and UDP to anywhere. Without ports there are no sockets at all. With
/// them there is TCP, and UDP only if asked for.
#[cfg(target_os = "linux")]
fn sockets(network: bool, udp: bool) -> Vec<seccompiler::sock_filter> {
    const LOAD: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
    const AND: u16 = 0x54; // BPF_ALU | BPF_AND | BPF_K
    const EQ: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
    const FROM: u16 = 0x35; // BPF_JMP | BPF_JGE | BPF_K
    const RETURN: u16 = 0x06;
    #[cfg(target_arch = "x86_64")]
    const HERE: (u32, u32) = (0xc000_003e, 41);
    #[cfg(target_arch = "aarch64")]
    const HERE: (u32, u32) = (0xc000_00b7, 198);
    let (arch, socket) = HERE;
    let (nr, args) = (0, |n: u32| 16 + 8 * n);

    #[derive(Clone, Copy)]
    enum To {
        Next,
        Allow,
        Deny,
        Kill,
        Skip(u8),
    }
    use To::{Allow, Deny, Kill, Next, Skip};
    let mut p = vec![
        (LOAD, 4, Next, Next),
        (EQ, arch, Next, Kill),
        (LOAD, nr, Next, Next),
        // The same calls under other numbers, and io_uring, which opens sockets without this one.
        (FROM, 0x4000_0000, Deny, Next),
        (EQ, 425, Deny, Next),
        (EQ, socket, Next, Allow),
    ];
    if network {
        p.extend([
            (LOAD, args(0), Next, Next),
            (EQ, 16, Allow, Next), // netlink, which name lookup asks about the machine's own addresses
            (EQ, 2, Skip(1), Next),
            (EQ, 10, Next, Deny),
            (LOAD, args(1), Next, Next),
            (AND, 0xf, Next, Next),
            (EQ, 1, Skip(1), Next),
            (EQ, if udp { 2 } else { 1 }, Next, Deny),
            // MPTCP and SCTP are streams too, and Landlock doesn't see them.
            (LOAD, args(2), Next, Next),
            (EQ, 0, Allow, Next),
            (EQ, 6, Allow, Next),
            (EQ, 17, Allow, Deny),
        ]);
    } else {
        p.push((FROM, 0, Deny, Deny));
    }
    let n = p.len();
    p.extend([(RETURN, 0x7fff_0000, Next, Next), (RETURN, 0x0005_0000 | 13, Next, Next), (RETURN, 0x8000_0000, Next, Next)]);
    p.iter()
        .enumerate()
        .map(|(i, &(code, k, yes, no))| {
            let to = |t| match t {
                Next => 0,
                Skip(s) => s,
                Allow => (n - i - 1) as u8,
                Deny => (n - i) as u8,
                Kill => (n - i + 1) as u8,
            };
            seccompiler::sock_filter { code, jt: to(yes), jf: to(no), k }
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
pub fn enter(_: &Bounds, _: &[String]) -> Result<()> {
    bail!("programs can only be confined on Linux")
}
