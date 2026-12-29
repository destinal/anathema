//! Files of a boot partition change by one sector written to it. A rename on FAT is several writes, and whoever does it
//! (Linux, the fatfs crate, a firmware) takes the old name away before the new one is whole: a PC that loses its power
//! between them has the file under no name. A directory entry is 32 bytes inside one sector, which is written or not.
//!
//! [`Fat::take_over`] is for an update of files that are there, [`Fat::name`] for an installer whose file waits under
//! another name, [`Fat::mend`] for what an ordinary removal leaves when it is cut. The partition must not be mounted, and nothing may hold parts of it in a cache of its own
//! that it will still write.

#![no_std]
#[cfg(not(target_os = "uefi"))]
extern crate std;
extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use alloc::{borrow::ToOwned, boxed::Box, vec};

/// The partition: whole sectors at an offset in bytes, past every file system.
pub trait Disk {
    fn read(&mut self, at: u64, into: &mut [u8]) -> Result<(), String>;
    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), String>;
}

impl Disk for Box<dyn Disk + '_> {
    fn read(&mut self, at: u64, into: &mut [u8]) -> Result<(), String> {
        (**self).read(at, into)
    }
    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), String> {
        (**self).write(at, from)
    }
}

#[cfg(not(target_os = "uefi"))]
impl<D: std::io::Read + std::io::Write + std::io::Seek> Disk for D {
    fn read(&mut self, at: u64, into: &mut [u8]) -> Result<(), String> {
        self.seek(std::io::SeekFrom::Start(at)).and_then(|_| self.read_exact(into)).map_err(|e| e.to_string())
    }
    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), String> {
        self.seek(std::io::SeekFrom::Start(at)).and_then(|_| self.write_all(from)).and_then(|_| self.flush()).map_err(|e| e.to_string())
    }
}

const SECTOR: u64 = 512;
const DIR: u8 = 0x10;
const LABEL: u8 = 0x08;
const LONG: u8 = 0x0F;
/// The first byte of an entry that was removed.
const GONE: u8 = 0xE5;

/// The `swap=` lines of a text that ends with `end`, none if it does not: then it was cut short.
pub fn swaps(text: &str) -> Vec<Swap> {
    if !text.ends_with("\nend\n") {
        return Vec::new();
    }
    // all or none: with one line lost, the files that go back would not fit those that stay
    let whole = text.starts_with("version=") && text.lines().all(|l| l == "end" || l.contains('='));
    let all: Option<Vec<Swap>> = text.lines().filter_map(|l| l.strip_prefix("swap=")).map(|l| l.parse().ok()).collect();
    all.filter(|_| whole).unwrap_or_default()
}

pub struct Fat<D> {
    d: D,
    cluster: u64,
    clusters: u64,
    table: u64,
    data: u64,
    /// FAT32: the root folder's first cluster. FAT16: None, it has a place and length of its own.
    root: Option<u64>,
    root16: (u64, u64),
    /// how many copies of the table there are, and how long one is
    tables: (u64, u64),
    /// FAT32: the sector that says how much is free
    info: Option<u64>,
    /// FAT32 can keep only one of its copies up to date
    mirrored: bool,
    volume: u32,
}

/// The clusters of a partition that were Anathema's to fill or to give back at one moment: the free ones and those of
/// its own files. Kept outside the partition before it is written to, it tells afterwards whose a cluster without a
/// name is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Space {
    volume: u32,
    ours: Vec<u8>,
}

