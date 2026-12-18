//! The measurements: for each container, which bytes of the pkg (or the KDK dmg) the build needs, and what it
//! costs to find them without an index (walking chunk headers) versus with a small sidecar index.

use crate::blocks::{self, Backend, Blocks, Http, Local, Opts, Sect};
use crate::{open_pkg, walk_layers, Args, Src};
use anathema_media::kdk::{hfs::Hfs, udif::Udif, xar::Xar};
use anathema_media::readat::{FileAt, ReadAt};
use anathema_media::{apfs, apfs_tree_write as w, ridiff};
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io::Read;
use std::sync::Arc;

/// One chunk of a pbzx/pbzm stream: where its 16 byte header is, how much is stored, how much it decodes to.
#[derive(Clone, Copy, Debug)]
pub struct Chunk {
    pub head: u64,
    pub stored: u64,
    pub len: u64,
    /// decoded offset of its first byte in the stream
    pub lit: u64,
}

/// Walks the chunk headers of a pbzx/pbzm stream in `[start, end)` (one dependent read per chunk: no index).
pub fn index(r: &dyn ReadAt, start: u64, end: u64) -> Result<(u64, Vec<Chunk>)> {
    let h = r.read_vec(start, 12)?;
    ensure!(&h[..4] == b"pbzm" || &h[..4] == b"pbzx", "not a pbzx/pbzm stream");
    let nominal = u64::from_be_bytes(h[4..12].try_into().unwrap());
    let (mut pos, mut lit, mut v) = (start + 12, 0u64, Vec::new());
    while pos < end {
        let h = r.read_vec(pos, 16)?;
        let len = u64::from_be_bytes(h[..8].try_into().unwrap());
        let stored = u64::from_be_bytes(h[8..].try_into().unwrap());
        ensure!(len <= 64 << 20 && stored <= (64 << 20) + 4096 && pos + 16 + stored <= end, "implausible chunk header at {pos}");
        v.push(Chunk { head: pos, stored, len, lit });
        lit += len;
        pos += 16 + stored;
    }
    Ok((nominal, v))
}

/// Decodes one chunk (stored, LZRAVEN or xz).
pub fn decode(c: &Chunk, data: Vec<u8>) -> Result<Vec<u8>> {
    if data.len() as u64 == c.len {
        return Ok(data);
    }
    if data.starts_with(&[0x2B, 0x00, 0xCA, 0xEC]) {
        return anathema_media::lzraven::decode(&data, c.len as usize);
    }
    if data.starts_with(&[0xfd, b'7', b'z', b'X', b'Z', 0]) {
        let mut out = Vec::with_capacity(c.len as usize);
        lzma_rs::xz_decompress(&mut &data[..], &mut out).map_err(|e| anyhow::anyhow!("xz: {e}"))?;
        return Ok(out);
    }
    bail!("chunk at {} is neither stored, LZRAVEN nor xz", c.head)
}

