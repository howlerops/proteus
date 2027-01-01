//! Folders that an AI agent can write to, also while they're being read or cleared. It may put a link where a
//! folder or a file was a moment ago, so nothing here goes by a path: each folder is opened from the one it's
//! in, and never through a link. Nor does anything here wait for a pipe, or need more room the deeper folders go.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::{fd::OwnedFd, unix::ffi::OsStrExt},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, openat, renameat, statat, unlinkat};

/// How deep a folder is looked into. No real code goes near it.
const DEEP: usize = 100;
/// How long clearing one folder may take. Only an agent that keeps adding to it gets there.
const CLEARING: Duration = Duration::from_secs(120);
/// How many names are read at a time.
const SOME: usize = 10_000;

const FOLDER: OFlags = OFlags::DIRECTORY.union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

pub struct Tree(OwnedFd);

/// What's in a folder. A link, a pipe and the like are `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    Other,
}

impl Tree {
    /// `dir` has to be in a folder that only the gate can write to.
    pub fn open(dir: &Path) -> io::Result<Self> {
        Ok(Self(openat(CWD, dir, FOLDER, Mode::empty())?))
    }

    /// A folder or file further down. `Path::new("")` is this folder.
    fn at(&self, path: &Path, flags: OFlags) -> Result<OwnedFd> {
        let parts: Vec<&OsStr> = path
            .components()
            .map(|c| match c {
                Component::Normal(p) => Ok(p),
                _ => bail!("{} leads elsewhere", path.display()),
            })
            .collect::<Result<_>>()?;
        ensure!(parts.len() <= DEEP, "{} is too deep", path.display());
        let Some((last, above)) = parts.split_last() else { return Ok(openat(&self.0, ".", flags, Mode::empty())?) };
        let mut held: Option<OwnedFd> = None;
        for p in above {
            held = Some(openat(held.as_ref().unwrap_or(&self.0), *p, FOLDER, Mode::empty())?);
        }
        Ok(openat(held.as_ref().unwrap_or(&self.0), *last, flags, Mode::empty())?)
    }
    pub fn inside(&self, path: &Path) -> Result<Self> {
        Ok(Self(self.at(path, FOLDER)?))
    }

    /// A plain file, open for reading.
    pub fn file(&self, path: &Path) -> Result<fs::File> {
        let f = fs::File::from(self.at(path, OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC)?);
        ensure!(f.metadata()?.is_file(), "{} isn't a plain file", path.display());
        Ok(f)
    }

    /// Goes through everything, folders first and then what's in them. `see` says whether to look into a folder.
    pub fn each(&self, mut see: impl FnMut(&Path, Kind, u64) -> Result<bool>) -> Result<()> {
        let mut todo = vec![PathBuf::new()];
        while let Some(at) = todo.pop() {
            let here = self.at(&at, FOLDER)?;
            for e in Dir::read_from(&here)? {
                let e = e?;
                let name = e.file_name();
                if [&b"."[..], b".."].contains(&name.to_bytes()) {
                    continue;
                }
                let stat = match statat(&here, name, AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(s) => s,
                    // Gone again.
                    Err(rustix::io::Errno::NOENT) => continue,
                    Err(e) => return Err(e.into()),
                };
                let kind = match FileType::from_raw_mode(stat.st_mode) {
                    FileType::Directory => Kind::Folder,
                    FileType::RegularFile => Kind::File,
                    _ => Kind::Other,
                };
                let path = at.join(OsStr::from_bytes(name.to_bytes()));
                // Something for the name as well, or a disk could be filled with empty files.
                if see(&path, kind, stat.st_blocks as u64 * 512 + 512)? && kind == Kind::Folder {
                    todo.push(path);
                }
            }
        }
        Ok(())
    }
}

/// Whether a folder holds more than this. One that can't be looked through counts as if it did.
pub fn over(dir: &Path, most: u64) -> bool {
    let mut sum = 0;
    let all = Tree::open(dir).map_err(Into::into).and_then(|t| {
        t.each(|_, _, size| {
            sum += size;
            ensure!(sum <= most, "that's more");
            Ok(true)
        })
    });
    all.is_err()
}

