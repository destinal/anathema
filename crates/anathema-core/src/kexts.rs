//! The one list of our kexts, data/kexts.json: `kc` links from it, `anathema-core assets` checks a bundle against it
//! before an installer image is made of it, and the tests below hold it against tools/m27/kext and compat.json. Before
//! it, six finished network drivers and the laptop input drivers were in the repository and in no installer, and only
//! users noticed.

use crate::payload::{GPU_HASVK, GPU_NVK, GPU_RADV};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

const UNLISTED: &str = " is not in crates/anathema-core/data/kexts.json";
const LIST: &str = include_str!("../data/kexts.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ship {
    /// `kc::build` asks for it by name, macOS does not start without it
    Required,
    /// in every installation
    Always,
    /// linked when the assets have it, no bundle needs it
    Carried,
    /// never linked
    No,
}

#[derive(Debug)]
pub struct Kext {
    /// without .kext
    pub name: String,
    pub id: String,
    pub ship: Ship,
    /// sits on Apple's networking stack
    pub net: bool,
    /// no real PC has run it yet
    pub new: bool,
    /// draws the screen with a graphics card: the PC can do without it, and a person can't see what went wrong
    pub screen: bool,
    /// why it is not in every installation
    pub why: String,
    /// pc, card or model: the best thing it has run on
    pub tested: String,
    /// (vendor, device) its personalities name and it leaves alone without a boot argument
    pub off: Vec<(u16, u16)>,
}

impl Kext {
    pub fn folder(&self) -> String {
        format!("{}.kext", self.name)
    }

    /// The first starts with it are on trial: the installer lays a collection without it beside the other one.
    pub fn on_trial(&self) -> bool {
        self.new || self.screen
    }
}

fn parse(text: &str) -> Result<Vec<Kext>> {
    let v: Value = serde_json::from_str(text)?;
    let s = |e: &Value, k: &str| e[k].as_str().unwrap_or_default().to_string();
    v["kexts"].as_array().context("no \"kexts\"")?.iter().map(|e| {
        let name = s(e, "kext");
        ensure!(!name.is_empty() && !s(e, "id").is_empty(), "an entry without kext or id: {e}");
        let ship = match e["ship"].as_str() {
            Some("required") => Ship::Required,
            Some("always") => Ship::Always,
            Some("carried") => Ship::Carried,
            Some("no") => Ship::No,
            o => bail!("{name}: ship is {o:?}"),
        };
        let card = |c: &Value| {
            let (v, d) = c.as_str()?.split_once(':')?;
            Some((u16::from_str_radix(v, 16).ok()?, u16::from_str_radix(d, 16).ok()?))
        };
        let off = e["off"].as_array().into_iter().flatten().map(|c| card(c).with_context(|| format!("{name}: \"off\" has {c}, no vendor:device"))).collect::<Result<_>>()?;
        Ok(Kext { id: s(e, "id"), ship, net: e["net"] == true, new: e["new"] == true, screen: e["screen"] == true, why: s(e, "why"), tested: s(e, "tested"), off, name })
    }).collect()
}

pub fn all() -> &'static [Kext] {
    static ALL: OnceLock<Vec<Kext>> = OnceLock::new();
    ALL.get_or_init(|| parse(LIST).expect("data/kexts.json, checked by the tests"))
}

/// What the collection takes from the assets when it is there.
pub fn linkable() -> impl Iterator<Item = &'static Kext> {
    all().iter().filter(|k| matches!(k.ship, Ship::Always | Ship::Carried))
}

/// Is this kext (named without .kext) in the assets?
pub fn has(assets: &Path, name: &str) -> bool {
    assets.join(format!("{name}.kext")).join("Contents/Info.plist").is_file()
}

/// Whether the collection made from these assets has the kext.
pub fn linked(assets: &Path, name: &str) -> bool {
    linkable().any(|k| k.name == name && has(assets, name))
}

/// A kext somebody built and put here, that the list doesn't have, would only be missed on the PC it was made for.
pub fn all_listed(list: &[Kext], assets: &Path) -> Result<()> {
    let l: Vec<String> = left_out(list, assets)?.into_iter().filter(|l| l.ends_with(UNLISTED)).collect();
    ensure!(l.is_empty(), "{}: it would be left out of macOS; add it there, with \"ship\": \"no\" if that is meant", l.join(", "));
    Ok(())
}

/// The kexts in the assets that no collection gets, and why: said aloud, a kext used to be ignored without a word.
pub fn left_out(list: &[Kext], assets: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for e in fs::read_dir(assets).with_context(|| assets.display().to_string())? {
        let n = e?.file_name().to_string_lossy().into_owned();
        let Some(name) = n.strip_suffix(".kext") else { continue };
        match list.iter().find(|k| k.name == name) {
            None => out.push(format!("{n}{UNLISTED}")),
            Some(k) if k.ship == Ship::No => out.push(format!("{n} is not linked: {}", k.why)),
            Some(_) => {}
        }
    }
    out.sort();
    Ok(out)
}

/// What one personality of a kext asks of a PCI card, (value, mask) each: any of `ids` (device above vendor) and any of
/// `classes` (the class register, revision lowest). An empty list asks nothing.
struct Wants {
    ids: Vec<(u32, u32)>,
    classes: Vec<(u32, u32)>,
}

