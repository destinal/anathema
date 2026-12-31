//! Firmware of cards on an installed system: the one list of it, and how a file of it gets into its folder. Both ways use
//! this: the button of the app (anathema-driver, after a password) and an update of the whole system (anathema-update).
//! Bytes are known by their SHA-256 in the list built into the program; name and folder come from that list alone.

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[cfg(unix)]
mod place;
#[cfg(unix)]
pub use place::{complete, write, Item, List, Place};

/// The one list of the installer, the kexts and this.
pub const LIST: &str = include_str!("../../anathema-core/data/firmware.json");

pub fn ours() -> Value {
    serde_json::from_str(LIST).expect("data/firmware.json, checked by the tests")
}

pub fn sha256(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

fn rows<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}

/// "8086:2723", or "10de:2480-24ff" for a range of devices.
pub fn takes(rule: &str, vendor: u16, device: u16) -> bool {
    let hex = |t: &str| u16::from_str_radix(t, 16).ok();
    let Some((v, d)) = rule.split_once(':') else { return false };
    let (a, b) = d.split_once('-').unwrap_or((d, d));
    hex(v) == Some(vendor) && hex(a).zip(hex(b)).is_some_and(|(a, b)| (a..=b).contains(&device))
}

/// The notice of a chip lies beside its files.
pub fn notices<'a>(licence: &'a Value, files: &'a [&'a Value]) -> impl Iterator<Item = &'a Value> {
    let folder = |f: &Value| f["path"].as_str().unwrap_or_default().rsplit_once('/').map(|x| x.0.to_string());
    rows(licence, "notices").filter(move |n| files.iter().any(|f| folder(f) == folder(n)))
}

/// The SHA-256 of all that the driver `kext` wants for these PCI cards and USB devices, licences and notices with it.
/// A range of USB ids is a maker's whole number space: it names no device here.
pub fn for_cards(list: &Value, kext: &str, pci: &[(u16, u16)], usb: &[(u16, u16)]) -> BTreeSet<String> {
    let any = |c: &Value, k: &str, ids: &[(u16, u16)]| rows(c, k).filter_map(Value::as_str).any(|r| (k == "pci" || !r.contains('-')) && ids.iter().any(|(v, d)| takes(r, *v, *d)));
    wanted(list, kext, &|c| any(c, "pci", pci) || any(c, "usb", usb))
}

/// The same for every card the driver takes.
pub fn for_driver(list: &Value, kext: &str) -> BTreeSet<String> {
    wanted(list, kext, &|_| true)
}

fn wanted(list: &Value, kext: &str, here: &dyn Fn(&Value) -> bool) -> BTreeSet<String> {
    let cards = rows(list, "cards").filter(|c| c["on"] != false && rows(c, "kexts").any(|k| k == kext) && here(c));
    let names: BTreeSet<&str> = cards.flat_map(|c| rows(c, "files")).filter_map(Value::as_str).collect();
    let mut all = BTreeSet::new();
    for licence in rows(list, "licences") {
        let files: Vec<&Value> = rows(list, "files").filter(|f| f["licence"] == licence["name"] && f["file"].as_str().is_some_and(|n| names.contains(n))).collect();
        if !files.is_empty() {
            let with = std::iter::once(licence).chain(notices(licence, &files));
            all.extend(with.chain(files.iter().copied()).filter_map(|f| f["sha256"].as_str()).map(str::to_string));
        }
    }
    all
}