/// Removes a folder, also when an agent shut parts of it. Whatever it left there, and even if it's still at
/// work, nothing outside the folder changes. Says so if something is left.
pub fn clear(dir: &Path) {
    let gone = || fs::symlink_metadata(dir).is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
    if gone() {
        return;
    }
    let done = || -> io::Result<()> {
        if unlinkat(CWD, dir, AtFlags::empty()).is_ok() {
            return Ok(());
        }
        open_up(CWD, dir.as_os_str());
        empty(&openat(CWD, dir, FOLDER, Mode::empty())?, Instant::now() + CLEARING)?;
        Ok(unlinkat(CWD, dir, AtFlags::REMOVEDIR)?)
    };
    if let Err(e) = done()
        && !gone()
    {
        eprintln!("{} couldn't be removed: {e}", dir.display());
    }
}

/// Gives the gate its way into a folder, and never into what a link there leads to.
fn open_up(at: impl rustix::fd::AsFd, name: &OsStr) {
    #[cfg(target_os = "linux")]
    if let Ok(f) = openat(at, name, FOLDER | OFlags::PATH, Mode::empty()) {
        use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};
        let _ = fs::set_permissions(format!("/proc/self/fd/{}", f.as_raw_fd()), fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(target_os = "linux"))]
    let _ = rustix::fs::chmodat(at, name, Mode::RWXU, AtFlags::SYMLINK_NOFOLLOW);
}

fn some(dir: &OwnedFd) -> io::Result<Vec<OsString>> {
    let names = Dir::read_from(dir)?.map(|e| e.map(|e| OsStr::from_bytes(e.file_name().to_bytes()).to_os_string()));
    Ok(names.filter(|n| n.as_ref().map_or(true, |n| n != "." && n != "..")).take(SOME).collect::<rustix::io::Result<_>>()?)
}

