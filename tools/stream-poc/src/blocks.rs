//! A remote file read at random offsets: fixed or chunk-list blocks, fetched with HTTP range requests, verified
//! against Apple's chunk list when there is one, kept in a persistent block store (so a run that stops resumes
//! where it was), with an in-memory LRU on top. A local backend simulates the same requests over a file on disk,
//! so the byte and request counts of a plan can be measured without downloading anything.

use anathema_media::readat::{FileAt, ReadAt};
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub trait Backend: Send + Sync {
    fn len(&self) -> u64;
    /// Exactly `len` bytes from `off`.
    fn fetch(&self, off: u64, len: u64) -> Result<Vec<u8>>;
    /// Extra cost a simulation adds per request (none for a real one).
    fn simulated(&self) -> bool {
        false
    }
}

/// Apple's CDN (swcdn.apple.com) answers byte ranges but ignores If-Range: a changed object would come back as a
/// 206 of the new bytes. If-Match is honoured (412), so the ETag is pinned with it. Multi-range requests come back
/// as the first range only, so every request is one range and its Content-Range is checked.
pub struct Http {
    client: reqwest::blocking::Client,
    url: String,
    len: u64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

const ATTEMPTS: u32 = 6;

impl Http {
    pub fn open(url: &str) -> Result<Http> {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(300))
            .user_agent("anathema-stream-poc/0.1")
            .pool_max_idle_per_host(32)
            .build()?;
        let r = client.get(url).header("Range", "bytes=0-0").header("Accept-Encoding", "identity").send()?.error_for_status()?;
        ensure!(r.status().as_u16() == 206, "{} does not serve byte ranges ({})", host(url), r.status());
        let h = r.headers();
        let s = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
        let len = s("content-range").and_then(|v| v.rsplit('/').next()?.parse().ok()).context("no Content-Range total")?;
        // the final URL: a GitHub release asset redirects to a signed URL that expires, so the original is kept and
        // the redirect is followed on every request
        Ok(Http { etag: s("etag"), last_modified: s("last-modified"), client, url: url.to_string(), len })
    }
}

/// Only the host, so logs never carry a signed query string.
pub fn host(url: &str) -> &str {
    url.split('/').nth(2).unwrap_or("?")
}

impl Backend for Http {
    fn len(&self) -> u64 {
        self.len
    }
    fn fetch(&self, off: u64, len: u64) -> Result<Vec<u8>> {
        let end = off + len - 1;
        let mut last = None;
        for attempt in 0..ATTEMPTS {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(500 << attempt.min(5)));
            }
            let mut req = self.client.get(&self.url).header("Range", format!("bytes={off}-{end}")).header("Accept-Encoding", "identity");
            if let Some(e) = &self.etag {
                req = req.header("If-Match", e);
            }
            let r = (|| -> Result<Vec<u8>> {
                let r = req.send()?;
                match r.status().as_u16() {
                    206 => {}
                    412 => bail!("the file changed on the server (ETag no longer {:?}): start over", self.etag),
                    s => bail!("range answered {s}"),
                }
                let want = format!("bytes {off}-{end}/{}", self.len);
                let got = r.headers().get("content-range").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                ensure!(got == want, "asked for {want}, got {got:?}");
                let b = r.bytes()?;
                ensure!(b.len() as u64 == len, "short range: {} of {len}", b.len());
                Ok(b.to_vec())
            })();
            match r {
                Ok(v) => return Ok(v),
                Err(e) if e.to_string().contains("file changed") => return Err(e),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap()).with_context(|| format!("bytes {off}-{end} from {}", host(&self.url)))
    }
}

/// A local copy standing in for the remote file: same offsets, no network.
pub struct Local(pub FileAt);

impl Backend for Local {
    fn len(&self) -> u64 {
        self.0.len()
    }
    fn fetch(&self, off: u64, len: u64) -> Result<Vec<u8>> {
        Ok(self.0.read_vec(off, len as usize)?)
    }
    fn simulated(&self) -> bool {
        true
    }
}

/// InstallAssistant.pkg coordinates with SharedSupport.dmg (the 18 GB member) served from a local copy and the rest
/// (xar header, TOC, the 15 MB installer app) from the server: exact pkg offsets, so chunk-list alignment and
/// request counts are the real ones, without downloading the dmg.
pub struct Hybrid {
    pub remote: Http,
    pub local: FileAt,
    pub local_at: u64,
}

