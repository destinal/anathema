//! The driver manager against a small system: its parts, a real FAT boot partition, the loader's own choice at each start,
//! and a power cut after every write.
#[path = "../../anathema-kc/tests/support/mod.rs"]
mod support;

use anathema_driver::engine::{line, Device, Engine, Peer, Proof, World};
use anathema_driver::files::{from_folder, Files, No};
use anathema_driver::{boot::Boot, unpack, words};
use anathema_driver::listed::{Hardware, Pci};
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use base64::Engine as _;
use anathema_kc::{parts, Config};
use anathema_media::trustcache as tc;
use anathema_update::blockdev::{Aligned, Dev};
use anathema_update::esp::EspOpener;
use anathema_xboot::{added, panicloop};
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use support::*;

const KPI: &str = "com.apple.kpi.iokit";
const USUAL: &str = "anathema/xkc.bin";

thread_local! {
    /// The drive fails to read a record that names a collection (not the folders around it).
    static BAD_SECTOR: std::cell::Cell<Sector> = const { std::cell::Cell::new(Sector::Good) };
}

#[derive(Clone, Copy, PartialEq)]
enum Sector {
    Good,
    Bad,
    /// bad as soon as a record is written
    BadOnceWritten,
}

fn names_a_collection(b: &[u8]) -> bool {
    b.chunks(512).any(|s| s.starts_with(b"base="))
}

/// A disk whose power goes after so many writes: what comes later is not on it.
struct Disk(fs::File, Arc<AtomicI64>);
impl Read for Disk {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(b)?;
        if BAD_SECTOR.get() == Sector::Bad && names_a_collection(&b[..n]) {
            return Err(std::io::Error::from_raw_os_error(5));
        }
        Ok(n)
    }
}
impl Seek for Disk {
    fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(p)
    }
}
impl Write for Disk {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if self.1.fetch_sub(1, SeqCst) <= 0 {
            return Err(std::io::Error::other("no power"));
        }
        self.0.write_all(b)?;
        if BAD_SECTOR.get() == Sector::BadOnceWritten && names_a_collection(b) {
            BAD_SECTOR.set(Sector::Bad);
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// macOS has the partition of this image mounted while there is a file "mount" beside it: "ro" in it, or anything else.
fn mount(img: &Path, how: Option<&str>) {
    let at = img.with_file_name("mount");
    match how {
        Some(how) => fs::write(at, how).unwrap(),
        None => fs::remove_file(at).unwrap(),
    }
}

/// What is on it, through the mount: nothing can be made there, moved or made longer.
struct MountedAt(PathBuf, bool);
impl anathema_update::mounted::Mounted for MountedAt {
    fn read(&self, path: &str, most: u64) -> std::io::Result<Option<Vec<u8>>> {
        Ok(anathema_update::updater::whole(&raw(&self.0).root_dir(), path).filter(|d| d.len() as u64 <= most))
    }
    fn write_over(&self, path: &str, at: u64, new: &[u8]) -> std::io::Result<()> {
        if self.1 {
            return Err(std::io::Error::from_raw_os_error(30));
        }
        let mut all = self.read(path, u64::MAX)?.ok_or(std::io::ErrorKind::NotFound)?;
        all[at as usize..][..new.len()].copy_from_slice(new);
        put_file(&self.0, path, &all);
        Ok(())
    }
}

/// Set: the partition of the test "slow" gives no answer.
static SLOW: AtomicBool = AtomicBool::new(false);

/// Run each time the partition of this image is opened: for what happens to the drive in the middle of a request.
type Hook = (PathBuf, Box<dyn FnMut() + Send>);
static ON_OPEN: Mutex<Vec<Hook>> = Mutex::new(Vec::new());

struct Image(PathBuf, Arc<AtomicI64>);
impl EspOpener for Image {
    fn open(&self) -> Result<Box<dyn Dev>, String> {
        if self.0.with_file_name("mount").exists() {
            return Err(anathema_update::esp::MOUNTED.into());
        }
        for (_, hook) in ON_OPEN.lock().unwrap().iter_mut().filter(|h| h.0 == self.0) {
            hook();
        }
        while SLOW.load(SeqCst) && self.0.to_string_lossy().contains("slow-look") {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let f = fs::OpenOptions::new().read(true).write(true).open(&self.0).map_err(|e| e.to_string())?;
        Ok(Box::new(Aligned::new(Disk(f, self.1.clone()), None).map_err(|e| e.to_string())?))
    }
    fn mounted(&self) -> Result<Option<Box<dyn anathema_update::mounted::Mounted>>, String> {
        let how = fs::read(self.0.with_file_name("mount")).ok();
        Ok(how.map(|h| Box::new(MountedAt(self.0.clone(), h == b"ro")) as Box<dyn anathema_update::mounted::Mounted>))
    }
}

struct Fake {
    esp: Image,
    session: AtomicU32,
    args: Mutex<String>,
    accepts: AtomicBool,
    asked: AtomicU32,
    window: AtomicBool,
    /// drivers of ours for the same device, and who runs devices
    shared: Mutex<Vec<String>>,
    used: Mutex<Vec<String>>,
    /// set: who asks which drivers run gets no answer, and says here that it asked
    stuck: AtomicBool,
    asking: AtomicBool,
    hardware: Mutex<Hardware>,
}

impl World for Fake {
    fn esp(&self) -> &dyn EspOpener {
        &self.esp
    }
    fn hold_boot(&self) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new(()))
    }
    fn session(&self) -> String {
        format!("S{}", self.session.load(SeqCst))
    }
    fn boot_args(&self) -> String {
        self.args.lock().unwrap().clone()
    }
    fn unpack(&self, _: u32, name: &str, sent: Files) -> Result<(String, Files), No> {
        unpack::find(name, sent)
    }
    fn password(&self, _: &Peer, proof: &Proof, _: &str) -> Result<(), &'static str> {
        self.asked.fetch_add(1, SeqCst);
        if self.accepts.load(SeqCst) && matches!(proof, Proof::Password { .. }) { Ok(()) } else { Err("password") }
    }
    fn device(&self, kext: &Path, ours: &[(String, PathBuf)]) -> Device {
        let shared: Vec<String> = self.shared.lock().unwrap().clone();
        assert!(shared.iter().all(|s| ours.iter().any(|(id, p)| id == s && p.is_dir())));
        // hardware this PC does not have
        let fits = if kext.ends_with("AnathemaElsewhere.kext") { "no" } else { "unknown" };
        Device { fits, name: None, shared }
    }
    fn in_use(&self) -> Option<Vec<String>> {
        while self.stuck.load(SeqCst) {
            self.asking.store(true, SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Some(self.used.lock().unwrap().clone())
    }
    fn login_window(&self, on: bool) {
        self.window.store(on, SeqCst);
    }
    fn hardware(&self) -> Hardware {
        self.hardware.lock().unwrap().clone()
    }
    fn build(&self) -> String {
        "26C62".into()
    }
    fn release_key(&self) -> VerifyingKey {
        release_key().verifying_key()
    }
}

/// The tests' own release key.
fn release_key() -> SigningKey {
    SigningKey::from_bytes(&[5; 32])
}

fn kext(root: &Path, name: &str, id: &str, version: &str, class: &'static str, data: Vec<u8>, import: &'static str) -> PathBuf {
    let dir = root.join(format!("{name}.kext"));
    fs::create_dir_all(dir.join("Contents/MacOS")).unwrap();
    let libs = if id == KPI { String::new() } else { format!("<key>{KPI}</key><string>9.0</string>") };
    let extra = if id == KPI { "<key>OSBundleCompatibleVersion</key><string>8.0</string><key>OSKernelResource</key><true/>" } else { "" };
    fs::write(dir.join("Contents/Info.plist"), format!("<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string><key>CFBundleExecutable</key><string>{name}</string><key>CFBundleVersion</key><string>{version}</string><key>OSBundleLibraries</key><dict>{libs}</dict>{extra}</dict></plist>\n")).unwrap();
    let mut spec = KextSpec { data, kmod_info_at: Some(0x4000), ..Default::default() };
    if !class.is_empty() {
        spec.exports = vec![(class, 0x4100)];
    }
    if !import.is_empty() {
        spec.imports = vec![import];
        spec.ext_relocs = vec![(0x4140, spec.exports.len() as u32 + 1, 0, 3, false)];
    }
    fs::write(dir.join("Contents/MacOS").join(name), build_kext(&spec)).unwrap();
    dir
}

struct Sys {
    d: PathBuf,
    e: Engine<Fake>,
    power: Arc<AtomicI64>,
}

const ADMIN: Peer = Peer { uid: 501, admin: true, sandboxed: false };

fn pw() -> Proof {
    Proof::Password { user: "a".into(), password: "b".into() }
}

/// The parts of a system whose own driver has this version, and its installed collection.
fn make_parts(d: &Path, version: &str) -> Vec<u8> {
    collections(d, version, &[]).0
}

const NEW: &str = "net.summyt.anathema.new";
const NEW_KEXT: (&str, &str) = ("AnathemaNew", NEW);

/// The same with these drivers of ours that nobody has run yet (name and id), and the second collection, without them.
fn collections(d: &Path, version: &str, new: &[(&str, &str)]) -> (Vec<u8>, Vec<u8>) {
    let s = d.join(format!("in-{version}"));
    fs::create_dir_all(&s).unwrap();
    let kernel = s.join("kernel");
    fs::write(&kernel, build_kext(&KextSpec { exports: vec![("_kernel_fn", 0xffff_ff80_0010_0000)], ..Default::default() })).unwrap();
    kext(&s, "Kpi", KPI, "27.3.0", "", vec![0; 0x200], "");
    let mut slot = vec![0u8; 0x400];
    slot[0x200..0x210].copy_from_slice(b"AnathemaTCSlot1\0");
    slot[0x210..0x214].copy_from_slice(&256u32.to_le_bytes());
    kext(&s, "AnathemaAMFI", "net.summyt.anathema.amfi", "1.0", "", slot, "_kernel_fn");
    kext(&s, "AnathemaRE", "net.summyt.anathema.re", version, "__ZN4Ours10gMetaClassE", vec![0; 0x200], "_kernel_fn");
    let mut roots: Vec<String> = vec!["net.summyt.anathema.re".into(), "net.summyt.anathema.amfi".into()];
    for (n, (name, id)) in new.iter().enumerate() {
        kext(&s, name, id, "1.0", if n == 0 { "__ZN3New10gMetaClassE" } else { "" }, vec![4; 0x200], "_kernel_fn");
        roots.push(id.to_string());
    }
    let new: Vec<String> = new.iter().map(|k| k.1.to_string()).collect();
    let cfg = Config { kernel, ext: vec![s], base: 0xffff_ff80_0200_0000, roots, ..Default::default() };
    let to = d.join("Drivers/parts");
    let (_, linked) = parts::pack_with_new(&cfg, &new, &to).unwrap();
    let list = tc::encode(&[7; 16], &[tc::Entry { cdhash: [9; 20], hash_type: tc::HASH_SHA256, flags: tc::FLAG_M27AOT }]).unwrap();
    let second = d.join("second");
    parts::unpack(&to, &second).unwrap();
    parts::leave_out(&second, &new).unwrap();
    let less = anathema_kc::link(&parts::config(&second).unwrap()).unwrap();
    fs::remove_dir_all(&second).unwrap();
    (parts::complete(linked, &list).unwrap(), parts::complete(less, &list).unwrap())
}

fn put_file(img: &Path, path: &str, data: &[u8]) {
    let f = fs::OpenOptions::new().read(true).write(true).open(img).unwrap();
    let fs = fatfs::FileSystem::new(f, fatfs::FsOptions::new()).unwrap();
    let _ = fs.root_dir().remove(path);
    fs.root_dir().create_file(path).unwrap().write_all(data).unwrap();
    fs.unmount().unwrap();
}

fn drop_file(img: &Path, path: &str) {
    let f = fs::OpenOptions::new().read(true).write(true).open(img).unwrap();
    let fs = fatfs::FileSystem::new(f, fatfs::FsOptions::new()).unwrap();
    fs.root_dir().remove(path).unwrap();
    fs.unmount().unwrap();
}

fn system(tag: &str) -> Sys {
    let d = temp_dir(tag);
    let xkc = make_parts(&d, "1.2");
    let img = d.join("esp.img");
    let mut f = fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&img).unwrap();
    f.set_len(34 << 20).unwrap();
    fatfs::format_volume(&mut f, fatfs::FormatVolumeOptions::new().fat_type(fatfs::FatType::Fat32).bytes_per_cluster(512)).unwrap();
    fatfs::FileSystem::new(f, fatfs::FsOptions::new()).unwrap().root_dir().create_dir("anathema").unwrap();
    put_file(&img, USUAL, &xkc);
    let power = Arc::new(AtomicI64::new(i64::MAX));
    let world = Fake { esp: Image(img, power.clone()), session: AtomicU32::new(1), args: Mutex::new(String::new()), accepts: AtomicBool::new(true), asked: AtomicU32::new(0), window: AtomicBool::new(false), shared: Mutex::default(), used: Mutex::new(vec!["net.summyt.anathema.re".into()]), stuck: AtomicBool::new(false), asking: AtomicBool::new(false), hardware: Mutex::new(Hardware { pci: vec![Pci { vendor: 0x10ec, device: 0x8125, subsystem: None }], ..Default::default() }) };
    let e = Engine { dir: d.join("Drivers"), update_pending: d.join("none"), world, work: Mutex::new(()), changes: Mutex::new(()) };
    e.new_start().unwrap();
    Sys { d, e, power }
}

struct LoaderEsp<'a>(&'a Path);
impl anathema_xboot::update::Esp for LoaderEsp<'_> {
    fn read(&mut self, path: &str) -> Option<Vec<u8>> {
        let fs = boxed(self.0);
        let r = anathema_update::updater::whole(&fs.root_dir(), path);
        r
    }
    fn exists(&mut self, path: &str) -> Option<bool> {
        Some(self.read(path).is_some())
    }
    fn write(&mut self, path: &str, data: &[u8]) -> bool {
        put_file(self.0, path, data);
        true
    }
    fn remove(&mut self, _: &str) -> bool {
        false
    }
    fn rename(&mut self, _: &str, _: &str) -> bool {
        false
    }
}

/// The loader's look at it: nothing is mounted then.
fn boxed(img: &Path) -> anathema_update::updater::Fs {
    raw(img)
}

fn raw(img: &Path) -> anathema_update::updater::Fs {
    struct Bare(PathBuf);
    impl EspOpener for Bare {
        fn open(&self) -> Result<Box<dyn Dev>, String> {
            let f = fs::OpenOptions::new().read(true).write(true).open(&self.0).map_err(|e| e.to_string())?;
            Ok(Box::new(Aligned::new(Disk(f, Arc::new(AtomicI64::new(i64::MAX))), None).map_err(|e| e.to_string())?))
        }
    }
    anathema_update::updater::open_fs(&Bare(img.into())).unwrap()
}