/// Takes out everything. What's in a folder further down is moved up here first, so this has few folders open at
/// a time however deep they go.
fn empty(top: &OwnedFd, until: Instant) -> io::Result<()> {
    let (mark, mut n) = (crate::auth::random(), 0u64);
    loop {
        let mut todo = some(top)?;
        if todo.is_empty() {
            return Ok(());
        }
        let (mut moved, mut why) = (false, io::Error::other("parts of it can't be opened"));
        while let Some(name) = todo.pop() {
            if Instant::now() > until {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if unlinkat(top, &name, AtFlags::empty()).is_ok() || unlinkat(top, &name, AtFlags::REMOVEDIR).is_ok() {
                moved = true;
                continue;
            }
            open_up(top, &name);
            let inner = match openat(top, &name, FOLDER, Mode::empty()) {
                Ok(f) => f,
                Err(e) => {
                    why = e.into();
                    continue;
                }
            };
            loop {
                let mut less = false;
                for e in some(&inner)? {
                    if unlinkat(&inner, &e, AtFlags::empty()).is_ok() {
                        less = true;
                        continue;
                    }
                    open_up(&inner, &e);
                    let new = OsString::from(format!(".{mark}-{n}"));
                    n += 1;
                    match renameat(&inner, &e, top, &new) {
                        Ok(()) => {
                            todo.push(new);
                            less = true;
                        }
                        Err(e) => why = e.into(),
                    }
                }
                if !less || Instant::now() > until {
                    break;
                }
            }
            moved |= unlinkat(top, &name, AtFlags::REMOVEDIR).is_ok();
        }
        if !moved {
            return Err(why);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        sync::atomic::{AtomicBool, Ordering},
    };

    use super::*;

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    /// Keeps putting a link where a folder was, as a hostile agent would.
    fn swapping<T>(own: &Path, other: &Path, f: impl FnOnce() -> T) -> T {
        let over = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                while !over.load(Ordering::Relaxed) {
                    let _ = fs::rename(own.join("sub"), own.join("aside"));
                    let _ = symlink(other, own.join("sub"));
                    let _ = fs::remove_file(own.join("sub"));
                    let _ = fs::rename(own.join("aside"), own.join("sub"));
                }
            });
            let out = f();
            over.store(true, Ordering::Relaxed);
            out
        })
    }

    #[test]
    fn never_reaches_past_the_folder() {
        let d = tempfile::tempdir().unwrap();
        let (own, other) = (d.path().join("own"), d.path().join("other"));
        fs::create_dir(&other).unwrap();
        fs::write(other.join("a.ts"), "secret").unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o755)).unwrap();
        for round in 0..30 {
            fs::create_dir_all(own.join("sub/deeper")).unwrap();
            fs::write(own.join("sub/a.ts"), "own").unwrap();
            swapping(&own, &other, || {
                let t = Tree::open(&own).unwrap();
                for _ in 0..200 {
                    if let Ok(mut f) = t.file(Path::new("sub/a.ts")) {
                        assert_eq!(io::read_to_string(&mut f).unwrap(), "own");
                    }
                    let _ = t.each(|p, _, _| {
                        assert!(!p.ends_with("sub/a.ts") || p == Path::new("sub/a.ts") || p == Path::new("aside/a.ts"));
                        Ok(true)
                    });
                    open_up(&t.0, OsStr::new("sub"));
                }
                clear(&own);
            });
            clear(&own);
            assert!(!own.exists());
            assert_eq!((mode(&other), fs::read_to_string(other.join("a.ts")).unwrap().as_str()), (0o755, "secret"), "round {round}");
        }
        // A link in the place of the folder itself.
        symlink(&other, &own).unwrap();
        assert!(Tree::open(&own).is_err() && over(&own, u64::MAX));
        clear(&own);
        assert!(!own.exists() && other.join("a.ts").exists());
    }

    #[test]
    fn clears_what_was_shut_and_odd_names() {
        let d = tempfile::tempdir().unwrap();
        let top = d.path().join("job");
        fs::create_dir_all(top.join("a/b/c")).unwrap();
        for name in ["-rf", "a b\n", "*", ".hidden"] {
            fs::write(top.join("a/b").join(name), "x").unwrap();
        }
        fs::write(top.join("a/b").join(OsStr::from_bytes(b"\xff\xfe")), "x").ok();
        for (p, m) in [("a/b/c", 0), ("a/b", 0o500), ("a", 0), ("", 0o500)] {
            fs::set_permissions(top.join(p), fs::Permissions::from_mode(m)).unwrap();
        }
        clear(&top);
        assert!(!top.exists());
        clear(&top);
    }

    #[test]
    fn folders_of_any_depth_cost_no_more_room() {
        let d = tempfile::tempdir().unwrap();
        let top = d.path().join("deep");
        fs::create_dir(&top).unwrap();
        let mut at = openat(CWD, &top, FOLDER, Mode::empty()).unwrap();
        // macOS goes all the way up for each one it makes or moves, and agents don't run there.
        for _ in 0..if cfg!(target_os = "macos") { 1_000 } else { 20_000 } {
            rustix::fs::mkdirat(&at, "d", Mode::RWXU).unwrap();
            at = openat(&at, "d", FOLDER, Mode::empty()).unwrap();
        }
        // On little room, where going down one call at a time would crash.
        let job = std::thread::Builder::new().stack_size(256 * 1024);
        let run = move || {
            assert!(over(&top, u64::MAX), "what can't be looked through counts as too much");
            assert!(Tree::open(&top).unwrap().each(|_, _, _| Ok(true)).is_err());
            clear(&top);
            !top.exists()
        };
        assert!(job.spawn(run).unwrap().join().unwrap());
    }

    #[test]
    fn waits_for_no_pipe() {
        let d = tempfile::tempdir().unwrap();
        let ok = std::process::Command::new("mkfifo").arg(d.path().join("pipe.ts")).status().unwrap().success();
        assert!(ok);
        let t = Tree::open(d.path()).unwrap();
        assert!(t.file(Path::new("pipe.ts")).is_err() && t.file(Path::new("../x")).is_err() && t.file(Path::new("/etc/passwd")).is_err());
        let mut seen = vec![];
        t.each(|p, k, _| {
            seen.push((p.to_path_buf(), k));
            Ok(true)
        })
        .unwrap();
        assert_eq!(seen, [(PathBuf::from("pipe.ts"), Kind::Other)]);
    }

    #[test]
    fn counts_what_is_there() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("a")).unwrap();
        fs::write(d.path().join("a/b"), vec![1; 1 << 20]).unwrap();
        assert!(over(d.path(), 1 << 20) && !over(d.path(), 2 << 20));
    }
}
