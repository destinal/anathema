//! A folder gets more room in the middle of a power cut. The free space of these images is full of names that look like
//! somebody's files: a folder that shows one of them got a cluster nobody had emptied.
mod common;
use anathema_fat::{places, Fat};
use anathema_update::esp::EspOpener;
use anathema_update::updater::{arm_retry, open_fs, Outcome, Updater};
use common::image::{start, Image};
use common::rawfat::{first, RawFat, GONE};
use common::*;
use fatfs::FatType::{self, Fat16, Fat32};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

const ANATHEMA: &[&[u8; 11]] = &[b"ANATHEMA   "];
const EFI_BOOT: &[&[u8; 11]] = &[b"EFI        ", b"BOOT       "];
const THEIRS: &[u8] = b"MZ another system's";

fn updater<'a>(env: &Env, op: &'a Opener, session: &str) -> Updater<'a> {
    let mut u = Updater::new(env.root(), key().verifying_key(), op);
    u.session = session.into();
    u
}

fn image(kind: FatType) -> Mem {
    let files = standard_files();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (*p, d.as_slice())).collect();
    make_fat(kind, if kind == Fat16 { 5 } else { 36 }, &refs)
}

/// Every free cluster looks like a piece of a folder: files whose contents are in free space.
fn old_bytes(m: &Mem) {
    let f = RawFat::new(m);
    for c in (2..f.clusters + 2).filter(|c| f.next(*c) == 0) {
        for i in 0..f.cluster / 32 {
            let mut e = [0u8; 32];
            e[..11].copy_from_slice(format!("OLD{:05}TXT", c as usize * 16 % 99000 + i).as_bytes());
            e[11] = 0x20;
            e[26..28].copy_from_slice(&(4000 + i as u16).to_le_bytes());
            e[28] = 100;
            f.put(f.at(c) + i * 32, &e);
        }
    }
}

/// `n` files of another system, one place each.
fn others(m: &Mem, folder: &[&[u8; 11]], n: usize) {
    let f = RawFat::new(m);
    (0..n).for_each(|i| f.short_only(folder, format!("OTHER{i:03}EFI").as_bytes().try_into().unwrap(), THEIRS));
}

fn fat(m: &Mem) -> Fat<Box<dyn anathema_update::blockdev::Dev>> {
    Fat::open(Opener::new(m.clone()).open().unwrap()).unwrap()
}

fn long(m: &Mem, folder: &[&[u8; 11]]) -> usize {
    RawFat::new(m).places(folder).len()
}

fn old_names(m: &Mem) -> Vec<String> {
    snapshot(m).into_keys().filter(|k| k.contains("/old")).collect()
}

fn no_old_names(at: &str, m: &Mem) {
    let shown = old_names(m);
    assert!(shown.is_empty(), "{at}: a folder shows what was in free space: {shown:?}");
}

/// Everything of other systems, bit for bit: each place their names take, what the first table says about their
/// clusters, and those.
fn foreign(m: &Mem) -> Vec<(usize, Vec<u8>)> {
    let f = RawFat::new(m);
    let (mut all, mut names) = (vec![], 0);
    let mut folders: Vec<Vec<[u8; 11]>> = vec![vec![], vec![*b"EFI        "], vec![*b"EFI        ", *b"BOOT       "]];
    while let Some(folder) = folders.pop() {
        let mut long = vec![];
        for at in f.places(&folder.iter().collect::<Vec<_>>()) {
            let e = f.get(at, 32);
            match e[0] {
                0 => break,
                GONE => long.clear(),
                _ if e[11] == 0x0F => long.push(at),
                _ => {
                    let short: [u8; 11] = e[..11].try_into().unwrap();
                    let ours = folder.is_empty() && (&short == b"ANATHEMA   " || &short == b"EFI        ");
                    if ours || e[0] == b'.' || short.starts_with(b"BOOTX64 EFI") || short.starts_with(b"BOOTX6~") || &short == b"BOOT       " {
                        long.clear();
                        continue;
                    }
                    names += 1;
                    all.extend(long.drain(..).chain([at]).map(|at| (at, f.get(at, 32))));
                    let mut c = first(&e);
                    while c >= 2 && c < f.clusters + 2 {
                        let len = if f.wide { 4 } else { 2 };
                        all.push((f.table + c as usize * len, f.get(f.table + c as usize * len, len)));
                        all.push((f.at(c), f.get(f.at(c), f.cluster)));
                        c = f.next(c);
                    }
                }
            }
        }
    }
    assert!(names > 0, "nobody else is here");
    all
}

