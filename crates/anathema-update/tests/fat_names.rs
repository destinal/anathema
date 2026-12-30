//! Whose file is it? anathema-fat finds files by name in a folder a power cut went through, and that others write too.
mod common;
use anathema_fat::Fat;
use anathema_update::esp::EspOpener;
use anathema_update::updater::{open_fs, remove_if, Outcome, Updater};
use common::image::{start, Image};
use common::rawfat::{first, parts, RawFat};
use common::*;
use fatfs::FatType::{Fat16, Fat32};
use std::io::Write;

const EFI_BOOT: [&[u8; 11]; 2] = [b"EFI        ", b"BOOT       "];
const ANATHEMA: [&[u8; 11]; 1] = [b"ANATHEMA   "];
const THEIRS: &[u8] = b"MZ another system's second loader";

fn write(op: &Opener, path: &str, data: &[u8]) {
    let fs = open_fs(op).unwrap();
    let mut f = fs.root_dir().create_file(path).unwrap();
    f.write_all(data).unwrap();
    f.flush().unwrap();
    drop(f);
    fs.unmount().unwrap();
}

/// The updater's steps for one file, on what a cut left.
fn update(m: &Mem, path: &str, data: &[u8]) {
    let (op, new) = (Opener::new(m.clone()), format!("{path}.new"));
    Fat::open(op.open().unwrap()).unwrap().mend().unwrap();
    let gone = || {
        let fs = open_fs(&op).unwrap();
        remove_if(&fs.root_dir(), &new).unwrap();
        fs.unmount().unwrap();
    };
    gone();
    write(&op, &new, data);
    Fat::open(op.open().unwrap()).unwrap().take_over(path, &new, &mut || Ok(())).unwrap();
    gone();
}

/// An update is cut while it writes `BOOTX64.EFI.new`, and the long name stays without its entry. Another system then puts
/// a loader with a short name next to ours, and the update runs once more: theirs stays what it was, ours is the new one.
#[test]
fn a_file_of_another_system_is_never_taken_for_ours() {
    for (kind, mib, most) in [(Fat16, 5, 9), (Fat32, 36, 6)] {
        let mut seen = 0;
        // the border of a sector everywhere
        for others in 0..most {
            let mut files = vec![("EFI/BOOT/BOOTX64.EFI".to_string(), fake_loader(1, 3000))];
            files.extend((0..others).map(|i| (format!("EFI/BOOT/mm{i}.efi"), b"MZ".to_vec())));
            files.push(("anathema/xkernel".into(), vec![3; 700]));
            let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (p.as_str(), d.as_slice())).collect();
            let start = make_fat(kind, mib, &refs);
            let op = Opener::new(start.deep_clone());
            write(&op, "EFI/BOOT/BOOTX64.EFI.new", &fake_loader(2, 2000));
            cuts_of(&start, &op, &mut |cut, m, _| {
                let raw = RawFat::new(m);
                if raw.left_over(&EFI_BOOT) == 0 {
                    return;
                }
                seen += 1;
                raw.short_only(&EFI_BOOT, b"GRUBX64 EFI", THEIRS);
                let at = format!("{kind:?}, {others} others, {cut}");
                update(m, "EFI/BOOT/BOOTX64.EFI", &fake_loader(4, 3500));
                let is = |s| raw.contents(raw.find(&EFI_BOOT, s).unwrap_or_else(|| panic!("{at}: a file is gone")));
                assert!(is(b"GRUBX64 EFI") == THEIRS, "{at}: their loader changed");
                assert!(is(b"BOOTX64 EFI") == fake_loader(4, 3500), "{at}: our loader is not the new one");
            });
        }
        assert!(seen > 0, "{kind:?}: no cut left parts of a long name");
    }
}

