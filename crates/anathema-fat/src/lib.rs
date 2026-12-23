//! Files of a boot partition change by one sector written to it. A rename on FAT is several writes, and whoever does it
//! (Linux, the fatfs crate, a firmware) takes the old name away before the new one is whole: a PC that loses its power
//! between them has the file under no name. A directory entry is 32 bytes inside one sector, which is written or not.
//!
//! [`Fat::take_over`] is for an update of files that are there, [`Fat::name`] for an installer whose file waits under
//! another name. The partition must not be mounted, and nothing may hold parts of it in a cache of its own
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

/// The `swap=` lines of a text that ends with `end`, none if it does not: then it was cut short.
pub fn swaps(text: &str) -> Vec<Swap> {
    if !text.ends_with("\nend\n") {
        return Vec::new();
    }
    text.lines().filter_map(|l| l.strip_prefix("swap=")?.parse().ok()).collect()
}

pub struct Fat<D> {
    d: D,
    cluster: u64,
    table: u64,
    data: u64,
    /// FAT32: the root folder's first cluster. FAT16: None, it has a place and length of its own.
    root: Option<u64>,
    root16: (u64, u64),
}

#[derive(Debug, Clone)]
pub struct Entry {
    /// where it is on the partition
    at: u64,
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
        let root = match all.saturating_sub(data) / per_cluster {
            0..=4084 => return Err("the boot partition is a FAT12, too small for this".into()),
            4085..=65524 => None,
            _ => Some(n32(44)),
        };
        Ok(Fat { d, cluster: per_cluster * SECTOR, table: reserved * SECTOR, data: data * SECTOR, root, root16: (root16 * SECTOR, roots * 32) })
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

    fn entries(&mut self, folder: Option<u64>) -> Result<Vec<Entry>, String> {
        let (mut all, mut long) = (vec![], Vec::<u16>::new());
        for (start, len) in self.pieces(folder)? {
            for (i, e) in self.read(start, len)?.chunks_exact(32).enumerate() {
                match (e[0], e[11]) {
                    (0, _) => return Ok(all),
                    (0xE5, _) => long.clear(),
                    (_, a) if a & 0x3F == LONG => {
                        // the parts of a long name stand before the entry, the last one first
                        let part = [&e[1..11], &e[14..26], &e[28..32]].concat();
                        long.splice(0..0, part.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
                    }
                    (_, a) => {
                        let end = long.iter().position(|c| *c == 0 || *c == 0xFFFF).unwrap_or(long.len());
                        let name = if long.is_empty() { short_name(e) } else { String::from_utf16_lossy(&long[..end]) };
                        long.clear();
                        if a & LABEL == 0 {
                            let place = Place { high: [e[20], e[21]], low: [e[26], e[27]], size: [e[28], e[29], e[30], e[31]] };
                            all.push(Entry { at: start + 32 * i as u64, name, short: e[..11].try_into().unwrap(), place, dir: a & DIR != 0 });
                        }
                    }
                }
            }
        }
        Ok(all)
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
    /// without a name is only space lost until the partition is checked.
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