fn untouched(at: &str, theirs: &[(usize, Vec<u8>)], m: &Mem) {
    let f = RawFat::new(m);
    for (place, was) in theirs {
        assert_eq!(&f.get(*place, was.len()), was, "{at}: another system's {place:#x} was changed");
    }
}

/// A partition another program made, with other systems on it.
fn shared(kind: FatType) -> Mem {
    let dir = tempfile::tempdir().unwrap();
    let img = dir.path().join("img");
    std::fs::write(&img, vec![0u8; if kind == Fat16 { 5 } else { 36 } << 20]).unwrap();
    let width = if kind == Fat16 { "16" } else { "32" };
    let o = std::process::Command::new("mkfs.fat").args(["-F", width, "-s", "1", "-S", "512"]).arg(&img).output().expect("mkfs.fat (dosfstools)");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let m = Mem::new(std::fs::read(&img).unwrap());
    let fs = open_fs(&Opener::new(m.clone())).unwrap();
    for d in ["EFI", "EFI/BOOT", "anathema"] {
        fs.root_dir().create_dir(d).unwrap();
    }
    fs.unmount().unwrap();
    // fatfs gives "." and ".." long names, which nobody else does
    let f = RawFat::new(&m);
    for folder in [ANATHEMA, &[b"EFI        "], EFI_BOOT] {
        let p = f.places(folder);
        for (to, from) in [(0, 1), (1, 3)] {
            f.put(p[to], &f.get(p[from], 32));
        }
        p[2..4].iter().for_each(|at| f.put(*at, &[0xe5]));
        if folder.len() == 1 {
            // in the root's folders ".." has no place
            f.put(p[1] + 20, &[0; 2]);
            f.put(p[1] + 26, &[0; 2]);
        }
    }
    let theirs = [
        ("EFI/BOOT/PUT.NEW", 1500),
        ("EFI/BOOT/The loader of another system.efi", 2600),
        ("EFI/BOOT/fbx64.efi", 700),
        ("A file with a rather long name.txt", 900),
    ];
    let fs = open_fs(&Opener::new(m.clone())).unwrap();
    for (path, data) in standard_files().into_iter().chain(theirs.map(|(p, n)| (p, [THEIRS, &vec![7; n]].concat()))) {
        fs.root_dir().create_file(path).unwrap().write_all(&data).unwrap();
    }
    fs.unmount().unwrap();
    m
}

/// The same, and one of the others' files is damaged: its chain runs into free space.
fn damaged(kind: FatType) -> Mem {
    let m = shared(kind);
    let f = RawFat::new(&m);
    let at = f.find(EFI_BOOT, b"FBX64   EFI").unwrap();
    f.set_next(f.next(first(&f.get(at, 32))), 0);
    assert!(fat(&m).lost().is_err());
    m
}

#[test]
fn a_damaged_file_of_another_system_stays_as_it_is() {
    for kind in [Fat16, Fat32] {
        update_cut(kind, damaged, [1, 5].into_iter(), &mut |_, _, _| {});
    }
}

