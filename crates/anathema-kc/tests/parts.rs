//! The parts of a collection: packed at the installation, they give the very same collection again on the installed system.
mod support;

use anathema_kc::{link, parts, Config};
use anathema_media::trustcache as tc;
use std::fs;
use std::path::{Path, PathBuf};
use support::*;

const BASE: u64 = 0xffff_ff80_0200_0000;

fn bundle(root: &Path, name: &str, id: &str, exe: Option<&[u8]>, libs: &[&str], extra: &str) -> PathBuf {
    let dir = root.join(format!("{name}.kext"));
    fs::create_dir_all(dir.join("Contents/MacOS")).unwrap();
    let libs: String = libs.iter().map(|l| format!("<key>{l}</key><string>1.0</string>")).collect();
    let exe_key = if exe.is_some() { format!("<key>CFBundleExecutable</key><string>{name}</string>") } else { String::new() };
    let info = format!("<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string>{exe_key}<key>OSBundleLibraries</key><dict>{libs}</dict>{extra}</dict></plist>\n");
    fs::write(dir.join("Contents/Info.plist"), info).unwrap();
    if let Some(bin) = exe {
        fs::write(dir.join("Contents/MacOS").join(name), bin).unwrap();
    }
    dir
}

fn slot() -> Vec<u8> {
    let mut data = vec![0u8; 0x200];
    data.extend_from_slice(b"AnathemaTCSlot1\0");
    data.extend_from_slice(&1024u32.to_le_bytes());
    data.resize(data.len() + 4 + 1024, 0);
    data
}

fn list(n: u8) -> Vec<u8> {
    tc::encode(&[n; 16], &[tc::Entry { cdhash: [n; 20], hash_type: tc::HASH_SHA256, flags: tc::FLAG_M27AOT }]).unwrap()
}

/// Two folders of kexts, one kext inside another, an override, a fat file, a codeless kext and a KPI kext with a symbol list.
fn system(d: &Path) -> Config {
    let (ours, apple) = (d.join("in/ours"), d.join("in/apple"));
    let k = build_kext(&KextSpec { exports: vec![("_kernel_fn", 0xffff_ff80_0010_0000)], ..Default::default() });
    let kernel = d.join("in/kernel");
    fs::create_dir_all(&ours).unwrap();
    fs::write(&kernel, k).unwrap();
    let kext = |exports: Vec<(&'static str, u64)>, imports: Vec<&'static str>, data: Vec<u8>| {
        build_kext(&KextSpec { ext_relocs: (0..imports.len() as u32).map(|i| (0x4100 + 8 * i as i32, exports.len() as u32 + 1 + i, 0, 3, false)).collect(), exports, imports, data, kmod_info_at: Some(0x4000), ..Default::default() })
    };
    bundle(&ours, "Guard", "net.summyt.anathema.guard", Some(&kext(vec![], vec!["_kernel_fn"], slot())), &["com.apple.kpi.iokit"], "");
    let fam = bundle(&apple, "Family", "com.apple.family", Some(&fat(&[(CPU_ARM64, b"other"), (CPU_X86_64, &kext(vec![("_family", 0x1010)], vec![], vec![0; 0x200]))])), &[], "");
    bundle(&fam.join("Contents/PlugIns"), "Inner", "com.apple.family.inner", Some(&kext(vec![], vec!["_family"], vec![0; 0x200])), &["com.apple.family"], "");
    bundle(&apple, "Unused", "com.apple.unused", Some(b"never linked"), &[], "");
    bundle(&apple, "Net", "com.apple.net", Some(b"replaced by the override"), &[], "");
    bundle(&apple, "Pseudo", "com.apple.kpi.iokit", Some(&kext(vec![], vec!["_kernel_fn"], vec![0; 8])), &[], "<key>OSKernelResource</key><true/>");
    bundle(&apple, "Quiet", "com.apple.quiet", Some(b"left out by the options"), &[], "");
    let net = bundle(&d.join("in/changed"), "Net", "com.apple.net", Some(&kext(vec![], vec!["_kernel_fn"], vec![7; 0x200])), &[], "");
    Config {
        kernel,
        ext: vec![ours, apple],
        base: BASE,
        roots: ["net.summyt.anathema.guard", "com.apple.family.inner", "com.apple.net", "com.apple.quiet"].map(String::from).to_vec(),
        overrides: vec![("com.apple.net".into(), net)],
        codeless: vec!["com.apple.quiet".into()],
        personality_string: vec![("com.apple.net".into(), "a".into(), "b".into(), "c".into())],
        ..Default::default()
    }
}

#[test]
fn the_parts_make_the_same_collection_again() {
    let d = temp_dir("parts-same");
    let cfg = system(&d);
    // as it was before there were parts: the list goes into the kext, then the link
    let guard = cfg.ext[0].join("Guard.kext/Contents/MacOS/Guard");
    let clean = fs::read(&guard).unwrap();
    let mut with_list = clean.clone();
    tc::embed(&mut with_list, &list(5)).unwrap();
    fs::write(&guard, with_list).unwrap();
    let before = link(&cfg).unwrap().xkc;
    fs::write(&guard, clean).unwrap();

    let (rec, linked) = parts::pack(&cfg, &d.join("parts")).unwrap();
    assert_eq!(linked.missing.len(), 0);
    // nothing of the build is needed after this
    fs::remove_dir_all(d.join("in")).unwrap();
    assert_eq!(parts::unpack(&d.join("parts"), &d.join("un")).unwrap(), rec);
    let again = parts::complete(link(&parts::config(&d.join("un")).unwrap()).unwrap(), &list(5)).unwrap();
    assert!(again == before, "another collection");
    // the record knows an installation's collection whatever its list is
    assert_eq!(parts::bare(&again).unwrap(), rec.collection);
    let other = parts::complete(link(&parts::config(&d.join("un")).unwrap()).unwrap(), &list(6)).unwrap();
    assert!(other != again && parts::bare(&other).unwrap() == rec.collection);
    let names: Vec<String> = walk(&d.join("un"));
    assert!(names.iter().any(|n| n == "ext1/Family.kext/Contents/PlugIns/Inner.kext/Contents/MacOS/Inner"), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("Unused") || n.contains("Quiet.kext/Contents/MacOS")), "only what the link read: {names:?}");
    fs::remove_dir_all(&d).unwrap();
}

