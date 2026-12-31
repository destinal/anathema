//! macOS side: the boot-uuid from the IORegistry and the /dev/disk devices.

use crate::blockdev::{Aligned, Dev};
use crate::esp::DiskSource;
use crate::mounted::{Folder, Mounted};
use core_foundation::base::{kCFAllocatorDefault, CFType, CFTypeRef, TCFType};
use core_foundation::data::CFData;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use std::ffi::{CStr, CString};
use std::os::raw::c_char;

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IORegistryEntryFromPath(main_port: u32, path: *const c_char) -> u32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CFStringRef,
        allocator: core_foundation::base::CFAllocatorRef,
        options: u32,
    ) -> core_foundation::base::CFTypeRef;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOServiceMatching(name: *const c_char) -> *mut std::ffi::c_void;
    fn IOServiceGetMatchingService(main_port: u32, matching: *mut std::ffi::c_void) -> u32;
    fn IOServiceGetMatchingServices(main_port: u32, matching: *mut std::ffi::c_void, all: *mut u32) -> i32;
    fn IOIteratorNext(all: u32) -> u32;
}

/// For how long nobody has pressed a key or moved a mouse; since the start of macOS when nobody has yet.
pub fn idle() -> Option<std::time::Duration> {
    // SAFETY: plain IOKit calls; the lookup takes the matching dictionary, the property follows the create rule
    let v = unsafe {
        let hid = IOServiceGetMatchingService(0, IOServiceMatching(c"IOHIDSystem".as_ptr()));
        if hid == 0 {
            return None;
        }
        let raw = IORegistryEntryCreateCFProperty(hid, CFString::new("HIDIdleTime").as_concrete_TypeRef(), kCFAllocatorDefault, 0);
        IOObjectRelease(hid);
        if raw.is_null() {
            return None;
        }
        CFType::wrap_under_create_rule(raw)
    };
    u64::try_from(v.downcast::<CFNumber>()?.to_i64()?).ok().map(std::time::Duration::from_nanos)
}

/// (vendor, device) of every PCI card.
pub fn pci_cards() -> Vec<(u16, u16)> {
    ids(c"IOPCIDevice", ["vendor-id", "device-id"])
}

/// (vendor, product) of every USB device.
pub fn usb_devices() -> Vec<(u16, u16)> {
    ids(c"IOUSBHostDevice", ["idVendor", "idProduct"])
}

