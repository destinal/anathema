// SPDX-License-Identifier: MIT
//! Optional loader evidence for the 32 GiB XTX comparison. The existing PCI
//! survey and ReBAR policy are independent. Never size a BAR here, as sizing
//! temporarily changes the configuration we want to observe.
use super::{functions, Bdf, Function, Pci};
use crate::rebar::{self, Config};
use alloc::{format, string::String, vec::Vec};

pub(super) const WIDTH: u64 = 1 << 35;
const XTX: u32 = 0x744c1002;

pub fn requested(args: &str) -> bool {
    let mut values = args.split_whitespace().filter_map(|a| a.strip_prefix("anxbar32log="));
    values.next() == Some("1") && values.next().is_none()
}

#[derive(Debug, PartialEq, Eq)]
pub struct Sample {
    pub(super) card: Bdf,
    pub(super) base: u64,
    bridges: Vec<(Bdf, u64, u64)>,
    command: u16,
    bar2: u64,
    pub(super) bar2_bytes: Option<u64>,
    bar5: u32,
    attributes: (u32, u32),
}

fn windows(c: &mut dyn Config) -> Result<(u64, Option<u64>), &'static str> {
    // Match the C8 board used for the reference measurement. A shared PCI
    // device ID alone does not identify an XTX.
    if c.read32(0) != XTX || !rebar::is_display(c) || c.read32(8) as u8 != 0xc8 || c.read32(0x2c) != 0x79011eae {
        return Err("unexpected 744c function, revision or subsystem");
    }
    let at = rebar::find_ext_cap(c, rebar::EXT_CAP_REBAR).ok_or("no ReBAR capability")?;
    if at > 0xff4 {
        return Err("short ReBAR header");
    }
    let count = ((c.read32(at + 8) >> 5) & 7) as u16;
    if !(1..=6).contains(&count) || at + 4 + count * 8 > 4096 {
        return Err("invalid ReBAR length");
    }
    let mut seen = false;
    let mut doorbells = None;
    let mut seen_bar2 = false;
    for i in 0..count {
        let offset = at + 8 + i * 8;
        let control = c.read32(offset);
        if control & 7 > 5 {
            return Err("invalid ReBAR index");
        }
        // Logging can describe boards without a BAR2 size. Preservation
        // needs a unique, supported doorbell range to exclude from the GOP.
        if control & 7 == 2 {
            let code = (control >> 8) & 63;
            let sizes = c.read32(offset - 4);
            doorbells = if !seen_bar2 && sizes != u32::MAX && code < 28 && sizes & (1 << (4 + code)) != 0 {
                Some(1u64 << (20 + code))
            } else {
                None
            };
            seen_bar2 = true;
        }
        if control & 7 != 0 {
            continue;
        }
        let sizes = c.read32(offset - 4);
        if seen || sizes == u32::MAX || sizes & (1 << 19) == 0 || (control >> 8) & 63 != 15 {
            return Err("BAR0 is not one supported 32 GiB allocation");
        }
        seen = true;
    }
    let low = c.read32(0x10);
    let base = (u64::from(c.read32(0x14)) << 32) | u64::from(low & !15);
    if !seen || low & 15 != 12 || base == 0 || base % WIDTH != 0 || base.checked_add(WIDTH).is_none() {
        return Err("missing or invalid 64-bit prefetchable BAR0");
    }
    Ok((base, doorbells))
}

pub fn sample(pci: &mut dyn Pci, first: u8, last: u8) -> Result<Sample, &'static str> {
    let all = functions(pci, first, last);
    let mut matches = all.iter().map(|f| f.0).filter(|&at| pci.read32(at, 0) == XTX);
    let card = matches.next().ok_or("no 1002:744c")?;
    if matches.next().is_some() {
        return Err("multiple 1002:744c functions");
    }
    let mut c = Function(pci, card);
    let (base, bar2_bytes) = windows(&mut c)?;
    let command = c.read32(4) as u16;
    if command == u16::MAX || command & 2 == 0 {
        return Err("XTX memory decode unavailable");
    }
    let low = c.read32(0x18);
    let high = c.read32(0x1c);
    let reg = c.read32(0x24);
    let bar2 = (u64::from(high) << 32) | u64::from(low & !15);
    let bar5 = reg & !15;
    if low & 7 != 4
        || high == u32::MAX
        || reg & 7 != 0
        || bar2 == 0
        || bar5 == 0
        || (base..base + WIDTH).contains(&bar2)
        || bar2 == u64::from(bar5)
    {
        return Err("inconsistent XTX configuration");
    }

    let bridges = route(pci, &all, first, card, base, base + WIDTH)?;
    Ok(Sample {
        card,
        base,
        bridges,
        command,
        bar2,
        bar2_bytes,
        bar5,
        attributes: (low & 15, reg & 15),
    })
}

