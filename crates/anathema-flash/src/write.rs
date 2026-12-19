//! Image to drive, then drive back to image. The image is hashed before the first byte is written (the caller names
//! the digest it must have), hashed again while it is written, and then read back from the drive and hashed a third
//! time. Only if all three agree is the drive reported as written.

use crate::event::{Event, Failure, Sink};
use crate::platform;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Bytes per write. A multiple of every sector size in use, which raw devices on Windows and macOS require.
pub const CHUNK: usize = 4 << 20;
/// Block devices take whole sectors; the last chunk of an image is padded to this.
pub const SECTOR: usize = 4096;

/// A write handle that can be forced to the media.
pub trait WriteSync: Write {
    fn sync(&mut self) -> io::Result<()>;
}

impl WriteSync for File {
    fn sync(&mut self) -> io::Result<()> {
        platform::flush_to_media(self)
    }
}

/// Where the image goes. Real drives and files implement it; tests add one that damages what it is given.
pub trait Dest {
    fn is_device(&self) -> bool;
    fn name(&self) -> String;
    /// positioned at the start, big enough for `len` bytes
    fn open_write(&self, len: u64) -> io::Result<Box<dyn WriteSync>>;
    fn open_read(&self) -> io::Result<Box<dyn Read>>;
    /// after a good write and read back
    fn finish(&self) {}
}

/// A drive: `path` is `/dev/sdb`, `/dev/rdisk4` or `\\.\PhysicalDrive2`.
pub struct Device {
    pub path: PathBuf,
    pub label: String,
}

impl Dest for Device {
    fn is_device(&self) -> bool {
        true
    }
    fn name(&self) -> String {
        self.label.clone()
    }
    fn open_write(&self, _len: u64) -> io::Result<Box<dyn WriteSync>> {
        Ok(Box::new(platform::open_for_write(&self.path, true)?))
    }
    fn open_read(&self) -> io::Result<Box<dyn Read>> {
        Ok(Box::new(platform::open_for_read(&self.path, true)?))
    }
    fn finish(&self) {
        if let Ok(f) = File::open(&self.path) {
            platform::reread_table(&f);
        }
    }
}

/// A plain file standing in for a drive: CI and tests, or making a copy of the image.
pub struct FileDest {
    pub path: PathBuf,
}

impl Dest for FileDest {
    fn is_device(&self) -> bool {
        false
    }
    fn name(&self) -> String {
        self.path.display().to_string()
    }
    fn open_write(&self, len: u64) -> io::Result<Box<dyn WriteSync>> {
        let f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&self.path)?;
        if f.metadata()?.len() < len {
            f.set_len(len)?;
        }
        Ok(Box::new(f))
    }
    fn open_read(&self) -> io::Result<Box<dyn Read>> {
        Ok(Box::new(platform::open_for_read(&self.path, false)?))
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

struct Throttle(Instant);

impl Throttle {
    fn new() -> Throttle {
        Throttle(Instant::now() - Duration::from_secs(1))
    }
    fn due(&mut self) -> bool {
        if self.0.elapsed() >= Duration::from_millis(200) {
            self.0 = Instant::now();
            true
        } else {
            false
        }
    }
}

fn io_failure(what: &str, e: io::Error) -> Failure {
    let hint = match e.kind() {
        io::ErrorKind::PermissionDenied => "Run it as administrator (or with sudo). Close anything that is using the drive.".to_string(),
        _ if e.raw_os_error() == Some(16) => "Something still has the drive open. Close it, or unplug the drive and plug it in again.".to_string(),
        _ => "Unplug the drive, plug it in again and try once more. If it keeps failing, try another drive or port.".to_string(),
    };
    Failure::new("io", format!("{what}: {e}"), hint)
}

/// Reads `want` bytes of `r` and returns their SHA-256.
fn hash_prefix(r: &mut dyn Read, want: u64, mut on_bytes: impl FnMut(u64)) -> io::Result<String> {
    let mut h = Sha256::new();
    let mut left = want;
    let mut buf = vec![0u8; CHUNK];
    while left > 0 {
        let n = r.read(&mut buf[..(left as usize).min(CHUNK)])?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the drive ended before the image did"));
        }
        h.update(&buf[..n]);
        left -= n as u64;
        on_bytes(n as u64);
    }
    Ok(hex(&h.finalize()))
}

/// A reader that hashes and counts what passes through it.
struct Tee<R> {
    inner: R,
    h: Sha256,
    n: u64,
}

impl<R: Read> Read for Tee<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let k = self.inner.read(b)?;
        self.h.update(&b[..k]);
        self.n += k as u64;
        Ok(k)
    }
}

pub fn is_zstd(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "zst")
}

/// The image as it goes on the drive: the file itself, or its zstd stream unpacked.
pub fn open_image(path: &Path) -> io::Result<Box<dyn Read>> {
    let f = File::open(path)?;
    if is_zstd(path) {
        let d = ruzstd::StreamingDecoder::new(io::BufReader::with_capacity(1 << 20, f)).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("the image is not valid zstd: {e}")))?;
        Ok(Box::new(d))
    } else {
        Ok(Box::new(f))
    }
}

/// What a pass over the image file found.
#[derive(Debug, Clone, PartialEq)]
pub struct Scan {
    /// SHA-256 of the file (what the signed sums list)
    pub file_sha: String,
    /// length and SHA-256 of what goes on the drive (the same, for a raw image)
    pub raw_len: u64,
    pub raw_sha: String,
}

