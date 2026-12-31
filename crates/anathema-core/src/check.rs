//! `check`: what this PC has, judged by data/compat.json (docs/hardware.md as data). Nothing here identifies the
//! machine's owner: no serial numbers, MAC addresses or user names are read.

use crate::{ev, firmware, kexts};
use anyhow::{Context, Result};
use serde_json::{json, Value};

const COMPAT: &str = include_str!("../data/compat.json");

#[derive(Debug, Default)]
pub struct Pci {
    pub class: u32,
    pub vendor: u16,
    pub device: u16,
    pub name: String,
    /// the PCI domain; Linux puts what is behind an Intel VMD in one from 0x10000 up
    pub domain: u32,
    /// NVMe drives an Intel AHCI/RAID controller hides behind itself (Linux's `remapped_nvme`)
    pub remapped: u32,
}

#[derive(Debug, Default)]
pub struct Hardware {
    pub cpu_vendor: String,
    pub cpu_family: u32,
    pub cpu_model: u32,
    pub cpu_name: String,
    /// None = not known. A Haswell Pentium or Celeron has the model number of a Core i7 and no AVX
    pub cpu_avx: Option<bool>,
    pub ram: u64,
    /// None = not known (not asked of this OS)
    pub uefi: Option<bool>,
    pub secure_boot: Option<bool>,
    pub pci: Vec<Pci>,
    /// has a keyboard and a touchpad of its own
    pub laptop: bool,
}

/// The SMBIOS chassis types of computers with a built-in keyboard: portable, laptop, notebook, sub notebook, convertible,
/// detachable (DSP0134, 7.4.1).
fn is_laptop(chassis: u32) -> bool {
    matches!(chassis & 0x7f, 8 | 9 | 10 | 14 | 31 | 32)
}

/// Whether the processor has AVX, asked of the processor itself: Linux takes the flag out of /proc/cpuinfo of a Core i7
/// too when it was told to work around the Gather flaw without new microcode, and macOS would start on that one.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn avx() -> Option<bool> {
    #[cfg(target_arch = "x86_64")]
    return Some(avx_in(std::arch::x86_64::__cpuid(1).ecx));
    #[cfg(not(target_arch = "x86_64"))]
    None
}

/// AVX in ecx of cpuid leaf 1.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
fn avx_in(leaf1_ecx: u32) -> bool {
    leaf1_ecx >> 28 & 1 == 1
}

fn item(id: &str, name: &str, status: &str, detail: &str) {
    ev::emit(json!({"event": "check", "item": id, "name": name, "status": status, "detail": detail}));
}

/// The first rule of `kind` whose fields all match; unknown otherwise.
fn names_a_left_out_driver(detail: &str) -> bool {
    kexts::all().iter().any(|k| k.ship == kexts::Ship::No && detail.contains(&format!("({})", k.name)))
}

fn judge(rules: &Value, kind: &str, facts: &Value) -> (String, String) {
    for r in rules[kind].as_array().into_iter().flatten() {
        // a driver this version doesn't have is not promised: the next row that fits speaks
        if r["detail"].as_str().is_some_and(names_a_left_out_driver) {
            continue;
        }
        let matches = r["match"].as_object().is_some_and(|m| {
            m.iter().all(|(k, want)| match want.as_array() {
                // ranges of cards, written as in firmware.json
                Some(any) if k == "pci" => {
                    let id = |k: &str| facts[k].as_u64().unwrap_or(0) as u16;
                    any.iter().filter_map(Value::as_str).any(|r| firmware::takes(r, id("vendor"), id("device")))
                }
                Some(any) => any.contains(&facts[k]),
                None => &facts[k] == want,
            })
        });
        if matches {
            return (r["status"].as_str().unwrap_or("unknown").into(), r["detail"].as_str().unwrap_or_default().into());
        }
    }
    ("unknown".into(), "not tried yet".into())
}

/// The verdict on a wired network controller.
#[cfg(test)]
pub fn network(vendor: u16, device: u16) -> (String, String) {
    judge(&serde_json::from_str(COMPAT).unwrap(), "network", &json!({"class": 0x200, "vendor": vendor, "device": device}))
}

/// The verdict on a Wi-Fi card.
#[cfg(test)]
pub fn wifi(vendor: u16, device: u16) -> (String, String) {
    judge(&serde_json::from_str(COMPAT).unwrap(), "network", &json!({"class": 0x280, "vendor": vendor, "device": device}))
}

/// The verdict on a graphics card.
#[cfg(test)]
pub fn gpu(vendor: u16, device: u16) -> (String, String) {
    judge(&serde_json::from_str(COMPAT).unwrap(), "gpu", &json!({"class": 0x300, "vendor": vendor, "device": device}))
}

