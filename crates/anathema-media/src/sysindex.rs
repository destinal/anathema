//! Single files of the system volume out of Apple's installer, without the other ten gigabytes. The volume is one
//! Apple Archive, cut into independently compressed chunks of 16 MB. An index says in which chunks a file's bytes are,
//! so an update can ask Apple's server for just those chunks. Facts about Apple's files (names, offsets, lengths,
//! hashes), no Apple bytes. Made once per pinned build by `anathema-media system-index`.
//!
//! Format: `key value` lines, `chunks N` and that many lines `member head stored len at sha256`, then `files N` and
//! that many lines `at size sha256 path` (tab separated). A chunk in a deflated member may have two more: the bit of the
//! member's data where a deflate block begins, and how much comes out before it. Started there ([`crate::inflate`]) the chunk comes
//! out right, which was tried; without it everything before the chunk has to be downloaded too. `head` is the offset of the chunk's 16 byte header in the
//! inflated zip member, `at` the offset in the decoded archive, `sha256` that of the stored chunk or of the file's contents.

use crate::hash::hex;
use crate::inflate::Inflate;
use crate::kdk::pbzx;
use crate::m27::{parse_links, AssetLayout, HardLinks, Src};
use crate::{aa, zip};
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const PREFIX: &str = "AssetData/payloadv2/payload.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub member: u32,
    pub head: u64,
    pub stored: u64,
    pub len: u64,
    pub at: u64,
    pub sha256: String,
    /// a place to start reading a deflated member at: the bit, and the inflated offset
    pub from: Option<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub at: u64,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    pub build: String,
    /// Only the chunks some file of the index is in, by `at`.
    pub chunks: Vec<Chunk>,
    pub files: BTreeMap<String, Place>,
}

struct Counted<R>(R, Arc<AtomicU64>);
impl<R: Read> Read for Counted<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(b)?;
        self.1.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

fn payloads(l: &AssetLayout) -> Result<Vec<&zip::Entry>> {
    let mut v: Vec<(u32, &zip::Entry)> = l.entries.iter().filter_map(|e| Some((e.name.strip_prefix(PREFIX)?.parse().ok()?, e))).collect();
    v.sort_by_key(|p| p.0);
    ensure!(!v.is_empty() && v.iter().enumerate().all(|(i, p)| p.0 as usize == i), "the system's payload members are not numbered from 0");
    Ok(v.into_iter().map(|p| p.1).collect())
}

/// A payload member from its start. Apple's zip deflates about half of them, although they hold compressed chunks already:
/// those can only be read from the front.
fn member(l: &AssetLayout, e: &zip::Entry) -> Result<Box<dyn Read + Send>> {
    let start = l.data_offset(e)?;
    let raw = io::BufReader::with_capacity(4 << 20, crate::tahoe::ArcCursor { r: l.zip_file(), pos: start, end: start + e.csize });
    Ok(match e.method {
        0 => Box::new(raw),
        8 => Box::new(flate2::read::DeflateDecoder::new(raw)),
        m => anyhow::bail!("unsupported zip method {m} for {}", e.name),
    })
}

/// The wanted names of the file at `path`: Apple's archive has one entry for a file with several (hard links).
fn names<'a>(path: &'a str, links: &'a HardLinks, want: &dyn Fn(&str) -> bool) -> Vec<&'a str> {
    let more = links.get(path).into_iter().flatten().map(String::as_str);
    std::iter::once(path).chain(more).map(|p| p.trim_start_matches('/')).filter(|p| want(p)).collect()
}

