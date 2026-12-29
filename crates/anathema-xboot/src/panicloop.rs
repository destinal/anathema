//! A driver that panics at every start: after [`MOST`] panics in a row one start goes without it, so there is a system
//! again. update.rs only counts starts while an update (or an installation with a driver on trial) waits for its first
//! good start. A card that is added later, or a loop that begins later, has no such net.
//!
//! The panic text of the run before, which is still in RAM, is the only thing that counts: no write on a PC that has no
//! panics, and nothing for macOS to confirm. The next restart uses everything again, so nobody loses a driver for good.
//! The drivers are left out by their own switches on the kernel's command line. The files stay as they are, and only
//! [`DRIVERS`] can be left out: never a security, platform or disk driver.

use crate::added::hex;
use crate::trustlist::sha256;
use crate::update::Esp;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

pub const RECORD: &str = "anathema/panic-loop.txt";
/// Panics in a row before drivers are left out.
pub const MOST: u32 = 3;
/// A panic later than this after the start is no failed start.
const EARLY_S: u64 = 600;
const RECORD_LEN: usize = 512;
const OFF: &str = "off";
/// The boot argument the drivers read their names from (tools/m27/kext/shared/anx_off.h).
const ANX_OFF: &str = "anx_off=";

/// Drivers a start can do without: the end of the kext's id, for the screen, and is it a graphics driver.
pub const DRIVERS: [(&str, &str, bool); 22] = [
    ("nvclean", "NVIDIA graphics", true),
    ("radeon", "AMD graphics", true),
    ("hsw", "Intel graphics", true),
    ("fb", "the accelerated screen", true),
    ("hda", "sound", false),
    ("re", "Realtek Ethernet", false),
    ("rge", "Realtek 2.5 gigabit Ethernet", false),
    ("em", "Intel gigabit Ethernet", false),
    ("igc", "Intel 2.5 gigabit Ethernet", false),
    ("gbe", "older Intel Ethernet", false),
    ("alc", "Killer and Atheros Ethernet", false),
    ("aq", "Aquantia Ethernet", false),
    ("bge", "Broadcom Ethernet", false),
    ("ix", "Intel 10 gigabit Ethernet", false),
    ("msk", "Marvell Ethernet", false),
    ("vmx", "VMware Ethernet", false),
    ("io80211", "Wi-Fi", false),
    ("btfirmware", "Bluetooth", false),
    ("sd", "the card reader", false),
    ("usb1", "USB 1", false),
    ("usb2", "USB 2", false),
    ("rndis", "internet from a phone", false),
];
/// These two have a switch of their own instead of a name in `anx_off=`.
pub const OWN_SWITCH: [(&str, &str); 2] = [("nvclean", "nvc="), ("fb", "anfb=")];
const ID: &str = "net.summyt.anathema.";

/// Bit n = `DRIVERS[n]`.
type Set = u32;

fn graphics() -> Set {
    DRIVERS.iter().enumerate().filter(|(_, d)| d.2).fold(0, |s, (i, _)| s | 1 << i)
}

fn bit(name: &str) -> Set {
    DRIVERS.iter().position(|d| d.0 == name).map_or(0, |i| 1 << i)
}

fn each(set: Set) -> impl Iterator<Item = &'static (&'static str, &'static str, bool)> {
    DRIVERS.iter().enumerate().filter(move |(i, _)| set & 1 << i != 0).map(|(_, d)| d)
}

fn list(set: Set) -> String {
    each(set).map(|d| d.0).collect::<Vec<_>>().join(",")
}

fn for_screen(set: Set) -> String {
    each(set).map(|d| d.1).collect::<Vec<_>>().join(", ")
}

/// A panic while macOS was starting. Without an uptime it came before the kernel could say one.
fn failed_start(panic: &str) -> bool {
    let up = panic.split_once("System uptime in nanoseconds:").map(|(_, r)| r.trim_start());
    let up = up.and_then(|r| r[..r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len())].parse::<u64>().ok());
    panic.contains("panic(") && up.is_none_or(|ns| ns / 1_000_000_000 < EARLY_S)
}