/// Sorted, merged byte ranges.
pub fn merge(mut v: Vec<(u64, u64)>, slack: u64) -> Vec<(u64, u64)> {
    v.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::new();
    for (a, b) in v {
        match out.last_mut() {
            Some((_, e)) if a <= *e + slack => *e = (*e).max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

pub fn total(v: &[(u64, u64)]) -> u64 {
    v.iter().map(|(a, b)| b - a).sum()
}

/// Bytes and requests to cover `ranges` in blocks of `block` (aligned to 0): runs of neighbouring blocks share a
/// request of at most `max_req`.
pub fn cover(ranges: &[(u64, u64)], block: u64, max_req: u64) -> (u64, u64) {
    let mut blocks = BTreeSet::new();
    for &(a, b) in ranges {
        for i in a / block..b.div_ceil(block) {
            blocks.insert(i);
        }
    }
    let (mut reqs, mut run, mut prev) = (0u64, 0u64, None::<u64>);
    for &i in &blocks {
        if prev == Some(i.wrapping_sub(1)) && (run + 1) * block <= max_req {
            run += 1;
        } else {
            reqs += 1;
            run = 1;
        }
        prev = Some(i);
    }
    (blocks.len() as u64 * block, reqs)
}

fn gb(n: u64) -> String {
    format!("{:.3} GB", n as f64 / 1e9)
}

/// The pkg ranges for patch-relative ranges (through the zip and HFS mapping).
fn to_pkg(l: &crate::Layers, base: u64, ranges: &[(u64, u64)]) -> Result<Vec<(u64, u64)>> {
    let mut out = Vec::with_capacity(ranges.len());
    for &(a, b) in ranges {
        out.extend(l.pkg_ranges(base + a, base + b)?);
    }
    Ok(merge(out, 0))
}

fn report_cover(what: &str, pkg: &[(u64, u64)]) {
    let exact = total(pkg);
    let (b64, r64) = cover(pkg, 64 << 10, 32 << 20);
    let (b10, r10) = cover(pkg, 10 << 20, 64 << 20);
    println!("  {what}: exact {} in {} ranges | 64 KiB blocks {} in {r64} requests | 10 MiB verified blocks {} in {r10} requests", gb(exact), pkg.len(), gb(b64), gb(b10));
}

// ------------------------------------------------------------------------------------------------ rosetta

/// Records which fork every compressed file uses instead of decoding it.
struct Recorder {
    fd: ridiff::ForkData,
    hits: RefCell<Vec<u64>>,
}

impl apfs::ExternalForks for Recorder {
    fn fork_at(&self, at: u64) -> Option<(u64, u64, &[(u64, u64)])> {
        self.fd.fork_at(at).map(|f| (f.size, f.csize, &f.extents[..]))
    }
    fn overlaps(&self, at: u64, len: u64) -> bool {
        self.fd.overlaps(at, len)
    }
    fn write_fork(&self, at: u64, _out: &mut dyn std::io::Write) -> Result<u64> {
        self.hits.borrow_mut().push(at);
        Ok(self.fd.fork_at(at).map(|f| f.size).unwrap_or(0))
    }
}

/// Every file of a volume: (path, inode).
fn files(v: &apfs::Volume) -> Result<Vec<(String, apfs::Inode)>> {
    let mut out = Vec::new();
    let mut stack = vec![(2u64, String::new())];
    while let Some((id, dir)) = stack.pop() {
        for d in v.list_dir(id)? {
            let p = if dir.is_empty() { d.name.clone() } else { format!("{dir}/{}", d.name) };
            let i = v.inode(d.id)?;
            if i.is_dir() {
                stack.push((d.id, p));
            } else if i.is_file() {
                out.push((p, i));
            }
        }
    }
    Ok(out)
}

/// A cryptex RIDIFF10 patch: which literal chunks the build needs once the skipped paths are left out, what the
/// header walk costs without an index, and the pkg ranges with one.
pub fn rosetta(a: &Args) -> Result<()> {
    let (pkg, _) = open_pkg(a)?;
    let l = walk_layers(pkg.clone(), false)?;
    let member = a.opt("member").unwrap_or("AssetData/payloadv2/image_patches/cryptex-system-rosetta");
    let skip: Vec<&str> = a.opt("skip").unwrap_or("System/Library/dyld/aot_shared_cache,System/x86Support").split(',').filter(|s| !s.is_empty()).collect();
    let (e, off) = l.member(member)?;
    ensure!(e.method == 0, "{member} is compressed in the zip (method {}): it has to be inflated whole", e.method);
    let patch: Src = Arc::new(Sect { inner: l.zip_file.clone(), start: off, size: e.csize });
    println!("{member}: {} stored", gb(e.csize));
    let hdr = ridiff::parse_header(&*patch)?;
    let layout = ridiff::read_layout(&*patch)?;
    let s_idx = pkg.snap();
    let (nominal, chunks) = index(&*patch, hdr.literal.start, hdr.literal.end)?;
    println!("  header walk through this block source: {}", pkg.snap().since(s_idx));
    let fork_bytes = layout.fork_bytes();
    let lit_total = layout.literal_len();
    println!("  header+metadata+controls: {} | literal stream: {} decoded, {} pbzm chunks of {} (avg {:.0} KB stored)", gb(hdr.literal.start), gb(lit_total), chunks.len(), nominal, (hdr.literal.end - hdr.literal.start) as f64 / chunks.len() as f64 / 1e3);
    println!("  forks {} ({}), gaps (APFS metadata + plain files) {}", layout.forks.len(), gb(fork_bytes), gb(layout.gap_bytes()));

    // the skeleton (gaps only) gives the file tree; a recorder maps each compressed file to its fork
    let skel = std::path::PathBuf::from(a.opt("work").unwrap_or("data")).join(format!("{}.skeleton", member.rsplit('/').next().unwrap()));
    let mut f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&skel)?;
    let t = std::time::Instant::now();
    ridiff::apply_skeleton(&*patch, &mut f, &mut |_, _| {}, 8)?;
    drop(f);
    println!("  skeleton written in {:.0}s ({} sparse file, {} allocated)", t.elapsed().as_secs_f64(), gb(std::fs::metadata(&skel)?.len()), gb(du(&skel)));
    let fd = ridiff::ForkData::open(Box::new(Sect { inner: patch.clone(), start: 0, size: patch.len() }), 2)?;
    let mut lit_of = std::collections::HashMap::new();
    for (i, fk) in fd.forks().iter().enumerate() {
        lit_of.insert(fk.extents[0].0, (i, fk.literal, fk.size));
    }
    let rec = Arc::new(Recorder { fd, hits: RefCell::new(Vec::new()) });
    let mut c = apfs::Container::open(Box::new(FileAt::open(&skel)?))?;
    c.set_external_forks(Box::new(RecRef(rec.clone())));
    let vols = c.volumes()?;
    let idx = vols.iter().find(|v| v.role == 1).or(vols.first()).context("no volume")?.index;
    let live = c.open_volume(idx)?;
    let vol = live.latest_snapshot()?.unwrap_or(live);
    let all = files(&vol)?;
    let (mut want_lit, mut skip_bytes, mut skip_files, mut fork_files) = (Vec::new(), 0u64, 0u64, 0u64);
    for (p, ino) in &all {
        let skipped = skip.iter().any(|s| p.starts_with(s));
        if !ino.compressed() {
            continue;
        }
        rec.hits.borrow_mut().clear();
        vol.write_file(ino, &mut std::io::sink(), &mut |_| {})?;
        let Some(&at) = rec.hits.borrow().last() else { continue };
        fork_files += 1;
        let (_, lit, size) = lit_of[&at];
        if skipped {
            skip_bytes += size;
            skip_files += 1;
        } else {
            want_lit.push((lit, lit + size));
        }
    }
    drop(vol);
    drop(c);
    let _ = std::fs::remove_file(&skel);
    println!("  {} files, {fork_files} with their contents in forks; skipped {skip_files} files ({}) under {:?}", all.len(), gb(skip_bytes), skip);
    want_lit.push((fork_bytes, lit_total));
    let want_lit = merge(want_lit, 0);
    // literal chunks touching a wanted range
    let mut need = BTreeSet::new();
    for &(s, e) in &want_lit {
        let i = chunks.partition_point(|c| c.lit + c.len <= s);
        let mut k = i;
        while k < chunks.len() && chunks[k].lit < e {
            need.insert(k);
            k += 1;
        }
    }
    let stored = |k: &usize| chunks[*k].stored + 16;
    let need_stored: u64 = need.iter().map(stored).sum();
    let all_stored: u64 = (0..chunks.len()).map(|k| stored(&k)).sum();
    let hops = chunks.len() - need.len();
    if let Some(out) = a.opt("dump") {
        // unit dump for the coalescing study: kind start end (pkg offsets); N needed, S skippable
        let mut t = String::new();
        for (s0, e0) in to_pkg(&l, off, &[(0, hdr.literal.start + 12)])? {
            t += &format!("N\t{s0}\t{e0}\n");
        }
        for (k, c) in chunks.iter().enumerate() {
            for (s0, e0) in to_pkg(&l, off, &[(c.head, c.head + 16 + c.stored)])? {
                t += &format!("{}\t{s0}\t{e0}\n", if need.contains(&k) { 'N' } else { 'S' });
            }
        }
        std::fs::write(out, t)?;
    }
    println!("  needed: {} of {} chunks, {} of {} stored ({:.1}%)", need.len(), chunks.len(), gb(need_stored), gb(all_stored), need_stored as f64 * 100.0 / all_stored as f64);
    if a.opt("simulate-reads").is_some() {
        // the needed chunks read the way ForkData reads them (one read per chunk payload), through this block source
        let s_r = pkg.snap();
        for &k in &need {
            let _ = patch.read_vec(chunks[k].head + 16, chunks[k].stored as usize)?;
        }
        println!("  needed chunks read after the walk: {}", pkg.snap().since(s_r));
    }
    println!("  without an index: {hops} chunk headers of skipped chunks must be visited one after another (16 B each, one round trip each)");
    // patch ranges: header/metadata/controls + needed chunks
    let mut pr = vec![(0, hdr.literal.start + 12)];
    pr.extend(need.iter().map(|&k| (chunks[k].head, chunks[k].head + 16 + chunks[k].stored)));
    let pr = merge(pr, 0);
    let base = off;
    let with_index = to_pkg(&l, base, &pr)?;
    report_cover("with a sidecar chunk index", &with_index);
    let whole = to_pkg(&l, base, &[(0, e.csize)])?;
    report_cover("whole member (today)", &whole);
    // without an index, at 10 MiB verified granularity, the header hops land in blocks that are then fetched whole
    let hop_pkg = to_pkg(&l, base, &(0..chunks.len()).filter(|k| !need.contains(k)).map(|k| (chunks[k].head, chunks[k].head + 16)).collect::<Vec<_>>())?;
    let mut both = with_index.clone();
    both.extend(hop_pkg.iter().copied());
    let both = merge(both, 0);
    let (b10, _) = cover(&both, 10 << 20, 64 << 20);
    println!("  no index, hops read through 10 MiB verified blocks: {} (the hops touch nearly every block)", gb(b10));
    if let Some(out) = a.opt("index-out") {
        // the sidecar index: chunk header offsets (patch relative) and each chunk's SHA-256, so a client can
        // fetch exactly the needed chunks in parallel and verify each one without the 10 MiB chunk list blocks
        let mut t = format!("# {member} {} chunks nominal {nominal}\n", chunks.len());
        for c in &chunks {
            let d = patch.read_vec(c.head + 16, c.stored as usize)?;
            t += &format!("{}\t{}\t{}\t{}\n", c.head, c.stored, c.len, hex(&Sha256::digest(&d)));
        }
        std::fs::write(out, &t)?;
        println!("  sidecar index: {} bytes ({} zstd/gzip-able text)", t.len(), out);
    }
    Ok(())
}

struct RecRef(Arc<Recorder>);
impl apfs::ExternalForks for RecRef {
    fn fork_at(&self, at: u64) -> Option<(u64, u64, &[(u64, u64)])> {
        self.0.fork_at(at)
    }
    fn overlaps(&self, at: u64, len: u64) -> bool {
        self.0.overlaps(at, len)
    }
    fn write_fork(&self, at: u64, out: &mut dyn std::io::Write) -> Result<u64> {
        self.0.write_fork(at, out)
    }
}

fn du(p: &std::path::Path) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(p).map(|m| m.blocks() * 512).unwrap_or(0)
    }
    #[cfg(not(unix))]
    0
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

// ------------------------------------------------------------------------------------------------ system

/// Counts bytes read through it.
struct Counting<R> {
    inner: R,
    n: Arc<std::sync::atomic::AtomicU64>,
}
impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let k = self.inner.read(buf)?;
        self.n.fetch_add(k as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(k)
    }
}