/// Parts of a long name count only if all of them are there, in order, and made for the short name after them.
#[test]
fn parts_that_do_not_fit_the_file_are_not_its_name() {
    let start = make_fat(Fat16, 5, &[("EFI/BOOT/BOOTX64.EFI", &fake_loader(1, 3000)), ("anathema/xkernel", b"k")]);
    let theirs = b"GRUBX64 EFI";
    let whole = parts("BOOTX64.EFI.new", theirs);
    let changed = |f: &dyn Fn(&mut Vec<[u8; 32]>)| { let mut p = whole.clone(); f(&mut p); p };
    let wrong: Vec<(&str, Vec<[u8; 32]>)> = vec![
        ("made for another short name", parts("BOOTX64.EFI.new", b"BOOTX6~1NEW")),
        ("one part made for another", changed(&|p| { p[0][13] ^= 1; })),
        ("the first part is missing", changed(&|p| { p.remove(0); })),
        ("the last part is missing", changed(&|p| { p.pop(); })),
        ("out of order", changed(&|p| p.swap(0, 1))),
        ("the same part twice", changed(&|p| p.insert(1, whole[1]))),
        ("no part is the last", changed(&|p| { p[0][0] &= !0x40; })),
        ("a removed part", changed(&|p| { p[1][0] = rawfat::GONE; })),
    ];
    let see = |p: &[[u8; 32]]| {
        let m = start.deep_clone();
        let raw = RawFat::new(&m);
        raw.short_only(&EFI_BOOT, theirs, THEIRS);
        let at = raw.find(&EFI_BOOT, theirs).unwrap();
        let e: [u8; 32] = raw.get(at, 32).try_into().unwrap();
        p.iter().chain([&e]).enumerate().for_each(|(i, e)| raw.put(at + 32 * i, e));
        let mut f = Fat::open(m.clone()).unwrap();
        assert!(f.find("EFI/BOOT/GRUBX64.EFI").unwrap().is_some());
        // its space is free: ours would be removed, theirs not
        raw.set_next(first(&e), 0);
        (f.find("EFI/BOOT/BOOTX64.EFI.new").unwrap().is_some(), f.mend().unwrap())
    };
    for (what, p) in wrong {
        assert_eq!(see(&p), (false, vec![]), "{what}");
    }
    let another = parts("BOOTX64.EFI.bak", theirs);
    assert_eq!(see(&another), (false, vec![]), "no name of ours");
    assert_eq!(see(&whole), (true, vec!["EFI/BOOT/BOOTX64.EFI.new".to_string()]));
}

/// The same with the real updater, its record of whose the space was, and the loader's part of a start.
#[test]
fn an_update_after_a_cut_leaves_the_files_of_another_system() {
    let (mut seen, mut taken) = (0, vec![]);
    for others in 0..8 {
        let mut files = standard_files();
        let names: Vec<String> = (0..others).map(|i| format!("EFI/BOOT/mm{i}.efi")).collect();
        files.extend(names.iter().map(|n| (Box::leak(n.clone().into_boxed_str()) as &str, b"MZ".to_vec())));
        files.sort_by_key(|f| !f.0.starts_with("EFI"));
        let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (*p, d.as_slice())).collect();
        let before = make_fat(Fat16, 5, &refs);
        let env = Env::new();
        let install = env.install();
        let up = standard_update();
        let dir = env.staged("up");
        let staged = || write_update(&dir, &manifest_json("0.2.0", Some("0.1.0"), &up), &up);
        let op = Opener::new(before.deep_clone());
        staged();
        updater(&env, &op, "one").apply(dir.to_str().unwrap());
        cuts_of(&before, &op, &mut |cut, m, _| {
            let raw = RawFat::new(m);
            if raw.left_over(&EFI_BOOT) == 0 {
                return;
            }
            seen += 1;
            raw.short_only(&EFI_BOOT, b"GRUBX64 EFI", THEIRS);
            env.write_install(&install);
            let op = Opener::new(m.clone());
            let mut look = |step: &str| {
                let is = |s| raw.find(&EFI_BOOT, s).map(|at| raw.contents(at)).unwrap_or_default();
                let ours = is(b"BOOTX64 EFI");
                if is(b"GRUBX64 EFI") != THEIRS || ours != fake_loader(1, 3000) && ours != up[0].data {
                    taken.push(format!("{others} others, {cut}, {step}: theirs {}, ours {}", is(b"GRUBX64 EFI") == THEIRS, ours != THEIRS));
                }
            };
            look("cut");
            start(&mut Image(m.clone()));
            look("start");
            updater(&env, &op, "two").confirm();
            look("confirm");
            staged();
            let done = updater(&env, &op, "two").apply(dir.to_str().unwrap());
            look("update");
            if done != Outcome::Done && !env.status()["message"].as_str().unwrap().contains("not newer") {
                taken.push(format!("{others} others, {cut}: {}", env.status()["message"]));
            }
            updater(&env, &op, "three").confirm();
        });
    }
    assert!(seen > 0 && taken.is_empty(), "{} of {seen}:\n{}", taken.len(), taken.join("\n"));
}

