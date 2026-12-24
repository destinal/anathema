//! The one list of our kexts, data/kexts.json: `kc` links from it, `anathema-core assets` checks a bundle against it
//! before an installer image is made of it, and the tests below hold it against tools/m27/kext and compat.json. Before
//! it, six finished network drivers and the laptop input drivers were in the repository and in no installer, and only
//! users noticed.

use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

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
    /// why it is not in every installation
    pub why: String,
    /// pc, card or model: the best thing it has run on
    pub tested: String,
}

impl Kext {
    pub fn folder(&self) -> String {
        format!("{}.kext", self.name)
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
        Ok(Kext { id: s(e, "id"), ship, net: e["net"] == true, new: e["new"] == true, why: s(e, "why"), tested: s(e, "tested"), name })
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

/// The kexts in the assets that no collection gets, and why: said aloud, a kext used to be ignored without a word.
pub fn left_out(assets: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for e in fs::read_dir(assets).with_context(|| assets.display().to_string())? {
        let n = e?.file_name().to_string_lossy().into_owned();
        let Some(name) = n.strip_suffix(".kext") else { continue };
        match all().iter().find(|k| k.name == name) {
            None => out.push(format!("{n} is not in crates/anathema-core/data/kexts.json")),
            Some(k) if k.ship == Ship::No => out.push(format!("{n} is not linked: {}", k.why)),
            Some(_) => {}
        }
    }
    out.sort();
    Ok(out)
}

/// The cards a kext in the assets matches by PCI id, (vendor, device).
fn cards(assets: &Path, k: &Kext) -> Vec<(u16, u16)> {
    let Ok(p) = plist::Value::from_file(assets.join(k.folder()).join("Contents/Info.plist")) else { return Vec::new() };
    let people = p.as_dictionary().and_then(|d| d.get("IOKitPersonalities")).and_then(|v| v.as_dictionary());
    let keys = |q: &plist::Dictionary| ["IOPCIMatch", "IOPCIPrimaryMatch"].iter().filter_map(|m| q.get(*m)?.as_string().map(str::to_string)).collect::<Vec<_>>();
    people
        .into_iter()
        .flat_map(|d| d.values())
        .filter_map(|q| q.as_dictionary())
        .flat_map(keys)
        .flat_map(|m| m.split_whitespace().filter_map(|i| u32::from_str_radix(i.trim_start_matches("0x"), 16).ok()).collect::<Vec<_>>())
        .map(|i| (i as u16, (i >> 16) as u16))
        .collect()
}

/// The new drivers that will start on this PC, whose cards are `pci`; on a PC nobody could ask (None) that is all of
/// them. Only cards count: a USB adapter that stops the start can be pulled out.
pub fn untried(assets: &Path, pci: Option<&[(u16, u16)]>) -> Vec<&'static str> {
    let here = |k: &Kext| cards(assets, k).iter().any(|c| pci.is_none_or(|p| p.contains(c)));
    linkable().filter(|k| k.new && has(assets, &k.name) && here(k)).map(|k| k.name.as_str()).collect()
}

/// `assets --assets DIR`: may an installer image be made with these? For the scripts that package one.
pub fn check(assets: &Path) -> Result<()> {
    let mut bad: Vec<String> = all()
        .iter()
        .filter(|k| matches!(k.ship, Ship::Required | Ship::Always) && !has(assets, &k.name))
        .map(|k| format!("{} is missing", k.folder()))
        .collect();
    bad.extend(left_out(assets)?);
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

    /// Every (vendor, device) a kext's personalities name one by one.
    fn pci_ids(name: &str) -> BTreeSet<(u16, u16)> {
        let p = plist_of(name);
        let mut out = BTreeSet::new();
        for q in p.as_dictionary().unwrap().get("IOKitPersonalities").and_then(|v| v.as_dictionary()).into_iter().flat_map(|d| d.values()) {
            for key in ["IOPCIMatch", "IOPCIPrimaryMatch"] {
                for m in q.as_dictionary().and_then(|d| d.get(key)).and_then(|v| v.as_string()).unwrap_or_default().split_whitespace() {
                    assert!(!m.contains('&'), "{name}: {m}: this test reads whole ids only");
                    let id = u32::from_str_radix(m.trim_start_matches("0x"), 16).unwrap();
                    out.insert((id as u16, (id >> 16) as u16));
                }
            }
        }
        out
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
            assert_eq!(k.why.is_empty(), matches!(k.ship, Ship::Required | Ship::Always), "{}: \"why\" belongs to a kext that isn't in every installation", k.name);
        }
    }

    #[test]
    fn no_two_shipped_drivers_take_one_card() {
        let ship: Vec<_> = all().iter().filter(|k| k.ship == Ship::Always).map(|k| (&k.name, pci_ids(&k.name))).collect();
        for (i, (a, ids)) in ship.iter().enumerate() {
            for (b, other) in &ship[i + 1..] {
                let both: Vec<_> = ids.intersection(other).collect();
                assert!(both.is_empty(), "{a} and {b} both match {both:04x?}");
            }
        }
    }

