//! Deletes the caches of text recognition and Core ML that were made while the kernel still reported F16C: their networks
//! give wrong results, and their key is the same with the right kernel, so they never renew themselves. Only folders named
//! exactly [`NAME`], in the caches of the accounts and of the system, once, and only when `hw.optional.f16c` reads 0 (before
//! that the old kernel would fill them again).
//!
//! It runs as root inside folders the user controls, so every step goes from an open folder to the next name without
//! following links, and nothing on another volume is touched.

use crate::home::{cstr, dir_flags, open_at};
use crate::state::{log_line, write_atomic, Paths};
use std::collections::BTreeSet;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::fs::MetadataExt;

pub const NAME: &str = "com.apple.e5rt.e5bundlecache";
/// Deeper than any cache is; more is somebody's doing, and the helper's stack is not endless.
const DEPTH: u32 = 32;

/// Where caches are, in a home. `*` is every folder there is at that step.
const IN_HOME: &[&str] = &["Library/Caches", "Library/Containers/*/Data/Library/Caches", "Library/Daemon Containers/*/Data/Library/Caches"];
/// The system's own: root's home, /Library/Caches, and each account's Darwin cache folder.
const IN_SYSTEM: &[&str] = &[
    "private/var/root/Library/Caches",
    "private/var/root/Library/Containers/*/Data/Library/Caches",
    "Library/Caches",
    "private/var/folders/*/*/C",
];

#[derive(Default)]
struct Report {
    removed: Vec<String>,
    failed: Vec<String>,
}

/// The names in a folder, without `.` and `..`.
fn names(dir: &File) -> Result<Vec<CString>> {
    // a descriptor of its own: closedir closes it, and the position is not shared with `dir`
    let fd = open_at(dir, c".", dir_flags(), 0)?.into_raw_fd();
    let d = unsafe { libc::fdopendir(fd) };
    if d.is_null() {
        let e = Error::last_os_error();
        unsafe { libc::close(fd) };
        return Err(e);
    }
    let mut all = Vec::new();
    loop {
        let e = unsafe { libc::readdir(d) };
        if e.is_null() {
            break;
        }
        let name = unsafe { CStr::from_ptr((*e).d_name.as_ptr()) };
        if name.to_bytes() != b"." && name.to_bytes() != b".." {
            all.push(name.to_owned());
        }
    }
    unsafe { libc::closedir(d) };
    Ok(all)
}

/// The folder `name` in `dir`; `None` when there is nothing of that name, or a link or a file.
fn folder(dir: &File, name: &CStr) -> Result<Option<File>> {
    match open_at(dir, name, dir_flags(), 0) {
        Ok(f) => Ok(Some(f)),
        Err(e) if e.kind() == ErrorKind::NotFound || matches!(e.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => Ok(None),
        Err(e) => Err(e),
    }
}

fn unlink(dir: &File, name: &CStr, flags: i32) -> Result<()> {
    if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) } == 0 {
        Ok(())
    } else {
        Err(Error::last_os_error())
    }
}

/// Removes everything in `dir`. A link goes, what it leads to stays.
fn empty(dir: &File, volume: u64, depth: u32) -> Result<()> {
    if depth >= DEPTH {
        return Err(Error::other("folders nested too deeply"));
    }
    for name in names(dir)? {
        match folder(dir, &name)? {
            Some(d) => {
                if d.metadata()?.dev() != volume {
                    return Err(Error::other("another volume is mounted inside"));
                }
                empty(&d, volume, depth + 1)?;
                unlink(dir, &name, libc::AT_REMOVEDIR)?;
            }
            None => unlink(dir, &name, 0)?,
        }
    }
    Ok(())
}

/// Removes the folder [`NAME`] in `dir`, if `dir` has one.
fn remove(dir: &File, shown: &str, r: &mut Report) {
    let one = || -> Result<bool> {
        // by the bytes of the listing: the volume would also open the name in other capitals
        if !names(dir)?.iter().any(|n| n.to_bytes() == NAME.as_bytes()) {
            return Ok(false);
        }
        let name = cstr(NAME)?;
        let Some(cache) = folder(dir, &name)? else { return Ok(false) };
        let volume = dir.metadata()?.dev();
        if cache.metadata()?.dev() != volume {
            return Err(Error::other("another volume is mounted there"));
        }
        empty(&cache, volume, 0)?;
        unlink(dir, &name, libc::AT_REMOVEDIR)?;
        Ok(true)
    };
    match one() {
        Ok(true) => r.removed.push(format!("{shown}/{NAME}")),
        Ok(false) => {}
        Err(e) => r.failed.push(format!("{shown}/{NAME}: {e}")),
    }
}

