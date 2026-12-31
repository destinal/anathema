//! The running PC: who asks, the password, the devices, launchd.

use crate::cli::SOCKET;
use crate::engine::{private, Device, Engine, Peer, Proof, World};
use crate::files::{Files, No};
use crate::listed::{Hardware, Pci};
use crate::reached::{self, Watch};
use crate::{login, serve, words};
use anathema_kc::drvcov::{catalog::Personality, inventory::{PciDev, UsbDev}, matching};
use anathema_update::esp::{Discovering, EspOpener};
use anathema_update::mac::{chosen_boot_uuid, MacDisks};
use anathema_update::trial;
use anathema_update::updater::sysctl_text;
use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::runloop::{kCFRunLoopDefaultMode, CFRunLoop, CFRunLoopSource};
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::url::CFURL;
use serde_json::Value;
use std::any::Any;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DIR: &str = "/Library/Anathema/Drivers";
const AGENT: &str = "/Library/LaunchAgents/net.summyt.anathema.drivers.plist";
const RIGHT: &CStr = c"net.summyt.anathema.driver.change";
/// The update helper holds it as long as it runs (anathema-update, main.rs).
const BOOT_LOCK: &str = "/Library/Anathema/boot-partition.lock";
const ADMIN: u32 = 80;

// ---------------------------------------------------------------- the password

#[repr(C)]
struct Item {
    name: *const c_char,
    len: usize,
    value: *mut c_void,
    flags: u32,
}
#[repr(C)]
struct Items {
    count: u32,
    items: *mut Item,
}
type AuthRef = *const c_void;
const INTERACTION: u32 = 1;
const EXTEND: u32 = 2;
const DESTROY: u32 = 8;

#[link(name = "Security", kind = "framework")]
extern "C" {
    fn AuthorizationCreate(rights: *const Items, env: *const Items, flags: u32, out: *mut AuthRef) -> i32;
    fn AuthorizationFree(a: AuthRef, flags: u32) -> i32;
    fn AuthorizationCopyRights(a: AuthRef, rights: *const Items, env: *const Items, flags: u32, out: *mut *mut Items) -> i32;
    fn AuthorizationCreateFromExternalForm(form: *const [u8; 32], out: *mut AuthRef) -> i32;
    fn AuthorizationRightSet(a: AuthRef, name: *const c_char, rule: *const c_void, prompt: CFStringRef, bundle: *const c_void, table: CFStringRef) -> i32;
}

struct Auth(AuthRef);
impl Drop for Auth {
    fn drop(&mut self) {
        // SAFETY: made by one of the two create functions, freed once
        unsafe { AuthorizationFree(self.0, DESTROY) };
    }
}

fn own_auth() -> Result<Auth, i32> {
    let mut a = std::ptr::null();
    // SAFETY: no rights and no environment are allowed here
    match unsafe { AuthorizationCreate(std::ptr::null(), std::ptr::null(), 0, &mut a) } {
        0 => Ok(Auth(a)),
        e => Err(e),
    }
}

fn copy_right(a: &Auth, env: &mut [(&CStr, Vec<u8>)], flags: u32) -> i32 {
    let mut right = Item { name: RIGHT.as_ptr(), len: 0, value: std::ptr::null_mut(), flags: 0 };
    let rights = Items { count: 1, items: &mut right };
    let mut list: Vec<Item> = env.iter_mut().map(|(n, v)| Item { name: n.as_ptr(), len: v.len(), value: v.as_mut_ptr().cast(), flags: 0 }).collect();
    let envs = Items { count: list.len() as u32, items: list.as_mut_ptr() };
    // SAFETY: every pointer lives until the call is over; no result is asked for
    unsafe { AuthorizationCopyRights(a.0, &rights, &envs, flags | EXTEND, std::ptr::null_mut()) }
}

/// The right asks for an administrator every time: nothing is remembered, nothing shared with other programs, and being
/// root is not enough. Set at every start of the service, so a changed rule doesn't last.
fn set_right() -> Result<(), i32> {
    let a = own_auth()?;
    let t = CFBoolean::true_value().as_CFType();
    let f = CFBoolean::false_value().as_CFType();
    let s = |s: &'static str| CFString::from_static_string(s);
    let rule = CFDictionary::from_CFType_pairs(&[
        (s("class"), s("user").as_CFType()),
        (s("group"), s("admin").as_CFType()),
        (s("timeout"), CFNumber::from(0i32).as_CFType()),
        (s("shared"), f.clone()),
        (s("allow-root"), f),
        (s("authenticate-user"), t),
        (s("tries"), CFNumber::from(3i32).as_CFType()),
        (s("comment"), s("Anathema: adding, keeping or removing a driver").as_CFType()),
    ]);
    // SAFETY: a dictionary of property list types and a NUL terminated name
    match unsafe { AuthorizationRightSet(a.0, RIGHT.as_ptr(), rule.as_concrete_TypeRef().cast(), std::ptr::null(), std::ptr::null(), std::ptr::null()) } {
        0 => Ok(()),
        e => Err(e),
    }
}