/// Reads the whole system payload of `src` and says where the files are that `want` names (without the first /).
pub fn make(src: Src, build: &str, want: &dyn Fn(&str) -> bool) -> Result<Index> {
    let l = AssetLayout::open(src)?;
    let mut links = String::new();
    if let Some(e) = l.entry("AssetData/payloadv2/links.txt") {
        member(&l, e)?.read_to_string(&mut links).context("links.txt")?;
    }
    let links = parse_links(&links)?;
    let (mut chunks, mut at) = (Vec::new(), 0u64);
    let mut pending = std::collections::VecDeque::new();
    for (m, e) in payloads(&l)?.into_iter().enumerate() {
        let mut r = member(&l, e)?;
        r.read_exact(&mut [0u8; 12])?;
        let mut head = 12u64;
        while head < e.size {
            let mut h = [0u8; 16];
            r.read_exact(&mut h)?;
            let word = |i: usize| u64::from_be_bytes(h[i..i + 8].try_into().unwrap());
            let (len, stored) = (word(0), word(8));
            ensure!(stored <= 1 << 30 && len <= 1 << 30, "{}: implausible chunk", e.name);
            let mut b = vec![0u8; stored as usize];
            r.read_exact(&mut b)?;
            chunks.push(Chunk { member: m as u32, head, stored, len, at, sha256: hex(&Sha256::digest(&b)), from: None });
            (head, at) = (head + 16 + stored, at + len);
        }
        ensure!(head == e.size, "{}: the chunks do not fill it", e.name);
        let r = member(&l, e)?;
        pending.push_back((e.name.clone(), r));
    }
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    let pos = Arc::new(AtomicU64::new(0));
    let mut r = aa::Reader::new(Counted(io::BufReader::with_capacity(1 << 20, crate::tahoe::Chain::new(pending, threads)), pos.clone()));
    let mut files = BTreeMap::new();
    while let Some(e) = r.next_entry()? {
        let names = names(&e.path, &links, want);
        if e.kind != aa::Kind::File || names.is_empty() {
            continue;
        }
        let start = pos.load(Ordering::Relaxed);
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut size = 0u64;
        loop {
            let n = r.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            size += n as u64;
        }
        let place = Place { at: start, size, sha256: hex(&h.finalize()) };
        files.extend(names.into_iter().map(|n| (n.to_string(), place.clone())));
    }
    let used: BTreeSet<usize> = files.values().flat_map(|p| spans(&chunks, p)).collect();
    let mut kept: Vec<Chunk> = used.into_iter().map(|i| chunks[i].clone()).collect();
    for (m, e) in payloads(&l)?.into_iter().enumerate().filter(|m| m.1.method == 8) {
        starts(&l, e, &mut kept.iter_mut().filter(|c| c.member == m as u32).collect::<Vec<_>>())?;
    }
    Ok(Index { build: build.into(), chunks: kept, files })
}

/// A member's data from the byte that holds `bit` on. `piece`: how much is asked for at once.
fn middle(l: &AssetLayout, e: &zip::Entry, bit: u64, piece: usize) -> Result<Box<dyn Read + Send>> {
    let start = l.data_offset(e)?;
    let raw = crate::tahoe::ArcCursor { r: l.zip_file(), pos: start + bit / 8, end: start + e.csize };
    Ok(Box::new(Inflate::new(io::BufReader::with_capacity(piece, raw), (bit % 8) as u32)?))
}

/// Finds for each chunk of the deflated member `e` the last block to start at, or an earlier one when the chunk repeats
/// something from before it.
fn starts(l: &AssetLayout, e: &zip::Entry, chunks: &mut [&mut Chunk]) -> Result<()> {
    let Some(end) = chunks.last().map(|c| c.head + 16) else { return Ok(()) };
    let start = l.data_offset(e)?;
    let raw = crate::tahoe::ArcCursor { r: l.zip_file(), pos: start, end: start + e.csize };
    let mut i = Inflate::new(io::BufReader::with_capacity(4 << 20, raw), 0)?;
    i.blocks = Some(Vec::new());
    io::copy(&mut i.by_ref().take(end), &mut io::sink())?;
    let blocks = i.blocks.take().unwrap_or_default();
    for c in chunks {
        let last = blocks.partition_point(|b| b.1 <= c.head + 16);
        for back in [1, 2, 4, 16, 64] {
            let Some(&from) = last.checked_sub(back).and_then(|i| blocks.get(i)) else { break };
            let mut r = middle(l, e, from.0, 1 << 20)?;
            let mut b = vec![0u8; c.stored as usize];
            io::copy(&mut r.by_ref().take(c.head + 16 - from.1), &mut io::sink())?;
            if r.read_exact(&mut b).is_ok() && hex(&Sha256::digest(&b)) == c.sha256 {
                c.from = Some(from);
                break;
            }
        }
    }
    Ok(())
}