fn updater<'a>(env: &Env, op: &'a Opener, session: &str) -> Updater<'a> {
    let mut u = Updater::new(env.root(), key().verifying_key(), op);
    u.session = session.into();
    u
}

/// Space without a name is given back only where it was ours: that of a file that only looked like ours is not.
#[test]
fn space_of_another_system_is_never_given_back_as_ours() {
    let own = "EFI/BOOT/BOOTX64.EFI.new";
    for (fits, freed) in [(true, 512 * 4), (false, 0)] {
        let m = make_fat(Fat16, 5, &[("EFI/BOOT/BOOTX64.EFI", &fake_loader(1, 3000)), ("anathema/xkernel", b"k")]);
        let raw = RawFat::new(&m);
        let short = b"GRUBX64 EFI";
        // left over from ours, cut before its entry was written
        raw.add(&EFI_BOOT, &parts("BOOTX64.EFI.new", if fits { short } else { b"BOOTX6~1NEW" }));
        raw.short_only(&EFI_BOOT, short, &[7; 2000]);
        let was = Fat::open(m.clone()).unwrap().space(&[own]).unwrap();
        // whoever has it takes the name away, and a cut keeps the clusters in use
        raw.put(raw.find(&EFI_BOOT, short).unwrap(), &[rawfat::GONE]);
        let mut f = Fat::open(m.clone()).unwrap();
        assert_eq!((f.lost(), f.sweep(&was), f.lost()), (Ok(2048), Ok(freed), Ok(2048 - freed)));
    }
}

/// `len` characters, another one at every place, with an extension where there is room.
fn named(len: usize, tag: char) -> String {
    let mut n: String = "kernelabcdefghijmopqstuvwxyz0123456789_-".chars().cycle().take(len).collect();
    n.replace_range(len - 1.., &tag.to_string());
    if len > 5 {
        n.replace_range(len - 4..len - 3, ".");
    }
    n
}

/// Every length, in either case, twins that share their short name but for its number, and what cuts left between them,
/// in a folder that grows over many clusters.
#[test]
fn every_name_is_found_and_only_that() {
    for (kind, mib) in [(Fat16, 5), (Fat32, 36)] {
        for left in [None, Some(5), Some(13), Some(20), Some(26), Some(255)] {
            let m = make_fat(kind, mib, &[("anathema/xkernel", b"k")]);
            let (op, raw) = (Opener::new(m.clone()), RawFat::new(&m));
            let mut all = vec![];
            for len in (1..=60).chain([255]) {
                for tag in ['1', '2'] {
                    if let Some(l) = left {
                        raw.add(&ANATHEMA, &parts(&named(l, 'x'), b"LEFTOV~1   "));
                    }
                    all.push(named(len, tag));
                    let path = format!("anathema/{}", all[all.len() - 1]);
                    write(&op, &path, &vec![b'n'; 1000 + all.len()]);
                }
            }
            let mut f = Fat::open(m.clone()).unwrap();
            for (i, n) in all.iter().enumerate() {
                for n in [n.clone(), n.to_uppercase()] {
                    let e = f.find(&format!("anathema/{n}")).unwrap();
                    assert_eq!(e.map(|e| e.size()), Some(1001 + i as u32), "{kind:?}, {left:?} left over, {} characters: {n}", n.len());
                }
            }
            for l in 1..=60 {
                assert!(f.find(&format!("anathema/{}", named(l, 'x'))).unwrap().is_none(), "{l} characters, nobody has it");
            }
            assert_eq!(f.mend(), Ok(vec![]));
        }
    }
}

/// `names`, each a file that holds its own path, on a partition no code of ours wrote.
fn all_are_found(who: &str, m: &Mem, names: &[&str]) {
    let before = m.data.lock().unwrap().clone();
    let (mut f, raw) = (Fat::open(m.clone()).unwrap(), RawFat::new(m));
    for n in names {
        for asked in [n.to_string(), n.to_ascii_uppercase(), n.to_ascii_lowercase()] {
            assert!(f.find(&asked).unwrap().is_some(), "{who}: {asked} is not found");
            // the text of a swap ends with where the file starts and how long it is
            let place = f.swap(&asked, names[usize::from(*n == names[0])]).unwrap().to_string();
            let mut place = place.rsplit(' ').map(|n| u32::from_str_radix(n, 16).unwrap());
            let (len, first) = (place.next().unwrap(), place.next().unwrap());
            assert_eq!(raw.get(raw.at(first), len as usize), n.as_bytes(), "{who}: {asked} is another file");
        }
        assert!(f.find(&format!("{n}x")).unwrap().is_none(), "{who}: {n}x, nobody has it");
    }
    assert_eq!(f.mend(), Ok(vec![]), "{who}");
    assert!(*m.data.lock().unwrap() == before, "{who}: something was changed");
}