    /// What the hardware check tells people about a wired card is what the installation does.
    #[test]
    fn the_hardware_check_knows_every_shipped_network_card() {
        for k in all().iter().filter(|k| k.net) {
            for (vendor, device) in pci_ids(&k.name) {
                let (status, detail) = crate::check::network(vendor, device);
                let named = detail.contains(&format!("({})", k.name));
                if k.ship == Ship::Always {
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
        const NO_ROW: [&str; 7] = [
            "AnathemaAMFI", "AnathemaACPIPlatform", "AnathemaAccel", // the platform, not hardware users choose
            "AnathemaGbE", "AnathemaWiFi", // carried older variants of EM and AnxWiFi80211
            "AnathemaMetalNub", "AnathemaUSBConsole", // test routes and developer tools
        ];
        let page = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/hardware.md")).unwrap();
        let rows: Vec<Vec<&str>> = page.lines().filter(|l| l.starts_with('|')).map(|l| l.split('|').map(str::trim).collect()).collect();
        for k in all().iter().filter(|k| !NO_ROW.contains(&k.name.as_str())) {
            let mine: Vec<_> = rows.iter().filter(|r| r.contains(&k.name.as_str())).collect();
            assert!(!mine.is_empty(), "{} is not in a table of docs/hardware.md", k.name);
            let state = match (k.ship, k.tested.as_str()) {
                (Ship::No, _) => "Not supported",
                (_, "pc") => "Works on a real PC",
                _ => "Tried on a model only",
            };
            for r in mine {
                assert!(r.contains(&state), "docs/hardware.md shows {} as {:?}, kexts.json says {state}", k.name, r);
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
        check(&d).unwrap();
        put("AnathemaNew.kext");
        assert!(check(&d).unwrap_err().to_string().contains("AnathemaNew.kext is not in"));
        fs::remove_dir_all(d.join("AnathemaNew.kext")).unwrap();
        put("AnathemaPlatform.kext");
        assert!(check(&d).unwrap_err().to_string().contains("AnathemaPlatform.kext is not linked"));
        fs::remove_dir_all(d.join("AnathemaPlatform.kext")).unwrap();
        fs::remove_dir_all(d.join("AnathemaIGC.kext")).unwrap();
        assert!(check(&d).unwrap_err().to_string().contains("AnathemaIGC.kext is missing"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_driver_counts_only_where_its_card_is() {
        let d = std::env::temp_dir().join(format!("anathema-untried-{}", std::process::id()));
        for k in ["AnathemaMSK", "AnathemaIX", "AnathemaEM"] {
            fs::create_dir_all(d.join(format!("{k}.kext/Contents"))).unwrap();
            fs::copy(repo().join(k).join("Info.plist"), d.join(format!("{k}.kext/Contents/Info.plist"))).unwrap();
        }
        assert_eq!(untried(&d, Some(&[(0x8086, 0x15bc), (0x11ab, 0x4380)])), ["AnathemaMSK"]);
        assert!(untried(&d, Some(&[(0x8086, 0x15bc)])).is_empty(), "EM has run on a real card");
        assert_eq!(untried(&d, None), ["AnathemaIX", "AnathemaMSK"], "an unknown PC");
        fs::remove_dir_all(&d).unwrap();
    }

    /// A driver nobody has run on a real PC says so everywhere, and can be switched off.
    #[test]
    fn new_drivers_say_so_and_can_be_switched_off() {
        for k in all().iter().filter(|k| k.new) {
            assert_eq!(k.ship, Ship::Always, "{}: \"new\" is for drivers people get", k.name);
            let d = repo().join(&k.name);
            let src: String = [d.clone(), d.join("src")]
                .iter()
                .filter_map(|d| fs::read_dir(d).ok())
                .flat_map(|d| d.map(|f| f.unwrap().path()))
                .filter(|f| f.extension().is_some_and(|e| e == "cpp"))
                .map(|f| fs::read_to_string(f).unwrap())
                .collect();
            let off = format!("anxOff(\"{}\")", k.id.rsplit('.').next().unwrap());
            assert!(src.contains(&off), "{} doesn't ask {off}", k.name);
            for (vendor, device) in pci_ids(&k.name) {
                assert!(crate::check::network(vendor, device).1.contains(": new, "), "{vendor:04x}:{device:04x}: compat.json doesn't say new");
            }
        }
    }

    #[test]
    fn two_drivers_for_the_same_cards_are_refused() {
        assert!(no_rivals(&BTreeSet::from(["AnathemaEM", "AnathemaGbE"])).is_err());
        no_rivals(&BTreeSet::from(["AnathemaEM", "AnathemaIGC"])).unwrap();
    }
}