impl Sys {
    fn img(&self) -> &Path {
        &self.e.world.esp.0
    }
    /// A restart: the real loader's choice, then the service, unless the start `dies` before it.
    fn restart(&self, dies: bool) -> Option<added::Kind> {
        self.power.store(i64::MAX, SeqCst);
        drop(self.e.stop());
        self.fall(dies)
    }
    /// The same after the PC went down by itself.
    fn fall(&self, dies: bool) -> Option<added::Kind> {
        self.power.store(i64::MAX, SeqCst);
        let mut log = String::new();
        let a = added::choose(&mut LoaderEsp(self.img()), |x| matches!(tc::embedded(x), Ok(Some(_))), &mut log);
        // whatever happened before: the usual collection is whole, or there is one with added drivers that is
        assert!(matches!(tc::embedded(&Boot(&self.e.world.esp).read(USUAL).unwrap().unwrap()), Ok(Some(_))));
        self.e.world.session.fetch_add(1, SeqCst);
        *self.e.world.args.lock().unwrap() = added::with_arg("-v", a.as_ref());
        if !dies {
            self.e.new_start().unwrap();
            self.e.end(false);
        }
        a.map(|a| a.kind)
    }
    fn mine(&self, version: &str) -> PathBuf {
        kext(&self.d.join(format!("mine {version}")), "My Driver", "org.example.mine", version, "__ZN4Mine10gMetaClassE", vec![0; 0x200], "_kernel_fn")
    }
    fn check(&self, k: &Path) -> Value {
        line(self.e.check(&ADMIN, k.file_name().unwrap().to_str().unwrap(), from_folder(k).unwrap()))
    }
    fn try_it(&self, k: &Path) -> Value {
        let c = self.check(k);
        line(self.e.try_it(&ADMIN, c["sha256"].as_str().unwrap(), &pw(), &mut |_| {}))
    }
    fn state(&self) -> Value {
        line(self.e.state())["state"].clone()
    }
    fn states(&self) -> Vec<String> {
        self.state()["drivers"].as_array().unwrap().iter().map(|d| format!("{} {} {}", d["version"].as_str().unwrap(), d["state"].as_str().unwrap(), d["running"])).collect()
    }
}

#[test]
fn try_keep_remove() {
    let s = system("tkr");
    let k = s.mine("1.0");
    let c = s.check(&k);
    assert!(c["ok"] == true && c["refused"].is_null() && c["drivers"][0]["name"] == "My Driver", "{c}");
    let t = s.try_it(&k);
    assert!(t["ok"] == true && t["state"]["restart_needed"] == true, "{t}");
    assert!(s.e.world.window.load(SeqCst));
    assert_eq!(line(s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}))["code"], "not-in-trial");
    assert_eq!(s.restart(false), Some(added::Kind::Trial));
    assert_eq!((s.states(), s.state()["this_start"].clone()), (vec!["1.0 on-trial true".to_string()], json!("trial")));
    assert_eq!(s.try_it(&s.mine("2.0"))["code"], "trial-running");
    let r = line(s.e.keep(&ADMIN, "my driver", &pw(), &mut |_| {}));
    assert!(r["ok"] == true && r["state"]["restart_needed"] == false, "{r}");
    for _ in 0..3 {
        assert_eq!(s.restart(false), Some(added::Kind::Kept));
        s.e.good_start().unwrap();
        assert_eq!(s.states(), ["1.0 kept true"]);
    }
    let r = line(s.e.remove(&ADMIN, "My Driver.kext", &pw(), &mut |_| {}));
    assert!(r["ok"] == true && r["state"]["restart_needed"] == true, "{r}");
    assert_eq!(s.states(), ["1.0 removing true"]);
    assert_eq!(s.restart(false), None);
    assert!(s.states().is_empty() && !s.e.world.window.load(SeqCst));
    assert!(fs::read_dir(s.d.join("Drivers/added")).unwrap().next().is_none());
}

#[test]
fn a_trial_that_is_not_kept_or_dies_is_gone() {
    let s = system("gone");
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    s.e.good_start().unwrap();
    assert_eq!(s.restart(false), None);
    assert_eq!((s.states(), s.state()["notice"]["code"].clone()), (vec!["1.0 trial-over false".to_string()], json!("trial-over")));
    // the start with it never got as far as this service
    s.try_it(&s.mine("1.0"));
    assert_eq!(s.restart(true), Some(added::Kind::Trial));
    assert_eq!(s.restart(false), None);
    let st = s.state();
    assert_eq!((s.states(), st["notice"]["code"].clone(), st["notice"]["n"].clone(), st["notice_new"].clone()), (vec!["1.0 trial-failed false".to_string()], json!("trial-failed"), json!(2), json!(true)));
    // said in one start only
    assert_eq!(s.restart(false), None);
    assert!(s.state()["notice_new"] == false && !s.e.world.window.load(SeqCst));
    // clears the list without a password
    let n = s.e.world.asked.load(SeqCst);
    assert_eq!(line(s.e.remove(&ADMIN, "org.example.mine", &Proof::None, &mut |_| {}))["ok"], true);
    assert!(s.states().is_empty() && s.e.world.asked.load(SeqCst) == n);
}

#[test]
fn kept_drivers_that_break_the_start_are_left_out() {
    let s = system("bad");
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    assert_eq!(s.restart(true), Some(added::Kind::Kept));
    assert_eq!(s.restart(true), Some(added::Kind::Kept));
    assert_eq!(s.restart(false), None);
    assert_eq!((s.states(), s.state()["notice"]["code"].clone()), (vec!["1.0 off-bad-starts false".to_string()], json!("off-bad-starts")));
    // no more looks at the boot partition than one state takes, however big the collection is; nothing says it is off once it is gone
    let looks = Arc::new(AtomicU32::new(0));
    let count = looks.clone();
    ON_OPEN.lock().unwrap().push((s.img().into(), Box::new(move || {
        count.fetch_add(1, SeqCst);
    })));
    s.state();
    let one = looks.swap(0, SeqCst);
    let r = line(s.e.remove(&ADMIN, "org.example.mine", &Proof::None, &mut |_| {}));
    assert_eq!(looks.load(SeqCst), one);
    assert!(r["ok"] == true && r["state"]["notice"].is_null() && r["state"]["drivers"].as_array().unwrap().is_empty(), "{r}");
}

/// The start is a good one, and minutes later the PC goes down.
#[test]
fn drivers_that_bring_the_pc_down_later() {
    let s = system("late");
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    s.e.good_start().unwrap();
    assert_eq!(s.fall(false), None);
    assert_eq!((s.states(), s.state()["notice"]["code"].clone()), (vec!["1.0 trial-failed false".to_string()], json!("trial-failed")));
    // kept: twice suddenly, once in order, then three times in a row
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    s.restart(false);
    for end in [false, false, true, false, false] {
        s.e.good_start().unwrap();
        assert_eq!(if end { s.restart(false) } else { s.fall(false) }, Some(added::Kind::Kept));
        assert_eq!(s.states(), ["1.0 kept true"]);
    }
    s.e.good_start().unwrap();
    s.fall(false);
    let st = s.state();
    assert_eq!((s.states(), st["drivers"][0]["reason"].clone(), st["notice"]["code"].clone(), st["restart_needed"].clone()), (vec!["1.0 off-bad-starts true".to_string()], json!("ended-suddenly"), json!("off-bad-starts"), json!(true)));
    assert_eq!(s.fall(false), None);
    assert_eq!(s.states(), ["1.0 off-bad-starts false"]);
}

/// A program in a sandbox is answered nothing, and what it sends is not looked at.
#[cfg(unix)]
#[test]
fn a_sandboxed_program_gets_nothing() {
    use std::os::unix::net::UnixStream;
    let s = system("sandbox");
    let (name, files) = ("My Driver.kext", from_folder(&s.mine("1.0")).unwrap());
    let ask = |sandboxed: bool, what: &str| {
        let (mut mine, theirs) = UnixStream::pair().unwrap();
        std::thread::scope(|t| {
            t.spawn(|| anathema_driver::serve::one(&s.e, &Peer { sandboxed, ..ADMIN }, theirs));
            let list: Vec<Value> = files.iter().map(|(p, d)| json!({"path": p, "size": d.len()})).collect();
            writeln!(mine, "{}", json!({"v": 1, "do": what, "id": "x", "sha256": "y", "name": name, "files": list})).unwrap();
            if what.starts_with("check") {
                // the service may stop listening half way
                let _ = files.iter().try_for_each(|(_, d)| mine.write_all(d));
            }
            let mut all = String::new();
            mine.shutdown(std::net::Shutdown::Write).ok();
            mine.read_to_string(&mut all).ok();
            serde_json::from_str::<Value>(all.lines().last().unwrap()).unwrap()
        })
    };
    for what in ["state", "list", "check", "check-listed", "try", "keep", "remove", "cancel", "report"] {
        assert_eq!(ask(true, what)["code"], "sandboxed", "{what}");
    }
    assert!(!s.d.join("Drivers/work/staged").exists(), "the upload was taken");
    let c = ask(false, "check");
    assert!(c["ok"] == true && s.d.join("Drivers/work/staged").exists(), "{c}");
}

#[test]
fn nobody_gets_past_the_password() {
    let s = system("pw");
    let c = s.check(&s.mine("1.0"));
    let sha = c["sha256"].as_str().unwrap();
    let before = fs::read(s.img()).unwrap();
    let code = |a| line(a)["code"].clone();
    // a program that asks without one, a wrong one, somebody who is no administrator, another account's check
    assert_eq!(code(s.e.try_it(&ADMIN, sha, &Proof::None, &mut |_| {})), "password");
    s.e.world.accepts.store(false, SeqCst);
    assert_eq!(code(s.e.try_it(&ADMIN, sha, &pw(), &mut |_| {})), "password");
    s.e.world.accepts.store(true, SeqCst);
    assert_eq!(code(s.e.try_it(&Peer { uid: 502, admin: false, sandboxed: false }, sha, &pw(), &mut |_| {})), "not-admin");
    assert_eq!(code(s.e.try_it(&Peer { uid: 503, admin: true, sandboxed: false }, sha, &pw(), &mut |_| {})), "check-first");
    assert_eq!(code(s.e.try_it(&ADMIN, &"../".repeat(22)[..64], &pw(), &mut |_| {})), "check-first");
    // the checked files were changed afterwards
    fs::write(s.d.join(format!("Drivers/work/staged/501-{sha}/My Driver.kext/Contents/x")), "x").unwrap();
    assert_eq!(code(s.e.try_it(&ADMIN, sha, &pw(), &mut |_| {})), "check-first");
    assert!(fs::read(s.img()).unwrap() == before && s.states().is_empty());
    // removing a kept one asks too
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    assert_eq!(code(s.e.keep(&ADMIN, "org.example.mine", &Proof::None, &mut |_| {})), "password");
    s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    assert_eq!(code(s.e.remove(&ADMIN, "org.example.mine", &Proof::None, &mut |_| {})), "password");
    assert_eq!(s.states(), ["1.0 kept true"]);
}

/// The macOS drive takes no more writes (here: a folder nobody may write to): "keep" says so and the boot partition is
/// as it was, so "nothing was changed" is true.
#[cfg(unix)]
#[test]
fn keep_on_a_drive_that_takes_no_writes() {
    use std::os::unix::fs::PermissionsExt;
    let s = system("nowrite");
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    let dir = s.d.join("Drivers");
    let mode = |m| fs::set_permissions(&dir, fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let before = fs::read(s.img()).unwrap();
    let r = line(s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}));
    mode(0o700);
    assert_eq!(r["ok"], false, "{r}");
    assert!(fs::read(s.img()).unwrap() == before, "the boot partition was written: {r}");
    assert_eq!(s.restart(false), None);
    assert_eq!(s.states(), ["1.0 trial-over false"]);
}

