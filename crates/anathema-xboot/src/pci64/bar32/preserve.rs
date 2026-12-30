// SPDX-License-Identifier: MIT
//! Keep an existing assignment for one test boot. Nothing here enlarges a
//! window or changes the PCI policy requested by the kernel command line.
use super::{functions, route, Bdf, Function, Hop, Pci, Sample, WIDTH, XTX};
use crate::rebar::{self, Config};
use alloc::vec::Vec;

pub fn requested(args: &str, trial_args: bool) -> Result<bool, &'static str> {
    if !cfg!(feature = "xtx-bar32") || !trial_args {
        return Ok(false);
    }
    let values = |name| args.split_whitespace().filter_map(move |s| s.strip_prefix(name));
    if !values("anxbar32keep=").any(|v| v == "1") {
        return Ok(false);
    }
    // init_boot_args has 1023 bytes plus a terminator. A policy hidden
    // beyond that boundary or an embedded NUL never reaches the kernel.
    if args.len() > 1023 || args.bytes().any(|c| !(0x20..=0x7e).contains(&c)) {
        return Err("BAR32 trial arguments must fit the kernel command line as printable ASCII");
    }
    if args
        .split_whitespace()
        .any(|a| matches!(a, "npci" | "anxpci64" | "anxrebar" | "anxbar32keep"))
        || !values("anxbar32keep=").eq(["1"])
        || values("anxrebar=").next().is_some()
    {
        return Err("conflicting or duplicate BAR policy");
    }
    if !values("anxpci64=").eq(["1"]) || !values("npci=").eq(["0x1000"]) {
        return Err("the BAR32 trial requires anxpci64=1 and npci=0x1000");
    }
    Ok(true)
}

/// Restrict this trial to the reference layout. BAR5 is a 32-bit memory
/// window and the selected framebuffer must be wholly above 4 GiB.
pub fn doorbell_end(s: &Sample) -> Result<u64, &'static str> {
    let size = s.bar2_bytes.ok_or("no unique supported XTX BAR2 size")?;
    let end = s.bar2.checked_add(size).ok_or("XTX BAR2 overflow")?;
    if s.bar2 < 1 << 32
        || s.bar2 % size != 0
        || size > rebar::MACOS_MAX
        || (s.bar2 < s.base + WIDTH && s.base < end)
        || s.bridges.iter().any(|&(_, lo, hi)| lo > s.bar2 || hi < end - 1)
    {
        return Err("XTX doorbells outside the validated bridge route");
    }
    Ok(end)
}

/// Skip the entire validated function, including its doorbells. Never
/// silently substitute a different 744c or act on a replacement at this BDF.
pub fn skip(keep: &Sample, at: Bdf, id: u32) -> Result<bool, &'static str> {
    if (at == keep.card) != (id == XTX) {
        return Err("XTX identity changed");
    }
    Ok(at == keep.card)
}

pub fn picture_bytes(width: usize, height: usize, stride: usize) -> Option<u64> {
    if width == 0 || height == 0 || width > stride {
        return None;
    }
    let row = u32::try_from(stride).ok()?.checked_mul(4)?;
    Some(u64::from(row) * u64::from(u32::try_from(height).ok()?))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Display {
    card: Bdf,
    route: Vec<Hop>,
    bytes: u64,
}

/// The selected GOP's own PCI handle identifies the card. Its framebuffer
/// length bounds the picture, not the size of the device's memory.
pub fn display(
    pci: &mut dyn Pci,
    first: u8,
    last: u8,
    keep: &Sample,
    location: (usize, usize, usize, usize),
    framebuffer: (u64, u64),
    bytes: u64,
) -> Result<Display, &'static str> {
    let (segment, bus, dev, function) = location;
    if segment != 0 || !(usize::from(first)..=usize::from(last)).contains(&bus) || dev > 31 || function != 0 {
        return Err("invalid GOP PCI location");
    }
    let card = (bus as u8, dev as u8, function as u8);
    let all = functions(pci, first, last);
    let mut igpus = all.iter().map(|e| e.0).filter(|&at| pci.read32(at, 0) == 0x13c01002);
    if igpus.next() != Some(card) || igpus.next().is_some() {
        return Err("the selected GOP must be on the only Radeon 610M");
    }
    let mut c = Function(pci, card);
    let command = c.read32(4) as u16;
    if !rebar::is_display(&mut c) || command == u16::MAX || command & 2 == 0 || c.read32(0x10) & 15 != 12 {
        return Err("610M BAR0 is not an enabled 64-bit prefetchable window");
    }
    let (base, used) = framebuffer;
    let end = base.checked_add(bytes).ok_or("GOP range overflow")?;
    if base == 0 || used == 0 || used > bytes || base != rebar::bar_base(&mut c, 0) {
        return Err("the complete picture must start at 610M BAR0 and fit the GOP buffer");
    }
    let doorbell_end = doorbell_end(keep)?;
    if base < 1 << 32 || (base < keep.base + WIDTH && keep.base < end) || (base < doorbell_end && keep.bar2 < end) {
        return Err("GOP conflicts with the XTX");
    }
    let route = route(pci, &all, first, card, base, end)?;
    Ok(Display { card, route, bytes })
}