/// Reads the whole file once: hashes it, and when it is zstd also unpacks it to learn the length and hash of the
/// image inside. Nothing is written anywhere.
pub fn scan(image: &Path, mut on_progress: impl FnMut(u64, u64)) -> io::Result<Scan> {
    let file_len = image.metadata()?.len();
    let mut tee = Tee { inner: io::BufReader::with_capacity(1 << 20, File::open(image)?), h: Sha256::new(), n: 0 };
    let (raw_len, raw_sha) = if is_zstd(image) {
        let mut d = ruzstd::StreamingDecoder::new(&mut tee).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("the image is not valid zstd: {e}")))?;
        let (mut h, mut n, mut buf) = (Sha256::new(), 0u64, vec![0u8; CHUNK]);
        let mut t = Throttle::new();
        loop {
            let k = d.read(&mut buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("unpacking the image: {e}")))?;
            if k == 0 {
                break;
            }
            h.update(&buf[..k]);
            n += k as u64;
            if t.due() {
                on_progress(d.get_ref().n, file_len);
            }
        }
        drop(d);
        // whatever follows the frame still belongs to the file
        io::copy(&mut tee, &mut io::sink())?;
        (n, hex(&h.finalize()))
    } else {
        let mut t = Throttle::new();
        let mut buf = vec![0u8; CHUNK];
        loop {
            let k = tee.read(&mut buf)?;
            if k == 0 {
                break;
            }
            if t.due() {
                on_progress(tee.n, file_len);
            }
        }
        (tee.n, String::new())
    };
    let file_sha = hex(&tee.h.finalize());
    let raw_sha = if raw_sha.is_empty() { file_sha.clone() } else { raw_sha };
    on_progress(file_len, file_len);
    Ok(Scan { file_sha, raw_len, raw_sha })
}

/// Writes `image` (raw, or `.zst`) to `dest` and verifies it from the drive. `want_sha` is the SHA-256 of the image
/// file, the digest the signed sums list.
pub fn write_verified(image: &Path, want_sha: &str, dest: &dyn Dest, out: &mut dyn Sink) -> Result<(), Failure> {
    // 1. the file is the one that was signed, and what is in it, before the drive is touched
    out.emit(Event::Step { id: "verify-image", title: "Checking the image".into() });
    let sc = {
        let out2 = &mut *out;
        scan(image, |done, total| out2.emit(Event::Progress { done, total, unit: "bytes" })).map_err(|e| io_failure("reading the image", e))?
    };
    if sc.file_sha != want_sha.to_ascii_lowercase() {
        return Err(Failure::new("image-hash", "The image does not match its checksum. Nothing was written.", "Download it again."));
    }
    let (len, have) = (sc.raw_len, sc.raw_sha);
    if len == 0 {
        return Err(Failure::new("image", "The image is empty.", "Download it again."));
    }

    // 2. write
    out.emit(Event::Step { id: "write", title: format!("Writing to {}", dest.name()) });
    let mut src = open_image(image).map_err(|e| io_failure("opening the image", e))?;
    let padded = if dest.is_device() { len.div_ceil(SECTOR as u64) * SECTOR as u64 } else { len };
    let mut w = dest.open_write(padded).map_err(|e| io_failure(&format!("opening {}", dest.name()), e))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let (mut written, mut t) = (0u64, Throttle::new());
    out.emit(Event::Progress { done: 0, total: len, unit: "bytes" });
    while written < len {
        let n = read_full(&mut src, &mut buf[..(len - written).min(CHUNK as u64) as usize]).map_err(|e| io_failure("reading the image", e))?;
        if n == 0 {
            return Err(Failure::new("image", "The image got shorter while it was being written.", "Download it again."));
        }
        h.update(&buf[..n]);
        let mut upto = n;
        if dest.is_device() && n % SECTOR != 0 {
            upto = n.div_ceil(SECTOR) * SECTOR;
            buf[n..upto].fill(0);
        }
        w.write_all(&buf[..upto]).map_err(|e| io_failure(&format!("writing to {}", dest.name()), e))?;
        written += n as u64;
        if t.due() {
            out.emit(Event::Progress { done: written, total: len, unit: "bytes" });
        }
    }
    if hex(&h.finalize()) != have {
        return Err(Failure::new("image-changed", "The image changed while it was being written.", "Download it again."));
    }
    w.flush().map_err(|e| io_failure("finishing the write", e))?;
    w.sync().map_err(|e| io_failure("flushing the drive", e))?;
    drop(w);
    out.emit(Event::Progress { done: len, total: len, unit: "bytes" });

    // 3. read back from the drive
    out.emit(Event::Step { id: "readback", title: "Checking what was written".into() });
    let mut r = dest.open_read().map_err(|e| io_failure(&format!("opening {} to check it", dest.name()), e))?;
    let (mut done, mut t) = (0u64, Throttle::new());
    let back = hash_prefix(&mut r, len, |n| {
        done += n;
        if t.due() {
            out.emit(Event::Progress { done, total: len, unit: "bytes" });
        }
    })
    .map_err(|e| io_failure(&format!("reading back {}", dest.name()), e))?;
    if back != have {
        return Err(Failure::new(
            "readback",
            "What is on the drive is not the image. The drive may be failing.",
            "Do not use this drive. Try another one, or another USB port.",
        ));
    }
    out.emit(Event::Progress { done: len, total: len, unit: "bytes" });
    dest.finish();
    out.emit(Event::Log(format!("{len} bytes written to {} and read back identical", dest.name())));
    Ok(())
}

fn read_full(r: &mut dyn Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        let k = r.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    Ok(n)
}
