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
    c.arg("--").args(run);
    Ok(c)
}

#[cfg(target_os = "linux")]
pub fn enter(b: &Bounds, run: &[String]) -> Result<()> {
    use std::os::unix::process::CommandExt;

    use anyhow::Context;
    use landlock::{ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, NetPort, Ruleset, RulesetAttr, RulesetCreatedAttr, Scope, path_beneath_rules};
    // Version 4 is the first that also covers the network. Anything older is refused, not worked around.
    let abi = ABI::V4;
    let all = AccessFs::from_all(abi);
    let system = SYSTEM.iter().map(PathBuf::from).chain(b.read.iter().cloned());
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(all)
        .and_then(|r| r.handle_access(AccessNet::from_all(abi)))
        .and_then(|r| r.set_compatibility(CompatLevel::BestEffort).scope(Scope::from_all(ABI::V6)))
        .and_then(|r| r.create())
        .and_then(|r| r.add_rules(path_beneath_rules(system, AccessFs::from_read(abi))))
        .and_then(|r| r.add_rules(path_beneath_rules(DEVICES, AccessFs::ReadFile | AccessFs::WriteFile)))
        .and_then(|r| r.add_rules(path_beneath_rules(&b.write, all)))
        .and_then(|r| r.add_rules(b.ports.iter().map(|p| Ok::<_, landlock::RulesetError>(NetPort::new(*p, AccessNet::ConnectTcp)))))
        .and_then(|r| r.restrict_self())
        .context("this machine can't confine programs. It needs Linux 6.7 or later with Landlock on")?;
    let Some((name, args)) = run.split_first() else { bail!("nothing to run") };
    Err(Command::new(name).args(args).exec()).with_context(|| format!("starting {name}"))
}

#[cfg(not(target_os = "linux"))]
pub fn enter(_: &Bounds, _: &[String]) -> Result<()> {
    bail!("programs can only be confined on Linux")
}
