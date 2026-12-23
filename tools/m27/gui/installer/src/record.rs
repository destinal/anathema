//! What an unfinished installation writes down about itself, so that it can be carried on after the PC was off: which
//! drive, which table, which installer, what was chosen and how far it got. Never a password, nor
//! anything made from one.
//!
//! It lies in the last megabyte of the build area, behind the file system in it: reading it needs no mount and writes
//! nothing. Two slots are written in turn, each with its own checksum, so a write that is cut short leaves the one before.

use crate::gpt::Table;
use crate::model::{Disk, Layout, Place, Start};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The room kept free for it at the end of the build area.
pub const AREA: u64 = 1 << 20;
pub const SLOT: usize = 64 << 10;
const MAGIC: &[u8; 16] = b"ANATHEMA-RESUME1";
/// magic, counter, length of the text
const HEAD: usize = 16 + 8 + 4;
const SUM: usize = 32;
pub const FORMAT: u32 = 1;
/// After this many attempts that ended in the same stage, "Carry on" is no longer what is suggested.
pub const TRIES: u32 = 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub format: u32,
    /// the installer that made it: release, engine and image
    pub installer: String,
    pub macos_build: String,
    pub serial: String,
    pub model: String,
    pub size: u64,
    /// `table_sum` of the tables it may be found under: the one while installing and, for the last step, the final one
    pub tables: Vec<String>,
    /// boot, macOS and build partition: their ids and numbers
    pub unique: [[u8; 16]; 3],
    pub numbers: [u32; 3],
    pub layout: Layout,
    pub place: Place,
    pub license: String,
    /// which system starts when the PC is turned on, where there is another one
    #[serde(default)]
    pub start: Start,
    pub keyboard: String,
    pub user: String,
    pub full_name: String,
    /// the account was entered: its names are above, its password is asked for again
    pub account: bool,
    /// the finished stages and the seconds each took
    pub done: Vec<(String, f64)>,
    /// the furthest stage that was begun, and how many attempts got no further
    pub at: String,
    pub tries: u32,
    /// everything is on the drive and checked: only the last step is left
    pub finishing: bool,
    /// for that step: where the password belongs on the macOS partition (not what goes there)
    #[serde(default)]
    pub login: Option<crate::login::Place>,
}

/// Why an unfinished installation cannot be carried on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Why {
    /// none, or none that is whole: an older installer made it, or it is damaged
    NoRecord,
    OtherInstaller,
    OtherMacos,
    /// another drive, also one that is an exact copy
    OtherDrive,
    TableChanged,
}

impl Why {
    /// For the screen: what is wrong. What to do ("Start over") stands beside it.
    pub fn text(self) -> &'static str {
        match self {
            Why::NoRecord => "It can’t be carried on: the notes about how far it got are missing or damaged.",
            Why::OtherInstaller => "It can’t be carried on: it was started with another version of this installer. Use the USB drive you started with, or start over.",
            Why::OtherMacos => "It can’t be carried on: it was started for another version of macOS.",
            Why::OtherDrive => "It can’t be carried on: it was started on another drive, and this one is a copy of it.",
            Why::TableChanged => "It can’t be carried on: the sections of this drive were changed since.",
        }
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The drive's id and every entry of its table, so any change to any partition shows.
pub fn table_sum(t: &Table) -> String {
    let mut h = Sha256::new();
    h.update(t.disk_guid);
    h.update(t.raw());
    hex(&h.finalize())
}

impl Record {
    /// The bytes of one slot. `counter` grows with every write; its lowest bit is the slot they belong in.
    pub fn slot(&self, counter: u64) -> Result<(u64, Vec<u8>), String> {
        let text = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if HEAD + text.len() + SUM > SLOT {
            return Err("the notes about this installation are too long".into());
        }
        let mut b = MAGIC.to_vec();
        b.extend(counter.to_le_bytes());
        b.extend((text.len() as u32).to_le_bytes());
        b.extend(&text);
        let sum = Sha256::digest(&b);
        b.extend(sum);
        b.resize(SLOT, 0);
        Ok(((counter & 1) * SLOT as u64, b))
    }

    /// The newest whole record in the area (its first two slots), with its counter.
    pub fn read(area: &[u8]) -> Option<(Record, u64)> {
        area.chunks_exact(SLOT).take(2).filter_map(read_slot).max_by_key(|(_, counter)| *counter)
    }

    /// Nothing may be written for a record that does not pass, and it is asked again right before the first write.
    pub fn check(&self, disk: &Disk, table: &Table, installer: &str, macos_build: &str) -> Result<(), Why> {
        if self.format != FORMAT || self.installer != installer {
            return Err(Why::OtherInstaller);
        }
        if self.macos_build != macos_build {
            return Err(Why::OtherMacos);
        }
        if self.serial != disk.serial || self.size != disk.size || self.model != disk.model {
            return Err(Why::OtherDrive);
        }
        if !self.tables.contains(&table_sum(table)) {
            return Err(Why::TableChanged);
        }
        Ok(())
    }