/// The verdict on an SD card reader.
#[cfg(test)]
pub fn card_reader(class: u32, vendor: u16, device: u16) -> (String, String) {
    judge(&serde_json::from_str(COMPAT).unwrap(), "card_reader", &json!({"class": class, "vendor": vendor, "device": device}))
}

/// The class (class, subclass, interface) of every PCI function of the PC this runs on, for drivers that go by it.
pub fn pci_classes() -> Vec<u32> {
    probe().map(|h| h.pci.iter().map(|p| p.class).collect()).unwrap_or_default()
}

/// (vendor, device) of every PCI function of the PC this runs on, None where this system can't be asked. Every PC has
/// some: an empty list is a list that could not be read.
pub fn pci() -> Option<Vec<(u16, u16)>> {
    Some(probe().ok()?.pci.iter().map(|p| (p.vendor, p.device)).collect()).filter(|p: &Vec<_>| !p.is_empty())
}

/// Intel chipset xHCIs the loader routes every USB port to (anathema-xboot xhci.rs): the older controllers next to one
/// have nothing on them.
const ROUTED_XHCI: [u16; 5] = [0x1e31, 0x8c31, 0x9c31, 0x8cb1, 0x9cb1];

/// The rows of the check for a PC's PCI functions: (kind, function, status, detail).
fn judged<'a>(rules: &Value, pci: &'a [Pci], laptop: bool) -> Vec<(&'static str, &'a Pci, String, String)> {
    let xhci = pci.iter().any(|p| p.class == 0x0C0330);
    let routed = pci.iter().any(|p| p.class == 0x0C0330 && p.vendor == 0x8086 && ROUTED_XHCI.contains(&p.device));
    // What is behind a VMD is judged by the VMD's row: its own NVMe row would call a drive usable that only our driver
    // lets macOS see.
    let vmd = pci.iter().any(|p| p.vendor == 0x8086 && p.class >> 8 == 0x0104);
    pci.iter()
        .filter(|p| !(vmd && p.domain >= 0x10000))
        .filter_map(|p| {
            let kind = match p.class >> 8 {
                0x0101 | 0x0104 | 0x0106 | 0x0107 | 0x0108 => "storage",
                0x0100 if p.vendor == 0x15ad && p.device == 0x07c0 => "storage", // PVSCSI is a SAS card in VMware, a plain SCSI one in QEMU
                0x0200 | 0x0280 => "network",
                0x0300 | 0x0302 | 0x0380 => "gpu",
                0x0401 | 0x0403 => "audio",
                // AMD's audio coprocessor: a desktop's processor has one too, with no microphone behind it
                0x0480 if laptop && p.vendor == 0x1022 && p.device == 0x15e2 => "audio",
                0x0805 => "card_reader",
                0xFF00 if p.vendor == 0x10ec && p.device >> 8 == 0x52 => "card_reader", // Realtek's own readers have no class
                _ if p.vendor == 0x1180 && matches!(p.device, 0xe822 | 0xe823) => "card_reader", // Ricoh's come with other classes too
                // USB4 and device controllers have no row: USB devices don't go through them
                0x0C03 => match p.class & 0xFF {
                    0x30 => "usb",
                    0x00 | 0x10 | 0x20 if !(routed && p.vendor == 0x8086) => "usb",
                    _ => return None,
                },
                _ => return None,
            };
            let facts = json!({"class": p.class >> 8, "progif": p.class & 0xFF, "vendor": p.vendor, "device": p.device, "xhci": xhci, "remapped": p.remapped > 0});
            let (s, d) = judge(rules, kind, &facts);
            Some((kind, p, s, d))
        })
        .collect()
}

/// (vendor, product, a Bluetooth controller) of every USB device of the PC this runs on; empty where nobody can tell.
#[cfg(target_os = "linux")]
pub fn usb() -> Vec<(u16, u16, bool)> {
    usb_in(std::path::Path::new("/sys/bus/usb/devices"))
}

#[cfg(not(target_os = "linux"))]
pub fn usb() -> Vec<(u16, u16, bool)> {
    Vec::new()
}

/// The class is the device's own or, where that says "see the interfaces", its first interface's (N-N.N:1.0).
#[cfg(any(target_os = "linux", test))]
fn usb_in(devices: &std::path::Path) -> Vec<(u16, u16, bool)> {
    use std::fs;
    let mut all = Vec::new();
    for e in fs::read_dir(devices).into_iter().flatten().flatten() {
        let hex = |f: String| fs::read_to_string(e.path().join(f)).ok().and_then(|s| u16::from_str_radix(s.trim(), 16).ok());
        let (Some(v), Some(p)) = (hex("idVendor".into()), hex("idProduct".into())) else { continue };
        let first = format!("{}:1.0/", e.file_name().to_string_lossy());
        let class = |at: &str, k: &str| ["Class", "SubClass", "Protocol"].map(|n| hex(format!("{at}{k}{n}")));
        let bluetooth = [Some(0xe0), Some(1), Some(1)];
        all.push((v, p, class("", "bDevice") == bluetooth || class(&first, "bInterface") == bluetooth));
    }
    all.sort();
    all
}

