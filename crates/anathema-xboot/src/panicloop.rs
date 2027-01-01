//! A driver that panics at every start: after [`MOST`] panics in a row one start goes without it, so there is a system
//! again. update.rs only counts starts while an update (or an installation with a driver on trial) waits for its first
//! good start. A card that is added later, or a loop that begins later, has no such net.
//!
//! The panic text of the run before, which is still in RAM, is the only thing that counts: no write on a PC that has no
//! panics, and nothing for macOS to confirm. The next restart uses everything again.
//!
//! Where the running system closes good starts, a driver that is the cause of two failed starts in a row stays out until
//! somebody turns it on again ([`caused_twice`]). Else it would panic in every second start for ever.
//!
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
pub const DRIVERS: [(&str, &str, bool); 25] = [
    ("nvclean", "NVIDIA graphics", true),
    ("radeon", "AMD graphics", true),
    ("hsw", "Intel graphics", true),
    ("bdw", "Intel HD 6000 graphics", true),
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
    ("usbtrackpad", "a MacBook Air's trackpad", false),
    ("intelspeed", "the processor's turbo speed", false),
];
/// What a start after a bad one keeps: a keyboard, a mouse or a home folder may hang on them.
const ALWAYS: [&str; 3] = ["sd", "usb1", "usb2"];
/// These two have a switch of their own instead of a name in `anx_off=`.
pub const OWN_SWITCH: [(&str, &str); 2] = [("nvclean", "nvc="), ("fb", "anfb=")];
/// Set by hand, these keep Metal and the desktop's 3D path on without the graphics drivers. AnathemaAccel and
/// AnathemaMetalNub have no switch of their own: `anametal=0` is it.
const METAL: [&str; 3] = ["anametal=", "anaiop=", "anvgpu3d="];
/// What goes with them, for the person.
pub const METAL_OFF: &str = "3D graphics (Metal)";
const ID: &str = "net.summyt.anathema.";

/// Bit n = `DRIVERS[n]`.
type Set = u32;

fn graphics() -> Set {
    DRIVERS.iter().enumerate().filter(|(_, d)| d.2).fold(0, |s, (i, _)| s | 1 << i)
}

/// With no graphics driver left, Metal has to go as well: the fault may be in it, or in an argument that turned it on.
fn metal_off(set: Set) -> bool {
    set & graphics() == graphics()
}

fn all_added() -> Set {
    DRIVERS.iter().enumerate().filter(|(_, d)| !ALWAYS.contains(&d.0)).fold(0, |s, (i, _)| s | 1 << i)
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

/// For the person: what goes without these drivers.
fn names(set: Set) -> Vec<&'static str> {
    each(set).map(|d| d.1).chain(metal_off(set).then_some(METAL_OFF)).collect()
}

fn words(set: Set) -> String {
    names(set).join(", ")
}

fn sum(of: &[u8]) -> String {
    hex(&sha256(of))[..16].into()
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

/// Where the drivers stand after starts that never got as far as somebody using them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Safe {
    /// all are used, the last such start was good
    #[default]
    No,
    /// the last start with them was bad: this one is without
    Once,
    /// it was good without them: this one tries them again
    Trial,
    /// the second start with them was bad as well: out until somebody turns them on
    Stay,
    /// without them it was bad too, so they are not the cause: all are used and nothing more is tried until a good start
    Spent,
}

const SAFE: [(&str, Safe); 5] = [("no", Safe::No), ("once", Safe::Once), ("trial", Safe::Trial), ("stay", Safe::Stay), ("spent", Safe::Spent)];

/// Written by the loader before the kernel starts and by the driver manager (crates/anathema-driver) in the running system.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Record {
    /// failed starts in a row
    panics: u32,
    /// left out in the start that was made last
    out: Set,
    /// a start without these was good
    worked: Set,
    /// the panic counted last: it stays in RAM when the PC is reset before the kernel runs
    seen: String,
    /// The running system says when a start was good. Without that an open start means nothing: an older system never closes one.
    watch: bool,
    /// a start was made and nobody has said yet that it was good
    open: bool,
    safe: Safe,
    /// the last start panicked in these before anybody used it
    bad: Set,
    /// the cause of two failed starts in a row: out until somebody turns them on
    off: Set,
}

impl Record {
    pub fn text(&self) -> String {
        let safe = SAFE.iter().find(|s| s.1 == self.safe).map_or("no", |s| s.0);
        let mut s = format!(
            "panics={}\nout={}\nworked={}\nseen={}\nwatch={}\nopen={}\nsafe={safe}\nbad={}\noff={}\n",
            self.panics, list(self.out), list(self.worked), self.seen, self.watch as u8, self.open as u8, list(self.bad), list(self.off)
        );
        s = format!("{s}sum={}\npad=", sum(s.as_bytes()));
        while s.len() < RECORD_LEN - 5 {
            s.push('.');
        }
        s + "\nend\n"
    }