    /// A stage began. Only one that is further than every one before starts the count of tries again: an attempt that is
    /// carried on passes the finished stages once more.
    pub fn reached(&mut self, stage: &str) {
        let place = |id: &str| crate::eta::STAGES.iter().position(|s| s.id == id);
        if place(stage) > place(&self.at) {
            self.at = stage.to_string();
            self.tries = 1;
        }
    }
    /// An unfinished installation is carried on once more.
    pub fn again(&mut self) {
        self.tries += 1;
    }
    /// Not for the download: what stops that is the connection, and starting over would only throw away what is there.
    pub fn keeps_failing(&self) -> bool {
        self.tries >= TRIES && self.at != "download"
    }
}

fn read_slot(b: &[u8]) -> Option<(Record, u64)> {
    if &b[..16] != MAGIC {
        return None;
    }
    let counter = u64::from_le_bytes(b[16..24].try_into().unwrap());
    let end = HEAD.checked_add(u32::from_le_bytes(b[24..28].try_into().unwrap()) as usize)?;
    if b.get(end..end + SUM)? != Sha256::digest(&b[..end]).as_slice() {
        return None;
    }
    Some((serde_json::from_slice(&b[HEAD..end]).ok()?, counter))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpt::{gpt, GptPart, LINUX_GUID};
    use crate::model::{Bus, GIB};

    const SECTORS: u64 = 1 << 21;
    fn table(last: u64) -> Table {
        let (front, back) = gpt(SECTORS, [9; 16], &[GptPart { kind: LINUX_GUID, unique: [1; 16], first: 2048, last, name: "x" }]);
        Table::parse(&front, &back, SECTORS).unwrap()
    }
    fn disk() -> Disk {
        Disk { id: "sdx".into(), model: "T".into(), serial: "S1".into(), size: SECTORS * 512, bus: Bus::Sata, rotational: false, table: "GPT".into(), parts: vec![], systems: vec![], refusal: None, generation: "5".into(), loader: false, unrecognised: false, guid: String::new() }
    }
    fn record() -> Record {
        Record { format: FORMAT, installer: "i1".into(), macos_build: "26C62".into(), serial: "S1".into(), model: "T".into(), size: SECTORS * 512, tables: vec![table_sum(&table(4095))], unique: [[1; 16], [2; 16], [3; 16]], numbers: [1, 2, 3], layout: Layout { esp: GIB, macos: GIB, scratch: GIB }, place: Place::Whole, license: "l".into(), start: Start::MacOs, keyboard: "us".into(), user: "ada".into(), full_name: "Ada".into(), account: true, done: vec![("prepare".into(), 2.5)], at: "download".into(), tries: 1, finishing: false, login: None }
    }

    /// The write of the second record is cut after every possible number of bytes: always one of the two is found, whole.
    #[test]
    fn a_write_cut_anywhere_leaves_the_record_before_it() {
        let (old, mut new) = (record(), record());
        new.reached("unpack");
        let (at_old, old_bytes) = old.slot(6).unwrap();
        let (at_new, new_bytes) = new.slot(7).unwrap();
        assert_ne!(at_old, at_new);
        let used = HEAD + serde_json::to_vec(&new).unwrap().len() + SUM;
        // what was in the slot before: the record two writes ago
        let mut area = vec![0u8; AREA as usize];
        area[at_new as usize..][..SLOT].copy_from_slice(&record().slot(5).unwrap().1);
        area[at_old as usize..][..SLOT].copy_from_slice(&old_bytes);
        for n in 0..=used {
            let mut a = area[..2 * SLOT].to_vec();
            a[at_new as usize..][..n].copy_from_slice(&new_bytes[..n]);
            let got = Record::read(&a).unwrap();
            assert!(got == (old.clone(), 6) || got == (new.clone(), 7), "cut after {n} bytes");
            assert_eq!(got.1 == 7, a[at_new as usize..][..used] == new_bytes[..used], "cut after {n} bytes");
        }
    }

    #[test]
    fn a_damaged_byte_is_noticed_and_an_empty_area_holds_nothing() {
        assert_eq!(Record::read(&vec![0u8; AREA as usize]), None);
        let (_, good) = record().slot(2).unwrap();
        let used = HEAD + serde_json::to_vec(&record()).unwrap().len() + SUM;
        for n in 0..used {
            let mut b = good.clone();
            b[n] ^= 0x10;
            assert_eq!(Record::read(&b), None, "byte {n}");
        }
        assert_eq!(Record::read(&good).unwrap().1, 2);
    }

    #[test]
    fn everything_that_does_not_match_is_refused() {
        let (d, t, r) = (disk(), table(4095), record());
        assert_eq!(r.check(&d, &t, "i1", "26C62"), Ok(()));
        assert_eq!(r.check(&d, &t, "i2", "26C62"), Err(Why::OtherInstaller));
        assert_eq!(Record { format: 2, ..r.clone() }.check(&d, &t, "i1", "26C62"), Err(Why::OtherInstaller));
        assert_eq!(r.check(&d, &t, "i1", "26C99"), Err(Why::OtherMacos));
        // a clone has the same table and the same record: only the drive itself differs
        for other in [Disk { serial: "S2".into(), ..disk() }, Disk { size: 5, ..disk() }, Disk { model: "U".into(), ..disk() }] {
            assert_eq!(r.check(&other, &t, "i1", "26C62"), Err(Why::OtherDrive));
        }
        assert_eq!(r.check(&d, &table(8191), "i1", "26C62"), Err(Why::TableChanged));
    }

    #[test]
    fn three_tries_that_end_in_the_same_stage_are_enough() {
        let mut r = record();
        for tries in [2, 3] {
            r.again();
            r.reached("prepare");
            r.reached("download");
            assert_eq!((r.tries, r.keeps_failing()), (tries, false), "the download");
        }
        r.reached("unpack");
        assert_eq!((r.at.as_str(), r.tries), ("unpack", 1), "it got further");
        for tries in [2, 3] {
            r.again();
            r.reached("download");
            r.reached("unpack");
            assert_eq!((r.tries, r.keeps_failing()), (tries, tries == 3));
        }
    }
}