impl Backend for Hybrid {
    fn len(&self) -> u64 {
        self.remote.len
    }
    fn fetch(&self, off: u64, len: u64) -> Result<Vec<u8>> {
        let (a, b) = (self.local_at, self.local_at + self.local.len());
        if off >= a && off + len <= b {
            return Ok(self.local.read_vec(off - a, len as usize)?);
        }
        if off + len <= a || off >= b {
            return self.remote.fetch(off, len);
        }
        // straddles: piece it together
        let mut v = Vec::with_capacity(len as usize);
        let mut pos = off;
        while pos < off + len {
            let (stop, local) = if pos < a { (a.min(off + len), false) } else if pos < b { (b.min(off + len), true) } else { (off + len, false) };
            if local {
                v.extend(self.local.read_vec(pos - a, (stop - pos) as usize)?);
            } else {
                v.extend(self.remote.fetch(pos, stop - pos)?);
            }
            pos = stop;
        }
        Ok(v)
    }
    fn simulated(&self) -> bool {
        true
    }
}

/// `integrityDataV1` (CNKL): one (length, SHA-256) per consecutive chunk of the pkg (10 MiB each for 26C62).
pub fn chunklist(d: &[u8], size: u64) -> Result<Vec<(u64, u32, [u8; 32])>> {
    ensure!(d.len() >= 36 && &d[..4] == b"CNKL", "not a chunk list");
    let word = |at: usize| u64::from_le_bytes(d[at..at + 8].try_into().unwrap()) as usize;
    let (count, offset) = (word(12), word(20));
    let entries = d.get(offset..offset + count * 36).context("chunk list cut short")?;
    let mut at = 0u64;
    let mut out = Vec::with_capacity(count);
    for e in entries.chunks_exact(36) {
        let len = u32::from_le_bytes(e[..4].try_into().unwrap());
        out.push((at, len, e[4..].try_into().unwrap()));
        at += len as u64;
    }
    ensure!(at == size, "chunk list covers {at} bytes, the file has {size}");
    Ok(out)
}

#[derive(Default)]
pub struct Stats {
    pub requests: AtomicU64,
    pub bytes: AtomicU64,
    pub verified: AtomicU64,
    pub from_store: AtomicU64,
    pub nanos: AtomicU64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Snap {
    pub requests: u64,
    pub bytes: u64,
    pub verified: u64,
    pub from_store: u64,
    pub secs: f64,
}

impl Snap {
    pub fn since(self, before: Snap) -> Snap {
        Snap {
            requests: self.requests - before.requests,
            bytes: self.bytes - before.bytes,
            verified: self.verified - before.verified,
            from_store: self.from_store - before.from_store,
            secs: self.secs - before.secs,
        }
    }
}

impl std::fmt::Display for Snap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} requests, {:.3} MB fetched ({} blocks verified, {} from the store), {:.1}s in requests", self.requests, self.bytes as f64 / 1e6, self.verified, self.from_store, self.secs)
    }
}

/// Persistent blocks: a sparse file the size of the remote one plus a list of the blocks that are in it (and were
/// verified when a chunk list was given). Written block, then its index: a crash loses at most the block in flight.
struct Store {
    data: std::fs::File,
    have_log: Mutex<std::fs::File>,
    have: Mutex<std::collections::HashSet<usize>>,
}

impl Store {
    fn open(dir: &Path, len: u64, id: &str) -> Result<Store> {
        std::fs::create_dir_all(dir)?;
        // a store belongs to one version of the file: another ETag starts a new one
        let idf = dir.join("id");
        if std::fs::read_to_string(&idf).ok().as_deref() != Some(id) {
            let _ = std::fs::remove_file(dir.join("blocks.bin"));
            let _ = std::fs::remove_file(dir.join("blocks.have"));
            std::fs::write(&idf, id)?;
        }
        let data = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join("blocks.bin"))?;
        if data.metadata()?.len() != len {
            data.set_len(len)?;
        }
        let log = dir.join("blocks.have");
        let have: std::collections::HashSet<usize> = std::fs::read_to_string(&log).unwrap_or_default().lines().filter_map(|l| l.parse().ok()).collect();
        let have_log = std::fs::OpenOptions::new().append(true).create(true).open(&log)?;
        Ok(Store { data, have_log: Mutex::new(have_log), have: Mutex::new(have) })
    }
}

