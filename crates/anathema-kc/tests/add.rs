//! Drivers from anywhere against the parts of a small collection.
mod support;

use anathema_kc::add::{check, join, version, Fits, Refused};
use anathema_kc::{parts, Config};
use std::fs;
use std::path::{Path, PathBuf};
use support::*;

const BASE: u64 = 0xffff_ff80_0200_0000;
const KPI: &str = "com.apple.kpi.iokit";

struct K<'a> {
    name: &'a str,
    id: &'a str,
    version: &'a str,
    libs: &'a [(&'a str, &'a str)],
    exports: Vec<(&'static str, u64)>,
    imports: Vec<&'static str>,
    extra: String,
}

impl Default for K<'_> {
    fn default() -> Self {
        K { name: "Mine", id: "org.example.mine", version: "1.0", libs: &[(KPI, "9.0")], exports: vec![("__ZN4Mine10gMetaClassE", 0x4100)], imports: vec!["_kernel_fn"], extra: String::new() }
    }
}

impl K<'_> {
    fn program(&self) -> Vec<u8> {
        let first = self.exports.len() as u32 + 1;
        let ext_relocs = (0..self.imports.len() as u32).map(|i| (0x4140 + 8 * i as i32, first + i, 0, 3, false)).collect();
        build_kext(&KextSpec { ext_relocs, exports: self.exports.clone(), imports: self.imports.clone(), data: vec![0; 0x200], kmod_info_at: Some(0x4000), ..Default::default() })
    }
    fn write(&self, root: &Path) -> PathBuf {
        self.with(root, &self.program())
    }
    fn with(&self, root: &Path, program: &[u8]) -> PathBuf {
        let dir = root.join(format!("{}.kext", self.name));
        fs::create_dir_all(dir.join("Contents/MacOS")).unwrap();
        let libs: String = self.libs.iter().map(|(l, v)| format!("<key>{l}</key><string>{v}</string>")).collect();
        let info = format!(
            "<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{}</string><key>CFBundleExecutable</key><string>{}</string><key>CFBundleVersion</key><string>{}</string><key>OSBundleLibraries</key><dict>{libs}</dict>{}</dict></plist>\n",
            self.id, self.name, self.version, self.extra
        );
        fs::write(dir.join("Contents/Info.plist"), info).unwrap();
        fs::write(dir.join("Contents/MacOS").join(self.name), program).unwrap();
        dir
    }
}

/// Unpacked parts of: a KPI, a family that says which versions it fits, a driver of ours and one that needs it.
/// Guard is there only because Ours names it, as Apple's Quarantine is there only for the kexts that need it.
fn system(tag: &str) -> PathBuf {
    let d = temp_dir(tag);
    let s = d.join("in");
    fs::create_dir_all(&s).unwrap();
    let kernel = s.join("kernel");
    fs::write(&kernel, build_kext(&KextSpec { exports: vec![("_kernel_fn", 0xffff_ff80_0010_0000), ("__ZN9IOService10gMetaClassE", 0xffff_ff80_0010_1000)], ..Default::default() })).unwrap();
    let compat = |v: &str| format!("<key>OSBundleCompatibleVersion</key><string>{v}</string>");
    K { name: "Kpi", id: KPI, version: "27.3.0", libs: &[], imports: vec![], exports: vec![], extra: compat("8.0") + "<key>OSKernelResource</key><true/>" }.write(&s);
    K { name: "Family", id: "com.apple.family", version: "3.4", exports: vec![("_family", 0x1010), ("__ZN6Family10gMetaClassE", 0x4100)], extra: compat("2.0"), ..Default::default() }.write(&s);
    K { name: "Guard", id: "com.apple.guard", exports: vec![], extra: compat("1.0"), ..Default::default() }.write(&s);
    K { name: "Ours", id: "net.summyt.anathema.re", version: "1.2", libs: &[(KPI, "9.0"), ("com.apple.guard", "1.0")], exports: vec![("_ours", 0x1010), ("__ZN4Ours10gMetaClassE", 0x4100)], extra: compat("1.0"), ..Default::default() }.write(&s);
    K { name: "Uses", id: "net.summyt.anathema.uses", libs: &[("net.summyt.anathema.re", "1.1")], exports: vec![], imports: vec!["_ours", "_nobody"], ..Default::default() }.write(&s);
    let cfg = Config { kernel, ext: vec![s], base: BASE, roots: ["com.apple.family", "net.summyt.anathema.uses"].map(String::from).to_vec(), ..Default::default() };
    parts::pack(&cfg, &d.join("parts")).unwrap();
    parts::unpack(&d.join("parts"), &d.join("un")).unwrap();
    d
}

fn ask(d: &Path, kext: &Path) -> Result<Fits, Refused> {
    check(&d.join("un"), &[], kext).unwrap()
}

fn refused(d: &Path, kext: &Path) -> (&'static str, Vec<String>) {
    let r = ask(d, kext).unwrap_err();
    (r.code, r.names)
}