pub fn run() -> Result<()> {
    let hw = probe()?;
    let rules: Value = serde_json::from_str(COMPAT).context("compat.json")?;
    let (s, d) = judge(&rules, "cpu", &json!({"vendor": hw.cpu_vendor, "family": hw.cpu_family, "model": hw.cpu_model, "avx": hw.cpu_avx}));
    item("cpu", &hw.cpu_name, &s, &d);
    let gib = hw.ram as f64 / (1u64 << 30) as f64;
    let (s, d) = if gib < 7.0 { ("partial", "less than 8 GB: macOS 27 will be slow") } else { ("supported", "") };
    item("ram", &format!("{gib:.1} GB"), if hw.ram == 0 { "unknown" } else { s }, d);
    match hw.uefi {
        Some(true) => item("firmware", "UEFI", "supported", ""),
        Some(false) => item("firmware", "legacy BIOS", "unsupported", "boot in UEFI mode and turn CSM off"),
        None => item("firmware", "firmware", "unknown", "must be UEFI"),
    }
    match hw.secure_boot {
        Some(false) => item("secure-boot", "Secure Boot off", "supported", ""),
        Some(true) => item("secure-boot", "Secure Boot on", "partial", "If Windows uses BitLocker, save its recovery key first. Then turn Secure Boot off in the firmware setup"),
        None => item("secure-boot", "Secure Boot", "unknown", "If Windows uses BitLocker, save its recovery key first. Secure Boot must be off"),
    }
    for (kind, p, s, d) in judged(&rules, &hw.pci, hw.laptop) {
        let name = if p.name.is_empty() { format!("{:04x}:{:04x}", p.vendor, p.device) } else { format!("{} [{:04x}:{:04x}]", p.name, p.vendor, p.device) };
        item(kind, &name, &s, &d);
    }
    if hw.laptop {
        let (s, d) = judge(&rules, "input", &json!({"laptop": true}));
        item("input", "This laptop's keyboard and touchpad", &s, &d);
    }
    for t in rules["not_working"].as_array().into_iter().flatten() {
        ev::emit(json!({"event": "limitation", "text": t}));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn probe() -> Result<Hardware> {
    use std::fs;
    let mut hw = Hardware::default();
    let cpu = fs::read_to_string("/proc/cpuinfo").context("reading /proc/cpuinfo")?;
    let field = |k: &str| cpu.lines().find(|l| l.split(':').next().map(str::trim) == Some(k)).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string()).unwrap_or_default();
    hw.cpu_vendor = field("vendor_id");
    hw.cpu_family = field("cpu family").parse().unwrap_or(0);
    hw.cpu_model = field("model").parse().unwrap_or(0);
    hw.cpu_name = field("model name");
    hw.cpu_avx = avx();
    let mem = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    hw.ram = mem.lines().find_map(|l| l.strip_prefix("MemTotal:")).and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) * 1024;
    let uefi = std::path::Path::new("/sys/firmware/efi").exists();
    hw.uefi = Some(uefi);
    // the variable is 4 attribute bytes and one value byte
    hw.secure_boot = if uefi {
        fs::read("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c").ok().and_then(|v| v.get(4).map(|&b| b == 1))
    } else {
        Some(false)
    };
    for e in fs::read_dir("/sys/bus/pci/devices").into_iter().flatten().flatten() {
        let hex = |f: &str| fs::read_to_string(e.path().join(f)).ok().and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()).unwrap_or(0);
        let domain = e.file_name().to_str().and_then(|n| u32::from_str_radix(n.split(':').next()?, 16).ok()).unwrap_or(0);
        let remapped = fs::read_to_string(e.path().join("remapped_nvme")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        hw.pci.push(Pci { class: hex("class"), vendor: hex("vendor") as u16, device: hex("device") as u16, name: String::new(), domain, remapped });
    }
    hw.laptop = fs::read_to_string("/sys/class/dmi/id/chassis_type").ok().and_then(|t| t.trim().parse().ok()).is_some_and(is_laptop);
    hw.pci.sort_by_key(|p| (p.class, p.vendor, p.device));
    Ok(hw)
}

