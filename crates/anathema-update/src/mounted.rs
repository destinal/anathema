//! The boot partition while macOS has it mounted. Its device can't be opened then, but a few small notes for the loader
//! can't wait until somebody ejects it. They are written over in place, through the mount that is there: nothing is
//! created, renamed or cut, and the mount stays as it is.

use std::io;

pub trait Mounted {
    /// None: there is no such file, or it is no plain one, or bigger than `most`.
    fn read(&self, path: &str, most: u64) -> io::Result<Option<Vec<u8>>>;
    /// Writes `new` over the bytes at `at` of a file that has them already. On the disk when it returns.
    fn write_over(&self, path: &str, at: u64, new: &[u8]) -> io::Result<()>;
}

/// The mounted folder itself, held open: whatever is mounted or taken away at its path later, this stays the partition.
#[cfg(unix)]
pub struct Folder(pub std::fs::File);

#[cfg(unix)]
impl Folder {
    /// No step follows a link or leaves the partition.
    fn file(&self, path: &str, write: bool) -> io::Result<Option<std::fs::File>> {
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::unix::fs::MetadataExt;
        let device = self.0.metadata()?.dev();
        let mut at = self.0.try_clone()?;
        let mut parts = path.split('/').peekable();
        while let Some(name) = parts.next() {
            let last = parts.peek().is_none();
            let how = match (last, write) {
                (false, _) => libc::O_RDONLY | libc::O_DIRECTORY,
                (true, false) => libc::O_RDONLY | libc::O_NONBLOCK,
                (true, true) => libc::O_RDWR | libc::O_NONBLOCK,
            };
            if name.is_empty() || name == ".." {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let c = std::ffi::CString::new(name)?;
            // SAFETY: an open folder and a string that ends in a zero
            let fd = unsafe { libc::openat(at.as_raw_fd(), c.as_ptr(), how | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
            if fd < 0 {
                let e = io::Error::last_os_error();
                return if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)) { Ok(None) } else { Err(e) };
            }
            // SAFETY: a descriptor nobody else has
            at = unsafe { std::fs::File::from_raw_fd(fd) };
            let m = at.metadata()?;
            // something else can be mounted on a folder of it
            if m.dev() != device || last && !m.is_file() {
                return Ok(None);
            }
        }
        Ok(Some(at))
    }
}

#[cfg(unix)]
impl Mounted for Folder {
    fn read(&self, path: &str, most: u64) -> io::Result<Option<Vec<u8>>> {
        use std::io::Read;
        let Some(f) = self.file(path, false)? else { return Ok(None) };
        let mut b = Vec::new();
        f.take(most + 1).read_to_end(&mut b)?;
        Ok((b.len() as u64 <= most).then_some(b))
    }

    fn write_over(&self, path: &str, at: u64, new: &[u8]) -> io::Result<()> {
        use std::os::unix::fs::FileExt;
        let f = self.file(path, true)?.ok_or(io::ErrorKind::NotFound)?;
        let len = f.metadata()?.len();
        if at.checked_add(new.len() as u64).is_none_or(|end| end > len) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        f.write_all_at(new, at)?;
        // F_FULLFSYNC on macOS: past the drive's own cache too
        f.sync_all()?;
        let mut back = vec![0; new.len()];
        f.read_exact_at(&mut back, at)?;
        if back != new { Err(io::Error::other("it did not read back correctly")) } else { Ok(()) }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;

    fn folder(name: &str) -> (std::path::PathBuf, Folder) {
        let d = std::env::temp_dir().join(format!("anathema-mounted-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("anathema")).unwrap();
        fs::write(d.join("anathema/note"), b"0123456789").unwrap();
        let f = Folder(fs::File::open(&d).unwrap());
        (d, f)
    }

    #[test]
    fn a_note_is_written_over_in_place() {
        use std::os::unix::fs::MetadataExt;
        let (d, f) = folder("over");
        let inode = fs::metadata(d.join("anathema/note")).unwrap().ino();
        f.write_over("anathema/note", 2, b"ab").unwrap();
        assert_eq!(f.read("anathema/note", 10).unwrap().unwrap(), b"01ab456789");
        assert_eq!(fs::metadata(d.join("anathema/note")).unwrap().ino(), inode);
        // never longer, never new
        assert!(f.write_over("anathema/note", 9, b"ab").is_err());
        assert!(f.write_over("anathema/note", u64::MAX, b"ab").is_err());
        assert_eq!(f.write_over("anathema/other", 0, b"").unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(f.read("anathema/other", 10).unwrap(), None);
        assert_eq!(f.read("anathema/note", 9).unwrap(), None);
        assert_eq!(fs::read_dir(d.join("anathema")).unwrap().count(), 1);
        fs::remove_dir_all(&d).unwrap();
    }

    /// Whoever can write to the mount must not lead the service, which is root, to a file elsewhere.
    #[test]
    fn a_link_is_not_followed() {
        let (d, f) = folder("link");
        fs::write(d.join("outside"), b"outside").unwrap();
        std::os::unix::fs::symlink(d.join("outside"), d.join("anathema/link")).unwrap();
        std::os::unix::fs::symlink(d.join("anathema"), d.join("by-link")).unwrap();
        for p in ["anathema/link", "by-link/note", "anathema"] {
            assert_eq!(f.read(p, 100).unwrap(), None, "{p}");
        }
        assert!(f.write_over("anathema/link", 0, b"x").is_err() && f.write_over("by-link/note", 0, b"x").is_err());
        assert!(f.read("anathema/../outside", 100).is_err() && f.read("/etc/hosts", 1 << 20).is_err());
        assert_eq!(fs::read(d.join("outside")).unwrap(), b"outside");
        fs::remove_dir_all(&d).unwrap();
    }
}