/// Decodes chunks in order on worker threads.
struct Decoder {
    rx: std::sync::mpsc::Receiver<Result<Vec<u8>>>,
    cur: Vec<u8>,
    at: usize,
}
impl Read for Decoder {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.at == self.cur.len() {
            match self.rx.recv() {
                Ok(Ok(v)) => {
                    self.cur = v;
                    self.at = 0;
                }
                Ok(Err(e)) => return Err(std::io::Error::other(format!("{e:#}"))),
                Err(_) => return Ok(0),
            }
        }
        let n = buf.len().min(self.cur.len() - self.at);
        buf[..n].copy_from_slice(&self.cur[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

fn decoder(src: Src, chunks: Vec<Chunk>, threads: usize) -> Decoder {
    let (tx, rx) = std::sync::mpsc::sync_channel(threads * 2);
    std::thread::spawn(move || {
        let q: Vec<std::sync::mpsc::Receiver<Result<Vec<u8>>>> = Vec::new();
        let mut q = std::collections::VecDeque::from(q);
        let pool = Arc::new(std::sync::Mutex::new(()));
        let _ = pool;
        for c in chunks {
            let (otx, orx) = std::sync::mpsc::sync_channel(1);
            let s = src.clone();
            std::thread::spawn(move || {
                let r = s.read_vec(c.head + 16, c.stored as usize).map_err(anyhow::Error::from).and_then(|d| decode(&c, d));
                let _ = otx.send(r);
            });
            q.push_back(orx);
            if q.len() >= threads {
                let r = q.pop_front().unwrap().recv().unwrap_or_else(|_| Err(anyhow::anyhow!("decoder gone")));
                if tx.send(r).is_err() {
                    return;
                }
            }
        }
        while let Some(r) = q.pop_front() {
            if tx.send(r.recv().unwrap_or_else(|_| Err(anyhow::anyhow!("decoder gone")))).is_err() {
                return;
            }
        }
    });
    Decoder { rx, cur: Vec::new(), at: 0 }
}

const SYSTEM_SKIP: [&str; 10] = [
    "System/Volumes/",
    "System/Library/AssetsV2/",
    "System/Library/Templates/",
    "System/Library/Kernels/",
    "System/Library/Assistant/",
    "System/Library/Caches/com.apple.kernelcaches/",
    "System/Library/Desktop Pictures/.thumbnails/",
    "System/Library/dyld/",
    "usr/standalone/firmware/",
    "System/Library/KernelCollections/",
];

fn system_needed(p: &str) -> bool {
    let p = p.trim_start_matches("./").trim_start_matches('/');
    p.starts_with("System/Library/Templates/Data/") || !SYSTEM_SKIP.iter().any(|s| p.starts_with(s))
}

/// The system volume's Apple Archive over payload.NNN (pbzm): does every member start at an entry, and which chunks
/// hold the files the build keeps (root.rs SKIP)?
pub fn system(a: &Args) -> Result<()> {
    let (pkg, _) = open_pkg(a)?;
    let l = walk_layers(pkg.clone(), false)?;
    let mut members: Vec<(u32, String)> = l.entries.iter().filter_map(|e| Some((e.name.strip_prefix("AssetData/payloadv2/payload.")?.parse::<u32>().ok()?, e.name.clone()))).collect();
    members.sort();
    let threads = a.num("threads", 8) as usize;
    let mut all_chunks: Vec<(usize, Chunk, u64)> = Vec::new(); // member, chunk, member base offset in the zip
    let mut boundaries = Vec::new(); // decoded offset where each member starts
    let mut dec_total = 0u64;
    let mut stored_total = 0u64;
    // a deflated member (most of them) has to be inflated from its start: no random access inside it
    let open = |name: &str| -> Result<(Src, bool, u64)> {
        let (e, off) = l.member(name)?;
        Ok(match e.method {
            0 => (Arc::new(Sect { inner: l.zip_file.clone(), start: off, size: e.csize }) as Src, false, e.csize),
            8 => {
                let raw = l.zip_file.read_vec(off, e.csize as usize)?;
                let mut v = Vec::with_capacity(e.size as usize);
                flate2_lite::inflate(&raw, &mut v)?;
                (Arc::new(v) as Src, true, e.size)
            }
            m => bail!("{name}: zip method {m}"),
        })
    };
    let mut deflated = Vec::new();
    for (mi, (_, name)) in members.iter().enumerate() {
        let (s, defl, len) = open(name)?;
        deflated.push(defl);
        let (_, ch) = index(&*s, 0, len)?;
        boundaries.push(dec_total);
        // does the member's decoded stream start with an Apple Archive header?
        let first = decode(&ch[0], s.read_vec(ch[0].head + 16, ch[0].stored as usize)?)?;
        let magic = String::from_utf8_lossy(&first[..4]).to_string();
        println!("  {name}: {}{}, {} chunks, decodes to {}, starts with {:?}", gb(len), if defl { " after inflating" } else { " stored" }, ch.len(), gb(ch.iter().map(|c| c.len).sum()), magic);
        let off = l.member(name)?.1;
        for c in &ch {
            all_chunks.push((mi, Chunk { lit: c.lit + dec_total, ..*c }, off));
            stored_total += c.stored + 16;
        }
        dec_total += ch.iter().map(|c| c.len).sum::<u64>();
    }
    println!("system payload: {} members, {} chunks, {} stored, {} decoded", members.len(), all_chunks.len(), gb(stored_total), gb(dec_total));
    // decode everything once (locally) and place every entry in the decoded stream
    let mut readers: Vec<Box<dyn Read + Send>> = Vec::new();
    let members2 = members.clone();
    let all_chunks2 = all_chunks.clone();
    // one member in memory at a time: the next one is opened when the previous is used up
    let _ = &mut readers;
    let mut next = 0usize;
    let mut cur: Option<Decoder> = None;
    let chained = std::io::BufReader::new(FnRead(Box::new(move |buf: &mut [u8]| -> std::io::Result<usize> {
        loop {
            if let Some(d) = cur.as_mut() {
                let n = d.read(buf)?;
                if n > 0 {
                    return Ok(n);
                }
                cur = None;
            }
            if next >= members2.len() {
                return Ok(0);
            }
            let (src, _, _) = open(&members2[next].1).map_err(|e| std::io::Error::other(format!("{e:#}")))?;
            let ch: Vec<Chunk> = all_chunks2.iter().filter(|c| c.0 == next).map(|c| Chunk { lit: 0, ..c.1 }).collect();
            cur = Some(decoder(src, ch, threads));
            next += 1;
        }
    })));
    let n = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut r = anathema_media::aa::Reader::new(Counting { inner: std::io::BufReader::with_capacity(1 << 20, chained), n: n.clone() });
    let t = std::time::Instant::now();
    let mut spans: Vec<(u64, u64, bool)> = Vec::new(); // decoded [start, end), needed
    let mut prev_end = 0u64;
    let (mut skipped_bytes, mut kept_bytes, mut entries, mut cross) = (0u64, 0u64, 0u64, 0u64);
    while let Some(e) = r.next_entry()? {
        let hdr_end = n.load(std::sync::atomic::Ordering::Relaxed);
        // the reader has consumed the header and the blobs before DAT; DAT and the blobs after it are still ahead
        let mut after = 0u64;
        let mut seen = false;
        for f in &e.fields {
            if let anathema_media::aa::Value::Blob(n) = f.value {
                if f.name == "DAT" {
                    seen = true;
                }
                if seen {
                    after += n;
                }
            }
        }
        let end = hdr_end + after;
        let need = system_needed(&e.path);
        if need {
            kept_bytes += e.data_len;
        } else {
            skipped_bytes += e.data_len;
        }
        // an entry that starts in one member and ends in the next
        let mb = boundaries.partition_point(|&b| b <= prev_end);
        if mb < boundaries.len() && boundaries[mb] < end && boundaries[mb] > prev_end {
            cross += 1;
        }
        spans.push((prev_end, end, need));
        prev_end = end;
        entries += 1;
    }
    println!("  {entries} entries in {:.0}s; file data kept {} skipped {}; {cross} entries cross a member boundary", t.elapsed().as_secs_f64(), gb(kept_bytes), gb(skipped_bytes));
    ensure!(prev_end <= dec_total, "entries run past the decoded stream");
    // chunks holding any needed byte
    let mut need = BTreeSet::new();
    for &(s, e, nd) in &spans {
        if !nd || e == s {
            continue;
        }
        let i = all_chunks.partition_point(|c| c.1.lit + c.1.len <= s);
        let mut k = i;
        while k < all_chunks.len() && all_chunks[k].1.lit < e {
            need.insert(k);
            k += 1;
        }
    }
    let need_stored: u64 = need.iter().map(|&k| all_chunks[k].1.stored + 16).sum();
    println!("  chunks with a needed byte: {} of {} ({} of {} decoded-member bytes, {:.1}%)", need.len(), all_chunks.len(), gb(need_stored), gb(stored_total), need_stored as f64 * 100.0 / stored_total as f64);
    // in the pkg: a stored member's needed chunks, a deflated member whole when any chunk of it is needed
    let mut pr = Vec::new();
    let mut whole_skippable = Vec::new();
    for (mi, (_, name)) in members.iter().enumerate() {
        let (e, off) = l.member(name)?;
        let any = need.iter().any(|&k| all_chunks[k].0 == mi);
        if !any {
            whole_skippable.push(name.clone());
            continue;
        }
        if deflated[mi] {
            pr.extend(l.pkg_ranges(off, off + e.csize)?);
        } else {
            for &k in need.iter().filter(|&&k| all_chunks[k].0 == mi) {
                let (_, c, base) = all_chunks[k];
                pr.extend(l.pkg_ranges(base + c.head, base + c.head + 16 + c.stored)?);
            }
        }
    }
    println!("  members with nothing needed: {whole_skippable:?}");
    if let Some(out) = a.opt("dump") {
        // a deflated member is one unit (no random access inside it); a stored one is its chunks
        let mut t = String::new();
        for (mi, (_, name)) in members.iter().enumerate() {
            let (e, off) = l.member(name)?;
            let any = need.iter().any(|&k| all_chunks[k].0 == mi);
            if deflated[mi] {
                for (s0, e0) in l.pkg_ranges(off, off + e.csize)? {
                    t += &format!("{}\t{s0}\t{e0}\n", if any { 'N' } else { 'S' });
                }
                continue;
            }
            for (k, (m, c, base)) in all_chunks.iter().enumerate() {
                if *m != mi {
                    continue;
                }
                for (s0, e0) in l.pkg_ranges(base + c.head, base + c.head + 16 + c.stored)? {
                    t += &format!("{}\t{s0}\t{e0}\n", if need.contains(&k) { 'N' } else { 'S' });
                }
            }
        }
        std::fs::write(out, t)?;
    }
    report_cover("needed (stored members by chunk, deflated members whole)", &merge(pr, 0));
    let mut whole = Vec::new();
    for (_, name) in &members {
        let (e, off) = l.member(name)?;
        whole.extend(l.pkg_ranges(off, off + e.csize)?);
    }
    report_cover("all payload members (today)", &merge(whole, 0));
    Ok(())
}

struct FnRead<'a>(Box<dyn FnMut(&mut [u8]) -> std::io::Result<usize> + 'a>);
impl Read for FnRead<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (self.0)(buf)
    }
}

