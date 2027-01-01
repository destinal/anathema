//! What a Mac's own firmware is told before macOS starts. A PC's firmware is asked and told nothing.
use alloc::vec::Vec;

/// Apple's firmware, by the vendor in the system table
pub fn is_apple(vendor: &str) -> bool {
    vendor.trim().starts_with("Apple")
}

/// Is the firmware told that macOS starts (apple_set_os.rs)? The words are for the log; none on a PC, which has no such call.
/// `pci` gives (device << 16 | vendor, class code << 8 | revision) of every PCI function the firmware lists.
///
/// The call keeps the Intel chip of a Mac with two graphics chips switched on, and a T2 Mac needs it to leave the boot
/// services. On others it does harm: a MacBook Air answers by moving its keyboard and trackpad from USB to SPI, where
/// macOS 27 has no driver for them. rEFInd's manual warns of the same ("keyboards and mice are known to sometimes stop
/// functioning", configfile.html, spoof_osx_version). So a Mac with neither a T2 nor a chip of AMD or NVIDIA goes without.
/// One such chip is enough: the Intel one beside it may be missing from the list exactly because the call was not made yet.
///
/// What that rests on, none of it tried by us: MacBook Pros with two chips lose the Intel one without the call, from Haswell
/// (11,3) on (0xbb/apple_set_os.efi's README; the t2linux guide on hybrid graphics, which says that Macs with only an Intel chip
/// don't need it). Linux makes the call by model name, on those with two chips only; Haiku on every Mac; rEFInd never unless asked.
/// Two cases the rule may get wrong: older Macs with two chips are told without needing it, and so is a Mac with one chip and an
/// AMD or NVIDIA card on Thunderbolt, if the firmware lists the card. If the built-in keyboard is dead there: `anxsetos=0`.
/// `anxsetos=1` and `anxsetos=0` in the boot arguments decide instead, the last one counts.
pub fn announce_macos(apple: bool, args: &str, pci: impl FnOnce() -> Vec<(u32, u32)>) -> (bool, Option<&'static str>) {
    // the T2's four functions: bridge, secure enclave, audio, drive
    const T2: [u16; 4] = [0x1801, 0x1802, 0x1803, 0x2005];
    const AMD_NVIDIA: [u16; 2] = [0x1002, 0x10de];
    match args.split_whitespace().rev().find_map(|a| a.strip_prefix("anxsetos=").filter(|v| matches!(*v, "0" | "1"))) {
        Some("1") => return (true, Some("told that macOS starts, anxsetos=1 is set")),
        Some(_) => return (false, Some("not told that macOS starts, anxsetos=0 is set")),
        None if !apple => return (true, None),
        None => {}
    }
    let mut pci = pci();
    pci.retain(|&(id, _)| id != 0 && id != u32::MAX);
    let (yes, why) = if pci.is_empty() {
        (true, "told that macOS starts, no pci function could be read")
    } else if pci.iter().any(|&(id, _)| id as u16 == 0x106b && T2.contains(&((id >> 16) as u16))) {
        (true, "told that macOS starts, it has a T2")
    } else if pci.iter().any(|&(id, class)| class >> 24 == 3 && AMD_NVIDIA.contains(&(id as u16))) {
        (true, "told that macOS starts, it has a graphics chip of AMD or NVIDIA")
    } else {
        (false, "not told that macOS starts, no T2 and no graphics chip but Intel's")
    };
    (yes, Some(why))
}
