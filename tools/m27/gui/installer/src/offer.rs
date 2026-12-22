//! Which places of a drive an installation may go in, and for every other place the reason it may not. All of it is
//! decided here and only here: the screens put it in words (`say.rs`), the platform code acts on it. The rules are
//! written down in `tools/m27/gui/docs/partition-rules.md`, which other installers of Anathema follow too; a change here
//! is a change there.

use crate::model::*;
use serde::Serialize;

/// The room an installation needs next to other things, in one piece.
pub fn need_beside() -> u64 {
    REGION_MIN
}

/// The size a drive needs to be erased and used whole.
pub fn need_whole() -> u64 {
    DISK_MIN
}

/// Why nothing can go next to what is on a drive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum DriveWhy {
    /// the drive itself is refused (too small does not count: its free space is judged instead)
    Refused(Refusal),
    /// only NVMe and SATA drives inside the PC
    NotInternal,
    /// the old kind of partition table (MBR)
    OldTable,
    /// a GPT whose two copies do not add up, or of a shape the installer does not change
    OddTable,
    /// no partition table: there is nothing to go next to
    NoTable,
}

/// Why a section or a free stretch is not offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Why {
    /// a PC or a system needs it to start or to recover (EFI system, Microsoft reserved, recovery, BIOS boot)
    Needed,
    /// a file system or volume that was recognised
    HasData,
    /// locked by BitLocker or LUKS: what is in it cannot be seen
    Locked,
    /// something is there, or could be, that is not recognised
    Unknown,
    /// free or empty, but this many bytes short
    TooSmall { missing: u64 },
}

/// A section of a drive, or the free space between two of them, in the order they are on the drive.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Stretch {
    pub start: u64,
    pub size: u64,
    /// the section's number; None for free space
    pub number: Option<u32>,
    /// None: it is offered
    pub why: Option<Why>,
}

/// The first and last byte the table itself leaves usable on a drive of this size (GPT, 128 entries).
fn usable_bytes(size: u64) -> (u64, u64) {
    (34 * 512, size.saturating_sub(34 * 512))
}

pub fn drive(d: &Disk) -> Option<DriveWhy> {
    match &d.refusal {
        Some(Refusal::TooSmall { .. }) | None => {}
        Some(r) => return Some(DriveWhy::Refused(r.clone())),
    }
    if !matches!(d.bus, Bus::Nvme | Bus::Sata) {
        return Some(DriveWhy::NotInternal);
    }
    match d.table.as_str() {
        "GPT" => None,
        "MBR" => Some(DriveWhy::OldTable),
        "" => Some(DriveWhy::NoTable),
        _ => Some(DriveWhy::OddTable),
    }
}

/// Why this section is not offered; None when it is. `drive` has to allow the drive first.
pub fn section(p: &Part) -> Option<Why> {
    if p.reserved || p.number == 0 {
        Some(Why::Needed)
    } else if is_locked(p) {
        Some(Why::Locked)
    } else if !p.fs.is_empty() {
        Some(Why::HasData)
    } else if p.size < need_beside() {
        // whether a small one is empty is not looked at: it could not be used anyway
        Some(Why::TooSmall { missing: need_beside() - p.size })
    } else if !p.blank {
        Some(Why::Unknown)
    } else {
        None
    }
}

pub fn is_locked(p: &Part) -> bool {
    matches!(p.fs.as_str(), "BitLocker" | "encrypted (LUKS)")
}

/// Everything on the drive in the order it lies there, each piece with the reason it is not offered. Free space is cut
/// to whole MiB, and what is less than one is left out.
pub fn stretches(d: &Disk) -> Vec<Stretch> {
    let (first, last) = usable_bytes(d.size);
    let mut parts: Vec<&Part> = d.parts.iter().collect();
    parts.sort_by_key(|p| p.start);
    let mut out = vec![];
    let free = |from: u64, to: u64, out: &mut Vec<Stretch>| {
        let (lo, hi) = (from.div_ceil(MIB) * MIB, to.min(last) / MIB * MIB);
        if hi > lo {
            let size = hi - lo;
            out.push(Stretch { start: lo, size, number: None, why: (size < need_beside()).then(|| Why::TooSmall { missing: need_beside() - size }) });
        }
    };
    let mut cur = first;
    for p in parts {
        free(cur, p.start, &mut out);
        out.push(Stretch { start: p.start, size: p.size, number: Some(p.number), why: section(p) });
        cur = cur.max(p.start + p.size);
    }
    free(cur, last, &mut out);
    out
}