// ------------------------------------------------------------------------------------------------ kdk

/// The Kernel Debug Kit dmg (UDIF, LZFSE chunks) > HFS+ > KernelDebugKit.pkg (xar) > KDK.pkg/Payload (pbzx, xz) >
/// cpio: how much of the dmg the kernel and the kexts need.
pub fn kdk(a: &Args) -> Result<()> {
    let src = a.pos.get(1).context("kdk <dmg path or url>")?;
    let backend: Box<dyn Backend> = if src.starts_with("http") { Box::new(Http::open(src)?) } else { Box::new(Local(FileAt::open(std::path::Path::new(src))?)) };
    let dmg = Arc::new(Blocks::new(backend, Opts { block: a.num("block", 64 << 10), chunks: None, store: None, cache_bytes: 64 << 20, max_request: 32 << 20 }, "kdk")?);
    let s0 = dmg.snap();
    let u = Udif::open(dmg.clone())?;
    let hfs = Hfs::open(Arc::new(u.open_partition(u.find_hfs()?)?))?;
    let pkgf: Src = Arc::new(hfs.open_file("KernelDebugKit.pkg")?);
    let x = Xar::open(pkgf.clone())?;
    let p = x.file("KDK.pkg/Payload")?;
    let payload: Src = Arc::new(Sect { inner: pkgf.clone(), start: p.offset, size: p.length });
    println!("KDK dmg {}: Payload {} ({})", gb(dmg.len()), gb(p.length), p.encoding);
    println!("  to the Payload: {}", dmg.snap().since(s0));
    if src.starts_with("http") {
        // live: only the walk to the payload (the header walk would pull ~370 MB through the LZFSE chunks)
        return Ok(());
    }
    let s1 = dmg.snap();
    let (nominal, ch) = index(&*payload, 0, p.length)?;
    println!("  pbzx: {} chunks of {} (header walk: {})", ch.len(), nominal, dmg.snap().since(s1));
    if src.starts_with("http") {
        return Ok(());
    }
    // decode it all (local) and place each cpio entry
    let n = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let rd = Counting { inner: std::io::BufReader::with_capacity(1 << 20, decoder(payload.clone(), ch.clone(), 8)), n: n.clone() };
    let mut spans = Vec::new();
    let (mut want_b, mut all_b) = (0u64, 0u64);
    anathema_media::kdk::cpio::for_each(rd, |e, _| {
        let at = n.load(std::sync::atomic::Ordering::Relaxed);
        let file = e.mode & 0o170000 == 0o100000;
        let wanted = file && anathema_media::kdk::extract::wanted(&e.name);
        all_b += e.size;
        if wanted {
            want_b += e.size;
            // the header too: a reader starting at a chunk needs it
            spans.push((at.saturating_sub(76 + e.name.len() as u64 + 1), at + e.size));
        }
        Ok(())
    })?;
    let mut need = BTreeSet::new();
    for &(s, e) in &spans {
        let i = ch.partition_point(|c| c.lit + c.len <= s);
        let mut k = i;
        while k < ch.len() && ch[k].lit < e {
            need.insert(k);
            k += 1;
        }
    }
    let need_stored: u64 = need.iter().map(|&k| ch[k].stored + 16).sum();
    if let Some(out) = a.opt("dump") {
        let file: Src = Arc::new(FileAt::open(std::path::Path::new(src))?);
        let mut t = String::new();
        let mut meta_done = false;
        for (k, c) in ch.iter().enumerate() {
            let spy = Arc::new(crate::Spy { inner: file.clone(), log: std::sync::Mutex::new(Vec::new()) });
            let u = Udif::open(spy.clone())?;
            let hfs = Hfs::open(Arc::new(u.open_partition(u.find_hfs()?)?))?;
            let pkgf: Src = Arc::new(hfs.open_file("KernelDebugKit.pkg")?);
            let x = Xar::open(pkgf.clone())?;
            let p = x.file("KDK.pkg/Payload")?;
            if !meta_done {
                // the walk to the payload: koly, plist, HFS+ catalog, xar TOC
                for &(o, n) in spy.log.lock().unwrap().iter() {
                    t += &format!("N\t{o}\t{}\n", o + n);
                }
                meta_done = true;
            }
            spy.log.lock().unwrap().clear();
            let _ = pkgf.read_vec(p.offset + c.head, (16 + c.stored) as usize)?;
            for &(o, n) in spy.log.lock().unwrap().iter() {
                t += &format!("{}\t{o}\t{}\n", if need.contains(&k) { 'N' } else { 'S' }, o + n);
            }
        }
        std::fs::write(out, t)?;
    }
    println!("  cpio: {} of file data, the kernel + kexts are {}; chunks needed {} of {} ({} of {} stored)", gb(all_b), gb(want_b), need.len(), ch.len(), gb(need_stored), gb(p.length));
    // read just those chunks through the dmg and count what the dmg level fetches
    let mut cold = Blocks::new(Box::new(Local(FileAt::open(std::path::Path::new(src))?)), Opts { block: a.num("block", 64 << 10), chunks: None, store: None, cache_bytes: 64 << 20, max_request: 32 << 20 }, "kdk2")?;
    let _ = &mut cold;
    let cold = Arc::new(cold);
    let u = Udif::open(cold.clone())?;
    let hfs = Hfs::open(Arc::new(u.open_partition(u.find_hfs()?)?))?;
    let pkgf: Src = Arc::new(hfs.open_file("KernelDebugKit.pkg")?);
    let x = Xar::open(pkgf.clone())?;
    let p = x.file("KDK.pkg/Payload")?;
    let payload: Src = Arc::new(Sect { inner: pkgf.clone(), start: p.offset, size: p.length });
    for &k in &need {
        let _ = payload.read_vec(ch[k].head, (16 + ch[k].stored) as usize)?;
    }
    println!("  dmg bytes for the needed chunks with an index (no header walk): {} touched of {}", gb(cold.touched_bytes()), gb(cold.len()));
    Ok(())
}

