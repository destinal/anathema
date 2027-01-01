mod support;

use anathema_kc::{link, parts, Config};
use anathema_media::plist::{self, Value};
use std::fs;
use std::path::{Path, PathBuf};
use support::*;

const BASE: u64 = 0xffff_ff80_0200_0000;

fn rd64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
fn rd32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// Writes `<root>/<name>.kext` with an Info.plist and, when given, Contents/MacOS/<name>.
fn bundle(root: &Path, name: &str, id: &str, exe: Option<&[u8]>, libs: &[&str], extra: &str) -> PathBuf {
    let dir = root.join(format!("{name}.kext"));
    fs::create_dir_all(dir.join("Contents/MacOS")).unwrap();
    let libs: String = libs.iter().map(|l| format!("<key>{l}</key><string>1.0</string>")).collect();
    let exe_key = if exe.is_some() { format!("<key>CFBundleExecutable</key><string>{name}</string>") } else { String::new() };
    let info = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string>{exe_key}<key>OSBundleLibraries</key><dict>{libs}</dict>{extra}</dict></plist>\n"
    );
    fs::write(dir.join("Contents/Info.plist"), info).unwrap();
    if let Some(bin) = exe {
        fs::write(dir.join("Contents/MacOS").join(name), bin).unwrap();
    }
    dir
}

fn kernel(dir: &Path) -> PathBuf {
    let k = build_kext(&KextSpec { exports: vec![("_kernel_fn", 0xffff_ff80_0010_0000)], ..Default::default() });
    let p = dir.join("kernel");
    fs::write(&p, k).unwrap();
    p
}

fn cfg(dir: &Path, ext: Vec<PathBuf>, roots: &[&str]) -> Config {
    Config {
        kernel: kernel(dir),
        ext,
        base: BASE,
        roots: roots.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    }
}

/// Offset in the xkc.bin file of image offset `at` in the kext loaded at `load`.
fn at(load: u64, at: u64) -> usize {
    (64 + load - BASE + at) as usize
}

fn map_load(map: &str, id: &str) -> u64 {
    let line = map.lines().find(|l| l.starts_with(&format!("{id} "))).expect("kext in map");
    u64::from_str_radix(line.split(' ').nth(1).unwrap().trim_start_matches("0x"), 16).unwrap()
}

fn infos(xkc: &[u8]) -> Vec<Value> {
    let off = rd64(xkc, 24) as usize + 64;
    let len = rd64(xkc, 32) as usize;
    let text = std::str::from_utf8(&xkc[off..off + len - 1]).unwrap();
    plist::parse(text).unwrap().get("_PrelinkInfoDictionary").unwrap().as_array().unwrap().to_vec()
}

fn info_for<'a>(all: &'a [Value], id: &str) -> &'a Value {
    all.iter().find(|v| v.get("CFBundleIdentifier").and_then(Value::as_str) == Some(id)).expect("record")
}

fn spec_a() -> KextSpec {
    KextSpec { exports: vec![("_foo", 0x1010)], data: vec![0; 0x200], kmod_info_at: Some(0x4000), ..Default::default() }
}

fn spec_b(imports: Vec<&'static str>) -> KextSpec {
    KextSpec { imports, data: vec![0; 0x200], kmod_info_at: Some(0x4000), ..Default::default() }
}

#[test]
fn links_two_kexts_and_resolves_dependency() {
    let dir = temp_dir("dep");
    let ext = dir.join("ext");
    bundle(&ext, "A", "com.test.a", Some(&build_kext(&spec_a())), &[], "");
    let mut b = spec_b(vec!["_foo", "_kernel_fn"]);
    b.data[0x08..0x10].copy_from_slice(&8u64.to_le_bytes());
    b.ext_relocs = vec![(0x4008, b.import_index("_foo"), 0, 3, false), (0x4010, b.import_index("_kernel_fn"), 0, 3, false)];
    bundle(&ext, "B", "com.test.b", Some(&build_kext(&b)), &["com.test.a"], "");
    let out = link(&cfg(&dir, vec![ext], &["com.test.b"])).unwrap();
    let (la, lb) = (map_load(&out.map, "com.test.a"), map_load(&out.map, "com.test.b"));
    assert_eq!(la, BASE, "dependencies link first");
    assert_eq!(lb, BASE + 0x8000);
    assert_eq!(rd64(&out.xkc, at(lb, 0x4008)), la + 0x1010 + 8, "S + addend");
    assert_eq!(rd64(&out.xkc, at(lb, 0x4010)), 0xffff_ff80_0010_0000, "kernel symbol");
}

#[test]
fn branch_reloc_is_pc_relative() {
    let dir = temp_dir("branch");
    let ext = dir.join("ext");
    bundle(&ext, "A", "com.test.a", Some(&build_kext(&spec_a())), &[], "");
    let mut b = spec_b(vec!["_foo"]);
    b.text = vec![0xe8, 0, 0, 0, 0, 0xc3];
    b.ext_relocs = vec![(0x1001, b.import_index("_foo"), 2, 2, true)];
    bundle(&ext, "B", "com.test.b", Some(&build_kext(&b)), &["com.test.a"], "");
    let out = link(&cfg(&dir, vec![ext], &["com.test.b"])).unwrap();
    let (la, lb) = (map_load(&out.map, "com.test.a"), map_load(&out.map, "com.test.b"));
    let got = i32::from_le_bytes(out.xkc[at(lb, 0x1001)..at(lb, 0x1001) + 4].try_into().unwrap()) as i64;
    assert_eq!(got, (la + 0x1010) as i64 - (lb + 0x1001 + 4) as i64);
}

