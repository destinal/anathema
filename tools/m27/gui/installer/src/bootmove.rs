//! Moving our loader off the removable path on a drive that is already installed ("Put my other system first"), and
//! back again. Only two files of ours on our own boot partition and the firmware's variables are touched.
//!
//! The order of the steps is chosen so that a power cut between any two leaves at least what started before:
//! first the second copy of the loader, then the entry for it, and only when the firmware has kept that entry does the
//! copy at the removable path go. The way back is the same the other way round.

use crate::efi;
use std::fs;
use std::io::Write;
use std::path::Path;

const FALLBACK: &str = "EFI/BOOT/BOOTX64.EFI";
/// the loader beside the start menu, where the updater looks for it
const OWN: &str = "EFI/Anathema/BOOTX64.EFI";
const MENU: &str = "EFI/Anathema/menu.efi";
const SETTINGS: &str = "anathema/start.cfg";
/// A file of this name beside a program, holding "Disabled", keeps OpenCore from listing or starting it by itself
/// (measured with OpenCore 1.0.8 in the firmware simulator).
pub const HIDE_FROM_OPENCORE: &str = ".contentVisibility";
/// The boot order as it was before the first move, kept on our boot partition for the way back.
const SAVED: &str = "anathema/boot-order-before.txt";

/// Our boot partition, as a load option names it.
#[derive(Clone, Copy, Debug)]
pub struct Esp {
    pub number: u32,
    pub first_lba: u64,
    pub sectors: u64,
    pub unique: [u8; 16],
    /// what its entry is called: `efi::EARLIER` for one that stayed beside a newer installation
    pub label: &'static str,
}

impl Esp {
    pub fn option(&self, path: &str) -> Vec<u8> {
        efi::load_option(self.label, self.number, self.first_lba, self.sectors, self.unique, path)
    }
}

/// `start.cfg`, as the start menu reads it.
pub fn settings(other: &efi::Loader, name: &str, macos_first: bool) -> String {
    let part: String = other.unique.iter().map(|b| format!("{b:02x}")).collect();
    let name: String = name.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).take(80).collect();
    // the menu draws ASCII only, and refuses settings with no name in them
    let name = if name.trim().is_empty() { "the other system".to_string() } else { name };
    // an entry can name its file without the first backslash; the menu takes that for a damaged file
    format!("default={}\nname={name}\npart={part}\npath=\\{}\n", if macos_first { "macos" } else { "other" }, other.path.trim_start_matches('\\'))
}

/// Whether our start menu is what the PC starts with: when the person chose macOS, and always when the other system is a
/// macOS of ours, as both are then chosen there (`macos_first` only says which one the menu goes to by itself).
pub fn menu_first(other: &str, macos_first: bool) -> bool {
    macos_first || crate::model::is_macos_of_ours(other)
}

/// The start menu says who it is.
pub fn is_menu(bytes: &[u8]) -> bool {
    bytes.windows(19).any(|w| w == b"anathema-start-menu")
}

/// What the start menu looks for to tell whether the drives it asks about are still there.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KnownBy {
    /// their partitions
    pub seen: Vec<[u8; 16]>,
    /// how large those are (in bytes) that show no partition: one that could not be read shows nothing else
    pub sizes: Vec<u64>,
}

/// `start.cfg` where the menu has nothing of another drive to start: it asks at every start, or counts down to macOS.
/// `known`: how the menu finds the drives meant; it counts down when none of them can be read any more, or is in the PC.
/// More lines than the menu reads are none at all: a list that is cut short could miss the drive that is still there.
pub fn unread_settings(on: &str, old: bool, macos: bool, known: &KnownBy) -> String {
    let on: String = on.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).take(80).collect();
    let seen = known.seen.iter().map(|id| format!("seen={}\n", id.iter().map(|b| format!("{b:02x}")).collect::<String>()));
    let ids: String = if known.seen.len() + known.sizes.len() > 40 { String::new() } else { seen.chain(known.sizes.iter().map(|s| format!("size={s}\n"))).collect() };
    format!("unread={}\nwhy={}\ndefault={}\n{ids}", if on.trim().is_empty() { "A drive" } else { &on }, if old { "old" } else { "read" }, if macos { "macos" } else { "ask" })
}