    pub fn parse(raw: &[u8]) -> Option<Record> {
        let body = core::str::from_utf8(raw).ok().filter(|b| b.len() == RECORD_LEN)?.strip_suffix("end\n")?;
        // half of a write is no record. The first version of it had no sum, and nothing below `seen`
        if let Some((what, rest)) = body.split_once("sum=") {
            if rest.lines().next() != Some(sum(what.as_bytes()).as_str()) {
                return None;
            }
        } else if body.contains("\nwatch=") {
            return None;
        }
        let get = |k: &str| body.lines().filter_map(|l| l.split_once('=')).find(|(key, _)| *key == k).map(|(_, v)| v);
        let set = |k: &str| get(k).map(|v| v.split(',').fold(0, |s, n| s | bit(n)));
        Some(Record {
            panics: get("panics")?.parse().ok()?,
            out: set("out")?,
            worked: set("worked")?,
            seen: get("seen")?.into(),
            watch: get("watch") == Some("1"),
            open: get("open") == Some("1"),
            safe: get("safe").and_then(|v| SAFE.iter().find(|s| s.0 == v)).map_or(Safe::No, |s| s.1),
            // a record from before these two has neither. What a PC needs is never out for good, whatever stands here
            bad: set("bad").unwrap_or(0) & all_added(),
            off: set("off").unwrap_or(0) & all_added(),
        })
    }

    pub fn safe(&self) -> Safe {
        self.safe
    }

    /// Whether somebody still has to say that this start is good.
    pub fn is_open(&self) -> bool {
        self.open || !self.watch
    }

    /// This start is good. From the first time on the loader may take one that is not closed for a bad one.
    pub fn closed(&self) -> Record {
        Record { watch: true, open: false, ..self.clone() }
    }

    /// Somebody turned the drivers on: the next start uses them all, as if nothing had happened.
    pub fn all_on(&self) -> Record {
        Record { watch: self.watch, open: self.open, seen: self.seen.clone(), ..Record::default() }
    }

    /// For the person: the drivers that this start leaves out.
    pub fn left_out(&self) -> Vec<&'static str> {
        names(self.out)
    }

    /// Those of them that stay out because macOS panicked with them in two starts in a row.
    pub fn stay_off(&self) -> Vec<&'static str> {
        names(self.off)
    }

    /// Whether the start does without others as well, for another reason.
    pub fn more_than_off(&self) -> bool {
        self.out & !self.off != 0
    }

    /// Their names in kext ids.
    pub fn left_out_ids(&self) -> Vec<String> {
        each(self.out).map(|d| format!("{ID}{}", d.0)).collect()
    }
}

fn off() -> String {
    let mut s = format!("{OFF}\npad=");
    while s.len() < RECORD_LEN - 1 {
        s.push('.');
    }
    s + "\n"
}

/// What this start leaves out, after what, and which of them stay out because they panicked twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LeaveOut(Set, Safe, Set);

impl LeaveOut {
    pub fn any(&self) -> bool {
        self.0 != 0
    }

    /// Drivers somebody added sit this start out as well. Later they go by their own count of bad starts (added.rs).
    pub fn without_added(&self) -> bool {
        self.1 == Safe::Once
    }

    /// `args` with the switches of the drivers that are left out. The file they come from stays as it is.
    pub fn with_args(&self, args: &str) -> String {
        if !self.any() {
            return args.into();
        }
        let own = |name: &str| OWN_SWITCH.iter().find(|o| o.0 == name).map(|o| o.1);
        let metal = metal_off(self.0);
        let mut names: Vec<&str> = each(self.0).map(|d| d.0).filter(|n| own(n).is_none()).collect();
        let switches: Vec<&str> = each(self.0).filter_map(|d| own(d.0)).collect();
        let mut out: Vec<&str> = Vec::new();
        for t in args.split_whitespace() {
            match t.strip_prefix(ANX_OFF) {
                // somebody left drivers out by hand: they stay out
                Some(theirs) => names.extend(theirs.split(',').filter(|n| !n.is_empty())),
                None if switches.iter().any(|s| t.starts_with(s)) => {}
                None if metal && METAL.iter().any(|m| t.starts_with(m)) => {}
                None => out.push(t),
            }
        }
        let mut out = out.join(" ");
        for s in switches {
            let _ = write!(out, " {s}0");
        }
        if metal {
            out += " anametal=0";
        }
        if !names.is_empty() {
            let _ = write!(out, " {ANX_OFF}{}", names.join(","));
        }
        // the kernel's command line holds 1023 bytes
        if out.len() <= 1023 { out } else { args.into() }
    }