#[test]
fn local_reloc_adds_load_address() {
    let dir = temp_dir("local");
    let ext = dir.join("ext");
    let mut a = spec_a();
    a.data[0x10..0x18].copy_from_slice(&0x1234u64.to_le_bytes());
    a.local_relocs = vec![0x4010];
    bundle(&ext, "A", "com.test.a", Some(&build_kext(&a)), &[], "");
    let out = link(&cfg(&dir, vec![ext], &["com.test.a"])).unwrap();
    assert_eq!(rd64(&out.xkc, at(BASE, 0x4010)), BASE + 0x1234);
}

#[test]
fn unresolved_symbol_points_at_stub_and_is_reported() {
    let dir = temp_dir("unres");
    let ext = dir.join("ext");
    let mut b = spec_b(vec!["_nope"]);
    b.ext_relocs = vec![(0x4008, b.import_index("_nope"), 0, 3, false)];
    bundle(&ext, "B", "com.test.b", Some(&build_kext(&b)), &[], "");
    let out = link(&cfg(&dir, vec![ext], &["com.test.b"])).unwrap();
    let total = rd64(&out.xkc, 16);
    assert_eq!(rd64(&out.xkc, at(BASE, 0x4008)), BASE + total + 0xe0000 + 0x1800);
    let text = out.report.to_string();
    assert!(text.contains("UNRESOLVED symbols (1):\n   _nope ['com.test.b']\n"), "{text}");
}

/// `com.apple.driver.usb.AppleUSBAudio` stood in tools/kc-roots.txt; the kext is called com.apple.driver.AppleUSBAudio.
#[test]
fn a_root_without_a_kext_is_an_error() {
    let dir = temp_dir("noroot");
    let ext = dir.join("ext");
    bundle(&ext, "B", "com.test.b", Some(&build_kext(&spec_b(vec![]))), &[], "");
    let e = link(&cfg(&dir, vec![ext], &["com.test.b", "com.test.usb.b"])).err().expect("linked without a word");
    assert_eq!(e.to_string(), "no kext for these roots: com.test.usb.b");
}

/// The checks that search this list must see the last symbol and the last kext too
#[test]
fn every_unresolved_symbol_and_kext_is_reported() {
    let dir = temp_dir("unres-many");
    let ext = dir.join("ext");
    let names: Vec<&'static str> = (0..45).map(|i| &*format!("_nope{i:02}").leak()).collect();
    let mut b = spec_b(names.clone());
    b.ext_relocs = names.iter().map(|n| (0x4008, b.import_index(n), 0, 3, false)).collect();
    bundle(&ext, "B", "com.test.b", Some(&build_kext(&b)), &[], "");
    let mut last = spec_b(vec!["_nope44"]);
    last.ext_relocs = vec![(0x4008, last.import_index("_nope44"), 0, 3, false)];
    for id in ["c", "d", "e"] {
        bundle(&ext, id, &format!("com.test.{id}"), Some(&build_kext(&last)), &[], "");
    }
    let out = link(&cfg(&dir, vec![ext], &["com.test.b", "com.test.c", "com.test.d", "com.test.e"])).unwrap();
    let text = out.report.to_string();
    assert!(text.contains("UNRESOLVED symbols (45):\n"), "{text}");
    assert!(text.contains("   _nope44 ['com.test.b', 'com.test.c', 'com.test.d', 'com.test.e']\n"), "{text}");
}

#[test]
fn kmod_info_gets_each_kexts_own_size() {
    let dir = temp_dir("kmod");
    let ext = dir.join("ext");
    let a = spec_a();
    let b = KextSpec { data: vec![0; 0x4100], ..spec_b(vec![]) };
    let (abin, bbin) = (build_kext(&a), build_kext(&b));
    bundle(&ext, "A", "com.test.a", Some(&abin), &[], "");
    bundle(&ext, "B", "com.test.b", Some(&bbin), &["com.test.a"], "");
    let out = link(&cfg(&dir, vec![ext], &["com.test.b"])).unwrap();
    for (id, bin, size) in [("com.test.a", &abin, 0x8000u64), ("com.test.b", &bbin, 0xc000)] {
        let load = map_load(&out.map, id);
        let hdr_size = 32 + rd32(bin, 20) as u64;
        let k = at(load, 0x4000 + 156);
        assert_eq!((rd64(&out.xkc, k), rd64(&out.xkc, k + 8), rd64(&out.xkc, k + 16)), (load, size, hdr_size), "{id}");
        // third segment command is __LINKEDIT: vmaddr = load + own size, the rest zero
        let lc = 32 + 2 * (72 + 80);
        assert_eq!(rd64(&out.xkc, at(load, lc as u64 + 24)), load + size, "{id} linkedit");
        assert_eq!(rd32(&out.xkc, at(load, 24)) & 0x8000_0000, 0x8000_0000, "{id} MH_DYLIB_IN_CACHE");
        // LC_SYMTAB pointed into that linkedit: emptied, or XNU's panic backtrace reads past the image
        let (mut off, mut seen) = (32u64, false);
        for _ in 0..rd32(&out.xkc, at(load, 16)) {
            let (c, s) = (rd32(&out.xkc, at(load, off)), rd32(&out.xkc, at(load, off + 4)));
            if c == 2 {
                seen = true;
                assert_eq!((rd64(&out.xkc, at(load, off + 8)), rd64(&out.xkc, at(load, off + 16))), (0, 0), "{id} LC_SYMTAB");
            }
            off += s as u64;
        }
        assert!(seen, "{id}: test kext has no LC_SYMTAB");
    }
}