/// Cut anywhere in an update, for every number of places that are free at the end of both folders. The next start
/// finishes, nothing is lost and nobody else's file is touched. How often a folder grew.
fn update_cut(kind: FatType, image: fn(FatType) -> Mem, levels: impl Iterator<Item = usize>, see: &mut dyn FnMut(&str, &Mem, &Mem)) -> (usize, usize) {
    let mut grew = (0, 0);
    for n in levels {
        let before = image(kind);
        others(&before, ANATHEMA, n);
        others(&before, EFI_BOOT, n);
        old_bytes(&before);
        let theirs = foreign(&before);
        assert!(theirs.len() >= 2 * n);
        // where another system's file is damaged nobody can tell what is lost, and nothing is given back
        let damaged = fat(&before).lost().is_err();
        let (env, mut op) = (Env::new(), Opener::new(before.deep_clone()));
        op.watch = ["install.json", "Updates/applied.json", "boot-space"].iter().map(|f| env.root().join("Library/Anathema").join(f)).collect();
        let (up, dir) = (standard_update(), env.staged("up"));
        write_update(&dir, &manifest_json("0.2.0", Some("0.1.0"), &up), &up);
        assert_eq!(updater(&env, &op, "one").apply(dir.to_str().unwrap()), Outcome::Done);
        grew.0 += usize::from(long(&op.mem, ANATHEMA) > long(&before, ANATHEMA));
        grew.1 += usize::from(long(&op.mem, EFI_BOOT) > long(&before, EFI_BOOT));
        let seen = cuts_of(&before, &op, &mut |at, m, files| {
            let at = &format!("{kind:?}, {n} others, {at}");
            no_old_names(at, m);
            let e = Env::new();
            std::fs::create_dir_all(e.root().join("Library/Anathema/Updates")).unwrap();
            for (path, f) in op.watch.iter().zip(files) {
                if let Some(f) = f {
                    std::fs::write(e.root().join(path.strip_prefix(env.root()).unwrap()), f).unwrap();
                }
            }
            start(&mut Image(m.clone()));
            assert_ne!(updater(&e, &Opener::new(m.clone()), "two").confirm(), Outcome::Failed, "{at}");
            assert!(damaged || fat(m).lost() == Ok(0), "{at}: {:?}", fat(m).lost());
            no_old_names(at, m);
            untouched(at, &theirs, m);
            see(at, &before, m);
        });
        assert!(seen > 100, "{seen}");
    }
    grew
}

#[test]
fn no_cut_leaves_a_folder_full_of_old_bytes() {
    let (a, b) = update_cut(Fat16, image, 3..16, &mut |_, _, _| {});
    assert!(a > 3 && b > 3, "the folders grew {a} and {b} times");
    let (a, b) = update_cut(Fat32, image, [3, 9].into_iter(), &mut |_, _, _| {});
    assert!(a + b > 0);
}

/// The same where a driver that was left out gets one more start (src/again.rs): its three new names go into a folder that
/// got its room before, not into one that `fatfs` lengthens with a cluster it empties afterwards.
#[test]
fn a_driver_tried_once_more_does_not_fill_the_folder_with_old_bytes() {
    let with: Vec<u8> = (0..5000u32).map(|i| (i % 253) as u8).collect();
    let (mut grew, mut seen) = (0, 0);
    for (kind, levels) in [(Fat16, &[0, 5, 10, 15][..]), (Fat32, &[0, 8])] {
        for &n in levels {
            let before = image(kind);
            others(&before, ANATHEMA, n);
            old_bytes(&before);
            let without = snapshot(&before)["anathema/xkc.bin"].clone();
            let op = Opener::new(before.deep_clone());
            arm_retry(&op, "one", "AnathemaRadeon", &with).unwrap();
            assert_eq!(snapshot(&op.mem)["anathema/xkc.bin"], with);
            grew += usize::from(long(&op.mem, ANATHEMA) > long(&before, ANATHEMA));
            seen += cuts_of(&before, &op, &mut |at, m, _| {
                let at = &format!("{kind:?}, {n} others, {at}");
                no_old_names(at, m);
                start(&mut Image(m.clone()));
                updater(&Env::new(), &Opener::new(m.clone()), "two").confirm();
                no_old_names(at, m);
                let now = &snapshot(m)["anathema/xkc.bin"];
                assert!(*now == with || *now == without, "{at}: the collection is neither of the two");
            });
        }
    }
    assert!(grew > 1 && seen > 100, "the folder grew {grew} times, {seen} cuts");
}