/// The places an installation can go in without touching anything: free space first, then empty sections. None unless
/// the drive itself allows it.
pub fn regions(d: &Disk) -> Vec<Region> {
    if drive(d).is_some() {
        return vec![];
    }
    let (empty, free): (Vec<Stretch>, Vec<Stretch>) = stretches(d).into_iter().filter(|s| s.why.is_none()).partition(|s| s.number.is_some());
    free.into_iter().chain(empty).map(|s| Region { start: s.start, size: s.size, partition: s.number }).collect()
}

// ---- making room ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum With {
    /// Windows' own Disk Management; `locked` when BitLocker is on
    Windows { locked: bool },
    /// GParted, from a Linux started from a USB drive
    Linux,
}

/// The section to make smaller, and by how much, so that the free space right behind it becomes enough.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shrink {
    pub number: u32,
    /// in units of 1,048,576 bytes, which Disk Management calls MB and GParted MiB: a number to type in as it is
    pub mib: u64,
    pub with: With,
}

/// A system is not told to squeeze itself into less than this.
const LEAVE: u64 = 32 * GIB;

/// The free space right behind a section.
pub fn free_behind(d: &Disk, p: &Part) -> u64 {
    let (_, last) = usable_bytes(d.size);
    let end = p.start + p.size;
    d.parts.iter().map(|q| q.start).filter(|&s| s >= end).min().unwrap_or(last).min(last).saturating_sub(end)
}

