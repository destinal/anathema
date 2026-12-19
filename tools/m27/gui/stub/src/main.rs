//! The installer image as one EFI program, for a USB stick (`EFI/BOOT/BOOTX64.EFI`) and for network boot (the
//! file a PXE server hands out). It carries three sections that image/mkefi.py adds: `.linux` (the kernel, itself
//! an EFI program), `.initrd` (the initramfs) and `.cmdline` (the kernel command line).
//!
//! What it does: builds the command line (the built-in one, then `\anathema\cmdline.txt` from the volume it was
//! started from, if there is one, then its own load options), offers the initramfs to the kernel through the
//! LoadFile2 protocol on Linux's initrd device path, loads the kernel from memory and starts it.
//!
//! `anathema.boot=fs` or `anathema.boot=net` is added so the system knows whether there is a stick to look for.
//! Secure Boot is not supported: the kernel is loaded with LoadImage, which a locked firmware refuses (Anathema's
//! own loader is unsigned too, so the installed system needs Secure Boot off anyway).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::fmt::Write;
use uefi::boot::{self, LoadImageSource};
use uefi::prelude::*;
use uefi::proto::loaded_image::LoadedImage;
use uefi::{guid, Guid};

const DEVICE_PATH: Guid = guid!("09576e91-6d3f-11d2-8e39-00a0c969723b");
const LOAD_FILE2: Guid = guid!("4006c0c1-fcb3-403e-996d-4a6c8724e06d");

/// A vendor media node with Linux's initrd GUID (5568e427-68fc-4f3d-ac74-ca555231cc68), then the end node.
static INITRD_PATH: [u8; 24] = [0x04, 0x03, 0x14, 0x00, 0x27, 0xe4, 0x68, 0x55, 0xfc, 0x68, 0x3d, 0x4f, 0xac, 0x74, 0xca, 0x55, 0x52, 0x31, 0xcc, 0x68, 0x7f, 0xff, 0x04, 0x00];

#[repr(C)]
struct LoadFile2 {
    load_file: unsafe extern "efiapi" fn(this: *mut LoadFile2, path: *const c_void, boot_policy: u8, size: *mut usize, buffer: *mut c_void) -> Status,
}

static mut INITRD: (*const u8, usize) = (core::ptr::null(), 0);
static mut PROTOCOL: LoadFile2 = LoadFile2 { load_file: initrd_load };

/// The kernel asks for the initramfs: first for its size (a null or too small buffer), then for the bytes.
unsafe extern "efiapi" fn initrd_load(_this: *mut LoadFile2, _path: *const c_void, boot_policy: u8, size: *mut usize, buffer: *mut c_void) -> Status {
    if boot_policy != 0 {
        return Status::UNSUPPORTED;
    }
    if size.is_null() {
        return Status::INVALID_PARAMETER;
    }
    let (data, len) = unsafe { INITRD };
    if buffer.is_null() || unsafe { *size } < len {
        unsafe { *size = len };
        return Status::BUFFER_TOO_SMALL;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(data, buffer.cast::<u8>(), len);
        *size = len;
    }
    Status::SUCCESS
}

fn say(text: &str) {
    uefi::system::with_stdout(|out| {
        let _ = out.write_str("anathema: ");
        let _ = out.write_str(text);
        let _ = out.write_str("\r\n");
    });
}

/// Kernel arguments for PCs that freeze or do not come up with the usual ones: a keyboard controller that is not
/// where the firmware says, PCIe power saving that hangs a device, an NVMe drive that does not wake from its deepest
/// sleep. `anathema.safe` tells the installer it was started this way.
const SAFE: &str = "i8042.nopnp i8042.reset pcie_aspm=off nvme_core.default_ps_max_latency_us=0 anathema.safe";

/// Says the installer is starting and gives a second and a half to ask for safe mode with the S key.
fn safe_mode_asked() -> bool {
    uefi::system::with_stdout(|out| {
        let _ = out.write_str("\r\nStarting the Anathema installer...  (press S now for safe mode, if it did not start last time)\r\n");
    });
    for _ in 0..15 {
        let key = uefi::system::with_stdin(|input| input.read_key().ok().flatten());
        if let Some(uefi::proto::console::text::Key::Printable(c)) = key {
            if matches!(char::from(c), 's' | 'S') {
                say("safe mode");
                return true;
            }
        }
        boot::stall(core::time::Duration::from_millis(100));
    }
    false
}

