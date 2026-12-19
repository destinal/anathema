// SPDX-License-Identifier: MIT
//! UEFI variables for `--mode stick`: boot the stick that was just written once (BootNext), exactly as the firmware's
//! boot menu would, and hand its systemd extra options through the SystemdOptions variable, so the image itself stays
//! byte for byte what a tester flashes. `--mode eficlean` takes both away again.

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;

const DIR: &str = "/sys/firmware/efi/efivars";
const GLOBAL: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";
const SYSTEMD_OPTIONS: &str = "SystemdOptions-8cf2644b-4b0b-428f-9387-6d876050dc67";
const LABEL: &str = "Anathema lab stick";
/// non-volatile, boot services, run time
const ATTRS: u32 = 7;

extern "C" {
    fn ioctl(fd: i32, req: u64, ...) -> i32;
}

fn path(name: &str) -> String {
    if name.contains('-') { format!("{DIR}/{name}") } else { format!("{DIR}/{name}-{GLOBAL}") }
}

fn get(name: &str) -> Option<Vec<u8>> {
    fs::read(path(name)).ok().filter(|b| b.len() >= 4).map(|b| b[4..].to_vec())
}

/// efivarfs marks variables it does not know immutable, against an accidental rm
fn unlock(p: &str) {
    const GET: u64 = 0x8008_6601;
    const SET: u64 = 0x4008_6602;
    const IMMUTABLE: i64 = 0x10;
    if let Ok(f) = fs::File::open(p) {
        let mut v: i64 = 0;
        unsafe {
            if ioctl(f.as_raw_fd(), GET, &mut v as *mut i64) == 0 && v & IMMUTABLE != 0 {
                v &= !IMMUTABLE;
                ioctl(f.as_raw_fd(), SET, &v as *const i64);
            }
        }
    }
}

fn set(name: &str, data: &[u8]) -> Result<(), String> {
    let p = path(name);
    unlock(&p);
    let mut b = ATTRS.to_le_bytes().to_vec();
    b.extend_from_slice(data);
    // one write() is one SetVariable call
    fs::OpenOptions::new().write(true).create(true).truncate(false).open(&p).and_then(|mut f| f.write_all(&b)).map_err(|e| format!("{name}: {e}"))?;
    if get(name).as_deref() != Some(data) {
        return Err(format!("{name}: reads back different"));
    }
    Ok(())
}

fn del(name: &str) -> Result<bool, String> {
    let p = path(name);
    if !fs::exists(&p).unwrap_or(false) {
        return Ok(false);
    }
    unlock(&p);
    fs::remove_file(&p).map_err(|e| format!("remove {name}: {e}"))?;
    Ok(true)
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn label_of(option: &[u8]) -> String {
    let u: Vec<u16> = option.get(6..).unwrap_or(&[]).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&u)
}

/// Boot0000.. entries present: number, label
fn entries() -> Vec<(u16, String)> {
    let mut v: Vec<(u16, String)> = fs::read_dir(DIR).into_iter().flatten().flatten().filter_map(|e| {
        let n = e.file_name().into_string().ok()?;
        let num = n.strip_prefix("Boot")?.strip_suffix(&format!("-{GLOBAL}"))?.to_string();
        if num.len() != 4 {
            return None;
        }
        let num = u16::from_str_radix(&num, 16).ok()?;
        Some((num, label_of(&get(&format!("Boot{num:04X}"))?)))
    }).collect();
    v.sort();
    v
}

fn nums(name: &str) -> String {
    get(name).map_or("-".into(), |b| b.chunks_exact(2).map(|c| format!("{:04X}", u16::from_le_bytes([c[0], c[1]]))).collect::<Vec<_>>().join(" "))
}

/// For every disk-side report: what the firmware will boot.
pub fn describe() -> String {
    crate::sys::mnt("efivarfs", DIR, "efivarfs");
    if entries().is_empty() && get("BootOrder").is_none() {
        return "efi boot entries: none readable (legacy boot?)\n".into();
    }
    let mut s = format!("efi: BootCurrent {} BootNext {} BootOrder {}\n", nums("BootCurrent"), nums("BootNext"), nums("BootOrder"));
    for (n, l) in entries() {
        let _ = writeln!(s, "  Boot{n:04X} {l}");
    }
    s
}

