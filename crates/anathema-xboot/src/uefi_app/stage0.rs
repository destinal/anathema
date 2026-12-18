//! Lab first stage (`--features stage0`): the small, rarely changed EFI program on a lab stick. It says hello on
//! the serial links, waits a few seconds for an xconsole client to upload a loader (`xconsole.py load stage1.efi`),
//! and otherwise chains the next loader from the stick. It never boots a kernel and never writes the stick.
//!
//! `\anathema\xstage0` (optional): xconsole settings (`wait=`, `channel=`, `baud=`, `write=`) plus
//! `next=\EFI\anathema\stage1.efi` lines, tried in order. Defaults: wait=3, next = stage1.efi, then xboot.efi.

use super::{com1, image_file_system, xcon};
use alloc::string::String;
use alloc::vec::Vec;
use anathema_xboot::console::cmd::Stage;
use anathema_xboot::console::config::Config;
use core::arch::asm;
use uefi::fs::FileSystem;
use uefi::prelude::*;
use uefi::proto::network::snp::SimpleNetwork;
use uefi::{cstr16, CString16, Identify};

const DEFAULT_NEXT: [&str; 2] = ["\\EFI\\anathema\\stage1.efi", "\\EFI\\anathema\\xboot.efi"];

unsafe fn cf8_read32(bus: u8, dev: u8, func: u8, off: u8) -> u32 {
    let addr = 0x8000_0000u32 | (bus as u32) << 16 | (dev as u32) << 11 | (func as u32) << 8 | (off as u32 & 0xfc);
    let v: u32;
    asm!("out dx, eax", in("dx") 0xcf8u16, in("eax") addr, options(nomem, nostack));
    asm!("in eax, dx", out("eax") v, in("dx") 0xcfcu16, options(nomem, nostack));
    v
}

/// What debug links this machine offers: PCI serial controllers (16550-class) and xHCI controllers with a Debug
/// Capability. Read-only: config space and the xHCI capability registers.
fn links() -> Vec<String> {
    let mut out = Vec::new();
    for bus in 0..=255u8 {
        for dev in 0..32u8 {
            let fns = if unsafe { cf8_read32(bus, dev, 0, 0x0c) } >> 16 & 0x80 != 0 { 8 } else { 1 };
            for func in 0..fns {
                let id = unsafe { cf8_read32(bus, dev, func, 0) };
                if id & 0xffff == 0xffff || id == 0 {
                    continue;
                }
                let class = unsafe { cf8_read32(bus, dev, func, 8) } >> 8;
                let bdf = alloc::format!("{:02x}:{:02x}.{} {:04x}:{:04x}", bus, dev, func, id & 0xffff, id >> 16);
                let bar0 = unsafe { cf8_read32(bus, dev, func, 0x10) };
                if class >> 8 == 0x0700 {
                    let kind = if bar0 & 1 != 0 { alloc::format!("i/o {:#x}", bar0 & !3) } else { alloc::format!("mmio {:#x}", bar0 & !0xf) };
                    out.push(alloc::format!("pci serial {} prog-if {:#04x} bar0 {}", bdf, class & 0xff, kind));
                } else if class == 0x0c0330 {
                    let cmd = unsafe { cf8_read32(bus, dev, func, 4) };
                    let base = if bar0 & 6 == 4 {
                        (bar0 as u64 & !0xf) | (unsafe { cf8_read32(bus, dev, func, 0x14) } as u64) << 32
                    } else {
                        bar0 as u64 & !0xf
                    };
                    if bar0 & 1 != 0 || base == 0 || cmd & 2 == 0 {
                        out.push(alloc::format!("xhci {}: BAR0 not usable", bdf));
                        continue;
                    }
                    let rd = |o: u32| unsafe { core::ptr::read_volatile((base + o as u64) as *const u32) };
                    let xecp = rd(0x10) >> 16;
                    let mut read = |o: u32| rd(o);
                    // the whole extended capability list (id@offset), so a missing DbC is visible as such
                    let mut caps = String::new();
                    let mut off = xecp << 2;
                    for _ in 0..32 {
                        if off == 0 {
                            break;
                        }
                        let h = rd(off);
                        caps.push_str(&alloc::format!(" {}@{:#x}", h & 0xff, off));
                        let next = (h >> 8 & 0xff) << 2;
                        off = if next == 0 { 0 } else { off + next };
                    }
                    let dbc = match anathema_xboot::xhci::xhci_ext_cap(xecp, anathema_xboot::xhci::XHCI_CAP_DBC, &mut read) {
                        Some(off) => alloc::format!("Debug Capability (DbC) at BAR0+{:#x}", off),
                        None => String::from("no Debug Capability"),
                    };
                    // Intel PCH port routing (8-series and later): which USB2 ports xHCI owns, which SuperSpeed are on
                    let route = if id & 0xffff == 0x8086 {
                        let r = |o: u8| unsafe { cf8_read32(bus, dev, func, o) };
                        alloc::format!("; XUSB2PR {:#x}/{:#x} USB3_PSSEN {:#x}/{:#x}", r(0xd0), r(0xd4), r(0xd8), r(0xdc))
                    } else {
                        String::new()
                    };
                    out.push(alloc::format!("xhci {}: {}; ext caps (id@offset):{}{}", bdf, dbc, caps, route));
                } else if class == 0x0c0320 {
                    out.push(alloc::format!("ehci {}", bdf));
                } else if class >> 16 == 0x02 {
                    out.push(alloc::format!("network {} class {:06x}", bdf, class));
                }
            }
        }
    }
    if let Ok(hs) = boot::locate_handle_buffer(boot::SearchType::ByProtocol(&SimpleNetwork::GUID)) {
        for &h in hs.iter() {
            let params = boot::OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None };
            if let Ok(snp) = unsafe { boot::open_protocol::<SimpleNetwork>(params, boot::OpenProtocolAttributes::GetProtocol) } {
                let m = snp.mode();
                let mac = &m.current_address.0[..(m.hw_address_size as usize).min(32)];
                let hex: Vec<String> = mac.iter().map(|b| alloc::format!("{:02x}", b)).collect();
                out.push(alloc::format!("nic mac {} (for netboot.py --mac)", hex.join(":")));
            }
        }
    }
    out
}