/// Without AnathemaUSB2 the link leaves Apple's EHCI drivers out; the parts then lack them, and an installation links from those
#[test]
fn what_the_link_left_out_is_no_root_of_the_parts() {
    let d = temp_dir("parts-left-out");
    let mut cfg = system(&d);
    let ehci = "com.apple.driver.usb.AppleUSBEHCI";
    bundle(&cfg.ext[1], "AppleUSBEHCI", ehci, Some(&build_kext(&KextSpec { imports: vec!["_kernel_fn"], ext_relocs: vec![(0x4100, 1, 0, 3, false)], data: vec![0; 0x200], kmod_info_at: Some(0x4000), ..Default::default() })), &[], "");
    cfg.roots.push(ehci.into());
    let (rec, linked) = parts::pack(&cfg, &d.join("parts")).unwrap();
    assert!(linked.report.lines.iter().any(|l| l.starts_with(&format!("LEFT OUT {ehci}"))), "{:?}", linked.report.lines);
    parts::unpack(&d.join("parts"), &d.join("un")).unwrap();
    let again = parts::complete(link(&parts::config(&d.join("un")).unwrap()).unwrap(), &list(5)).unwrap();
    assert_eq!(parts::bare(&again).unwrap(), rec.collection);
    fs::remove_dir_all(&d).unwrap();
}

fn walk(d: &Path) -> Vec<String> {
    fn go(d: &Path, root: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() { go(&e.path(), root, out) } else { out.push(e.path().strip_prefix(root).unwrap().to_string_lossy().into()) }
        }
    }
    let mut v = Vec::new();
    go(d, d, &mut v);
    v
}