/// The chunks (sorted by `at`) a file has bytes in.
fn spans(chunks: &[Chunk], p: &Place) -> std::ops::Range<usize> {
    if p.size == 0 {
        return 0..0;
    }
    chunks.partition_point(|c| c.at + c.len <= p.at)..chunks.partition_point(|c| c.at < p.at + p.size)
}

impl Index {
    pub fn format(&self) -> String {
        let mut t = format!("anathema file index 1\nbuild {}\nchunks {}\n", self.build, self.chunks.len());
        for c in &self.chunks {
            let from = c.from.map_or(String::new(), |(bit, out)| format!("\t{bit}\t{out}"));
            t += &format!("{}\t{}\t{}\t{}\t{}\t{}{from}\n", c.member, c.head, c.stored, c.len, c.at, c.sha256);
        }
        t += &format!("files {}\n", self.files.len());
        for (path, p) in &self.files {
            t += &format!("{}\t{}\t{}\t{path}\n", p.at, p.size, p.sha256);
        }
        t
    }

    pub fn parse(t: &str) -> Result<Index> {
        let mut l = t.lines();
        ensure!(l.next() == Some("anathema file index 1"), "not a file index");
        let mut key = |k: &str| -> Result<(String, Vec<Vec<String>>)> {
            let v = l.next().and_then(|x| x.strip_prefix(k)).with_context(|| format!("no line {k:?}"))?.to_string();
            let n = if k == "build " { 0 } else { v.parse::<usize>()? };
            let rows = (0..n).map(|_| l.next().map(|x| x.splitn(if k == "files " { 4 } else { 8 }, '\t').map(str::to_string).collect()).context("cut short"));
            Ok((v, rows.collect::<Result<_>>()?))
        };
        let build = key("build ")?.0;
        let sha = |s: &str| -> Result<String> {
            ensure!(s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()), "bad sha256 {s:?}");
            Ok(s.to_string())
        };
        let mut chunks: Vec<Chunk> = Vec::new();
        for r in key("chunks ")?.1 {
            let (r, from) = r.split_at_checked(6).context("bad chunk line")?;
            let from = match from {
                [] => None,
                [bit, out] => Some((bit.parse()?, out.parse()?)),
                _ => anyhow::bail!("bad chunk line"),
            };
            let [m, h, s, n, a, x] = r else { anyhow::bail!("bad chunk line") };
            let c = Chunk { member: m.parse()?, head: h.parse()?, stored: s.parse()?, len: n.parse()?, at: a.parse()?, sha256: sha(x)?, from };
            ensure!(c.from.is_none_or(|f| f.1 <= c.head + 16 && f.0 < 1 << 53), "bad place to start");
            ensure!(c.stored <= 1 << 30 && c.len <= 1 << 30 && c.at < 1 << 50 && c.head < 1 << 50, "implausible chunk");
            ensure!(chunks.last().is_none_or(|p| p.at + p.len <= c.at), "chunks out of order");
            chunks.push(c);
        }
        let mut files = BTreeMap::new();
        for r in key("files ")?.1 {
            let [a, n, x, path] = &r[..] else { anyhow::bail!("bad file line") };
            let p = Place { at: a.parse()?, size: n.parse()?, sha256: sha(x)? };
            ensure!(p.at < 1 << 50 && p.size < 1 << 40, "implausible file");
            ensure!(!path.starts_with('/') && path.split('/').all(|c| !c.is_empty() && c != "." && c != ".."), "bad path {path:?}");
            ensure!(files.insert(path.clone(), p).is_none(), "{path} is there twice");
        }
        ensure!(l.next().is_none(), "something after the files");
        Ok(Index { build, chunks, files })
    }

    /// The chunks these files need.
    pub fn needed<'a>(&self, paths: impl IntoIterator<Item = &'a str>) -> Result<BTreeSet<usize>> {
        let mut all = BTreeSet::new();
        for path in paths {
            all.extend(spans(&self.chunks, self.files.get(path).with_context(|| format!("{path} is not in the index"))?));
        }
        Ok(all)
    }
}