/// A section of this program, as it lies in memory.
fn section<'a>(image: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    let u16_at = |o: usize| image.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let u32_at = |o: usize| image.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let pe = u32_at(0x3c)?;
    if image.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let count = u16_at(pe + 6)?;
    let table = pe + 24 + u16_at(pe + 20)?;
    for i in 0..count {
        let h = table + i * 40;
        let n = image.get(h..h + 8)?;
        let end = n.iter().position(|&b| b == 0).unwrap_or(8);
        if &n[..end] == name {
            let (size, at) = (u32_at(h + 8)?, u32_at(h + 12)?);
            return image.get(at..at + size);
        }
    }
    None
}

#[entry]
fn main() -> Status {
    let me = boot::image_handle();
    let (base, size, device, options) = {
        let Ok(li) = boot::open_protocol_exclusive::<LoadedImage>(me) else {
            say("cannot look at the program that was started");
            return Status::LOAD_ERROR;
        };
        // load options given to us (a boot manager entry, a shell): text in UTF-16
        let options: Option<String> = li.load_options_as_bytes().map(|b| char::decode_utf16(b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0)).map(|c| c.unwrap_or(' ')).collect());
        (li.info().0.cast::<u8>(), li.info().1 as usize, li.device(), options)
    };
    let image = unsafe { core::slice::from_raw_parts(base, size) };
    let Some(linux) = section(image, b".linux") else {
        say("this file carries no kernel (it is the bare stub: image/mkefi.py adds it)");
        boot::stall(core::time::Duration::from_secs(10));
        return Status::LOAD_ERROR;
    };

    // the command line: built in, then the stick's own file, then what the firmware passed
    let mut cmdline = String::new();
    if let Some(c) = section(image, b".cmdline") {
        cmdline.push_str(core::str::from_utf8(c.split(|&b| b == 0).next().unwrap_or_default()).unwrap_or_default().trim());
    }
    let mut from_volume = false;
    if device.is_some() {
        if let Ok(fs) = boot::get_image_file_system(me) {
            from_volume = true;
            let mut fs = uefi::fs::FileSystem::new(fs);
            if let Ok(bytes) = fs.read(cstr16!("\\anathema\\cmdline.txt")) {
                // one or more lines of kernel arguments; lines that start with # are notes
                for line in core::str::from_utf8(&bytes).unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
                    cmdline.push(' ');
                    cmdline.push_str(line);
                }
            }
        }
    }
    cmdline.push_str(if from_volume { " anathema.boot=fs" } else { " anathema.boot=net" });
    // safe mode: asked for with a key now, unless the command line asks for it already (a file made for it)
    if !cmdline.contains("anathema.safe") && safe_mode_asked() {
        cmdline.push(' ');
        cmdline.push_str(SAFE);
    }
    if let Some(o) = options.filter(|o| !o.trim().is_empty()) {
        cmdline.push(' ');
        cmdline.push_str(o.trim());
    }

    // the initramfs, where the kernel's own EFI code looks for it
    if let Some(initrd) = section(image, b".initrd") {
        unsafe {
            INITRD = (initrd.as_ptr(), initrd.len());
            let handle = match boot::install_protocol_interface(None, &DEVICE_PATH, INITRD_PATH.as_ptr().cast()) {
                Ok(h) => h,
                Err(_) => {
                    say("cannot offer the initramfs to the kernel");
                    return Status::LOAD_ERROR;
                }
            };
            if boot::install_protocol_interface(Some(handle), &LOAD_FILE2, (&raw const PROTOCOL).cast()).is_err() {
                say("cannot offer the initramfs to the kernel");
                return Status::LOAD_ERROR;
            }
        }
    }

    let kernel = match boot::load_image(me, LoadImageSource::FromBuffer { buffer: linux, file_path: None }) {
        Ok(k) => k,
        Err(e) => {
            say(if e.status() == Status::SECURITY_VIOLATION || e.status() == Status::ACCESS_DENIED { "the firmware refused to start the kernel: turn Secure Boot off in the firmware setup" } else { "the firmware could not load the kernel" });
            boot::stall(core::time::Duration::from_secs(15));
            return e.status();
        }
    };
    // the kernel reads its command line from its load options, as UTF-16; they must outlive this function
    let wide: Vec<u16> = cmdline.encode_utf16().chain([0]).collect();
    let wide = wide.leak();
    match boot::open_protocol_exclusive::<LoadedImage>(kernel) {
        Ok(mut li) => unsafe { li.set_load_options(wide.as_ptr().cast(), (wide.len() * 2) as u32) },
        Err(_) => say("cannot pass the command line to the kernel; starting it without"),
    }
    match boot::start_image(kernel) {
        Ok(()) => Status::SUCCESS,
        Err(e) => {
            say("the kernel did not start");
            boot::stall(core::time::Duration::from_secs(15));
            e.status()
        }
    }
}