    /// For the person in front of the PC, who may have no network now.
    pub fn on_screen(&self) -> String {
        const TURN_ON: &str = "To turn them on again, open Anathema in Applications and click Turn On, or type this in Terminal:\n  anathema-driver use-all";
        let drivers = words(if self.1 == Safe::Stay { self.0 } else { self.0 & !self.2 });
        if drivers.is_empty() {
            return format!("macOS stopped more than once while it was starting.\nThe drivers for these are the likely cause, so they stay off: {}.\n{TURN_ON}", words(self.2));
        }
        let more = if self.2 == 0 || self.1 == Safe::Stay { String::new() } else { format!("\nThese stay off: {}. {TURN_ON}", words(self.2)) };
        let text = match self.1 {
            Safe::Once => format!(
                "The last start of macOS did not get as far as the desktop, or its EFI partition could not be written.\nThis start is without the drivers Anathema added for: {drivers}.\nThere may be no network and no sound. The next restart uses them again."
            ),
            Safe::Stay => format!(
                "Twice macOS did not get as far as the desktop with all drivers, the PC was turned off before that, or its EFI partition could not be written.\nThe drivers for these stay off: {drivers}.\n{TURN_ON}"
            ),
            _ => format!("macOS stopped several times in a row while it was starting.\nThis start is without the drivers for: {drivers}.\nThe next restart uses them again."),
        };
        text + &more
    }
}

fn next(old: Option<Record>, panic: Option<&str>, log: &mut String) -> (Option<Record>, LeaveOut) {
    let Some(panic) = panic.filter(|p| failed_start(p)) else {
        let new = old.filter(|r| r.out != 0).map(|r| {
            let _ = writeln!(log, "panic loop: the last start, without {}, did not panic. This one uses everything again", list(r.out));
            Record { panics: MOST - 1, out: 0, worked: r.out, ..r }
        });
        return (new, LeaveOut::default());
    };
    let seen = sum(panic.as_bytes());
    let old = old.unwrap_or_default();
    if old.seen == seen {
        let out = LeaveOut(old.out, Safe::No, 0);
        return (Some(old), out);
    }
    let names = named(panic);
    let or_graphics = |s: Set| if s == 0 { graphics() } else { s };
    let new = if old.out != 0 {
        let out = old.out | or_graphics(names);
        if out == old.out {
            let _ = writeln!(log, "panic loop: it panics without {} too, so they are not the cause. This start uses everything", list(out));
            Record { panics: 0, out: 0, worked: 0, seen, ..old }
        } else {
            Record { out, seen, ..old }
        }
    } else {
        let panics = (old.panics + 1).min(MOST);
        let out = if panics == MOST { or_graphics(old.worked | names) } else { 0 };
        let _ = writeln!(log, "panic loop: {panics} of {MOST} starts in a row ended in a panic (in our drivers: {})", list(names));
        Record { panics, out, seen, ..old }
    };
    let out = LeaveOut(new.out, Safe::No, 0);
    (Some(new), out)
}

/// The drivers that a second failed start in a row can be put down to. Two proofs count: the kernel names the same driver
/// in both panics, or it panicked with them, not without them, and now with them again. Nobody has used the start (it is
/// open), and what a PC may need to be used at all is not among them.
fn caused_twice(old: &Record, panic: &str) -> Set {
    if !old.open || old.out != 0 {
        return 0;
    }
    let names = named(panic);
    let worked = if names == 0 || names & old.worked != 0 { old.worked } else { 0 };
    (names & old.bad | worked) & all_added()
}