/// Single files out of an installer source by an index. Chunks are fetched once each and checked, files too.
pub struct Files<'a> {
    index: &'a Index,
    layout: AssetLayout,
    /// the deflated member being read, how far, and by number
    front: std::cell::RefCell<Option<(u32, u64, Box<dyn Read + Send>)>>,
}

impl<'a> Files<'a> {
    pub fn open(src: Src, index: &'a Index) -> Result<Self> {
        let layout = AssetLayout::open(src)?;
        payloads(&layout)?;
        Ok(Files { index, layout, front: Default::default() })
    }

    /// Bytes of the package that reading `chunks` takes.
    pub fn cost(&self, chunks: &BTreeSet<usize>) -> Result<u64> {
        let members = payloads(&self.layout)?;
        // of a member read from its front or from one place on: from where, to where
        let mut runs: BTreeMap<u32, (u64, u64)> = BTreeMap::new();
        let mut n = 0;
        for c in chunks.iter().map(|&i| &self.index.chunks[i]) {
            match members.get(c.member as usize).context("the package has fewer payload members than the index")?.method {
                0 => n += c.stored + 16,
                _ => {
                    let run = runs.entry(c.member).or_default();
                    if let Some((_, out)) = c.from.filter(|f| f.1 > run.1) {
                        n += run.1 - run.0;
                        *run = (out, out);
                    }
                    run.1 = run.1.max(c.head + 16 + c.stored);
                }
            }
        }
        Ok(n + runs.values().map(|r| r.1 - r.0).sum::<u64>())
    }

    fn chunk(&self, i: usize) -> Result<Vec<u8>> {
        let c = &self.index.chunks[i];
        let members = payloads(&self.layout)?;
        let e = members.get(c.member as usize).context("the package has fewer payload members than the index")?;
        let mut b = vec![0u8; c.stored as usize];
        if e.method == 0 {
            self.layout.member_file(e)?.read_exact_at(c.head + 16, &mut b)?;
        } else {
            let mut front = self.front.borrow_mut();
            let at = front.as_ref().filter(|f| f.0 == c.member && f.1 <= c.head + 16).map(|f| f.1);
            match c.from {
                // reading on is as good while the place lies behind
                Some((bit, out)) if at.is_none_or(|at| at < out) => {
                    let piece = (c.head + 16 - out + c.stored) as usize + (4 << 10);
                    *front = Some((c.member, out, middle(&self.layout, e, bit, piece)?));
                }
                _ if at.is_none() => *front = Some((c.member, 0, member(&self.layout, e)?)),
                _ => {}
            }
            let (_, at, r) = front.as_mut().unwrap();
            io::copy(&mut r.by_ref().take(c.head + 16 - *at), &mut io::sink())?;
            r.read_exact(&mut b)?;
            *at = c.head + 16 + c.stored;
        }
        ensure!(hex(&Sha256::digest(&b)) == c.sha256, "chunk {} of payload {} is not the one the index names", c.head, c.member);
        pbzx::decode(c.len, b).map_err(|e| anyhow::anyhow!(e))
    }