fn account(name: &str) -> Option<(u32, u32)> {
    let n = CString::new(name).ok()?;
    // SAFETY: the record is read before any other call
    unsafe { libc::getpwnam(n.as_ptr()).as_ref().map(|p| (p.pw_uid, p.pw_gid)) }
}

fn of_uid(uid: u32) -> Option<(String, u32)> {
    // SAFETY: as above
    unsafe { libc::getpwuid(uid).as_ref().map(|p| (CStr::from_ptr(p.pw_name).to_string_lossy().into_owned(), p.pw_gid)) }
}

fn is_admin(name: &str, gid: u32) -> bool {
    let Ok(n) = CString::new(name) else { return false };
    let mut groups = [0 as c_int; 256];
    let mut len = groups.len() as c_int;
    // SAFETY: a name, and room for as many groups as `len` says
    unsafe { libc::getgrouplist(n.as_ptr(), gid as c_int, groups.as_mut_ptr(), &mut len) };
    groups[..len.clamp(0, 256) as usize].contains(&(ADMIN as c_int))
}

fn password(peer: &Peer, proof: &Proof, why: &str) -> Result<(), &'static str> {
    match proof {
        Proof::None => Err("password"),
        Proof::Password { user, password } => {
            let (uid, gid) = account(user).ok_or("password")?;
            // nobody tries out other people's passwords through a root program
            if peer.uid != 0 && uid != peer.uid {
                return Err("password");
            }
            if !is_admin(user, gid) {
                return Err("not-admin");
            }
            let a = own_auth().map_err(|_| "password")?;
            let mut env = [(c"username", user.clone().into_bytes()), (c"password", password.clone().into_bytes())];
            let r = copy_right(&a, &mut env, 0);
            env[1].1.fill(0);
            if r == 0 { Ok(()) } else {
                // every guess costs time, the service has one place for them
                std::thread::sleep(Duration::from_secs(2));
                Err("password")
            }
        }
        Proof::Form(form) => {
            let form: &[u8; 32] = form.as_slice().try_into().map_err(|_| "password")?;
            let mut a = std::ptr::null();
            // SAFETY: 32 bytes, as the function wants
            if unsafe { AuthorizationCreateFromExternalForm(form, &mut a) } != 0 {
                return Err("password");
            }
            let a = Auth(a);
            // it already holds the right: somebody asked for it with another text, or nobody saw one
            if copy_right(&a, &mut [], 0) == 0 {
                return Err("password");
            }
            match copy_right(&a, &mut [(c"prompt", format!("{why}\n\n").into_bytes())], INTERACTION) {
                0 => Ok(()),
                -60006 => Err("cancelled"),
                _ => Err("password"),
            }
        }
    }
}

// ----------------------------------------------------------------- the devices

