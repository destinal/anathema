//! Lab network boot, the firmware side (`--features netboot`; see `anathema_xboot::netboot`). Only acts when the
//! firmware loaded this image over PXE: then the payload comes from the same TFTP server, through the firmware's own
//! PXE base code (no NIC driver of ours), and is used only if the lab key signed its manifest.

use super::{com1, con_write};
use alloc::string::String;
use alloc::vec::Vec;
use anathema_xboot::netboot::{self, Overlay};
use uefi::boot;
use uefi::prelude::*;
use uefi::proto::loaded_image::LoadedImage;
use uefi::proto::network::pxe::BaseCode;

const PUBKEY_HEX: &str = env!("XHV_NETBOOT_PUBKEY", "build with XHV_NETBOOT_PUBKEY=<lab ed25519 public key, 64 hex digits>");
const TFTP_GET_FILE_SIZE: u32 = 1;
const TFTP_READ_FILE: u32 = 2;
/// The largest block that fits an Ethernet frame (RFC 2348); the firmware falls back to 512 if the server says no.
const BLOCK: usize = 1468;

/// The front of EFI_PXE_BASE_CODE_PROTOCOL, to call Mtftp with a block size (the uefi crate always passes none).
#[repr(C)]
struct RawPxe {
    revision: u64,
    start: usize,
    stop: usize,
    dhcp: usize,
    discover: usize,
    mtftp: unsafe extern "efiapi" fn(
        this: *mut RawPxe,
        op: u32,
        buffer: *mut u8,
        overwrite: u8,
        size: *mut u64,
        block: *const usize,
        server: *const [u32; 4],
        name: *const u8,
        info: *const u8,
        dont_use_buffer: u8,
    ) -> Status,
}

fn say(s: &str) {
    con_write(s);
    con_write("\n");
    com1(s);
    com1("\n");
}

fn tftp(bc: &mut BaseCode, server: [u8; 4], name: &str, max: u64) -> Result<Vec<u8>, String> {
    let raw = bc as *mut BaseCode as *mut RawPxe;
    let mut ip = [0u32; 4];
    ip[0] = u32::from_ne_bytes(server);
    let mut cname: Vec<u8> = name.as_bytes().to_vec();
    cname.push(0);
    let block = BLOCK;
    let mut size: u64 = 0;
    let st = unsafe {
        ((*raw).mtftp)(raw, TFTP_GET_FILE_SIZE, core::ptr::null_mut(), 0, &mut size, &block, &ip, cname.as_ptr(), core::ptr::null(), 0)
    };
    if st.is_error() {
        return Err(alloc::format!("{}: size query failed: {:?}", name, st));
    }
    if size > max {
        return Err(alloc::format!("{}: {} bytes, more than allowed", name, size));
    }
    let mut buf = alloc::vec![0u8; size as usize];
    let mut got = size;
    let mut st = unsafe {
        ((*raw).mtftp)(raw, TFTP_READ_FILE, buf.as_mut_ptr(), 0, &mut got, &block, &ip, cname.as_ptr(), core::ptr::null(), 0)
    };
    if st.is_error() {
        // some firmware refuses the block size option on reads: once more with the default
        got = size;
        st = unsafe {
            ((*raw).mtftp)(raw, TFTP_READ_FILE, buf.as_mut_ptr(), 0, &mut got, core::ptr::null(), &ip, cname.as_ptr(), core::ptr::null(), 0)
        };
    }
    if st.is_error() {
        return Err(alloc::format!("{}: read failed: {:?}", name, st));
    }
    buf.truncate(got as usize);
    Ok(buf)
}

/// None when this image did not come over PXE (nothing to do) or when anything failed (said on screen and COM1;
/// the stick's files are used then).
pub fn fetch() -> Option<Overlay> {
    let me = boot::image_handle();
    let params = |handle| boot::OpenProtocolParams { handle, agent: me, controller: None };
    let dev = unsafe { boot::open_protocol::<LoadedImage>(params(me), boot::OpenProtocolAttributes::GetProtocol) }.ok()?.device()?;
    let mut bc = unsafe { boot::open_protocol::<BaseCode>(params(dev), boot::OpenProtocolAttributes::GetProtocol) }.ok()?;
    if !bc.mode().started() {
        return None;
    }
    let m = bc.mode();
    let pkt = if m.proxy_offer_received() {
        m.proxy_offer()
    } else if m.pxe_reply_received() {
        m.pxe_reply()
    } else {
        m.dhcp_ack()
    };
    let server = unsafe { pkt.dhcpv4.bootp_si_addr };
    let me_ip = unsafe { m.dhcp_ack().dhcpv4.bootp_yi_addr };
    say(&alloc::format!(
        "netboot: loaded over PXE; this machine {}.{}.{}.{}, lab server {}.{}.{}.{}",
        me_ip[0], me_ip[1], me_ip[2], me_ip[3], server[0], server[1], server[2], server[3]
    ));
    let Some(key) = netboot::parse_pubkey(PUBKEY_HEX) else {
        say("netboot: the built-in lab key is not 64 hex digits; using the stick's files");
        return None;
    };
    let fail = |why: String| {
        say(&alloc::format!("netboot: {}; using the stick's files", why));
        None
    };
    let manifest = match tftp(&mut bc, server, "xhv/manifest.txt", 64 << 10) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    let sig = match tftp(&mut bc, server, "xhv/manifest.sig", 64) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    if let Err(e) = netboot::verify_manifest(&manifest, &sig, &key) {
        return fail(alloc::format!("manifest rejected: {}", e));
    }
    let entries = match netboot::parse_manifest(&manifest) {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    let mut ov = Overlay::default();
    let t0 = unsafe { core::arch::x86_64::_rdtsc() };
    let mut total = 0usize;
    for e in &entries {
        let data = match tftp(&mut bc, server, &e.tftp_path(), e.size) {
            Ok(d) => d,
            Err(err) => return fail(err),
        };
        if !netboot::file_ok(e, &data) {
            return fail(alloc::format!("{}: size or sha512 differs from the manifest", e.name));
        }
        total += data.len();
        ov.files.push((e.esp_path(), data));
    }
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    say(&alloc::format!(
        "netboot: manifest signed by the lab key; {} files, {} bytes, all sha512 ok ({} Mcycles): {}",
        entries.len(),
        total,
        (unsafe { core::arch::x86_64::_rdtsc() } - t0) / 1_000_000,
        names.join(" ")
    ));
    Some(ov)
}