/// What fsck.fat, which nobody here wrote, says about an image. It changes nothing.
fn fsck(m: &Mem, at: &Path) -> Option<BTreeSet<String>> {
    std::fs::write(at, &*m.data.lock().unwrap()).unwrap();
    let o = std::process::Command::new("fsck.fat").arg("-n").arg(at).env("LC_ALL", "C").output().ok()?;
    let t = String::from_utf8_lossy(&o.stdout).to_string();
    let lines = t.lines().filter(|l| !l.starts_with("fsck.fat ") && !l.contains(" files, ") && !l.starts_with("Leaving"));
    Some(lines.map(|l| l.trim().chars().filter(|c| !c.is_ascii_digit()).collect()).collect())
}

/// The same with another program's eyes. What it may still say is no loss: the tables differ in what a cut kept from the
/// second one, parts of long names without their file, the mark that nobody said goodbye.
#[test]
fn another_program_finds_nothing_lost_after_a_cut() {
    let dir = tempfile::tempdir().unwrap();
    let img = dir.path().join("img");
    for (kind, levels) in [(Fat16, &[2, 6, 7, 10, 14][..]), (Fat32, &[7])] {
        let first = shared(kind);
        let clean = fsck(&first, &img).expect("fsck.fat (dosfstools)");
        assert!(clean.is_empty(), "{clean:?}");
        // it does see what this is about
        let f = RawFat::new(&first);
        f.set_next(f.free(), f.end());
        assert!(fsck(&first, &img).unwrap().iter().any(|l| l.contains("eclaimed")), "a lost cluster is not seen");
        let mut said = BTreeSet::new();
        update_cut(kind, shared, levels.iter().copied(), &mut |at, before, m| {
            let base = fsck(before, &img).unwrap();
            for l in fsck(m, &img).unwrap().difference(&base) {
                for bad in ["eclaimed", "bad entries", "hare cluster", "file size", "File size", "beyond", "ircular", "Bad short", "tart cluster", "free cluster"] {
                    assert!(!l.contains(bad), "{at}: {l}");
                }
                said.insert(l.clone());
            }
        });
        println!("{kind:?}: it still says {said:#?}");
    }
}

/// [`Fat::room`] and [`Fat::folder`] alone, a cut at each of their writes.
#[test]
fn a_new_folder_and_a_longer_one_are_whole_or_not_there() {
    for kind in [Fat16, Fat32] {
        let mut grew = 0;
        for n in 0..=16 {
            let before = image(kind);
            others(&before, ANATHEMA, n);
            old_bytes(&before);
            let was = fat(&before).space(&[]).unwrap();
            for path in ["anathema/drivers", "anathema"] {
                let op = Opener::new(before.deep_clone());
                {
                    let mut f = Fat::open(op.open().unwrap()).unwrap();
                    let mut settle = || op.settle();
                    if path == "anathema" { f.room(path, 20, &mut settle).unwrap() } else { f.folder(path, &mut settle).unwrap() }
                }
                let names = |m: &Mem| snapshot(m);
                assert_eq!(names(&op.mem), names(&before));
                grew += usize::from(long(&op.mem, ANATHEMA) > long(&before, ANATHEMA));
                assert_eq!(fat(&op.mem).lost(), Ok(0));
                assert_eq!(fat(&op.mem).is_folder(path), Ok(true));
                let seen = cuts_of(&before, &op, &mut |at, m, _| {
                    let at = &format!("{kind:?}, {n} others, {path}, {at}");
                    assert_eq!(names(m), names(&before), "{at}");
                    assert_eq!(fat(m).mend(), Ok(vec![]), "{at}");
                    let lost = fat(m).lost().unwrap_or_else(|e| panic!("{at}: {e}"));
                    assert!(lost <= 512, "{at}: {lost}");
                    assert_eq!(fat(m).sweep(&was), Ok(lost), "{at}");
                    // the next try does it, and a file can be put there by the ordinary way
                    let again = Opener::new(m.clone());
                    fat(m).folder("anathema/drivers", &mut || again.settle()).unwrap();
                    let fs = open_fs(&again).unwrap();
                    fs.root_dir().create_file("anathema/drivers/a longer name.kext").unwrap();
                    fs.unmount().unwrap();
                    no_old_names(at, m);
                    assert_eq!(fat(m).lost(), Ok(0), "{at}");
                });
                assert!(seen > 0 || path == "anathema", "nothing was written");
            }
        }
        assert!(grew > 8, "{grew}");
    }
}