/// Follows `pattern` from `at`; in each folder it ends in, the cache may lie there or one folder further down.
fn visit(at: &File, shown: &str, pattern: &[&str], r: &mut Report) {
    let below = |name: &CStr| format!("{shown}/{}", name.to_string_lossy());
    let Some((first, rest)) = pattern.split_first() else {
        remove(at, shown, r);
        match names(at) {
            Ok(all) => {
                for name in all.iter().filter(|n| n.to_bytes() != NAME.as_bytes()) {
                    match folder(at, name) {
                        Ok(Some(d)) => remove(&d, &below(name), r),
                        Ok(None) => {}
                        Err(e) => r.failed.push(format!("{}: {e}", below(name))),
                    }
                }
            }
            Err(e) => r.failed.push(format!("{shown}: {e}")),
        }
        return;
    };
    let next = match *first {
        "*" => names(at),
        one => cstr(one).map(|c| vec![c]),
    };
    match next {
        Ok(all) => {
            for name in all {
                match folder(at, &name) {
                    Ok(Some(d)) => visit(&d, &below(&name), rest, r),
                    Ok(None) => {}
                    Err(e) => r.failed.push(format!("{}: {e}", below(&name))),
                }
            }
        }
        Err(e) => r.failed.push(format!("{shown}: {e}")),
    }
}

/// Goes through `places` below `base` and notes in the log what happened. The marker is written only when nothing failed,
/// so that a later start tries again.
fn once(paths: &Paths, marker: &str, base: &File, shown: &str, places: &[&str]) {
    let marker = paths.cache_cleared(marker);
    if marker.exists() {
        return;
    }
    let mut r = Report::default();
    for place in places {
        visit(base, shown, &place.split('/').collect::<Vec<_>>(), &mut r);
    }
    for p in &r.removed {
        log_line(paths, &format!("wrong caches: removed {p}"));
    }
    for f in &r.failed {
        log_line(paths, &format!("wrong caches: not done: {f}"));
    }
    if r.failed.is_empty() {
        if let Err(e) = write_atomic(&marker, b"1\n", 0o644) {
            log_line(paths, &format!("could not write {}: {e}", marker.display()));
        }
    }
}

/// Once for the system, and once for every account from `first` up that owns a folder in /Users. `f16c` is what
/// `hw.optional.f16c` reads; anything but a clear 0 does nothing.
pub fn clear_all(paths: &Paths, f16c: Option<u32>, first: u32, home_of: &dyn Fn(u32) -> Option<String>) {
    if f16c != Some(0) {
        return;
    }
    match File::open(paths.root()) {
        Ok(root) => once(paths, "system", &root, "", IN_SYSTEM),
        Err(e) => log_line(paths, &format!("wrong caches: /: {e}")),
    }
    let Ok(dir) = std::fs::read_dir(paths.users()) else { return };
    let owners: BTreeSet<u32> = dir.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_dir() && m.uid() >= first).map(|m| m.uid()).collect();
    for uid in owners {
        let Some(home) = home_of(uid) else { continue };
        let Some(name) = home.strip_prefix("/Users/").filter(|n| !n.is_empty() && !n.contains('/') && !n.starts_with('.') && !n.eq_ignore_ascii_case("Shared")) else {
            continue;
        };
        let opened = File::open(paths.users()).and_then(|users| open_at(&users, &cstr(name)?, dir_flags(), 0));
        match opened {
            // somebody else's folder under this account's name is not its home
            Ok(h) if h.metadata().is_ok_and(|m| m.uid() == uid) => once(paths, &uid.to_string(), &h, &home, IN_HOME),
            Ok(_) => log_line(paths, &format!("wrong caches: {home} is not owned by account {uid}, left alone")),
            Err(e) => log_line(paths, &format!("wrong caches: {home}: {e}")),
        }
    }
}

/// `hw.optional.f16c` of the running kernel.
#[cfg(target_os = "macos")]
pub fn f16c() -> Option<u32> {
    let mut v = 0u32;
    let mut len = std::mem::size_of::<u32>();
    let rc = unsafe { libc::sysctlbyname(c"hw.optional.f16c".as_ptr(), (&raw mut v).cast(), &mut len, std::ptr::null_mut(), 0) };
    (rc == 0 && len == std::mem::size_of::<u32>()).then_some(v)
}

#[cfg(not(target_os = "macos"))]
pub fn f16c() -> Option<u32> {
    None
}