/// all our drivers with Apple's everyday ones are close to 504 KB without indentation, and over it with
#[test]
fn a_list_of_600_kb_links() {
    let dir = temp_dir("biglist");
    let ext = dir.join("ext");
    let extra = format!("<key>Pad</key><string>{}</string>", "x".repeat(600 << 10));
    bundle(&ext, "A", "com.test.a", Some(&build_kext(&spec_a())), &[], &extra);
    let x = link(&cfg(&dir, vec![ext], &["com.test.a"])).unwrap().xkc;
    let end = rd64(&x, 24) + rd64(&x, 32);
    assert!(end <= rd64(&x, 56) - 0x4000, "the loader's sandbox tables would overwrite the list");
}

/// A collection whose list is exactly `len` bytes long, linked by both linkers: the list's room each one saw, or None when it refused.
fn list_of(tag: &str, len: u64) -> [Option<u64>; 2] {
    let dir = temp_dir(tag);
    let ext = dir.join("ext");
    let set = |pad: usize| {
        let extra = format!("<key>Pad</key><string>{}</string>", "x".repeat(pad));
        bundle(&ext, "A", "com.test.a", Some(&build_kext(&spec_a())), &[], &extra);
        cfg(&dir, vec![ext.clone()], &["com.test.a"])
    };
    // free bytes between the end of the list and the 8 KB the loader takes
    let room = |x: &[u8]| (rd64(x, 56) - 0x4000).checked_sub(rd64(x, 24) + rd64(x, 32)).expect("the loader's tables overwrite the list");
    let short = rd64(&link(&set(0)).unwrap().xkc, 32);
    let c = set((len - short) as usize);
    let ours = match link(&c) {
        Ok(o) => Some(o.xkc),
        Err(e) => { assert!(e.to_string().contains(link::PLIST_FULL), "{e}"); None }
    };
    let out = dir.join("py.bin");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/kcbuild.py");
    let r = std::process::Command::new("python3").arg(script).arg("--kernel").arg(&c.kernel).arg("--ext").arg(&ext)
        .args(["--base", &format!("{BASE:#x}"), "com.test.a", "--out"]).arg(&out).output().expect("python3");
    let theirs = if r.status.success() { Some(fs::read(&out).unwrap()) } else {
        let e = String::from_utf8_lossy(&r.stderr).into_owned();
        assert!(e.contains(link::PLIST_FULL), "{e}");
        None
    };
    [ours, theirs].map(|x| x.map(|x| { assert_eq!(rd64(&x, 32), len); room(&x) }))
}

/// the loader clears the last 8 KB of the reserve, so a list may end right before them and not one byte later
#[test]
fn the_list_stops_where_the_loaders_tables_begin() {
    assert_eq!(list_of("listfits", 0xde000), [Some(0), Some(0)]);
    assert_eq!(list_of("listlong", 0xde001), [None, None]);
}

#[test]
fn header_layout() {
    let dir = temp_dir("hdr");
    let ext = dir.join("ext");
    bundle(&ext, "A", "com.test.a", Some(&build_kext(&spec_a())), &[], "");
    let out = link(&cfg(&dir, vec![ext.clone()], &["com.test.a"])).unwrap();
    let x = &out.xkc;
    let (magic, base, total, poff, plen, cc_start, cc_kmod, blen) =
        (rd64(x, 0), rd64(x, 8), rd64(x, 16), rd64(x, 24), rd64(x, 32), rd64(x, 40), rd64(x, 48), rd64(x, 56));
    assert_eq!((magic, base, total, poff), (0x434b_5841_4e41, BASE, 0x8000, 0x8000));
    assert_eq!((cc_start, cc_kmod), (0, 0));
    assert_eq!(blen, poff + 0xe0000 + 0x2000);
    assert_eq!(x.len() as u64, 64 + blen);
    let p = &x[64 + poff as usize..64 + (poff + plen) as usize];
    assert!(p.starts_with(b"<?xml version=\"1.0\""));
    assert_eq!(p.last(), Some(&0));
    assert_eq!(out.map, format!("com.test.a {BASE:#x} 0x8000 {}\n", ext.join("A.kext").join("Contents").join("MacOS").join("A").display()));
    let text = out.report.to_string();
    assert!(text.starts_with("kexts selected: 1 (with code: 1)\nblock 0x8000 bytes, plist "), "{text}");
    assert!(text.contains("relocs: {'ext64': 0, 'branch': 0, 'rebase': 0}\ncorecrypto start 0x0 kmod 0x0\n"), "{text}");
}