// ------------------------------------------------------------------------------------------------ sample

/// Live: the App cryptex fetched with verified range requests and written straight into an APFS image (no
/// extracted tree on disk), then read back and compared with the files of an earlier extraction.
pub fn sample(a: &Args) -> Result<()> {
    let t0 = std::time::Instant::now();
    let (pkg, _) = open_pkg(a)?;
    let l = walk_layers(pkg.clone(), true)?;
    let member = "AssetData/payloadv2/image_patches/cryptex-app";
    let (e, off) = l.member(member)?;
    println!("{member}: {} in the zip (method {}), {} decoded", gb(e.csize), e.method, gb(e.size));
    let s0 = pkg.snap();
    // prefetch the member's blocks on several connections, then read it
    let pr = l.pkg_ranges(off, off + e.csize)?;
    let blocks: Vec<usize> = pr.iter().flat_map(|&(s, e)| pkg.block_of(s)..=pkg.block_of(e - 1)).collect();
    pkg.prefetch(&blocks, a.num("threads", 4) as usize)?;
    let raw = l.zip_file.read_vec(off, e.csize as usize)?;
    let patch = if e.method == 8 {
        let mut v = Vec::with_capacity(e.size as usize);
        flate2_lite::inflate(&raw, &mut v)?;
        v
    } else {
        raw
    };
    println!("  fetched: {} in {:.1}s", pkg.snap().since(s0), t0.elapsed().as_secs_f64());
    // skeleton in memory-backed temp file is unavoidable for the APFS reader; it is small (metadata only)
    let patch: Src = Arc::new(patch);
    let work = std::path::PathBuf::from(a.opt("work").unwrap_or("data"));
    let skel = work.join("cryptex-app.skeleton");
    let mut f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&skel)?;
    ridiff::apply_skeleton(&*patch, &mut f, &mut |_, _| {}, 4)?;
    drop(f);
    println!("  skeleton: {} allocated", gb(du(&skel)));
    let fd = ridiff::ForkData::open(Box::new(Sect { inner: patch.clone(), start: 0, size: patch.len() }), 4)?;
    let mut c = apfs::Container::open(Box::new(FileAt::open(&skel)?))?;
    c.set_external_forks(Box::new(fd));
    let vols = c.volumes()?;
    let idx = vols.iter().find(|v| v.role == 1).or(vols.first()).context("no volume")?.index;
    let live = c.open_volume(idx)?;
    let vol = live.latest_snapshot()?.unwrap_or(live);
    // straight into the writer's tree: file contents as bytes in memory, no extracted tree
    let mut tree = w::Tree::default();
    let mut root = w::Ino::new(w::Kind::Dir);
    root.perm = 0o755;
    tree.inodes.push(root);
    let mut stack = vec![(2u64, 0usize, String::new())];
    let (mut nfiles, mut nbytes) = (0u64, 0u64);
    let mut sums = Vec::new();
    while let Some((id, parent, dir)) = stack.pop() {
        for d in vol.list_dir(id)? {
            let i = vol.inode(d.id)?;
            let p = if dir.is_empty() { d.name.clone() } else { format!("{dir}/{}", d.name) };
            let mut n = if i.is_dir() {
                w::Ino::new(w::Kind::Dir)
            } else if i.is_symlink() {
                w::Ino::new(w::Kind::Symlink(vol.readlink(&i)?))
            } else if i.is_file() {
                let mut n = w::Ino::new(w::Kind::File);
                let data = vol.read_file(&i)?;
                sums.push((p.clone(), hex(&Sha256::digest(&data))));
                n.size = data.len() as u64;
                nbytes += n.size;
                nfiles += 1;
                n.data = w::Data::Bytes(data);
                n
            } else {
                continue;
            };
            n.perm = i.mode & 0o7777;
            n.uid = i.uid;
            n.gid = i.gid;
            n.mtime = i.mtime;
            let k = tree.inodes.len();
            tree.inodes.push(n);
            tree.ents.push(w::Ent { parent, name: d.name.clone(), ino: k });
            if i.is_dir() {
                stack.push((d.id, k, p));
            }
        }
    }
    drop(vol);
    drop(c);
    let _ = std::fs::remove_file(&skel);
    let img = work.join("cryptex-app.apfs.img");
    let o = w::Opts { size: None, vol_uuid: [1; 16], nx_uuid: [2; 16], volname: "AppCryptex".into(), case_sensitive: false, role: 0, preboot: None, gpt: false, time: Some(0) };
    let r = w::write(&tree, &img, &o)?;
    println!("  APFS image written straight from the patch: {nfiles} files, {} ({} files in the writer report), image {} allocated", gb(nbytes), r.files, gb(du(&img)));
    // read back and compare with the reference extraction (sha256 per file)
    let c = apfs::Container::open(Box::new(FileAt::open(&img)?))?;
    let v = c.open_volume(0)?;
    let (mut ok, mut bad) = (0, 0);
    let reference = a.opt("reference");
    for (p, sum) in &sums {
        let i = v.lookup(p, false)?;
        let back = hex(&Sha256::digest(&v.read_file(&i)?));
        // an earlier m27-extract part (tree, blobs or packs store): its TSV says where each file's content is
        let refsum = reference.map(|r| {
            let dir = std::path::Path::new(r);
            let tsv = dir.with_extension("tsv");
            anathema_media::m27::read_content(dir, &tsv, p).map(|d| hex(&Sha256::digest(&d)))
        });
        let same_ref = match refsum {
            Some(Some(s)) => s == *sum,
            Some(None) => false,
            None => true,
        };
        if back == *sum && same_ref {
            ok += 1;
        } else {
            bad += 1;
            if bad < 5 {
                println!("  mismatch: {p}");
            }
        }
    }
    println!("  read back: {ok} files match{}, {bad} differ; total {:.1}s", if reference.is_some() { " (and the earlier extraction)" } else { "" }, t0.elapsed().as_secs_f64());
    if a.opt("keep").is_none() {
        let _ = std::fs::remove_file(&img);
    }
    Ok(())
}

