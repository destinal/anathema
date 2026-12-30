//! A driver of a signed drivers release, as the app hands it in: the release's manifest and signature, the list of
//! withdrawn updates and its signature, and that one driver's tar. Nothing the sender says about them counts.

use crate::engine::{internal, Bad};
use crate::files::{Files, MOST_DRIVER};
use crate::store::Listing;
use anathema_media::hash::sha256;
use anathema_update::manifest::{self, parse_version};
use anathema_update::revoked::{self, Channel};
use anathema_update::state::write_atomic;
use ed25519_dalek::VerifyingKey;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;

const MANIFEST: &str = "manifest.json";
const SIGNATURE: &str = "manifest.json.sig";
/// The newest release and list of withdrawn updates this PC has been shown, so that older ones can't come back.
const SEEN: &str = "seen.json";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pci {
    pub vendor: u16,
    pub device: u16,
    pub subsystem: Option<(u16, u16)>,
}

/// What a release's match rules are compared with.
#[derive(Debug, Clone, Default)]
pub struct Hardware {
    pub pci: Vec<Pci>,
    /// vendor and product
    pub usb: Vec<(u16, u16)>,
    pub acpi: Vec<String>,
    pub cpu_vendor: String,
    /// lower case
    pub cpu_features: Vec<String>,
}

fn id(v: &Value) -> Option<u16> {
    u16::from_str_radix(v.as_str()?, 16).ok()
}

/// Any rule within a kind matches, every kind that is there must match (crates/anathema-update/src/manifest.rs).
pub fn fits(rules: &Value, pc: &Hardware) -> bool {
    let any = |k: &str, one: &dyn Fn(&Value) -> bool| rules[k].is_null() || rules[k].as_array().is_some_and(|r| r.iter().any(one));
    let pci = |r: &Value| {
        let sub = r["subsystem"].as_str().and_then(|s| s.split_once(':')).and_then(|(v, d)| Some((u16::from_str_radix(v, 16).ok()?, u16::from_str_radix(d, 16).ok()?)));
        pc.pci.iter().any(|p| Some(p.vendor) == id(&r["vendor"]) && Some(p.device) == id(&r["device"]) && (r["subsystem"].is_null() || (sub.is_some() && p.subsystem == sub)))
    };
    let usb = |r: &Value| pc.usb.iter().any(|(v, p)| Some(*v) == id(&r["vendor"]) && Some(*p) == id(&r["product"]));
    let acpi = |r: &Value| pc.acpi.iter().any(|a| r.as_str() == Some(a));
    let cpu = &rules["cpu"];
    let cpu_fits = cpu.is_null()
        || (cpu["vendor"].as_str().map_or(true, |v| v == pc.cpu_vendor)
            && cpu["features"].as_array().into_iter().flatten().all(|f| pc.cpu_features.iter().any(|h| f.as_str() == Some(h))));
    // a rule of nothing fits nothing
    rules.as_object().is_some_and(|o| o.values().any(|v| !v.is_null())) && any("pci", &pci) && any("usb", &usb) && any("acpi", &acpi) && cpu_fits
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    version: String,
    revoked: u64,
}

/// The driver that was asked about, proven to be from the release key.
pub struct Listed {
    /// "Net.kext"
    pub name: String,
    /// "Net.kext.tar", as the release has it
    pub file: String,
    pub files: Files,
    /// What the release calls it.
    pub listing: Listing,
}

fn no<T>(code: &'static str) -> Result<T, Bad> {
    Err(Bad(code, json!({})))
}

fn bad_list(why: impl std::fmt::Display) -> Bad {
    Bad("list-bad", json!({"detail": why.to_string()}))
}

