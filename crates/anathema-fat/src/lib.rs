//! Files of a boot partition change by one sector written to it. A rename on FAT is several writes, and whoever does it
//! (Linux, the fatfs crate, a firmware) takes the old name away before the new one is whole: a PC that loses its power
//! between them has the file under no name. A directory entry is 32 bytes inside one sector, which is written or not.
//!
//! [`Fat::take_over`] is for an update of files that are there, [`Fat::name`] for an installer whose file waits under
//! another name, [`Fat::mend`] for what an ordinary removal leaves when it is cut, [`Fat::room`] and [`Fat::folder`] for
//! folders that grow. The partition must not be mounted, and nothing may hold parts of it in a cache of its own that it
//! will still write.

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
    pub fn short_name(&self) -> [u8; 11] {
        self.short
    }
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

/// How many places a file called `name` takes in its folder, at most.
pub fn places(name: &str) -> usize {
    name.encode_utf16().count().div_ceil(13) + 1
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

const DOT: [u8; 11] = *b".          ";
const DOTS: [u8; 11] = *b"..         ";

/// The entry of a folder: no date, as there is no clock here.
fn folder_entry(short: &[u8; 11], first: u64) -> [u8; 32] {
    let (mut e, p) = ([0u8; 32], Place::new(first as u32, 0));
    e[..11].copy_from_slice(short);
    e[11] = DIR;
    for day in [16, 18, 24] {
        e[day] = 0x21; // 1 January 1980, the first there is
    }
    e[20..22].copy_from_slice(&p.high);
    e[26..28].copy_from_slice(&p.low);
    e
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

    /// The number the table has for a cluster.
    fn link(&mut self, c: u64) -> Result<u64, String> {
        let len = if self.root.is_some() { 4 } else { 2 };
        Ok(self.read(self.table + c * len, len)?.iter().rev().fold(0, |a, b| a << 8 | u64::from(*b)) & 0x0FFF_FFFF)
    }

    /// Whoever removes a file gives its clusters free first and takes its name away afterwards. A cut in between leaves a
    /// name that points to free space: the next file written gets that space, and loses it when the name is removed once
    /// more. This takes such names away, among Anathema's own files and folders, and what a folder shows that was given
    /// more room and not emptied (see [`Fat::room`]). It has to come before anything else is written.
    /// What it took.
    pub fn mend(&mut self) -> Result<Vec<String>, String> {
        let mut done = vec![];
        // on a shared boot partition the rest of EFI/BOOT is another system's, and a loader in use is never removed
        const LOADERS: &[&str] = &["BOOTX64.EFI.new", "BOOTX64.EFI.prev", "BOOTX64.EFI.prev.new", "BOOTX64.EFI.prev-absent"];
        let mut todo = vec![];
        for (folder, ours) in [("anathema", None), ("EFI/BOOT", Some(LOADERS)), ("EFI/Anathema", Some(LOADERS))] {
            if let Some(f) = self.look(folder, true)? {
                todo.push((folder.to_string(), u64::from(f.place.first()), ours));
            }
        }
        let mut seen: Vec<u64> = todo.iter().map(|t| t.1).collect();
        while let Some((folder, at, ours)) = todo.pop() {
            if folder != "EFI/BOOT" {
                match self.weed(at)? {
                    0 => {}
                    n => done.push(format!("{n} places of {folder} that were never written")),
                }
                // a name can have come to the drive without the ones before it: the next one written wakes it
                if self.close(at, &mut || Ok(()))? {
                    done.push(format!("what was behind the end of {folder}"));
                }
            }
            done.extend(self.untwin(at, ours, folder.starts_with("anathema/"))?.into_iter().map(|n| format!("{folder}/{n}, a second name")));
            for e in self.entries(Some(at))? {
                let first = u64::from(e.place.first());
                let mine = ours.is_none_or(|o| o.iter().any(|n| e.name.eq_ignore_ascii_case(n)));
                if !mine || first == 0 || e.short == DOT || e.short == DOTS {
                    continue;
                }
                let gone = match e.dir {
                    false => !self.is_whole(first)?,
                    // a folder is given back from its first cluster on, and only when nothing is in it. With another
                    // damage it still has its files
                    true => ours.is_none() && first >= 2 && first < self.clusters + 2 && self.link(first)? == 0,
                };
                if gone {
                    self.erase(&e)?;
                    done.push(format!("{folder}/{}", e.name));
                } else if e.dir && ours.is_none() && !seen.contains(&first) && self.is_below(first, at)? {
                    seen.push(first);
                    todo.push((format!("{folder}/{}", e.name), first, None));
                }
            }
        }
        Ok(done)
    }

    /// A file gets another name in two places of its folder: the old one goes, the new one comes. A drive that loses only
    /// the first of the two after a cut leaves both on the same contents, and whoever removes one of them gives away what
    /// the other still has. So the name the file had before goes, and nothing is given free. What it took.
    ///
    /// A [`Swap`] with the .prev file that is half done looks the same, and there the file itself has to stay. Only where
    /// `renamed` says that nothing is swapped does it make way for its .prev.
    fn untwin(&mut self, folder: u64, only: Option<&[&str]>, renamed: bool) -> Result<Vec<String>, String> {
        // files go from .new to their own name, and from that to .prev
        let step = |e: &Entry| match &e.short[8..] {
            b"NEW" => 0,
            b"PRE" => 2,
            _ => 1,
        };
        let mut all = self.entries(Some(folder))?;
        all.retain(|e| !e.dir && e.place.first() >= 2);
        if let Some(only) = only {
            all.retain(|e| e.name.eq_ignore_ascii_case("BOOTX64.EFI") || only.iter().any(|n| e.name.eq_ignore_ascii_case(n)));
        }
        // the later step first, and of two alike the one that still has its long name
        all.sort_by_key(|e| core::cmp::Reverse((step(e), !e.long.is_empty())));
        let mut done = vec![];
        for (i, e) in all.iter().enumerate() {
            // the loader itself can be another system's
            let theirs = only.is_some_and(|o| !o.iter().any(|n| e.name.eq_ignore_ascii_case(n)));
            if !theirs && all[..i].iter().any(|b| b.place == e.place && (renamed || step(e) == 0 || step(b) == step(e))) {
                self.erase(e)?;
                done.push(e.name.clone());
            }
        }
        Ok(done)
    }

    /// Takes the name away and gives nothing free. The entry itself goes first: without it the parts of the long name
    /// mean nothing.
    fn erase(&mut self, e: &Entry) -> Result<(), String> {
        core::iter::once(e.at).chain(e.long.iter().copied()).try_for_each(|at| self.change(at, &[(0, &[GONE])]))
    }

    /// Does the folder at `first` say itself that it is one, and in the folder at `parent`? Whatever else points to it
    /// would lead into another system's.
    fn is_below(&mut self, first: u64, parent: u64) -> Result<bool, String> {
        if !self.is_whole(first)? {
            return Ok(false);
        }
        let all = self.entries(Some(first))?;
        let says = |short, to| all.iter().any(|e| e.dir && e.short == short && u64::from(e.place.first()) == to);
        Ok(says(DOT, first) && says(DOTS, parent))
    }

    /// Can no system have written this place of a folder?
    fn is_junk(&self, r: &[u8; 32]) -> bool {
        let n16 = |i: usize| u64::from(u16::from_le_bytes([r[i], r[i + 1]]));
        if r[0] == GONE {
            return false;
        }
        if r[11] & 0xC0 != 0 {
            return true;
        }
        if r[11] == LONG {
            return !(1..=20).contains(&(r[0] & !0x40)) || r[12] != 0 || n16(26) != 0;
        }
        let dots = r[..11] == DOT || r[..11] == DOTS;
        let bad = |(i, c): (usize, &u8)| *c < 0x20 && !(i == 0 && *c == 5) || b"\"*+,./:;<=>?[\\]|".contains(c) || i == 0 && *c == b' ';
        // FAT16 has something else in the upper half
        let first = n16(26) | if self.root.is_some() { n16(20) << 16 } else { 0 };
        !dots && r[..11].iter().enumerate().any(bad) || first == 1 || first >= self.clusters + 2 || r[11] & DIR != 0 && r[28..] != [0; 4]
    }

    /// Takes away what nobody can have written into this folder of ours. Nothing is given free: whose it was is not
    /// known. How many places.
    fn weed(&mut self, folder: u64) -> Result<usize, String> {
        let junk: Vec<u64> = self.slots(Some(folder))?.iter().filter(|s| self.is_junk(&s.raw)).map(|s| s.at).collect();
        for at in &junk {
            self.change(*at, &[(0, &[GONE])])?;
        }
        Ok(junk.len())
    }

    /// Empties what is behind the end of a folder. Nobody looks there until a new name takes the place of the end, and
    /// not every writer puts a new end behind it.
    fn close(&mut self, folder: u64, settle: &mut dyn FnMut() -> Result<(), String>) -> Result<bool, String> {
        let (mut ended, mut wrote) = (false, false);
        for (start, len) in self.pieces(Some(folder))? {
            for (i, was) in self.read(start, len)?.chunks_exact(SECTOR as usize).enumerate() {
                let mut now = was.to_vec();
                for e in now.chunks_exact_mut(32) {
                    ended |= e[0] == 0;
                    if ended {
                        e.fill(0);
                    }
                }
                if now != was {
                    self.d.write(start + i as u64 * SECTOR, &now).map_err(io)?;
                    wrote = true;
                }
            }
        }
        if wrote {
            settle()?;
        }
        Ok(wrote)
    }

    /// Makes sure that `places` more fit into the folder `path`. Whoever writes a name into a full folder gives it another
    /// cluster and empties that one afterwards: a cut in between leaves a folder full of what was there before, and then
    /// nobody can tell any more what is in use. Here nothing points to a cluster that is not empty. A cut leaves at most
    /// one without a name, for [`Fat::sweep`]. Nothing is done where there is no such folder.
    pub fn room(&mut self, path: &str, places: usize, settle: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        let Some(f) = self.look(path, true)? else { return Ok(()) };
        let first = u64::from(f.place.first());
        self.close(first, settle)?;
        loop {
            let pieces = self.pieces(Some(first))?;
            let all = pieces.len() * self.cluster as usize / 32;
            if all - self.slots(Some(first))?.len() >= places {
                return Ok(());
            }
            if pieces.len() > 1000 {
                return Err(format!("{path} on the boot partition is full"));
            }
            let last = (pieces[pieces.len() - 1].0 - self.data) / self.cluster + 2;
            let new = self.free()?;
            self.take(new, &vec![0; self.cluster as usize], settle)?;
            self.set_link(last, new)?;
            settle()?;
        }
    }

    /// Makes the folder `path`, if it is not there. The folder it goes into must be; its own name has up to 8 letters.
    pub fn folder(&mut self, path: &str, settle: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        let (above, name) = path.rsplit_once('/').ok_or("a folder of the boot partition's root")?;
        if name.is_empty() || name.len() > 8 || !name.bytes().all(|c| c.is_ascii_lowercase()) {
            return Err(format!("{path} is no name for a folder here"));
        }
        if self.is_folder(path)? {
            return Ok(());
        }
        if self.find(path)?.is_some() {
            return Err(format!("{path} on the boot partition is a file"));
        }
        self.room(above, 1, settle)?;
        let above = self.look(above, true)?.ok_or_else(|| format!("{above} is not on the boot partition"))?;
        let above = u64::from(above.place.first());
        let mut empty = vec![0u8; self.cluster as usize];
        let at = self.slots(Some(above))?.len();
        let new = self.free()?;
        empty[..32].copy_from_slice(&folder_entry(&DOT, new));
        empty[32..64].copy_from_slice(&folder_entry(&DOTS, above));
        self.take(new, &empty, settle)?;
        let mut short = [b' '; 11];
        short.iter_mut().zip(name.bytes()).for_each(|(a, b)| *a = b.to_ascii_uppercase());
        let mut e = folder_entry(&short, new);
        e[12] = 0x08; // shown in small letters
        let per = self.cluster as usize / 32;
        let at = self.pieces(Some(above))?[at / per].0 + (at % per * 32) as u64;
        self.change(at, &[(0, &e)])?;
        settle()
    }

    /// A new file, whole before it has a name. Files that others may not find half made or half gone are made, renamed
    /// and removed by these three: the ordinary order leaves, in a folder shared with other systems, a short name without
    /// its long one, and then nobody can tell whose it is. A cut leaves at most clusters without a name.
    pub fn create(&mut self, path: &str, contents: &[u8], settle: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        if !self.mirrored {
            return Err("the boot partition keeps only one of its tables".into());
        }
        if self.find(path)?.is_some() || self.is_folder(path)? {
            return Err(format!("{path} is on the boot partition already"));
        }
        let size = u32::try_from(contents.len()).map_err(|_| format!("{path} is too large"))?;
        let need = contents.len().div_ceil(self.cluster as usize);
        let free: Vec<u64> = (2..).zip(self.links()?.iter().skip(2)).filter(|(_, n)| **n == 0).map(|(c, _)| c).take(need).collect();
        if free.len() < need {
            return Err("the boot partition is full".into());
        }
        for (c, data) in free.iter().zip(contents.chunks(self.cluster as usize)) {
            let mut data = data.to_vec();
            data.resize(self.cluster as usize, 0);
            self.d.write(self.data + (c - 2) * self.cluster, &data).map_err(io)?;
        }
        if need > 0 {
            self.uncounted()?;
            settle()?;
            for (i, c) in free.iter().enumerate() {
                self.set_link(*c, free.get(i + 1).copied().unwrap_or(0x0FFF_FFFF))?;
            }
            settle()?;
        }
        self.enter(path, Place::new(free.first().map_or(0, |c| *c as u32), size), settle)
    }

    /// Gives a file another name in its folder, which must be free. A cut leaves one of them or both, for [`Fat::mend`].
    pub fn rename(&mut self, path: &str, to: &str, settle: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        let e = self.find(path)?.ok_or_else(|| format!("{path} is not on the boot partition"))?;
        let same = |a: &str, b: &str| a.rsplit_once('/').map(|a| a.0) == b.rsplit_once('/').map(|b| b.0);
        if !same(path, to) || self.find(to)?.is_some() || self.is_folder(to)? {
            return Err(format!("{path} cannot get the name {to}"));
        }
        self.enter(to, e.place, settle)?;
        self.leave(&e, settle)
    }

    /// The name goes first, then what only this file had. A damaged partition loses the space.
    pub fn remove(&mut self, path: &str, settle: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        let Some(e) = self.find(path)? else { return Ok(()) };
        self.leave(&e, settle)?;
        if e.place.first() < 2 || !self.mirrored {
            return Ok(());
        }
        let (links, Ok(nameless)) = (self.links()?, self.nameless()) else { return Ok(()) };
        let (mut c, mut mine) = (u64::from(e.place.first()), vec![]);
        while nameless.binary_search(&c).is_ok() && !mine.contains(&c) {
            mine.push(c);
            c = u64::from(links[c as usize]);
        }
        self.uncounted()?;
        // the last one first: what is left of a chain after a cut still has its end
        mine.iter().rev().try_for_each(|c| self.set_link(*c, 0))?;
        settle()
    }

    fn leave(&mut self, e: &Entry, settle: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        self.change(e.at, &[(0, &[GONE])])?;
        settle()?;
        e.long.iter().try_for_each(|at| self.change(*at, &[(0, &[GONE])]))?;
        settle()
    }

    /// Writes a name for `place`: the parts of the long name first, the entry they belong to when they are there.
    fn enter(&mut self, path: &str, place: Place, settle: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        let (above, name) = path.rsplit_once('/').ok_or("a file of the boot partition's root")?;
        let (stem, ext) = name.rsplit_once('.').ok_or_else(|| format!("{path} is no name for a file here"))?;
        if name.len() > 60 || !name.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)) {
            return Err(format!("{path} is no name for a file here"));
        }
        let need = places(name);
        self.room(above, need, settle)?;
        let above = self.look(above, true)?.ok_or_else(|| format!("{above} is not on the boot partition"))?;
        let above = u64::from(above.place.first());
        let slots = self.slots(Some(above))?;
        let mut short = [b' '; 11];
        let letters = |s: &str, n: usize| s.bytes().filter(|c| *c != b'.').take(n).map(|c| c.to_ascii_uppercase()).collect::<Vec<_>>();
        let (stem, ext) = (letters(stem, 6), letters(ext, 3));
        short[..stem.len()].copy_from_slice(&stem);
        short[8..8 + ext.len()].copy_from_slice(&ext);
        short[stem.len()] = b'~';
        // also not one that a removed file had: its long name could still be there
        let n = (b'1'..=b'9').find(|n| {
            short[stem.len() + 1] = *n;
            !slots.iter().any(|s| s.raw[..11] == short)
        });
        n.ok_or_else(|| format!("no short name is left for {path}"))?;
        let mut parts: Vec<[u8; 32]> = vec![];
        let text: Vec<u16> = name.encode_utf16().collect();
        for (i, letters) in text.chunks(13).enumerate() {
            let mut all = [0xFFFFu16; 13];
            all[..letters.len()].copy_from_slice(letters);
            if letters.len() < 13 {
                all[letters.len()] = 0;
            }
            let last = if (i + 1) * 13 >= text.len() { 0x40 } else { 0 };
            let mut r = [0u8; 32];
            (r[0], r[11], r[13]) = (i as u8 + 1 | last, LONG, checksum(&short));
            for (at, c) in (1..11).step_by(2).chain((14..26).step_by(2)).chain([28, 30]).zip(all) {
                r[at..at + 2].copy_from_slice(&c.to_le_bytes());
            }
            parts.insert(0, r);
        }
        let mut e = [0u8; 32];
        e[..11].copy_from_slice(&short);
        e[11] = 0x20;
        (e[20], e[21], e[26], e[27]) = (place.high[0], place.high[1], place.low[0], place.low[1]);
        e[28..].copy_from_slice(&place.size);
        parts.push(e);
        let hole = slots.windows(parts.len()).position(|w| w.iter().all(|s| s.raw[0] == GONE));
        let (at, pieces, per) = (hole.unwrap_or(slots.len()), self.pieces(Some(above))?, self.cluster as usize / 32);
        for (i, r) in (at..).zip(&parts) {
            self.change(pieces[i / per].0 + (i % per * 32) as u64, &[(0, r)])?;
            // nothing may stand behind an end that is still there after a cut
            settle()?;
        }
        Ok(())
    }

    fn free(&mut self) -> Result<u64, String> {
        let c = self.links()?.iter().skip(2).position(|n| *n == 0);
        c.map(|c| c as u64 + 2).ok_or_else(|| "the boot partition is full".into())
    }

    /// The free cluster `c` gets `contents` and is in use from then on, the end of a chain nobody points to yet.
    fn take(&mut self, c: u64, contents: &[u8], settle: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        if !self.mirrored {
            return Err("the boot partition keeps only one of its tables".into());
        }
        for (i, sector) in contents.chunks_exact(SECTOR as usize).enumerate() {
            self.d.write(self.data + (c - 2) * self.cluster + i as u64 * SECTOR, sector).map_err(io)?;
        }
        self.uncounted()?;
        settle()?;
        self.set_link(c, 0x0FFF_FFFF)?;
        settle()
    }

    fn set_link(&mut self, c: u64, to: u64) -> Result<(), String> {
        let (wide, to) = (self.root.is_some(), (to as u32).to_le_bytes());
        let len = if wide { 4 } else { 2 };
        for copy in 0..self.tables.0 {
            let at = self.table + copy * self.tables.1 + c * len;
            // the top four bits of FAT32 are nobody's to change
            let keep = if wide { self.read(at, 4)?[3] & 0xF0 } else { 0 };
            let n = if wide { [to[0], to[1], to[2], to[3] & 0x0F | keep] } else { [to[0], to[1], 0, 0] };
            self.change(at, &[(0, &n[..len as usize])])?;
        }
        Ok(())
    }

    /// How much is free is not known from now on: whoever wants to know counts.
    fn uncounted(&mut self) -> Result<(), String> {
        let Some(at) = self.info else { return Ok(()) };
        if self.read(at, SECTOR)?.starts_with(b"RRaA") {
            self.change(at, &[(488, &[0xFF; 4])])?;
        }
        Ok(())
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
        self.uncounted()?;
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
