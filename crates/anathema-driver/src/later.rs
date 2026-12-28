//! `anathema-driver firmware`: finds out which firmware this PC's cards lack and downloads it, as the person who asks.
//! Nothing here has rights: the files lie in that person's cache until the service (firmware.rs) takes their bytes,
//! after the password, by its own list. The companion app starts this and reads the events, one JSON object a line.

use crate::firmware::List;
use anathema_core::firmware::{Installed, Lack, FILE, KEPT};
use anathema_media::http;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

const DRIVERS: &str = "/Library/Anathema/Drivers";
/// Left free beside the files themselves: a full disk stops more than a download.
const SPARE: u64 = 100 << 20;

const HELP: &str = "usage: anathema-driver firmware [--needed] [--pci VVVV:DDDD,...] [--usb VVVV:DDDD[:bt],...] [--accept-licence SHA256,...] [--unasked] [--offline]";

#[derive(Default, Debug, PartialEq)]
pub struct Ask {
    pub pci: Vec<(u16, u16)>,
    pub usb: Vec<(u16, u16, bool)>,
    pub accepted: Vec<String>,
    /// only say what is missing: no network
    pub needed: bool,
    /// go on without what a licence has to be agreed to for
    pub unasked: bool,
    /// add only what this PC already has: no network
    pub offline: bool,
}

pub fn ask(args: &[String]) -> Option<Ask> {
    fn id(t: &str) -> Option<(u16, u16)> {
        let (v, d) = t.split_once(':')?;
        Some((u16::from_str_radix(v, 16).ok()?, u16::from_str_radix(d, 16).ok()?))
    }
    let mut a = Ask::default();
    let mut args = args.iter();
    while let Some(k) = args.next() {
        let flag = match k.as_str() {
            "--needed" => Some(&mut a.needed),
            "--unasked" => Some(&mut a.unasked),
            "--offline" => Some(&mut a.offline),
            _ => None,
        };
        if let Some(flag) = flag {
            *flag = true;
            continue;
        }
        let v = args.next()?.split(',').filter(|t| !t.is_empty());
        match k.as_str() {
            "--pci" => a.pci = v.map(id).collect::<Option<_>>()?,
            "--usb" => {
                a.usb = v
                    .map(|t| {
                        let bare = t.strip_suffix(":bt");
                        id(bare.unwrap_or(t)).map(|(v, d)| (v, d, bare.is_some()))
                    })
                    .collect::<Option<_>>()?
            }
            "--accept-licence" => a.accepted = v.map(str::to_string).collect(),
            _ => return None,
        }
    }
    Some(a)
}

/// Bytes a person's program may still write where `at` is.
fn free(at: &Path) -> Option<u64> {
    let at = at.ancestors().find(|p| p.exists())?;
    let c = CString::new(at.as_os_str().as_bytes()).ok()?;
    // SAFETY: a string that ends in 0 and a zeroed struct the call fills
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(c.as_ptr(), &mut s) == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
    }
}

/// One run: says what is missing, then asks about or downloads it. `room`: how much is free.
pub fn step(a: &Ask, on: &Installed, list: &List, cache: &Path, room: Option<u64>, say: &mut dyn FnMut(Value)) -> i32 {
    let lacks = on.lacks();
    let parts = |l: &Lack| l.files.iter().filter_map(|f| list.part(f)).collect::<BTreeSet<&str>>();
    let makers: Vec<Value> = lacks.iter().map(|l| json!({"licence": l.licence, "parts": parts(l), "bytes": l.bytes, "ask": l.ask})).collect();
    say(json!({"event": "firmware-needed", "makers": makers}));
    if lacks.is_empty() {
        // what was downloaded has been added
        let _ = std::fs::remove_dir_all(anathema_core::firmware::dir(cache));
        return 0;
    }
    if a.needed {
        return 0;
    }
    let accepted: Vec<&str> = a.accepted.iter().map(String::as_str).collect();
    let full = |needed: u64| json!({"event": "error", "code": "disk-full", "needed_mb": needed >> 20, "free_mb": room.unwrap_or(0) >> 20});
    let offline = |text: &str| json!({"event": "error", "code": "offline", "text": text});
    let mut take: Vec<&Lack> = lacks.iter().filter(|l| !a.offline || l.bytes == 0).collect();
    if take.is_empty() {
        say(offline("all of it has to be downloaded"));
        return 1;
    }
    // nobody was asked yet: the licences come first, alone, or "ready" for one card would hide the question about another
    let asks = take.iter().any(|l| l.ask) && accepted.is_empty() && !a.unasked;
    take.retain(|l| if asks { l.ask } else { !l.ask || accepted.contains(&l.licence.as_str()) });
    let bytes: u64 = if asks { 0 } else { take.iter().map(|l| l.room).sum() };
    // what an earlier try left is not needed again
    let had = had(&anathema_core::firmware::dir(cache));
    let needed = (bytes + SPARE).saturating_sub(had);
    if bytes > 0 && room.is_some_and(|r| r < needed) {
        say(full(needed));
        return 1;
    }
    let of: Vec<&str> = take.iter().map(|l| l.licence.as_str()).collect();
    let files = on.fetch(cache, &of, &accepted, a.offline).and_then(|f| {
        let size = |p: &Path| p.metadata().map(|m| m.len()).with_context(|| p.display().to_string());
        f.iter().map(|p| Ok(json!({"path": p, "size": size(p)?}))).collect::<Result<Vec<Value>>>()
    });
    match files {
        Ok(f) if f.is_empty() => 3,
        Ok(f) => {
            say(json!({"event": "firmware-ready", "files": f}));
            0
        }
        Err(e) => {
            let text = format!("{e:#}");
            let io = |k| e.chain().filter_map(|c| c.downcast_ref::<std::io::Error>()).any(|i| i.kind() == k);
            let code = match () {
                () if io(std::io::ErrorKind::StorageFull) => {
                    say(full(needed));
                    return 1;
                }
                // the kept file is damaged: only a download helps
                () if a.offline || http::is_network(&e) || text.contains("download failed") => "offline",
                () => "wrong-file",
            };
            say(json!({"event": "error", "code": code, "text": text}));
            1
        }
    }
}

fn had(d: &Path) -> u64 {
    std::fs::read_dir(d).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()
}

/// The names of the drivers that came with Anathema, as the service wrote them down. Its state has none while it can't
/// read the boot partition (somebody has it open, or an update has just changed it): its last list still holds then.
pub fn drivers(dir: &Path) -> Vec<String> {
    let read = |f: &str| -> Value { std::fs::read(dir.join(f)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() };
    let names = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|b| Some(b["name"].as_str()?.to_owned())).collect() };
    let now = names(&read("state.json")["builtin"]);
    if now.is_empty() { names(&read("builtin.json")) } else { now }
}

pub fn run(args: &[String]) -> i32 {
    let Some(a) = ask(args) else {
        eprintln!("{HELP}");
        return 2;
    };
    // SAFETY: no arguments, no failure
    if unsafe { libc::geteuid() } == 0 {
        // its files lie in a folder other programs of that person can change
        eprintln!("Run this without sudo.");
        return 2;
    }
    let drivers = drivers(Path::new(DRIVERS));
    let has = |k: &str| drivers.iter().any(|d| d == k);
    let cache = anathema_core::default_cache();
    let on = Installed::new(a.pci.clone(), a.usb.clone(), &has).from_file(Path::new(KEPT).join(FILE));
    step(&a, &on, &List::ours(), &cache, free(&cache), &mut |v| println!("{v}"))
}