/// `dir` is the driver manager's own folder. The caller holds the lock that everything written there is written under.
pub fn verify(key: &VerifyingKey, dir: &Path, sent: &Files, pc: &Hardware, build: &str) -> Result<Listed, Bad> {
    let part = |name: &str| sent.iter().find(|(p, _)| *p == name).map(|(_, d)| d.as_slice()).ok_or_else(|| bad_list(format!("no {name}")));
    let (raw, list) = (part(MANIFEST)?, part(revoked::LIST)?);
    manifest::verify_signature(raw, part(SIGNATURE)?, key).map_err(bad_list)?;
    manifest::verify_signature(list, part(revoked::SIGNATURE)?, key).map_err(bad_list)?;
    let m = manifest::parse(raw).map_err(bad_list)?;
    if m.kind.as_deref() != Some("drivers") {
        return Err(bad_list("not a drivers release"));
    }
    let list = revoked::parse(list).map_err(bad_list)?;
    let mut others = sent.iter().filter(|(p, _)| ![MANIFEST, SIGNATURE, revoked::LIST, revoked::SIGNATURE].contains(&p.as_str()));
    let (Some((file, data)), None) = (others.next(), others.next()) else { return Err(bad_list("not one driver")) };

    let at = dir.join(SEEN);
    let mut seen: Seen = match std::fs::read(&at) {
        Ok(b) => serde_json::from_slice(&b).map_err(internal)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Seen::default(),
        Err(e) => return Err(internal(e)),
    };
    if list.serial < seen.revoked || parse_version(&m.version) < parse_version(&seen.version) {
        return no("list-old");
    }
    if list.serial > seen.revoked || m.version != seen.version {
        seen = Seen { version: m.version.clone(), revoked: list.serial };
        write_atomic(&at, &serde_json::to_vec(&seen).map_err(internal)?, 0o600).map_err(internal)?;
    }
    if list.withdraws(Channel::Drivers, &m.version) {
        return no("list-withdrawn");
    }
    let Some(entry) = m.files.iter().find(|f| f.name == *file) else { return no("list-mismatch") };
    if entry.size != data.len() as u64 || entry.sha256 != sha256(data) {
        return no("list-mismatch");
    }
    if entry.macos.as_ref().is_some_and(|b| !b.iter().any(|b| b == build)) {
        return no("list-other-macos");
    }
    if !entry.matching.as_ref().is_some_and(|r| fits(r, pc)) {
        return no("list-other-pc");
    }
    let name = file.strip_suffix(".tar").unwrap_or(file).to_string();
    let files = untar(data, &name)?;
    // as the app reads the same manifest: without a title the file's name, without a version the release's
    let listing = Listing {
        name: entry.title.clone().unwrap_or_else(|| name.strip_suffix(".kext").unwrap_or(&name).into()),
        version: entry.version.clone().unwrap_or_else(|| m.version.clone()),
    };
    Ok(Listed { name, file: file.clone(), files, listing })
}

/// The files of the one bundle `name` in the tar: plain files and folders, nothing else.
fn untar(data: &[u8], name: &str) -> Result<Files, Bad> {
    let mut out = Files::default();
    for e in tar::Archive::new(data).entries().map_err(bad_list)? {
        let mut e = e.map_err(bad_list)?;
        let kind = e.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        let path = String::from_utf8(e.path_bytes().into_owned()).map_err(bad_list)?;
        let Some(path) = path.strip_prefix(name).and_then(|p| p.strip_prefix('/')).filter(|_| kind.is_file()) else {
            return Err(bad_list("something else than the driver's files"));
        };
        let mut d = Vec::new();
        e.read_to_end(&mut d).map_err(bad_list)?;
        out.add(path, d).map_err(|n| bad_list(n.code))?;
    }
    if out.size() > MOST_DRIVER || !out.iter().any(|(p, _)| p == "Contents/Info.plist" || p == "Info.plist") {
        return Err(bad_list("not a driver"));
    }
    out.plain_plists().map_err(|n| bad_list(n.code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_rules() {
        let pc = Hardware {
            pci: vec![Pci { vendor: 0x10ec, device: 0x8125, subsystem: Some((0x1043, 0x87d7)) }],
            usb: vec![(0x0bda, 0x8153)],
            acpi: vec!["PNP0C50".into()],
            cpu_vendor: "GenuineIntel".into(),
            cpu_features: vec!["avx2".into(), "sse4.2".into()],
        };
        for yes in [
            json!({"pci":[{"vendor":"10ec","device":"8125"}]}),
            json!({"pci":[{"vendor":"8086","device":"1"},{"vendor":"10ec","device":"8125","subsystem":"1043:87d7"}]}),
            json!({"usb":[{"vendor":"0bda","product":"8153"}],"acpi":["PNP0C50"]}),
            json!({"cpu":{"vendor":"GenuineIntel","features":["avx2","sse4.2"]}}),
            json!({"cpu":{"features":["avx2"]},"usb":null}),
        ] {
            assert!(fits(&yes, &pc), "{yes}");
        }
        for no in [
            json!({"pci":[{"vendor":"10ec","device":"8168"}]}),
            json!({"pci":[{"vendor":"10ec","device":"8125","subsystem":"1043:0000"}]}),
            json!({"pci":[{"vendor":"10ec","device":"8125"}],"usb":[{"vendor":"0bda","product":"1"}]}),
            json!({"acpi":["PNP0C51"]}),
            json!({"cpu":{"vendor":"AuthenticAMD"}}),
            json!({"cpu":{"features":["avx512f"]}}),
            json!({}),
            json!({"pci":null}),
        ] {
            assert!(!fits(&no, &pc), "{no}");
        }
    }
}