/// The name a file of ours has while it is written. The second number is worked out from the first, so a name that some
/// other program happened to choose does not fit, and one that fits is ours however little of the file was written.
fn beside_name(n: u16) -> String {
    let check = format!("anathema writes {n:04x}").bytes().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    format!("anathema-{n:04x}{check:08x}.new")
}

fn is_beside_name(name: &str) -> bool {
    name.get(9..13).and_then(|n| u16::from_str_radix(n, 16).ok()).is_some_and(|n| beside_name(n) == name)
}

/// Removes what a power cut left of `put`. Up to 0.2.0 its file was called PUT.NEW, which anybody could choose: that one
/// goes only when it is our loader or our start menu.
fn tidy(root: &Path) -> Vec<String> {
    let mut said = vec![];
    for folder in ["EFI/BOOT", "EFI/Anathema", "anathema"] {
        for e in fs::read_dir(root.join(folder)).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let earlier = || name == "PUT.NEW" && fs::read(e.path()).is_ok_and(|b| is_our_loader(&b) || is_menu(&b));
            if e.file_type().is_ok_and(|t| t.is_file()) && (is_beside_name(&name) || earlier()) && fs::remove_file(e.path()).is_ok() {
                said.push(format!("{folder}/{name}, left half written by a power cut, was removed"));
            }
        }
    }
    said
}

/// A file that is whole or not there: written beside, flushed, read back, then given its name. A name that is taken is
/// passed over, never written to.
fn put(root: &Path, to: &str, bytes: &[u8]) -> Result<(), String> {
    let to = root.join(to);
    let dir = to.parent().expect("a file in a folder");
    fs::create_dir_all(dir).map_err(|e| format!("making a folder: {e}"))?;
    let new = |n| {
        let beside = dir.join(beside_name(n));
        match fs::File::create_new(&beside) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
            made => Some(made.map(|f| (f, beside))),
        }
    };
    let failed = |e: std::io::Error| format!("writing {}: {e}", to.display());
    let (mut f, beside) = (0..16).find_map(new).ok_or_else(|| format!("writing {}: files of another program have all the names for it. Remove them from this folder", to.display()))?.map_err(failed)?;
    let mut write = || -> std::io::Result<()> {
        f.write_all(bytes)?;
        f.sync_all()?;
        if fs::read(&beside)? != bytes {
            return Err(std::io::Error::other("it did not read back as written"));
        }
        fs::rename(&beside, &to)?;
        fs::File::open(dir)?.sync_all()
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&beside);
        failed(e)
    })
}

/// Our loader says who it is: its log prefix, and the UTF-16 path of the kernel it loads.
pub fn is_our_loader(bytes: &[u8]) -> bool {
    let has = |n: &[u8]| bytes.windows(n.len()).any(|w| w == n);
    let kernel: Vec<u8> = "\\anathema\\xkernel".encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.starts_with(b"MZ") && has(b"anathema-xboot: ") && has(&kernel)
}

fn ours_at(root: &Path, path: &str) -> bool {
    fs::read(root.join(path)).is_ok_and(|b| is_our_loader(&b))
}

/// Where our loader is now: (at the removable path, at its own path).
pub fn places(root: &Path) -> (bool, bool) {
    (ours_at(root, FALLBACK), ours_at(root, OWN))
}

fn copy(root: &Path, from: &str, to: &str) -> Result<(), String> {
    let bytes = fs::read(root.join(from)).map_err(|e| format!("reading the loader: {e}"))?;
    put(root, to, &bytes)
}

fn order(vars: &Path) -> Option<Vec<u16>> {
    fs::read(vars.join(efi::order_file())).ok().map(|f| efi::parse_order(&f))
}

/// Writes a boot order and reads it back.
fn set_order(vars: &Path, wanted: &[u16]) -> Result<(), String> {
    let mut file = efi::ATTRIBUTES.to_le_bytes().to_vec();
    file.extend(wanted.iter().flat_map(|n| n.to_le_bytes()));
    efi::write_var(vars, &efi::order_file(), &file).map_err(|e| format!("writing the boot order: {e}"))?;
    (order(vars).as_deref() == Some(wanted)).then_some(()).ok_or_else(|| "the firmware did not keep the boot order".to_string())
}