#[test]
fn a_driver_that_fits() {
    let d = system("add-ok");
    let k = K { libs: &[(KPI, "9.0"), ("com.apple.family", "2.5")], imports: vec!["_kernel_fn", "_family"], ..Default::default() }.write(&d);
    let f = ask(&d, &k).unwrap();
    assert_eq!((f.kexts[0].id.as_str(), f.kexts[0].name.as_str(), f.kexts[0].version.as_str()), ("org.example.mine", "Mine", "1.0"));
    assert!(f.replaces.is_empty());
    assert!(f.linked.chosen.iter().any(|c| c.id == "org.example.mine"));
    let has = |x: &[u8]| x.windows(16).any(|w| w == b"org.example.mine");
    assert!(has(&f.linked.xkc) && !has(&join(&d.join("un"), &[]).unwrap().unwrap().xkc));
    // a function of the kernel that no library offers: Apple's tools say no, we say so
    let k = K { name: "Private", id: "org.example.private", libs: &[], exports: vec![], ..Default::default() }.write(&d);
    assert_eq!(ask(&d, &k).unwrap().private, ["_kernel_fn"]);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn what_is_refused_and_why() {
    let d = system("add-no");
    let one = |s: &str| vec![s.to_string()];
    let gone = K { imports: vec!["_kernel_fn", "_gone", "_away"], ..Default::default() }.write(&d);
    assert_eq!(refused(&d, &gone), ("missing-functions", vec!["_away".into(), "_gone".into()]));
    let arm = K::default().with(&d, &fat(&[(CPU_ARM64, b"arm")]));
    assert_eq!(refused(&d, &arm), ("arm64-only", one("arm64")));
    assert_eq!(refused(&d, &K { id: "com.apple.driver.x", ..Default::default() }.write(&d)), ("apple", one("com.apple.driver.x")));
    for id in ["net.summyt.anathema.amfi", "net.summyt.anathema.sandbox"] {
        assert_eq!(refused(&d, &K { id, ..Default::default() }.write(&d)), ("protected", one(id)));
    }
    assert_eq!(refused(&d, &K { id: "as.vit9696.Lilu", ..Default::default() }.write(&d)).0, "patcher");
    assert_eq!(refused(&d, &K { libs: &[("as.vit9696.Lilu", "1.2")], ..Default::default() }.write(&d)).0, "patcher");
    assert_eq!(refused(&d, &K { libs: &[("org.example.other", "1.0")], ..Default::default() }.write(&d)), ("needs-other", one("org.example.other")));
    // the family stands for 2.0 to 3.4; the kernel starts the driver all the same, so it is only said
    for v in ["1.9", "3.5", "x"] {
        assert_eq!(ask(&d, &K { libs: &[(KPI, "9.0"), ("com.apple.family", v)], ..Default::default() }.write(&d)).unwrap().versions, [format!("com.apple.family {v}")]);
    }
    assert!(ask(&d, &K { libs: &[(KPI, "9.0"), ("com.apple.family", "2.0")], ..Default::default() }.write(&d)).unwrap().versions.is_empty());
    assert_eq!(refused(&d, &K { exports: vec![("__ZN6Family10gMetaClassE", 0x4100)], ..Default::default() }.write(&d)), ("class-clash", one("Family")));
    assert_eq!(refused(&d, &K { exports: vec![("__ZN9IOService10gMetaClassE", 0x4100)], ..Default::default() }.write(&d)), ("class-clash", one("IOService")));
    let long = format!("<key>x</key><string>{}</string>", "y".repeat(520 << 10));
    assert_eq!(refused(&d, &K { extra: long, ..Default::default() }.write(&d)).0, "descriptions-full");
    assert_eq!(refused(&d, &K::default().with(&d, b"text")).0, "damaged");
    let mut exe = K::default().program();
    exe[12] = 2;
    assert_eq!(refused(&d, &K::default().with(&d, &exe)).0, "not-a-driver");
    fs::create_dir_all(d.join("Empty.kext")).unwrap();
    assert_eq!(refused(&d, &d.join("Empty.kext")).0, "not-a-driver");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_test_version_takes_the_place_of_the_built_in_one() {
    let d = system("add-replace");
    let new = |version: &'static str, exports: Vec<(&'static str, u64)>| K { name: "OursTest", id: "net.summyt.anathema.re", version, exports, extra: "<key>OSBundleCompatibleVersion</key><string>1.0</string>".into(), ..Default::default() };
    let all = vec![("_ours", 0x1010), ("__ZN4Ours10gMetaClassE", 0x4100)];
    let f = ask(&d, &new("1.3", all.clone()).write(&d)).unwrap();
    assert_eq!((f.replaces.len(), f.replaces[0].kext.name.as_str(), f.replaces[0].kext.version.as_str(), f.replaces[0].older), (1, "Ours", "1.2", false));
    assert_eq!(f.linked.chosen.iter().filter(|c| c.id == "net.summyt.anathema.re").count(), 1);
    // the new version doesn't name Guard any more
    assert!(f.linked.chosen.iter().any(|c| c.id == "com.apple.guard" && c.exe.is_some()), "a kext of the system was lost");
    assert!(f.linked.chosen.iter().find(|c| c.id == "net.summyt.anathema.re").unwrap().bundle.path.ends_with("OursTest.kext"));
    assert!(ask(&d, &new("1.1", all).write(&d)).unwrap().replaces[0].older);
    // another driver needs _ours. (_nobody is missing with and without the new one, so it is no reason)
    assert_eq!(refused(&d, &new("1.3", vec![]).write(&d)), ("missing-functions", vec!["_ours".into()]));
    let same = d.join("un/ext0/Ours.kext");
    assert_eq!(refused(&d, &same).0, "already-added");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn several_drivers_and_kexts_inside_one() {
    let d = system("add-many");
    let a = K { name: "Outer", id: "org.example.outer", exports: vec![("_outer", 0x1010)], extra: "<key>OSBundleCompatibleVersion</key><string>1.0</string>".into(), ..Default::default() }.write(&d);
    K { name: "Inner", id: "org.example.inner", libs: &[("org.example.outer", "1.0")], exports: vec![], imports: vec!["_outer"], ..Default::default() }.write(&a.join("Contents/PlugIns"));
    let f = ask(&d, &a).unwrap();
    assert_eq!(f.kexts.iter().map(|k| k.id.as_str()).collect::<Vec<_>>(), ["org.example.outer", "org.example.inner"]);
    let b = K::default().write(&d);
    let two = join(&d.join("un"), &[a.clone(), b.clone()]).unwrap().unwrap();
    assert_eq!(two.chosen.iter().filter(|c| c.id.starts_with("org.example.")).count(), 3);
    // a class of a driver that is kept already
    let c = K { name: "Third", id: "org.example.third", ..Default::default() }.write(&d);
    assert_eq!(check(&d.join("un"), &[a, b.clone()], &c).unwrap().unwrap_err().code, "class-clash");
    // the same driver again takes its own place
    let again = K { version: "2.0", ..Default::default() }.write(&d.join("newer"));
    let f = check(&d.join("un"), &[b], &again).unwrap().unwrap();
    assert_eq!(f.linked.chosen.iter().filter(|c| c.id == "org.example.mine").count(), 1);
    fs::remove_dir_all(&d).unwrap();
}

/// Whatever a file holds, the answer is an answer: every byte of the load commands, tables and names changed once.
#[test]
fn damaged_files_get_an_answer() {
    let d = system("add-fuzz");
    let good = K::default().program();
    let k = K::default().with(&d, &good);
    let exe = k.join("Contents/MacOS/Mine");
    let mut rng = 0x1234_5678u64;
    let (mut n, mut ok) = (0, 0);
    let head = 32 + u32::from_le_bytes(good[20..24].try_into().unwrap()) as usize;
    let spots: Vec<usize> = (0..head).chain(0x8000..good.len()).collect();
    for at in spots {
        for _ in 0..2 {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let mut bad = good.clone();
            bad[at] = if n % 2 == 0 { (rng >> 40) as u8 } else { 0xff };
            n += 1;
            fs::write(&exe, &bad).unwrap();
            ok += usize::from(ask(&d, &k).is_ok());
        }
    }
    for cut in (0..good.len()).step_by(997) {
        fs::write(&exe, &good[..cut]).unwrap();
        assert!(ask(&d, &k).is_err());
    }
    assert!(ok < n, "{ok} of {n}");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn versions_as_the_kernel_reads_them() {
    let v = |s| version(s).unwrap();
    assert!(v("1.0.0d1") < v("1.0.0a1") && v("1.0.0a1") < v("1.0b2") && v("1.0b2") < v("1.0") && v("1.0") < v("1.0.1") && v("9") < v("27.3.0"));
    for bad in ["", "x", "1.2.3.4", "1..2", "1.0q"] {
        assert_eq!(version(bad), None, "{bad}");
    }
}

/// Real drivers against real parts: `PARTS=DIR KEXTS="A.kext B.kext" cargo test --release -p anathema-kc --test add real -- --ignored --nocapture`
#[test]
#[ignore]
fn real_drivers_against_real_parts() {
    let d = temp_dir("add-real");
    parts::unpack(Path::new(&std::env::var("PARTS").unwrap()), &d).unwrap();
    for k in std::env::var("KEXTS").unwrap().split_whitespace() {
        let t = std::time::Instant::now();
        let r = check(&d, &[], Path::new(k)).unwrap();
        let what = match r {
            Ok(f) => format!("fits: {:?}, in place of {:?}, private {:?}, versions {:?}, {} bytes", f.kexts, f.replaces, f.private.len(), f.versions, f.linked.xkc.len()),
            Err(r) => format!("refused: {r:?}"),
        };
        println!("{:.1} s {k}\n    {what}", t.elapsed().as_secs_f32());
    }
    fs::remove_dir_all(&d).unwrap();
}