#[cfg(not(target_os = "linux"))]
fn probe() -> Result<Hardware> {
    anyhow::bail!("checking hardware is not supported on this system")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the kernel shows an adapter of the Bluetooth class, one that names it in its interface only, and a card reader.
    #[test]
    fn usb_devices_are_told_apart_by_their_class() {
        let d = std::env::temp_dir().join(format!("anathema-usb-{}", std::process::id()));
        let put = |dir: &str, files: &[(&str, &str)]| {
            std::fs::create_dir_all(d.join(dir)).unwrap();
            for (f, v) in files {
                std::fs::write(d.join(dir).join(f), format!("{v}\n")).unwrap();
            }
        };
        let id = |v, p, c, s, q| [("idVendor", v), ("idProduct", p), ("bDeviceClass", c), ("bDeviceSubClass", s), ("bDeviceProtocol", q)];
        put("1-4", &id("2357", "0604", "e0", "01", "01"));
        put("1-7", &id("0bda", "b85b", "ef", "02", "01"));
        put("1-7/1-7:1.0", &[("bInterfaceClass", "e0"), ("bInterfaceSubClass", "01"), ("bInterfaceProtocol", "01")]);
        put("1-9", &id("0bda", "0129", "ff", "ff", "ff"));
        put("1-4:1.0", &[("bInterfaceClass", "e0")]);
        let all = usb_in(&d);
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(all, [(0x0bda, 0x0129, false), (0x0bda, 0xb85b, true), (0x2357, 0x0604, true)]);
    }

    fn cpu(vendor: &str, family: u32, model: u32) -> String {
        let rules: Value = serde_json::from_str(COMPAT).unwrap();
        judge(&rules, "cpu", &json!({"vendor": vendor, "family": family, "model": model})).0
    }

    /// The models the macOS kernel maps to a processor family (cpuid_set_cpufamily; thweep's list from the 26B131
    /// kernel, hub #355). Any other Intel model panics with "Unsupported CPU" before the console exists, so an install
    /// on it finishes and then starts nothing: the check has to say so before a drive is erased.
    const KERNEL_KNOWS: [u32; 27] = [
        0x17, 0x1a, 0x1e, 0x1f, 0x2e, 0x25, 0x2c, 0x2f, 0x2a, 0x2d, 0x3a, 0x3e, 0x3c, 0x3f, 0x45, 0x46, 0x3d, 0x47, 0x4e, 0x55, 0x5e, 0x7d, 0x7e, 0x9f, 0x8e,
        0x9e, 0xa5,
    ];

    #[test]
    fn an_intel_processor_the_kernel_knows_is_not_refused() {
        assert_eq!(cpu("GenuineIntel", 6, 0x3c), "supported"); // Haswell, the Dell
        assert_eq!(cpu("GenuineIntel", 6, 0xa5), "supported"); // Comet Lake: `-cpu host` on the test box
        assert_eq!(cpu("GenuineIntel", 6, 0x2a), "unknown"); // Sandy Bridge: known to the kernel, never tried
        for m in KERNEL_KNOWS {
            assert_ne!(cpu("GenuineIntel", 6, m), "unsupported", "model {m:#x}");
        }
    }

    #[test]
    fn an_intel_processor_the_kernel_does_not_know_is_refused() {
        // Alder Lake, Raptor Lake (0xba is the HP laptop of hub #1448), Tiger Lake, Rocket Lake, Comet Lake U, and
        // Broadwell-E and -DE, which used to be listed as supported without being in the kernel's list
        for m in [0x97u32, 0x9a, 0xb7, 0xba, 0xbf, 0x8c, 0x8d, 0xa7, 0xa6, 0x4f, 0x56] {
            assert_eq!(cpu("GenuineIntel", 6, m), "unsupported", "model {m:#x}");
        }
        // every model outside the list, whatever comes later
        for m in (0u32..=0xff).filter(|m| !KERNEL_KNOWS.contains(m)) {
            assert_eq!(cpu("GenuineIntel", 6, m), "unsupported", "model {m:#x}");
        }
        assert_eq!(cpu("GenuineIntel", 15, 6), "unsupported"); // not family 6 at all
    }

    #[test]
    fn amd_and_emulated_processors_are_judged() {
        assert_eq!(cpu("AuthenticAMD", 25, 0x50), "partial"); // Ryzen 5 5500
        assert_eq!(cpu("AuthenticAMD", 23, 0x31), "partial"); // EPYC-Rome, as QEMU shows it
        assert_eq!(cpu("AuthenticAMD", 21, 2), "unknown"); // FX-8350: started in QEMU only
        assert_eq!(cpu("AuthenticAMD", 22, 0x30), "unknown"); // Puma has AVX, nobody tried
        assert_eq!(cpu("AuthenticAMD", 15, 107), "unsupported"); // QEMU's default qemu64: no AVX
        assert_eq!(cpu("AuthenticAMD", 16, 10), "unsupported"); // Phenom II X6
        assert_eq!(cpu("GenuineIntel", 6, 60), "supported"); // QEMU's Haswell-noTSX, the machine our macOS test VMs use
    }

    /// 26C62 with the 0.2.0 loader on software processors (QEMU TCG, 2026-12-30): a Haswell and a Skylake without AVX
    /// panic with "initproc failed to start", an illegal instruction in launchd, and the PC starts over and over. A Sandy
    /// Bridge without AVX and a low-power Denverton reach a shell, so they are not refused.
    #[test]
    fn a_pentium_without_avx_is_refused_and_only_where_macos_really_stops() {
        let rules: Value = serde_json::from_str(COMPAT).unwrap();
        let cpu = |model: u32, avx: Option<bool>| judge(&rules, "cpu", &json!({"vendor": "GenuineIntel", "family": 6, "model": model, "avx": avx}));
        // leaf 1 ecx of QEMU's Haswell-noTSX, with and without the bit
        assert!(avx_in(0xfffa_3203) && !avx_in(0xeffa_3203));
        for model in [60, 94, 158, 165] {
            let (s, d) = cpu(model, Some(false)); // Celeron G1820, Pentium G4400, G5400, G6400
            // the installer knows by these words that it must not go on
            assert!(s == "unsupported" && d.contains("Pentium or Celeron without AVX"), "{model}: {s} {d}");
            assert_eq!(cpu(model, Some(true)).0, "supported", "{model}: the Core i7 of the same model");
            assert_eq!(cpu(model, None).0, "supported", "{model}: not known, so the model speaks");
        }
        for model in [42, 58, 37, 0x5f, 0x4c] {
            assert!(!cpu(model, Some(false)).1.contains("without AVX"), "{model}");
        }
    }

    #[test]
    fn a_laptop_is_told_about_its_keyboard() {
        assert!(is_laptop(10) && is_laptop(9) && is_laptop(31) && is_laptop(0x80 | 10)); // the top bit is the lock
        assert!(!is_laptop(3) && !is_laptop(13) && !is_laptop(1) && !is_laptop(35)); // desktop, all in one, other (QEMU), mini PC
        let rules: Value = serde_json::from_str(COMPAT).unwrap();
        let (s, d) = judge(&rules, "input", &json!({"laptop": true}));
        assert_eq!(s, "partial");
        assert!(d.starts_with("should work, not tried on every laptop"));
    }

    /// Who is asked for NVIDIA's firmware is told that the driver is there, and nobody else.
    #[test]
    fn the_check_and_the_firmware_agree_on_nvidia() {
        let (compat, fw): (Value, Value) = (serde_json::from_str(COMPAT).unwrap(), serde_json::from_str(include_str!("../data/firmware.json")).unwrap());
        let on: Vec<&Value> = fw["cards"].as_array().unwrap().iter().filter(|c| c["on"] == true && c["kexts"][0] == "NVClean").flat_map(|c| c["pci"].as_array().unwrap()).collect();
        let said: Vec<&Value> = compat["gpu"].as_array().unwrap().iter().filter(|r| r["detail"].as_str().unwrap().contains("(NVClean)")).flat_map(|r| r["match"]["pci"].as_array().unwrap()).collect();
        assert_eq!(on, said);
        let here = kexts::linkable().any(|k| k.name == "NVClean");
        for (device, driver) in [(0x2488, here), (0x25a2, here), (0x2d04, here), (0x2206, false), (0x1f82, false), (0x1c82, false)] {
            assert_eq!(gpu(0x10de, device).1.contains("(NVClean)"), driver, "{device:04x}");
        }
    }

    #[test]
    fn a_card_reader_is_judged_by_class_or_as_realteks() {
        let here = kexts::linkable().any(|k| k.name == "AnathemaSD");
        for (class, vendor, device, driven) in [(0x805, 0x1217, 0x8621, true), (0xff00, 0x10ec, 0x522a, true), (0x880, 0x1180, 0xe823, true), (0xff00, 0x10ec, 0x5260, false)] {
            let (status, detail) = card_reader(class, vendor, device);
            assert_eq!((status == "partial", detail.contains("(AnathemaSD): new, ")), (driven && here, driven && here), "{vendor:04x}:{device:04x} {status} {detail}");
        }
    }

    #[test]
    fn compat_judges_the_optiplex() {
        let rules: Value = serde_json::from_str(COMPAT).unwrap();
        let cpu = judge(&rules, "cpu", &json!({"vendor": "GenuineIntel", "family": 6, "model": 60}));
        assert_eq!(cpu.0, "supported");
        let nic = judge(&rules, "network", &json!({"class": 0x200, "vendor": 0x8086, "device": 0x153a}));
        assert_eq!(nic.0, "partial");
        let re = judge(&rules, "network", &json!({"class": 0x200, "vendor": 0x10ec, "device": 0x8168}));
        assert_eq!(re.0, "partial");
        let bcm = judge(&rules, "network", &json!({"class": 0x200, "vendor": 0x14e4, "device": 0x1682}));
        assert_eq!(bcm.0, if kexts::linkable().any(|k| k.name == "AnathemaBGE") { "partial" } else { "unsupported" });
        let other = judge(&rules, "network", &json!({"class": 0x200, "vendor": 0x14e4, "device": 0x1657}));
        assert_eq!(other.0, "unsupported");
        // Realtek Wi-Fi: the RTL8852AE, the RTL8852CE and five older chips have a driver; the sisters of the first two are named as not there yet
        let wifi = |d: u32| judge(&rules, "network", &json!({"class": 0x280, "vendor": 0x10ec, "device": d}));
        for ours in [0x8852, 0xa85a, 0xc852, 0xb821, 0xc821, 0xb822, 0xc822, 0xc82f, 0xd723, 0xb723] {
            assert_eq!(wifi(ours).0, "partial", "{ours:x}");
        }
        for sister in [0xb852, 0xb851, 0x8922] {
            let (status, detail) = wifi(sister);
            assert!(status == "unsupported" && detail.contains("only the RTL8852AE and RTL8852CE have one"), "{sister:x}: {detail}");
        }
        // Atheros: the AR9300 family, QCA6174 and QCA9377; an older AR9285 has none
        let ath = |d: u32| judge(&rules, "network", &json!({"class": 0x280, "vendor": 0x168c, "device": d})).0;
        assert!([0x30, 0x32, 0x33, 0x34, 0x36, 0x37, 0x3e, 0x41, 0x42].iter().all(|d| ath(*d) == "partial"));
        assert_eq!(ath(0x2b), "unsupported");
        // an older table said "no sound" while the driver was in every installation
        let sound = judge(&rules, "audio", &json!({"class": 0x403, "progif": 0, "vendor": 0x8086, "device": 0xa348}));
        assert_eq!(sound.0, "partial");
        // VMware's screen: SVGA II has a driver, no other id of theirs
        let vmware = |d: u32| judge(&rules, "gpu", &json!({"class": 0x300, "vendor": 0x15ad, "device": d}));
        assert!(vmware(0x405).0 == "partial" && vmware(0x405).1.contains("AnathemaFB"));
        assert!(!vmware(0x406).1.contains("AnathemaFB"));
        let sata = judge(&rules, "storage", &json!({"class": 0x104, "vendor": 0x8086, "device": 0x2822}));
        assert_eq!(sata.0, "supported");
    }

    /// The page's answer against what the installation has: a driver that goes in or out without compat.json
    /// following it fails here.
    #[test]
    fn the_check_says_what_the_installed_drivers_do() {
        let rules: Value = serde_json::from_str(COMPAT).unwrap();
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/m27/kext");
        // AnathemaHDA matches every HD Audio function and then leaves the graphics cards' HDMI ones alone (NVIDIA's unless
        // anahda_gpu=1), but not the mainboard's of AMD FX boards, which has a graphics vendor's number
        let hda = std::fs::read_to_string(repo.join("AnathemaHDA/AnathemaHDA.cpp")).unwrap();
        assert!(hda.contains(r#"if ((v == 0x10de && !(PE_parse_boot_argn("anahda_gpu", &gpu, sizeof(gpu)) && gpu)) ||"#) && hda.contains("(v == 0x1002 && cand->configRead32(kIOPCIConfigVendorID) != kSBx00)) {") && hda.contains("kSBx00 = 0x43831002;"), "AnathemaHDA's skip list changed: change this test and compat.json");
        // (class, vendor:device of a PC that has it) -> the installed driver: one of our kexts, or "Apple"
        let functions: &[(u32, u16, u16, Option<&str>)] = &[
            (0x040300, 0x8086, 0xa348, Some("AnathemaHDA")),
            (0x040300, 0x1022, 0x15e3, Some("AnathemaHDA")),
            (0x040380, 0x8086, 0x9d70, Some("AnathemaHDA")),
            (0x040300, 0x10de, 0x228b, None),
            (0x040300, 0x1002, 0xab38, None),
            (0x040300, 0x1002, 0x4383, Some("AnathemaHDA")),
            (0x040300, 0x1002, 0x437b, None),
            (0x040100, 0x8086, 0x51ca, Some("AnathemaHDA")),
            (0x040100, 0x8086, 0x9dc8, None),
            (0x010601, 0x8086, 0x8c02, Some("Apple")),
            (0x010802, 0x144d, 0xa808, Some("Apple")),
            (0x010400, 0x8086, 0x2822, Some("Apple")),
            (0x010400, 0x1022, 0x7917, None),
            (0x010185, 0x8086, 0x1c00, None),
            (0x010700, 0x1000, 0x0072, None),
            (0x010700, 0x15ad, 0x07c0, Some("AnathemaPVSCSI")),
            (0x010000, 0x15ad, 0x07c0, Some("AnathemaPVSCSI")),
            (0x0c0330, 0x8086, 0xa36d, Some("Apple")),
            (0x0c0320, 0x8086, 0x1c26, Some("AnathemaUSB2")),
            (0x0c0310, 0x1002, 0x4397, Some("AnathemaUSB1")),
            (0x0c0300, 0x8086, 0x2934, Some("AnathemaUSB1")),
            (0x020000, 0x8086, 0x153a, Some("AnathemaEM")),
            (0x020000, 0x8086, 0x15f3, Some("AnathemaIGC")),
            (0x020000, 0x10ec, 0x8168, Some("AnathemaRE")),
            (0x020000, 0x10ec, 0x8125, Some("AnathemaRGE")),
            (0x028000, 0x8086, 0x2723, Some("AnxWiFi80211")),
            (0x028000, 0x8086, 0x0887, Some("AnxWiFi80211")),
            (0x028000, 0x10ec, 0xc822, Some("AnxWiFi80211")),
            (0x028000, 0x10ec, 0x8852, Some("AnxWiFi80211")),
            (0x028000, 0x14c3, 0x7922, Some("AnxWiFi80211")),
            (0x028000, 0x168c, 0x003e, Some("AnxWiFi80211")),
            (0x028000, 0x10ec, 0xb852, None),
            (0x028000, 0x8086, 0x272b, None),
            (0x020000, 0x15ad, 0x07b0, Some("AnathemaVMX")),
            (0x020000, 0x14e4, 0x1682, Some("AnathemaBGE")),
            (0x010400, 0x8086, 0x9a0b, Some("AnathemaVMD")),
            (0x080501, 0x8086, 0x5aca, Some("AnathemaSD")),
            (0xff0000, 0x10ec, 0x522a, Some("AnathemaSD")),
            (0xff0000, 0x10ec, 0x5261, None),
            (0x020000, 0x14e4, 0x1657, None),
        ];
        for &(class, vendor, device, driver) in functions {
            // a driver the list leaves out of installations is no driver
            let kext = driver.filter(|d| *d != "Apple").map(|d| kexts::all().iter().find(|k| k.name == d).unwrap());
            let here = driver.is_some() && kext.is_none_or(|k| kexts::linkable().any(|l| l.name == k.name));
            let pci = [Pci { class, vendor, device, ..Default::default() }];
            let (_, _, status, detail) = judged(&rules, &pci, false).pop().unwrap_or_else(|| panic!("no row for {class:06x} {vendor:04x}:{device:04x}"));
            let works = matches!(status.as_str(), "supported" | "partial");
            // "we don't know" for hardware nothing drives is as wrong as "works"
            assert!(works == here && (here || status == "unsupported"), "{class:06x} {vendor:04x}:{device:04x}: the page says {status} ({detail}), the driver: {driver:?}, installed: {here}");
            if let (Some(k), "supported") = (kext, status.as_str()) {
                assert_eq!(k.tested, "pc", "{} is called supported and has not run on a PC", k.name);
            }
        }
    }

    /// PCs as Linux lists them: a drive macOS can't see is never called usable, and AMD's audio coprocessor has its row.
    #[test]
    fn hidden_drives_and_amd_audio_are_said() {
        let rules: Value = serde_json::from_str(COMPAT).unwrap();
        let f = |class, vendor, device| Pci { class, vendor, device, ..Default::default() };
        let rows = |rules: &Value, pci: &[Pci]| judged(rules, pci, true).into_iter().filter(|r| matches!(r.0, "storage" | "audio")).map(|(_, p, s, d)| (p.device, s, d)).collect::<Vec<_>>();
        // an 11th generation laptop with VMD on: Linux shows the NVMe in VMD's own domain
        let vmd = [f(0x010400, 0x8086, 0x9a0b), Pci { domain: 0x10000, ..f(0x010802, 0x144d, 0xa809) }];
        let r = rows(&rules, &vmd);
        assert!(r.len() == 1 && r[0].0 == 0x9a0b && r[0].1 == "partial" && r[0].2.contains(": new, "), "{r:?}");
        // a version without the driver (what names_a_left_out_driver does to the row)
        let mut without = rules.clone();
        without["storage"].as_array_mut().unwrap().retain(|r| !r["detail"].as_str().unwrap().contains("(AnathemaVMD)"));
        let r = rows(&without, &vmd);
        assert!(r.len() == 1 && r[0].1 == "unsupported" && r[0].2.starts_with("RAID mode"), "{r:?}");
        // an NVMe outside the VMD keeps its row
        assert_eq!(rows(&rules, &[f(0x010400, 0x8086, 0x9a0b), f(0x010802, 0x144d, 0xa808)]).len(), 2);
        // Intel RST that swallows the NVMe: nothing but the RAID controller is listed
        for (class, device) in [(0x010400, 0x2822), (0x010400, 0x282a), (0x010601, 0xa352)] {
            let r = rows(&rules, &[Pci { remapped: 1, ..f(class, 0x8086, device) }]);
            assert!(r[0].1 == "unsupported" && r[0].2.starts_with("NVMe drive hidden"), "{device:04x} {r:?}");
        }
        assert_eq!(rows(&rules, &[f(0x010400, 0x8086, 0x2822)])[0].1, "supported");
        // AMD RAID mode: the drives show up as AMD's RAID functions; a card of another maker has no BIOS switch to AHCI
        for device in [0x7917, 0x43bd, 0xb000] {
            let r = rows(&rules, &[f(0x010400, 0x1022, device)]);
            assert!(r[0].1 == "unsupported" && r[0].2.starts_with("RAID mode"), "{device:04x} {r:?}");
        }
        assert!(rows(&rules, &[f(0x010400, 0x1000, 0x005d)])[0].2.starts_with("RAID card"));
        // an AMD laptop: HD Audio for the speakers, the coprocessor beside it for the microphones
        let r = rows(&rules, &[f(0x040300, 0x1022, 0x15e3), f(0x048000, 0x1022, 0x15e2)]);
        assert!(r.len() == 2 && r[0].1 == "partial" && r[1].1 == "unsupported" && r[1].2.starts_with("AMD audio coprocessor"), "{r:?}");
        // a desktop with the same coprocessor has no built-in microphone to lose
        assert!(judged(&rules, &[f(0x048000, 0x1022, 0x15e2)], false).is_empty());
    }

    #[test]
    fn old_usb_controllers_are_judged_by_what_else_the_pc_has() {
        let rules: Value = serde_json::from_str(COMPAT).unwrap();
        let usb = |class, device| Pci { class, vendor: 0x8086, device, ..Default::default() };
        let of = |pci: &[Pci]| judged(&rules, pci, false).into_iter().map(|(_, p, s, _)| (p.class, s)).collect::<Vec<_>>();
        // Haswell: the loader routes the ports away from EHCI
        assert_eq!(of(&[usb(0x0c0320, 0x8c26), usb(0x0c0330, 0x8c31)]), [(0x0c0330, "supported".to_string())]);
        // another xHCI beside EHCI: those ports are AnathemaUSB2's
        assert_eq!(of(&[usb(0x0c0320, 0x1c26), usb(0x0c0330, 0xa36d)])[0].1, "partial");
        assert_eq!(of(&[usb(0x0c0320, 0x1c26)])[0].1, "partial");
        assert_eq!(of(&[usb(0x0c0300, 0x2934), usb(0x0c0320, 0x293a)]), [(0x0c0300, "partial".to_string()), (0x0c0320, "partial".to_string())]);
        assert_eq!(of(&[usb(0x0c0340, 0x9a1b)]), []);
        // a version without the USB 1.1 driver: beside USB 3 other sockets do, without it a keyboard is dead
        let mut without = rules.clone();
        without["usb"].as_array_mut().unwrap().retain(|r| !r["detail"].as_str().unwrap().contains("(AnathemaUSB1)"));
        let of = |pci: &[Pci]| judged(&without, pci, false).into_iter().map(|(_, p, s, _)| (p.class, s)).collect::<Vec<_>>();
        assert_eq!(of(&[usb(0x0c0300, 0x2934), usb(0x0c0330, 0xa36d)])[0].1, "partial");
        assert_eq!(of(&[usb(0x0c0300, 0x2934), usb(0x0c0320, 0x293a)])[0].1, "unsupported");
    }

    /// The Mac apps carry a processor table of their own. macOS starts every processor, so it must not say otherwise
    #[test]
    fn the_apps_table_does_not_call_a_processor_single_core() {
        let apps: Value = serde_json::from_str(include_str!("../../../installers/macos/Sources/AnathemaKit/Resources/compat.json")).unwrap();
        for rule in apps["cpu"].as_array().unwrap() {
            let says = format!("{} {}", rule["note"], rule["detail"]).to_lowercase();
            assert!(!["one core", "single cpu", "smp is not working"].iter().any(|w| says.contains(w)), "{says}");
        }
    }
}