/// The same for "keep" of a driver that an update set aside: a full drive must not leave it kept.
#[cfg(unix)]
#[test]
fn keep_of_a_set_aside_driver_on_a_drive_that_takes_no_writes() {
    use std::os::unix::fs::PermissionsExt;
    let s = with_kit("nowrite-aside", false);
    update_to(&s, "1.2");
    assert_eq!(s.restart(false), None);
    assert_eq!(s.states(), ["1.1 set-aside false"]);
    let dir = s.d.join("Drivers");
    let mode = |m| fs::set_permissions(&dir, fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let before = fs::read(s.img()).unwrap();
    let r = line(s.e.keep(&ADMIN, "AnathemaRE", &pw(), &mut |_| {}));
    mode(0o700);
    assert_eq!(r["ok"], false, "{r}");
    assert!(fs::read(s.img()).unwrap() == before, "the boot partition was written: {r}");
    assert_eq!(s.restart(false), None);
    assert_eq!(s.states(), ["1.1 set-aside false"]);
}

#[test]
fn a_mounted_boot_partition() {
    let s = system("mounted");
    let k = s.mine("1.0");
    mount(s.img(), Some("rw"));
    let (c, st) = (s.check(&k), s.state());
    mount(s.img(), None);
    assert_eq!((c["code"].clone(), st["why_not"].clone()), (json!("boot-partition-open"), json!("boot-partition-open")));
    assert!(anathema_driver::words::fault(&c).contains("drive called EFI"));
}

/// Small enough for one driver, too big for the collection the loader can take: said at the check, not after the password.
#[test]
fn too_big_for_the_collection() {
    let s = system("huge");
    let k = kext(&s.d.join("big"), "Big", "org.example.big", "1.0", "", vec![0; (64 << 20) - 0x10000], "_kernel_fn");
    let c = s.check(&k);
    assert_eq!(c["refused"]["code"], "too-big", "{c}");
    let t = line(s.e.try_it(&ADMIN, c["sha256"].as_str().unwrap(), &pw(), &mut |_| {}));
    assert_eq!(t["refused"]["code"], "too-big", "{t}");
    assert_eq!(s.e.world.asked.load(SeqCst), 0, "somebody typed the password for nothing");
}

#[test]
fn a_second_try_names_the_one_it_replaces() {
    let s = system("second");
    let first = s.try_it(&s.mine("1.0"));
    assert!(first["ok"] == true && first["replaced_waiting"].is_null(), "{first}");
    let other = kext(&s.d.join("o"), "Other", "org.example.other", "1.0", "", vec![2; 0x200], "_kernel_fn");
    assert_eq!(s.try_it(&other)["replaced_waiting"], "My Driver");
    // the same one again pushes nothing out
    assert!(s.try_it(&other)["replaced_waiting"].is_null());
}

#[test]
fn two_drivers_of_one_name() {
    let s = system("names");
    let named = |name: &str, id: &str, at: &str| kext(&s.d.join(at), name, id, "1.0", "", vec![3; 0x200], "_kernel_fn");
    let c = s.check(&named("AnathemaRE", "org.example.other-re", "a"));
    assert_eq!((c["warnings"].clone(), c["same_name"][0]["id"].clone()), (json!(["not-from-anathema", "private-functions", "same-name"]), json!("net.summyt.anathema.re")), "{c}");
    for (id, at) in [("org.example.one", "b"), ("org.example.two", "c")] {
        s.try_it(&named("Twin", id, at));
        s.restart(false);
        s.restart(false);
    }
    let r = line(s.e.remove(&ADMIN, "Twin", &pw(), &mut |_| {}));
    assert_eq!((r["code"].clone(), r["ids"].clone()), (json!("several-named"), json!(["org.example.one", "org.example.two"])), "{r}");
    assert_eq!(line(s.e.remove(&ADMIN, "org.example.two", &pw(), &mut |_| {}))["ok"], true);
    assert_eq!(line(s.e.remove(&ADMIN, "Twin", &pw(), &mut |_| {}))["ok"], true);
}

#[test]
fn what_the_report_and_the_list_say() {
    let s = system("says");
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    let text = || line(s.e.report(&ADMIN))["text"].as_str().unwrap().to_string();
    assert!(text().contains("failed starts 0"), "the running start is no failed one: {}", text());
    s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    s.restart(false);
    *s.e.world.used.lock().unwrap() = Vec::new();
    s.e.remove(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    let d = s.state()["drivers"][0].clone();
    assert_eq!((d["state"].clone(), d["in_use"].clone(), anathema_driver::words::unused(&d)), (json!("removing"), json!(false), String::new()));
}

/// Something comes between the password and the write: the driver is still kept, and can be removed later.
#[test]
fn a_removal_that_fails_can_be_asked_for_again() {
    let s = system("again");
    let second = kext(&s.d.join("t2"), "Second", "org.example.second", "1.0", "", vec![2; 0x200], "_kernel_fn");
    for (k, id) in [(s.mine("1.0"), "org.example.mine"), (second, "org.example.second")] {
        assert_eq!(s.try_it(&k)["ok"], true);
        s.restart(false);
        s.e.keep(&ADMIN, id, &pw(), &mut |_| {}).unwrap();
    }
    s.restart(false);
    let kept = ["1.0 kept true", "1.0 kept true"];
    assert_eq!(s.states(), kept);
    let usual = Boot(&s.e.world.esp).read(USUAL).unwrap().unwrap();
    // an update brings another collection while the password is typed
    let mut other = usual.clone();
    *other.last_mut().unwrap() ^= 1;
    let r = line(s.e.remove(&ADMIN, "Second", &pw(), &mut |p| if p == "password" { put_file(s.img(), USUAL, &other) }));
    assert_eq!((r["code"].clone(), s.states()), (json!("update-waiting"), kept.map(String::from).to_vec()));
    put_file(s.img(), USUAL, &usual);
    // the boot partition takes no writes
    let noted = || serde_json::from_slice::<Value>(&fs::read(s.d.join("Drivers/store.json")).unwrap()).unwrap()["drivers"].clone();
    let before = noted();
    let r = line(s.e.remove(&ADMIN, "Second", &pw(), &mut |p| if p == "writing" { s.power.store(0, SeqCst) }));
    s.power.store(i64::MAX, SeqCst);
    assert_eq!((r["ok"].clone(), s.states()), (json!(false), kept.map(String::from).to_vec()), "{r}");
    assert_eq!(noted(), before);
    let r = line(s.e.remove(&ADMIN, "Second", &pw(), &mut |_| {}));
    assert_eq!((r["ok"].clone(), s.states()), (json!(true), vec!["1.0 kept true".to_string(), "1.0 removing true".to_string()]), "{r}");
}

/// The boot partition can't be opened for a moment: that is no reason to take a collection for one nobody needs.
#[test]
fn tidying_up_needs_to_read_the_records() {
    struct Shy<'a>(&'a Image, AtomicU32);
    impl EspOpener for Shy<'_> {
        fn open(&self) -> Result<Box<dyn Dev>, String> {
            if self.1.fetch_add(1, SeqCst) < 2 { Err("busy".into()) } else { self.0.open() }
        }
    }
    let s = system("shy");
    s.try_it(&s.mine("1.0"));
    let file = Boot(&s.e.world.esp).record(added::TRIAL).unwrap().unwrap().file;
    assert_eq!(Boot(&Shy(&s.e.world.esp, AtomicU32::new(0))).tidy(), Err("busy".into()));
    assert!(Boot(&s.e.world.esp).read(&file).unwrap().is_some());
    assert_eq!(s.restart(false), Some(added::Kind::Trial));
}

/// The same when the drive fails under the record itself: nothing is taken away, and nothing written over it.
#[test]
fn a_record_the_drive_fails_to_read_is_not_an_empty_one() {
    let s = system("sector");
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    let boot = Boot(&s.e.world.esp);
    let file = boot.record(added::KEPT).unwrap().unwrap().file;
    let is = boot.read(&file).unwrap().unwrap();
    BAD_SECTOR.set(Sector::Bad);
    let (tidied, wrote) = (boot.tidy(), boot.put(added::KEPT, b"another", "base", "Another"));
    BAD_SECTOR.set(Sector::Good);
    assert!(tidied.is_err() && wrote.is_err(), "{tidied:?} {wrote:?}");
    assert!(boot.read(&file).unwrap() == Some(is));
    assert_eq!(s.restart(false), Some(added::Kind::Kept));
    // a record that can be read and says nothing is no reason to stop
    put_file(s.img(), added::KEPT, b"half a rec");
    assert_eq!((boot.record(added::KEPT), boot.tidy()), (Ok(None), Ok(())));
}

/// Nobody can say which record is there after a removal that failed: the next start looks, and goes by it.
#[test]
fn after_a_removal_that_nobody_can_read_back_the_next_start_decides() {
    for (sector, then) in [(Sector::Bad, vec!["1.0 kept true", "1.0 kept true"]), (Sector::BadOnceWritten, vec!["1.0 kept false"])] {
        let s = system(if sector == Sector::Bad { "unread-old" } else { "unread-new" });
        let second = kext(&s.d.join("t2"), "Second", "org.example.second", "1.0", "", vec![2; 0x200], "_kernel_fn");
        for (k, id) in [(s.mine("1.0"), "org.example.mine"), (second, "org.example.second")] {
            s.try_it(&k);
            s.restart(false);
            s.e.keep(&ADMIN, id, &pw(), &mut |_| {}).unwrap();
        }
        s.restart(false);
        let r = s.e.remove(&ADMIN, "Second", &pw(), &mut |p| if p == "writing" { BAD_SECTOR.set(sector) });
        BAD_SECTOR.set(Sector::Good);
        assert!(r.is_err());
        assert_eq!(s.states(), ["1.0 kept true", "1.0 removing true"]);
        assert_eq!(s.restart(false), Some(added::Kind::Kept));
        assert_eq!(s.states(), then);
        s.e.good_start().unwrap();
        // it joined the ones that stay anew, not knowing the collection that is there
        assert_eq!(s.restart(false), Some(added::Kind::Kept));
        assert_eq!(s.states(), then.iter().map(|_| "1.0 kept true").collect::<Vec<_>>());
    }
}

/// The new record is written, only the tidying after it fails: what is noted has to be what is there.
#[test]
fn a_removal_whose_tidying_fails_is_still_noted() {
    let s = system("untidy");
    let second = kext(&s.d.join("t2"), "Second", "org.example.second", "1.0", "", vec![2; 0x200], "_kernel_fn");
    for (k, id) in [(s.mine("1.0"), "org.example.mine"), (second, "org.example.second")] {
        s.try_it(&k);
        s.restart(false);
        s.e.keep(&ADMIN, id, &pw(), &mut |_| {}).unwrap();
    }
    s.restart(false);
    let on_disk = || Boot(&s.e.world.esp).record(added::KEPT).unwrap().unwrap().sha256;
    let (old, before) = (on_disk(), fs::read(s.img()).unwrap());
    let store = s.d.join("Drivers/store.json");
    let noted = fs::read(&store).unwrap();
    let remove_with = |writes: i64| {
        let r = s.e.remove(&ADMIN, "Second", &pw(), &mut |p| if p == "writing" { s.power.store(writes, SeqCst) });
        let used = writes - s.power.swap(i64::MAX, SeqCst);
        let kept: Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
        let now = (on_disk(), kept["kept"].clone());
        fs::write(s.img(), &before).unwrap();
        fs::write(&store, &noted).unwrap();
        (r.is_ok(), used, now)
    };
    let (ok, all, _) = remove_with(i64::MAX);
    assert!(ok);
    let mut seen = false;
    // the power goes before each of the last writes
    for n in (all - 40).max(0)..all {
        let (ok, _, (there, kept)) = remove_with(n);
        // the driver is gone from the next start: leftovers are no reason to say that it failed
        if ok {
            assert_ne!(there, old, "{n} of {all}");
            assert_eq!(kept, json!(there), "{n} of {all}");
            seen = true;
        }
    }
    assert!(seen, "the tidying never failed after the new record");
}

#[test]
fn in_place_of_the_built_in_one() {
    let s = system("builtin");
    let k = kext(&s.d.join("t"), "AnathemaRE", "net.summyt.anathema.re", "1.1", "__ZN4Ours10gMetaClassE", vec![1; 0x200], "_kernel_fn");
    let c = s.check(&k);
    assert_eq!((c["replaces"][0]["version"].clone(), c["warnings"].clone()), (json!("1.2"), json!(["not-from-anathema", "older-than-builtin", "replaces-builtin", "private-functions"])));
    s.try_it(&k);
    s.restart(false);
    let st = s.state();
    let b = st["builtin"].as_array().unwrap().iter().find(|b| b["name"] == "AnathemaRE").unwrap();
    assert_eq!((b["replaced_by"].clone(), b["in_use"].clone(), st["drivers"][0]["replaces_builtin"].clone()), (json!("net.summyt.anathema.re"), json!(false), json!(true)));
}

#[test]
fn who_has_the_device() {
    let s = system("device");
    *s.e.world.shared.lock().unwrap() = vec!["net.summyt.anathema.re".into()];
    let k = s.mine("1.0");
    assert_eq!(s.check(&k)["instead_of"], json!([{"id": "net.summyt.anathema.re", "name": "AnathemaRE", "version": "1.2"}]));
    let t = s.try_it(&k);
    // before the restart ours has it, but that says nothing about the new one
    assert_eq!((t["state"]["drivers"][0]["instead_of"].clone(), t["state"]["drivers"][0]["device_has"].clone()), (json!(["net.summyt.anathema.re"]), json!(null)));
    s.restart(false);
    let d = || s.state()["drivers"][0].clone();
    assert_eq!((d()["in_use"].clone(), d()["device_has"].clone()), (json!(false), json!({"id": "net.summyt.anathema.re", "name": "AnathemaRE"})));
    assert!(anathema_driver::words::unused(&d()).contains("AnathemaRE runs it"));
    *s.e.world.used.lock().unwrap() = vec!["org.example.mine".into()];
    assert_eq!((d()["in_use"].clone(), d()["device_has"]["name"].clone()), (json!(true), json!("My Driver")));
    assert_eq!(anathema_driver::words::unused(&d()), "");
    // a kept one comes second like ours
    assert!(s.e.keep(&ADMIN, "My Driver", &pw(), &mut |_| {}).is_ok());
    s.restart(false);
    s.e.world.shared.lock().unwrap().push("org.example.mine".into());
    let two = kext(&s.d.join("t2"), "Second", "org.example.second", "1.0", "", vec![2; 0x200], "_kernel_fn");
    let c = s.check(&two);
    assert_eq!(c["instead_of"].as_array().unwrap().iter().map(|k| k["name"].as_str().unwrap()).collect::<Vec<_>>(), ["AnathemaRE", "My Driver"]);
    s.try_it(&two);
    s.restart(false);
    let st = s.state();
    let d = st["drivers"].as_array().unwrap().iter().find(|d| d["name"] == "Second").unwrap();
    assert_eq!((d["in_use"].clone(), d["device_has"]["name"].clone()), (json!(false), json!("My Driver")));
}

#[test]
fn an_update_joins_them_again_or_says_so() {
    let s = system("update");
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    let new = make_parts(&s.d, "1.3");
    put_file(s.img(), USUAL, &new);
    assert_eq!(s.restart(false), None);
    let st = s.state();
    assert_eq!((s.states(), st["notice"]["code"].clone(), st["restart_needed"].clone()), (vec!["1.0 kept false".to_string()], json!("rejoined"), json!(true)));
    assert_eq!(s.restart(false), Some(added::Kind::Kept));
    assert_eq!(s.states(), ["1.0 kept true"]);
    // an update that brings no parts
    let mut other = new.clone();
    *other.last_mut().unwrap() ^= 1;
    put_file(s.img(), USUAL, &other);
    assert_eq!(s.restart(false), None);
    let st = s.state();
    assert_eq!((s.states(), st["drivers"][0]["reason"].clone(), st["why_not"].clone()), (vec!["1.0 off-after-update false".to_string()], json!("parts-other"), json!("parts-other")));
    assert_eq!(s.check(&s.mine("2.0"))["code"], "parts-other");
    fs::remove_file(s.d.join("Drivers/parts/parts.json")).unwrap();
    assert_eq!((s.check(&s.mine("2.0"))["code"].clone(), s.state()["why_not"].clone()), (json!("no-parts"), json!("no-parts")));
}