/// The two ids of every service of `class`: PCI's are bytes, USB's are numbers.
fn ids(class: &std::ffi::CStr, keys: [&str; 2]) -> Vec<(u16, u16)> {
    let id = |entry: u32, key: &str| -> Option<u16> {
        let key = CFString::new(key);
        // SAFETY: an entry we hold; the property follows the create rule
        let v = unsafe {
            let raw = IORegistryEntryCreateCFProperty(entry, key.as_concrete_TypeRef(), kCFAllocatorDefault, 0);
            if raw.is_null() {
                return None;
            }
            CFType::wrap_under_create_rule(raw)
        };
        if let Some(d) = v.downcast::<CFData>() {
            return d.bytes().get(..2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        }
        v.downcast::<CFNumber>()?.to_i64().and_then(|n| u16::try_from(n).ok())
    };
    let mut all = Vec::new();
    // SAFETY: plain IOKit calls; the lookup takes the matching dictionary, the list and each entry are released
    unsafe {
        let mut list = 0;
        if IOServiceGetMatchingServices(0, IOServiceMatching(class.as_ptr()), &mut list) != 0 {
            return all;
        }
        loop {
            let entry = IOIteratorNext(list);
            if entry == 0 {
                break;
            }
            all.extend(id(entry, keys[0]).zip(id(entry, keys[1])));
            IOObjectRelease(entry);
        }
        IOObjectRelease(list);
    }
    all
}

/// `boot-uuid` of IODeviceTree:/chosen (our loader sets it from xargs.txt).
pub fn chosen_boot_uuid() -> Result<String, String> {
    let path = CString::new("IODeviceTree:/chosen").unwrap();
    // SAFETY: plain IOKit calls; the entry is released and the property follows the create rule.
    unsafe {
        let entry = IORegistryEntryFromPath(0, path.as_ptr());
        if entry == 0 {
            return Err("Could not read the boot information of this Mac.".into());
        }
        let key = CFString::new("boot-uuid");
        let raw = IORegistryEntryCreateCFProperty(entry, key.as_concrete_TypeRef(), kCFAllocatorDefault, 0);
        IOObjectRelease(entry);
        if raw.is_null() {
            return Err("This Mac did not record which volume it booted from.".into());
        }
        let v = CFType::wrap_under_create_rule(raw);
        if let Some(d) = v.downcast::<CFData>() {
            let b = d.bytes();
            let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
            return Ok(String::from_utf8_lossy(&b[..end]).trim().to_string());
        }
        if let Some(s) = v.downcast::<CFString>() {
            return Ok(s.to_string().trim().to_string());
        }
        Err("The boot volume record has an unexpected type.".into())
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFDictionaryGetValue(d: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFArrayGetCount(a: CFTypeRef) -> isize;
    fn CFArrayGetValueAtIndex(a: CFTypeRef, i: isize) -> CFTypeRef;
}

/// "window" when a program other than WindowServer (process `server`) has a usable one on the screen, else "nothing", or
/// "no screen" when macOS only has the one it makes up for a PC without any; None: there is no answer. A daemon of the system is told about the windows of whoever has the screen (seen in 0.1.2, before
/// and after a login). CoreGraphics is opened only here: the updater itself never talks to WindowServer.
pub fn windows(server: i64) -> Option<&'static str> {
    shown(server, false)
}

/// The same for somebody who has to know whether the desktop is drawn: "picture" when the desktop picture is there.
pub fn picture(server: i64) -> Option<&'static str> {
    shown(server, true)
}

fn shown(server: i64, picture: bool) -> Option<&'static str> {
    const ON_SCREEN: u32 = 1;
    // SAFETY: the signature of CGWindowListCopyWindowInfo; the array follows the create rule, what it holds the get rule
    unsafe {
        let lib = libc::dlopen(c"/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics".as_ptr(), libc::RTLD_LAZY);
        if lib.is_null() {
            return None;
        }
        let f = libc::dlsym(lib, c"CGWindowListCopyWindowInfo".as_ptr());
        if f.is_null() {
            return None;
        }
        let copy: extern "C" fn(u32, u32) -> CFTypeRef = std::mem::transmute(f);
        let list = copy(ON_SCREEN, 0);
        if list.is_null() {
            return None;
        }
        let list = CFType::wrap_under_create_rule(list);
        let number = |d: CFTypeRef, key: &str| -> Option<f64> {
            let v = CFDictionaryGetValue(d, CFString::new(key).as_CFTypeRef());
            (!v.is_null()).then(|| CFType::wrap_under_get_rule(v).downcast::<CFNumber>()?.to_f64()).flatten()
        };
        let all: Vec<_> = (0..CFArrayGetCount(list.as_CFTypeRef()))
            .filter_map(|i| {
                let w = CFArrayGetValueAtIndex(list.as_CFTypeRef(), i);
                let b = CFDictionaryGetValue(w, CFString::new("kCGWindowBounds").as_CFTypeRef());
                if b.is_null() {
                    return None;
                }
                let layer = number(w, "kCGWindowLayer").unwrap_or(0.0) as i64;
                Some(((number(w, "kCGWindowOwnerPID")? as i64, number(b, "Width")?, number(b, "Height")?), layer))
            })
            .collect();
        // WindowServer's own background is always there: without it this is no answer
        if all.is_empty() {
            return None;
        }
        if picture && crate::trial::desktop_picture(&all, server) {
            return Some("picture");
        }
        let all: Vec<_> = all.into_iter().map(|(w, _)| w).collect();
        if crate::trial::usable(&all, server) {
            return Some("window");
        }
        let made_up = || -> Option<bool> {
            let get = |name: &CStr| Some(libc::dlsym(lib, name.as_ptr())).filter(|f| !f.is_null());
            let displays: extern "C" fn(u32, *mut u32, *mut u32) -> i32 = std::mem::transmute(get(c"CGGetOnlineDisplayList")?);
            let vendor: extern "C" fn(u32) -> u32 = std::mem::transmute(get(c"CGDisplayVendorNumber")?);
            let (mut ids, mut n) = ([0u32; 16], 0);
            (displays(16, ids.as_mut_ptr(), &mut n) == 0).then(|| ids.iter().take(n as usize).all(|d| vendor(*d) == u32::from_be_bytes(*b"unkn")))
        };
        Some(if made_up() == Some(true) { "no screen" } else { "nothing" })
    }
}