/// The same where the running system closes good starts. One rule judges a start: with a new panic text the count of
/// panics, else the open mark. A panic while the drivers are tried again is the second bad start with them and nothing else.
fn next_watched(old: Record, panic: Option<&str>, log: &mut String) -> Record {
    // what stays out was no part of that start: the rules below judge the others
    let off = old.off;
    let old = Record { out: old.out & !off, ..old };
    let text = panic.filter(|p| failed_start(p));
    let new_panic = text.filter(|p| sum(p.as_bytes()) != old.seen);
    let twice = new_panic.map_or(0, |p| caused_twice(&old, p)) & !off;
    // only a panic in the very next start is the second one in a row
    // and it says nothing about drivers that were no part of the start
    let absent = if matches!(old.safe, Safe::Once | Safe::Stay) { all_added() } else { old.out };
    let bad = new_panic.filter(|_| old.open).map_or(0, named) & all_added() & !off & !twice & !absent;
    let mut new = match (new_panic, old.safe) {
        (Some(p), Safe::No | Safe::Spent) if twice != 0 => {
            let _ = writeln!(log, "panic loop: the second failed start in a row because of {}", list(twice));
            Record { panics: 0, out: 0, worked: 0, seen: sum(p.as_bytes()), off: off | twice, ..old }
        }
        (Some(p), Safe::Trial) => Record { panics: 0, out: 0, worked: 0, seen: sum(p.as_bytes()), safe: Safe::Stay, ..old },
        // another driver can panic as well: the count goes on for those that are still used
        (Some(_), Safe::Stay) => next(Some(Record { out: 0, ..old }), new_panic, log).0.unwrap_or_default(),
        (Some(_), safe) => {
            let r = next(Some(old), new_panic, log).0.unwrap_or_default();
            // it panics without them too, and that is all this can find out
            let safe = if safe == Safe::Once && r.out == 0 { Safe::Spent } else { safe };
            Record { safe, ..r }
        }
        (None, _) if old.open => {
            let _ = writeln!(log, "safe start: the last start was never used by anybody, and there is no panic");
            let safe = match old.safe {
                Safe::No => Safe::Once,
                Safe::Once | Safe::Spent => Safe::Spent,
                Safe::Trial | Safe::Stay => Safe::Stay,
            };
            Record { out: 0, safe, ..old }
        }
        (None, Safe::No) => next(Some(old.clone()), None, log).0.unwrap_or(Record { panics: 0, out: 0, worked: 0, ..old }),
        (None, safe) => {
            let safe = match safe {
                Safe::Once => Safe::Trial,
                Safe::Stay => Safe::Stay,
                _ => Safe::No,
            };
            Record { panics: 0, out: 0, worked: 0, safe, ..old }
        }
    };
    if matches!(new.safe, Safe::Once | Safe::Stay) {
        new.out |= all_added();
    }
    new.out |= new.off;
    new.bad = bad;
    new
}

/// Whose way back counts when this start goes wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Usual,
    /// an update or an added driver on trial: it has a count of its own
    Counted,
    /// a developer's collection or arguments, used once and as they are
    Test,
}

/// Looks at how the last run ended and says what this start leaves out.
pub fn check(esp: &mut impl Esp, panic: Option<&str>, start: Start, log: &mut String) -> LeaveOut {
    let raw = esp.read(RECORD);
    let old = raw.as_deref().and_then(Record::parse);
    let watched = old.clone().filter(|r| r.watch);
    // what somebody has to end by hand
    let stays = watched.as_ref().map_or(LeaveOut::default(), |r| match r.safe {
        Safe::Stay => LeaveOut(all_added() | r.off, Safe::Stay, r.off),
        _ => LeaveOut(r.off, Safe::No, r.off),
    });
    let (new, out) = match (watched, start) {
        (Some(_), Start::Test) => return LeaveOut::default(),
        (Some(r), Start::Usual) => {
            let new = Record { open: true, ..next_watched(r, panic, log) };
            let out = LeaveOut(new.out, new.safe, new.off);
            (Some(new), out)
        }
        (Some(r), Start::Counted) => {
            // an update can bring other drivers: every count begins again
            (Some(Record { panics: 0, out: stays.0, worked: 0, open: false, safe: stays.1, bad: 0, ..r }), stays)
        }
        (None, Start::Usual) => next(old, panic, log),
        (None, _) => (None, LeaveOut::default()),
    };
    let text = match &new {
        Some(r) => r.text(),
        None if raw.is_none() => return out,
        None => off(),
    };
    if raw.as_deref() != Some(text.as_bytes()) && (!esp.write(RECORD, text.as_bytes()) || esp.read(RECORD).as_deref() != Some(text.as_bytes())) {
        // it needs no record to end that
        let _ = writeln!(log, "panic loop: {RECORD} can't be written, so nothing is counted and nothing {}left out", if stays.any() { "more " } else { "" });
        return stays;
    }
    if out.any() {
        let then = match out {
            LeaveOut(_, Safe::Stay, _) => "They stay out until somebody turns them on".into(),
            LeaveOut(_, _, 0) => "The next one uses everything again".into(),
            LeaveOut(_, _, off) => format!("Out until somebody turns them on: {}", list(off)),
        };
        let _ = writeln!(log, "panic loop: THIS START IS WITHOUT {}. {then}", list(out.0));
    }
    out
}