/// The app asks for a card's firmware only when the card's driver is in builtin.json, by its name. So every driver of ours
/// that firmware.json has files for and that an installation can have is in there, also when an update brought it and
/// nobody has added a driver.
#[test]
fn drivers_that_need_firmware_are_in_the_list_after_an_update_too() {
    let data = |f: &str| -> Value { serde_json::from_slice(&fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../anathema-core/data").join(f)).unwrap()).unwrap() };
    let (firmware, kexts) = (data("firmware.json"), data("kexts.json"));
    let wanted: std::collections::BTreeSet<&str> = firmware["cards"].as_array().unwrap().iter()
        .filter(|c| c["files"].as_array().is_some_and(|f| !f.is_empty())).flat_map(|c| c["kexts"].as_array().unwrap()).map(|k| k.as_str().unwrap()).collect();
    let shipped: Vec<(&str, &str)> = wanted.iter()
        .map(|w| kexts["kexts"].as_array().unwrap().iter().find(|k| k["kext"] == **w).unwrap_or_else(|| panic!("{w} is not in kexts.json")))
        .filter(|k| k["ship"] != "no").map(|k| (k["kext"].as_str().unwrap(), k["id"].as_str().unwrap())).collect();
    for name in ["AnxWiFi80211", "NVClean", "AnathemaBTFirmware"] {
        assert!(shipped.iter().any(|k| k.0 == name), "{name} is shipped and needs firmware: {shipped:?}");
    }
    let s = system("firmware-names");
    let list = || -> Vec<Value> { serde_json::from_slice(&fs::read(s.d.join("Drivers/builtin.json")).unwrap()).unwrap() };
    assert!(!list().iter().any(|b| b["name"] == "AnxWiFi80211"), "the older system has no such driver");
    put_file(s.img(), USUAL, &collections(&s.d, "1.3", &shipped).0);
    s.restart(false);
    let (file, state) = (list(), s.state()["builtin"].clone());
    for (name, id) in &shipped {
        assert!(file.iter().any(|b| b["name"] == *name && b["id"] == *id), "{name} is missing in builtin.json: {file:?}");
        assert!(state.as_array().unwrap().iter().any(|b| b["name"] == *name), "{name} is missing in the state: {state}");
    }
    assert!(file.iter().any(|b| b["name"] == "AnathemaRE" && b["version"] == "1.3"), "{file:?}");
    // the parts are unpacked once for it, not at every start
    fs::write(s.d.join("Drivers/builtin.json"), "[]").unwrap();
    s.restart(false);
    assert!(list().is_empty(), "made again without a reason");
}

/// The loader went back to the collection without the new drivers: a kept driver is joined to that one, and the driver
/// that stopped the start doesn't come back with it.
#[test]
fn after_the_loader_took_the_new_drivers_out() {
    let s = system("rolled-back");
    let (all, less) = collections(&s.d, "1.2", &[NEW_KEXT]);
    assert!(all != less);
    let has_new = |x: &[u8]| x.windows(NEW.len()).any(|w| w == NEW.as_bytes());
    assert!(has_new(&all) && !has_new(&less));
    let joined = |record: &str| {
        let boot = Boot(&s.e.world.esp);
        boot.read(&boot.record(record).unwrap().unwrap().file).unwrap().unwrap()
    };
    let ours = || s.state()["builtin"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    put_file(s.img(), USUAL, &all);
    fs::remove_file(s.d.join("Drivers/builtin.json")).unwrap();
    s.restart(false);
    assert!(ours().contains(&"AnathemaNew".to_string()), "{:?}", ours());
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    assert!(s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).is_ok());
    assert!(has_new(&joined(added::KEPT)));

    put_file(s.img(), USUAL, &less);
    // the list of our drivers is still the one written with the new driver in it
    assert!(!ours().contains(&"AnathemaNew".to_string()), "{:?}", ours());
    assert_eq!(s.restart(false), None);
    let st = s.state();
    assert_eq!((st["ready"].clone(), s.states(), st["notice"]["code"].clone()), (json!(true), vec!["1.0 kept false".to_string()], json!("rejoined")));
    assert_eq!(s.restart(false), Some(added::Kind::Kept));
    assert_eq!(s.states(), ["1.0 kept true"]);
    assert!(!has_new(&joined(added::KEPT)), "the driver that stopped the start is back");
    assert!(ours().contains(&"AnathemaRE".to_string()) && !ours().contains(&"AnathemaNew".to_string()), "{:?}", ours());
    // and another one can be tried
    let t = s.try_it(&kext(&s.d.join("t2"), "Second", "org.example.second", "1.0", "", vec![2; 0x200], "_kernel_fn"));
    assert_eq!(t["ok"], true, "{t}");
    assert!(!has_new(&joined(added::TRIAL)));
}

#[test]
fn a_full_boot_partition() {
    let s = system("full");
    let k = s.mine("1.0");
    let f = fs::OpenOptions::new().read(true).write(true).open(s.img()).unwrap();
    let fsys = fatfs::FileSystem::new(f, fatfs::FsOptions::new()).unwrap();
    let st = fsys.stats().unwrap();
    let free = st.free_clusters() as usize * st.cluster_size() as usize;
    fsys.root_dir().create_file("big").unwrap().write_all(&vec![1; free - (1 << 20)]).unwrap();
    fsys.unmount().unwrap();
    let r = s.try_it(&k);
    assert!(r["code"] == "no-room" && r["needed_mb"].as_u64().unwrap() > r["free_mb"].as_u64().unwrap(), "{r}");
    assert!(s.states().is_empty());
    assert_eq!(s.e.world.asked.load(SeqCst), 0, "somebody typed the password for nothing");
    assert_eq!(s.restart(false), None);
}

/// After every write of the first and the last ones, and some between, of try, keep, remove and cancel the power goes: the next start works, the list says what
/// really runs, and the same thing can be done again.
#[test]
fn a_power_cut_at_every_write() {
    let s = system("cut");
    let (k1, k2) = (s.mine("1.0"), s.mine("2.0"));
    let saved = s.d.join("saved");
    let copy = |a: &Path, b: &Path| {
        let _ = fs::remove_dir_all(b);
        assert!(std::process::Command::new("cp").arg("-R").arg(a).arg(b).status().unwrap().success());
    };
    let (mut cuts, mut swept) = (0, 0);
    let steps: [(&str, &dyn Fn(&Sys) -> bool); 5] = [
        ("try", &|s| s.try_it(&k1)["ok"] == true),
        ("keep", &|s| s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).is_ok()),
        ("try over a kept one", &|s| s.try_it(&k2)["ok"] == true),
        ("cancel", &|s| s.e.cancel(&ADMIN).is_ok()),
        ("remove", &|s| s.e.remove(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).is_ok()),
    ];
    for (what, step) in steps {
        let (img, dir) = (s.img().to_path_buf(), s.d.join("Drivers"));
        copy(&dir, &saved);
        fs::copy(&img, s.d.join("esp.saved")).unwrap();
        let (session, before) = (s.e.world.session.load(SeqCst), s.e.world.args.lock().unwrap().clone());
        // once whole, to know how many writes there are. Most of them are the collection's own sectors, all alike.
        assert!(step(&s), "{what}");
        let all = i64::MAX - s.power.load(SeqCst);
        let back = || {
            copy(&saved, &dir);
            fs::copy(s.d.join("esp.saved"), &img).unwrap();
            let _ = fs::remove_file(s.d.join("boot-space"));
            s.e.world.session.store(session, SeqCst);
            *s.e.world.args.lock().unwrap() = before.clone();
        };
        back();
        for n in (0..all).filter(|n| *n < 45 || *n >= all - 45 || n % (all / 25 + 1) == 0) {
            s.power.store(n, SeqCst);
            let _ = step(&s);
            cuts += 1;
            eprintln!("{what}: cut after {n} of {all} writes");
            s.fall(false);
            let args = s.e.world.args.lock().unwrap().clone();
            let st = s.state();
            let runs: Vec<&Value> = st["drivers"].as_array().unwrap().iter().filter(|d| d["running"] == true).collect();
            assert_eq!(!runs.is_empty(), args.contains("anxadded="), "{what}, cut after {n} writes: {st} but {args}");
            for d in st["drivers"].as_array().unwrap() {
                assert!(["on-trial", "kept", "trial-over", "trial-failed"].contains(&d["state"].as_str().unwrap()), "{what}, cut after {n}: {d}");
            }
            // nothing stands in the way of doing it again, from here
            if let Some(d) = st["drivers"].as_array().unwrap().iter().find(|d| d["state"] == "on-trial" || d["state"] == "kept") {
                let id = d["id"].as_str().unwrap().to_string();
                let r = line(s.e.remove(&ADMIN, &id, &pw(), &mut |_| {}));
                assert_eq!(r["ok"], true, "{what}, cut after {n}: {r}");
            }
            let r = s.try_it(&k1);
            assert!(r["ok"] == true || r["code"] == "refused" || r["code"] == "trial-running", "{what}, cut after {n}: {r}");
            if r["ok"] == true {
                let lost = anathema_fat::Fat::open(s.e.world.esp.open().unwrap()).unwrap().lost();
                assert_eq!(lost, Ok(0), "{what}, cut after {n} of {all}: the space of a collection stays in use");
                swept += 1;
            }
            back();
        }
        s.power.store(i64::MAX, SeqCst);
        assert!(step(&s), "{what}");
        if what == "try" {
            s.restart(false);
        }
    }
    assert!(cuts > 200 && swept > 100, "{cuts}, {swept}");
}
#[test]
fn archives() {
    let one = |p: &str, d: Vec<u8>| { let mut f = Files::default(); f.add(p, d).unwrap(); f };
    let zip = |all: &[(&str, &[u8])]| {
        let (mut out, mut dir) = (Vec::new(), Vec::new());
        for (n, d) in all {
            let at = out.len() as u32;
            let mut h = Vec::new();
            for v in [0u16, 0, 0, 0] { h.extend(v.to_le_bytes()); }
            for v in [0u32, d.len() as u32, d.len() as u32] { h.extend(v.to_le_bytes()); }
            h.extend((n.len() as u16).to_le_bytes());
            h.extend(0u16.to_le_bytes());
            out.extend(0x0403_4b50u32.to_le_bytes()); out.extend(20u16.to_le_bytes()); out.extend(&h); out.extend(n.as_bytes()); out.extend(*d);
            dir.extend(0x0201_4b50u32.to_le_bytes()); dir.extend([20, 0, 20, 0]); dir.extend(&h); dir.extend([0; 10]); dir.extend(at.to_le_bytes()); dir.extend(n.as_bytes());
        }
        let (at, len, n) = (out.len() as u32, dir.len() as u32, all.len() as u16);
        out.extend(dir); out.extend(0x0605_4b50u32.to_le_bytes()); out.extend([0; 4]); out.extend(n.to_le_bytes()); out.extend(n.to_le_bytes()); out.extend(len.to_le_bytes()); out.extend(at.to_le_bytes()); out.extend([0; 2]);
        out
    };
    let info: &[u8] = b"<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>a</string></dict></plist>";
    let find = |z: Vec<u8>| unpack::find("a.zip", one("a.zip", z));
    let (n, f) = find(zip(&[("d/A B.kext/Contents/Info.plist", info), ("d/A B.kext/Contents/PlugIns/C.kext/Contents/Info.plist", info), ("__MACOSX/d/A B.kext/x", b"x"), ("A.kext.dSYM/Contents/Info.plist", info), ("README", b"r")])).unwrap();
    assert_eq!((n.as_str(), f.len()), ("A B.kext", 2));
    let code = |z| find(z).unwrap_err().code;
    assert_eq!(code(zip(&[("A.kext/Contents/Info.plist", info), ("B.kext/Contents/Info.plist", info)])), "several");
    assert_eq!(code(zip(&[("README", b"r")])), "none");
    for bad in ["A.kext/../../../etc/x", "/A.kext/x", "A.kext//x", "A.kext/./x", "A.kext/a\nb"] {
        assert_eq!(code(zip(&[("A.kext/Contents/Info.plist", info), (bad, b"x")])), "damaged", "{bad}");
    }
    assert_eq!(code(zip(&[("A.kext/Contents/Info.plist", info), ("A.kext/Contents/Info.plist", info)])), "damaged");
    // says it holds 4 GB; says less than it has; is cut anywhere
    let good = zip(&[("A.kext/Contents/Info.plist", info)]);
    let size = good.windows(4).rposition(|w| w == (info.len() as u32).to_le_bytes()).unwrap();
    let mut z = good.clone();
    z[size..size + 4].copy_from_slice(&0xf000_0000u32.to_le_bytes());
    assert_eq!(code(z), "too-big");
    for i in 0..good.len() {
        assert!(find(good[..i].to_vec()).is_err());
        let mut z = good.clone();
        z[i] ^= 0x55;
        let _ = find(z);
    }
    assert_eq!(unpack::find("a.dmg", one("a.dmg", vec![0; 5000])).unwrap_err().code, "damaged");
    // two names the volume takes for one
    let mut f = Files::default();
    f.add("Contents/Info.plist", info.to_vec()).unwrap();
    f.add("contents/info.plist", info.to_vec()).unwrap();
    assert!(f.write(&temp_dir("twice").join("x")).is_err());
}

const RE: &str = "net.summyt.anathema.re";

/// A system whose own driver is 1.0, on which somebody added and kept a kit's 1.1 of it, and `both`: one of somebody else's.
fn with_kit(tag: &str, both: bool) -> Sys {
    let s = system(tag);
    put_file(s.img(), USUAL, &make_parts(&s.d, "1.0"));
    s.restart(false);
    let kit = kext(&s.d.join("kit"), "AnathemaRE", RE, "1.1", "__ZN4Ours10gMetaClassE", vec![1; 0x200], "_kernel_fn");
    let mut add = vec![(kit, RE)];
    if both {
        add.push((s.mine("1.0"), "org.example.mine"));
    }
    for (k, id) in add {
        assert_eq!(s.try_it(&k)["ok"], true);
        s.restart(false);
        assert!(s.e.keep(&ADMIN, id, &pw(), &mut |_| {}).is_ok());
    }
    assert_eq!(s.restart(false), Some(added::Kind::Kept));
    s
}

fn update_to(s: &Sys, builtin: &str) {
    put_file(s.img(), USUAL, &make_parts(&s.d, builtin));
}

fn on_drive(s: &Sys) -> Value {
    serde_json::from_slice(&fs::read(s.d.join("Drivers/store.json")).unwrap()).unwrap()
}

#[test]
fn an_update_with_the_same_or_a_newer_driver_sets_the_kept_one_aside() {
    for builtin in ["1.1", "1.2"] {
        let s = with_kit(&format!("aside-{builtin}"), true);
        update_to(&s, builtin);
        assert_eq!(s.restart(false), None);
        let st = s.state();
        assert_eq!((s.states(), st["notice"]["code"].clone()), (vec!["1.1 set-aside false".to_string(), "1.0 kept false".to_string()], json!("set-aside")), "{builtin}");
        // the one of somebody else's is joined again, without ours
        assert_eq!(s.restart(false), Some(added::Kind::Kept));
        assert_eq!(s.states(), ["1.1 set-aside false", "1.0 kept true"]);
        // a driver manager that somebody rolls back to reads a kept driver
        let d = &on_drive(&s)["drivers"][0];
        assert_eq!((d["state"].clone(), d["aside"].clone()), (json!("kept"), json!(true)));
        assert_eq!(fs::read_dir(s.d.join("Drivers/added")).unwrap().count(), 2);
        // and it can be brought back, until removed
        let r = line(s.e.keep(&ADMIN, "AnathemaRE", &pw(), &mut |_| {}));
        assert!(r["ok"] == true && r["state"]["restart_needed"] == true, "{r}");
        assert_eq!(s.restart(false), Some(added::Kind::Kept));
        assert_eq!(s.states(), ["1.1 kept true", "1.0 kept true"]);
        assert!(on_drive(&s)["drivers"][0].get("aside").is_none());
    }
}

#[test]
fn a_kept_driver_newer_than_the_systems_stays() {
    let s = with_kit("newer", true);
    update_to(&s, "1.0.5");
    assert_eq!(s.restart(false), None);
    assert_eq!(s.state()["notice"]["code"], "rejoined");
    assert_eq!(s.restart(false), Some(added::Kind::Kept));
    assert_eq!(s.states(), ["1.1 kept true", "1.0 kept true"]);
}

/// Interrupted anywhere in the first start after the update, the next start ends at the same place.
#[test]
fn setting_aside_cut_short_is_done_again() {
    let s = with_kit("aside-cut", false);
    update_to(&s, "1.2");
    let store = s.d.join("Drivers/store.json");
    let (before, esp, session) = (fs::read(&store).unwrap(), fs::read(s.img()).unwrap(), s.e.world.session.load(SeqCst));
    let args = s.e.world.args.lock().unwrap().clone();
    let back = || {
        fs::write(&store, &before).unwrap();
        fs::write(s.img(), &esp).unwrap();
        s.e.world.session.store(session, SeqCst);
        *s.e.world.args.lock().unwrap() = args.clone();
    };
    s.restart(false);
    let all = i64::MAX - s.power.load(SeqCst);
    for n in 0..=all.min(40) {
        back();
        s.fall(true);
        s.power.store(n, SeqCst);
        let _ = s.e.new_start();
        s.fall(false);
        assert_eq!(s.states(), ["1.1 set-aside false"], "cut after {n} of {all} writes");
    }
    // the boot partition was written, the memory not yet
    back();
    s.restart(false);
    fs::write(&store, &before).unwrap();
    s.restart(false);
    assert_eq!(s.states(), ["1.1 set-aside false"]);
}

/// Back on the older system, its driver manager doesn't know "aside": it sees a kept driver without a record.
#[test]
fn after_a_rollback_the_set_aside_driver_is_kept_again() {
    let s = with_kit("aside-back", true);
    update_to(&s, "1.2");
    s.restart(false);
    let mut old = on_drive(&s);
    old["drivers"][0].as_object_mut().unwrap().remove("aside");
    fs::write(s.d.join("Drivers/store.json"), serde_json::to_vec(&old).unwrap()).unwrap();
    update_to(&s, "1.0");
    assert_eq!(s.restart(false), None);
    assert_eq!(s.restart(false), Some(added::Kind::Kept));
    assert_eq!(s.states(), ["1.1 kept true", "1.0 kept true"]);
}

/// launchd gives 5 s: a shutdown doesn't wait for the look at this start, which reads for up to a minute.
#[test]
fn a_shutdown_during_the_look_at_a_start() {
    let s = system("slow-look");
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    s.restart(false);
    s.e.world.session.fetch_add(1, SeqCst);
    SLOW.store(true, SeqCst);
    let (tell, told) = std::sync::mpsc::channel();
    let e = &s.e;
    std::thread::scope(|t| {
        t.spawn(|| e.new_start());
        while e.work.try_lock().is_ok() {
            std::thread::yield_now();
        }
        t.spawn(move || {
            drop(e.stop());
            let _ = tell.send(());
        });
        let gone = told.recv_timeout(std::time::Duration::from_secs(5));
        SLOW.store(false, SeqCst);
        assert!(gone.is_ok(), "the shutdown waited for the look");
    });
}

/// The list everybody reads takes long too. A shutdown comes while it is made: after the look, and when macOS is up.
#[test]
fn a_shutdown_while_the_list_is_made() {
    let s = system("slow-list");
    let e = &s.e;
    let leaves = |what: &str, work: &(dyn Fn() + Sync)| {
        e.world.asking.store(false, SeqCst);
        e.world.stuck.store(true, SeqCst);
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::scope(|t| {
            t.spawn(work);
            while !e.world.asking.load(SeqCst) {
                std::thread::yield_now();
            }
            t.spawn(move || {
                drop(e.stop());
                let _ = tell.send(());
            });
            let gone = told.recv_timeout(std::time::Duration::from_secs(5));
            e.world.stuck.store(false, SeqCst);
            assert!(gone.is_ok(), "the shutdown waited for the list {what}");
        });
    };
    e.world.session.fetch_add(1, SeqCst);
    leaves("after the look", &|| {
        let _ = e.new_start().unwrap();
    });
    leaves("of a good start", &|| e.good_start().unwrap());
    // the list was made in the end, from what was saved
    assert_eq!(e.state().unwrap()["state"]["session"], e.world.session().as_str());
}

/// Starts that are over before the look at them was done are no sudden ends: the kept driver stays.
#[test]
fn short_starts_are_no_sudden_ends() {
    let s = system("short");
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    s.restart(false);
    s.e.good_start().unwrap();
    for _ in 0..4 {
        s.restart(true);
        s.restart(false);
        s.e.good_start().unwrap();
        assert_eq!(s.states(), ["1.0 kept true"]);
    }
}

/// Of two kept drivers one is removed: it is gone with the next start, and doesn't come back into the list.
#[test]
fn removing_one_of_two_kept_drivers() {
    let s = with_kit("one-of-two", true);
    let store = s.d.join("Drivers/store.json");
    let (before, esp) = (fs::read(&store).unwrap(), fs::read(s.img()).unwrap());
    let r = line(s.e.remove(&ADMIN, "AnathemaRE", &pw(), &mut |_| {}));
    assert!(r["ok"] == true && r["state"]["restart_needed"] == true, "{r}");
    assert_eq!(s.states(), ["1.1 removing true", "1.0 kept true"]);
    for _ in 0..2 {
        assert_eq!(s.restart(false), Some(added::Kind::Kept));
        assert_eq!(s.states(), ["1.0 kept true"]);
    }
    // cut short before the boot partition was written: the driver still runs, and the list says so
    let mut cut: Value = serde_json::from_slice(&before).unwrap();
    let kept = cut["kept"].clone();
    cut["drivers"][0]["state"] = json!("removing");
    cut["drivers"][0]["removed_from"] = kept;
    fs::write(&store, serde_json::to_vec(&cut).unwrap()).unwrap();
    fs::write(s.img(), &esp).unwrap();
    assert_eq!(s.restart(false), Some(added::Kind::Kept));
    assert_eq!(s.states(), ["1.1 kept true", "1.0 kept true"]);
    // and it can be removed after all
    assert_eq!(line(s.e.remove(&ADMIN, "AnathemaRE", &pw(), &mut |_| {}))["ok"], true);
    s.restart(false);
    assert_eq!(s.states(), ["1.0 kept true"]);
}

/// Two kits are set aside by one update: the notice names both.
#[test]
fn a_notice_names_every_driver_set_aside() {
    let s = with_kit("aside-two", false);
    let kit = kext(&s.d.join("kit2"), "AnathemaNew", NEW, "1.0", "__ZN3New10gMetaClassE", vec![4; 0x200], "_kernel_fn");
    assert_eq!(s.try_it(&kit)["ok"], true);
    s.restart(false);
    assert!(s.e.keep(&ADMIN, NEW, &pw(), &mut |_| {}).is_ok());
    s.restart(false);
    put_file(s.img(), USUAL, &collections(&s.d, "1.2", &[NEW_KEXT]).0);
    s.restart(false);
    let st = s.state();
    assert_eq!(s.states(), ["1.1 set-aside false", "1.0 set-aside false"]);
    assert_eq!((st["notice"]["name"].clone(), st["notice"]["more"].clone()), (json!("AnathemaRE"), json!(["AnathemaNew"])));
    assert_eq!(anathema_driver::words::window(&st).unwrap().0, "Drivers AnathemaRE and AnathemaNew");
}

mod firmware {
    use super::*;
    use anathema_driver::firmware::{add, List};
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

    const DIR: &str = "/private/var/db/anathema/firmware";

    fn sha(b: &[u8]) -> String {
        anathema_media::hash::sha256(b)
    }

    fn list() -> List {
        List::of(&json!({
            "dir": DIR,
            "licences": [{"name": "LICENCE.a", "sha256": sha(b"terms a"), "notices": [{"path": "a/b/Notice.txt", "sha256": sha(b"notice")}]},
                         {"name": "LICENCE.n", "sha256": sha(b"terms n"), "dir": "/private/var/db/nvclean"}],
            "files": [{"file": "a.bin", "sha256": sha(b"aaa"), "licence": "LICENCE.a"}, {"file": "n.bin", "sha256": sha(b"nnn"), "licence": "LICENCE.n"},
                      {"file": "twin-1.bin", "sha256": sha(b"twin"), "licence": "LICENCE.a"}, {"file": "twin-2.bin", "sha256": sha(b"twin"), "licence": "LICENCE.a"}],
            "cards": [{"kexts": ["AnathemaWiFi"], "files": ["a.bin"]}, {"kexts": ["NVClean"], "files": ["n.bin"]}],
        }))
    }

    fn me() -> (u32, u32) {
        // SAFETY: no arguments, no failure
        unsafe { (libc::geteuid(), libc::getegid()) }
    }

    /// The volume of `s`, and what `add` says to these files under the names the caller gives them.
    fn put(s: &Sys, admin: bool, files: &[(&str, &[u8])]) -> Value {
        let root = s.d.join("volume");
        fs::create_dir_all(root.join("private/var/db")).unwrap();
        let mut sent = Files::default();
        files.iter().for_each(|(n, b)| sent.add(n, b.to_vec()).unwrap());
        let peer = Peer { uid: me().0, admin, sandboxed: false };
        line(add(&s.e, &list(), &root, me(), &peer, &sent, &pw(), &mut |_| {}))
    }

    fn there(s: &Sys, dir: &str) -> Vec<String> {
        let mut n: Vec<String> = fs::read_dir(s.d.join("volume").join(&dir[1..])).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        n.sort();
        n
    }

    #[test]
    fn names_and_folders_come_from_the_list() {
        let s = system("fw-names");
        let a = put(&s, true, &[("private/etc/sudoers", b"aaa"), ("evil.kext", b"terms a"), ("n", b"notice"), ("1", b"nnn"), ("2", b"terms n")]);
        assert_eq!((a["ok"].as_bool(), a["files"].as_u64()), (Some(true), Some(5)), "{a}");
        assert_eq!(there(&s, DIR), ["LICENCE.a", "a-b-Notice.txt", "a.bin"]);
        assert_eq!(there(&s, "/private/var/db/nvclean"), ["LICENCE.n", "n.bin"]);
        let f = fs::metadata(s.d.join("volume/private/var/db/anathema/firmware/a.bin")).unwrap();
        assert_eq!((f.mode() & 0o7777, f.uid()), (0o644, me().0));
        // the same again changes nothing and is no error
        assert_eq!(put(&s, true, &[("a", b"aaa"), ("b", b"terms a")])["ok"], true);
    }

    /// Two chips may want the same bytes under two names (rtl8761bu_config.bin is rtl8922au_config.bin): each finds its own.
    #[test]
    fn one_content_gets_all_its_names() {
        let s = system("fw-twins");
        let a = put(&s, true, &[("1", b"twin"), ("2", b"terms a")]);
        assert_eq!((a["ok"].as_bool(), a["files"].as_u64()), (Some(true), Some(3)), "{a}");
        assert_eq!(there(&s, DIR), ["LICENCE.a", "twin-1.bin", "twin-2.bin"]);
        // sent under both names it is still one content
        assert_eq!(put(&s, true, &[("1", b"twin"), ("2", b"terms a"), ("3", b"twin")])["files"], 3);
    }

    /// Every name the real list has can be reached by the bytes it stands for.
    #[test]
    fn the_real_list_loses_no_name() {
        let l: Value = serde_json::from_str(include_str!("../../anathema-core/data/firmware.json")).unwrap();
        let ours = List::ours();
        for f in l["files"].as_array().unwrap() {
            let (sha, name) = (f["sha256"].as_str().unwrap(), f["file"].as_str().unwrap());
            assert!(ours.names(sha).any(|n| n == name), "{name}");
        }
    }

    #[test]
    fn nothing_is_written_for_a_file_out_of_the_list() {
        let s = system("fw-other");
        for (files, why) in [
            (&[("a.bin", &b"aab"[..]), ("LICENCE.a", b"terms a")][..], "list"),
            (&[("a.bin", b"aaa"), ("LICENCE.a", b"terms a"), ("more", b"#!/bin/sh")], "list"),
            (&[("a.bin", b"aaa")], "licence"),
            (&[("a.bin", b"aaa"), ("LICENCE.n", b"terms n")], "licence"),
            (&[("LICENCE.a", b"terms a")], "no firmware"),
            (&[], "no firmware"),
        ] {
            let a = put(&s, true, files);
            assert!(a["code"] == "not-firmware" && a["detail"].as_str().unwrap().contains(why), "{a}");
        }
        assert_eq!(s.e.world.asked.load(SeqCst), 0, "nobody types a password for that");
        assert!(there(&s, "/private/var/db").is_empty());
    }

    #[test]
    fn only_an_administrator_with_the_password() {
        let s = system("fw-password");
        let good: &[(&str, &[u8])] = &[("a", b"aaa"), ("b", b"terms a")];
        assert_eq!(put(&s, false, good)["code"], "not-admin");
        s.e.world.accepts.store(false, SeqCst);
        assert_eq!(put(&s, true, good)["code"], "password");
        assert!(there(&s, "/private/var/db").is_empty());
    }

    #[test]
    fn links_and_open_folders_lead_nowhere() {
        let good: &[(&str, &[u8])] = &[("a", b"aaa"), ("b", b"terms a")];
        // a folder on the way is a link
        let s = system("fw-link");
        let (db, out) = (s.d.join("volume/private/var/db"), s.d.join("out"));
        fs::create_dir_all(&db).unwrap();
        fs::create_dir_all(out.join("firmware")).unwrap();
        symlink(&out, db.join("anathema")).unwrap();
        assert_eq!(put(&s, true, good)["code"], "internal");
        assert_eq!(fs::read_dir(out.join("firmware")).unwrap().count(), 0);
        // the file and its working name are links: replaced, and what they point at stays
        let s = system("fw-link2");
        let to = s.d.join("volume").join(&DIR[1..]);
        fs::create_dir_all(&to).unwrap();
        let victim = s.d.join("victim");
        fs::write(&victim, "mine").unwrap();
        symlink(&victim, to.join("a.bin")).unwrap();
        symlink(&victim, to.join(".a.bin.new")).unwrap();
        assert_eq!(put(&s, true, good)["ok"], true);
        assert_eq!(fs::read(&victim).unwrap(), b"mine");
        assert!(fs::symlink_metadata(to.join("a.bin")).unwrap().is_file());
        // others could change the files afterwards
        fs::set_permissions(&to, fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(put(&s, true, good)["code"], "internal");
    }

    /// A folder has the name of the last file: what was written before it goes again.
    #[test]
    fn a_failure_leaves_no_half_files() {
        let s = system("fw-half");
        fs::create_dir_all(s.d.join("volume/private/var/db/anathema/firmware/.a.bin.new")).unwrap();
        assert_eq!(put(&s, true, &[("1", b"terms a"), ("2", b"aaa")])["code"], "internal");
        assert_eq!(there(&s, DIR), [".a.bin.new"]);
    }

    #[test]
    fn the_real_list_stays_in_its_two_folders() {
        let l: Value = serde_json::from_str(include_str!("../../anathema-core/data/firmware.json")).unwrap();
        let dirs: Vec<&str> = l["licences"].as_array().unwrap().iter().filter_map(|x| x["dir"].as_str()).chain(l["dir"].as_str()).collect();
        assert_eq!(dirs, ["/private/var/db/nvclean", DIR]);
        let mut names: Vec<String> = l["files"].as_array().unwrap().iter().chain(l["licences"].as_array().unwrap()).map(|f| f["file"].as_str().or(f["name"].as_str()).unwrap().to_string()).collect();
        assert!(names.iter().all(|n| !n.contains('/') && !n.starts_with('.')));
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n);
    }
}

// ------------------------------------------------------------- drivers of a signed release

fn tar_of(kext: &Path) -> (String, Vec<u8>) {
    let name = kext.file_name().unwrap().to_str().unwrap().to_string();
    let mut t = tar::Builder::new(Vec::new());
    for (path, data) in from_folder(kext).unwrap().iter() {
        let mut h = tar::Header::new_ustar();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        t.append_data(&mut h, format!("{name}/{path}"), &data[..]).unwrap();
    }
    (format!("{name}.tar"), t.into_inner().unwrap())
}

/// A release as `drivers-update.sh` makes it, with one driver, and the list of withdrawn updates.
struct Release {
    version: &'static str,
    serial: u64,
    withdrawn: &'static str,
    /// more fields of the driver's entry
    more: Value,
}

const RELEASE: Release = Release { version: "1.0.0", serial: 1, withdrawn: "[]", more: Value::Null };

fn signed(data: &[u8], key: &SigningKey) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.encode(key.sign(data).to_bytes()).into_bytes()
}