/// The installers of 0.1.3 and 0.1.4 took the list of roots apart at every space, comments and all, and had one mistyped id
/// in it. Their link skipped such names, so they stand in the parts of every PC installed with them.
#[test]
fn names_no_kext_ever_had_do_not_spoil_the_parts_of_older_installers() {
    let d = temp_dir("parts-old-names");
    let cfg = system(&d);
    let p = d.join("parts");
    let (rec, _) = parts::pack(&cfg, &p).unwrap();
    let mut files = Vec::new();
    for e in tar::Archive::new(flate2::read::GzDecoder::new(&fs::read(p.join(parts::ARCHIVE)).unwrap()[..])).entries().unwrap() {
        let mut e = e.unwrap();
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut e, &mut data).unwrap();
        files.push((e.path().unwrap().into_owned(), data));
    }
    let mut out = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (name, mut data) in files {
        if name == Path::new("link.json") {
            let mut j: serde_json::Value = serde_json::from_slice(&data).unwrap();
            let roots = j["roots"].as_array_mut().unwrap();
            roots.extend(["hdiutil", "and", "tools/xcp/loadkexts.c", "com.apple.driver.usb.AppleUSBAudio"].map(Into::into));
            data = serde_json::to_vec(&j).unwrap();
        }
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        out.append_data(&mut h, &name, &data[..]).unwrap();
    }
    let old = out.into_inner().unwrap().finish().unwrap();
    fs::write(p.join(parts::ARCHIVE), &old).unwrap();
    let rec = parts::Record { sha256: anathema_media::hash::sha256(&old), ..rec };
    fs::write(p.join(parts::RECORD), rec.to_json()).unwrap();

    parts::unpack(&p, &d.join("un")).unwrap();
    let mut cfg2 = parts::config(&d.join("un")).unwrap();
    assert_eq!(cfg2.roots, cfg.roots, "the real ones stay, the replaced and the codeless kext too");
    let again = parts::complete(link(&cfg2).unwrap(), &list(5)).unwrap();
    assert_eq!(parts::bare(&again).unwrap(), rec.collection, "another collection");
    // a name asked for now is still looked at
    cfg2.roots.push("com.test.typo".into());
    assert_eq!(link(&cfg2).err().unwrap().to_string(), "no kext for these roots: com.test.typo");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn packing_is_the_same_twice_and_carries_no_list() {
    let d = temp_dir("parts-twice");
    let cfg = system(&d);
    parts::pack(&cfg, &d.join("a")).unwrap();
    parts::pack(&cfg, &d.join("b")).unwrap();
    for f in [parts::ARCHIVE, parts::RECORD] {
        assert!(fs::read(d.join("a").join(f)).unwrap() == fs::read(d.join("b").join(f)).unwrap(), "{f}");
    }
    let guard = cfg.ext[0].join("Guard.kext/Contents/MacOS/Guard");
    let mut x = fs::read(&guard).unwrap();
    tc::embed(&mut x, &list(5)).unwrap();
    fs::write(&guard, x).unwrap();
    assert!(parts::pack(&cfg, &d.join("c")).unwrap_err().to_string().contains("own list"));
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn damaged_parts_are_refused() {
    let d = temp_dir("parts-bad");
    let cfg = system(&d);
    let p = d.join("parts");
    assert!(parts::record(&p).unwrap().is_none());
    parts::pack(&cfg, &p).unwrap();
    let mut a = fs::read(p.join(parts::ARCHIVE)).unwrap();
    let half = a.len() / 2;
    a[half] ^= 1;
    fs::write(p.join(parts::ARCHIVE), &a).unwrap();
    assert!(parts::unpack(&p, &d.join("un")).unwrap_err().to_string().contains("damaged"));
    assert!(!d.join("un").exists(), "nothing is unpacked from a damaged archive");
    fs::write(p.join(parts::RECORD), "{}").unwrap();
    assert!(parts::unpack(&p, &d.join("un")).is_err());
    fs::remove_dir_all(&d).unwrap();
}

/// A PC with the card of a driver nobody has run yet has two collections; the parts give either again, with the guard in both.
#[test]
fn the_parts_make_the_collection_without_new_drivers_too() {
    const NEW: &str = "net.summyt.anathema.new";
    let d = temp_dir("parts-new");
    let mut cfg = system(&d);
    let exe = build_kext(&KextSpec { imports: vec!["_kernel_fn"], ext_relocs: vec![(0x4100, 1, 0, 3, false)], data: vec![3; 0x200], kmod_info_at: Some(0x4000), ..Default::default() });
    bundle(&cfg.ext[0], "New", NEW, Some(&exe), &["com.apple.kpi.iokit"], "");
    cfg.roots.push(NEW.into());
    let p = d.join("parts");
    let (rec, linked) = parts::pack_with_new(&cfg, &[NEW.into()], &p).unwrap();
    // the second one as the build links it: from unpacked parts
    parts::unpack(&p, &d.join("second")).unwrap();
    parts::leave_out(&d.join("second"), &[NEW.into()]).unwrap();
    let less = link(&parts::config(&d.join("second")).unwrap()).unwrap();
    let ids = |o: &anathema_kc::Output| o.chosen.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    assert!(ids(&linked).contains(&NEW.to_string()) && !ids(&less).contains(&NEW.to_string()));
    for (what, o) in [("all", &linked), ("without the new driver", &less)] {
        assert!(ids(o).contains(&"net.summyt.anathema.guard".to_string()), "{what}: no guard");
    }
    let (all, less) = (parts::complete(linked, &list(5)).unwrap(), parts::complete(less, &list(6)).unwrap());
    assert_eq!(rec.made(&all), Some(&[][..]));
    assert_eq!(rec.made(&less), Some(&[NEW.to_string()][..]));
    let mut other = less.clone();
    *other.last_mut().unwrap() ^= 1;
    assert_eq!(rec.made(&other), None);
    // the record on the disk says the same, and one without a second collection knows only its own
    assert_eq!(parts::record(&p).unwrap(), Some(rec));
    let (one, _) = parts::pack(&cfg, &d.join("one")).unwrap();
    assert!(one.without_new.is_none() && one.made(&less).is_none() && one.made(&all).is_some());
    assert!(!walk(&d.join("second")).iter().any(|n| n.contains("New.kext")), "whoever adds a driver keeps what is there");
    fs::remove_dir_all(&d).unwrap();
}