#[test]
fn prelink_keys_and_codeless_and_strip_edit_plist() {
    let dir = temp_dir("plist");
    let ext = dir.join("ext");
    bundle(
        &ext,
        "A",
        "com.test.a",
        Some(&build_kext(&spec_a())),
        &[],
        "<key>Drop</key><string>x</string><key>IOKitPersonalities</key><dict><key>Keep</key><dict/><key>Gone</key><dict/></dict>\
         <key>IOKitPersonalities_x86_64</key><dict><key>Gone</key><dict/></dict>",
    );
    bundle(&ext, "C", "com.test.c", Some(&build_kext(&spec_a())), &[], "<key>IOKitPersonalities</key><dict/>");
    bundle(&ext, "R", "com.test.r", None, &[], "<key>OSKernelResource</key><true/>");
    let mut c = cfg(&dir, vec![ext], &["com.test.a", "com.test.c"]);
    c.codeless = vec!["com.test.c".into()];
    c.strip = vec![("com.test.a".into(), "Drop".into())];
    c.drop_personality = vec![("com.test.a".into(), "Gone".into())];
    c.set_true = vec![("com.test.a".into(), "OSBundleRequired".into())];
    c.personality_string = vec![("com.test.a".into(), "Keep".into(), "HIDDefaultBehavior".into(), "".into())];
    let out = link(&c).unwrap();
    let all = infos(&out.xkc);
    assert_eq!(all.len(), 3, "roots plus the kernel resource");
    let a = info_for(&all, "com.test.a");
    assert!(a.get("Drop").is_none());
    for key in ["IOKitPersonalities", "IOKitPersonalities_x86_64"] {
        assert!(a.get(key).expect(key).get("Gone").is_none(), "{key}");
    }
    let keep = a.get("IOKitPersonalities").unwrap().get("Keep").expect("Keep");
    assert_eq!(keep.get("HIDDefaultBehavior").and_then(Value::as_str), Some(""));
    assert_eq!(a.get("OSBundleRequired").and_then(Value::as_bool), Some(true));
    assert_eq!(a.get("_PrelinkBundlePath").and_then(Value::as_str), Some("/System/Library/Extensions/A.kext"));
    assert_eq!(a.get("_PrelinkExecutableRelativePath").and_then(Value::as_str), Some("Contents/MacOS/A"));
    assert_eq!(a.get("_PrelinkExecutableLoadAddr").and_then(Value::as_int), Some(BASE as i64));
    assert_eq!(a.get("_PrelinkExecutableSize").and_then(Value::as_int), Some(0x8000));
    assert_eq!(a.get("_PrelinkKmodInfo").and_then(Value::as_int), Some((BASE + 0x4000) as i64));
    let cr = info_for(&all, "com.test.c");
    assert!(cr.get("CFBundleExecutable").is_none() && cr.get("IOKitPersonalities").is_none());
    assert!(cr.get("_PrelinkExecutableLoadAddr").is_none());
    assert!(info_for(&all, "com.test.r").get("_PrelinkExecutableLoadAddr").is_none());
    assert!(!out.map.contains("com.test.c"));
}

#[test]
fn undefer_drops_iomatchdefer_from_the_named_bundle_only() {
    let dir = temp_dir("undefer");
    let ext = dir.join("ext");
    let p = "<key>IOKitPersonalities</key><dict><key>Kbd</key><dict><key>IOMatchDefer</key><true/><key>IOProviderClass</key><string>IOUSBHostInterface</string></dict></dict>";
    bundle(&ext, "A", "com.test.a", Some(&build_kext(&spec_a())), &[], p);
    bundle(&ext, "C", "com.test.c", Some(&build_kext(&spec_a())), &[], p);
    let mut c = cfg(&dir, vec![ext], &["com.test.a", "com.test.c"]);
    c.undefer = vec!["com.test.a".into()];
    let all = infos(&link(&c).unwrap().xkc);
    let kbd = |id: &str| info_for(&all, id).get("IOKitPersonalities").and_then(|p| p.get("Kbd")).cloned().unwrap();
    assert!(kbd("com.test.a").get("IOMatchDefer").is_none());
    assert_eq!(kbd("com.test.a").get("IOProviderClass").and_then(Value::as_str), Some("IOUSBHostInterface"));
    assert_eq!(kbd("com.test.c").get("IOMatchDefer").and_then(Value::as_bool), Some(true));
}

#[test]
fn prefer_last_takes_bundle_from_last_ext() {
    let dir = temp_dir("prefer");
    let (e1, e2) = (dir.join("e1"), dir.join("e2"));
    bundle(&e1, "A", "com.test.a", Some(&build_kext(&spec_a())), &[], "<key>From</key><string>first</string>");
    bundle(&e2, "A", "com.test.a", Some(&build_kext(&spec_a())), &[], "<key>From</key><string>last</string>");
    let first = link(&cfg(&dir, vec![e1.clone(), e2.clone()], &["com.test.a"])).unwrap();
    assert_eq!(info_for(&infos(&first.xkc), "com.test.a").get("From").and_then(Value::as_str), Some("first"));
    let mut c = cfg(&dir, vec![e1, e2], &["com.test.a"]);
    c.prefer_last = vec!["com.test.a".into()];
    let last = link(&c).unwrap();
    assert_eq!(info_for(&infos(&last.xkc), "com.test.a").get("From").and_then(Value::as_str), Some("last"));
}

#[test]
fn unhandled_reloc_kind_is_an_error() {
    let dir = temp_dir("badreloc");
    let ext = dir.join("ext");
    let mut b = spec_b(vec!["_kernel_fn"]);
    b.ext_relocs = vec![(0x4008, b.import_index("_kernel_fn"), 1, 2, false)];
    bundle(&ext, "B", "com.test.b", Some(&build_kext(&b)), &[], "");
    let err = link(&cfg(&dir, vec![ext], &["com.test.b"])).unwrap_err().to_string();
    assert_eq!(err, "unhandled ext reloc (1, 2, 0) in com.test.b");
}

#[test]
fn reserved_slot_names_parse() {
    use anathema_kc::link::reserved_slot_class;
    assert_eq!(reserved_slot_class("__ZN17IOHIDEventService28_RESERVEDIOHIDEventService14Ev").as_deref(), Some("IOHIDEventService"));
    assert_eq!(reserved_slot_class("__ZN11IOHIDDevice22_RESERVEDIOHIDDevice12Ev").as_deref(), Some("IOHIDDevice"));
    assert_eq!(reserved_slot_class("__ZN11IOHIDDevice5startEP9IOService"), None);
    assert_eq!(reserved_slot_class("__ZN11IOHIDDevice21_RESERVEDIOHIDDeviceXEv"), None);
    assert_eq!(reserved_slot_class("__ZN11IOHIDDevice20_RESERVEDIOServiceX1Ev"), None);
    assert_eq!(reserved_slot_class("_foo"), None);
}