impl Space {
    pub fn to_bytes(&self) -> Vec<u8> {
        [&self.volume.to_le_bytes()[..], &self.ours].concat()
    }
    pub fn from_bytes(b: &[u8]) -> Option<Space> {
        let (v, ours) = b.split_first_chunk::<4>()?;
        Some(Space { volume: u32::from_le_bytes(*v), ours: ours.to_vec() })
    }
    /// Of the same partition?
    pub fn fits(&self, other: &Space) -> bool {
        self.volume == other.volume && self.ours.len() == other.ours.len()
    }
    /// What was ours at either moment.
    pub fn add(&mut self, other: &Space) {
        self.ours.iter_mut().zip(&other.ours).for_each(|(a, b)| *a |= b);
    }
    fn has(&self, c: u64) -> bool {
        self.ours.get(c as usize / 8).is_some_and(|b| b >> (c % 8) & 1 == 1)
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    /// where it is on the partition
    at: u64,
    /// the parts of its long name
    long: Vec<u64>,
    pub name: String,
    short: [u8; 11],
    /// where its contents are: first cluster (two halves) and size, as they stand in the entry
    place: Place,
    pub dir: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    high: [u8; 2],
    low: [u8; 2],
    size: [u8; 4],
}

const NOWHERE: Place = Place { high: [0; 2], low: [0; 2], size: [0; 4] };

impl Place {
    fn new(first: u32, size: u32) -> Place {
        Place { high: ((first >> 16) as u16).to_le_bytes(), low: (first as u16).to_le_bytes(), size: size.to_le_bytes() }
    }
    fn first(&self) -> u32 {
        u32::from(u16::from_le_bytes(self.high)) << 16 | u32::from(u16::from_le_bytes(self.low))
    }
    fn size(&self) -> u32 {
        u32::from_le_bytes(self.size)
    }
}

/// Two files that trade contents: where both were before the first write. Kept as text on the partition, it lets a later
/// start finish what a cut left half done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swap {
    pub path: String,
    pub from: String,
    comes: Place,
    goes: Place,
}

impl core::fmt::Display for Swap {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let (c, g) = (&self.comes, &self.goes);
        write!(f, "{} {} {:08x} {:08x} {:08x} {:08x}", self.path, self.from, c.first(), c.size(), g.first(), g.size())
    }
}

impl core::str::FromStr for Swap {
    type Err = ();
    fn from_str(s: &str) -> Result<Swap, ()> {
        let p: Vec<&str> = s.split(' ').collect();
        let [path, from, n @ ..] = p.as_slice() else { return Err(()) };
        let n: Vec<u32> = n.iter().map(|n| u32::from_str_radix(n, 16)).collect::<Result<_, _>>().map_err(|_| ())?;
        let [a, b, c, d] = n[..] else { return Err(()) };
        Ok(Swap { path: path.to_string(), from: from.to_string(), comes: Place::new(a, b), goes: Place::new(c, d) })
    }
}

impl Entry {
    pub fn size(&self) -> u32 {
        self.place.size()
    }
}

fn io(e: String) -> String {
    format!("the boot partition: {e}")
}

/// One of a folder's places, and where it is on the partition.
struct Slot {
    at: u64,
    raw: [u8; 32],
}

/// What each part of a long name says about the short name it belongs to.
fn checksum(short: &[u8]) -> u8 {
    short.iter().fold(0, |sum: u8, c| sum.rotate_right(1).wrapping_add(*c))
}