/// The drivers whose code was running, from the kernel's own list. What they depend on is listed too and doesn't count.
fn named(panic: &str) -> Set {
    let mut set = 0;
    for part in panic.split("Kernel Extensions in backtrace:").skip(1) {
        for line in part.lines().skip(1).map(str::trim).take_while(|l| !l.is_empty()) {
            if let Some((name, _)) = line.strip_prefix(ID).and_then(|l| l.split_once('(')) {
                // the 3D side stands on the display drivers: without them it has nothing to do
                set |= if name == "accel" { graphics() } else { bit(name) };
            }
        }
    }
    set
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Record {
    /// failed starts in a row
    panics: u32,
    /// left out in the start that was made last
    out: Set,
    /// a start without these was good
    worked: Set,
    /// the panic counted last: it stays in RAM when the PC is reset before the kernel runs
    seen: String,
}

impl Record {
    fn text(&self) -> String {
        let mut s = format!("panics={}\nout={}\nworked={}\nseen={}\npad=", self.panics, list(self.out), list(self.worked), self.seen);
        while s.len() < RECORD_LEN - 5 {
            s.push('.');
        }
        s + "\nend\n"
    }

    fn parse(raw: &[u8]) -> Option<Record> {
        let body = core::str::from_utf8(raw).ok().filter(|b| b.len() == RECORD_LEN)?.strip_suffix("end\n")?;
        let get = |k: &str| body.lines().filter_map(|l| l.split_once('=')).find(|(key, _)| *key == k).map(|(_, v)| v);
        let set = |k: &str| get(k).map(|v| v.split(',').fold(0, |s, n| s | bit(n)));
        Some(Record { panics: get("panics")?.parse().ok()?, out: set("out")?, worked: set("worked")?, seen: get("seen")?.into() })
    }
}

fn off() -> String {
    let mut s = format!("{OFF}\npad=");
    while s.len() < RECORD_LEN - 1 {
        s.push('.');
    }
    s + "\n"
}

/// What this start leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LeaveOut(Set);

impl LeaveOut {
    pub fn any(&self) -> bool {
        self.0 != 0
    }

    /// `args` with the switches of the drivers that are left out.
    pub fn with_args(&self, args: &str) -> String {
        if !self.any() {
            return args.into();
        }
        let own = |name: &str| OWN_SWITCH.iter().find(|o| o.0 == name).map(|o| o.1);
        let mut names: Vec<&str> = each(self.0).map(|d| d.0).filter(|n| own(n).is_none()).collect();
        let switches: Vec<&str> = each(self.0).filter_map(|d| own(d.0)).collect();
        let mut out: Vec<&str> = Vec::new();
        for t in args.split_whitespace() {
            match t.strip_prefix(ANX_OFF) {
                // somebody left drivers out by hand: they stay out
                Some(theirs) => names.extend(theirs.split(',').filter(|n| !n.is_empty())),
                None if switches.iter().any(|s| t.starts_with(s)) => {}
                None => out.push(t),
            }
        }
        let mut out = out.join(" ");
        for s in switches {
            let _ = write!(out, " {s}0");
        }
        if !names.is_empty() {
            let _ = write!(out, " {ANX_OFF}{}", names.join(","));
        }
        // the kernel's command line holds 1023 bytes
        if out.len() <= 1023 { out } else { args.into() }
    }

    /// For the person in front of the PC.
    pub fn on_screen(&self) -> String {
        format!(
            "macOS stopped several times in a row while it was starting.\nThis start is without the drivers for: {}.\nThe next restart uses them again.",
            for_screen(self.0)
        )
    }
}

fn next(old: Option<Record>, panic: Option<&str>, log: &mut String) -> (Option<Record>, LeaveOut) {
    let Some(panic) = panic.filter(|p| failed_start(p)) else {
        let new = old.filter(|r| r.out != 0).map(|r| {
            let _ = writeln!(log, "panic loop: the last start, without {}, did not panic. This one uses everything again", list(r.out));
            Record { panics: MOST - 1, out: 0, worked: r.out, seen: r.seen }
        });
        return (new, LeaveOut(0));
    };
    let seen: String = hex(&sha256(panic.as_bytes()))[..16].into();
    let old = old.unwrap_or_default();
    if old.seen == seen {
        let out = LeaveOut(old.out);
        return (Some(old), out);
    }
    let names = named(panic);
    let or_graphics = |s: Set| if s == 0 { graphics() } else { s };
    let new = if old.out != 0 {
        let out = old.out | or_graphics(names);
        if out == old.out {
            let _ = writeln!(log, "panic loop: it panics without {} too, so they are not the cause. This start uses everything", list(out));
            Record { seen, ..Record::default() }
        } else {
            Record { out, seen, ..old }
        }
    } else {
        let panics = (old.panics + 1).min(MOST);
        let out = if panics == MOST { or_graphics(old.worked | names) } else { 0 };
        let _ = writeln!(log, "panic loop: {panics} of {MOST} starts in a row ended in a panic (in our drivers: {})", list(names));
        Record { panics, out, worked: old.worked, seen }
    };
    let out = LeaveOut(new.out);
    (Some(new), out)
}

/// Looks at how the last run ended and says what this start leaves out. `usual`: no update waits for its first good
/// start and no test collection is used; those have a way back of their own.
pub fn check(esp: &mut impl Esp, panic: Option<&str>, usual: bool, log: &mut String) -> LeaveOut {
    let raw = esp.read(RECORD);
    let old = raw.as_deref().and_then(Record::parse);
    let (new, out) = if usual { next(old, panic, log) } else { (None, LeaveOut(0)) };
    let text = match &new {
        Some(r) => r.text(),
        None if raw.is_none() => return out,
        None => off(),
    };
    if raw.as_deref() != Some(text.as_bytes()) && (!esp.write(RECORD, text.as_bytes()) || esp.read(RECORD).as_deref() != Some(text.as_bytes())) {
        let _ = writeln!(log, "panic loop: {RECORD} can't be written, so nothing is counted and nothing left out");
        return LeaveOut(0);
    }
    if out.any() {
        let _ = writeln!(log, "panic loop: THIS START IS WITHOUT {}. The next one uses everything again", list(out.0));
    }
    out
}
