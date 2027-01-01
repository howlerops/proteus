//! Runs a command that can only touch the folders and ports it was given. The kernel holds it to
//! that, so it doesn't matter what the command is talked into trying.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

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

#[derive(Clone)]
pub struct Bounds {
    pub write: Vec<PathBuf>,
    pub read: Vec<PathBuf>,
    /// TCP ports it may connect to, on any machine.
    pub ports: Vec<u16>,
    /// UDP too, to anywhere. For programs that can only look names up that way.
    pub udp: bool,
    /// Memory for the command and everything it starts, together.
    pub megabytes: u64,
    /// A control group to make this command's own in, from [`group`].
    pub group: Option<PathBuf>,
}
/// How many programs a command may have running at once.
#[cfg(target_os = "linux")]
const PROGRAMS: usize = 400;
/// The same for the kernel, which counts every thread.
#[cfg(target_os = "linux")]
const THREADS: usize = 4096;
/// It ends when this much of the disk is all that's left, so the gate can always write.
#[cfg(target_os = "linux")]
const SPARE: u64 = 1 << 30;
/// How the wrapper says that a limit ended it.
pub const TOO_MUCH: i32 = 97;

/// Gets the gate's own control group ready to hold others, if it may: under systemd, that takes
/// `Delegate=yes`. Then the kernel itself stops a command that takes too much memory. Without it the
/// command is only looked at ten times a second, and can go over in between.
pub fn group() -> Option<PathBuf> {
    let own = fs::read_to_string("/proc/self/cgroup").ok()?;
    let own = own.lines().find_map(|l| l.strip_prefix("0::"))?;
    group_in(&Path::new("/sys/fs/cgroup").join(own.trim_start_matches('/')))
}
fn group_in(own: &Path) -> Option<PathBuf> {
    let has = |file: &Path| fs::read_to_string(file).is_ok_and(|t| ["memory", "pids"].iter().all(|c| t.split_whitespace().any(|x| x == *c)));
    if !has(&own.join("cgroup.controllers")) {
        return None;
    }
    // Started again in the same place, or put there by systemd.
    let (top, inner) = if own.ends_with("gate") { (own.parent()?.to_path_buf(), own.to_path_buf()) } else { (own.to_path_buf(), own.join("gate")) };
    let me = std::process::id().to_string();
    let go = || -> io::Result<()> {
        // A group that hands out memory to others can't have programs of its own, this one included.
        if inner != own {
            fs::create_dir_all(&inner)?;
            fs::write(inner.join("cgroup.procs"), &me)?;
        }
        fs::write(top.join("cgroup.subtree_control"), "+memory +pids")
    };
    if go().is_ok() {
        return Some(top);
    }
    if inner != own {
        let _ = fs::write(own.join("cgroup.procs"), &me);
        let _ = fs::remove_dir(&inner);
    }
    None
}