/// The bytes behind the end of a folder, which older releases left there, never come to life.
#[test]
fn what_is_behind_the_end_of_a_folder_goes_before_the_end_moves() {
    let m = image(Fat16);
    let f = RawFat::new(&m);
    let all = f.places(ANATHEMA);
    let end = all.iter().position(|at| f.get(*at, 1)[0] == 0).unwrap();
    assert!(end + 3 < all.len());
    let mut old = [b'X'; 32];
    (old[11], old[26], old[27]) = (0x20, 9, 9);
    all[end + 1..].iter().for_each(|at| f.put(*at, &old));
    let before = snapshot(&m);
    fat(&m).room("anathema", 1, &mut || Ok(())).unwrap();
    assert!(all[end..].iter().all(|at| f.get(*at, 32) == [0; 32]));
    assert_eq!(snapshot(&m), before);
}

/// A folder of ours whose removal was cut has a name and no space. It goes, a whole one stays, and so does one in the
/// folder that other systems use too.
#[test]
fn a_folder_that_was_half_removed_goes() {
    for kind in [Fat16, Fat32] {
        let m = image(kind);
        for path in ["anathema/drivers", "anathema/wanted", "anathema/wanted/deep", "EFI/BOOT/theirs"] {
            open_fs(&Opener::new(m.clone())).unwrap().root_dir().create_dir(path).unwrap();
        }
        let f = RawFat::new(&m);
        let free = |folder: &[&[u8; 11]], short: &[u8; 11]| f.set_next(first(&f.get(f.find(folder, short).unwrap(), 32)), 0);
        assert_eq!(fat(&m).mend(), Ok(vec![]));
        free(ANATHEMA, b"DRIVERS    ");
        free(&[b"ANATHEMA   ", b"WANTED     "], b"DEEP       ");
        free(EFI_BOOT, b"THEIRS     ");
        assert_eq!(fat(&m).mend().map(|n| n.len()), Ok(2), "{kind:?}");
        assert_eq!(fat(&m).mend(), Ok(vec![]), "a reset at every start");
        assert_eq!(fat(&m).is_folder("anathema/drivers"), Ok(false));
        assert_eq!(fat(&m).is_folder("anathema/wanted"), Ok(true));
        assert_eq!(fat(&m).is_folder("anathema/wanted/deep"), Ok(false));
        assert!(f.find(EFI_BOOT, b"THEIRS     ").is_some());
    }
}

/// What an older release left: a cluster of a file's bytes at the end of our folder. It goes from the folder, whatever it
/// points to stays what it was.
#[test]
fn old_bytes_in_our_folder_go_and_nobody_elses_files_with_them() {
    for kind in [Fat16, Fat32] {
        let m = image(kind);
        for path in ["EFI/theirs", "EFI/theirs/anathema"] {
            open_fs(&Opener::new(m.clone())).unwrap().root_dir().create_dir(path).unwrap();
        }
        others(&m, &[b"EFI        ", b"THEIRS     "], 3);
        let f = RawFat::new(&m);
        let theirs = first(&f.get(f.find(&[b"EFI        "], b"THEIRS     ").unwrap(), 32));
        // our folder is full, and gets a cluster that was not emptied
        let all = f.places(ANATHEMA);
        for (i, at) in all.iter().enumerate().filter(|(_, at)| f.get(**at, 1)[0] == 0) {
            let mut e = [0u8; 32];
            e[..11].copy_from_slice(format!("FULL{i:04}   ").as_bytes());
            e[11] = 0x20;
            f.put(*at, &e);
        }
        let last = *f.chain(first(&f.get(f.find(&[], b"ANATHEMA   ").unwrap(), 32))).last().unwrap();
        let c = f.free();
        let mut junk: Vec<u8> = (0..f.cluster).map(|i| (i * 7 % 251) as u8 + 1).collect();
        // the first of them happens to look like a folder, and leads into another system's
        junk[..32].fill(0);
        junk[..11].copy_from_slice(b"LEADSAWAY  ");
        junk[11] = 0x10;
        junk[26..28].copy_from_slice(&(theirs as u16).to_le_bytes());
        f.put(f.at(c), &junk);
        f.set_next(c, 0x0FFF_FFFF);
        f.set_next(last, c);
        let folder = f.get(f.at(theirs), f.cluster);
        assert!(fat(&m).lost().is_err());
        let took = fat(&m).mend().unwrap();
        assert_eq!(took.len(), 1, "{took:?}");
        assert_eq!(fat(&m).mend(), Ok(vec![]), "a reset at every start");
        assert_eq!(f.get(f.at(theirs), f.cluster), folder, "{kind:?}: another system's folder was changed");
        let gone = f.get(f.at(c), f.cluster).chunks(32).skip(1).filter(|e| e[0] == GONE).count();
        assert!(gone > 10, "{gone}");
        assert_eq!(snapshot(&m)["efi/boot/bootx64.efi"], fake_loader(1, 3000));
    }
}