fn ioreg(args: &[&str]) -> Option<String> {
    let o = Command::new("/usr/sbin/ioreg").args(["-l", "-w0"]).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// `"key" = value` lines of each object of a class.
fn objects(text: &str) -> Vec<Vec<(&str, &str)>> {
    let mut all = Vec::new();
    for l in text.lines() {
        let l = l.trim_start_matches([' ', '|']);
        if l.starts_with("+-o ") {
            all.push(Vec::new());
        } else if let (Some(o), Some((k, v))) = (all.last_mut(), l.split_once(" = ")) {
            o.push((k.trim_matches('"'), v));
        }
    }
    all
}

/// `<ec100000>`, bytes in the order of the memory, or a plain number.
fn number(v: &str) -> Option<u32> {
    match v.strip_prefix('<') {
        Some(h) => {
            let h = h.strip_suffix('>')?;
            let b: Option<Vec<u8>> = (0..h.len() / 2).map(|i| u8::from_str_radix(h.get(2 * i..2 * i + 2)?, 16).ok()).collect();
            Some(b?.iter().take(4).rev().fold(0, |n, b| n << 8 | *b as u32))
        }
        None => v.parse().ok(),
    }
}

/// One property of an object as a number.
fn prop(o: &[(&str, &str)], k: &str) -> Option<u32> {
    o.iter().find(|(n, _)| *n == k).and_then(|(_, v)| number(v))
}

fn pci_devices(text: &str) -> Vec<PciDev> {
    let one = |o: Vec<(&str, &str)>| {
        let get = |k: &str| prop(&o, k);
        Some(PciDev {
            vendor: get("vendor-id")? as u16, device: get("device-id")? as u16, class: get("class-code")?, prog_if_known: true, revision: get("revision-id").unwrap_or(0) as u8,
            subsystem: get("subsystem-vendor-id").zip(get("subsystem-id")).map(|(v, d)| (v as u16, d as u16)), ..Default::default()
        })
    };
    objects(text).into_iter().filter_map(one).collect()
}

fn usb_devices(text: &str) -> Vec<UsbDev> {
    let one = |o: Vec<(&str, &str)>| {
        let get = |k: &str| prop(&o, k);
        Some(UsbDev {
            vendor: get("idVendor")? as u16, product: get("idProduct")? as u16, bcd_device: get("bcdDevice").map(|b| b as u16), class: get("bDeviceClass").unwrap_or(0) as u8,
            subclass: get("bDeviceSubClass").unwrap_or(0) as u8, protocol: get("bDeviceProtocol").unwrap_or(0) as u8, ..Default::default()
        })
    };
    objects(text).into_iter().filter_map(one).collect()
}

/// The ids of the parts of the board: `<"PNP0C50">`, and the same with more names behind it.
fn acpi_names(text: &str) -> Vec<String> {
    let named = objects(text).into_iter().flatten().filter(|(k, _)| *k == "name" || *k == "compatible");
    named.flat_map(|(_, v)| v.split('"').skip(1).step_by(2).map(str::to_string).collect::<Vec<_>>()).collect()
}

fn hardware() -> Hardware {
    let ask = |class| ioreg(&["-r", "-d", "1", "-c", class]).unwrap_or_default();
    let features = [c"machdep.cpu.features", c"machdep.cpu.leaf7_features", c"machdep.cpu.extfeatures"];
    Hardware {
        pci: pci_devices(&ask("IOPCIDevice")).into_iter().map(|d| Pci { vendor: d.vendor, device: d.device, subsystem: d.subsystem }).collect(),
        usb: usb_devices(&ask("IOUSBHostDevice")).into_iter().map(|d| (d.vendor, d.product)).collect(),
        acpi: acpi_names(&ask("IOACPIPlatformDevice")),
        cpu_vendor: sysctl_text(c"machdep.cpu.vendor"),
        cpu_features: features.iter().flat_map(|n| sysctl_text(n).split_whitespace().map(str::to_lowercase).collect::<Vec<_>>()).collect(),
    }
}

fn device(kext: &Path, ours: &[(String, PathBuf)]) -> Device {
    let ps = anathema_kc::add::personalities(kext);
    let yes = |name: String, same: &dyn Fn(&Personality) -> bool| Device {
        fits: "yes", name: Some(name), shared: ours.iter().filter(|(_, p)| anathema_kc::add::personalities(p).iter().any(same)).map(|(id, _)| id.clone()).collect(),
    };
    let ask = |class| ioreg(&["-r", "-d", "1", "-c", class]);
    let (Some(pci), Some(usb)) = (ask("IOPCIDevice"), ask("IOUSBHostDevice")) else { return Device { fits: "unknown", ..Default::default() } };
    for d in pci_devices(&pci) {
        let same = |p: &Personality| matching::match_pci(0, p, &d).is_some();
        if ps.iter().any(same) {
            return yes(format!("PCI {:04x}:{:04x}", d.vendor, d.device), &same);
        }
    }
    for d in usb_devices(&usb) {
        let same = |p: &Personality| matching::match_usb(0, p, &d, None).is_some();
        if ps.iter().any(same) {
            return yes(format!("USB {:04x}:{:04x}", d.vendor, d.product), &same);
        }
    }
    // anything else (parts of the board, interfaces of a USB device) can't be told from here
    let sure = !ps.is_empty() && ps.iter().all(|p| p.provider == "IOPCIDevice" || p.provider == "IOUSBHostDevice");
    Device { fits: if sure { "no" } else { "unknown" }, ..Default::default() }
}

fn in_use() -> Option<Vec<String>> {
    let mut all: Vec<String> = Vec::new();
    for l in ioreg(&[])?.lines() {
        if let Some((_, id)) = l.split_once("\"CFBundleIdentifier\" = \"") {
            all.push(id.trim_end_matches('"').into());
        }
    }
    all.sort();
    all.dedup();
    Some(all)
}

// ------------------------------------------------------------------- the world

struct Pc {
    esp: Box<dyn EspOpener + Send + Sync>,
    /// what ioreg said last, and when: devices come and go
    used: Mutex<Option<(Instant, Option<Vec<String>>)>>,
}

struct Missing(String);
impl EspOpener for Missing {
    fn open(&self) -> Result<Box<dyn anathema_update::blockdev::Dev>, String> {
        Err(self.0.clone())
    }
}

impl World for Pc {
    fn esp(&self) -> &dyn EspOpener {
        &*self.esp
    }
    fn hold_boot(&self) -> Option<Box<dyn Any>> {
        hold_boot(60)
    }
    fn hold_boot_briefly(&self) -> Option<Box<dyn Any>> {
        hold_boot(2)
    }
    fn session(&self) -> String {
        sysctl_text(c"kern.bootsessionuuid")
    }
    fn boot_args(&self) -> String {
        sysctl_text(c"kern.bootargs")
    }
    fn unpack(&self, uid: u32, name: &str, sent: Files) -> Result<(String, Files), No> {
        // root has nobody else's rights to give: "nobody" can read what it is sent, and that is all it needs
        let (uid, gid) = if uid == 0 { (0xffff_fffe, 0xffff_fffe) } else { (uid, of_uid(uid).map_or(0xffff_fffe, |(_, g)| g)) };
        let me = std::env::current_exe().map_err(crate::files::damaged)?;
        serve::unpack_apart(&me, uid, gid, name, &sent)
    }
    fn password(&self, peer: &Peer, proof: &Proof, why: &str) -> Result<(), &'static str> {
        password(peer, proof, why)
    }
    fn device(&self, kext: &Path, ours: &[(String, PathBuf)]) -> Device {
        device(kext, ours)
    }
    fn hardware(&self) -> Hardware {
        hardware()
    }
    fn build(&self) -> String {
        sysctl_text(c"kern.osversion")
    }
    fn in_use(&self) -> Option<Vec<String>> {
        let mut u = self.used.lock().unwrap_or_else(|e| e.into_inner());
        match &*u {
            Some((at, all)) if at.elapsed() < Duration::from_secs(5) => all.clone(),
            _ => {
                let all = in_use();
                *u = Some((Instant::now(), all.clone()));
                all
            }
        }
    }
    fn login_window(&self, on: bool) {
        if on {
            let text = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>net.summyt.anathema.drivers</string>\n  <key>ProgramArguments</key>\n  <array><string>/Library/Anathema/anathema-driver</string><string>notice</string></array>\n  <key>LimitLoadToSessionType</key><string>Aqua</string>\n  <key>RunAtLoad</key><true/>\n</dict>\n</plist>\n";
            if std::fs::read(AGENT).ok().as_deref() != Some(text.as_bytes()) {
                let _ = std::fs::create_dir_all("/Library/LaunchAgents");
                let _ = anathema_update::state::write_atomic(Path::new(AGENT), text.as_bytes(), 0o644);
            }
        } else {
            let _ = std::fs::remove_file(AGENT);
        }
    }
}