impl Wants {
    /// The PC's cards and their classes come as two lists, so an id and a class may be those of two cards: never too few drivers.
    fn here(&self, pci: &[(u16, u16)], classes: &[u32]) -> bool {
        let any = |want: &[(u32, u32)], has: Vec<u32>| want.is_empty() || has.iter().any(|h| want.iter().any(|(v, m)| h & m == v & m));
        let ids = pci.iter().map(|(v, d)| (*d as u32) << 16 | *v as u32).collect();
        any(&self.ids, ids) && any(&self.classes, classes.iter().map(|c| c << 8).collect())
    }
}

/// The PCI cards a kext in the assets starts for, as its personalities have it.
fn wants(assets: &Path, k: &Kext) -> Vec<Wants> {
    let Ok(p) = plist::Value::from_file(assets.join(k.folder()).join("Contents/Info.plist")) else { return Vec::new() };
    let hex = |x: &str| u32::from_str_radix(x.trim_start_matches("0x"), 16).ok();
    let pairs = |q: &plist::Dictionary, key: &str| -> Vec<(u32, u32)> {
        let m = q.get(key).and_then(|v| v.as_string()).unwrap_or_default();
        m.split_whitespace().filter_map(|m| m.split_once('&').map_or_else(|| Some((hex(m)?, u32::MAX)), |(v, mask)| Some((hex(v)?, hex(mask)?)))).collect()
    };
    let people = p.as_dictionary().and_then(|d| d.get("IOKitPersonalities")).and_then(|v| v.as_dictionary());
    people
        .into_iter()
        .flat_map(|d| d.values())
        .filter_map(|q| q.as_dictionary())
        .map(|q| Wants { ids: [pairs(q, "IOPCIMatch"), pairs(q, "IOPCIPrimaryMatch")].concat(), classes: pairs(q, "IOPCIClassMatch") })
        .filter(|w| !w.ids.is_empty() || !w.classes.is_empty())
        .collect()
}

/// The drivers on trial ([`Kext::on_trial`]) that will start on this PC, whose cards are `pci` and `classes`; on a PC nobody could ask (None) that is all of
/// them. A card the driver leaves alone ([`Kext::off`]) doesn't count: nothing of it is on trial there, and a second collection without every driver on
/// trial would take the others away for it. Only cards count: a USB adapter that stops the start can be pulled out.
pub fn untried(assets: &Path, pci: Option<&[(u16, u16)]>, classes: &[u32]) -> Vec<&'static str> {
    untried_of(linkable(), assets, pci, classes)
}

fn untried_of<'a>(list: impl Iterator<Item = &'a Kext>, assets: &Path, pci: Option<&[(u16, u16)]>, classes: &[u32]) -> Vec<&'a str> {
    let here = |k: &Kext| {
        let pci = pci.map(|p| p.iter().copied().filter(|c| !k.off.contains(c)).collect::<Vec<_>>());
        wants(assets, k).iter().any(|w| pci.as_ref().is_none_or(|p| w.here(p, classes)))
    };
    list.filter(|k| k.on_trial() && has(assets, &k.name) && here(k)).map(|k| k.name.as_str()).collect()
}

/// Is one of these drivers, by name, one that draws the screen?
pub fn draws_the_screen<'a>(mut names: impl Iterator<Item = &'a str>) -> bool {
    names.any(|n| all().iter().any(|k| k.screen && k.name == n))
}

/// `assets --assets DIR`: may an installer image be made with these? For the scripts that package one.
pub fn check(assets: &Path) -> Result<()> {
    check_against(all(), assets)
}

fn check_against(list: &[Kext], assets: &Path) -> Result<()> {
    let mut bad: Vec<String> = list
        .iter()
        .filter(|k| matches!(k.ship, Ship::Required | Ship::Always) && !has(assets, &k.name))
        .map(|k| format!("{} is missing", k.folder()))
        .collect();
    bad.extend(left_out(list, assets)?);
    // a graphics driver without its Vulkan half: a card that is driven and draws nothing, and only its owner would notice
    for (kext, half, script) in [("NVClean", GPU_NVK, "tools/m27/kext/NVClean/tools/nvk/build.sh"), ("AnathemaHSW", GPU_HASVK, "tools/m27/hasvk/build.sh"), ("AnathemaBDW", GPU_HASVK, "tools/m27/hasvk/build.sh"), ("AnathemaRadeon", GPU_RADV, "tools/m27/kext/AnathemaRadeon/user/build-radv.sh")] {
        if list.iter().any(|k| k.name == kext && k.ship == Ship::No) && assets.join(half).is_file() {
            bad.push(format!("{half} is there, but {kext} is not linked"));
        }
        if list.iter().any(|k| k.name == kext && (k.ship == Ship::Always || k.ship == Ship::Carried && has(assets, &k.name))) && !assets.join(half).is_file() {
            bad.push(format!("{half} is missing, {kext}'s Vulkan driver ({script})"));
        }
    }
    ensure!(bad.is_empty(), "the bundle's kexts are not those of data/kexts.json:\n  {}", bad.join("\n  "));
    Ok(())
}