fn release(r: &Release, kext: &Path, key: &SigningKey) -> Vec<(String, Vec<u8>)> {
    let (file, tar) = tar_of(kext);
    let mut entry = json!({"name": file, "target": format!("esp:anathema/drivers/{file}"), "component": "kexts",
        "sha256": anathema_media::hash::sha256(&tar), "size": tar.len(), "match": {"pci": [{"vendor": "10ec", "device": "8125"}]}});
    for (k, v) in r.more.as_object().into_iter().flatten() {
        entry[k] = v.clone();
    }
    let manifest = serde_json::to_vec(&json!({"format": 1, "kind": "drivers", "version": r.version, "files": [entry]})).unwrap();
    let list = format!(r#"{{"format":1,"kind":"revoked","serial":{},"revoked":{{"system":[],"app":[],"drivers":{}}}}}"#, r.serial, r.withdrawn).into_bytes();
    vec![
        ("manifest.json.sig".into(), signed(&manifest, key)),
        ("manifest.json".into(), manifest),
        ("revoked.json.sig".into(), signed(&list, key)),
        ("revoked.json".into(), list),
        (file, tar),
    ]
}

impl Sys {
    /// The same driver as `mine`, under a name a release can have.
    fn released(&self) -> PathBuf {
        kext(&self.d.join("released"), "Mine", "org.example.mine", "1.0", "__ZN4Mine10gMetaClassE", vec![0; 0x200], "_kernel_fn")
    }
    fn listed(&self, files: &[(String, Vec<u8>)]) -> Value {
        let mut sent = Files::default();
        files.iter().for_each(|(n, d)| sent.add(n, d.clone()).unwrap());
        line(self.e.check_listed(&ADMIN, sent))
    }
}

#[test]
fn only_a_signed_release_makes_a_driver_one_of_ours() {
    let s = system("listed");
    let k = s.released();
    let c = s.listed(&release(&RELEASE, &k, &release_key()));
    assert!(c["ok"] == true && c["refused"].is_null(), "{c}");
    assert_eq!((c["maker"]["anathema"].clone(), c["warnings"].clone()), (json!(true), json!(["private-functions"])), "{c}");
    let t = line(s.e.try_it(&ADMIN, c["sha256"].as_str().unwrap(), &pw(), &mut |_| {}));
    assert_eq!((t["state"]["drivers"][0]["maker"]["anathema"].clone(), t["state"]["drivers"][0]["file"].clone()), (json!(true), json!("Mine.kext.tar")), "{t}");
    assert_eq!(s.restart(false), Some(added::Kind::Trial));
    s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    assert_eq!(s.state()["drivers"][0]["maker"]["anathema"], true);
    // the same bytes chosen as a file are anybody's again
    let again = s.check(&k);
    assert_eq!((again["maker"]["anathema"].clone(), again["warnings"][0].clone()), (json!(false), json!("not-from-anathema")));
}

#[test]
fn a_file_after_a_release_keeps_its_warning() {
    let s = system("after");
    let k = s.released();
    assert_eq!(s.listed(&release(&RELEASE, &k, &release_key()))["ok"], true);
    let t = s.try_it(&k);
    assert_eq!(t["state"]["drivers"][0]["maker"]["anathema"], false, "{t}");
}

#[test]
fn what_is_not_proven_is_refused() {
    let s = system("unproven");
    let k = s.released();
    let good = || release(&RELEASE, &k, &release_key());
    let changed = |name: &str, f: &dyn Fn(&mut Vec<u8>)| {
        let mut all = good();
        f(&mut all.iter_mut().find(|(n, _)| n == name).unwrap().1);
        s.listed(&all)["code"].clone()
    };
    assert_eq!(s.listed(&release(&RELEASE, &k, &SigningKey::from_bytes(&[6; 32])))["code"], "list-bad");
    for name in ["manifest.json", "revoked.json"] {
        assert_eq!(changed(name, &|d| d.push(b' ')), "list-bad", "{name}");
    }
    assert_eq!(changed("Mine.kext.tar", &|d| d[600] ^= 1), "list-mismatch");
    let without: Vec<_> = good().into_iter().filter(|(n, _)| n != "revoked.json").collect();
    assert_eq!(s.listed(&without)["code"], "list-bad");
    // a driver the list doesn't name, and a second one
    let mut two = good();
    two.push(("Other.kext.tar".into(), b"x".to_vec()));
    assert_eq!(s.listed(&two)["code"], "list-bad");
    let mut other = good();
    other.last_mut().unwrap().0 = "Other.kext.tar".into();
    assert_eq!(s.listed(&other)["code"], "list-mismatch");
    for (r, code) in [
        (Release { withdrawn: r#"["1.0.0"]"#, ..RELEASE }, "list-withdrawn"),
        (Release { more: json!({"macos": ["27A1"]}), ..RELEASE }, "list-other-macos"),
    ] {
        assert_eq!(s.listed(&release(&r, &k, &release_key()))["code"], code);
    }
    *s.e.world.hardware.lock().unwrap() = Hardware::default();
    assert_eq!(s.listed(&good())["code"], "list-other-pc");
    assert!(fs::read_dir(s.d.join("Drivers/work/staged")).into_iter().flatten().next().is_none(), "nothing waits for a try");
}

#[test]
fn an_older_release_or_list_does_not_come_back() {
    let s = system("back");
    let k = s.released();
    let ask = |version, serial| s.listed(&release(&Release { version, serial, ..RELEASE }, &k, &release_key()));
    assert_eq!(ask("1.2.0", 3)["ok"], true);
    assert_eq!(ask("1.1.9", 3)["code"], "list-old");
    assert_eq!(ask("1.2.0", 2)["code"], "list-old");
    assert_eq!(ask("1.2.0", 3)["ok"], true);
    assert_eq!(ask("1.10.0", 4)["ok"], true);
}

/// A driver of a release has one name and one version wherever people read them: the release's.
#[test]
fn a_listed_driver_keeps_the_releases_name_and_version() {
    let s = system("named");
    let k = s.released();
    let r = Release { more: json!({"title": "My Network", "version": "9.1"}), ..RELEASE };
    let c = s.listed(&release(&r, &k, &release_key()));
    assert_eq!((&c["drivers"][0]["name"], &c["drivers"][0]["version"]), (&json!("My Network"), &json!("9.1")), "{c}");
    let t = line(s.e.try_it(&ADMIN, c["sha256"].as_str().unwrap(), &pw(), &mut |_| {}));
    let named = |d: &Value| assert_eq!((&d["name"], &d["version"]), (&json!("My Network"), &json!("9.1")), "{d}");
    named(&t["state"]["drivers"][0]);
    assert_eq!(s.restart(false), Some(added::Kind::Trial));
    assert_eq!(line(s.e.keep(&ADMIN, "My Network", &pw(), &mut |_| {}))["ok"], true);
    s.restart(false);
    named(&s.state()["drivers"][0]);
    // the name its file has still means it, as for one added before
    let r = line(s.e.remove(&ADMIN, "Mine", &pw(), &mut |_| {}));
    assert_eq!(r["ok"], true, "{r}");

    // a release that names none: the file's name and the release's version
    let c = s.listed(&release(&Release { version: "1.0.1", ..RELEASE }, &k, &release_key()));
    assert_eq!((&c["drivers"][0]["name"], &c["drivers"][0]["version"]), (&json!("Mine"), &json!("1.0.1")), "{c}");
}

/// What a driver manager from before wrote down has no name of a release, and is not forgotten for that.
#[test]
fn a_record_without_a_releases_name_still_loads() {
    let s = system("old-record");
    let old = r#"{"session":"S1","drivers":[{"id":"org.example.mine","name":"Mine","version":"1.0","file":"Mine.kext.tar","sha256":"ab","anathema":true,"state":"kept","running":true}]}"#;
    fs::write(s.d.join("Drivers/store.json"), old).unwrap();
    let d = s.state()["drivers"][0].clone();
    assert_eq!((&d["name"], &d["version"], &d["state"]), (&json!("Mine"), &json!("1.0"), &json!("kept")), "{d}");
}

/// The app's own word for a driver is not asked for, and a service that is older says it doesn't know the request.
#[cfg(unix)]
#[test]
fn over_the_socket() {
    use std::os::unix::net::UnixStream;
    let s = system("socket-listed");
    let k = s.released();
    let ask = |what: &str| {
        let files = release(&RELEASE, &k, &release_key());
        let (mut mine, theirs) = UnixStream::pair().unwrap();
        std::thread::scope(|t| {
            t.spawn(|| anathema_driver::serve::one(&s.e, &ADMIN, theirs));
            let list: Vec<Value> = files.iter().map(|(p, d)| json!({"path": p, "size": d.len()})).collect();
            writeln!(mine, "{}", json!({"v": 1, "do": what, "files": list, "anathema": true})).unwrap();
            let _ = files.iter().try_for_each(|(_, d)| mine.write_all(d));
            let mut all = String::new();
            mine.shutdown(std::net::Shutdown::Write).ok();
            mine.read_to_string(&mut all).ok();
            serde_json::from_str::<Value>(all.lines().last().unwrap()).unwrap()
        })
    };
    let c = ask("check-listed");
    assert_eq!((c["ok"].clone(), c["maker"]["anathema"].clone()), (json!(true), json!(true)), "{c}");
    assert_eq!(ask("check-of-tomorrow")["code"], "bad-request");
}

/// A drive that is really full, not one that only refuses writes: a small volume of its own for the driver manager.
#[cfg(target_os = "macos")]
struct FullDrive(PathBuf);

#[cfg(target_os = "macos")]
impl FullDrive {
    fn new(s: &mut Sys) -> FullDrive {
        let run = |program: &str, args: &[&std::ffi::OsStr]| assert!(std::process::Command::new(program).args(args).status().unwrap().success(), "{program} {args:?}");
        let (image, at) = (s.d.join("small.dmg"), s.d.join("small"));
        run("/usr/bin/hdiutil", &["create".as_ref(), "-quiet".as_ref(), "-size".as_ref(), "8m".as_ref(), "-fs".as_ref(), "HFS+".as_ref(), "-volname".as_ref(), "full".as_ref(), image.as_ref()]);
        run("/usr/bin/hdiutil", &["attach".as_ref(), "-quiet".as_ref(), "-nobrowse".as_ref(), "-mountpoint".as_ref(), at.as_ref(), image.as_ref()]);
        let drive = FullDrive(at.clone());
        run("/bin/cp", &["-R".as_ref(), s.e.dir.as_ref(), at.join("Drivers").as_ref()]);
        s.e.dir = at.join("Drivers");
        fill(&at);
        drive
    }
    /// The same with room left, for now.
    fn roomy(s: &mut Sys) -> FullDrive {
        let drive = FullDrive::new(s);
        drive.free();
        drive
    }
    fn free(&self) {
        fs::remove_file(self.0.join("fill")).unwrap();
    }
}

#[cfg(target_os = "macos")]
fn fill(at: &Path) {
        let mut fill = fs::File::create(at.join("fill")).unwrap();
        let mut piece = 1 << 20;
        while piece > 0 {
            if fill.write_all(&vec![1; piece]).is_err() {
                piece /= 2;
            }
        }
}

#[cfg(target_os = "macos")]
impl Drop for FullDrive {
    fn drop(&mut self) {
        let _ = std::process::Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&self.0).status();
    }
}

#[cfg(target_os = "macos")]
#[test]
fn keep_on_a_full_drive() {
    let mut s = system("reallyfull");
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    let drive = FullDrive::new(&mut s);
    let before = fs::read(s.img()).unwrap();
    let r = line(s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}));
    assert_eq!(r["code"], "disk-full", "{r}");
    assert!(fs::read(s.img()).unwrap() == before, "the boot partition was written: {r}");
    drive.free();
    assert_eq!(s.restart(false), None);
    assert_eq!(s.states(), ["1.0 trial-over false"]);
}