/// The best section to shrink: Windows before Linux, then the one that has the most left afterwards. None when nothing
/// on the drive can give enough in one piece.
pub fn shrink(d: &Disk) -> Option<Shrink> {
    if drive(d).is_some() {
        return None;
    }
    let plan = |p: &Part| -> Option<(bool, u64, Shrink)> {
        let with = match p.fs.as_str() {
            "NTFS" => With::Windows { locked: false },
            "BitLocker" => With::Windows { locked: true },
            "ext4" | "ext3" | "Btrfs" => With::Linux,
            _ => return None,
        };
        if p.reserved {
            return None;
        }
        // one MiB more on each side for the rounding: ours to whole MiB, theirs to whole clusters
        let missing = (need_beside() + 2 * MIB).saturating_sub(free_behind(d, p)).div_ceil(MIB);
        // a round number is easier to type, when there is room for it
        let round = missing.div_ceil(1000) * 1000;
        let mib = [round, missing].into_iter().find(|m| p.size >= m * MIB + LEAVE)?;
        Some((matches!(with, With::Windows { .. }), p.size - mib * MIB, Shrink { number: p.number, mib, with }))
    };
    d.parts.iter().filter_map(plan).max_by_key(|(windows, left, _)| (*windows, *left)).map(|(_, _, s)| s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(parts: Vec<Part>, gib: u64) -> Disk {
        Disk { id: "nvme0n1".into(), model: "Test".into(), serial: "S1".into(), size: gib * GIB, bus: Bus::Nvme, rotational: false, table: "GPT".into(), parts, systems: vec![], refusal: None, generation: "1".into(), loader: false, unrecognised: false }
    }
    fn part(number: u32, start: u64, size: u64, fs: &str) -> Part {
        Part { number, start, size, kind: "Microsoft basic data".into(), name: String::new(), fs: fs.into(), label: String::new(), reserved: false, blank: false, pending: false }
    }

    #[test]
    fn every_piece_is_listed_in_order_with_its_reason() {
        let mut esp = part(1, MIB, 512 * MIB, "FAT32");
        esp.reserved = true;
        let mut empty = part(5, 300 * GIB, 150 * GIB, "");
        empty.blank = true;
        let d = disk(vec![esp, part(3, 10 * GIB, 90 * GIB, "NTFS"), part(2, 100 * GIB, 50 * GIB, "BitLocker"), part(4, 150 * GIB, 150 * GIB, ""), empty], 600);
        let got: Vec<(Option<u32>, Option<Why>)> = stretches(&d).into_iter().map(|s| (s.number, s.why)).collect();
        let gap = 10 * GIB - 513 * MIB;
        assert_eq!(got, [
            (Some(1), Some(Why::Needed)),
            (None, Some(Why::TooSmall { missing: need_beside() - gap })),
            (Some(3), Some(Why::HasData)),
            (Some(2), Some(Why::Locked)),
            (Some(4), Some(Why::Unknown)),
            (Some(5), None),
            (None, None),
        ]);
        let offered: Vec<Option<u32>> = regions(&d).iter().map(|r| r.partition).collect();
        assert_eq!(offered, [None, Some(5)], "free space first");
    }

    #[test]
    fn a_drive_gives_its_reason() {
        let d = disk(vec![part(1, MIB, 10 * GIB, "NTFS")], 600);
        assert_eq!(drive(&d), None);
        let with = |f: &dyn Fn(&mut Disk)| {
            let mut x = d.clone();
            f(&mut x);
            assert!(regions(&x).is_empty() || drive(&x).is_none());
            assert!(drive(&x).is_none() || shrink(&x).is_none());
            drive(&x)
        };
        assert_eq!(with(&|d| d.table = "MBR".into()), Some(DriveWhy::OldTable));
        assert_eq!(with(&|d| d.table = GPT_ODD.into()), Some(DriveWhy::OddTable));
        assert_eq!(with(&|d| d.table = String::new()), Some(DriveWhy::NoTable));
        assert_eq!(with(&|d| d.bus = Bus::Usb), Some(DriveWhy::NotInternal));
        assert_eq!(with(&|d| d.refusal = Some(Refusal::InUse)), Some(DriveWhy::Refused(Refusal::InUse)));
        assert_eq!(with(&|d| d.refusal = Some(Refusal::TooSmall { need: 1 })), None);
    }

    /// Does what the number says and looks whether the place is offered then, and not with one step less.
    fn shrunk(d: &Disk, s: &Shrink, mib: u64) -> Disk {
        let mut d = d.clone();
        d.parts.iter_mut().find(|p| p.number == s.number).unwrap().size -= mib * MIB;
        d
    }

    #[test]
    fn shrinking_by_the_number_that_is_said_makes_enough_room() {
        // odd sectors at the ends, a recovery section behind Windows, free space of many sizes between
        for free in [0, 1, 700 * MIB, 12 * GIB + 3 * 512, need_beside() - MIB] {
            let start = 117 * MIB;
            let size = 400 * GIB - 7 * 512;
            let mut rec = part(4, start + size + free, GIB, "NTFS");
            rec.reserved = true;
            let d = disk(vec![part(3, start, size, "NTFS"), rec], 420 + free.div_ceil(GIB));
            assert!(regions(&d).is_empty(), "{free}");
            let s = shrink(&d).unwrap();
            assert_eq!((s.number, s.with), (3, With::Windows { locked: false }));
            assert_eq!(regions(&shrunk(&d, &s, s.mib)).len(), 1, "{free}: {} is enough", s.mib);
            assert!(regions(&shrunk(&d, &s, s.mib.saturating_sub(1003))).is_empty(), "{free}: {} is not far too much", s.mib);
        }
    }

    #[test]
    fn only_a_section_that_can_give_enough_is_named() {
        let need = need_beside() / GIB + 1;
        // too small to give enough: nothing is said rather than something impossible
        assert_eq!(shrink(&disk(vec![part(1, MIB, (need + 10) * GIB, "NTFS")], need + 11)), None);
        // what cannot be made smaller (XFS, a locked Linux volume, unknown) is not named
        for fs in ["XFS", "encrypted (LUKS)", "LVM", "APFS", ""] {
            assert_eq!(shrink(&disk(vec![part(1, MIB, 900 * GIB, fs)], 901)), None, "{fs}");
        }
        let both = disk(vec![part(1, MIB, 500 * GIB, "ext4"), part(2, 501 * GIB, 300 * GIB, "BitLocker")], 802);
        assert_eq!(shrink(&both).map(|s| (s.number, s.with)), Some((2, With::Windows { locked: true })), "Windows can do it itself");
    }
}
