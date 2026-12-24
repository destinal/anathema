//! The one list of our kexts, data/kexts.json: `kc` links from it, `anathema-core assets` checks a bundle against it
//! before an installer image is made of it, and the tests below hold it against tools/m27/kext and compat.json. Before
//! it, six finished network drivers and the laptop input drivers were in the repository and in no installer, and only
//! users noticed.

use crate::payload::GPU_NVK;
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
    /// why it is not in every installation
    pub why: String,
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
        Ok(Kext { id: s(e, "id"), ship, net: e["net"] == true, why: s(e, "why"), name })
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

fn has(assets: &Path, k: &Kext) -> bool {
    assets.join(k.folder()).join("Contents/Info.plist").is_file()
}

/// Whether the collection made from these assets has the kext.
pub fn linked(assets: &Path, name: &str) -> bool {
    linkable().any(|k| k.name == name && has(assets, k))
}

/// The kexts in the assets that no collection gets, and why: said aloud, a kext used to be ignored without a word.
pub fn left_out(list: &[Kext], assets: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for e in fs::read_dir(assets).with_context(|| assets.display().to_string())? {
        let n = e?.file_name().to_string_lossy().into_owned();
        let Some(name) = n.strip_suffix(".kext") else { continue };
        match list.iter().find(|k| k.name == name) {
            None => out.push(format!("{n} is not in crates/anathema-core/data/kexts.json")),
            Some(k) if k.ship == Ship::No => out.push(format!("{n} is not linked: {}", k.why)),
            Some(_) => {}
        }
    }
    out.sort();
    Ok(out)
}

/// `assets --assets DIR`: may an installer image be made with these? For the scripts that package one.
pub fn check(assets: &Path) -> Result<()> {
    check_against(all(), assets)
}

fn check_against(list: &[Kext], assets: &Path) -> Result<()> {
    let mut bad: Vec<String> = list
        .iter()
        .filter(|k| matches!(k.ship, Ship::Required | Ship::Always) && !has(assets, k))
        .map(|k| format!("{} is missing", k.folder()))
        .collect();
    bad.extend(left_out(list, assets)?);
    // NVClean without its Vulkan driver: a card that is driven and draws nothing, and only its owner would notice
    if list.iter().any(|k| k.name == "NVClean" && (k.ship == Ship::Always || k.ship == Ship::Carried && has(assets, k))) && !assets.join(GPU_NVK).is_file() {
        bad.push(format!("{GPU_NVK} is missing, NVClean's Vulkan driver (tools/m27/kext/NVClean/tools/nvk/build.sh)"));
    }
    ensure!(bad.is_empty(), "the bundle's kexts are not those of data/kexts.json:\n  {}", bad.join("\n  "));
    Ok(())
}

/// Two drivers for one card: which of them macOS starts would be left to chance.
pub fn no_rivals(have: &BTreeSet<&str>) -> Result<()> {
    for (a, b) in [("AnathemaEM", "AnathemaGbE")] {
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
    fn nvclean_needs_its_vulkan_driver() {
        let d = std::env::temp_dir().join(format!("anathema-kexts-nvk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let list = |ship: &str| parse(&format!(r#"{{"kexts": [{{"kext": "NVClean", "id": "x", "ship": "{ship}", "why": "-"}}]}}"#)).unwrap();
        fs::create_dir_all(&d).unwrap();
        check_against(&list("no"), &d).unwrap();
        check_against(&list("carried"), &d).unwrap();
        fs::create_dir_all(d.join("NVClean.kext/Contents")).unwrap();
        fs::write(d.join("NVClean.kext/Contents/Info.plist"), "").unwrap();
        for ship in ["always", "carried"] {
            assert!(check_against(&list(ship), &d).unwrap_err().to_string().contains(GPU_NVK), "{ship}");
        }
        fs::write(d.join(GPU_NVK), "").unwrap();
        for ship in ["always", "carried"] {
            check_against(&list(ship), &d).unwrap();
        }
        // and NVK goes into a system exactly when the collection has the kext
        let ships = matches!(all().iter().find(|k| k.name == "NVClean").unwrap().ship, Ship::Always | Ship::Carried);
        assert_eq!(crate::payload::has_nvk(&d), ships);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn two_drivers_for_the_same_cards_are_refused() {
        assert!(no_rivals(&BTreeSet::from(["AnathemaEM", "AnathemaGbE"])).is_err());
        no_rivals(&BTreeSet::from(["AnathemaEM", "AnathemaIGC"])).unwrap();
    }
}