/// Puts the start menu in the loader's place, if it is not there yet, and the two systems in the chosen order.
/// Every step leaves something that starts: the loader's second copy, the menu's settings, the menu, the entry that
/// starts it, and only then the menu over the loader at the removable path. That last step is what protects the other
/// system, and it needs nothing from the firmware: a PC that refuses the entries (full or locked) gets it all the same.
pub fn choose(root: &Path, vars: &Path, esp: Esp, menu: &[u8], other: &efi::Loader, name: &str, macos_first: bool) -> Result<(efi::Arranged, Vec<String>), String> {
    let mut arranged = None;
    let said = place(root, vars, menu, settings(other, name, macos_first), |said| {
        let done = efi::arrange(vars, &esp.option(efi::OWN_PATH), esp.unique, other, menu_first(name, macos_first))?;
        said.push(format!("boot entries: Anathema Boot{:04X}, {} Boot{:04X}; {}", done.ours, other.label, done.other, if done.kept { "the order is as chosen" } else { "the PC did not keep the chosen order, the old one is back" }));
        arranged = Some(done);
        Ok(())
    })?;
    Ok((arranged.ok_or("the boot entries were not made")?, said))
}

/// The same where there is nothing of the other drive to start: ours is listed last and the menu asks, or goes to
/// macOS.
#[allow(clippy::too_many_arguments)]
pub fn choose_unread(root: &Path, vars: &Path, esp: Esp, menu: &[u8], on: &str, old: bool, macos: bool, known: &KnownBy) -> Result<Vec<String>, String> {
    place(root, vars, menu, unread_settings(on, old, macos, known), |said| match efi::add_listed(vars, &esp.option(efi::OWN_PATH), esp.unique) {
        crate::model::BootEntry::Listed { number } => {
            said.push(format!("boot entry Boot{number:04X} is last in the boot order"));
            Ok(())
        }
        crate::model::BootEntry::OnceOnly { why, .. } | crate::model::BootEntry::None { why } => Err(format!("the PC did not take the boot entry ({why})")),
    })
}

fn place(root: &Path, vars: &Path, menu: &[u8], settings: String, entries: impl FnOnce(&mut Vec<String>) -> Result<(), String>) -> Result<Vec<String>, String> {
    if is_our_loader(menu) || !is_menu(menu) {
        return Err("the start menu program is not usable. Nothing was changed".into());
    }
    let (at_fallback, at_own) = places(root);
    if !at_fallback && !at_own {
        return Err("our loader is not on this boot partition. Nothing was changed".into());
    }
    let mut said: Vec<String> = efi::snapshot(vars).into_iter().map(|l| format!("before: {l}")).collect();
    said.extend(tidy(root));
    let saved = root.join(SAVED);
    if let Some(o) = order(vars).filter(|_| !saved.exists()) {
        let text: Vec<String> = o.iter().map(|n| format!("{n:04X}")).collect();
        fs::write(&saved, text.join(" ")).map_err(|e| format!("saving the old boot order: {e}. Nothing was changed"))?;
    }
    // a loader at the removable path is the newest one there is: it was installed or updated there
    if at_fallback {
        copy(root, FALLBACK, OWN)?;
        said.push(format!("the loader was copied to {OWN}"));
    }
    put(root, SETTINGS, settings.as_bytes())?;
    put(root, &format!("EFI/Anathema/{HIDE_FROM_OPENCORE}"), b"Disabled")?;
    put(root, MENU, menu)?;
    let entered = entries(&mut said);
    let theirs = root.join(FALLBACK).exists() && !at_fallback && !fs::read(root.join(FALLBACK)).is_ok_and(|b| is_menu(&b));
    if !theirs {
        put(root, &format!("EFI/BOOT/{HIDE_FROM_OPENCORE}"), b"Disabled")?;
        put(root, FALLBACK, menu)?;
        said.push(format!("the start menu is at {FALLBACK}: whatever picks this drive gets the chosen system"));
    }
    entered.map_err(|e| if theirs { e } else { format!("{e}. The start menu is in place all the same: this drive starts the system you chose") })?;
    Ok(said)
}