fn parse_cfg(text: &[u8]) -> (Config, Vec<String>, bool) {
    let text = String::from_utf8_lossy(text);
    let mut next = Vec::new();
    let mut rest = String::new();
    let mut has_wait = false;
    for line in text.lines() {
        let l = line.split('#').next().unwrap_or("");
        for tok in l.split_whitespace() {
            if let Some(p) = tok.strip_prefix("next=") {
                next.push(String::from(p));
            } else {
                has_wait |= tok.to_ascii_lowercase().starts_with("wait=");
                rest.push_str(tok);
                rest.push(' ');
            }
        }
    }
    (Config::parse(rest.as_bytes()), next, has_wait)
}

pub fn run() -> Status {
    com1("anathema-stage0: hello\n");
    super::con_write(concat!("anathema-stage0: lab first stage, xboot ", env!("CARGO_PKG_VERSION"), "\n"));
    let fs_proto = match image_file_system() {
        Ok(p) => p,
        Err(_) => {
            com1("anathema-stage0: no boot file system\n");
            return Status::LOAD_ERROR;
        }
    };
    let mut fs = FileSystem::new(fs_proto);
    let (mut cfg, mut next, has_wait, from_file) = match fs.read(cstr16!("\\anathema\\xstage0")) {
        Ok(t) => {
            let (c, n, w) = parse_cfg(&t);
            (c, n, w, true)
        }
        Err(_) => (Config::default(), Vec::new(), false, false),
    };
    if !has_wait {
        cfg.wait_s = Some(3);
    }
    if next.is_empty() {
        next = DEFAULT_NEXT.iter().map(|s| String::from(*s)).collect();
    }
    let found = links();
    xcon::init_cfg(&mut fs, cfg, from_file, &[], false);
    for l in &found {
        super::con_write(&alloc::format!("anathema-stage0: {}\n", l));
        com1(&alloc::format!("anathema-stage0: {}\n", l));
    }
    // an upload (LOAD_IMAGE) is started from inside the session; we only get here when nobody sent one, the
    // client said boot, or the uploaded loader returned
    let _ = xcon::stop(Stage::Start, &mut fs, |_| {});
    xcon::handover();
    for path in &next {
        let Ok(p) = CString16::try_from(path.as_str()) else { continue };
        let Ok(data) = fs.read(p.as_ref()) else { continue };
        com1(&alloc::format!("anathema-stage0: chaining {} ({} bytes)\n", path, data.len()));
        let r = xcon::start_image(&data);
        com1(&alloc::format!("anathema-stage0: {}\n", r));
    }
    com1("anathema-stage0: nothing left to chain\n");
    super::con_write("anathema-stage0: nothing left to chain (put a loader at \\EFI\\anathema\\stage1.efi or xboot.efi)\n");
    boot::stall(core::time::Duration::from_secs(10));
    Status::LOAD_ERROR
}