pub struct Blocks {
    backend: Box<dyn Backend>,
    len: u64,
    /// Start of every block, plus `len` at the end.
    bounds: Vec<u64>,
    hashes: Option<Vec<[u8; 32]>>,
    store: Option<Store>,
    cache: Mutex<(HashMap<usize, Arc<Vec<u8>>>, std::collections::VecDeque<usize>)>,
    cache_blocks: usize,
    /// Most blocks joined into one request when a read misses several in a row.
    max_run: usize,
    pub stats: Stats,
    /// Every block ever fetched or taken from the store (the plan's footprint).
    touched: Mutex<std::collections::BTreeSet<usize>>,
}

pub struct Opts {
    /// Fixed block size when there is no chunk list (or it is not used).
    pub block: u64,
    pub chunks: Option<Vec<(u64, u32, [u8; 32])>>,
    pub store: Option<PathBuf>,
    pub cache_bytes: u64,
    pub max_request: u64,
}

impl Blocks {
    pub fn new(backend: Box<dyn Backend>, o: Opts, id: &str) -> Result<Blocks> {
        let len = backend.len();
        let (bounds, hashes) = match o.chunks {
            Some(c) => {
                let mut b: Vec<u64> = c.iter().map(|x| x.0).collect();
                b.push(len);
                (b, Some(c.iter().map(|x| x.2).collect()))
            }
            None => {
                let mut b: Vec<u64> = (0..len.div_ceil(o.block)).map(|i| i * o.block).collect();
                b.push(len);
                (b, None)
            }
        };
        let avg = (len / (bounds.len() as u64 - 1).max(1)).max(1);
        let store = o.store.as_deref().map(|d| Store::open(d, len, id)).transpose()?;
        Ok(Blocks {
            backend,
            len,
            bounds,
            hashes,
            store,
            cache: Mutex::new((HashMap::new(), Default::default())),
            cache_blocks: (o.cache_bytes / avg).max(4) as usize,
            max_run: (o.max_request / avg).max(1) as usize,
            stats: Stats::default(),
            touched: Mutex::new(Default::default()),
        })
    }

    pub fn snap(&self) -> Snap {
        let s = &self.stats;
        Snap {
            requests: s.requests.load(Ordering::Relaxed),
            bytes: s.bytes.load(Ordering::Relaxed),
            verified: s.verified.load(Ordering::Relaxed),
            from_store: s.from_store.load(Ordering::Relaxed),
            secs: s.nanos.load(Ordering::Relaxed) as f64 / 1e9,
        }
    }

    pub fn block_count(&self) -> usize {
        self.bounds.len() - 1
    }

    pub fn block_of(&self, off: u64) -> usize {
        self.bounds.partition_point(|&b| b <= off) - 1
    }

    pub fn block_range(&self, i: usize) -> (u64, u64) {
        (self.bounds[i], self.bounds[i + 1])
    }

    pub fn touched(&self) -> Vec<usize> {
        self.touched.lock().unwrap().iter().copied().collect()
    }

    pub fn touched_bytes(&self) -> u64 {
        self.touched.lock().unwrap().iter().map(|&i| self.bounds[i + 1] - self.bounds[i]).sum()
    }

    fn in_store(&self, i: usize) -> bool {
        self.store.as_ref().is_some_and(|s| s.have.lock().unwrap().contains(&i))
    }

    /// Fetches blocks `a..b` in one request, verifies each, keeps them.
    fn fetch_run(&self, a: usize, b: usize) -> Result<Vec<Arc<Vec<u8>>>> {
        let (off, end) = (self.bounds[a], self.bounds[b]);
        let t = std::time::Instant::now();
        let mut tries = 0;
        let data = loop {
            let data = self.backend.fetch(off, end - off)?;
            // a block that fails its hash is fetched again (twice), then the run fails
            let bad = self.hashes.as_ref().and_then(|h| (a..b).find(|&i| Sha256::digest(&data[(self.bounds[i] - off) as usize..(self.bounds[i + 1] - off) as usize])[..] != h[i][..]));
            match bad {
                None => break data,
                Some(i) if tries < 2 => {
                    tries += 1;
                    eprintln!("block {i} failed its SHA-256, fetching again");
                }
                Some(i) => bail!("block {i} keeps failing its SHA-256 from the chunk list"),
            }
        };
        self.stats.nanos.fetch_add(t.elapsed().as_nanos() as u64, Ordering::Relaxed);
        self.stats.requests.fetch_add(1, Ordering::Relaxed);
        self.stats.bytes.fetch_add(end - off, Ordering::Relaxed);
        if self.hashes.is_some() {
            self.stats.verified.fetch_add((b - a) as u64, Ordering::Relaxed);
        }
        let mut out = Vec::with_capacity(b - a);
        for i in a..b {
            let s = (self.bounds[i] - off) as usize;
            let e = (self.bounds[i + 1] - off) as usize;
            let v = Arc::new(data[s..e].to_vec());
            if let Some(st) = &self.store {
                #[cfg(unix)]
                std::os::unix::fs::FileExt::write_all_at(&st.data, &v, self.bounds[i])?;
                st.data.sync_data()?;
                st.have.lock().unwrap().insert(i);
                use std::io::Write;
                writeln!(st.have_log.lock().unwrap(), "{i}")?;
            }
            out.push(v);
        }
        Ok(out)
    }