/// Two drivers for one card: which of them macOS starts would be left to chance.
pub fn no_rivals(have: &BTreeSet<&str>) -> Result<()> {
    for (a, b) in [("AnathemaEM", "AnathemaGbE"), ("AnxWiFi80211", "AnathemaWiFi")] {
        ensure!(!(have.contains(a) && have.contains(b)), "{a} and {b} drive the same cards: the assets may carry one of them");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/m27/kext")
    }

    fn plist_of(name: &str) -> plist::Value {
        let d = repo().join(name);
        let p = [d.join("Info.plist"), d.join("src/kext/Info.plist")].into_iter().find(|p| p.is_file()).unwrap_or_else(|| panic!("{name}: no Info.plist"));
        plist::Value::from_file(p).unwrap()
    }

    /// What a kext's personalities match: (device and vendor as config space has them, the bits that count).
    fn pci_matches(name: &str) -> BTreeSet<(u32, u32)> {
        let p = plist_of(name);
        let hex = |x: &str| u32::from_str_radix(x.trim_start_matches("0x"), 16).unwrap_or_else(|e| panic!("{name}: {x}: {e}"));
        let mut out = BTreeSet::new();
        for q in p.as_dictionary().unwrap().get("IOKitPersonalities").and_then(|v| v.as_dictionary()).into_iter().flat_map(|d| d.values()) {
            for key in ["IOPCIMatch", "IOPCIPrimaryMatch"] {
                for m in q.as_dictionary().and_then(|d| d.get(key)).and_then(|v| v.as_string()).unwrap_or_default().split_whitespace() {
                    let (id, mask) = m.split_once('&').unwrap_or((m, "ffffffff"));
                    out.insert((hex(id), hex(mask)));
                }
            }
        }
        out
    }

    /// Every (vendor, device) a kext's personalities name one by one.
    fn pci_ids(name: &str) -> BTreeSet<(u16, u16)> {
        let all = pci_matches(name).into_iter();
        all.inspect(|(id, mask)| assert_eq!(*mask, u32::MAX, "{name}: {id:08x}: this test reads whole ids only")).map(|(id, _)| (id as u16, (id >> 16) as u16)).collect()
    }

    /// The network drivers, and for the Ethernet ones why the installer brings no file for any of their cards.
    const WIFI: [&str; 2] = ["AnathemaWiFi", "AnxWiFi80211"];
    const NO_FILE: [(&str, &str); 11] = [
        ("AnathemaEM", "needs none"),
        ("AnathemaGbE", "needs none"),
        ("AnathemaIGC", "needs none"),
        ("AnathemaRE", "needs none"),
        ("AnathemaRGE", "embedded: fetch_firmware.py builds Realtek's tables into the kext"),
        ("AnathemaBGE", "needs none"),
        ("AnathemaAQ", "needs none"),
        ("AnathemaIX", "needs none"),
        ("AnathemaMSK", "needs none"),
        ("AnathemaVMX", "needs none"),
        ("AnathemaAXEN", "needs none"),
    ];

    fn source_of(dir: &Path, out: &mut String) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                source_of(&p, out);
            } else {
                out.push_str(&String::from_utf8_lossy(&fs::read(p).unwrap()));
            }
        }
    }

    /// A card a shipped network driver takes, whose files firmware.json doesn't name, can't work from any installation.
    #[test]
    fn every_network_card_has_its_firmware() {
        let fw: serde_json::Value = serde_json::from_str(include_str!("../data/firmware.json")).unwrap();
        let cards = fw["cards"].as_array().unwrap();
        let mut missing = Vec::new();
        for k in WIFI {
            for (v, d) in pci_ids(k) {
                let listed = cards.iter().any(|c| {
                    c["kexts"].as_array().unwrap().iter().any(|x| x == k)
                        && c["pci"].as_array().into_iter().flatten().any(|r| crate::firmware::takes(r.as_str().unwrap(), v, d))
                });
                if !listed {
                    missing.push(format!("{k} {v:04x}:{d:04x}"));
                }
            }
        }
        assert!(missing.is_empty(), "matched, but data/firmware.json has no row (files, or [] for none): {missing:?}");
        for (k, why) in NO_FILE {
            let mut src = String::new();
            source_of(&repo().join(k), &mut src);
            assert!(!src.contains("anx_fw_get"), "{k} reads files from the disk now ({why} no more): give its cards rows in data/firmware.json");
        }
        let known: BTreeSet<&str> = NO_FILE.iter().map(|x| x.0).chain(WIFI).collect();
        for c in cards {
            for k in c["kexts"].as_array().unwrap() {
                let k = k.as_str().unwrap();
                assert!(k == "NVClean" || k == "AnathemaBTFirmware" || known.contains(k), "{k} has firmware rows: add it to this test");
            }
        }
    }

    /// The other direction: each file the Wi-Fi driver's source names is in a row of a card of that maker it matches.
    #[test]
    fn every_file_the_wifi_driver_names_is_listed() {
        let fw: serde_json::Value = serde_json::from_str(include_str!("../data/firmware.json")).unwrap();
        let src = repo().join("AnathemaWiFi/src");
        let read = |f: &str| std::fs::read_to_string(src.join(f)).unwrap();
        for (file, vendor) in [
            ("iwl/fw_blob.py", 0x8086), ("dvm/DvmBackend.cpp", 0x8086), ("mt76/Mt76Backend.cpp", 0x14c3), ("qwx/QwxBackend.cpp", 0x17cb),
            ("ath10k/Ath10kBackend.cpp", 0x168c), ("rtw88/Rtw88Backend.cpp", 0x10ec), ("rtw89/fw_blob.py", 0x10ec),
        ] {
            let ids: Vec<_> = pci_ids("AnathemaWiFi").into_iter().filter(|x| x.0 == vendor).collect();
            let listed: BTreeSet<&str> = fw["cards"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["pci"].as_array().into_iter().flatten().any(|r| ids.iter().any(|&(v, d)| crate::firmware::takes(r.as_str().unwrap(), v, d))))
                .flat_map(|c| c["files"].as_array().unwrap())
                .map(|f| f.as_str().unwrap())
                .collect();
            let text = read(file);
            // the odd pieces of a split at the quotes are the strings
            let named: BTreeSet<&str> = text
                .lines()
                .flat_map(|l| l.split('"').skip(1).step_by(2))
                .filter(|n| (n.ends_with(".bin") || n.ends_with(".ucode") || n.ends_with(".pnvm")) && !n.contains(['%', '{']))
                .map(|n| n.rsplit('/').next().unwrap())
                .collect();
            assert!(!named.is_empty(), "{file}: names no file any more, this test reads the wrong place");
            let missing: Vec<_> = named.difference(&listed).collect();
            assert!(missing.is_empty(), "{file} asks for files that no matched card's row in data/firmware.json has: {missing:?}");
        }
    }

    #[test]
    fn every_kext_of_the_repository_is_in_the_list() {
        let mut have = BTreeSet::new();
        for e in fs::read_dir(repo()).unwrap() {
            let e = e.unwrap();
            // a folder with an Info.plist is a kext; shared, portable and thirdparty-net have none
            if e.path().join("Info.plist").is_file() || e.path().join("src/kext/Info.plist").is_file() {
                have.insert(e.file_name().to_string_lossy().into_owned());
            }
        }
        let listed: BTreeSet<String> = all().iter().map(|k| k.name.clone()).collect();
        assert_eq!(listed.len(), all().len(), "a kext is listed twice");
        let new: Vec<_> = have.difference(&listed).collect();
        assert!(new.is_empty(), "{new:?}: in tools/m27/kext, but data/kexts.json doesn't say whether the installer gets it");
        let gone: Vec<_> = listed.difference(&have).collect();
        assert!(gone.is_empty(), "{gone:?}: in data/kexts.json, but not in tools/m27/kext");
    }

    #[test]
    fn the_list_says_what_the_kexts_say() {
        for k in all() {
            let p = plist_of(&k.name);
            let d = p.as_dictionary().unwrap();
            assert_eq!(d.get("CFBundleIdentifier").and_then(|v| v.as_string()), Some(k.id.as_str()), "{}", k.name);
            let libs = d.get("OSBundleLibraries").and_then(|v| v.as_dictionary()).unwrap();
            assert_eq!(libs.contains_key("com.apple.iokit.IONetworkingFamily"), k.net, "{}: \"net\"", k.name);
            assert!(!k.why.is_empty() || matches!(k.ship, Ship::Required | Ship::Always), "{}: no \"why\", and not in every installation", k.name);
        }
    }

    #[test]
    fn no_two_shipped_drivers_take_one_card() {
        let ship: Vec<_> = all().iter().filter(|k| k.ship == Ship::Always).map(|k| (&k.name, pci_matches(&k.name))).collect();
        for (i, (a, ids)) in ship.iter().enumerate() {
            for (b, other) in &ship[i + 1..] {
                let both = ids.iter().find_map(|x| other.iter().find(|y| (x.0 ^ y.0) & x.1 & y.1 == 0).map(|y| (x, y)));
                assert!(both.is_none(), "{a} and {b} both match a card: {both:08x?}");
            }
        }
    }

    /// Intel's BE200 and BE201: the driver has their ids, but leaves them alone without anxwifi7=1 (kext/AnathemaWiFi/test/host/test_bz.cpp),
    /// so the hardware check may not promise them.
    const WIFI7: [u16; 4] = [0x272b, 0x4d40, 0x7740, 0xa840];

    /// Intel's 7260, 3160, 7265, 8260 and 8265: off without anxwifi_7000=1 or anxwifi_8000=1 (gen1/IwlGen1.inc).
    const OLD_INTEL: [u16; 11] = [0x08b1, 0x08b2, 0x08b3, 0x08b4, 0x095a, 0x095b, 0x24f3, 0x24f4, 0x24f5, 0x24f6, 0x24fd];

    /// What the hardware check tells people about a wired card is what the installation does.
    #[test]
    fn the_hardware_check_knows_every_shipped_network_card() {
        for k in all().iter().filter(|k| k.net) {
            for (vendor, device) in pci_ids(&k.name) {
                let (status, detail) = crate::check::network(vendor, device);
                let named = detail.contains(&format!("({})", k.name));
                if k.ship == Ship::Always && vendor == 0x8086 && OLD_INTEL.contains(&device) {
                    assert!(named && status == "unsupported" && detail.contains("=1 is set"), "{vendor:04x}:{device:04x}: {status} {detail}");
                } else if k.ship == Ship::Always && vendor == 0x8086 && WIFI7.contains(&device) {
                    assert!(named && status == "unsupported" && !detail.contains(": new, "), "{vendor:04x}:{device:04x}: {status} {detail}");
                } else if k.ship == Ship::Always {
                    assert!(named && status != "unsupported", "{vendor:04x}:{device:04x} is {}'s, compat.json says {status}: {detail}", k.name);
                } else {
                    assert!(!named, "{vendor:04x}:{device:04x}: compat.json names {}, which no installation has", k.name);
                }
            }
        }
    }

    /// docs/hardware.md tells users what each driver has done. A driver missing there, or shown with a better state than
    /// kexts.json gives it, fails here. (Platform kexts and developer tools have no row on purpose.)
    #[test]
    fn the_hardware_page_has_every_driver_with_its_true_state() {
        const NO_ROW: [&str; 8] = [
            "AnathemaAMFI", "AnathemaSandbox", "AnathemaACPIPlatform", "AnathemaAccel", // the platform, not hardware users choose
            "AnathemaGbE", "AnathemaWiFi", // carried older variants of EM and AnxWiFi80211
            "AnathemaMetalNub", "AnathemaUSBConsole", // test routes and developer tools
        ];
        let page = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/hardware.md")).unwrap();
        let rows: Vec<Vec<&str>> = page.lines().filter(|l| l.starts_with('|')).map(|l| l.split('|').map(str::trim).collect()).collect();
        for k in all().iter().filter(|k| !NO_ROW.contains(&k.name.as_str())) {
            let mine: Vec<_> = rows.iter().filter(|r| r.contains(&k.name.as_str())).collect();
            assert!(!mine.is_empty(), "{} is not in a table of docs/hardware.md", k.name);
            // one driver can have several rows (Wi-Fi: one per maker): the best state belongs to one of them, the others may only be worse
            const CARD: &str = "Tried on a real card in a virtual machine";
            const MODEL: &str = "Tried on a model only";
            let (state, worse) = match (k.ship, k.tested.as_str()) {
                (Ship::No, _) => ("Not supported", ["Not supported"; 2]),
                (_, "pc") => ("Works on a real PC", [CARD, MODEL]),
                (_, "card") => (CARD, [MODEL; 2]),
                _ => (MODEL, [MODEL; 2]),
            };
            assert!(mine.iter().any(|r| r.contains(&state)), "docs/hardware.md: no row of {} says {state}, as kexts.json does", k.name);
            for r in mine {
                assert!(r.contains(&state) || worse.iter().any(|w| r.contains(w)), "docs/hardware.md shows {} as {:?}, kexts.json says {state}", k.name, r);
            }
        }
    }

    #[test]
    fn a_bundle_without_a_driver_or_with_an_unknown_one_is_refused() {
        let d = std::env::temp_dir().join(format!("anathema-kexts-{}", std::process::id()));
        let put = |n: &str| {
            fs::create_dir_all(d.join(n).join("Contents")).unwrap();
            fs::write(d.join(n).join("Contents/Info.plist"), "").unwrap();
        };
        for k in all().iter().filter(|k| matches!(k.ship, Ship::Required | Ship::Always)) {
            put(&k.folder());
        }
        for (kext, half) in [("NVClean", GPU_NVK), ("AnathemaHSW", GPU_HASVK), ("AnathemaRadeon", GPU_RADV)] {
            if linkable().any(|k| k.name == kext) {
                fs::write(d.join(half), "").unwrap();
            } else {
                fs::write(d.join(half), "").unwrap();
                assert!(check(&d).unwrap_err().to_string().contains(&format!("{kext} is not linked")));
                fs::remove_file(d.join(half)).unwrap();
            }
        }
        check(&d).unwrap();
        put("AnathemaNew.kext");
        assert!(check(&d).unwrap_err().to_string().contains("AnathemaNew.kext is not in"));
        assert!(all_listed(all(), &d).unwrap_err().to_string().contains("AnathemaNew.kext is not in"));
        fs::remove_dir_all(d.join("AnathemaNew.kext")).unwrap();
        put("AnathemaAXEN.kext");
        assert!(check(&d).unwrap_err().to_string().contains("AnathemaAXEN.kext is not linked"));
        all_listed(all(), &d).unwrap();
        fs::remove_dir_all(d.join("AnathemaAXEN.kext")).unwrap();
        fs::remove_dir_all(d.join("AnathemaIGC.kext")).unwrap();
        assert!(check(&d).unwrap_err().to_string().contains("AnathemaIGC.kext is missing"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_driver_counts_only_where_its_card_is() {
        let d = std::env::temp_dir().join(format!("anathema-untried-{}", std::process::id()));
        for k in ["AnathemaMSK", "AnathemaIX", "AnathemaEM", "AnathemaSD"] {
            fs::create_dir_all(d.join(format!("{k}.kext/Contents"))).unwrap();
            fs::copy(repo().join(k).join("Info.plist"), d.join(format!("{k}.kext/Contents/Info.plist"))).unwrap();
        }
        assert_eq!(untried_of(all().iter(), &d, Some(&[(0x8086, 0x15bc), (0x11ab, 0x4380)]), &[]), ["AnathemaMSK"]);
        assert!(untried_of(all().iter(), &d, Some(&[(0x8086, 0x15bc)]), &[0x020000]).is_empty(), "EM has run on a real card");
        assert_eq!(untried_of(all().iter(), &d, None, &[]), ["AnathemaIX", "AnathemaMSK", "AnathemaSD"], "an unknown PC");
        // a card reader is known by its class, whoever made it; Realtek's own ones (class ff00) by their ids
        assert_eq!(untried_of(all().iter(), &d, Some(&[(0x1217, 0x8621)]), &[0x080501]), ["AnathemaSD"]);
        assert_eq!(untried_of(all().iter(), &d, Some(&[(0x10ec, 0x525a)]), &[0xff0000]), ["AnathemaSD"]);
        assert!(untried_of(all().iter(), &d, Some(&[(0x1217, 0x8621)]), &[0x088000, 0x058000]).is_empty(), "other classes");
        fs::remove_dir_all(&d).unwrap();
    }

    /// NVClean asks for a display class AND NVIDIA: every PC with a graphics card counted as an NVIDIA one (2026-12-27).
    #[test]
    fn a_card_counts_by_class_and_vendor_together() {
        let d = std::env::temp_dir().join(format!("anathema-untried-gpu-{}", std::process::id()));
        fs::create_dir_all(d.join("NVClean.kext/Contents")).unwrap();
        let person = |class: &str| format!("<dict><key>IOPCIClassMatch</key><string>{class}</string><key>IOPCIMatch</key><string>0x000010de&amp;0x0000ffff</string></dict>");
        let text = format!(
            "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>IOKitPersonalities</key><dict><key>FB</key>{}<key>Render</key>{}</dict></dict></plist>",
            person("0x03000000&amp;0xff000000"),
            person("0x03020000&amp;0xffff0000")
        );
        fs::write(d.join("NVClean.kext/Contents/Info.plist"), text).unwrap();
        let on = |pci: &[(u16, u16)], classes: &[u32]| !untried_of(all().iter(), &d, Some(pci), classes).is_empty();
        assert!(on(&[(0x10de, 0x2d04), (0x10de, 0x22eb)], &[0x030000, 0x040300]), "NVIDIA");
        assert!(on(&[(0x8086, 0x3e92), (0x10de, 0x249d)], &[0x030000, 0x030200]), "a laptop with Intel and NVIDIA");
        assert!(!on(&[(0x8086, 0x3e92)], &[0x030000]), "Intel");
        assert!(!on(&[(0x1002, 0x73bf)], &[0x030000]), "AMD");
        assert!(!on(&[(0x1af4, 0x1050)], &[0x030000]), "virtio");
        assert!(!on(&[(0x1af4, 0x1050)], &[0x038000]), "virtio without VGA");
        assert!(!on(&[(0x10de, 0x22eb)], &[0x040300]), "only NVIDIA's sound");
        assert!(!on(&[], &[]), "no card");
        assert_eq!(untried_of(all().iter(), &d, None, &[]), ["NVClean"], "an unknown PC");
        fs::remove_dir_all(&d).unwrap();
    }

    /// A driver nobody has run on a real PC says so everywhere, and can be switched off.
    #[test]
    fn new_drivers_say_so_and_can_be_switched_off() {
        for k in all().iter().filter(|k| k.new && k.ship != Ship::No) {
            let d = repo().join(&k.name);
            let src: String = [d.clone(), d.join("src")]
                .iter()
                .filter_map(|d| fs::read_dir(d).ok())
                .flat_map(|d| d.map(|f| f.unwrap().path()))
                .filter(|f| f.extension().is_some_and(|e| e == "cpp" || e == "h"))
                .map(|f| fs::read_to_string(f).unwrap())
                .collect();
            let off = format!("anxOff(\"{}\")", k.id.rsplit('.').next().unwrap());
            assert!(src.contains(&off), "{} doesn't ask {off}", k.name);
            for (vendor, device) in pci_ids(&k.name) {
                let (_, says) = if k.net { crate::check::network(vendor, device) } else if k.name == "AnathemaSD" { crate::check::card_reader(0xff00, vendor, device) } else { crate::check::gpu(vendor, device) };
                assert!(says.contains(": new, ") || says.contains("is off here"), "{vendor:04x}:{device:04x}: compat.json doesn't say new");
            }
        }
    }

    /// The HD 4600's driver names four chips it leaves alone without anhsw=1, the Wi-Fi driver the old Intel cards and Wi-Fi 7: every such PC
    /// counted as one with a driver on trial (2026-12-29, found with the Radeon 860M).
    #[test]
    fn a_card_the_driver_leaves_alone_is_not_on_trial() {
        let d = std::env::temp_dir().join(format!("anathema-untried-off-{}", std::process::id()));
        for k in ["AnathemaHSW", "AnathemaBDW", "AnxWiFi80211", "AnathemaRadeon"] {
            fs::create_dir_all(d.join(format!("{k}.kext/Contents"))).unwrap();
            let from = [repo().join(k).join("Info.plist"), repo().join(k).join("src/kext/Info.plist")].into_iter().find(|p| p.is_file()).unwrap();
            fs::copy(from, d.join(format!("{k}.kext/Contents/Info.plist"))).unwrap();
        }
        let on = |pci: &[(u16, u16)]| untried_of(all().iter(), &d, Some(pci), &[0x030000, 0x028000]);
        assert_eq!(on(&[(0x8086, 0x0412)]), ["AnathemaHSW"], "the HD 4600 of desktops, on by itself");
        assert_eq!(on(&[(0x8086, 0x1626)]), ["AnathemaBDW"], "the HD 6000");
        assert!(on(&[(0x8086, 0x1616)]).is_empty(), "the HD 5500: no driver");
        assert_eq!(on(&[(0x8086, 0x2723)]), ["AnxWiFi80211"], "a Wi-Fi card the driver takes");
        for off in [0x0416, 0x041a, 0x0a16, 0x0d12, 0x095a, 0x24fd, 0x272b] {
            assert!(on(&[(0x8086, off)]).is_empty(), "{off:04x} is left alone, yet on trial");
        }
        assert_eq!(on(&[(0x8086, 0x0416), (0x8086, 0x2723)]), ["AnxWiFi80211"], "one card off, another taken");
        assert_eq!(on(&[(0x8086, 0x095a), (0x8086, 0x0412)]), ["AnathemaHSW"]);
        assert_eq!(on(&[(0x1002, 0x1638)]), ["AnathemaRadeon"]);
        assert!(on(&[(0x1002, 0x1114)]).is_empty(), "the Radeon 860M is left alone, yet on trial");
        assert!(on(&[(0x1002, 0x15e7)]).is_empty(), "Barcelo is left alone, yet on trial");
        assert_eq!(untried_of(all().iter(), &d, None, &[]), ["AnxWiFi80211", "AnathemaRadeon", "AnathemaHSW", "AnathemaBDW"], "an unknown PC");
        fs::remove_dir_all(&d).unwrap();
    }

    /// "off" in the list and "is off here" in compat.json are the same cards, for every driver on trial that names its cards one by one.
    #[test]
    fn the_cards_left_alone_are_those_the_hardware_check_calls_off() {
        for k in all().iter().filter(|k| k.on_trial() && k.ship != Ship::No) {
            for (id, _) in pci_matches(&k.name).into_iter().filter(|m| m.1 == u32::MAX) {
                let (vendor, device) = (id as u16, (id >> 16) as u16);
                let (_, says) = if k.net { crate::check::network(vendor, device) } else if k.name == "AnathemaSD" { crate::check::card_reader(0xff00, vendor, device) } else { crate::check::gpu(vendor, device) };
                assert_eq!(k.off.contains(&(vendor, device)), says.contains("is off here"), "{}: {vendor:04x}:{device:04x}: \"off\" in kexts.json, compat.json says: {says}", k.name);
            }
        }
    }

    /// AnathemaXe is in no installation, so the test above doesn't look at it: its Info.plist, this list, compat.json and docs/hardware.md name the same chips.
    #[test]
    fn the_chips_of_anathemaxe_are_the_same_everywhere() {
        let sorted = |mut v: Vec<u16>| { v.sort(); v };
        let xe = all().iter().find(|k| k.name == "AnathemaXe").unwrap();
        let off = sorted(xe.off.iter().filter(|c| c.0 == 0x8086).map(|c| c.1).collect());
        assert_eq!(off, sorted(pci_matches(&xe.name).into_iter().map(|m| (m.0 >> 16) as u16).collect()), "Info.plist");
        let compat: Value = serde_json::from_str(include_str!("../data/compat.json")).unwrap();
        let row = compat["gpu"].as_array().unwrap().iter().find(|r| r["detail"].as_str().unwrap().contains("(AnathemaXe)")).unwrap();
        assert_eq!(off, sorted(row["match"]["device"].as_array().unwrap().iter().map(|d| d.as_u64().unwrap() as u16).collect()), "compat.json");
        let page = include_str!("../../../docs/hardware.md").lines().find(|l| l.contains("| AnathemaXe |")).unwrap();
        for d in off {
            assert!(page.contains(&format!("{d:04x}")), "docs/hardware.md does not name 8086:{d:04x}");
        }
    }

    /// What 0.2.0 carries, decided by people: a merge that brings a driver along has to change this line too.
    #[test]
    fn what_this_version_ships() {
        let of = |s: Ship| all().iter().filter(|k| k.ship == s).map(|k| k.name.trim_start_matches("Anathema")).collect::<Vec<_>>();
        assert_eq!(of(Ship::Required), ["AMFI", "Sandbox", "ACPIPlatform", "Accel"]);
        assert_eq!(of(Ship::Always), ["DriveGuard", "VMD", "RAID", "USB1", "USB2", "USBMap", "EM", "IGC", "RE", "RGE", "ALC", "BGE", "AQ", "IX", "MSK", "VMX", "RNDIS", "HDA", "SD", "FB", "PS2", "I2CHID", "AMDGPIO", "AnxWiFi80211", "NVClean", "Radeon", "HSW", "BDW", "Platform", "IntelSpeed", "PVSCSI"]);
        assert_eq!(of(Ship::Carried), ["GbE", "WiFi", "BTFirmware"]);
        // in the repository and built, in no installation
        assert_eq!(of(Ship::No), ["AXEN", "USBTrackpad", "MetalNub", "Xe", "CPPC", "USBConsole"]);
    }

    /// The Radeon driver takes the screen by itself, so it is offered to the one chip it has been seen to work on and to no other card of AMD's:
    /// macOS asks a driver only about the ids in its Info.plist.
    #[test]
    fn the_radeon_driver_is_only_for_the_chip_it_ran_on() {
        let off = &all().iter().find(|k| k.name == "AnathemaRadeon").unwrap().off;
        assert_eq!(pci_ids("AnathemaRadeon").into_iter().filter(|id| !off.contains(id)).collect::<Vec<_>>(), [(0x1002, 0x1638)]);
        let desk = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/m27/kext/shared/radeon_desk.h")).unwrap();
        assert!(desk.contains("return (vendor == 0x1002 && device == 0x1638) || (radeonBarcelo(vendor, device) && radeonBarceloAsked());"), "the driver itself takes the screen of other chips too");
        assert!(crate::check::gpu(0x1002, 0x15e7).1.contains("only with the boot argument radeonbarcelo=1"));
        let p = plist_of("AnathemaRadeon");
        for q in p.as_dictionary().unwrap()["IOKitPersonalities"].as_dictionary().unwrap().values().map(|q| q.as_dictionary().unwrap()) {
            assert!(q.contains_key("IOPCIMatch") && !q.contains_key("IOPCIClassMatch") && !q.contains_key("IONameMatch"), "{q:?}");
        }
        assert!(linkable().any(|k| k.name == "AnathemaRadeon"), "not in the collection");
        assert!(crate::check::gpu(0x1002, 0x1638).1.contains("AnathemaRadeon"));
        for other in [0x1636, 0x164c, 0x1681, 0x150e, 0x73bf] {
            assert!(!crate::check::gpu(0x1002, other).1.contains("AnathemaRadeon"), "{other:04x}");
        }
    }

    /// Intel's 4th generation: the driver knows more chips than it draws the desktop on by itself, which is the one it ran on.
    #[test]
    fn the_haswell_driver_is_on_by_itself_for_the_chip_it_ran_on_only() {
        assert!(linkable().any(|k| k.name == "AnathemaHSW"), "not in the collection");
        assert!(pci_ids("AnathemaHSW").contains(&(0x8086, 0x0412)));
        let desk = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/m27/kext/shared/intel_desk.h")).unwrap();
        assert!(desk.contains("return device == 0x0412 || intelBroadwell(device);") && desk.contains("intelBroadwell(uint16_t device) { return device == 0x1626; }"), "the driver is on by itself for other chips too");
        assert!(crate::check::gpu(0x8086, 0x0412).1.contains("please report"));
        for (_, other) in pci_ids("AnathemaHSW").into_iter().filter(|&(_, d)| d != 0x0412) {
            assert!(crate::check::gpu(0x8086, other).1.contains("is off here"), "{other:04x}");
        }
    }

    /// Broadwell: one chip, the HD 6000 that ran it in a real MacBook Air. No other is even asked for (HD 5500, 5300, 5600, Iris 6100, the servers').
    #[test]
    fn the_broadwell_driver_is_only_for_the_hd_6000() {
        assert_eq!(pci_ids("AnathemaBDW").into_iter().collect::<Vec<_>>(), [(0x8086, 0x1626)]);
        assert!(crate::check::gpu(0x8086, 0x1626).1.contains("AnathemaBDW"));
        for other in (0x1600..0x1640).filter(|d| *d != 0x1626) {
            assert!(!crate::check::gpu(0x8086, other).1.contains("Anathema"), "{other:04x}");
        }
    }

    /// The hardware check doesn't promise a driver that isn't there, and nobody is asked for its firmware.
    #[test]
    fn a_left_out_driver_is_not_mentioned() {
        for k in all().iter().filter(|k| k.ship == Ship::No) {
            for id in pci_matches(&k.name).into_iter().filter(|m| m.1 == u32::MAX).map(|m| m.0) {
                let (v, d) = (id as u16, (id >> 16) as u16);
                for (_, says) in [crate::check::network(v, d), crate::check::gpu(v, d), crate::check::wifi(v, d)] {
                    assert!(!says.contains(&k.name), "{v:04x}:{d:04x}: {says}");
                }
            }
        }
        if !linkable().any(|k| k.name == "AnxWiFi80211" || k.name == "AnathemaWiFi") {
            assert_eq!(crate::check::wifi(0x8086, 0x2723), ("unsupported".to_string(), "no Wi-Fi".to_string()));
        }
    }

    /// tools/release/check-kexts.py reads the files beside a kext from the list, the core from payload.rs.
    #[test]
    fn the_list_names_the_same_vulkan_halves() {
        let v: serde_json::Value = serde_json::from_str(LIST).unwrap();
        let beside: Vec<_> = v["kexts"].as_array().unwrap().iter().filter(|e| !e["beside"].is_null()).map(|e| (e["kext"].as_str().unwrap(), e["beside"].clone())).collect();
        let want = [("NVClean", GPU_NVK), ("AnathemaRadeon", GPU_RADV), ("AnathemaHSW", GPU_HASVK), ("AnathemaBDW", GPU_HASVK)].map(|(k, half)| (k, serde_json::json!([half])));
        assert_eq!(beside, want);
    }

    #[test]
    fn a_graphics_driver_needs_its_vulkan_half() {
        vulkan_half("NVClean", GPU_NVK, crate::payload::has_nvk);
        vulkan_half("AnathemaHSW", GPU_HASVK, crate::payload::has_hasvk);
        vulkan_half("AnathemaBDW", GPU_HASVK, crate::payload::has_hasvk);
        vulkan_half("AnathemaRadeon", GPU_RADV, crate::payload::has_radv);
    }

    fn vulkan_half(kext: &str, half: &str, goes_in: fn(&Path) -> bool) {
        let d = std::env::temp_dir().join(format!("anathema-kexts-{kext}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let list = |ship: &str| parse(&format!(r#"{{"kexts": [{{"kext": "{kext}", "id": "x", "ship": "{ship}", "why": "-"}}]}}"#)).unwrap();
        fs::create_dir_all(&d).unwrap();
        check_against(&list("no"), &d).unwrap();
        check_against(&list("carried"), &d).unwrap();
        fs::create_dir_all(d.join(format!("{kext}.kext/Contents"))).unwrap();
        fs::write(d.join(format!("{kext}.kext/Contents/Info.plist")), "").unwrap();
        for ship in ["always", "carried"] {
            assert!(check_against(&list(ship), &d).unwrap_err().to_string().contains(half), "{ship}");
        }
        fs::write(d.join(half), "").unwrap();
        for ship in ["always", "carried"] {
            check_against(&list(ship), &d).unwrap();
        }
        // and it goes into a system exactly when the collection has the kext
        let ships = matches!(all().iter().find(|k| k.name == kext).unwrap().ship, Ship::Always | Ship::Carried);
        assert_eq!(goes_in(&d), ships);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn two_drivers_for_the_same_cards_are_refused() {
        assert!(no_rivals(&BTreeSet::from(["AnathemaEM", "AnathemaGbE"])).is_err());
        no_rivals(&BTreeSet::from(["AnathemaEM", "AnathemaIGC"])).unwrap();
    }
}