#[test]
fn reserved_vtable_slot_takes_the_parent_class_entry() {
    let dir = temp_dir("reserved");
    let ext = dir.join("ext");
    // parent: vtable of HBase at 0x4100 (two header words, then slots), slot 1 now a real method at 0x1020
    let mut a = spec_a();
    a.exports.push(("__ZTV5HBase", 0x4100));
    a.data[0x110..0x118].copy_from_slice(&0x1010u64.to_le_bytes());
    a.data[0x118..0x120].copy_from_slice(&0x1020u64.to_le_bytes());
    a.local_relocs = vec![0x4110, 0x4118];
    bundle(&ext, "A", "com.test.a", Some(&build_kext(&a)), &[], "");
    // child: its own vtable at 0x4200 still names HBase's old padding method in slot 1
    let mut b = spec_b(vec!["_foo", "__ZN5HBase15_RESERVEDHBase0Ev"]);
    b.locals.push(("__ZTV6HChild", 0x4200));
    b.ext_relocs = vec![
        (0x4210, b.import_index("_foo"), 0, 3, false),
        (0x4218, b.import_index("__ZN5HBase15_RESERVEDHBase0Ev"), 0, 3, false),
    ];
    bundle(&ext, "B", "com.test.b", Some(&build_kext(&b)), &["com.test.a"], "");
    let out = link(&cfg(&dir, vec![ext], &["com.test.b"])).unwrap();
    let (la, lb) = (map_load(&out.map, "com.test.a"), map_load(&out.map, "com.test.b"));
    assert_eq!(rd64(&out.xkc, at(lb, 0x4210)), la + 0x1010);
    assert_eq!(rd64(&out.xkc, at(lb, 0x4218)), la + 0x1020, "slot 1 comes from HBase's vtable");
    let text = out.report.to_string();
    assert!(!text.contains("UNRESOLVED"), "{text}");
    assert!(text.contains("reserved vtable slots filled from the parent class: 1 (1 symbols)"), "{text}");
}