pub struct MacDisks;

impl DiskSource for MacDisks {
    fn settle(&self, path: &str) -> std::io::Result<()> {
        use std::os::fd::AsRawFd;
        /// sys/disk.h, _IO('d', 22): the drive keeps writes in its own cache
        const DKIOCSYNCHRONIZECACHE: libc::c_ulong = 0x2000_6416;
        let f = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
        // /dev/diskN goes through the kernel's buffers, whoever wrote: without this they go out later, in any order, and
        // the drive is told to keep what it has not got yet
        // SAFETY: an open descriptor
        if unsafe { libc::fsync(f.as_raw_fd()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: an open descriptor, and a request without an argument
        if unsafe { libc::ioctl(f.as_raw_fd(), DKIOCSYNCHRONIZECACHE) } == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        // a drive without a cache
        if matches!(e.raw_os_error(), Some(libc::ENOTTY | libc::ENOTSUP)) { Ok(()) } else { Err(e) }
    }
    fn whole_disks(&self) -> Vec<String> {
        (0..32).map(|n| format!("/dev/disk{n}")).filter(|p| std::path::Path::new(p).exists()).collect()
    }
    fn partition_path(&self, disk: &str, number: usize) -> String {
        format!("{disk}s{number}")
    }
    fn open(&self, path: &str, write: bool, len: Option<u64>) -> std::io::Result<Box<dyn Dev>> {
        let f = std::fs::OpenOptions::new().read(true).write(write).open(path)?;
        Ok(Box::new(Aligned::new(f, Some(len.unwrap_or(1 << 62)))?))
    }
    fn mounted(&self, path: &str) -> std::io::Result<Option<Box<dyn Mounted>>> {
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        // SAFETY: both end in a zero, which the kernel writes
        let is = |s: &libc::statfs| unsafe { CStr::from_ptr(s.f_mntfromname.as_ptr()).to_bytes() == path.as_bytes() && CStr::from_ptr(s.f_fstypename.as_ptr()) == c"msdos" };
        // SAFETY: plain numbers and arrays of them
        let empty: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: asks for the number only
        let n = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
        // some more, for what is mounted in between
        let mut all = vec![empty; usize::try_from(n).map_err(|_| std::io::Error::last_os_error())? + 16];
        // SAFETY: room for that many bytes
        let n = unsafe { libc::getfsstat(all.as_mut_ptr(), std::mem::size_of_val(&all[..]) as libc::c_int, libc::MNT_NOWAIT) };
        all.truncate(usize::try_from(n).map_err(|_| std::io::Error::last_os_error())?);
        let Some(m) = all.iter().find(|m| is(m)) else { return Ok(None) };
        // SAFETY: as above
        let at = std::ffi::OsStr::from_bytes(unsafe { CStr::from_ptr(m.f_mntonname.as_ptr()) }.to_bytes());
        let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(at)?;
        // it can be gone by now, and this the empty folder it was mounted on, or another drive's
        let mut now = empty;
        // SAFETY: an open descriptor and room for the answer
        if unsafe { libc::fstatfs(f.as_raw_fd(), &mut now) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let ours = is(&now) && f.metadata()?.dev() == std::fs::metadata(path)?.rdev();
        Ok(ours.then(|| Box::new(Folder(f)) as Box<dyn Mounted>))
    }
}
