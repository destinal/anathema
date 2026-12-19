//! The three jobs every front end runs, as the CLI names them:
//!   `disks`  list the drives and say which may be written
//!   `fetch`  get the signed image (no privileges needed)
//!   `write`  write it to the picked drive and check it (administrator)
//! The functions take what they touch from the system through `Env`, so tests can put fakes in its place.

use crate::disks::{self, Disk};
use crate::download::{self, Source};
use crate::event::{Event, Failure, Sink};
use crate::safety::{self, Picked, Policy, Refusal};
use crate::write::{self, Dest, Device};
use crate::NEXT_STEPS;
use std::path::{Path, PathBuf};

pub struct Env<'a> {
    pub list: &'a dyn Fn() -> Result<Vec<Disk>, String>,
    pub release: &'a dyn Fn(&Disk) -> Result<(), String>,
    pub dest: &'a dyn Fn(&Disk) -> Box<dyn Dest>,
}

fn system_dest(d: &Disk) -> Box<dyn Dest> {
    Box::new(Device { path: PathBuf::from(&d.path), label: d.display_name() })
}

impl Env<'static> {
    pub fn system() -> Env<'static> {
        #[cfg(debug_assertions)]
        if let Some(p) = std::env::var_os("ANATHEMA_FLASH_FAKE_DISK").filter(|v| !v.is_empty()) {
            return fake_env(PathBuf::from(p));
        }
        Env { list: &disks::list, release: &disks::release, dest: &system_dest }
    }
}

/// Debug builds only (the release binary has no such switch): `ANATHEMA_FLASH_FAKE_DISK=/path/file` makes the one
/// drive of this machine a plain file, so the apps and the TUI can be driven end to end in CI without hardware or
/// administrator rights. A path that is not a plain file (or does not exist yet) is ignored, so it cannot name a device.
#[cfg(debug_assertions)]
fn fake_env(path: PathBuf) -> Env<'static> {
    fn fake_path() -> Option<PathBuf> {
        let p = PathBuf::from(std::env::var_os("ANATHEMA_FLASH_FAKE_DISK")?);
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_file() => Some(p),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(p),
            _ => None,
        }
    }
    fn list() -> Result<Vec<Disk>, String> {
        let p = fake_path().ok_or("ANATHEMA_FLASH_FAKE_DISK must name a plain file")?;
        Ok(vec![Disk {
            id: "testfile".into(),
            path: p.display().to_string(),
            model: "Test drive (file)".into(),
            size: 16_000_000_000,
            bus: "usb".into(),
            removable: true,
            ..Default::default()
        }])
    }
    fn dest(_: &Disk) -> Box<dyn Dest> {
        Box::new(write::FileDest { path: fake_path().expect("checked by list") })
    }
    let _ = path;
    Env { list: &list, release: &|_| Ok(()), dest: &dest }
}

/// Emits one `disk` event per drive with `ok` (may be written) and, when not, `reason` (a refusal code) and `why`.
pub fn list_disks(env: &Env, policy: &Policy, out: &mut dyn Sink) -> Result<(), Failure> {
    let all = (env.list)().map_err(|e| Failure::new("disks", format!("Could not list the drives: {e}"), "Run it again, or as administrator."))?;
    for d in &all {
        let mut v = d.json();
        match safety::check(d, policy) {
            Ok(()) => v["ok"] = true.into(),
            Err(r) => {
                v["ok"] = false.into();
                v["reason"] = r.code().into();
                v["why"] = r.text().into();
            }
        }
        out.emit(Event::Disk { disk: v });
    }
    Ok(())
}

pub fn refuse(r: Refusal) -> Failure {
    Failure::new(r.code(), r.text(), "Nothing was written.")
}

/// Signed sums, then the image. `version` None asks GitHub for the newest installer release; `base` is a folder or URL
/// that replaces the release address (offline copies, tests).
pub fn fetch(version: Option<&str>, base: Option<&str>, cache: &Path, out: &mut dyn Sink) -> Result<download::Fetched, Failure> {
    let version = match version {
        Some(v) => v.to_string(),
        None => download::latest_version().map_err(|e| Failure::new("release", e, "Check your internet connection."))?,
    };
    let mut src = Source::release(&version);
    if let Some(b) = base {
        src.base = if b.ends_with('/') || !b.starts_with("http") { b.to_string() } else { format!("{b}/") };
    }
    let f = download::fetch(&src, cache, out).map_err(|e| Failure::new("fetch", e, "Check your internet connection and try again."))?;
    out.emit(Event::Fetched { path: f.path.display().to_string(), sha256: f.sha256.clone(), version: f.version.clone() });
    Ok(f)
}

pub struct WriteRequest<'a> {
    pub image: &'a Path,
    pub sha256: &'a str,
    pub picked: Picked,
    /// what the person typed to agree to the erase
    pub confirm: &'a str,
    pub policy: Policy,
}

/// The gate, then unmount, write, read back. The drive is looked up again right here: nothing the front end said
/// earlier is trusted.
pub fn write_disk(env: &Env, req: &WriteRequest, out: &mut dyn Sink) -> Result<(), Failure> {
    out.emit(Event::Step { id: "disks", title: "Checking the drive".into() });
    let fresh = (env.list)().map_err(|e| Failure::new("disks", format!("Could not list the drives: {e}"), "Run it again as administrator."))?;
    let d = safety::gate(&fresh, &req.picked, req.confirm, &req.policy).map_err(refuse)?;
    // a second look at the one drive chosen: a system disk is never written, whatever `gate` was told
    if d.system {
        return Err(refuse(Refusal::System));
    }
    out.emit(Event::Step { id: "unmount", title: "Freeing the drive".into() });
    (env.release)(d).map_err(|e| Failure::new("unmount", format!("Could not free the drive: {e}"), "Close any window showing it, then try again."))?;
    let dest = (env.dest)(d);
    write::write_verified(req.image, req.sha256, dest.as_ref(), out)?;
    out.emit(Event::Next(NEXT_STEPS.iter().map(|s| s.to_string()).collect()));
    out.emit(Event::Done);
    Ok(())
}

/// Same as `write_disk` for a plain file (CI, tests, and making a copy of the image): no drive, no gate.
pub fn write_file(image: &Path, sha256: &str, to: &Path, out: &mut dyn Sink) -> Result<(), Failure> {
    let dest = write::FileDest { path: to.to_path_buf() };
    write::write_verified(image, sha256, &dest, out)?;
    out.emit(Event::Done);
    Ok(())
}
