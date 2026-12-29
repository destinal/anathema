//! Drivers people added themselves (crates/anathema-driver). xkc.bin stays as it was installed; a collection with the
//! added drivers lies beside it, with a record that says which xkc.bin it was made from. After an update the two don't
//! belong together any more, and the start uses xkc.bin alone until the driver manager has joined them again.
//!
//! Two records: `added-try.txt` for one start on trial, `added.txt` for the drivers somebody kept. Each start with one
//! of them is counted in it before the kernel starts, and the driver manager sets the count back once macOS is up. So a
//! trial is over after one start whatever happened in it, and after two starts in a row that didn't get there the kept
//! drivers are left out: a driver somebody added can't keep a PC from starting.

use crate::trustlist::sha256;
use crate::update::Esp;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

pub const TRIAL: &str = "anathema/added-try.txt";
pub const KEPT: &str = "anathema/added.txt";
/// The two places for a collection with added drivers: one for the kept ones, one for a trial.
pub const PLACES: [&str; 2] = ["anathema/xkc-a.bin", "anathema/xkc-b.bin"];
/// Starts with a kept collection that may fail in a row.
pub const MOST_TRIES: u32 = 2;
/// The boot argument that tells the driver manager what this start uses.
const ARG: &str = "anxadded=";
/// A record is always one sector long, so writing over it is whole or not at all, by the loader and by the driver manager.
pub const RECORD_LEN: usize = 512;
/// What stands in a record that is switched off: the file is never deleted, only written over.
const OFF: &str = "off";

fn sector(mut text: String) -> String {
    text.push_str("pad=");
    while text.len() < RECORD_LEN - 5 {
        text.push('.');
    }
    text.push_str("\nend\n");
    text
}

/// The record that means nothing is added.
pub fn off() -> String {
    sector(format!("{OFF}\n"))
}

pub fn is_off(raw: &[u8]) -> bool {
    raw == off().as_bytes()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// sha256 of the xkc.bin this collection was made from
    pub base: String,
    /// one of [`PLACES`]
    pub file: String,
    pub sha256: String,
    /// for the screen
    pub names: String,
    /// starts since the driver manager last saw one succeed
    pub tries: u32,
}

impl Record {
    pub fn text(&self) -> String {
        // plain letters only, and never too long: the record has to stay in its sector
        let names: String = self.names.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(160).collect();
        sector(format!("base={}\nfile={}\nsha256={}\nnames={}\ntries={}\n", self.base, self.file, self.sha256, names, self.tries.min(9)))
    }

    pub fn parse(raw: &[u8]) -> Option<Record> {
        if raw.len() != RECORD_LEN {
            return None;
        }
        let body = core::str::from_utf8(raw).ok()?.strip_suffix("end\n")?;
        let get = |k: &str| {
            let mut all = body.lines().filter_map(|l| l.split_once('=')).filter(|(key, _)| *key == k);
            let first = all.next()?.1;
            all.next().is_none().then_some(first)
        };
        let sum = |k: &str| get(k).filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
        Some(Record {
            base: sum("base")?.into(),
            file: get("file").filter(|f| PLACES.contains(f))?.into(),
            sha256: sum("sha256")?.into(),
            names: get("names")?.into(),
            tries: get("tries")?.parse().ok()?,
        })
    }
}

pub fn hex(sum: &[u8; 32]) -> String {
    sum.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Trial,
    Kept,
}

#[derive(Debug)]
pub struct Added {
    pub kind: Kind,
    pub record: Record,
    pub data: Vec<u8>,
}

const USUAL: &str = "anathema/xkc.bin";

/// Whether the next start is one on trial: it is told apart before anything is counted.
pub fn trial_waits(esp: &mut impl Esp) -> bool {
    esp.read(TRIAL).and_then(|r| Record::parse(&r)).is_some_and(|r| r.tries < 1)
}

/// The collection with added drivers this start uses, already counted; None: the usual one. `usable` says whether
/// a collection's own list of system programs is whole.
pub fn choose(esp: &mut impl Esp, usable: impl Fn(&[u8]) -> bool, log: &mut String) -> Option<Added> {
    let mut base = None;
    for (kind, path, most) in [(Kind::Trial, TRIAL, 1), (Kind::Kept, KEPT, MOST_TRIES)] {
        let Some(raw) = esp.read(path).filter(|r| !is_off(r)) else { continue };
        let what = if kind == Kind::Trial { "driver on trial" } else { "added drivers" };
        let Some(record) = Record::parse(&raw) else {
            let _ = writeln!(log, "{what}: {path} is not readable, not used");
            continue;
        };
        if record.tries >= most {
            // a trial stays there after its start, for the driver manager to see
            if kind == Kind::Kept {
                let _ = writeln!(log, "{what} ({}): left out, the last {} starts with them did not get to macOS", record.names, record.tries);
            }
            continue;
        }
        // read only here: nearly every start has nothing added
        if *base.get_or_insert_with(|| esp.read(USUAL).map(|x| hex(&sha256(&x))).unwrap_or_default()) != record.base {
            let _ = writeln!(log, "{what} ({}): not used, they were joined with another version of the system's drivers", record.names);
            continue;
        }
        let Some(data) = esp.read(&record.file).filter(|d| hex(&sha256(d)) == record.sha256 && usable(d)) else {
            let _ = writeln!(log, "{what} ({}): not used, {} is missing or damaged", record.names, record.file);
            continue;
        };
        // counted before it is used, and read back: a start that can't be counted could fail for ever
        let counted = Record { tries: record.tries + 1, ..record.clone() };
        let text = counted.text();
        if !esp.write(path, text.as_bytes()) || esp.read(path).as_deref() != Some(text.as_bytes()) {
            let _ = writeln!(log, "{what} ({}): not used, this start can't be counted", record.names);
            continue;
        }
        match kind {
            Kind::Trial => {
                let _ = writeln!(log, "TRIAL START with {}. If nothing moves for five minutes, restart: the next start is without it.", record.names);
            }
            Kind::Kept => {
                let _ = writeln!(log, "added drivers: {} (start {} of {MOST_TRIES} that may fail)", record.names, counted.tries);
            }
        }
        return Some(Added { kind, record: counted, data });
    }
    None
}

/// `args` with what this start uses. An `anxadded=` already there is dropped: it would be a guess.
pub fn with_arg(args: &str, added: Option<&Added>) -> String {
    let mut out: String = if args.contains(ARG) {
        args.split_whitespace().filter(|t| !t.starts_with(ARG)).collect::<Vec<_>>().join(" ")
    } else {
        args.into()
    };
    if let Some(a) = added {
        let kind = if a.kind == Kind::Trial { "trial" } else { "kept" };
        let arg = format!(" {ARG}{kind}:{}", &a.record.sha256[..16]);
        // the kernel's command line holds 1023 bytes
        if out.len() + arg.len() <= 1023 {
            out.push_str(&arg);
        }
    }
    out
}

/// What the running system's boot arguments say: the kind, and the first 16 digits of the collection's checksum.
pub fn started_with(args: &str) -> Option<(Kind, &str)> {
    let (kind, sum) = args.split_whitespace().find_map(|t| t.strip_prefix(ARG))?.split_once(':')?;
    match kind {
        "trial" => Some((Kind::Trial, sum)),
        "kept" => Some((Kind::Kept, sum)),
        _ => None,
    }
}
