//! Pulls the kernel and the kexts out of a KDK dmg: UDIF > HFS+ > KernelDebugKit.pkg (xar) >
//! KDK.pkg/Payload (pbzx) > cpio, writing only what the kext linker needs.

use super::{cpio, hfs::Hfs, pbzx::Pbzx, pin::KERNEL_PATH, udif::Udif, xar::Xar};
use crate::readat::{FileAt, ReadAt};
use anyhow::{bail, ensure, Context, Result};
use sha2::Digest;
use std::io::Read;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// Written last, so a folder holding it was extracted completely.
pub const MARKER: &str = ".anathema-extracted";
const PKG: &str = "KernelDebugKit.pkg";
const PAYLOAD: &str = "KDK.pkg/Payload";
const EXTENSIONS: &str = "System/Library/Extensions/";

#[derive(Debug, Clone, Default)]
pub struct ExtractReport {
    pub files: u64,
    pub bytes: u64,
    /// Longest relative path written, in characters (Windows path length budget).
    pub longest_path: usize,
}

/// The kernel, and regular files inside a `.kext` (but not a `.dSYM`) under the Extensions
/// folder. Paths with empty, `.` or `..` components or backslashes are never accepted.
pub fn wanted(name: &str) -> bool {
    if name.contains('\\') || name.split('/').any(|c| c.is_empty() || c == "." || c == "..") {
        return false;
    }
    if name == KERNEL_PATH {
        return true;
    }
    // ANATHEMA_KDK_DSYM=1 also keeps the kernel's debug symbols and xnu's lldb macros, for debugging a
    // running kernel through QEMU's gdbstub (lldb: target create kernel; gdb-remote 1234). Off by default:
    // the build needs neither, and they are most of the KDK.
    if std::env::var_os("ANATHEMA_KDK_DSYM").is_some_and(|v| v == "1") && name.starts_with("System/Library/Kernels/") {
        return true;
    }
    let Some(rest) = name.strip_prefix(EXTENSIONS) else { return false };
    let parts: Vec<&str> = rest.split('/').collect();
    let dirs = &parts[..parts.len() - 1];
    dirs.iter().any(|c| c.ends_with(".kext")) && !dirs.iter().any(|c| c.ends_with(".dSYM"))
}

fn is_empty_dir(p: &Path) -> Result<bool> {
    Ok(std::fs::read_dir(p)?.next().is_none())
}

/// Extracts into `out`, which must not exist yet or be an empty folder. `progress` gets
/// (compressed payload bytes read, payload size).
pub fn extract(dmg: &Path, out: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<ExtractReport> {
    if out.exists() && !is_empty_dir(out).with_context(|| format!("reading {}", out.display()))? {
        bail!("{} is not empty; extract needs a new folder", out.display());
    }
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    let file: Arc<dyn ReadAt + Send + Sync> = Arc::new(FileAt::open(dmg).with_context(|| format!("opening {}", dmg.display()))?);
    let udif = Udif::open(file).context("reading the dmg")?;
    let part: Arc<dyn ReadAt + Send + Sync> = Arc::new(udif.open_partition(udif.find_hfs()?)?);
    let hfs = Hfs::open(part).context("reading the dmg's HFS+ volume")?;
    let pkg: Arc<dyn ReadAt + Send + Sync> = Arc::new(hfs.open_file(PKG)?);
    let xar = Xar::open(pkg).with_context(|| format!("reading {PKG}"))?;
    let payload = xar.file(PAYLOAD)?;
    let total = payload.length;
    // more than 8 xz workers buys little and costs 2 x 16 MiB of buffers each
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    let stream = Pbzx::new(xar.reader(&payload)?, threads)?;
    let consumed = stream.consumed();
    let mut report = ExtractReport::default();
    cpio::for_each(stream, |e, body| {
        progress(consumed.load(Ordering::Relaxed), total);
        if e.mode & 0o170000 != 0o100000 || !wanted(&e.name) {
            return Ok(());
        }
        let dest = out.join(&e.name);
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let tmp = dest.with_extension("anathema-tmp");
        let mut w = BufWriter::new(std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?);
        let n = std::io::copy(body, &mut w)?;
        w.flush()?;
        drop(w);
        if n != e.size {
            bail!("{}: wrote {n} of {} bytes", e.name, e.size);
        }
        std::fs::rename(&tmp, &dest).with_context(|| format!("renaming {}", tmp.display()))?;
        report.files += 1;
        report.bytes += n;
        report.longest_path = report.longest_path.max(e.name.chars().count());
        Ok(())
    })?;
    progress(total, total);
    if !out.join(KERNEL_PATH).exists() && report.files == 0 {
        bail!("the KDK payload had no kernel or kexts");
    }
    std::fs::write(out.join(MARKER), format!("files {}\nbytes {}\n", report.files, report.bytes))?;
    Ok(report)
}

/// Records every read that reaches the dmg (which dmg bytes a read of the payload costs).
struct Spy {
    inner: Arc<dyn ReadAt + Send + Sync>,
    log: std::sync::Mutex<Vec<(u64, u64)>>,
}

impl ReadAt for Spy {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read_at(offset, buf)?;
        self.log.lock().unwrap().push((offset, offset + n as u64));
        Ok(n)
    }
    fn len(&self) -> u64 {
        self.inner.len()
    }
}