type Hop = (Bdf, u64, u64);

fn route(
    pci: &mut dyn Pci,
    all: &[(Bdf, bool)],
    first: u8,
    card: Bdf,
    base: u64,
    end: u64,
) -> Result<Vec<Hop>, &'static str> {
    // Follow secondary buses toward the root, checking the complete inclusive
    // range at each hop. Strictly decreasing bus numbers bound the walk.
    let mut bridges = Vec::new();
    let mut bus = card.0;
    while bus > first {
        let mut parent = None;
        for &(at, bridge) in all {
            if !bridge || pci.read32(at, 8) >> 16 != 0x0604 {
                continue;
            }
            let buses = pci.read32(at, 0x18);
            if (buses >> 8) as u8 != bus {
                continue;
            }
            if parent.is_some() || at.0 >= bus || buses as u8 != at.0 || ((buses >> 16) as u8) < card.0 {
                return Err("ambiguous or invalid upstream bridge");
            }
            let win = pci.read32(at, 0x24);
            let lo = (u64::from(pci.read32(at, 0x28)) << 32) | (u64::from(win & 0xfff0) << 16);
            let upper = pci.read32(at, 0x2c);
            if upper == u32::MAX {
                return Err("unreadable bridge limit");
            }
            let hi = (u64::from(upper) << 32) | u64::from(win & 0xfff00000) | 0xfffff;
            let cmd = pci.read32(at, 4) as u16;
            if cmd == u16::MAX || cmd & 2 == 0 || win & 0xf000f != 0x10001 || lo > base || hi < end - 1 {
                return Err("bridge does not forward the full range");
            }
            parent = Some((at, lo, hi));
        }
        let (at, lo, hi) = parent.ok_or("missing upstream bridge")?;
        bridges.push((at, lo, hi));
        bus = at.0;
    }
    if bridges.is_empty() {
        return Err("no upstream bridge evidence");
    }
    Ok(bridges)
}

pub mod preserve;

pub fn report(
    before: Result<Sample, &'static str>,
    after: Result<Sample, &'static str>,
    fb: Option<(u64, u64)>,
) -> String {
    let s = match before {
        Ok(s) => s,
        Err(reason) => return format!("BAR32 failed before PCI survey: {reason}\n"),
    };
    let (b, d, f) = s.card;
    let mut text = format!(
        "BAR32 preflight {b:02x}:{d:02x}.{f} 1002:744c BAR0 base={:#x} bytes={WIDTH} code=15 bridges={:x?}\n",
        s.base, s.bridges
    );
    let separate = fb.is_some_and(|(addr, len)| {
        addr != 0
            && len != 0
            && addr
                .checked_add(len)
                .is_some_and(|end| end <= s.base || addr >= s.base + WIDTH)
    });
    match after {
        Err(reason) => text += &format!("BAR32 failed at readback: {reason}\n"),
        Ok(now) if s != now => text += "BAR32 failed: assignment, route or configuration changed\n",
        Ok(_) if !separate => text += "BAR32 failed: missing or overlapping boot framebuffer\n",
        Ok(_) => {
            text += &format!(
                "XTX config command={:#x} memory_decode={} BAR2={:#x} BAR5={:#x}\n",
                s.command,
                s.command & 2 != 0,
                s.bar2,
                s.bar5
            );
            text += &format!(
                "rebar {b:02x}:{d:02x}.{f} 1002:744c: BAR0 preserved 32768 MiB at {:#x} (BAR32)\n",
                s.base
            );
            text += "BAR32 final readback OK before ExitBootServices\n";
        }
    }
    text
}