#[test]
fn places_of_a_name() {
    assert_eq!([1, 13, 14, 26, 27, 255].map(|n| places(&"x".repeat(n))), [2, 2, 3, 3, 4, 21]);
}

/// A rename cut in the middle leaves a file with two names. The older one goes, its contents stay; but not where a swap
/// that is half done looks the same, and not where it could be another system's.
#[test]
fn of_two_names_for_one_file_the_older_goes() {
    let mut drivers = ANATHEMA.to_vec();
    drivers.push(b"DRIVERS    ");
    let cases: [(&str, &str, &str, Option<&str>); 7] = [
        ("anathema", "a.bin.new", "a.bin", Some("a.bin.new")),
        ("anathema", "a.bin.prev.new", "a.bin.prev", Some("a.bin.prev.new")),
        ("anathema", "a.bin.prev", "a.bin", None),
        ("anathema/drivers", "a.kext.prev", "a.kext", Some("a.kext")),
        ("EFI/BOOT", "BOOTX64.EFI.prev.new", "BOOTX64.EFI.prev", Some("BOOTX64.EFI.prev.new")),
        ("EFI/BOOT", "BOOTX64.EFI.prev", "PUT.NEW", None),
        ("EFI/BOOT", "grubx64.efi.new", "grubx64.efi", None),
    ];
    for kind in [Fat16, Fat32] {
        for (folder, a, b, goes) in cases {
            let op = Opener::new(shared(kind));
            let m = &op.mem;
            fat(m).folder("anathema/drivers", &mut || op.settle()).unwrap();
            let fs = open_fs(&op).unwrap();
            for n in [a, b] {
                let mut f = fs.root_dir().create_file(&format!("{folder}/{n}")).unwrap();
                f.truncate().unwrap();
                f.write_all(&[9; 900]).unwrap();
            }
            fs.unmount().unwrap();
            // the first one takes the contents of the second
            let f = RawFat::new(m);
            let path: Vec<&[u8; 11]> = match folder {
                "anathema" => ANATHEMA.to_vec(),
                "EFI/BOOT" => EFI_BOOT.to_vec(),
                _ => drivers.clone(),
            };
            let of = |name: &str| fat(m).find(&format!("{folder}/{name}")).unwrap().unwrap();
            let at = |name: &str| f.places(&path).into_iter().find(|p| f.get(*p, 11) == of(name).short_name()).unwrap();
            let (one, two) = (at(a), at(b));
            f.chain(first(&f.get(one, 32))).iter().for_each(|c| f.set_next(*c, 0));
            f.put(one + 20, &f.get(two + 20, 2));
            f.put(one + 26, &f.get(two + 26, 6));
            let took = fat(m).mend().unwrap();
            let what = format!("{kind:?}, {folder}: {a} and {b}: {took:?}");
            assert_eq!(took.len(), usize::from(goes.is_some()), "{what}");
            for n in [a, b] {
                let there = snapshot(m).get(&format!("{folder}/{n}").to_lowercase()).cloned();
                assert_eq!(there, (goes != Some(n)).then(|| vec![9; 900]), "{what}");
            }
        }
    }
}