    fn from_store(&self, i: usize) -> Result<Arc<Vec<u8>>> {
        let st = self.store.as_ref().unwrap();
        let (a, b) = self.block_range(i);
        let mut v = vec![0u8; (b - a) as usize];
        #[cfg(unix)]
        std::os::unix::fs::FileExt::read_exact_at(&st.data, &mut v, a)?;
        self.stats.from_store.fetch_add(1, Ordering::Relaxed);
        Ok(Arc::new(v))
    }

    fn remember(&self, i: usize, d: Arc<Vec<u8>>) {
        let mut c = self.cache.lock().unwrap();
        if c.0.insert(i, d).is_none() {
            c.1.push_back(i);
        }
        while c.1.len() > self.cache_blocks {
            if let Some(old) = c.1.pop_front() {
                c.0.remove(&old);
            }
        }
    }

    /// Blocks `a..b`, from memory, the store or the server (missing neighbours in one request).
    fn get(&self, a: usize, b: usize) -> Result<Vec<Arc<Vec<u8>>>> {
        let mut out: Vec<Option<Arc<Vec<u8>>>> = vec![None; b - a];
        {
            let c = self.cache.lock().unwrap();
            for i in a..b {
                out[i - a] = c.0.get(&i).cloned();
            }
        }
        let mut i = a;
        while i < b {
            if out[i - a].is_some() {
                i += 1;
                continue;
            }
            if self.in_store(i) {
                let d = self.from_store(i)?;
                self.remember(i, d.clone());
                out[i - a] = Some(d);
                i += 1;
                continue;
            }
            let mut j = i + 1;
            while j < b && j - i < self.max_run && out[j - a].is_none() && !self.in_store(j) {
                j += 1;
            }
            for (k, d) in self.fetch_run(i, j)?.into_iter().enumerate() {
                self.remember(i + k, d.clone());
                out[i + k - a] = Some(d);
            }
            i = j;
        }
        self.touched.lock().unwrap().extend(a..b);
        Ok(out.into_iter().map(Option::unwrap).collect())
    }

    /// Fetches the given blocks on `threads` connections (runs of neighbours share a request) into the store or
    /// the memory cache. Used for the big sequential parts once the plan says which blocks are needed.
    pub fn prefetch(&self, blocks: &[usize], threads: usize) -> Result<()> {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for &i in blocks {
            if self.in_store(i) {
                continue;
            }
            match runs.last_mut() {
                Some((s, e)) if *e == i && *e - *s < self.max_run => *e += 1,
                _ => runs.push((i, i + 1)),
            }
        }
        let q = Mutex::new(runs.into_iter());
        let err: Mutex<Option<anyhow::Error>> = Mutex::new(None);
        std::thread::scope(|s| {
            for _ in 0..threads.max(1) {
                s.spawn(|| loop {
                    let Some((a, b)) = q.lock().unwrap().next() else { return };
                    match self.fetch_run(a, b) {
                        Ok(v) => {
                            if self.store.is_none() {
                                for (k, d) in v.into_iter().enumerate() {
                                    self.remember(a + k, d);
                                }
                            }
                            self.touched.lock().unwrap().extend(a..b);
                        }
                        Err(e) => {
                            *err.lock().unwrap() = Some(e);
                            return;
                        }
                    }
                });
            }
        });
        match err.into_inner().unwrap() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    pub fn simulated(&self) -> bool {
        self.backend.simulated()
    }
}

impl ReadAt for Blocks {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let end = (offset + buf.len() as u64).min(self.len);
        let (a, b) = (self.block_of(offset), self.block_of(end - 1) + 1);
        let got = self.get(a, b).map_err(|e| io::Error::other(format!("{e:#}")))?;
        let mut pos = offset;
        for (k, d) in got.iter().enumerate() {
            let (s, _) = self.block_range(a + k);
            let from = (pos - s) as usize;
            let n = (d.len() - from).min((end - pos) as usize);
            buf[(pos - offset) as usize..(pos - offset) as usize + n].copy_from_slice(&d[from..from + n]);
            pos += n as u64;
        }
        Ok((end - offset) as usize)
    }
    fn len(&self) -> u64 {
        self.len
    }
}