/// The long name of the last of `slots`, and where its parts are. They stand right before the entry, the first one next
/// to it, are numbered and carry the checksum of the short name. A power cut leaves parts whose entry was never written or
/// is gone, and any file, another system's too, can get the place after them: taken for its name, it would be ours.
fn long_name(slots: &[Slot]) -> Option<(String, Vec<u64>)> {
    let (e, before) = slots.split_last()?;
    let (sum, mut text, mut parts) = (checksum(&e.raw[..11]), Vec::<u16>::new(), vec![]);
    for (n, s) in (1u8..=20).zip(before.iter().rev()) {
        let r = &s.raw;
        if r[11] & 0x3F != LONG || r[0] & !0x40 != n || r[13] != sum {
            return None;
        }
        text.extend([&r[1..11], &r[14..26], &r[28..32]].concat().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
        parts.push(s.at);
        if r[0] & 0x40 != 0 {
            // a name that fills its parts has no end mark
            let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
            return Some((String::from_utf16_lossy(&text[..end]), parts));
        }
    }
    None
}

fn short_name(e: &[u8]) -> String {
    let part = |b: &[u8]| String::from_utf8_lossy(b).trim_end().to_string();
    match (part(&e[..8]), part(&e[8..11])) {
        (n, x) if x.is_empty() => n,
        (n, x) => format!("{n}.{x}"),
    }
}

impl<D: Disk> Fat<D> {
    pub fn open(mut d: D) -> Result<Fat<D>, String> {
        let mut b = [0u8; SECTOR as usize];
        d.read(0, &mut b).map_err(io)?;
        let n16 = |i: usize| u64::from(u16::from_le_bytes([b[i], b[i + 1]]));
        let n32 = |i: usize| u64::from(u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]));
        let (per_cluster, reserved, fats, roots) = (u64::from(b[13]), n16(14), u64::from(b[16]), n16(17));
        if b[510..] != [0x55, 0xAA] || n16(11) != SECTOR || !per_cluster.is_power_of_two() || reserved == 0 || fats == 0 {
            return Err("the boot partition is not a FAT this can change".into());
        }
        let per_fat = if n16(22) != 0 { n16(22) } else { n32(36) };
        let root16 = reserved + fats * per_fat;
        let data = root16 + (roots * 32).div_ceil(SECTOR);
        let all = if n16(19) != 0 { n16(19) } else { n32(32) };
        // the number of clusters alone says which FAT it is
        let clusters = all.saturating_sub(data) / per_cluster;
        let root = match clusters {
            0..=4084 => return Err("the boot partition is a FAT12, too small for this".into()),
            4085..=65524 => None,
            _ => Some(n32(44)),
        };
        let wide = root.is_some();
        Ok(Fat {
            cluster: per_cluster * SECTOR,
            clusters,
            table: reserved * SECTOR,
            data: data * SECTOR,
            root,
            root16: (root16 * SECTOR, roots * 32),
            tables: (fats, per_fat * SECTOR),
            info: wide.then(|| n16(48)).filter(|s| (1..reserved).contains(s)).map(|s| s * SECTOR),
            mirrored: !wide || n16(40) & 0x80 == 0,
            volume: n32(if wide { 67 } else { 39 }) as u32,
            d,
        })
    }

    fn read(&mut self, at: u64, len: u64) -> Result<Vec<u8>, String> {
        // whole sectors only: a raw device takes nothing else
        let (start, end) = (at / SECTOR * SECTOR, (at + len).div_ceil(SECTOR) * SECTOR);
        let mut b = vec![0u8; (end - start) as usize];
        self.d.read(start, &mut b).map_err(io)?;
        Ok(b[(at - start) as usize..][..len as usize].to_vec())
    }

    /// The pieces of a folder, None = the root.
    fn pieces(&mut self, folder: Option<u64>) -> Result<Vec<(u64, u64)>, String> {
        let Some(mut c) = folder.or(self.root) else { return Ok(vec![self.root16]) };
        let (mut out, wide) = (vec![], self.root.is_some());
        // no folder of a boot partition is longer than that: such a chain runs in a circle
        while out.len() < 1024 {
            if c < 2 {
                break;
            }
            out.push((self.data + (c - 2) * self.cluster, self.cluster));
            let n = self.read(self.table + c * if wide { 4 } else { 2 }, if wide { 4 } else { 2 })?;
            c = n.iter().rev().fold(0, |a, b| a << 8 | u64::from(*b)) & 0x0FFF_FFFF;
            if c >= if wide { 0x0FFF_FFF8 } else { 0xFFF8 } {
                return Ok(out);
            }
        }
        Err("a folder of the boot partition is damaged".into())
    }

    /// The places of a folder up to its end mark, 32 bytes each.
    fn slots(&mut self, folder: Option<u64>) -> Result<Vec<Slot>, String> {
        let mut all = vec![];
        for (start, len) in self.pieces(folder)? {
            for (i, e) in self.read(start, len)?.chunks_exact(32).enumerate() {
                if e[0] == 0 {
                    return Ok(all);
                }
                all.push(Slot { at: start + 32 * i as u64, raw: e.try_into().unwrap() });
            }
        }
        Ok(all)
    }

    fn entries(&mut self, folder: Option<u64>) -> Result<Vec<Entry>, String> {
        let slots = self.slots(folder)?;
        let names = slots.iter().enumerate().filter(|(_, s)| s.raw[0] != GONE && s.raw[11] & LABEL == 0);
        Ok(names.map(|(i, s)| {
            let (e, long) = (&s.raw, long_name(&slots[..=i]));
            Entry {
                at: s.at,
                name: long.as_ref().map_or_else(|| short_name(e), |l| l.0.clone()),
                long: long.map_or(vec![], |l| l.1),
                short: e[..11].try_into().unwrap(),
                place: Place { high: [e[20], e[21]], low: [e[26], e[27]], size: [e[28], e[29], e[30], e[31]] },
                dir: e[11] & DIR != 0,
            }
        }).collect())
    }

    /// `path` with `/` between its parts, in any case. None: it is not there.
    pub fn find(&mut self, path: &str) -> Result<Option<Entry>, String> {
        self.look(path, false)
    }

    pub fn is_folder(&mut self, path: &str) -> Result<bool, String> {
        Ok(self.look(path, true)?.is_some())
    }

    fn look(&mut self, path: &str, dir: bool) -> Result<Option<Entry>, String> {
        let (mut folder, mut parts) = (None, path.split('/').peekable());
        while let Some(p) = parts.next() {
            let last = parts.peek().is_none();
            let hit = self.entries(folder)?.into_iter().find(|e| {
                e.dir == (dir || !last) && (e.name.eq_ignore_ascii_case(p) || short_name(&e.short).eq_ignore_ascii_case(p))
            });
            match hit {
                Some(e) if last => return Ok(Some(e)),
                Some(e) => folder = Some(u64::from(e.place.first())),
                None => return Ok(None),
            }
        }
        Ok(None)
    }

    fn change(&mut self, at: u64, bytes: &[(usize, &[u8])]) -> Result<(), String> {
        let start = at / SECTOR * SECTOR;
        let mut sector = self.read(start, SECTOR)?;
        for (i, b) in bytes {
            sector[(at - start) as usize + i..][..b.len()].copy_from_slice(b);
        }
        self.d.write(start, &sector).map_err(io)
    }

    fn point(&mut self, e: &Entry, to: Place) -> Result<(), String> {
        self.change(e.at, &[(20, &to.high), (26, &to.low), (28, &to.size)])
    }

    /// Does the chain from `first` reach an end, over clusters that are in use?
    fn is_whole(&mut self, first: u64) -> Result<bool, String> {
        let (wide, mut c) = (self.root.is_some(), first);
        let (len, end) = if wide { (4, 0x0FFF_FFF8) } else { (2, 0xFFF8) };
        let (mut have, mut sector) = (u64::MAX, Vec::new());
        for _ in 0..self.clusters {
            if c < 2 || c >= self.clusters + 2 {
                return Ok(false);
            }
            let at = self.table + c * len;
            if at / SECTOR != have {
                have = at / SECTOR;
                sector = self.read(have * SECTOR, SECTOR)?;
            }
            let n = &sector[(at % SECTOR) as usize..][..len as usize];
            c = n.iter().rev().fold(0, |a, b| a << 8 | u64::from(*b)) & 0x0FFF_FFFF;
            if c >= end {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whoever removes a file gives its clusters free first and takes its name away afterwards. A cut in between leaves a
    /// name that points to free space: the next file written gets that space, and loses it when the name is removed once
    /// more. This takes such names away, among Anathema's own files. It has to come before anything else is written.
    /// The names it took.
    pub fn mend(&mut self) -> Result<Vec<String>, String> {
        let mut done = vec![];
        // on a shared boot partition the rest of EFI/BOOT is another system's, and a loader in use is never removed
        const LOADERS: &[&str] = &["BOOTX64.EFI.new", "BOOTX64.EFI.prev", "BOOTX64.EFI.prev.new", "BOOTX64.EFI.prev-absent"];
        for (folder, ours) in [("anathema", None), ("EFI/BOOT", Some(LOADERS)), ("EFI/Anathema", Some(LOADERS))] {
            let Some(f) = self.look(folder, true)? else { continue };
            for e in self.entries(Some(u64::from(f.place.first())))? {
                let first = u64::from(e.place.first());
                let mine = ours.is_none_or(|o| o.iter().any(|n| e.name.eq_ignore_ascii_case(n)));
                if !e.dir && mine && first != 0 && !self.is_whole(first)? {
                    // the entry itself first: without it the parts of the long name mean nothing
                    for at in core::iter::once(e.at).chain(e.long.iter().copied()) {
                        self.change(at, &[(0, &[0xE5])])?;
                    }
                    done.push(format!("{folder}/{}", e.name));
                }
            }
        }
        Ok(done)
    }

    /// The whole table, one number for each cluster; the first two stand for none.
    fn links(&mut self) -> Result<Vec<u32>, String> {
        let len = if self.root.is_some() { 4 } else { 2 };
        let t = self.read(self.table, (self.clusters + 2) * len)?;
        Ok(t.chunks_exact(len as usize).map(|n| n.iter().rev().fold(0, |a, b| a << 8 | u32::from(*b)) & 0x0FFF_FFFF).collect())
    }

    /// Marks the chain from `first`. An error if it does not end, or shares a cluster with a marked one.
    fn mark(&self, links: &[u32], first: u64, seen: &mut [bool]) -> Result<(), String> {
        let end = if self.root.is_some() { 0x0FFF_FFF8 } else { 0xFFF8 };
        let mut c = first as usize;
        loop {
            if c < 2 || c >= links.len() || links[c] == 0 || core::mem::replace(&mut seen[c], true) {
                return Err("the boot partition has a damaged file".into());
            }
            if links[c] >= end {
                return Ok(());
            }
            c = links[c] as usize;
        }
    }

    /// Marks everything in `folder` and below.
    fn mark_all(&mut self, links: &[u32], folder: Option<u64>, seen: &mut [bool]) -> Result<(), String> {
        let mut todo = vec![folder];
        while let Some(f) = todo.pop() {
            for e in self.entries(f)? {
                let first = u64::from(e.place.first());
                if first == 0 || e.dir && (e.name == "." || e.name == "..") {
                    continue;
                }
                self.mark(links, first, seen)?;
                if e.dir {
                    todo.push(Some(first));
                }
            }
        }
        Ok(())
    }

    /// What is free now, in the folder `anathema`, or in one of the files `own`. An error if any of it is damaged.
    pub fn space(&mut self, own: &[&str]) -> Result<Space, String> {
        let links = self.links()?;
        let mut seen = vec![false; links.len()];
        if let Some(f) = self.look("anathema", true)? {
            self.mark_all(&links, Some(u64::from(f.place.first())), &mut seen)?;
        }
        for path in own {
            if let Some(first) = self.find(path)?.map(|e| u64::from(e.place.first())).filter(|f| *f != 0) {
                self.mark(&links, first, &mut seen)?;
            }
        }
        let mut ours = vec![0u8; links.len().div_ceil(8)];
        for c in 2..links.len() {
            ours[c / 8] |= u8::from(links[c] == 0 || seen[c]) << (c % 8);
        }
        Ok(Space { volume: self.volume, ours })
    }

    /// The clusters in use that no file and no folder of the partition has. An error if anything on it is damaged: then
    /// nobody can tell.
    fn nameless(&mut self) -> Result<Vec<u64>, String> {
        let links = self.links()?;
        let mut seen = vec![false; links.len()];
        if let Some(root) = self.root {
            self.mark(&links, root, &mut seen)?;
        }
        self.mark_all(&links, None, &mut seen)?;
        Ok((2..links.len()).filter(|&c| links[c] != 0 && !seen[c]).map(|c| c as u64).collect())
    }

    /// Gives back what a cut left in use without a name, where `was` says that it was ours. How many bytes. Nothing may
    /// be half done: a [`Swap`] that is not finished has a file without a name. Whatever a cut leaves of this, the next
    /// call does.
    pub fn sweep(&mut self, was: &Space) -> Result<u64, String> {
        if was.volume != self.volume || was.ours.len() as u64 != (self.clusters + 2).div_ceil(8) || !self.mirrored {
            return Err("not the boot partition it was".into());
        }
        let lost: Vec<u64> = self.nameless()?.into_iter().filter(|c| was.has(*c)).collect();
        if lost.is_empty() {
            return Ok(0);
        }
        if let Some(at) = self.info {
            let s = self.read(at, SECTOR)?;
            if s.starts_with(b"RRaA") {
                // how much is free is not known: whoever wants to know counts
                self.change(at, &[(488, &[0xFF; 4])])?;
            }
        }
        let wide = self.root.is_some();
        let (len, per_sector) = if wide { (4, SECTOR / 4) } else { (2, SECTOR / 2) };
        for part in lost.chunk_by(|a, b| a / per_sector == b / per_sector) {
            for copy in 0..self.tables.0 {
                let at = self.table + copy * self.tables.1 + part[0] / per_sector * SECTOR;
                let mut sector = self.read(at, SECTOR)?;
                for c in part {
                    let n = &mut sector[(c % per_sector * len) as usize..][..len as usize];
                    // the top four bits of FAT32 are nobody's to change
                    let keep = if wide { n[3] & 0xF0 } else { 0 };
                    n.fill(0);
                    n[len as usize - 1] = keep;
                }
                self.d.write(at, &sector).map_err(io)?;
            }
        }
        Ok(lost.len() as u64 * self.cluster)
    }

    /// Bytes in use that nothing on the partition has.
    pub fn lost(&mut self) -> Result<u64, String> {
        Ok(self.nameless()?.len() as u64 * self.cluster)
    }

    /// What [`Fat::finish`] is to do for `path` to get the contents of `from`. Both must be there. Writes nothing.
    pub fn swap(&mut self, path: &str, from: &str) -> Result<Swap, String> {
        let missing = |p: &str| format!("{p} is not on the boot partition");
        let old = self.find(path)?.ok_or_else(|| missing(path))?.place;
        let new = self.find(from)?.ok_or_else(|| missing(from))?.place;
        if new.size() == 0 {
            return Err(format!("{from} is empty"));
        }
        if old.first() == new.first() {
            return Err(format!("{path} and {from} are the same file"));
        }
        Ok(Swap { path: path.to_owned(), from: from.to_owned(), comes: new, goes: old })
    }

    /// Do `s`, or the rest of it after a cut. Ok(false): it was done already. `settle` returns once everything written is
    /// really on the drive. A cut leaves `path` as it was or with all of the new contents, and never two names for the
    /// same contents, which removing one would destroy: `from` is empty in between.
    pub fn finish(&mut self, s: &Swap, settle: &mut dyn FnMut() -> Result<(), String>) -> Result<bool, String> {
        let steps = self.left(s)?;
        for (e, to) in &steps {
            settle()?;
            self.point(e, *to)?;
        }
        if !steps.is_empty() && !self.left(s)?.is_empty() {
            return Err(format!("{} did not change", s.path));
        }
        Ok(!steps.is_empty())
    }

    /// Is `s` done? An error if the files are not those it was made for.
    pub fn is_done(&mut self, s: &Swap) -> Result<bool, String> {
        Ok(self.left(s)?.is_empty())
    }

    fn left(&mut self, s: &Swap) -> Result<Vec<(Entry, Place)>, String> {
        let other = || format!("{} is not the file it was", s.path);
        let path = self.find(&s.path)?.ok_or_else(other)?;
        let from = self.find(&s.from)?.ok_or_else(other)?;
        let (here, there) = (path.place, from.place);
        if here == s.comes && there == s.goes {
            Ok(vec![])
        } else if here == s.comes && there == NOWHERE {
            Ok(vec![(from, s.goes)])
        } else if here == s.goes && there == NOWHERE {
            Ok(vec![(path, s.comes), (from, s.goes)])
        } else if here == s.goes && there == s.comes {
            Ok(vec![(from.clone(), NOWHERE), (path, s.comes), (from, s.goes)])
        } else {
            Err(other())
        }
    }

    /// `path` gets the contents of `from`, and `from` those `path` had: remove it afterwards. What a cut half way leaves
    /// without a name is only space lost until [`Fat::sweep`].
    pub fn take_over(&mut self, path: &str, from: &str, settle: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        let s = self.swap(path, from)?;
        self.finish(&s, settle).map(drop)
    }

    /// The file `path`, whose name is a short one, is called `name` from now on: 8 and 3 characters, filled up with spaces.
    pub fn name(&mut self, path: &str, name: &[u8; 11]) -> Result<(), String> {
        let e = self.find(path)?.ok_or_else(|| format!("{path} is not on the boot partition"))?;
        // a long name would stay behind and hide the new one
        if !e.name.eq_ignore_ascii_case(&short_name(&e.short)) || e.size() == 0 {
            return Err(format!("{path} cannot be renamed in one write"));
        }
        self.change(e.at, &[(0, name)])
    }
}