#[cfg(target_os = "macos")]
#[test]
fn keep_of_a_set_aside_driver_on_a_full_drive() {
    let mut s = with_kit("reallyfull-aside", false);
    update_to(&s, "1.2");
    assert_eq!(s.restart(false), None);
    let drive = FullDrive::new(&mut s);
    let before = fs::read(s.img()).unwrap();
    let r = line(s.e.keep(&ADMIN, "AnathemaRE", &pw(), &mut |_| {}));
    assert_eq!(r["code"], "disk-full", "{r}");
    assert!(fs::read(s.img()).unwrap() == before, "the boot partition was written: {r}");
    drive.free();
    assert_eq!(s.restart(false), None);
    assert_eq!(s.states(), ["1.1 set-aside false"]);
}

// ------------------------------------------------------------- "remove" and a drive that takes nothing more

/// A driver that waits for its restart, or a kept one.
#[cfg(unix)]
fn to_remove(tag: &str, kept: bool) -> Sys {
    let s = system(tag);
    assert_eq!(s.try_it(&s.mine("1.0"))["ok"], true);
    if kept {
        s.restart(false);
        s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    }
    s
}

/// "remove" says it couldn't: then the boot partition is as it was.
#[cfg(unix)]
fn refused_and_untouched(s: &Sys) -> Value {
    let before = fs::read(s.img()).unwrap();
    let r = line(s.e.remove(&ADMIN, "org.example.mine", &pw(), &mut |_| {}));
    assert_eq!(r["ok"], false, "{r}");
    assert!(fs::read(s.img()).unwrap() == before, "the boot partition was written: {r}");
    r
}

