// SPDX-License-Identifier: MIT
//! The bits of an init: mounts, console, loading kernel modules by modalias, power off.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::fs;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_long, c_ulong, c_void};
use std::os::unix::io::AsRawFd;
use std::time::Duration;

extern "C" {
    fn mount(src: *const c_char, target: *const c_char, fstype: *const c_char, flags: c_ulong, data: *const c_void) -> c_int;
    fn syscall(n: c_long, ...) -> c_long;
    fn reboot(cmd: c_int) -> c_int;
    fn sync();
}

const SYS_FINIT_MODULE: c_long = 313;
const MODULE_INIT_COMPRESSED_FILE: c_int = 4;
const RB_POWER_OFF: c_int = 0x4321_fedcu32 as c_int;

pub(crate) fn mnt(src: &str, target: &str, fstype: &str) {
    let _ = fs::create_dir_all(target);
    let (s, t, f) = (CString::new(src).unwrap(), CString::new(target).unwrap(), CString::new(fstype).unwrap());
    unsafe { mount(s.as_ptr(), t.as_ptr(), f.as_ptr(), 0, std::ptr::null()) };
}

pub fn early_mounts() {
    mnt("proc", "/proc", "proc");
    mnt("sysfs", "/sys", "sysfs");
    mnt("devtmpfs", "/dev", "devtmpfs");
}

/// To the kernel console (serial and screen: the UKI's command line has console=tty0 console=ttyS0,115200).
pub fn console(s: &str) {
    if let Ok(mut f) = fs::OpenOptions::new().write(true).open("/dev/console") {
        let _ = f.write_all(s.replace('\n', "\r\n").as_bytes());
        let _ = f.write_all(b"\r\n");
    } else {
        eprintln!("{s}");
    }
}

/// A glob as modules.alias uses it: `*`, `?` and `[...]`.
fn glob(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => glob(&p[1..], s) || (!s.is_empty() && glob(p, &s[1..])),
        (Some(b'?'), Some(_)) => glob(&p[1..], &s[1..]),
        (Some(b'['), Some(&c)) => {
            let Some(end) = p.iter().position(|&x| x == b']') else { return false };
            let set = &p[1..end];
            let (neg, set) = if set.first() == Some(&b'!') || set.first() == Some(&b'^') { (true, &set[1..]) } else { (false, set) };
            let mut hit = false;
            let mut i = 0;
            while i < set.len() {
                if i + 2 < set.len() && set[i + 1] == b'-' {
                    hit |= set[i] <= c && c <= set[i + 2];
                    i += 3;
                } else {
                    hit |= set[i] == c;
                    i += 1;
                }
            }
            hit != neg && glob(&p[end + 1..], &s[1..])
        }
        (Some(&a), Some(&b)) => a == b && glob(&p[1..], &s[1..]),
        _ => false,
    }
}

fn modname(path: &str) -> String {
    let f = path.rsplit('/').next().unwrap_or(path);
    f.split(".ko").next().unwrap_or(f).replace('-', "_")
}

/// Loads the modules the present devices ask for (modules.alias against every device's modalias), deps first,
/// a few rounds so buses found by one driver (USB, virtio, SCSI) get theirs too. Returns what was loaded.
pub fn load_drivers() -> Vec<String> {
    let rel = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default().trim().to_string();
    let kdir = format!("/lib/modules/{rel}");
    let alias = fs::read_to_string(format!("{kdir}/modules.alias")).unwrap_or_default();
    let aliases: Vec<(&str, &str)> = alias
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            (w.next() == Some("alias")).then_some(())?;
            Some((w.next()?, w.next()?))
        })
        .collect();
    let dep = fs::read_to_string(format!("{kdir}/modules.dep")).unwrap_or_default();
    let mut paths: HashMap<String, String> = HashMap::new();
    let mut deps: HashMap<String, Vec<String>> = HashMap::new();
    for l in dep.lines() {
        let Some((m, d)) = l.split_once(':') else { continue };
        let n = modname(m);
        paths.insert(n.clone(), format!("{kdir}/{m}"));
        deps.insert(n, d.split_whitespace().map(modname).collect());
    }
    let mut loaded: Vec<String> = Vec::new();
    let mut tried: HashSet<String> = HashSet::new();
    fn load(n: &str, paths: &HashMap<String, String>, deps: &HashMap<String, Vec<String>>, tried: &mut HashSet<String>, loaded: &mut Vec<String>) {
        if !tried.insert(n.to_string()) {
            return;
        }
        for d in deps.get(n).into_iter().flatten().rev() {
            load(d, paths, deps, tried, loaded);
        }
        let Some(p) = paths.get(n) else { return };
        let Ok(f) = fs::File::open(p) else { return };
        let empty = CString::new("").unwrap();
        let r = unsafe { syscall(SYS_FINIT_MODULE, f.as_raw_fd() as c_long, empty.as_ptr(), MODULE_INIT_COMPRESSED_FILE as c_long) };
        if r == 0 {
            loaded.push(n.to_string());
        }
    }
    for _round in 0..6 {
        let mut want: Vec<String> = Vec::new();
        for bus in fs::read_dir("/sys/bus").into_iter().flatten().flatten() {
            for dev in fs::read_dir(bus.path().join("devices")).into_iter().flatten().flatten() {
                let ma = fs::read_to_string(dev.path().join("modalias")).unwrap_or_default();
                let ma = ma.trim();
                if ma.is_empty() {
                    continue;
                }
                for (pat, m) in &aliases {
                    if glob(pat.as_bytes(), ma.as_bytes()) {
                        want.push(m.replace('-', "_"));
                    }
                }
            }
        }
        let before = loaded.len();
        for m in want {
            load(&m, &paths, &deps, &mut tried, &mut loaded);
        }
        std::thread::sleep(Duration::from_millis(if loaded.len() > before { 1500 } else { 300 }));
    }
    loaded
}

pub fn drop_caches() {
    unsafe { sync() };
    let _ = fs::write("/proc/sys/vm/drop_caches", "3");
}

pub fn power_off() {
    unsafe {
        sync();
        reboot(RB_POWER_OFF);
    }
}

#[cfg(test)]
mod tests {
    use super::glob;
    #[test]
    fn globs() {
        assert!(glob(b"pci:v00008086d0000153Asv*sd*bc*sc*i*", b"pci:v00008086d0000153Asv00001028sd000005A4bc02sc00i00"));
        assert!(!glob(b"pci:v00008086d0000153Bsv*sd*bc*sc*i*", b"pci:v00008086d0000153Asv00001028sd000005A4bc02sc00i00"));
        assert!(glob(b"scsi:t-0x0[07]*", b"scsi:t-0x00"));
        assert!(glob(b"usb:v*p*d*dc*dsc*dp*ic08isc06ip50in*", b"usb:v0781p5567d0100dc00dsc00dp00ic08isc06ip50in00"));
        assert!(glob(b"a?c", b"abc") && !glob(b"a[!b]c", b"abc"));
    }
}