    /// Calls `put` with each file's contents, in the order of the package, holding at most the chunks one file spans.
    pub fn read<'b>(&self, paths: impl IntoIterator<Item = &'b str>, put: &mut dyn FnMut(&str, Vec<u8>) -> Result<()>) -> Result<()> {
        let mut list: Vec<(&str, &Place)> = Vec::new();
        for path in paths {
            list.push((path, self.index.files.get(path).with_context(|| format!("{path} is not in the index"))?));
        }
        list.sort_by_key(|p| p.1.at);
        let mut held: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        for (path, p) in list {
            let span = spans(&self.index.chunks, p);
            held.retain(|i, _| *i >= span.start);
            let mut out = Vec::with_capacity(p.size as usize);
            for i in span {
                if !held.contains_key(&i) {
                    held.insert(i, self.chunk(i)?);
                }
                let (c, b) = (&self.index.chunks[i], &held[&i]);
                let (from, to) = (p.at.max(c.at) - c.at, (p.at + p.size).min(c.at + c.len) - c.at);
                out.write_all(b.get(from as usize..to as usize).context("a chunk is shorter than the index says")?)?;
            }
            ensure!(out.len() as u64 == p.size && hex(&Sha256::digest(&out)) == p.sha256, "{path} did not come out as Apple's file");
            put(path, out)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> Index {
        let c = |m, at, len| Chunk { member: m, head: 12, stored: len, len, at, sha256: "ab".repeat(32), from: None };
        let f = |at, size| Place { at, size, sha256: "cd".repeat(32) };
        let files = [("usr/bin/a", f(5, 10)), ("usr/bin/a b", f(15, 1)), ("usr/bin/c", f(12, 30)), ("usr/bin/empty", f(20, 0))];
        Index { build: "26C62".into(), chunks: vec![c(0, 0, 16), c(0, 16, 16), c(1, 40, 16)], files: files.into_iter().map(|(p, f)| (p.to_string(), f)).collect() }
    }

    #[test]
    fn text_and_back() {
        let i = index();
        assert_eq!(Index::parse(&i.format()).unwrap(), i);
        let mut with = index();
        with.chunks[1].from = Some((77, 9));
        assert_eq!(Index::parse(&with.format()).unwrap(), with);
        with.chunks[1].from = Some((77, 29));
        assert!(Index::parse(&with.format()).is_err(), "it begins after the chunk");
        for (from, to) in [("usr/bin/a\n", "/usr/bin/a\n"), ("usr/bin/a\n", "usr/../a\n"), ("chunks 3", "chunks 2"), ("files 4", "files 5"), ("abab", "abxb")] {
            assert!(Index::parse(&i.format().replacen(from, to, 1)).is_err(), "{to}");
        }
    }

    /// Phone's helper is FaceTime's under another name, and only the first name is in the archive.
    #[test]
    fn a_file_is_found_under_each_of_its_names() {
        let l = parse_links("=a/FaceTime\n+a/Phone\n+a/MacInCall\n").unwrap();
        assert_eq!(names("a/FaceTime", &l, &|_| true), ["a/FaceTime", "a/Phone", "a/MacInCall"]);
        assert_eq!(names("a/FaceTime", &l, &|p| p == "a/Phone"), ["a/Phone"]);
        assert_eq!(names("/a/other", &l, &|p| p == "a/other"), ["a/other"]);
        assert!(names("a/FaceTime", &l, &|_| false).is_empty());
    }

    #[test]
    fn a_file_names_the_chunks_it_touches() {
        let i = index();
        let need = |p: &[&str]| i.needed(p.iter().copied()).unwrap().into_iter().collect::<Vec<_>>();
        assert_eq!(need(&["usr/bin/a"]), [0]);
        assert_eq!(need(&["usr/bin/a b"]), [0]);
        assert_eq!(need(&["usr/bin/c"]), [0, 1, 2]);
        assert_eq!(need(&["usr/bin/empty"]), [] as [usize; 0]);
        assert!(i.needed(["usr/bin/x"]).is_err());
    }
}