extern "C" {
    fn launch_activate_socket(name: *const c_char, fds: *mut *mut c_int, count: *mut usize) -> c_int;
}

fn listener() -> Option<UnixListener> {
    let (mut fds, mut n) = (std::ptr::null_mut(), 0usize);
    // SAFETY: launchd hands out an array we own
    unsafe {
        if launch_activate_socket(c"Listener".as_ptr(), &mut fds, &mut n) != 0 || n == 0 {
            return None;
        }
        let fd = *fds;
        libc::free(fds.cast());
        Some(UnixListener::from_raw_fd(fd))
    }
}

/// How long a start with added drivers has to last to be a good one however it ends.
const LONG_ENOUGH: Duration = Duration::from_secs(15 * 60);

fn hold_boot(seconds: u32) -> Option<Box<dyn Any>> {
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(BOOT_LOCK).ok()?;
    for _ in 0..seconds {
        // SAFETY: an open descriptor; the lock goes with it
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Some(Box::new(f));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    None
}

/// Whether this start can be called good, and whether the loader was told.
#[derive(Default)]
struct Reached {
    watch: Mutex<Watch>,
    closed: AtomicBool,
    /// what was logged last: it is tried again every few seconds
    said: Mutex<String>,
}

/// How long a shutdown waits at most for a boot partition that is just being unmounted. Seen: it is free after 0.7 to
/// 1.8 s or not at all, and macOS kills this process after about 5.
const UNMOUNTS: Duration = Duration::from_secs(3);

impl Reached {
    fn is(&self, what: impl FnOnce(&mut Watch) -> bool) -> bool {
        what(&mut self.watch.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn close(&self, e: &Engine<Pc>, going_down: bool) {
        match e.close_start(going_down) {
            Ok(wrote) => {
                self.closed.store(true, Ordering::SeqCst);
                if wrote {
                    println!("this start is good, the loader knows");
                }
            }
            Err(b) => {
                let more = if matches!(b.0, "boot-partition-read-only" | "boot-partition-open") { crate::words::untold(b.0) } else { String::new() };
                let now = format!("the loader was not told that this start is good: {b:?} {more}");
                let mut said = self.said.lock().unwrap_or_else(|e| e.into_inner());
                if *said != now {
                    eprintln!("{now}");
                    *said = now;
                }
            }
        }
    }
}

/// What a person sees now, as the updater finds it out, and the WindowServer that shows it.
fn look() -> (trial::Sight, Option<u32>) {
    let ps = Command::new("/bin/ps").args(["-axo", "pid=,comm="]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let Some(ids) = trial::login_window(&ps) else { return (trial::Sight::Nothing, None) };
    let server = ids.split(' ').next();
    let windows = std::env::current_exe().ok().and_then(|me| trial::output_within(Command::new(me).args(["--windows", server?]), Duration::from_secs(20)));
    (reached::sight(person_here(), windows.as_deref()), server.and_then(|s| s.parse().ok()))
}

/// Until the loader knows that this start was good.
fn watch_the_start(e: &Engine<Pc>, reached: &Reached, began: Instant) {
    // most often a second run of this process in the same start
    if matches!(e.boot_is_closed(), Ok(true)) {
        reached.closed.store(true, Ordering::SeqCst);
    }
    while !reached.closed.load(Ordering::SeqCst) {
        let (sight, server) = look();
        if reached.is(|w| w.look(sight, server, began.elapsed())) {
            reached.close(e, false);
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IORegisterForSystemPower(refcon: *mut c_void, port: *mut *mut c_void, back: extern "C" fn(*mut c_void, u32, u32, *mut c_void), notifier: *mut u32) -> u32;
    fn IONotificationPortGetRunLoopSource(port: *mut c_void) -> *mut c_void;
    fn IOAllowPowerChange(root: u32, id: isize) -> i32;
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(port: u32, matching: *mut c_void) -> u32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: CFStringRef, a: *const c_void, options: u32) -> *const c_void;
    fn IOObjectRelease(o: u32) -> i32;
}

fn lid_closed() -> bool {
    // SAFETY: the lookup takes the matching dictionary, the property follows the create rule
    unsafe {
        let root = IOServiceGetMatchingService(0, IOServiceMatching(c"IOPMrootDomain".as_ptr()));
        if root == 0 {
            return false;
        }
        let raw = IORegistryEntryCreateCFProperty(root, CFString::new("AppleClamshellState").as_concrete_TypeRef(), std::ptr::null(), 0);
        IOObjectRelease(root);
        !raw.is_null() && CFType::wrap_under_create_rule(raw).downcast::<CFBoolean>().is_some_and(bool::from)
    }
}

struct Sleeper {
    e: Arc<Engine<Pc>>,
    reached: Arc<Reached>,
    root: AtomicU32,
}

/// The PC sleeps before anybody has logged in, and its battery may run out there.
extern "C" fn power(me: *mut c_void, _: u32, what: u32, id: *mut c_void) {
    /// kIOMessageCanSystemSleep and kIOMessageSystemWillSleep: both wait for an answer
    const CAN: u32 = 0xe000_0270;
    const WILL: u32 = 0xe000_0280;
    // SAFETY: made once in `watch_the_sleep` and never freed
    let me = unsafe { &*me.cast::<Sleeper>() };
    if what == WILL && !me.reached.closed.load(Ordering::SeqCst) {
        let (lid, idle) = (lid_closed(), anathema_update::mac::idle());
        if me.reached.is(|w| w.sleeps(lid, idle)) {
            me.reached.close(&me.e, true);
        }
    }
    if what == CAN || what == WILL {
        // SAFETY: the port of the registration, and the id that came with this message
        unsafe { IOAllowPowerChange(me.root.load(Ordering::SeqCst), id as isize) };
    }
}

fn watch_the_sleep(e: &Arc<Engine<Pc>>, reached: &Arc<Reached>) {
    let me = Box::leak(Box::new(Sleeper { e: e.clone(), reached: reached.clone(), root: AtomicU32::new(0) }));
    std::thread::spawn(move || {
        let (mut port, mut notifier) = (std::ptr::null_mut(), 0);
        // SAFETY: `me` lives as long as the process; the source belongs to the port
        unsafe {
            let root = IORegisterForSystemPower((me as *const Sleeper as *mut Sleeper).cast(), &mut port, power, &mut notifier);
            if root == 0 || port.is_null() {
                eprintln!("macOS doesn't say when it goes to sleep");
                return;
            }
            me.root.store(root, Ordering::SeqCst);
            let source = CFRunLoopSource::wrap_under_get_rule(IONotificationPortGetRunLoopSource(port).cast());
            CFRunLoop::get_current().add_source(&source, kCFRunLoopDefaultMode);
        }
        CFRunLoop::run_current();
    });
}

/// launchd's SIGTERM is how a start with added drivers learns that the PC is shut down in order.
fn watch_the_end(e: &Arc<Engine<Pc>>, reached: &Arc<Reached>, began: Instant) {
    // SAFETY: a set of our own; every thread made after this has SIGTERM blocked, and only the new one takes it
    let term = unsafe {
        let mut t: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut t);
        libc::sigaddset(&mut t, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &t, std::ptr::null_mut());
        t
    };
    let (e, reached) = (e.clone(), reached.clone());
    std::thread::spawn(move || {
        let mut sig = 0;
        // SAFETY: a set with SIGTERM alone
        while unsafe { libc::sigwait(&term, &mut sig) } != 0 {}
        if !reached.closed.load(Ordering::SeqCst) && reached.is(|w| w.ends(began.elapsed())) {
            // macOS unmounts the drives meanwhile: the partition can be used neither through its mount nor without it, and
            // there is no later try. If it stays like that, the next start says why it is without the added drivers.
            let from = Instant::now();
            while from.elapsed() < UNMOUNTS && matches!(e.close_start(true), Err(b) if matches!(b.0, "boot-partition-open" | "no-starts-noted-yet")) {
                std::thread::sleep(Duration::from_millis(250));
            }
            reached.close(&e, true);
        }
        let _whole = e.stop();
        std::process::exit(0);
    });
}

fn window_server() -> Option<String> {
    let o = Command::new("/usr/bin/pgrep").args(["-x", "WindowServer"]).output().ok()?;
    let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// WindowServer with one pid for 30 s; a system without a screen gets three minutes.
fn wait_until_up() {
    let start = Instant::now();
    let mut same: Option<(String, Instant)> = None;
    while start.elapsed() < Duration::from_secs(180) {
        match (window_server(), &same) {
            (Some(p), Some((q, since))) if p == *q => {
                if since.elapsed() >= Duration::from_secs(30) {
                    return;
                }
            }
            (Some(p), _) => same = Some((p, Instant::now())),
            (None, _) => same = None,
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

pub fn service() -> i32 {
    // SAFETY: no arguments
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("This part is started by macOS itself.");
        return 2;
    }
    let Some(l) = listener() else { return 1 };
    let _ = private(&PathBuf::from(DIR).join("work"));
    if let Err(e) = set_right() {
        eprintln!("the right for the password was not set: {e}");
    }
    let esp: Box<dyn EspOpener + Send + Sync> = match chosen_boot_uuid() {
        Ok(u) => Box::new(Discovering::new(MacDisks, u)),
        Err(e) => Box::new(Missing(e)),
    };
    let e = Arc::new(Engine {
        dir: DIR.into(),
        update_pending: "/Library/Anathema/Updates/update-pending".into(),
        world: Pc { esp, used: Mutex::new(None) },
        work: Mutex::new(()),
        changes: Mutex::new(()),
    });
    let (reached, began) = (Arc::new(Reached::default()), Instant::now());
    watch_the_end(&e, &reached, began);
    watch_the_sleep(&e, &reached);
    let (busy, stay) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(2)));
    {
        let (e, stay) = (e.clone(), stay.clone());
        std::thread::spawn(move || {
            watch_the_start(&e, &reached, began);
            stay.fetch_sub(1, Ordering::SeqCst);
        });
    }
    {
        // beside the requests: the update helper can hold the boot partition for a while after a start
        let (e, stay) = (e.clone(), stay.clone());
        std::thread::spawn(move || {
            for n in 1.. {
                let looked = e.new_start();
                if let Ok(true) = looked {
                    e.end(false);
                }
                // also in a start without added drivers: that is the one in which some were set aside or left out
                if looked.is_ok() && Path::new(AGENT).exists() && !login::tell_who_is_here(AGENT, person_here, |a| quiet("/bin/launchctl", a), || std::thread::sleep(Duration::from_secs(1))) {
                    eprintln!("the window about the added drivers could not be opened");
                }
                match looked {
                    Ok(true) => {
                        let since = Instant::now();
                        wait_until_up();
                        if let Err(b) = e.good_start() {
                            eprintln!("this start was not noted as a good one: {b:?}");
                        }
                        // this process stays that long, to be told of a shutdown
                        std::thread::sleep(LONG_ENOUGH.saturating_sub(since.elapsed()));
                        e.end(true);
                        break;
                    }
                    Ok(false) => break,
                    Err(b) if n >= 10 => {
                        eprintln!("the state of the added drivers was not brought up to date: {b:?}");
                        break;
                    }
                    Err(_) => std::thread::sleep(Duration::from_secs(3)),
                }
            }
            stay.fetch_sub(1, Ordering::SeqCst);
        });
    }
    loop {
        // SAFETY: one descriptor, for 20 s
        let ready = unsafe {
            let mut p = libc::pollfd { fd: l.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            libc::poll(&mut p, 1, 20_000)
        };
        if ready <= 0 {
            if busy.load(Ordering::SeqCst) + stay.load(Ordering::SeqCst) == 0 {
                return 0;
            }
            continue;
        }
        let Ok((s, _)) = l.accept() else { continue };
        if busy.load(Ordering::SeqCst) >= 4 {
            let mut s = s;
            let _ = std::io::Write::write_all(&mut s, b"{\"v\":1,\"ok\":false,\"code\":\"busy\"}\n");
            continue;
        }
        let (mut uid, mut gid) = (u32::MAX, u32::MAX);
        // SAFETY: a connected socket and two places to write to
        if unsafe { libc::getpeereid(s.as_raw_fd(), &mut uid, &mut gid) } != 0 {
            continue;
        }
        let admin = of_uid(uid).is_some_and(|(n, g)| is_admin(&n, g));
        busy.fetch_add(1, Ordering::SeqCst);
        let (e, busy2) = (e.clone(), busy.clone());
        // a stranger's Info.plist can be deep
        let t = std::thread::Builder::new().stack_size(64 << 20).spawn(move || {
            let peer = Peer { uid, admin, sandboxed: sandboxed(s.as_raw_fd()) };
            serve::one(&e, &peer, s);
            busy2.fetch_sub(1, Ordering::SeqCst);
        });
        if t.is_err() {
            busy.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

// ----------------------------------------------------------- is it sandboxed

/// audit_token_t: it names one run of one program, so a process number that is used again cannot stand in for it
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct AuditToken([u32; 8]);

extern "C" {
    fn sandbox_check_by_audit_token(token: AuditToken, operation: *const c_char, filter: c_int, ...) -> c_int;
}

fn peer_token(fd: c_int) -> Option<AuditToken> {
    /// sys/un.h
    const SOL_LOCAL: c_int = 0;
    const LOCAL_PEERTOKEN: c_int = 6;
    let mut t = AuditToken([0; 8]);
    let mut len = std::mem::size_of::<AuditToken>() as libc::socklen_t;
    // SAFETY: room for one token, and its size
    let r = unsafe { libc::getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, (&mut t as *mut AuditToken).cast(), &mut len) };
    (r == 0 && len as usize == std::mem::size_of::<AuditToken>()).then_some(t)
}

/// Whether the program at the other end is in a sandbox. Yes whenever that can't be told.
fn sandboxed(fd: c_int) -> bool {
    let Some(t) = peer_token(fd) else { return true };
    // SAFETY: no operation, no filter: the question is only whether there is a sandbox
    let r = unsafe { sandbox_check_by_audit_token(t, std::ptr::null(), 0) };
    // a program that is gone or has become another one by now reads as free: it must still be the same
    r != 0 || peer_token(fd) != Some(t)
}

// -------------------------------------------------------- the window after login

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFUserNotificationDisplayAlert(timeout: f64, flags: usize, icon: *const c_void, sound: *const c_void, local: *const c_void, head: CFStringRef, text: CFStringRef, ok: CFStringRef, other: CFStringRef, third: CFStringRef, answer: *mut usize) -> i32;
}

/// The system's own picture of a driver.
const ICON: &str = "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/KEXT.icns";

fn alert(head: &str, text: &str, wrong: bool) {
    let (h, t, ok) = (CFString::new(head), CFString::new(text), CFString::new("OK"));
    let mut answer = 0;
    let none = std::ptr::null();
    // level 0 is "stop": a red stop sign, also over a trial that works. 2 is "caution" and brings its own sign, 3 is plain and takes the icon named here
    let url = CFURL::from_path(ICON, false).filter(|_| !wrong);
    let icon = url.as_ref().map_or(none, |u| u.as_concrete_TypeRef().cast());
    // SAFETY: three strings and a URL that live until the window is closed
    unsafe { CFUserNotificationDisplayAlert(0.0, if wrong { 2 } else { 3 }, icon, none, none, h.as_concrete_TypeRef(), t.as_concrete_TypeRef(), ok.as_concrete_TypeRef(), std::ptr::null(), std::ptr::null(), &mut answer) };
}

/// Runs as the person who logs in, after a transfer with Migration Assistant: once for each person.
pub fn migrated() -> i32 {
    let Some(v) = std::fs::read("/Library/Anathema/migration.json").ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return 0 };
    let (Some(id), Some(home), Some((head, text, wrong))) = (v["id"].as_str(), std::env::var_os("HOME"), anathema_migrate::words::window(&v)) else { return 0 };
    let seen = Path::new(&home).join("Library/Application Support/Anathema/transfer-seen");
    if std::fs::read(&seen).is_ok_and(|b| b == id.as_bytes()) {
        return 0;
    }
    alert(&head, &text, wrong);
    let _ = seen.parent().map(std::fs::create_dir_all);
    i32::from(std::fs::write(&seen, id).is_err())
}

/// Who is logged in at the screen. 0 at the login window.
fn person_here() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/dev/console").map_or(0, |m| m.uid())
}

fn quiet(program: &str, args: &[&str]) -> bool {
    use std::process::Stdio;
    Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Runs as the person who logs in. The app shows it if its page can (docs/driver-manager.md).
pub fn notice() -> i32 {
    let info = std::fs::read("/Applications/Anathema.app/Contents/Info.plist").ok();
    let page = info.and_then(|b| anathema_media::plist_io::parse_any(&b).ok()).and_then(|(v, _)| v.get("AnathemaDriversPage").cloned());
    if matches!(page, Some(anathema_media::plist::Value::Int(1))) {
        return i32::from(!Command::new("/usr/bin/open").args(["-b", "net.summyt.anathema"]).status().is_ok_and(|s| s.success()));
    }
    // a login can be faster than the service, by minutes on a slow disk, and this runs once
    let session = sysctl_text(c"kern.bootsessionuuid");
    for _ in 0..900 {
        let state: Option<Value> = std::fs::read(Path::new(DIR).join("state.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        if let Some(s) = state.filter(|s| s["session"] == session.as_str()) {
            let Some((head, text, wrong)) = words::window(&s) else { return 0 };
            alert(&head, &text, wrong);
            return 0;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    let _ = SOCKET;
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_in_a_sandbox_is_told_apart() {
        let at = std::env::temp_dir().join(format!("anathema-sb-{}", std::process::id()));
        let _ = std::fs::remove_file(&at);
        let l = UnixListener::bind(&at).unwrap();
        let seen = |mut c: Command| {
            let mut child = c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
            let (s, _) = l.accept().unwrap();
            let r = sandboxed(s.as_raw_fd());
            let _ = child.kill();
            let _ = child.wait();
            r
        };
        let mut free = Command::new("/usr/bin/nc");
        free.arg("-U").arg(&at);
        let mut kept = Command::new("/usr/bin/sandbox-exec");
        kept.args(["-p", "(version 1)(allow default)", "/usr/bin/nc", "-U"]).arg(&at);
        let both = (seen(free), seen(kept));
        let _ = std::fs::remove_file(&at);
        assert_eq!(both, (false, true));
    }

    #[test]
    fn the_names_of_the_boards_parts() {
        let text = "+-o A@0 <class IOACPIPlatformDevice>\n  | {\n  |   \"name\" = <\"PNP0C50\">\n  |   \"compatible\" = <\"ACPI0C50\",\"PNP0C51\">\n  | }\n";
        assert_eq!(acpi_names(text), ["PNP0C50", "ACPI0C50", "PNP0C51"]);
    }
}