/// `size` bytes of `inner` from `start`, as a file of its own.
pub struct Sect {
    pub inner: Arc<dyn ReadAt + Send + Sync>,
    pub start: u64,
    pub size: u64,
}

impl ReadAt for Sect {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= self.size {
            return Ok(0);
        }
        let n = buf.len().min((self.size - offset) as usize);
        self.inner.read_at(self.start + offset, &mut buf[..n])
    }
    fn len(&self) -> u64 {
        self.size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem(Vec<u8>, AtomicU64);
    impl Backend for Mem {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }
        fn fetch(&self, off: u64, len: u64) -> Result<Vec<u8>> {
            self.1.fetch_add(1, Ordering::Relaxed);
            Ok(self.0[off as usize..(off + len) as usize].to_vec())
        }
    }

    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 % 251) as u8).collect()
    }

    fn list(d: &[u8], chunk: usize) -> Vec<(u64, u32, [u8; 32])> {
        let mut at = 0;
        d.chunks(chunk)
            .map(|c| {
                let r = (at, c.len() as u32, Sha256::digest(c).into());
                at += c.len() as u64;
                r
            })
            .collect()
    }

    #[test]
    fn reads_across_blocks_and_resumes_from_the_store() {
        let d = data(10_000);
        let dir = std::env::temp_dir().join(format!("stream-poc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let o = || Opts { block: 1000, chunks: Some(list(&d, 1000)), store: Some(dir.clone()), cache_bytes: 4000, max_request: 3000 };
        let b = Blocks::new(Box::new(Mem(d.clone(), AtomicU64::new(0))), o(), "x").unwrap();
        assert_eq!(b.read_vec(950, 2100).unwrap(), &d[950..3050]);
        assert_eq!(b.snap().requests, 2, "blocks 0..3 in one request (max 3), block 3 in another");
        assert_eq!(b.snap().verified, 4);
        drop(b);
        // a new run finds the verified blocks in the store and asks the server for nothing
        let b = Blocks::new(Box::new(Mem(d.clone(), AtomicU64::new(0))), o(), "x").unwrap();
        assert_eq!(b.read_vec(0, 4000).unwrap(), &d[..4000]);
        assert_eq!(b.snap().requests, 0);
        assert_eq!(b.snap().from_store, 4);
        // another ETag is another file: the store starts over
        let b = Blocks::new(Box::new(Mem(d.clone(), AtomicU64::new(0))), o(), "y").unwrap();
        assert_eq!(b.read_vec(0, 10).unwrap(), &d[..10]);
        assert_eq!(b.snap().requests, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_block_is_refused() {
        let d = data(4000);
        let mut bad = d.clone();
        bad[2500] ^= 1;
        let o = Opts { block: 1000, chunks: Some(list(&d, 1000)), store: None, cache_bytes: 4000, max_request: 1000 };
        let b = Blocks::new(Box::new(Mem(bad, AtomicU64::new(0))), o, "x").unwrap();
        assert!(b.read_vec(0, 2000).is_ok());
        assert!(b.read_vec(2000, 10).is_err(), "block 2 never matches its hash");
    }

    #[test]
    fn chunk_list_must_cover_the_file() {
        let d = data(2500);
        let mut cnkl = b"CNKL".to_vec();
        cnkl.extend([36, 0, 0, 0, 1, 1, 2, 0]);
        let l = list(&d, 1000);
        for n in [l.len() as u64, 36, 36] {
            cnkl.extend(n.to_le_bytes());
        }
        for (_, len, h) in &l {
            cnkl.extend(len.to_le_bytes());
            cnkl.extend(h);
        }
        assert_eq!(chunklist(&cnkl, 2500).unwrap().len(), 3);
        assert!(chunklist(&cnkl, 2501).is_err());
    }
}