/// The load option for `\EFI\BOOT\BOOTX64.EFI` on GPT partition 1 of `head` (the disk's first 2048 bytes).
fn load_option(head: &[u8], args: Option<&str>) -> Result<Vec<u8>, String> {
    if head.get(512..520) != Some(b"EFI PART") {
        return Err("the written disk has no GPT".into());
    }
    let u64at = |o: usize| u64::from_le_bytes(head[o..o + 8].try_into().unwrap());
    let e = u64at(512 + 72) as usize * 512;
    if e + 48 > head.len() || head[e..e + 16].iter().all(|&b| b == 0) {
        return Err("GPT partition 1 is missing".into());
    }
    let (first, last) = (u64at(e + 32), u64at(e + 40));
    let mut p = vec![4, 1, 42, 0];
    p.extend_from_slice(&1u32.to_le_bytes());
    p.extend_from_slice(&first.to_le_bytes());
    p.extend_from_slice(&(last + 1 - first).to_le_bytes());
    p.extend_from_slice(&head[e + 16..e + 32]);
    p.extend_from_slice(&[2, 2]); // GPT, signature is a GUID
    let file = utf16("\\EFI\\BOOT\\BOOTX64.EFI");
    p.extend_from_slice(&[4, 4]);
    p.extend_from_slice(&(file.len() as u16 + 4).to_le_bytes());
    p.extend_from_slice(&file);
    p.extend_from_slice(&[0x7f, 0xff, 4, 0]);
    let mut o = 1u32.to_le_bytes().to_vec(); // active
    o.extend_from_slice(&(p.len() as u16).to_le_bytes());
    o.extend_from_slice(&utf16(LABEL));
    o.extend_from_slice(&p);
    if let Some(a) = args {
        o.extend_from_slice(&utf16(a));
    }
    Ok(o)
}

pub fn boot_stick_once(dev: &str, options: Option<&str>, args: Option<&str>, log: &mut String) -> Result<(), String> {
    crate::sys::mnt("efivarfs", DIR, "efivarfs");
    let mut head = vec![0u8; 2048];
    fs::File::open(dev).and_then(|f| f.read_exact_at(&mut head, 0)).map_err(|e| format!("{dev}: {e}"))?;
    let opt = load_option(&head, args)?;
    let have = entries();
    let n = have.iter().find(|e| e.1 == LABEL).map(|e| e.0)
        .or_else(|| (0..0x100).find(|n| !have.iter().any(|e| e.0 == *n))).ok_or("no free Boot#### number")?;
    if let Some(o) = options {
        set(SYSTEMD_OPTIONS, &utf16(o))?;
        let _ = writeln!(log, "efi: SystemdOptions set ({} characters)", o.len());
    }
    if let Some(a) = args {
        let _ = writeln!(log, "efi: the boot entry carries load options ({} characters, not shown)", a.len());
    }
    set(&format!("Boot{n:04X}"), &opt)?;
    set("BootNext", &n.to_le_bytes())?;
    let _ = writeln!(log, "efi: Boot{n:04X} {LABEL:?} -> partition 1 of {dev}, BootNext {n:04X}; BootOrder not changed");
    Ok(())
}

pub fn clean(log: &mut String) -> Result<(), String> {
    crate::sys::mnt("efivarfs", DIR, "efivarfs");
    let _ = writeln!(log, "SystemdOptions: {}", if del(SYSTEMD_OPTIONS)? { "removed" } else { "not set" });
    for (n, l) in entries() {
        if l == LABEL {
            if get("BootNext").as_deref() == Some(&n.to_le_bytes()[..]) {
                del("BootNext")?;
            }
            del(&format!("Boot{n:04X}"))?;
            let _ = writeln!(log, "Boot{n:04X} {l:?}: removed");
        }
    }
    log.push_str(&describe());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn option_for_gpt_partition() {
        let mut h = vec![0u8; 2048];
        h[512..520].copy_from_slice(b"EFI PART");
        h[584] = 2;
        h[1024..1040].fill(0x11);
        h[1040..1056].fill(0x22);
        h[1056..1064].copy_from_slice(&2048u64.to_le_bytes());
        h[1064..1072].copy_from_slice(&4095u64.to_le_bytes());
        let o = load_option(&h, None).unwrap();
        let with = load_option(&h, Some("a.b=7000,x")).unwrap();
        // after the path list, not counted in its length
        assert_eq!(with, [o.clone(), utf16("a.b=7000,x")].concat());
        assert_eq!(label_of(&o), LABEL);
        let p = &o[6 + utf16(LABEL).len()..];
        assert_eq!(p.len(), u16::from_le_bytes([o[4], o[5]]) as usize);
        assert_eq!(&p[..8], &[4, 1, 42, 0, 1, 0, 0, 0]);
        assert_eq!(&p[8..24], &[0, 8, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&p[24..42], &[[0x22; 16].as_slice(), &[2, 2]].concat()[..]);
        assert_eq!(&p[p.len() - 4..], &[0x7f, 0xff, 4, 0]);
        assert!(load_option(&[0u8; 2048], None).is_err());
    }
}