/// A name that came to the drive without the sector before it stands behind the end of its folder, and the next name written
/// there wakes it. It goes from our folder; the one beside other systems stays as it is.
#[test]
fn a_name_behind_the_end_of_our_folder_goes() {
    for kind in [Fat16, Fat32] {
        for (folder, goes) in [(ANATHEMA, true), (EFI_BOOT, false)] {
            let m = shared(kind);
            let f = RawFat::new(&m);
            let p = f.places(folder);
            let end = p.iter().position(|p| f.get(*p, 1) == [0]).unwrap();
            let late = p[end + 2];
            f.put(late, b"WAKES   BIN\x20");
            let was = m.data.lock().unwrap().clone();
            assert_eq!(fat(&m).mend().unwrap().len(), usize::from(goes), "{kind:?}");
            assert_eq!(f.get(late, 12) == [0; 12], goes, "{kind:?}");
            assert!(goes || *m.data.lock().unwrap() == was, "{kind:?}: something was written");
        }
    }
}

/// Another system's loader with two entries, however that came: both stay.
#[test]
fn a_loader_that_has_two_entries_stays() {
    for kind in [Fat16, Fat32] {
        let m = shared(kind);
        let f = RawFat::new(&m);
        let p = f.places(EFI_BOOT);
        let loader = *p.iter().find(|p| f.get(**p, 11) == *b"BOOTX64 EFI").unwrap();
        let end = *p.iter().find(|p| f.get(**p, 1) == [0]).unwrap();
        f.put(end, &f.get(loader, 32));
        let was = m.data.lock().unwrap().clone();
        assert_eq!(fat(&m).mend(), Ok(vec![]), "{kind:?}");
        assert!(*m.data.lock().unwrap() == was, "{kind:?}: something was written");
    }
}

/// [`Fat::create`], [`Fat::rename`] and [`Fat::remove`]: at every cut the file is there whole or not at all, nobody else's
/// is touched, and what is lost can be found again.
#[test]
fn files_beside_a_loader_are_never_there_by_halves() {
    const NEW: &str = "EFI/BOOT/BOOTX64.EFI.new";
    const PREV: &str = "EFI/BOOT/BOOTX64.EFI.prev";
    let data = fake_loader(5, 2300);
    for kind in [Fat16, Fat32] {
        for n in 0..=8 {
            let mut before = shared(kind);
            others(&before, EFI_BOOT, n);
            let was = fat(&before).space(&[]).unwrap();
            let theirs = foreign(&before);
            for step in ["create", "rename", "remove"] {
                let op = Opener::new(before.deep_clone());
                let mut settle = || op.settle();
                match step {
                    "create" => fat(&op.mem).create(NEW, &data, &mut settle),
                    "rename" => fat(&op.mem).rename(NEW, PREV, &mut settle),
                    _ => fat(&op.mem).remove(PREV, &mut settle),
                }
                .unwrap();
                assert_eq!(fat(&op.mem).lost(), Ok(0));
                cuts_of(&before, &op, &mut |at, m, _| {
                    let at = &format!("{kind:?}, {n} others, {step}, {at}");
                    fat(m).mend().unwrap();
                    untouched(at, &theirs, m);
                    let files = snapshot(m);
                    let ours: Vec<_> = files.iter().filter(|(k, _)| k.contains("bootx6") && *k != "efi/boot/bootx64.efi").collect();
                    assert!(ours.len() <= 1 && ours.iter().all(|(k, d)| **d == data && [NEW, PREV].iter().any(|n| n.eq_ignore_ascii_case(k))), "{at}: {:?}", ours.iter().map(|o| o.0).collect::<Vec<_>>());
                    assert!(step != "rename" || ours.len() == 1, "{at}: gone");
                    fat(m).sweep(&was).unwrap_or_else(|e| panic!("{at}: {e}"));
                    assert_eq!(fat(m).lost(), Ok(0), "{at}");
                });
                before = op.mem;
            }
        }
    }
}