#[cfg(unix)]
#[test]
fn remove_on_a_drive_that_takes_no_writes() {
    use std::os::unix::fs::PermissionsExt;
    for (tag, kept) in [("rm-nowrite-waiting", false), ("rm-nowrite-kept", true)] {
        let s = to_remove(tag, kept);
        let dir = s.d.join("Drivers");
        let mode = |m| fs::set_permissions(&dir, fs::Permissions::from_mode(m)).unwrap();
        mode(0o500);
        refused_and_untouched(&s);
        mode(0o700);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn remove_on_a_full_drive() {
    for (tag, kept) in [("rm-full-waiting", false), ("rm-full-kept", true)] {
        let mut s = to_remove(tag, kept);
        let _drive = FullDrive::new(&mut s);
        assert_eq!(refused_and_untouched(&s)["code"], "disk-full", "{tag}");
    }
}

/// The drive fills up after "remove" has begun: once the boot partition is changed, the answer says so.
#[cfg(target_os = "macos")]
#[test]
fn the_drive_fills_while_a_driver_is_removed() {
    let mut s = to_remove("rm-fills", true);
    s.restart(false);
    let drive = FullDrive::roomy(&mut s);
    let (at, state) = (drive.0.clone(), s.e.dir.join("state.json"));
    let mut done = false;
    ON_OPEN.lock().unwrap().push((s.img().into(), Box::new(move || {
        if !done && fs::read_to_string(&state).is_ok_and(|t| t.contains("removing")) {
            done = true;
            fill(&at);
        }
    })));
    let before = fs::read(s.img()).unwrap();
    let r = line(s.e.remove(&ADMIN, "org.example.mine", &pw(), &mut |_| {}));
    assert!(fs::read(s.img()).unwrap() != before, "{r}");
    assert_eq!(r["ok"], true, "the boot partition was changed: {r}");
    drive.free();
    assert_eq!(s.restart(false), None);
    assert!(s.states().is_empty());
}

/// What `tools/release/drivers-update.sh` really makes, signed by it with the tests' key, so that the script and the
/// service can't drift apart.
#[cfg(unix)]
#[test]
fn a_release_made_by_the_script_is_taken() {
    use std::process::Command;
    // LibreSSL, macOS' own, can't sign with Ed25519
    let version = Command::new("openssl").arg("version").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    if !version.strip_prefix("OpenSSL ").and_then(|v| v.split('.').next()?.parse::<u32>().ok()).is_some_and(|major| major >= 3) {
        eprintln!("skipped: needs OpenSSL 3 or newer");
        return;
    }
    let s = system("script");
    let k = s.released();
    // the key's bytes behind the fixed start of an Ed25519 key in PKCS#8
    let der: Vec<u8> = [0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20].into_iter().chain(release_key().to_bytes()).collect();
    let (key, spec, out) = (s.d.join("key.pem"), s.d.join("spec.json"), s.d.join("release"));
    fs::write(&key, format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", base64::engine::general_purpose::STANDARD.encode(der))).unwrap();
    fs::write(&spec, serde_json::to_vec(&json!([{"kext": k, "match": {"pci": [{"vendor": "10ec", "device": "8125"}]},
        "level": "approved", "title": "My Network", "version": "1.0", "about": "Wired.", "macos": ["26C62"]}])).unwrap()).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/release/drivers-update.sh");
    let made = Command::new("bash").arg(script).arg("1.0.0").arg(&out).arg(&key).arg(&spec).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    let list = br#"{"format":1,"kind":"revoked","serial":1,"revoked":{"system":[],"app":[],"drivers":[]}}"#.to_vec();
    let mut files: Vec<(String, Vec<u8>)> = ["manifest.json", "manifest.json.sig", "Mine.kext.tar"].map(|n| (n.into(), fs::read(out.join(n)).unwrap())).into();
    files.push(("revoked.json.sig".into(), signed(&list, &release_key())));
    files.push(("revoked.json".into(), list));
    let c = s.listed(&files);
    assert!(c["ok"] == true && c["refused"].is_null() && c["maker"]["anathema"] == true, "{c}");
    let t = line(s.e.try_it(&ADMIN, c["sha256"].as_str().unwrap(), &pw(), &mut |_| {}));
    assert_eq!(t["state"]["drivers"][0]["maker"]["anathema"], true, "{t}");
    assert_eq!(s.restart(false), Some(added::Kind::Trial));
}

// ---------------------------------------------------- a start that never got to a desktop

#[derive(Clone, Copy, PartialEq)]
enum Went {
    /// somebody logged in, or it was shut down in order
    Good,
    /// it hung after the service had begun, and the power button ended it
    Black,
    /// it hung in the kernel
    Hung,
    /// shut down in order before the service had looked at it
    Untold,
}

/// A start as main.rs of the loader makes it, and what the service does in it. What was left out, for people.
fn start(s: &Sys, went: Went) -> Vec<&'static str> {
    start_after(s, None, went)
}

/// The panic of a driver of ours in the start before, as the kernel leaves it.
fn panic_in(n: usize, kext: &str) -> String {
    format!("panic(cpu 1 caller 0x{n:x}): test\n      Kernel Extensions in backtrace:\n         net.summyt.anathema.{kext}(1.0)[X]@0x1->0x2\n\nSystem uptime in nanoseconds: 9000000000\n")
}

fn start_after(s: &Sys, panic: Option<&str>, went: Went) -> Vec<&'static str> {
    s.power.store(i64::MAX, SeqCst);
    let (mut esp, mut log) = (LoaderEsp(s.img()), String::new());
    let how = if added::trial_waits(&mut esp) { panicloop::Start::Counted } else { panicloop::Start::Usual };
    let out = panicloop::check(&mut esp, panic, how, &mut log);
    let a = if out.without_added() { None } else { added::choose(&mut esp, |x| matches!(tc::embedded(x), Ok(Some(_))), &mut log) };
    s.e.world.session.fetch_add(1, SeqCst);
    *s.e.world.args.lock().unwrap() = added::with_arg("-v", a.as_ref());
    let names = Boot(&s.e.world.esp).starts().unwrap().map_or(vec![], |r| r.left_out());
    if went == Went::Untold {
        s.e.close_start(false).unwrap();
    } else if went != Went::Hung {
        s.e.new_start().unwrap();
        s.e.end(false);
    }
    if went == Went::Good {
        s.e.close_start(false).unwrap();
        s.e.good_start().unwrap();
        drop(s.e.stop());
    }
    names
}

fn with_a_kept_driver(tag: &str) -> Sys {
    let s = system(tag);
    assert_eq!(s.try_it(&s.mine("1.0"))["ok"], true);
    s.restart(false);
    assert_eq!(line(s.e.keep(&ADMIN, "my driver", &pw(), &mut |_| {}))["ok"], true);
    s
}

#[test]
fn one_bad_start_is_one_without_the_drivers_and_a_second_one_ends_it() {
    for bad in [Went::Hung, Went::Black] {
        let s = with_a_kept_driver(if bad == Went::Hung { "safe-hung" } else { "safe-black" });
        // the first start of this version: nobody has ever closed one, so an open one means nothing
        assert!(start(&s, bad).is_empty() && start(&s, Went::Good).is_empty() && start(&s, Went::Good).is_empty());
        assert_eq!((s.states(), s.state()["left_out"].clone()), (vec!["1.0 kept true".to_string()], Value::Null));

        assert!(start(&s, bad).is_empty());
        assert!(!start(&s, Went::Good).is_empty());
        let st = s.state();
        let l = &st["left_out"];
        assert!(l["why"] == "once" && l["added"] == json!(["My Driver"]) && l["new"] == true, "{l}");
        // only sat out: not joined again, not switched off, and nobody has to do anything
        assert_eq!(s.states(), ["1.0 kept false"]);
        assert!(s.e.world.window.load(SeqCst));
        let (_, text, _) = words::window(&st).unwrap();
        assert!(text.contains("My Driver") && text.contains("the next restart uses them again"), "{text}");

        // they come back, and the second bad start with them is the last one
        assert!(start(&s, bad).is_empty());
        for n in 0..4 {
            assert!(!start(&s, Went::Good).is_empty());
            let l = s.state()["left_out"].clone();
            assert!(l["why"] == "stay" && l["new"] == (n == 0), "{n}: {l}");
            // said once at the login, and always there to be read
            assert_eq!(words::window(&s.state()).is_some_and(|w| w.0 == "Some drivers are off"), n == 0);
        }
        assert_eq!(line(s.e.use_all(&Peer { uid: 502, admin: false, sandboxed: false }))["code"], "not-admin");
        let r = line(s.e.use_all(&ADMIN));
        assert!(r["state"]["left_out"]["back"] == true && r["state"]["restart_needed"] == true, "{r}");
        for _ in 0..2 {
            assert!(start(&s, Went::Good).is_empty() && s.state()["left_out"].is_null());
        }
        assert_eq!(line(s.e.use_all(&ADMIN))["code"], "all-in-use");
    }
}

/// Two panics in a row in the same driver: only that one stays out, it is said once, and turning it on counts from none.
#[test]
fn a_driver_that_panics_twice_stays_off_until_it_is_turned_on() {
    let s = system("safe-panics");
    start(&s, Went::Good);
    assert!(start(&s, Went::Good).is_empty());
    for round in 0..2usize {
        let text = |n: usize| panic_in(10 * round + n, "hda");
        assert!(start(&s, Went::Hung).is_empty());
        assert!(start_after(&s, Some(&text(1)), Went::Hung).is_empty());
        for n in 0..3 {
            let last = (n == 0).then(|| text(2));
            assert_eq!(start_after(&s, last.as_deref(), Went::Good), ["sound"]);
            let st = s.state();
            assert!(st["left_out"]["why"] == "twice" && st["left_out"]["off"] == json!(["sound"]) && st["left_out"]["new"] == (n == 0), "{st}");
            assert_eq!(st["left_out"]["added"], json!([]));
            let said = words::left_out(&st["left_out"]).unwrap().1;
            assert!(said.contains("the drivers for sound are the likely cause") && said.contains("anathema-driver use-all") && !said.contains("uses them again"), "{said}");
            assert_eq!(words::window(&st).is_some(), n == 0);
        }
        assert_eq!(line(s.e.use_all(&ADMIN))["state"]["left_out"]["back"], true);
        assert!(start(&s, Went::Good).is_empty() && s.state()["left_out"].is_null());
        // one failed start is the first one again
        assert!(start(&s, Went::Hung).is_empty());
        assert!(start_after(&s, Some(&text(3)), Went::Good).is_empty());
        assert!(start(&s, Went::Good).is_empty());
    }
}

/// The devices and the installed collection take long to read right after a login. The PC may be off again by then.
#[test]
fn what_was_left_out_is_said_before_the_long_look() {
    let s = with_a_kept_driver("safe-early");
    for w in [Went::Good, Went::Good, Went::Hung] {
        start(&s, w);
    }
    let ready = s.state()["ready"].clone();
    s.e.world.window.store(false, SeqCst);
    s.e.world.stuck.store(true, SeqCst);
    std::thread::scope(|t| {
        let going = t.spawn(|| start(&s, Went::Good));
        while !s.e.world.asking.load(SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // the file, as the companion app reads it: the engine itself would ask which drivers run and get no answer either
        let (st, window) = (fs::read(s.d.join("Drivers/state.json")), s.e.world.window.load(SeqCst));
        s.e.world.stuck.store(false, SeqCst);
        let st: Value = serde_json::from_slice(&st.unwrap()).unwrap();
        assert!(!going.join().unwrap().is_empty());
        assert!(st["left_out"]["why"] == "once" && st["left_out"]["added"] == json!(["My Driver"]) && window, "{st}");
        assert_eq!((&st["session"], &st["ready"]), (&s.state()["session"], &ready));
    });
}

/// A start without the drivers that ended before the service had looked at it: the next one says it, once.
#[test]
fn a_start_without_drivers_that_told_nobody_is_said_afterwards() {
    let s = with_a_kept_driver("safe-untold");
    for w in [Went::Good, Went::Good, Went::Hung] {
        start(&s, w);
    }
    assert!(!start(&s, Went::Untold).is_empty());
    assert!(start(&s, Went::Good).is_empty());
    let (head, text, wrong) = words::window(&s.state()).unwrap();
    assert!(head == "All drivers are in use again" && text.contains("lost its power") && !wrong, "{head} {text}");
    assert_eq!((line(s.e.use_all(&ADMIN))["code"].clone(), s.state()["restart_needed"].clone()), (json!("all-in-use"), json!(false)));
    assert!(start(&s, Went::Good).is_empty() && s.state()["left_out"].is_null());
    // told in time: not a second time
    start(&s, Went::Hung);
    assert!(!start(&s, Went::Good).is_empty() && s.state()["left_out"]["why"] == "once");
    assert!(start(&s, Went::Good).is_empty() && s.state()["left_out"].is_null());
}

/// Somebody has the EFI partition mounted from the login on, at every start: the drivers stay in use. A start that hung
/// still counts as one.
#[test]
fn a_good_start_with_the_boot_partition_mounted_counts() {
    let s = with_a_kept_driver("safe-mount-rw");
    start(&s, Went::Good);
    start(&s, Went::Good);
    mount(s.img(), Some("rw"));
    for n in 0..4 {
        assert!(start(&s, Went::Good).is_empty(), "start {n} was without the drivers");
        assert_eq!((s.states(), s.state()["left_out"].clone(), s.state()["untold"].clone()), (vec!["1.0 kept true".to_string()], Value::Null, Value::Null));
        assert!(s.e.boot_is_closed().unwrap());
    }
    for bad in [Went::Hung, Went::Black] {
        assert!(start(&s, bad).is_empty());
        assert!(!start(&s, Went::Good).is_empty(), "a start that hung was taken for a good one");
        assert!(s.state()["left_out"]["why"] == "once" && s.state()["left_out"]["untold"].is_null());
        assert!(start(&s, Went::Good).is_empty());
        assert!(start(&s, Went::Good).is_empty());
    }
}

/// Mounted from the first start on: there is no record yet, so the loader counts nothing and nobody is warned.
#[test]
fn mounted_before_there_is_a_record() {
    let s = system("safe-mount-first");
    mount(s.img(), Some("rw"));
    for _ in 0..3 {
        assert!(start(&s, Went::Black).is_empty());
        assert_eq!(s.e.close_start(false).unwrap_err().0, "no-starts-noted-yet");
        assert!(s.state()["untold"].is_null());
    }
    mount(s.img(), None);
    for _ in 0..3 {
        assert!(start(&s, Went::Good).is_empty());
    }
    assert!(s.e.boot_is_closed().unwrap());
}

/// Mounted where nothing can be written: the drivers can't be kept in use, but nobody is left to guess why.
#[test]
fn a_good_start_that_could_not_be_noted_is_said() {
    let s = with_a_kept_driver("safe-mount-ro");
    start(&s, Went::Good);
    start(&s, Went::Good);
    // the service had begun, nobody could close it yet
    assert!(start(&s, Went::Black).is_empty());
    let open = fs::read(s.img()).unwrap();
    mount(s.img(), Some("ro"));
    for _ in 0..2 {
        assert_eq!(s.e.close_start(false).unwrap_err().0, "boot-partition-read-only");
    }
    assert!(fs::read(s.img()).unwrap() == open, "written to");
    let listed: Value = serde_json::from_slice(&fs::read(s.d.join("Drivers/state.json")).unwrap()).unwrap();
    assert!(listed["untold"] == "boot-partition-read-only" && s.state()["untold"] == "boot-partition-read-only", "{listed}");
    assert!(words::untold("boot-partition-read-only").contains("Eject the drive called EFI"));

    // the next one is without them and says that the last one was fine
    mount(s.img(), None);
    assert!(!start(&s, Went::Good).is_empty());
    let st = s.state();
    assert!(st["left_out"]["why"] == "once" && st["left_out"]["untold"] == "boot-partition-read-only" && st["untold"].is_null(), "{st}");
    let (_, text, _) = words::window(&st).unwrap();
    assert!(text.contains("got as far as the desktop") && text.contains("My Driver") && text.contains("next restart uses them again"), "{text}");
    assert!(start(&s, Went::Good).is_empty() && s.state()["left_out"].is_null());
    // a start that really hung is not excused by the one before
    assert!(start(&s, Went::Good).is_empty() && start(&s, Went::Hung).is_empty() && !start(&s, Went::Good).is_empty());
    assert!(s.state()["left_out"]["untold"].is_null());
}

#[test]
fn a_start_that_is_closed_writes_nothing_more() {
    let s = system("safe-quiet");
    start(&s, Went::Good);
    assert_eq!(s.e.boot_is_closed().unwrap(), true);
    let before = fs::read(s.img()).unwrap();
    s.power.store(0, SeqCst);
    assert_eq!(s.e.close_start(true).unwrap(), false);
    assert!(fs::read(s.img()).unwrap() == before);
}

/// The power goes after any write of the service. The next start may only be a usual one or one without the drivers, the
/// one after a good one has them all, and the service can still write.
#[test]
fn a_power_cut_while_a_start_is_closed_or_the_drivers_are_turned_on() {
    let s = with_a_kept_driver("safe-cut");
    let img = s.img().to_path_buf();
    let save = |name: &str| fs::copy(&img, s.d.join(name)).unwrap();
    let mut cuts = 0;
    let first = |s: &Sys| { s.e.new_start().unwrap(); };
    for (what, bad) in [("the first close", 0), ("a close", 1), ("use-all", 3)] {
        first(&s);
        if bad > 0 {
            start(&s, Went::Good);
            start(&s, Went::Hung);
        }
        if bad == 3 {
            start(&s, Went::Good);
            start(&s, Went::Hung);
            assert!(!start(&s, Went::Good).is_empty() && s.state()["left_out"]["why"] == "stay");
        }
        save("esp.saved");
        let step = |s: &Sys| if bad == 3 { s.e.use_all(&ADMIN).is_ok() } else { s.e.close_start(true).is_ok() };
        s.power.store(i64::MAX, SeqCst);
        assert!(step(&s), "{what}");
        let all = i64::MAX - s.power.load(SeqCst);
        assert!(all > 0, "{what} wrote nothing");
        for n in 0..all {
            fs::copy(s.d.join("esp.saved"), &img).unwrap();
            s.power.store(n, SeqCst);
            let _ = step(&s);
            s.power.store(i64::MAX, SeqCst);
            assert!(matches!(tc::embedded(&Boot(&s.e.world.esp).read(USUAL).unwrap().unwrap()), Ok(Some(_))), "{what}, {n}");
            let at_once = start(&s, Went::Good);
            assert!(bad != 0 || at_once.is_empty(), "{what}, cut after {n} of {all}: {at_once:?}");
            assert!(s.e.boot_is_closed().unwrap(), "{what}, cut after {n} of {all}");
            if bad != 3 {
                assert!(start(&s, Went::Good).is_empty(), "{what}, cut after {n} of {all}");
            }
            cuts += 1;
        }
        fs::copy(s.d.join("esp.saved"), &img).unwrap();
    }
    assert!(cuts >= 3, "{cuts}");
}

/// The loader left the new drivers out: the list says so for those this PC has hardware for, and the button sets up one
/// more start, once.
#[test]
fn a_left_out_driver_gets_one_more_start() {
    let s = system("again");
    let (all, less) = collections(&s.d, "1.2", &[NEW_KEXT, ("AnathemaElsewhere", "net.summyt.anathema.elsewhere")]);
    let names = |st: &Value| st["turned_off"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let retry = |p: &Peer, proof: &Proof| line(s.e.retry(p, proof, &mut |_| {}));
    let esp = |f: &str| Boot(&s.e.world.esp).read(f).unwrap();

    // never left out: no button, and asking does nothing
    put_file(s.img(), USUAL, &all);
    s.restart(false);
    assert!(names(&s.state()).is_empty(), "{}", s.state());
    assert_eq!(retry(&ADMIN, &pw())["code"], "nothing-left-out");

    put_file(s.img(), USUAL, &less);
    s.restart(false);
    let st = s.state();
    assert_eq!((names(&st), st["retry_waits"].clone(), st["restart_needed"].clone()), (vec!["AnathemaNew".to_string()], json!(false), json!(false)), "{st}");

    // a driver of somebody else's on trial comes first
    s.try_it(&s.mine("1.0"));
    assert_eq!(retry(&ADMIN, &pw())["code"], "trial-running");
    s.restart(false);
    assert_eq!(retry(&ADMIN, &pw())["code"], "trial-running");
    s.restart(false);
    assert!(esp("anathema/update-pending").is_none());

    // nobody gets past the checks, and nothing is written
    let before = fs::read(s.img()).unwrap();
    let asked = s.e.world.asked.load(SeqCst);
    assert_eq!(retry(&Peer { uid: 502, admin: false, sandboxed: false }, &pw())["code"], "not-admin");
    assert_eq!(s.e.world.asked.load(SeqCst), asked);
    assert_eq!(retry(&ADMIN, &Proof::None)["code"], "password");
    assert!(fs::read(s.img()).unwrap() == before);

    // drivers that stay out after two panics come back with it: one of them may be what is tried
    let starts = |s: &Sys| Boot(&s.e.world.esp).starts().unwrap().unwrap();
    start(&s, Went::Good);
    start(&s, Went::Hung);
    start_after(&s, Some(&panic_in(1, "hda")), Went::Hung);
    assert_eq!(start_after(&s, Some(&panic_in(2, "hda")), Went::Good), ["sound"]);
    assert_eq!(starts(&s).stay_off(), ["sound"]);
    // a try that can't be set up changes nothing about them
    put_file(s.img(), "anathema/update-rolled-back", b"x");
    assert_eq!(retry(&ADMIN, &pw())["code"], "no-boot-partition");
    assert_eq!(starts(&s).stay_off(), ["sound"]);
    drop_file(s.img(), "anathema/update-rolled-back");

    let r = retry(&ADMIN, &pw());
    assert!(starts(&s).stay_off().is_empty() && r["state"]["left_out"]["back"] == true, "{r}");
    assert!(r["ok"] == true && r["state"]["retry_waits"] == true && r["state"]["restart_needed"] == true, "{r}");
    assert!(names(&r["state"]).is_empty());
    assert_eq!(esp(USUAL).unwrap(), all);
    assert_eq!(esp("anathema/xkc.bin.prev").unwrap(), less);
    let pending = String::from_utf8(esp("anathema/update-pending").unwrap()).unwrap();
    assert!(pending.contains("\ntries=2\n") && pending.contains("\nnew-drivers=AnathemaNew (second try)\n"), "{pending}");
    // a second press
    assert_eq!(retry(&ADMIN, &pw())["code"], "update-waiting");
    assert_eq!(esp("anathema/xkc.bin.prev").unwrap(), less);
    // and adding a driver waits too
    assert_eq!(s.try_it(&s.mine("2.0"))["code"], "update-waiting");
    // the start on trial has them all, and one failed start after it is the first one
    let (mut esp, mut log) = (LoaderEsp(s.img()), String::new());
    assert!(!panicloop::check(&mut esp, None, panicloop::Start::Counted, &mut log).any());
    drop_file(s.img(), "anathema/update-pending");
    assert!(start_after(&s, Some(&panic_in(3, "hda")), Went::Hung).is_empty());
    assert!(start_after(&s, Some(&panic_in(4, "hda")), Went::Good).is_empty());
    assert!(start(&s, Went::Good).is_empty());
}

/// Two bad starts were made, the drivers stay out, and "use all" is asked for while something is wrong. An error means that
/// the boot partition is as it was, and an answer that it is changed.
#[test]
fn turning_the_drivers_on_is_done_or_not_done() {
    let s = with_a_kept_driver("safe-whole");
    for w in [Went::Good, Went::Good, Went::Hung, Went::Good, Went::Hung, Went::Good] {
        start(&s, w);
    }
    assert_eq!(s.state()["left_out"]["why"], "stay");
    let (dir, files) = (s.d.join("Drivers"), ["store.json", "state.json"]);
    let memory = files.map(|f| fs::read(dir.join(f)).unwrap());
    fs::copy(s.img(), s.d.join("esp.saved")).unwrap();
    let old = || {
        fs::copy(s.d.join("esp.saved"), s.img()).unwrap();
        files.iter().zip(&memory).for_each(|(f, b)| fs::write(dir.join(f), b).unwrap());
    };
    let record = || Boot(&s.e.world.esp).read(panicloop::RECORD).unwrap().unwrap();
    let before = record();
    s.power.store(i64::MAX, SeqCst);
    assert_eq!(line(s.e.use_all(&ADMIN))["ok"], true);
    let (writes, after) = (i64::MAX - s.power.load(SeqCst), record());
    assert!(writes > 0 && before != after && Boot(&s.e.world.esp).starts().unwrap().unwrap().left_out().is_empty());

    // no room on macOS's drive for one of the files, or the boot partition takes no more than so many writes
    let no_room = [".store.next.tmp", ".store.json.tmp", ".state.json.tmp"].map(|f| (f, i64::MAX));
    let (mut done, mut not_done) = (0, 0);
    for (full, writes) in no_room.into_iter().chain((0..writes).map(|n| ("", n))) {
        old();
        if !full.is_empty() {
            fs::create_dir(dir.join(full)).unwrap();
        }
        s.power.store(writes, SeqCst);
        let r = line(s.e.use_all(&ADMIN));
        s.power.store(i64::MAX, SeqCst);
        if !full.is_empty() {
            fs::remove_dir(dir.join(full)).unwrap();
        }
        let what = format!("{full} {writes}: {r}");
        assert!(!dir.join("store.next").exists(), "{what}");
        if r["ok"] == true {
            assert!(record() == after && r["state"]["left_out"]["back"] == true, "an answer, but not done: {what}");
            assert!(start(&s, Went::Good).is_empty() && s.state()["left_out"].is_null(), "{what}");
            done += 1;
        } else {
            assert!(record() == before, "an error, but done: {what}");
            let l = s.state()["left_out"].clone();
            assert!(l["why"] == "stay" && l["back"] != true, "{what}: {l}");
            // and it can be asked for again
            assert_eq!(line(s.e.use_all(&ADMIN))["ok"], true, "{what}");
            not_done += 1;
        }
    }
    assert!(done > 0 && not_done > 0, "{done} {not_done}");
}

/// The power goes between two steps of "use all". The next start goes by the boot partition alone, and says what is true.
#[test]
fn a_power_cut_between_the_steps_of_turning_the_drivers_on() {
    let s = with_a_kept_driver("safe-steps");
    for w in [Went::Good, Went::Good, Went::Hung, Went::Good, Went::Hung, Went::Good] {
        start(&s, w);
    }
    let dir = s.d.join("Drivers");
    let took = |to: &str| {
        fs::copy(s.img(), s.d.join(format!("esp.{to}"))).unwrap();
        ["store.json", "state.json"].map(|f| fs::read(dir.join(f)).unwrap())
    };
    let old = took("old");
    assert_eq!(line(s.e.use_all(&ADMIN))["ok"], true);
    let new = took("new");
    // the boot partition, the service's memory, the list, and whether the prepared memory is still there
    for (esp, store, state, next) in [
        ("old", &old, &old, true), ("new", &old, &old, true), ("new", &old, &old, false), ("new", &new, &old, false), ("new", &new, &new, false),
    ] {
        fs::copy(s.d.join(format!("esp.{esp}")), s.img()).unwrap();
        fs::write(dir.join("store.json"), &store[0]).unwrap();
        fs::write(dir.join("state.json"), &state[1]).unwrap();
        if next {
            fs::write(dir.join("store.next"), &new[0]).unwrap();
        }
        let (out, l) = (start(&s, Went::Good), s.state()["left_out"].clone());
        if esp == "old" {
            assert!(!out.is_empty() && l["why"] == "stay" && l["back"] != true, "{out:?} {l}");
        } else {
            assert!(out.is_empty() && l.is_null(), "{out:?} {l}");
        }
        assert_eq!(s.states(), ["1.0 kept true"], "{esp} {next}");
    }
}

/// Turning on doesn't bring an added driver back that broke the start: it is looked at again and added by a person.
#[test]
fn a_driver_that_is_off_is_checked_again_from_what_was_added() {
    let s = system("again");
    s.try_it(&s.mine("1.0"));
    s.restart(false);
    s.e.keep(&ADMIN, "org.example.mine", &pw(), &mut |_| {}).unwrap();
    assert_eq!(line(s.e.check_again(&ADMIN, "org.example.mine"))["code"], "unknown-driver");
    s.restart(true);
    s.restart(true);
    s.restart(false);
    assert_eq!(s.states(), ["1.0 off-bad-starts false"]);
    let user = Peer { uid: 502, admin: false, sandboxed: false };
    assert_eq!(line(s.e.check_again(&user, "org.example.mine"))["code"], "not-admin");
    let c = line(s.e.check_again(&ADMIN, "org.example.mine"));
    assert!(c["ok"] == true && c["refused"].is_null() && c["drivers"][0]["name"] == "My Driver", "{c}");
    // nothing came back by looking
    assert_eq!(s.states(), ["1.0 off-bad-starts false"]);
    let t = line(s.e.try_it(&ADMIN, c["sha256"].as_str().unwrap(), &pw(), &mut |_| {}));
    assert!(t["ok"] == true && t["state"]["restart_needed"] == true && t["state"]["notice"].is_null(), "{t}");
    assert_eq!(s.states(), ["1.0 waiting-for-restart false"]);
}
