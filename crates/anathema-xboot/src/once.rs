//! The test loader (`--features once`): started once through a boot entry of its own, it asks the firmware to come back
//! to it after that start, writes what happened to one file, `\anathema\test-report.txt`, and restarts into whatever
//! the PC starts by itself. Nothing of the installation is replaced, and no other start is touched.
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

/// The file path in a device path (`HD(..)/\EFI\Anathema\test.efi`), as UTF-16 bytes without the closing zero.
pub fn file_of(path: &[u8]) -> Option<Vec<u8>> {
    let (mut at, mut file) = (0, Vec::new());
    while let Some(&[kind, sub, a, b]) = path.get(at..at + 4) {
        let len = u16::from_le_bytes([a, b]) as usize;
        let data = path.get(at + 4..at + len)?;
        if (kind, sub) == (4, 4) {
            file.extend(data.chunks_exact(2).take_while(|c| *c != [0, 0]).flatten());
        }
        at += len.max(4);
    }
    (!file.is_empty()).then_some(file)
}

/// Whether a boot entry starts this very file. The start menu's entry must never be asked for again in our name: it
/// would count as the person's own choice.
pub fn starts(option: &[u8], own_file: &[u8]) -> bool {
    let lower = |b: &[u8]| -> Vec<u16> { b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).map(|c| if (0x41..=0x5a).contains(&c) { c + 32 } else { c }).collect() };
    let parsed = || {
        let len = u16::from_le_bytes([*option.get(4)?, *option.get(5)?]) as usize;
        let name = option.get(6..)?.chunks_exact(2).position(|c| c == [0, 0])? * 2 + 2;
        file_of(option.get(6 + name..6 + name + len)?)
    };
    parsed().is_some_and(|f| lower(&f) == lower(own_file))
}

/// One display controller, network card or drive controller: where, what, and whether it may write to memory by itself
/// (the firmware's drivers have to stop that before the kernel starts).
pub fn device_line(out: &mut String, bus: u8, dev: u8, func: u8, cfg: &[u8]) {
    let r16 = |o: usize| cfg.get(o..o + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let kind = match cfg.get(11) {
        Some(1) => "drive",
        Some(2) => "network",
        Some(3) => "display",
        _ => return,
    };
    let command = r16(4);
    let _ = writeln!(out, "  {kind} {bus:02x}:{dev:02x}.{func}: {:04x}:{:04x} command {command:#06x}{}", r16(0), r16(2), if command & 4 != 0 { " (writes to memory)" } else { "" });
}

/// The newest whole journal among the three files, for the report.
pub fn newest<'a>(files: [&'a [u8]; 3]) -> &'a [u8] {
    files.into_iter().filter_map(|f| Some((crate::early::sequence(f)?, f))).max_by_key(|(n, _)| *n).map_or(&[], |(_, f)| f)
}

/// The file for us: how the loader went, then how the kernel went.
pub fn report(build: &str, collected: bool, journal: &[u8], boot_log: &[u8], run: Option<&str>, kernel_log: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Anathema test report, loader {build}");
    let _ = writeln!(out, "came back by itself after the test start: {}", if collected { "yes" } else { "no" });
    let _ = writeln!(out, "\n# Steps of the loader (the last line is the last step reached)\n{}", String::from_utf8_lossy(journal).trim_end());
    let _ = writeln!(out, "\n# boot.log of the test start\n{}", String::from_utf8_lossy(boot_log).trim_end());
    let _ = writeln!(out, "\n{}", run.unwrap_or("# No log of the kernel was left in memory: the PC was switched off in between, or its restart cleared the memory, or the kernel never started."));
    let _ = writeln!(out, "\n# The kernel's whole log\n{}", kernel_log.trim_end());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(file: &str) -> Vec<u8> {
        let mut name: Vec<u8> = file.encode_utf16().flat_map(u16::to_le_bytes).collect();
        name.extend([0, 0]);
        let mut p = alloc::vec![4, 1, 42, 0];
        p.extend([7; 38]);
        p.extend([4, 4]);
        p.extend((name.len() as u16 + 4).to_le_bytes());
        p.extend(name);
        p.extend([0x7f, 0xff, 4, 0]);
        p
    }
    fn option(label: &str, file: &str, extra: &[u8]) -> Vec<u8> {
        let p = path(file);
        let mut o = alloc::vec![1, 0, 0, 0];
        o.extend((p.len() as u16).to_le_bytes());
        o.extend(label.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        o.extend(p);
        o.extend(extra);
        o
    }

    #[test]
    fn only_the_entry_of_this_file_is_asked_for_again() {
        // the loaded image's own path has no HD node, just the file
        let own = file_of(&path("\\EFI\\Anathema\\test1.efi")[42..]).unwrap();
        assert!(starts(&option("Anathema test", "\\EFI\\ANATHEMA\\test1.efi", b"WINDOWS\0"), &own));
        assert!(!starts(&option("Anathema", "\\EFI\\Anathema\\menu.efi", &[]), &own));
        assert!(!starts(&option("Anathema", "\\EFI\\Anathema\\test1.efi.old", &[]), &own));
        for cut in 0..option("A", "\\x", &[]).len() - 5 {
            assert!(!starts(&option("A", "\\x", &[])[..cut], &own), "{cut}");
        }
        assert_eq!(file_of(&[4, 4, 0, 0]), None);
    }

    #[test]
    fn devices_that_can_write_to_memory_are_named() {
        let mut cfg = alloc::vec![0u8; 256];
        cfg[..6].copy_from_slice(&[0xec, 0x10, 0x25, 0x81, 7, 4]);
        cfg[11] = 2;
        let mut out = String::new();
        device_line(&mut out, 5, 0, 0, &cfg);
        cfg[4] = 3;
        cfg[11] = 3;
        device_line(&mut out, 6, 0, 0, &cfg);
        cfg[11] = 6;
        device_line(&mut out, 0, 1, 0, &cfg);
        assert_eq!(out, "  network 05:00.0: 10ec:8125 command 0x0407 (writes to memory)\n  display 06:00.0: 10ec:8125 command 0x0403\n");
    }

    #[test]
    fn the_report_has_the_last_step_and_says_when_the_memory_was_cleared() {
        let mut files = [Vec::new(), Vec::new(), Vec::new()];
        let mut j = crate::early::Journal::new([&[], &[], &[]]);
        for step in ["ESP open", "reading kernel"] {
            assert!(j.checkpoint(format_args!("{step}"), |i, b| { files[i] = b.to_vec(); true }));
        }
        let r = report("0.1.2 test 1", true, newest([&files[0], &files[1], &files[2]]), b"boot", None, "");
        assert!(r.contains("ESP open\nreading kernel\ncrc32") && r.contains("cleared the memory") && r.contains("came back by itself after the test start: yes"), "{r}");
    }
}
