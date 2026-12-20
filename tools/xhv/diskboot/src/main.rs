// SPDX-License-Identifier: MIT
//! Lab only. The test PC's firmware boots from the network and has no entry for its disk. Served as BOOTX64.EFI, this
//! starts the `\EFI\BOOT\BOOTX64.EFI` of the one volume that holds `\anathema\xkernel`, through its device path, so the
//! loader runs exactly as if the firmware had started it from the disk: its own build, its own files and options.
#![no_std]
#![no_main]
extern crate alloc;

use alloc::vec::Vec;
use core::time::Duration;
use uefi::prelude::*;
use uefi::proto::device_path::{build, DevicePath};
use uefi::proto::media::file::{File, FileAttribute, FileMode};
use uefi::proto::media::fs::SimpleFileSystem;
use uefi::{println, CStr16, Identify};

fn get<P: uefi::proto::ProtocolPointer + ?Sized>(h: Handle) -> uefi::Result<boot::ScopedProtocol<P>> {
    let params = boot::OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None };
    // SAFETY: only read, and nothing disconnects a driver meanwhile; an exclusive open would disconnect the FAT driver
    unsafe { boot::open_protocol::<P>(params, boot::OpenProtocolAttributes::GetProtocol) }
}

fn read(h: Handle, name: &CStr16) -> Option<Vec<u8>> {
    let mut fs = get::<SimpleFileSystem>(h).ok()?;
    let mut f = fs.open_volume().ok()?.open(name, FileMode::Read, FileAttribute::empty()).ok()?.into_regular_file()?;
    let mut out = Vec::new();
    let mut b = [0u8; 4096];
    while out.len() < 1 << 24 {
        match f.read(&mut b).ok()? {
            0 => break,
            n => out.extend_from_slice(&b[..n]),
        }
    }
    Some(out)
}

fn exists(h: Handle, name: &CStr16) -> bool {
    get::<SimpleFileSystem>(h).ok().and_then(|mut fs| fs.open_volume().ok()?.open(name, FileMode::Read, FileAttribute::empty()).ok()).is_some()
}

fn hand_over() -> Result<(), &'static str> {
    // after a network boot the firmware may have connected nothing but the network card
    for &h in boot::locate_handle_buffer(boot::SearchType::AllHandles).map_err(|_| "no handles")?.iter() {
        let _ = boot::connect_controller(h, &[], None, true);
    }
    let vols = boot::locate_handle_buffer(boot::SearchType::ByProtocol(&SimpleFileSystem::GUID)).map_err(|_| "no readable volume at all")?;
    let hits: Vec<Handle> = vols.iter().copied().filter(|&h| exists(h, cstr16!("\\anathema\\xkernel"))).collect();
    println!("lab handover: {} volumes, {} with Anathema on it", vols.len(), hits.len());
    let [h] = hits[..] else { return Err("need exactly one volume with Anathema") };
    let efi = read(h, cstr16!("\\EFI\\BOOT\\BOOTX64.EFI")).ok_or("the volume has no \\EFI\\BOOT\\BOOTX64.EFI")?;
    let cpus = |name: &CStr16| match read(h, name) {
        None => "not there",
        Some(t) if t.windows(5).any(|w| w == b"cpus=") => "has cpus=",
        Some(_) => "no cpus=",
    };
    println!("lab handover: loader on the disk: {} bytes; xargs.txt: {}; xargs-try.txt: {}", efi.len(),
        cpus(cstr16!("\\anathema\\xargs.txt")), cpus(cstr16!("\\anathema\\xargs-try.txt")));
    let dev = get::<DevicePath>(h).map_err(|_| "the volume has no device path")?;
    let mut buf = Vec::new();
    let mut b = build::DevicePathBuilder::with_vec(&mut buf);
    for n in dev.node_iter() {
        b = b.push(&n).map_err(|_| "device path")?;
    }
    let full = b.push(&build::media::FilePath { path_name: cstr16!("\\EFI\\BOOT\\BOOTX64.EFI") }).map_err(|_| "device path")?
        .finalize().map_err(|_| "device path")?;
    let img = boot::load_image(boot::image_handle(), boot::LoadImageSource::FromDevicePath { device_path: full, boot_policy: uefi::proto::BootPolicy::ExactMatch })
        .map_err(|_| "the firmware could not load the disk's loader")?;
    println!("lab handover: starting it");
    boot::stall(Duration::from_secs(2));
    boot::start_image(img).map_err(|_| "the disk's loader came back with an error")
}

#[entry]
fn main() -> Status {
    let r = hand_over();
    println!("LAB HANDOVER STOPPED: {}", r.err().unwrap_or("the disk's loader returned"));
    boot::stall(Duration::from_secs(60));
    Status::LOAD_ERROR
}