/// The way back: the loader at the removable path again, our entry pointing there, the old boot order.
pub fn move_back(root: &Path, vars: &Path, esp: Esp) -> Result<Vec<String>, String> {
    let (at_fallback, at_own) = places(root);
    if !at_fallback && !at_own {
        return Err("our loader is not on this boot partition. Nothing was changed".into());
    }
    let menu_there = fs::read(root.join(FALLBACK)).is_ok_and(|b| is_menu(&b));
    if !at_fallback && !menu_there && root.join(FALLBACK).exists() {
        return Err(format!("there is another system's file at {FALLBACK}. Nothing was changed"));
    }
    let mut said: Vec<String> = efi::snapshot(vars).into_iter().map(|l| format!("before: {l}")).collect();
    said.extend(tidy(root));
    if !at_fallback {
        copy(root, OWN, FALLBACK)?;
        said.push(format!("the loader was copied to {FALLBACK}: the PC can start this drive by itself again, and may do so first"));
    }
    for n in efi::ours_numbers(vars, esp.unique) {
        efi::write_var(vars, &efi::entry_file(n), &efi::variable(&esp.option(efi::LOADER_PATH))).map_err(|e| format!("writing the boot entry: {e}"))?;
    }
    if let (Ok(text), Some(now)) = (fs::read_to_string(root.join(SAVED)), order(vars)) {
        // the old order, with whatever has come since behind it
        let mut wanted: Vec<u16> = text.split_whitespace().filter_map(|n| u16::from_str_radix(n, 16).ok()).filter(|n| now.contains(n)).collect();
        wanted.extend(now.iter().filter(|n| !wanted.contains(n)).copied().collect::<Vec<_>>());
        match set_order(vars, &wanted) {
            Ok(()) => said.push("the boot order is as it was before".into()),
            Err(e) => said.push(e),
        }
        let _ = fs::remove_file(root.join(SAVED));
    }
    if at_own {
        fs::remove_file(root.join(OWN)).map_err(|e| format!("removing the second copy: {e}"))?;
    }
    for f in [MENU.to_string(), SETTINGS.to_string(), format!("EFI/Anathema/{HIDE_FROM_OPENCORE}"), format!("EFI/BOOT/{HIDE_FROM_OPENCORE}")] {
        let _ = fs::remove_file(root.join(f));
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const ESP: Esp = Esp { number: 1, first_lba: 2048, sectors: 409_600, unique: [7; 16], label: efi::LABEL };

    fn loader() -> Vec<u8> {
        let mut b = b"MZ....anathema-xboot: ....".to_vec();
        b.extend("\\anathema\\xkernel".encode_utf16().flat_map(u16::to_le_bytes));
        b
    }
    fn folder(name: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("anathema-move-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (root, vars) = (d.join("esp"), d.join("vars"));
        for f in [root.join("EFI/BOOT"), root.join("anathema"), vars.clone()] {
            fs::create_dir_all(f).unwrap();
        }
        fs::write(root.join(FALLBACK), loader()).unwrap();
        (root, vars)
    }
    fn put(vars: &Path, name: String, value: &[u8]) {
        fs::write(vars.join(name), efi::variable(value)).unwrap();
    }
    fn windows() -> Vec<u8> {
        efi::load_option("Windows Boot Manager", 1, 2048, 204_800, [1; 16], "\\EFI\\Microsoft\\Boot\\bootmgfw.efi")
    }
    /// a beta1 installation beside Windows: our loader at the removable path, our entry for it, a next start waiting
    fn beta1(name: &str) -> (PathBuf, PathBuf) {
        let (root, vars) = folder(name);
        put(&vars, efi::entry_file(0), &windows());
        put(&vars, efi::entry_file(1), &ESP.option(efi::LOADER_PATH));
        put(&vars, efi::order_file(), &[1, 0, 0, 0]);
        put(&vars, efi::next_file(), &1u16.to_le_bytes());
        (root, vars)
    }

    fn win() -> efi::Loader {
        efi::Loader { label: "Windows Boot Manager".into(), partition: 1, first_lba: 2048, sectors: 204_800, unique: [1; 16], path: "\\EFI\\Microsoft\\Boot\\bootmgfw.efi".into(), mbr: false }
    }
    const THE_MENU: &[u8] = b"MZ....anathema-start-menu 1....";

    fn pick(root: &Path, vars: &Path, macos_first: bool) -> Result<(), String> {
        choose(root, vars, ESP, THE_MENU, &win(), "Windows on a drive", macos_first).map(|_| ())
    }
    fn is_menu_at(root: &Path, path: &str) -> bool {
        fs::read(root.join(path)).is_ok_and(|b| is_menu(&b))
    }

    #[test]
    fn the_menu_takes_the_loaders_place_and_the_way_back_restores_it() {
        let (root, vars) = beta1("there");
        pick(&root, &vars, false).unwrap();
        assert_eq!(places(&root), (false, true));
        assert!(is_menu_at(&root, FALLBACK) && is_menu_at(&root, MENU));
        assert!(fs::read_to_string(root.join(SETTINGS)).unwrap().starts_with("default=other\nname=Windows on a drive\npart=0101"));
        assert_eq!(fs::read_to_string(root.join("EFI/BOOT/.contentVisibility")).unwrap(), "Disabled");
        assert_eq!(order(&vars), Some(vec![0, 1]));
        assert!(!vars.join(efi::next_file()).exists());
        assert_eq!(fs::read(vars.join(efi::entry_file(0))).unwrap(), efi::variable(&windows()));
        assert_eq!(fs::read(vars.join(efi::entry_file(1))).unwrap(), efi::variable(&ESP.option(efi::OWN_PATH)));
        pick(&root, &vars, true).unwrap();
        assert_eq!((places(&root), order(&vars)), ((false, true), Some(vec![1, 0])));
        move_back(&root, &vars, ESP).unwrap();
        assert_eq!(places(&root), (true, false));
        assert!(!root.join(MENU).exists() && !root.join("EFI/BOOT/.contentVisibility").exists());
        assert_eq!(order(&vars), Some(vec![1, 0]));
        assert_eq!(fs::read(vars.join(efi::entry_file(1))).unwrap(), efi::variable(&ESP.option(efi::LOADER_PATH)));
    }

    /// Beside another macOS of ours our menu is first whichever of the two is chosen: the choice is what it counts down to.
    #[test]
    fn with_another_macos_of_ours_the_menu_is_what_starts() {
        let (root, vars) = beta1("two-of-ours");
        let other = efi::Loader { label: efi::EARLIER.into(), partition: 3, first_lba: 2048, sectors: 409_600, unique: [2; 16], path: efi::LOADER_PATH.into(), mbr: false };
        let (done, _) = choose(&root, &vars, ESP, THE_MENU, &other, "Earlier macOS (100 GB) on a drive", false).unwrap();
        assert_eq!(order(&vars).unwrap()[..2], [done.ours, done.other]);
        assert!(fs::read_to_string(root.join(SETTINGS)).unwrap().starts_with("default=other\nname=Earlier macOS"));
    }

    /// The earlier installation's own entry starts its copy at the removable path: it is used, no second one is made.
    #[test]
    fn an_earlier_macos_keeps_its_one_boot_entry() {
        let (root, vars) = beta1("one-entry");
        let theirs = efi::load_option(efi::EARLIER, 3, 2048, 409_600, [2; 16], "\\EFI\\BOOT\\BOOTX64.EFI");
        fs::write(vars.join(efi::entry_file(5)), efi::variable(&theirs)).unwrap();
        let other = efi::Loader { label: "Earlier macOS (100 GB) on a drive".into(), partition: 3, first_lba: 2048, sectors: 409_600, unique: [2; 16], path: "\\EFI\\Anathema\\BOOTX64.EFI".into(), mbr: false };
        let (done, _) = choose(&root, &vars, ESP, THE_MENU, &other, "Earlier macOS (100 GB) on a drive", false).unwrap();
        assert_eq!(done.other, 5);
    }

    /// An old update helper writes a new loader over the menu: it is the one that is kept when the choice is made again.
    #[test]
    fn a_name_the_menu_cannot_draw_still_gives_usable_settings() {
        assert!(settings(&win(), "\u{6211}\u{7684}", false).contains("name=the other system\n"));
    }

    #[test]
    fn a_loader_written_over_the_menu_becomes_the_loader() {
        let (root, vars) = beta1("updated");
        pick(&root, &vars, false).unwrap();
        let mut newer = loader();
        newer.extend(b"newer");
        fs::write(root.join(FALLBACK), &newer).unwrap();
        pick(&root, &vars, false).unwrap();
        assert_eq!(fs::read(root.join(OWN)).unwrap(), newer);
        assert!(is_menu_at(&root, FALLBACK));
    }

    #[test]
    fn a_path_without_its_first_backslash_is_written_as_the_menu_reads_it() {
        let o = efi::Loader { path: "EFI\\Linux\\linux.efi".into(), ..win() };
        assert!(settings(&o, "Linux", false).contains("\npath=\\EFI\\Linux\\linux.efi\n"));
    }

    #[test]
    fn nothing_of_somebody_elses_is_moved_or_replaced() {
        let (root, vars) = beta1("notours");
        fs::write(root.join(FALLBACK), b"MZ another system").unwrap();
        assert!(pick(&root, &vars, false).is_err());
        assert_eq!(fs::read(root.join(FALLBACK)).unwrap(), b"MZ another system");
        fs::create_dir_all(root.join("EFI/Anathema")).unwrap();
        fs::write(root.join(OWN), loader()).unwrap();
        assert!(move_back(&root, &vars, ESP).is_err());
        pick(&root, &vars, false).unwrap();
        assert_eq!(fs::read(root.join(FALLBACK)).unwrap(), b"MZ another system");
    }

    #[test]
    fn a_pc_that_refuses_the_entry_gets_the_start_menu_all_the_same() {
        use std::os::unix::fs::PermissionsExt;
        let (root, vars) = beta1("refuses");
        for f in [efi::entry_file(1), efi::order_file()] {
            fs::set_permissions(vars.join(f), fs::Permissions::from_mode(0o444)).unwrap();
        }
        if unsafe { libc::geteuid() } != 0 {
            assert!(pick(&root, &vars, false).unwrap_err().contains("in place all the same"));
            assert!(is_menu_at(&root, FALLBACK), "beta1's entry and a firmware that picks the drive both get the menu");
            assert!(is_menu_at(&root, MENU) && places(&root).1, "and the menu has a loader to start");
        }
    }

    /// A power cut: whatever step it stops after, something that is pointed at starts macOS or the menu.
    #[test]
    fn every_stop_on_the_way_leaves_a_system_that_starts() {
        let can_start = |root: &Path, vars: &Path| {
            let entry = fs::read(vars.join(efi::entry_file(1))).unwrap();
            let by_path = places(root).0 || is_menu_at(root, FALLBACK) && places(root).1;
            let by_entry = entry == efi::variable(&ESP.option(efi::OWN_PATH)) && is_menu_at(root, MENU) && places(root).1;
            by_path || by_entry
        };
        // the states between the steps of choose, in order
        let (root, vars) = beta1("cut");
        assert!(can_start(&root, &vars));
        copy(&root, FALLBACK, OWN).unwrap();
        assert!(can_start(&root, &vars));
        super::put(&root, SETTINGS, b"x").unwrap();
        super::put(&root, MENU, THE_MENU).unwrap();
        assert!(can_start(&root, &vars));
        efi::arrange(&vars, &ESP.option(efi::OWN_PATH), ESP.unique, &win(), false).unwrap();
        assert!(can_start(&root, &vars));
        super::put(&root, FALLBACK, THE_MENU).unwrap();
        assert!(can_start(&root, &vars));
        // and of the way back: the loader goes to the removable path first
        copy(&root, OWN, FALLBACK).unwrap();
        assert!(can_start(&root, &vars));
        fs::write(vars.join(efi::entry_file(1)), efi::variable(&ESP.option(efi::LOADER_PATH))).unwrap();
        assert!(can_start(&root, &vars));
    }

    /// Everything in the folders `put` writes to, with its contents.
    fn all(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let folders = ["EFI/BOOT", "EFI/Anathema", "anathema"].into_iter().flat_map(|d| fs::read_dir(root.join(d)).into_iter().flatten().flatten());
        let mut all: Vec<_> = folders.map(|e| (e.path(), fs::read(e.path()).unwrap())).collect();
        all.sort();
        all
    }

    #[test]
    fn the_name_while_writing_is_one_nobody_else_would_use() {
        let names: std::collections::HashSet<String> = (0..=u16::MAX).map(beside_name).collect();
        assert_eq!(names.len(), 1 << 16);
        assert!(names.iter().all(|n| is_beside_name(n) && n.starts_with("anathema-") && n.len() == 25));
        let one = beside_name(7);
        let mut others: Vec<String> = ["PUT.NEW", "", "anathema-", "anathema-0007.new", "BOOTX64.EFI.new", "anathema-000700000000.new", "anathema-\u{e4}\u{e4}\u{e4}\u{e4}.new"].map(String::from).into();
        others.extend([one.to_uppercase(), format!("{one}.old"), format!("x{one}")]);
        // one character changed, at every place
        others.extend((0..one.len()).map(|i| format!("{}{}{}", &one[..i], if &one[i..=i] == "0" { "1" } else { "0" }, &one[i + 1..])));
        assert_eq!(others.iter().filter(|n| is_beside_name(n)).count(), 0);
    }

    #[test]
    fn a_file_of_somebody_elses_is_never_written_over() {
        let (root, vars) = beta1("taken");
        let theirs = |n: u16| root.join("anathema").join(beside_name(n));
        fs::write(root.join("EFI/BOOT/PUT.NEW"), b"of another system").unwrap();
        fs::write(root.join("anathema/anathema-000000000000.new"), b"too").unwrap();
        let before = all(&root);
        pick(&root, &vars, false).unwrap();
        move_back(&root, &vars, ESP).unwrap();
        assert_eq!(all(&root), before);
        // even at the very name: the next one is taken, and with none left it stops and says so
        (0..15).for_each(|n| fs::write(theirs(n), b"theirs").unwrap());
        super::put(&root, SETTINGS, b"x").unwrap();
        assert_eq!(fs::read(root.join(SETTINGS)).unwrap(), b"x");
        assert!(!theirs(15).exists());
        fs::write(theirs(15), b"theirs").unwrap();
        let before = all(&root);
        assert!(super::put(&root, SETTINGS, b"y").unwrap_err().contains("another program"));
        assert_eq!(all(&root), before);
    }

    #[test]
    fn what_a_power_cut_left_of_ours_goes_at_the_next_run() {
        for back in [false, true] {
            let (root, vars) = beta1(if back { "leftback" } else { "left" });
            pick(&root, &vars, false).unwrap();
            let clean = all(&root);
            // cut before anything was written, in the middle, and just before it got its name
            fs::write(root.join("anathema").join(beside_name(0)), b"").unwrap();
            fs::write(root.join("EFI/BOOT").join(beside_name(0)), &THE_MENU[..9]).unwrap();
            fs::write(root.join("EFI/Anathema").join(beside_name(1)), loader()).unwrap();
            fs::write(root.join("EFI/Anathema/PUT.NEW"), loader()).unwrap();
            fs::write(root.join("EFI/BOOT/PUT.NEW"), THE_MENU).unwrap();
            if back {
                move_back(&root, &vars, ESP).unwrap();
                assert_eq!(all(&root), [(root.join(FALLBACK), loader())]);
            } else {
                pick(&root, &vars, false).unwrap();
                assert_eq!(all(&root), clean);
            }
        }
        // and a write that fails leaves nothing
        let (root, _) = beta1("fails");
        fs::create_dir_all(root.join(SETTINGS)).unwrap();
        assert!(super::put(&root, SETTINGS, b"x").is_err());
        assert_eq!(fs::read_dir(root.join("anathema")).unwrap().count(), 1);
    }

    #[test]
    fn the_settings_name_the_partitions_to_look_for() {
        let mut id = [9; 16];
        id[0] = 0xab;
        let ids = |n: usize, sizes: &[u64]| KnownBy { seen: vec![id; n], sizes: sizes.to_vec() };
        assert_eq!(unread_settings("A drive", false, false, &ids(0, &[500107862016])), "unread=A drive\nwhy=read\ndefault=ask\nsize=500107862016\n");
        assert!(!unread_settings("A drive", false, false, &ids(40, &[1])).contains("s="));
        assert_eq!(unread_settings("A drive", false, false, &ids(1, &[])), "unread=A drive\nwhy=read\ndefault=ask\nseen=ab090909090909090909090909090909\n");
        // more than the menu reads: none, never a part of them
        assert!(unread_settings("A drive", false, false, &ids(40, &[])).contains("seen="));
        assert!(!unread_settings("A drive", false, false, &ids(41, &[])).contains("seen="));
        assert!(unread_settings(&"x".repeat(80), true, true, &ids(40, &[])).len() < 2048);
    }
}