fn merged(mut v: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    v.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::new();
    for (a, b) in v {
        match out.last_mut() {
            Some((_, e)) if a <= *e => *e = (*e).max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The dmg's KernelDebugKit.pkg and its Payload member: (the pkg file, payload offset, payload length).
fn payload_of(dmg: Arc<dyn ReadAt + Send + Sync>) -> Result<(Arc<dyn ReadAt + Send + Sync>, u64, u64)> {
    let udif = Udif::open(dmg).context("reading the dmg")?;
    let part: Arc<dyn ReadAt + Send + Sync> = Arc::new(udif.open_partition(udif.find_hfs()?)?);
    let hfs = Hfs::open(part).context("reading the dmg's HFS+ volume")?;
    let pkg: Arc<dyn ReadAt + Send + Sync> = Arc::new(hfs.open_file(PKG)?);
    let xar = Xar::open(pkg.clone()).with_context(|| format!("reading {PKG}"))?;
    let p = xar.file(PAYLOAD)?;
    ensure!(p.encoding == "application/octet-stream", "{PAYLOAD} is stored as {}", p.encoding);
    Ok((pkg, p.offset, p.length))
}

/// The chunk index of a KDK dmg: for every pbzx chunk of its payload, the SHA-256 of its stored bytes, whether a
/// kernel or kext file ([`wanted`]) has bytes in it, where its first cpio header starts, and which dmg bytes
/// reading it touches. Reads the whole dmg once.
pub fn make_index(dmg: &Path, build: &str) -> Result<crate::chunkindex::Index> {
    use crate::chunkindex::{Chunk, Index};
    let file: Arc<dyn ReadAt + Send + Sync> = Arc::new(FileAt::open(dmg).with_context(|| format!("opening {}", dmg.display()))?);
    let spy = Arc::new(Spy { inner: file.clone(), log: Default::default() });
    let (pkg, poff, plen) = payload_of(spy.clone())?;
    let meta = merged(std::mem::take(&mut *spy.log.lock().unwrap()));
    // the chunk table, walked once here so the installer never has to
    let head = pkg.read_vec(poff, 12)?;
    ensure!(&head[..4] == b"pbzx", "{PAYLOAD} is not pbzx");
    let (mut pos, mut chunks) = (12u64, Vec::new());
    while pos < plen {
        let h = pkg.read_vec(poff + pos, 16)?;
        let len = u64::from_be_bytes(h[..8].try_into().unwrap());
        let stored = u64::from_be_bytes(h[8..].try_into().unwrap());
        ensure!(pos + 16 + stored <= plen, "pbzx chunk runs past the payload");
        let d = pkg.read_vec(poff + pos + 16, stored as usize)?;
        chunks.push(Chunk { head: pos, stored, len, need: false, sha256: sha2::Sha256::digest(&d).into(), resync: None, ranges: Vec::new() });
        pos += 16 + stored;
    }
    // every cpio entry's place in the decoded stream (entries follow each other with no gaps)
    let payload: Arc<dyn ReadAt + Send + Sync> = Arc::new(crate::readat::ArcSection { inner: pkg.clone(), start: poff, size: plen });
    let stream = Pbzx::new(crate::readat::ArcRead::new(payload, 0, plen), 8)?;
    let pos = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let counted = crate::readat::CountRead::new(stream, pos.clone());
    let mut entries: Vec<(u64, u64, bool)> = Vec::new();
    let mut end = 0u64;
    cpio::for_each(counted, |e, _| {
        let body = pos.load(Ordering::Relaxed);
        let want = e.mode & 0o170000 == 0o100000 && wanted(&e.name);
        entries.push((end, body + e.size, want));
        end = body + e.size;
        Ok(())
    })?;
    let mut lit = 0u64;
    for c in &mut chunks {
        let (a, b) = (lit, lit + c.len);
        c.need = entries.iter().any(|&(s, e, w)| w && s < b && e > a);
        c.resync = entries.iter().map(|x| x.0).find(|&s| s >= a && s < b).map(|s| s - a);
        lit = b;
    }
    // which dmg bytes each chunk costs (a fresh stack each time: no caches in between)
    for c in &mut chunks {
        let spy = Arc::new(Spy { inner: file.clone(), log: Default::default() });
        let (pkg, poff, _) = payload_of(spy.clone())?;
        spy.log.lock().unwrap().clear();
        pkg.read_vec(poff + c.head, (16 + c.stored) as usize)?;
        c.ranges = merged(std::mem::take(&mut *spy.log.lock().unwrap()));
    }
    let size = std::fs::metadata(dmg)?.len();
    let member = dmg.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Index { kind: "kdk".into(), build: build.into(), member, size, skip: Vec::new(), meta, payload: Some((poff, plen)), chunks })
}

/// The dmg ranges an indexed extraction reads: the way to the payload and the needed chunks.
pub fn index_plan(ix: &crate::chunkindex::Index) -> Vec<(u64, u64)> {
    let mut v = ix.meta.clone();
    for c in ix.chunks.iter().filter(|c| c.need) {
        v.extend(c.ranges.iter().copied());
    }
    merged(v)
}

/// [`extract`] from a KDK read at random offsets (a download store), reading only the chunks the index marks as
/// needed, each checked against the index's SHA-256 before it is decoded. Same files as [`extract`].
pub fn extract_indexed(dmg: Arc<dyn ReadAt + Send + Sync>, ix: &crate::chunkindex::Index, out: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<ExtractReport> {
    ensure!(dmg.len() == ix.size, "the KDK is {} bytes, its chunk index is for {}", dmg.len(), ix.size);
    if out.exists() && !is_empty_dir(out)? {
        bail!("{} is not empty; extract needs a new folder", out.display());
    }
    std::fs::create_dir_all(out)?;
    let (pkg, poff, plen) = payload_of(dmg)?;
    ensure!(ix.payload == Some((poff, plen)), "the KDK's payload is not where its chunk index says");
    let total: u64 = ix.chunks.iter().filter(|c| c.need).map(|c| c.stored).sum();
    let mut done = 0u64;
    let mut report = ExtractReport::default();
    let mut i = 0;
    while i < ix.chunks.len() {
        if !ix.chunks[i].need {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < ix.chunks.len() && ix.chunks[j].need {
            j += 1;
        }
        // chunks i..j are one run: a pbzx stream of their own, checked chunk by chunk, read from the first cpio
        // header in chunk i to the end of chunk j - 1
        let resync = ix.chunks[i].resync.context("chunk index: a needed run starts in a chunk without a cpio header")?;
        let mut raw = b"pbzx".to_vec();
        raw.extend((16u64 << 20).to_be_bytes());
        for c in &ix.chunks[i..j] {
            let d = pkg.read_vec(poff + c.head, (16 + c.stored) as usize)?;
            ensure!(u64::from_be_bytes(d[..8].try_into().unwrap()) == c.len && u64::from_be_bytes(d[8..16].try_into().unwrap()) == c.stored, "pbzx chunk at {} is not what the chunk index says", c.head);
            ensure!(sha2::Sha256::digest(&d[16..])[..] == c.sha256[..], "pbzx chunk at {} does not match the chunk index's SHA-256", c.head);
            raw.extend(d);
            done += c.stored;
            progress(done, total);
        }
        let mut r = std::io::BufReader::with_capacity(1 << 20, Pbzx::new(std::io::Cursor::new(raw), 8)?);
        std::io::copy(&mut (&mut r).take(resync), &mut std::io::sink())?;
        loop {
            let mut h = [0u8; 76];
            if read_full(&mut r, &mut h)? < 76 {
                break;
            }
            ensure!(&h[..6] == b"070707", "chunk index: no cpio header where it says");
            let oct = |a: usize, b: usize| u64::from_str_radix(std::str::from_utf8(&h[a..b]).unwrap_or("x"), 8).context("bad cpio header");
            let (mode, namesize, size) = (oct(18, 24)? as u32, oct(59, 65)? as usize, oct(65, 76)?);
            let mut name = vec![0u8; namesize];
            if read_full(&mut r, &mut name)? < namesize {
                break;
            }
            let name = String::from_utf8_lossy(&name[..namesize.saturating_sub(1)]).into_owned();
            if name == "TRAILER!!!" {
                break;
            }
            let name = name.strip_prefix("./").unwrap_or(&name).to_string();
            let keep = mode & 0o170000 == 0o100000 && wanted(&name);
            let mut body = (&mut r).take(size);
            if !keep {
                if std::io::copy(&mut body, &mut std::io::sink())? < size {
                    break; // an entry the run ends inside: not one the build needs
                }
                continue;
            }
            let dest = out.join(&name);
            if let Some(dir) = dest.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = dest.with_extension("anathema-tmp");
            let mut w = BufWriter::new(std::fs::File::create(&tmp)?);
            let n = std::io::copy(&mut body, &mut w)?;
            w.flush()?;
            drop(w);
            ensure!(n == size, "{name}: the needed chunks end inside it (chunk index wrong)");
            std::fs::rename(&tmp, &dest)?;
            report.files += 1;
            report.bytes += n;
            report.longest_path = report.longest_path.max(name.chars().count());
        }
        i = j;
    }
    if !out.join(KERNEL_PATH).exists() {
        bail!("the indexed KDK extraction found no kernel");
    }
    std::fs::write(out.join(MARKER), format!("files {}\nbytes {}\n", report.files, report.bytes))?;
    Ok(report)
}

fn read_full(r: &mut impl std::io::Read, buf: &mut [u8]) -> Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        let n = r.read(&mut buf[got..])?;
        if n == 0 {
            break;
        }
        got += n;
    }
    Ok(got)
}