mod flate2_lite {
    use anyhow::Result;
    use std::io::Read;
    pub fn inflate(raw: &[u8], out: &mut Vec<u8>) -> Result<()> {
        flate2::read::DeflateDecoder::new(raw).read_to_end(out)?;
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------ speed

/// Live throughput of `--mb` MB from `--at` (an unneeded region) on 1..N connections, unverified blocks and
/// verified 10 MiB chunk-list blocks; nothing is kept.
pub fn speed(a: &Args) -> Result<()> {
    let (pkg, _) = open_pkg(a)?;
    let at = a.num("at", 5_000_000_000);
    let mb = a.num("mb", 256);
    let threads = a.num("threads", 4) as usize;
    let s0 = pkg.snap();
    let t = std::time::Instant::now();
    let first = pkg.block_of(at);
    let last = pkg.block_of(at + mb * 1_000_000 - 1);
    let bl: Vec<usize> = (first..=last).collect();
    pkg.prefetch(&bl, threads)?;
    let d = pkg.snap().since(s0);
    let secs = t.elapsed().as_secs_f64();
    println!("{threads} connections: {d}; wall {secs:.1}s = {:.1} MB/s", d.bytes as f64 / 1e6 / secs);
    let _ = blocks::host;
    Ok(())
}

// ------------------------------------------------------------------------------------------------ hops

/// Live: the cost of having no index. Walks a member's literal-stream chunk headers with one 16 byte range
/// request each, on one keep-alive connection, from `--from` to `--to` (chunk numbers); compares with a sidecar index.
pub fn hops(a: &Args) -> Result<()> {
    let (pkg, p) = open_pkg(a)?;
    let l = walk_layers(pkg.clone(), false)?;
    let member = a.opt("member").unwrap_or("AssetData/payloadv2/image_patches/cryptex-system-rosetta");
    let (e, off) = l.member(member)?;
    let pr = l.pkg_ranges(off, off + e.csize)?;
    // patch offset -> pkg offset through the (few) extents
    let map = |x: u64| -> u64 {
        let mut base = 0u64;
        for &(s, t) in &pr {
            if x < base + (t - s) {
                return s + (x - base);
            }
            base += t - s;
        }
        u64::MAX
    };
    let patch: Src = Arc::new(Sect { inner: l.zip_file.clone(), start: off, size: e.csize });
    let hdr = ridiff::parse_header(&*patch)?;
    let http = Http::open(&p.url)?;
    let want: Vec<(u64, u64)> = match a.opt("index") {
        Some(f) => std::fs::read_to_string(f)?.lines().filter(|l| !l.starts_with('#')).map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            (c[0].parse().unwrap(), c[1].parse().unwrap())
        }).collect(),
        None => Vec::new(),
    };
    let (from, to) = (a.num("from", 0) as usize, a.num("to", u64::MAX) as usize);
    let mut pos = hdr.literal.start + 12;
    let (mut n, mut k) = (0usize, 0usize);
    let t = std::time::Instant::now();
    let mut mism = 0;
    while pos < hdr.literal.end && k < to {
        if k >= from {
            let h = http.fetch(map(pos), 16)?;
            let stored = u64::from_be_bytes(h[8..].try_into().unwrap());
            if let Some(&(wh, ws)) = want.get(k) {
                if wh != pos || ws != stored {
                    mism += 1;
                }
            }
            pos += 16 + stored;
            n += 1;
        } else {
            // before --from: take the index (or stop)
            let &(wh, ws) = want.get(k).context("--from needs --index")?;
            ensure!(wh == pos, "index disagrees at chunk {k}");
            pos += 16 + ws;
        }
        k += 1;
    }
    let s = t.elapsed().as_secs_f64();
    println!("{n} header hops in {s:.1}s = {:.1} ms each on one connection; {mism} disagree with the index", s * 1000.0 / n.max(1) as f64);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_counts_blocks_and_requests() {
        assert_eq!(merge(vec![(5, 10), (0, 3), (10, 12)], 0), [(0, 3), (5, 12)]);
        // 0..3 and 5..12 in blocks of 4: blocks 0..3 (0,1,2), one request
        assert_eq!(cover(&[(0, 3), (5, 12)], 4, 100), (12, 1));
        assert_eq!(cover(&[(0, 1), (20, 21)], 4, 100), (8, 2));
        assert_eq!(cover(&[(0, 16)], 4, 8), (16, 2));
    }

    #[test]
    fn index_walks_chunk_headers() {
        let mut s = b"pbzx".to_vec();
        s.extend(16u64.to_be_bytes());
        for (len, data) in [(16u64, vec![7u8; 16]), (5, vec![1; 5])] {
            s.extend(len.to_be_bytes());
            s.extend((data.len() as u64).to_be_bytes());
            s.extend(&data);
        }
        let (nominal, ch) = index(&s, 0, s.len() as u64).unwrap();
        assert_eq!(nominal, 16);
        assert_eq!(ch.len(), 2);
        assert_eq!((ch[1].head, ch[1].lit, ch[1].len), (12 + 32, 16, 5));
        assert_eq!(decode(&ch[0], vec![7; 16]).unwrap(), vec![7; 16]);
    }
}