/// Base (three methods) in one kext; Mid overrides slot 1 and Leaf derives from Mid in another. Both name Base's methods
/// for everything they don't define, as a compiler does when Mid's header hides the override.
#[test]
fn inherited_vtable_slot_takes_the_direct_parents_override() {
    let dir = temp_dir("inherited");
    let ext = dir.join("ext");
    let mut a = spec_a();
    a.exports = vec![
        ("__ZTV4Base", 0x4100), ("__ZN4Base10gMetaClassE", 0x4180), ("__ZNK4Base7releaseEv", 0x1010), ("__ZN4Base4freeEv", 0x1020),
        ("__ZTV3Mid", 0x4140), ("__ZN3Mid10superClassE", 0x4190), ("__ZN3Mid10gMetaClassE", 0x4198), ("__ZNK3Mid7releaseEv", 0x1030),
    ];
    for (at, v) in [(0x110, 0x1010u64), (0x118, 0x1020), (0x150, 0x1030), (0x158, 0x1020), (0x190, 0x4180)] {
        a.data[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    a.local_relocs = vec![0x4110, 0x4118, 0x4150, 0x4158, 0x4190];
    bundle(&ext, "A", "com.test.a", Some(&build_kext(&a)), &[], "");

    let mut b = spec_b(vec!["__ZNK4Base7releaseEv", "__ZN4Base4freeEv", "__ZN3Mid10gMetaClassE"]);
    // Kid : Mid defines slot 1 itself; Aby : Kid is named so that its mangled name sorts before its parent's
    b.locals = vec![
        ("__ZTV3Kid", 0x4040), ("__ZN3Kid10superClassE", 0x40c0), ("__ZN3Kid10gMetaClassE", 0x40c8), ("__ZN3Kid4freeEv", 0x1040),
        ("__ZTV3Aby", 0x4080), ("__ZN3Aby10superClassE", 0x40d0), ("__ZN3Aby10gMetaClassE", 0x40d8),
    ];
    b.data[0x58..0x60].copy_from_slice(&0x1040u64.to_le_bytes());
    b.data[0xd0..0xd8].copy_from_slice(&0x40c8u64.to_le_bytes());
    b.local_relocs = vec![0x4058, 0x40d0];
    let (rel, free, meta) = (b.import_index("__ZNK4Base7releaseEv"), b.import_index("__ZN4Base4freeEv"), b.import_index("__ZN3Mid10gMetaClassE"));
    b.ext_relocs = vec![
        (0x4050, rel, 0, 3, false),
        (0x40c0, meta, 0, 3, false),
        (0x4090, rel, 0, 3, false),
        (0x4098, free, 0, 3, false),
        (0x4120, rel, 0, 3, false), // a pointer outside any vtable stays as bound
    ];
    bundle(&ext, "B", "com.test.b", Some(&build_kext(&b)), &["com.test.a"], "");
    let out = link(&cfg(&dir, vec![ext], &["com.test.b"])).unwrap();
    let (la, lb) = (map_load(&out.map, "com.test.a"), map_load(&out.map, "com.test.b"));
    let slot = |a: u64| rd64(&out.xkc, at(lb, a));
    assert_eq!(slot(0x4050), la + 0x1030, "Kid's release is Mid's, not Base's");
    assert_eq!(slot(0x4058), lb + 0x1040, "Kid's own method stays");
    assert_eq!(slot(0x4090), la + 0x1030, "Aby's release is Mid's, through Kid");
    assert_eq!(slot(0x4098), lb + 0x1040, "Aby's free is Kid's, in the same kext");
    assert_eq!(slot(0x4120), la + 0x1010);
    assert_eq!(rd64(&out.xkc, at(la, 0x4150)), la + 0x1030);
    let text = out.report.to_string();
    assert!(text.contains("vtable slots given the parent class's method: 3 in com.test.b"), "{text}");
}

/// The parent class is in the kernel; a slot the parent leaves pure keeps what the kext bound.
#[test]
fn inherited_vtable_slot_takes_a_kernel_parents_override() {
    let dir = temp_dir("inherited-kernel");
    let ext = dir.join("ext");
    let mut b = spec_b(vec!["_old", "__ZN5KBase10gMetaClassE", "__ZN3Kid4lostEv"]);
    b.locals = vec![("__ZTV3Kid", 0x4040), ("__ZN3Kid10superClassE", 0x40c0)];
    let (old, meta, lost) = (b.import_index("_old"), b.import_index("__ZN5KBase10gMetaClassE"), b.import_index("__ZN3Kid4lostEv"));
    b.ext_relocs = vec![(0x4050, old, 0, 3, false), (0x4058, old, 0, 3, false), (0x4060, lost, 0, 3, false), (0x4068, old, 0, 3, false), (0x40c0, meta, 0, 3, false)];
    bundle(&ext, "B", "com.test.b", Some(&build_kext(&b)), &[], "");
    let cfg = cfg(&dir, vec![ext], &["com.test.b"]);
    let mut k = KextSpec {
        exports: vec![("_old", 0x1100), ("_new", 0x1200), ("___cxa_pure_virtual", 0x1300), ("__ZTV5KBase", 0x4000), ("__ZN5KBase10gMetaClassE", 0x4100)],
        data: vec![0; 0x200],
        ..Default::default()
    };
    for (at, v) in [(0x10, 0x1200u64), (0x18, 0x1300), (0x20, 0x1200)] {
        k.data[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    fs::write(&cfg.kernel, build_kext(&k)).unwrap();
    let out = link(&cfg).unwrap();
    let slot = |a: u64| rd64(&out.xkc, at(BASE, a));
    assert_eq!(slot(0x4050), 0x1200, "the kernel class's own override");
    assert_eq!(slot(0x4058), 0x1100, "the parent has none");
    assert_ne!(slot(0x4060), 0x1200, "a method the kext declares and lacks is not papered over");
    assert!(out.missing.contains_key("__ZN3Kid4lostEv"));
    assert_eq!(slot(0x4068), 0x1100, "past the end of the parent's table");
}

#[test]
fn inheritance_stops_at_either_vtable_boundary() {
    // Move either next symbol by one word to test each limit independently.
    for (child_end, parent_end, expected) in [
        (0x4068, 0x4028, 0x1100),
        (0x4070, 0x4028, 0x1100),
        (0x4068, 0x4030, 0x1100),
        (0x4070, 0x4030, 0x1200),
    ] {
        let dir = temp_dir("disjoint-adjacent");
        let ext = dir.join("ext");
        let mut b = spec_b(vec!["_old", "__ZN5KBase10gMetaClassE"]);
        b.kmod_info_at = Some(0x4100);
        b.locals = vec![("__ZTV3Kid", 0x4040), ("__ZN3Kid10superClassE", 0x40c0), ("_child_global", child_end)];
        let (old, meta) = (b.import_index("_old"), b.import_index("__ZN5KBase10gMetaClassE"));
        b.ext_relocs = vec![(0x4050, old, 0, 3, false), (0x4058, old, 0, 3, false), (0x4060, old, 0, 3, false), (0x4068, old, 0, 3, false), (0x40c0, meta, 0, 3, false)];
        bundle(&ext, "B", "com.test.b", Some(&build_kext(&b)), &[], "");
        let cfg = cfg(&dir, vec![ext], &["com.test.b"]);
        let mut k = KextSpec {
            exports: vec![("_old", 0x1100), ("_new", 0x1200), ("___cxa_pure_virtual", 0x1300), ("__ZTV5KBase", 0x4000), ("_parent_global", parent_end), ("__ZN5KBase10gMetaClassE", 0x4100)],
            data: vec![0; 0x200],
            ..Default::default()
        };
        for (at, v) in [(0x10, 0x1200u64), (0x18, 0x1300), (0x20, 0x1200), (0x28, 0x1200)] {
            k.data[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        fs::write(&cfg.kernel, build_kext(&k)).unwrap();
        let out = link(&cfg).unwrap();
        let slot = |a: u64| rd64(&out.xkc, at(BASE, a));
        assert_eq!(slot(0x4050), 0x1200, "the kernel class's own override");
        assert_eq!(slot(0x4058), 0x1100, "the parent has none");
        assert!(out.missing.is_empty());
        assert_eq!(slot(0x4060), 0x1200);
        assert_eq!(slot(0x4068), expected, "ends {child_end:#x} and {parent_end:#x}");
    }
}

#[test]
fn acpi_legacy_platform_slots_use_kernel_dt_overrides_only_for_anathema() {
    let slots = [
        "__ZN16IOPlatformExpert26_RESERVEDIOPlatformExpert5Ev",
        "__ZN16IOPlatformExpert26_RESERVEDIOPlatformExpert6Ev",
    ];
    let methods = [
        ("__ZN18IODTPlatformExpert13getTargetNameEPci", 0xffff_ff80_0010_0100),
        ("__ZN18IODTPlatformExpert14getProductNameEPci", 0xffff_ff80_0010_0200),
    ];
    for id in ["net.summyt.anathema.acpi", "com.test.other"] {
        let dir = temp_dir(id);
        let ext = dir.join("ext");
        let mut b = spec_b(slots.to_vec());
        b.ext_relocs = vec![
            (0x4008, b.import_index(slots[0]), 0, 3, false),
            (0x4010, b.import_index(slots[1]), 0, 3, false),
        ];
        bundle(&ext, "B", id, Some(&build_kext(&b)), &[], "");
        let cfg = cfg(&dir, vec![ext], &[id]);
        fs::write(&cfg.kernel, build_kext(&KextSpec { exports: methods.to_vec(), ..Default::default() })).unwrap();
        let out = link(&cfg).unwrap();
        for (i, (_, addr)) in methods.iter().enumerate() {
            let actual = rd64(&out.xkc, at(BASE, 0x4008 + i as u64 * 8));
            if id == "net.summyt.anathema.acpi" {
                assert_eq!(actual, *addr);
            } else {
                assert_ne!(actual, *addr);
            }
        }
    }
}

const EHCI: &str = "com.apple.driver.usb.AppleUSBEHCI";
const EHCI_PCI: &str = "com.apple.driver.usb.AppleUSBEHCIPCI";
const USB2: &str = "net.summyt.anathema.usb2";

/// A stand-in for IOUSBHostFamily with Apple's three functions, AnathemaUSB2 with its five, AppleUSBEHCI importing
/// `imports` (one 64-bit relocation each, from 0x4000 on), AppleUSBEHCIPCI on top, and a neighbour with the same imports.
fn ehci_set(tag: &str, imports: Vec<&'static str>, helper: Option<usize>) -> Config {
    let dir = temp_dir(tag);
    let ext = dir.join("ext");
    let binds = anathema_kc::rebind::RULES[0].binds;
    let apple = binds.iter().enumerate().map(|(i, (from, _))| (*from, 0x1000 + 16 * i as u64)).collect();
    let family = KextSpec { exports: apple, data: vec![0; 0x200], kmod_info_at: Some(0x4100), ..Default::default() };
    bundle(&ext, "Family", "com.test.family", Some(&build_kext(&family)), &[], "");
    if let Some(n) = helper {
        let ours = binds.iter().take(n).enumerate().map(|(i, (_, to))| (*to, 0x1800 + 16 * i as u64)).collect();
        let h = KextSpec { exports: ours, data: vec![0; 0x200], kmod_info_at: Some(0x4100), ..Default::default() };
        bundle(&ext, "AnathemaUSB2", USB2, Some(&build_kext(&h)), &["com.test.family"], "");
    }
    let mut e = KextSpec { imports, data: vec![0; 0x200], kmod_info_at: Some(0x4100), ..Default::default() };
    e.ext_relocs = e.imports.iter().enumerate().map(|(i, n)| (0x4000 + 8 * i as i32, e.import_index(n), 0, 3, false)).collect();
    let e = build_kext(&e);
    bundle(&ext, "AppleUSBEHCI", EHCI, Some(&e), &["com.test.family"], "");
    bundle(&ext, "AppleUSBEHCIPCI", EHCI_PCI, Some(&build_kext(&spec_b(vec![]))), &[EHCI], "");
    bundle(&ext, "Neighbour", "com.test.neighbour", Some(&e), &["com.test.family"], "");
    cfg(&dir, vec![ext], &["com.test.neighbour", EHCI_PCI])
}

fn ehci_imports() -> Vec<&'static str> {
    anathema_kc::rebind::RULES[0].binds.iter().map(|(from, _)| *from).collect()
}

/// AppleUSBEHCI's memory comes from AnathemaUSB2, everybody else's from where it always came
#[test]
fn ehci_gets_its_memory_from_our_helper_and_nobody_else_does() {
    let out = link(&ehci_set("ehci", ehci_imports(), Some(5))).unwrap();
    let load = |id: &str| map_load(&out.map, id);
    for i in 0..5 {
        assert_eq!(rd64(&out.xkc, at(load(EHCI), 0x4000 + 8 * i)), load(USB2) + 0x1800 + 16 * i, "import {i} of AppleUSBEHCI");
        assert_eq!(rd64(&out.xkc, at(load("com.test.neighbour"), 0x4000 + 8 * i)), load("com.test.family") + 0x1000 + 16 * i, "import {i} of the neighbour");
    }
    let all = infos(&out.xkc);
    let libs = |id: &str| info_for(&all, id).get("OSBundleLibraries").unwrap().get(USB2).and_then(Value::as_str).map(str::to_string);
    assert_eq!(libs(EHCI).as_deref(), Some("1.0.0"), "the kernel must start the helper first");
    assert_eq!(libs("com.test.neighbour"), None);
    assert!(!out.report.to_string().contains("LEFT OUT"), "{}", out.report);
}

/// Every rebind, this one and any added later: a function bound to a helper of ours stays bound where a class of the kext
/// inherits it, although the direct parent's table has Apple's. Both linkers, so that kcbuild.py's table can't lag behind.
#[test]
fn a_rebound_import_wins_over_the_parents_method() {
    const SLOTS: i32 = 0x4010;
    let (free, meta) = ("__ZN10TestParent4freeEv", "__ZN10TestParent10gMetaClassE");
    for rule in &anathema_kc::rebind::RULES {
        let dir = temp_dir(&format!("rebind-{}", rule.helper));
        let ext = dir.join("ext");
        let binds = rule.binds;
        assert!(binds.len() < 24, "more binds than this test has slots");
        let last = SLOTS + 8 * binds.len() as i32;
        let spec = || KextSpec { data: vec![0; 0x300], kmod_info_at: Some(0x4200), ..Default::default() };
        // the parent's table: every rebound function, then free, which it overrides
        let mut family = spec();
        family.exports = binds.iter().enumerate().map(|(i, (from, _))| (*from, 0x1000 + 16 * i as u64)).collect();
        family.exports.extend([(free, 0x1400), ("__ZTV10TestParent", 0x4000), (meta, 0x4100)]);
        for i in 0..=binds.len() {
            let (at, v) = (0x10 + 8 * i, if i < binds.len() { 0x1000 + 16 * i as u64 } else { 0x1500 });
            family.data[at..at + 8].copy_from_slice(&v.to_le_bytes());
            family.local_relocs.push(0x4000 + at as i32);
        }
        bundle(&ext, "Family", "com.test.family", Some(&build_kext(&family)), &[], "");
        let mut h = spec();
        h.exports = binds.iter().enumerate().map(|(i, (_, to))| (*to, 0x1800 + 16 * i as u64)).collect();
        bundle(&ext, "Helper", rule.helper, Some(&build_kext(&h)), &["com.test.family"], "");
        let mut e = spec();
        e.imports = binds.iter().map(|(from, _)| *from).chain([free, meta]).collect();
        e.locals = vec![("__ZTV9TestChild", 0x4000), ("__ZN9TestChild10superClassE", 0x4100)];
        e.ext_relocs = binds.iter().enumerate().map(|(i, (from, _))| (SLOTS + 8 * i as i32, *from)).chain([(last, free), (0x4100, meta)])
            .map(|(a, n)| (a, e.import_index(n), 0, 3, false)).collect();
        let e = build_kext(&e);
        bundle(&ext, "Rebound", rule.kext, Some(&e), &["com.test.family"], "");
        bundle(&ext, "Neighbour", "com.test.neighbour", Some(&e), &["com.test.family"], "");
        let roots = ["com.test.neighbour", rule.kext];
        let c = cfg(&dir, vec![ext.clone()], &roots);

        let rust = link(&c).unwrap();
        let out = dir.join("py.bin");
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/kcbuild.py");
        let r = std::process::Command::new("python3").arg(script).arg("--kernel").arg(&c.kernel).arg("--ext").arg(&ext)
            .arg("--base").arg(format!("{BASE:#x}")).arg("--out").arg(&out).args(roots).output().unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        let python = (std::fs::read(&out).unwrap(), std::fs::read_to_string(dir.join("py.bin.map")).unwrap());
        for (linker, xkc, map) in [("anathema-kc", &rust.xkc, &rust.map), ("kcbuild.py", &python.0, &python.1)] {
            let slot = |id: &str, a: i32| rd64(xkc, at(map_load(map, id), a as u64));
            for (i, (from, _)) in binds.iter().enumerate() {
                let a = SLOTS + 8 * i as i32;
                assert_eq!(slot(rule.kext, a), map_load(map, rule.helper) + 0x1800 + 16 * i as u64, "{linker}: {from} in {}", rule.kext);
                assert_eq!(slot("com.test.neighbour", a), map_load(map, "com.test.family") + 0x1000 + 16 * i as u64, "{linker}: {from} in the neighbour");
            }
            assert_eq!(slot(rule.kext, last), map_load(map, "com.test.family") + 0x1500, "{linker}: a slot without a helper takes the parent's");
        }
    }
}

#[test]
fn ehci_is_left_out_whole_when_it_does_not_fit_the_helper() {
    let mut fewer = ehci_imports();
    fewer.remove(3);
    let mut more = ehci_imports();
    more.push("__ZN24IOBufferMemoryDescriptor17inTaskWithOptionsEP4taskjmm");
    let cases = [
        ("gone", fewer, Some(5), "it does not import __ZN22AppleUSBHostDMACommand7prepareEyybb"),
        ("new", more, Some(5), "it imports __ZN24IOBufferMemoryDescriptor17inTaskWithOptionsEP4taskjmm, which"),
        ("old-helper", ehci_imports(), Some(4), "net.summyt.anathema.usb2 has no _AnathemaUSB2_complete"),
        ("no-helper", ehci_imports(), None, "net.summyt.anathema.usb2 is not there"),
    ];
    for (tag, imports, helper, why) in cases {
        let mut set = ehci_set(&format!("ehci-{tag}"), imports, helper);
        let out = link(&set).unwrap();
        set.roots.push("com.test.typo".into());
        assert_eq!(link(&set).err().unwrap().to_string(), "no kext for these roots: com.test.typo", "{tag}: a wrong name is still an error, and the only one");
        assert!(!out.map.contains("AppleUSBEHCI"), "{tag}: {}", out.map);
        assert!(!infos(&out.xkc).iter().any(|v| v.get("CFBundleIdentifier").and_then(Value::as_str).is_some_and(|b| b.contains("EHCI"))), "{tag}");
        assert!(out.map.contains("com.test.neighbour "), "{tag}: the rest is linked");
        let text = out.report.to_string();
        assert!(text.contains(&format!("LEFT OUT {EHCI_PCI}: {EHCI}: {why}")), "{tag}: {text}");
    }
}

/// AnathemaUSB2 is a driver on trial and AppleUSBEHCI is bound to it: the collection without the new drivers has neither,
/// and the record knows the very one that the parts make. An installation stopped here with the drive erased (2026-12-27).
#[test]
fn the_record_knows_the_collection_without_a_new_helper() {
    let mut set = ehci_set("ehci-new-helper", ehci_imports(), Some(5));
    set.roots.push(USB2.into());
    let d = set.kernel.parent().unwrap().to_path_buf();
    let (record, all) = parts::pack_with_new(&set, &[USB2.into()], &d.join("parts")).unwrap();
    assert!(all.map.contains(EHCI));
    parts::unpack(&d.join("parts"), &d.join("second")).unwrap();
    parts::leave_out(&d.join("second"), &[USB2.into()]).unwrap();
    let less = link(&parts::config(&d.join("second")).unwrap()).unwrap();
    assert!(!less.map.contains(USB2) && !less.map.contains(EHCI) && less.map.contains("com.test.neighbour "), "{}", less.map);
    assert_eq!(record.without_new.unwrap().collection, parts::bare(&parts::finish(less.xkc).unwrap()).unwrap());
    let left: Vec<_> = fs::read_dir(d.join("parts")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left.len(), 2, "only the archive and its record stay: {left:?}");
}