/// Written by the kernel's vfat (7.4, codepage 850, in a VM): numbered short names, a hole in the folder, a first letter
/// that is stored as 05 since E5 means gone, and with shortname=winnt lower case that is only two bits of the entry.
#[test]
fn names_written_by_the_linux_kernel_are_found() {
    let (names, image) = include_str!("fixtures/vfat.txt").split_once("image ").unwrap();
    let mut lines = image.lines();
    let mut d = vec![0u8; lines.next().unwrap().parse().unwrap()];
    let mut short = vec![];
    for l in lines {
        let (at, hex) = l.split_once(' ').unwrap();
        let at = usize::from_str_radix(at, 16).unwrap();
        (0..32).for_each(|i| d[at + i] = u8::from_str_radix(&hex[2 * i..][..2], 16).unwrap());
        short.push(d[at..at + 32].to_vec());
    }
    let names: Vec<&str> = names.lines().skip(1).collect();
    let has = |what: &str, is: &dyn Fn(&[u8]) -> bool| assert!(short.iter().any(|e| e[11] == 0x20 && is(e)), "no {what} in the image");
    has("name with 05 for E5", &|e| e[0] == 5);
    has("lower case in byte 12", &|e| e[12] == 0x18);
    has("third twin", &|e| &e[..8] == b"BOOTX6~3");
    all_are_found("the kernel's vfat", &Mem::new(d), &names);
}

/// The same with mkfs.fat and mtools, where they are installed.
#[test]
fn names_written_by_mtools_are_found() {
    let run = |args: &[&str]| std::process::Command::new(args[0]).args(&args[1..]).env("LC_ALL", "C.UTF-8").env("MTOOLS_SKIP_CHECK", "1").output();
    if ["mkfs.fat", "mcopy", "mmd"].iter().any(|t| run(&[t, "--help"]).is_err()) {
        return eprintln!("mkfs.fat or mtools is missing: not checked");
    }
    // no "\u{d5}AB.EFI" here: mtools stores that as a short name only, in the code page of whoever wrote it
    let names = [
        "EFI/Microsoft/Boot/bootmgfw.efi", "EFI/Microsoft/Boot/BOOTMGR.EFI", "EFI/Microsoft/Boot/memtest.EFI", "EFI/BOOT/BOOTX64.EFI",
        "EFI/BOOT/BOOTX64.EFI.bak", "EFI/BOOT/bootx64-original.efi", "EFI/BOOT/bootx64-other.efi", "EFI/BOOT/kernelabc.efi",
        "EFI/BOOT/abcdefghijklmnopqrstuv.efi", "EFI/BOOT/\u{d5} a long name.efi", "EFI/ubuntu/grubx64.efi",
    ];
    for (bits, mib) in [("16", 16), ("32", 40)] {
        let dir = tempfile::tempdir().unwrap();
        let (image, file) = (dir.path().join("esp.img"), dir.path().join("file"));
        let (image, file) = (image.to_str().unwrap(), file.to_str().unwrap());
        std::fs::File::create(image).unwrap().set_len(mib << 20).unwrap();
        let ok = |args: &[&str]| {
            let o = run(args).unwrap();
            assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        };
        ok(&["mkfs.fat", "-F", bits, "-s", "1", image]);
        for d in ["EFI", "EFI/Microsoft", "EFI/Microsoft/Boot", "EFI/BOOT", "EFI/ubuntu"] {
            ok(&["mmd", "-i", image, &format!("::/{d}")]);
        }
        for n in names {
            std::fs::write(file, n).unwrap();
            ok(&["mcopy", "-i", image, file, &format!("::/{n}")]);
        }
        all_are_found(&format!("mtools, FAT{bits}"), &Mem::new(std::fs::read(image).unwrap()), &names);
    }
}