/// One command's control group. Ending it ends everything in it.
#[cfg(target_os = "linux")]
struct Group(PathBuf);
#[cfg(target_os = "linux")]
impl Group {
    fn new(top: &Path, megabytes: u64) -> io::Result<Self> {
        let g = Self(top.join(format!("ask-{}", std::process::id())));
        fs::create_dir(&g.0)?;
        fs::write(g.0.join("memory.max"), (megabytes << 20).to_string())?;
        fs::write(g.0.join("pids.max"), THREADS.to_string())?;
        // Not everywhere: no swap to spill into, and all of it goes at once.
        let _ = fs::write(g.0.join("memory.swap.max"), "0");
        let _ = fs::write(g.0.join("memory.oom.group"), "1");
        Ok(g)
    }
    fn went_over(&self) -> bool {
        let text = fs::read_to_string(self.0.join("memory.events")).unwrap_or_default();
        text.lines().any(|l| l.strip_prefix("oom_kill ").is_some_and(|n| n.trim() != "0"))
    }
}
#[cfg(target_os = "linux")]
impl Drop for Group {
    fn drop(&mut self) {
        let _ = fs::write(self.0.join("cgroup.kill"), "1");
        for _ in 0..200 {
            if fs::remove_dir(&self.0).is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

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
    if let Some(g) = &b.group {
        c.arg("--group").arg(g);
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
    let own = b.group.as_ref().map(|g| Group::new(g, b.megabytes)).transpose()?;
    let outer = command(&Bounds { group: own.as_ref().map(|g| g.0.clone()), ..b.clone() }, run)?;
    let mut args = outer.get_args();
    let mut c = Command::new(outer.get_program());
    c.args(args.next()).arg("--held").args(args);
    let mut child = c.spawn()?;
    let mut code = loop {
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
    if own.is_some_and(|g| g.went_over()) {
        eprintln!("stopped a request: it reached {} MB of memory", b.megabytes);
        code = TOO_MUCH;
    }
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
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    // Its own, and what it shares with others, which counts for each of them. Files it has open don't,
    // because the kernel can drop those at any time.
    let kb = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.trim().strip_suffix(" kB")?.parse::<u64>().ok()).unwrap_or(0);
    (kb("RssAnon:") + kb("RssShmem:")) << 10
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
    if let Some(g) = &b.group {
        // Before the limits below, which close this door. Everything it starts is in there too.
        fs::write(g.join("cgroup.procs"), std::process::id().to_string())?;
    }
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
    const HERE: (u32, u32, [u32; 2]) = (0xc000_003e, 41, [319, 29]);
    #[cfg(target_arch = "aarch64")]
    const HERE: (u32, u32, [u32; 2]) = (0xc000_00b7, 198, [279, 194]);
    let (arch, socket, [memfd, shmget]) = HERE;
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
        // Memory that belongs to no program, so nobody would count it, and some of it outlives them all.
        (EQ, memfd, Deny, Next),
        (EQ, 447, Deny, Next),
        (EQ, shmget, Deny, Next),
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_control_group_is_only_used_where_all_of_it_works() {
        let d = tempfile::tempdir().unwrap();
        let own = d.path().join("proteus.service");
        fs::create_dir(&own).unwrap();
        assert_eq!(group_in(&own), None);
        fs::write(own.join("cgroup.controllers"), "cpu pids\n").unwrap();
        assert_eq!(group_in(&own), None, "no say over memory");
        fs::write(own.join("cgroup.controllers"), "cpu memory pids\n").unwrap();
        // As when other programs are in it: it can't hand anything out, and everything is put back.
        fs::create_dir(own.join("cgroup.subtree_control")).unwrap();
        assert_eq!(group_in(&own), None);
        assert_eq!(fs::read_to_string(own.join("cgroup.procs")).unwrap(), std::process::id().to_string());
        fs::remove_dir(own.join("cgroup.subtree_control")).unwrap();
        assert_eq!(group_in(&own), Some(own.clone()));
        assert_eq!(fs::read_to_string(own.join("cgroup.subtree_control")).unwrap(), "+memory +pids");
        assert_eq!(fs::read_to_string(own.join("gate/cgroup.procs")).unwrap(), std::process::id().to_string());
        // Started again from where it moved to.
        fs::write(own.join("gate/cgroup.controllers"), "memory pids").unwrap();
        assert_eq!(group_in(&own.join("gate")), Some(own.clone()));

        let g = Group::new(&own, 100).unwrap();
        assert_eq!(fs::read_to_string(g.0.join("memory.max")).unwrap(), (100 << 20).to_string());
        assert_eq!(fs::read_to_string(g.0.join("pids.max")).unwrap(), "4096");
        fs::write(g.0.join("memory.events"), "low 0\nmax 9\noom 0\noom_kill 0\n").unwrap();
        assert!(!g.went_over());
        fs::write(g.0.join("memory.events"), "low 0\nmax 9\noom 1\noom_kill 3\n").unwrap();
        assert!(g.went_over());
    }
}
