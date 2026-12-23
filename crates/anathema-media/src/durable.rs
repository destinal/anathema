//! Files whose existence can be believed after a power cut: written beside, flushed, renamed, and the folder flushed.
//! Without this a marker can reach the drive before what it speaks for.

use anyhow::{Context, Result};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

/// Replaces `path` with `bytes`: afterwards, whenever the power goes, the old or the new contents are there, never a mix.
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    write_mode(path, bytes, 0o666)
}

/// As [`write`], for its owner only from the first byte on.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    write_mode(path, bytes, 0o600)
}

fn write_mode(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    #[cfg(not(unix))]
    let _ = mode;
    let mut name = path.file_name().context("no file name")?.to_os_string();
    name.push(".new");
    let new = path.with_file_name(name);
    let mut o = OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, mode);
    let mut f = o.open(&new).with_context(|| format!("creating {}", new.display()))?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&new, path).with_context(|| format!("naming {}", path.display()))?;
    flush_folder(path)
}

/// Removes `path`, on the drive too. Nothing to remove is fine.
pub fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => flush_folder(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("removing {}", path.display())),
    }
}

fn flush_folder(of: &Path) -> Result<()> {
    // Windows has no handle to flush a folder with
    #[cfg(unix)]
    File::open(of.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))?.sync_all()?;
    #[cfg(not(unix))]
    let _ = of;
    Ok(())
}

/// Everything written so far to the file system `dir` is on. An error means something did not reach the drive.
pub fn flush_all(dir: &Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let f = File::open(dir)?;
        if unsafe { libc::syncfs(f.as_raw_fd()) } != 0 {
            return Err(std::io::Error::last_os_error()).with_context(|| format!("flushing {}", dir.display()));
        }
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    unsafe {
        libc::sync()
    };
    let _ = dir;
    Ok(())
}

const BOOT: &str = ".boot";

fn boot_id() -> Option<String> {
    Some(std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?.trim().to_string())
}

/// Whether the PC was started again since [`seen_this_start`] was last called for `dir`: what was not flushed then may
/// be gone or half there, whatever the names say. A folder without the note, or a PC that doesn't say: not known, false.
pub fn restarted(dir: &Path) -> bool {
    match (std::fs::read_to_string(dir.join(BOOT)), boot_id()) {
        (Ok(then), Some(now)) => then.trim() != now,
        _ => false,
    }
}

/// Notes this start of the PC in `dir`, once what `restarted` made necessary is done.
pub fn seen_this_start(dir: &Path) -> Result<()> {
    match boot_id() {
        Some(id) => write(&dir.join(BOOT), id.as_bytes()),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_whole_files_and_knows_another_start() {
        let d = std::env::temp_dir().join(format!("anathema-durable-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        write(&d.join("a"), b"one").unwrap();
        write(&d.join("a"), b"two").unwrap();
        assert_eq!(std::fs::read(d.join("a")).unwrap(), b"two");
        assert!(!d.join("a.new").exists());
        remove(&d.join("a")).unwrap();
        remove(&d.join("a")).unwrap();
        flush_all(&d).unwrap();
        assert!(!restarted(&d), "never noted: not known");
        seen_this_start(&d).unwrap();
        assert!(!restarted(&d));
        if boot_id().is_some() {
            std::fs::write(d.join(BOOT), "another start").unwrap();
            assert!(restarted(&d));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
