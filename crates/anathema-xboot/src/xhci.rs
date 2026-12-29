// SPDX-License-Identifier: MIT
//! xHCI controllers with a single interrupt vector. Apple's AppleUSBXHCI sets up eight interrupters and puts transfer
//! events on interrupters 1 to 7. With one MSI vector and at most one MSI-X entry (AMD Krackan, Ryzen AI 300), only
//! interrupter 0 signals, so every transfer completion waits for the next MFINDEX wrap event on interrupter 0, every
//! 2.048 s. The INTx pin ORs all interrupters, so on such controllers the loader makes the driver take INTx.

/// Whether to patch: some xHCI has a single vector and none has more. The patch changes the shared driver code, so
/// every controller takes INTx, which can be far slower on ones with more vectors (an A520 board with a GTX 1650:
/// one-vector USB-C xHCI on the GPU, 8-vector chipset and CPU ones).
pub fn intx_wanted(vectors: &[u32]) -> bool {
    vectors.contains(&1) && vectors.iter().all(|&n| n <= 1)
}

/// ECAM base, first and last bus of PCI segment 0 from an MCFG table
pub fn mcfg_segment0(mcfg: &[u8]) -> Option<(u64, u8, u8)> {
    mcfg.get(44..)?.chunks_exact(16).find_map(|e| {
        let segment = u16::from_le_bytes([e[8], e[9]]);
        (segment == 0).then(|| (u64::from_le_bytes(e[..8].try_into().unwrap()), e[10], e[11]))
    })
}

pub const fn cfg_addr(ecam: u64, first_bus: u8, bus: u8, dev: u8, func: u8) -> u64 {
    ecam + (((bus - first_bus) as u64) << 20) + ((dev as u64) << 15) + ((func as u64) << 12)
}

/// Interrupt vectors a function can get through MSI or MSI-X, from its config space (at least 256 bytes)
pub fn msi_vectors(cfg: &[u8]) -> u32 {
    let r16 = |o: usize| u16::from_le_bytes([cfg[o], cfg[o + 1]]);
    if cfg.len() < 0x100 || r16(6) & 0x10 == 0 {
        return 0;
    }
    let mut best = 0;
    let mut p = cfg[0x34] as usize & 0xfc;
    for _ in 0..48 {
        if p < 0x40 || p > 0xfc {
            break;
        }
        match cfg[p] {
            0x05 => best = best.max(1 << (r16(p + 2) >> 1 & 7).min(5)),
            0x11 => best = best.max((r16(p + 2) & 0x7ff) as u32 + 1),
            _ => {}
        }
        p = cfg[p + 1] as usize & 0xfc;
    }
    best
}

/// Bus, device, function and config space of every xHCI (class 0c0330) in the ECAM window
///
/// # Safety
/// The window must be mapped, as it is while boot services run.
pub unsafe fn functions(ecam: u64, first: u8, last: u8) -> impl Iterator<Item = (u8, u8, u8, &'static [u8])> {
    (first..=last)
        .flat_map(move |b| (0..32u8).flat_map(move |d| (0..8u8).map(move |f| (b, d, f))))
        .map(move |(b, d, f)| (b, d, f, core::slice::from_raw_parts(cfg_addr(ecam, first, b, d, f) as *const u8, 0x100)))
        .filter(|(.., c)| c[..4] != [0xff; 4] && c[9..12] == [0x30, 0x03, 0x0c])
}

/// The whole config space of every network card (class 02) in the ECAM window
///
/// # Safety
/// The window must be mapped, as it is while boot services run.
pub unsafe fn network_cards(ecam: u64, first: u8, last: u8) -> impl Iterator<Item = &'static [u8]> {
    (first..=last)
        .flat_map(move |b| (0..32u8).flat_map(move |d| (0..8u8).map(move |f| cfg_addr(ecam, first, b, d, f))))
        .filter(|&at| core::ptr::read_volatile(at as *const u32) != u32::MAX && core::ptr::read_volatile((at + 11) as *const u8) == 2)
        .map(|at| core::slice::from_raw_parts(at as *const u8, 0x1000))
}

// ---- usb ownership handoff: take the controllers from the firmware's smm legacy support before the kernel starts ----

const BIOS_OWNED: u32 = 1 << 16;
const OS_OWNED: u32 = 1 << 24;
/// RW1C status bits 29-31 of USBLEGCTLSTS
const LEGCTL_STATUS: u32 = 7 << 29;
/// USBLEGCTLSTS enables of an xHCI: USB SMI (0), host system error (4), OS ownership change (13), pci command (14), bar (15)
const XHCI_SMI_ENABLES: u32 = 1 | 1 << 4 | 7 << 13;
/// USBLEGCTLSTS enables of an EHCI: bits 0-5 and 13-15
const EHCI_SMI_ENABLES: u32 = 0x3f | 7 << 13;

/// Intel PCH xHCIs that start with their ports routed to EHCI: Panther Point, Lynx Point (H, LP), Wildcat Point (H, LP)
pub fn is_intel_pch_xhci(vendor: u16, device: u16) -> bool {
    vendor == 0x8086 && matches!(device, 0x1e31 | 0x8c31 | 0x9c31 | 0x8cb1 | 0x9cb1)
}

/// USBLEGCTLSTS with the SMI enables cleared and the status bits set so that writing it clears them
pub fn legctl_cleared(v: u32, enables: u32) -> u32 {
    (v & !enables) | LEGCTL_STATUS
}

/// Offset of USB Legacy Support (ext cap id 1) in the xHCI extended capabilities, `read` fetching the dword at an
/// offset from BAR0. `xecp` is HCCPARAMS1 bits 31:16 (in dwords).
pub fn xhci_legacy_cap(xecp: u32, read: &mut dyn FnMut(u32) -> u32) -> Option<u32> {
    let mut off = xecp << 2;
    if off == 0 {
        return None;
    }
    for _ in 0..64 {
        let h = read(off);
        if h & 0xff == 1 {
            return Some(off);
        }
        let next = (h >> 8 & 0xff) << 2;
        if next == 0 {
            return None;
        }
        off += next;
    }
    None
}

/// Offset of USB Legacy Support (cap id 1) in the EHCI capability list in pci config space, from `eecp` (HCCPARAMS 15:8)
pub fn ehci_legacy_cap(eecp: u32, read: &mut dyn FnMut(u32) -> u32) -> Option<u32> {
    let mut off = eecp;
    for _ in 0..48 {
        if off < 0x40 || off > 0xfc {
            return None;
        }
        let h = read(off & !3);
        if h & 0xff == 1 {
            return Some(off & !3);
        }
        off = h >> 8 & 0xff;
    }
    None
}

unsafe fn rd32(a: u64) -> u32 {
    core::ptr::read_volatile(a as *const u32)
}
unsafe fn wr32(a: u64, v: u32) {
    core::ptr::write_volatile(a as *mut u32, v)
}

/// Ask the firmware for ownership at the legacy support dword at `cap` (mmio for xHCI, config space for EHCI), wait up
/// to 1 s for it to let go, force it if not, then silence the SMI enables.
unsafe fn take_ownership(
    cap: u64,
    enables: u32,
    stall_us: &dyn Fn(usize),
    log: &mut dyn FnMut(&str),
    name: &str,
) {
    use alloc::format;
    let sup = rd32(cap);
    let ctl = rd32(cap + 4);
    log(&format!("{}: legacy support {:#010x} control {:#010x}", name, sup, ctl));
    wr32(cap, sup | OS_OWNED);
    let mut waited_ms = 0u32;
    while rd32(cap) & BIOS_OWNED != 0 && waited_ms < 1000 {
        stall_us(1000);
        waited_ms += 1;
    }
    if rd32(cap) & BIOS_OWNED != 0 {
        wr32(cap, rd32(cap) & !BIOS_OWNED | OS_OWNED);
        log(&format!("{}: firmware kept ownership for {} ms, forced bios-owned clear", name, waited_ms));
    } else {
        log(&format!("{}: firmware released ownership after {} ms", name, waited_ms));
    }
    wr32(cap + 4, legctl_cleared(rd32(cap + 4), enables));
    log(&format!("{}: after: legacy support {:#010x} control {:#010x}", name, rd32(cap), rd32(cap + 4)));
}

/// The xHCIs `usb_handoff` found, for `stop_and_reset` once boot services, and with them the allocator, are gone
#[derive(Default)]
pub struct Xhcis {
    base: [u64; 16],
    n: usize,
    selected: Option<Selected>,
}

// For an explicitly selected controller only. Firmware can turn off memory
// decoding in ExitBootServices while leaving the BAR assigned.
struct Selected {
    cfg: u64,
    id: u32,
    bar: u32,
    caps: u32,
    hcc: u32,
    legacy: Option<u32>,
}

impl Xhcis {
    fn push(&mut self, base: u64) {
        if self.n < self.base.len() {
            self.base[self.n] = base;
            self.n += 1;
        }
    }
    pub fn bases(&self) -> &[u64] {
        &self.base[..self.n]
    }

    /// Reset one of the bases returned by this handoff. No allocations or EFI calls.
    ///
    /// # Safety
    /// ExitBootServices must have returned, with ECAM and BAR mappings still
    /// valid and no other code accessing the controller.
    pub unsafe fn reset_at(&self, base: u64, wait_us: &dyn Fn(u32), trace: &dyn Fn(&str, u32)) -> Stopped {
        self.reset_with_writes(base, wait_us, trace, |p, v| core::ptr::write_volatile(p, v))
    }

    // A write to the command register may not stick. Test that case with
    // the same volatile readbacks and ordering as the firmware path.
    unsafe fn reset_with_writes(
        &self, base: u64, wait_us: &dyn Fn(u32), trace: &dyn Fn(&str, u32), mut write: impl FnMut(*mut u16, u16),
    ) -> Stopped {
        if !self.bases().contains(&base) {
            return Stopped::Gone;
        }
        let Some(sel) = &self.selected else {
            return stop_and_reset_at(base, wait_us);
        };
        let c = sel.cfg;
        let matches = || {
            rd32(c) == sel.id
                && rd32(c + 8) >> 8 == 0x0c0330
                && rd32(c + 0x10) == sel.bar
                && (sel.bar & 6 != 4 || rd32(c + 0x14) == (base >> 32) as u32)
        };
        if !matches() {
            return Stopped::Gone;
        }
        // Use 16-bit writes. Writing the status half of this dword can clear
        // errors. Never turn bus mastering on. Skip an inconsistent combination.
        let command = (c + 4) as *mut u16;
        let saved = core::ptr::read_volatile(command);
        trace("command", saved as u32);
        if saved == u16::MAX || saved & 6 == 4 {
            return Stopped::Gone;
        }
        let enable = saved & 2 == 0;
        if enable {
            write(command, saved | 2);
        }
        let live = core::ptr::read_volatile(command);
        trace("decode", live as u32);
        let result = if live == (saved | 2) && matches() {
            let caps = rd32(base);
            trace("cap", caps);
            let owned = || sel.legacy.is_none_or(|off| rd32(base + off as u64) & (BIOS_OWNED | OS_OWNED) == OS_OWNED);
            if caps == sel.caps && rd32(base + 0x10) == sel.hcc && owned() {
                let op = base + (caps & 255) as u64;
                let cmd = rd32(op);
                let sts = rd32(op + 4);
                trace("usbcmd", cmd);
                trace("usbsts", sts);
                if cmd & USBCMD_HCRST == 0 && sts & USBSTS_CNR == 0 {
                    stop_and_reset_at(base, wait_us)
                } else {
                    Stopped::Gone
                }
            } else {
                Stopped::Gone
            }
        } else {
            Stopped::Gone
        };
        if enable {
            // A different function must not receive the saved command.
            // Losing the device also means restoration cannot be verified.
            if !matches() {
                trace("restore-skipped", saved as u32);
                return Stopped::Gone;
            }
            write(command, saved);
            let restored = core::ptr::read_volatile(command);
            trace("restored", restored as u32);
            if restored != saved {
                return Stopped::Gone;
            }
        }
        result
    }
}

/// Select the controllers before ExitBootServices. Restricting the reset to one
/// xHCI avoids resetting a keyboard attached to a different controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset<'a> {
    Off,
    All,
    One(&'a str),
}

pub fn reset_request(args: &str) -> Reset<'_> {
    let mut choices = args.split_whitespace().filter_map(|a| match a {
        "anxusbreset" => Some(""),
        _ => a.strip_prefix("anxusbreset="),
    });
    match (choices.next(), choices.next()) {
        (Some("1"), None) => Reset::All,
        (Some(value), None) if value.len() == 17 => Reset::One(value),
        _ => Reset::Off,
    }
}

impl Reset<'_> {
    /// Match an exact segment-zero BB:DD.F@VVVV:DDDD. A controller can move
    /// when a PCI card is added, so its address alone is not enough.
    pub fn selects(self, (b, d, f): (u8, u8, u8), vendor: u16, device: u16) -> bool {
        match self {
            Reset::Off => false,
            Reset::All => true,
            Reset::One(s) => s.eq_ignore_ascii_case(&alloc::format!("{b:02x}:{d:02x}.{f}@{vendor:04x}:{device:04x}")),
        }
    }
}

/// How `stop_and_reset` left a controller
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    Reset,
    /// it never said that it halted, so it was not reset
    Running,
    /// halted, but the reset did not finish in time
    ResetPending,
    /// unsafe to access, gone, or invalid register layout
    Gone,
}

const USBCMD_RS: u32 = 1;
const USBCMD_HCRST: u32 = 1 << 1;
const USBSTS_HCH: u32 = 1;
const USBSTS_CNR: u32 = 1 << 11;

/// Halt an xHCI and reset it, so that it forgets the firmware's rings and contexts. Their memory belongs to the kernel
/// after exit_boot_services, seconds before AppleUSBXHCI resets the controller. Firmware halts it, which should be
/// enough, but QEMU's keeps writing the context of an endpoint whose device has news (a mouse moved, a network
/// adapter's link report): that overwrote the kernel's list of free pages at every start.
/// `rd` and `wr` take offsets from BAR0.
pub fn stop_and_reset(rd: &dyn Fn(u32) -> u32, wr: &dyn Fn(u32, u32), wait_us: &dyn Fn(u32)) -> Stopped {
    let caps = rd(0);
    let cmd = caps & 0xff;
    if cmd < 0x20 || cmd & 3 != 0 {
        return Stopped::Gone;
    }
    let sts = cmd + 4;
    // An inaccessible controller can disappear between any two reads.
    // All ones must never count as halted or feed a read-modify-write.
    let read = |offset| {
        let value = rd(offset);
        (value != u32::MAX).then_some(value)
    };
    let until = |ms: u32, done: &dyn Fn() -> Option<bool>| {
        for _ in 0..ms {
            if done()? {
                return Some(true);
            }
            wait_us(1000);
        }
        done()
    };
    let Some(command) = read(cmd) else { return Stopped::Gone };
    wr(cmd, command & !USBCMD_RS);
    match until(32, &|| Some(read(sts)? & USBSTS_HCH != 0)) {
        None => return Stopped::Gone,
        Some(false) => return Stopped::Running,
        Some(true) => {}
    }
    let Some(command) = read(cmd) else { return Stopped::Gone };
    wr(cmd, command | USBCMD_HCRST);
    // Intel's hang the machine when their registers are read in the first millisecond of a reset
    wait_us(1000);
    match until(1000, &|| Some(read(cmd)? & USBCMD_HCRST == 0 && read(sts)? & USBSTS_CNR == 0)) {
        Some(true) => Stopped::Reset,
        Some(false) => Stopped::ResetPending,
        None => Stopped::Gone,
    }
}

/// `stop_and_reset` for the controller with BAR0 at `base`
///
/// # Safety
/// The BAR must be mapped and nothing else may be using the controller.
pub unsafe fn stop_and_reset_at(base: u64, wait_us: &dyn Fn(u32)) -> Stopped {
    stop_and_reset(&|o| rd32(base + o as u64), &|o, v| wr32(base + o as u64, v), wait_us)
}

/// Hand every usb controller (pci class 0c03) over from the firmware, like OpenCore's ReleaseUsbOwnership, and on Intel
/// PCH xHCIs route the ports to xHCI. Return just the xHCIs selected for a later reset.
///
/// # Safety
/// The ECAM window and the controllers' BARs must be mapped as they are while boot services run, and nothing else may
/// be using the controllers.
pub unsafe fn usb_handoff(ecam: u64, first: u8, last: u8, reset: Reset<'_>, stall_us: &dyn Fn(usize), log: &mut dyn FnMut(&str)) -> Xhcis {
    use alloc::format;
    let mut found = Xhcis::default();
    for b in first..=last {
        for d in 0..32u8 {
            for f in 0..8u8 {
                let c = cfg_addr(ecam, first, b, d, f);
                let id = rd32(c);
                if id & 0xffff == 0xffff {
                    if f == 0 {
                        break;
                    }
                    continue;
                }
                let class = rd32(c + 8);
                if class >> 16 != 0x0c03 {
                    continue;
                }
                let progif = (class >> 8 & 0xff) as u8;
                let (vendor, device) = (id as u16, (id >> 16) as u16);
                let name = format!("usb {:02x}:{:02x}.{} {:04x}:{:04x}", b, d, f, vendor, device);
                if progif != 0x30 && progif != 0x20 {
                    log(&format!("{}: prog-if {:#04x}, left alone", name, progif));
                    continue;
                }
                let cmd = rd32(c + 4) as u16;
                let bar0 = rd32(c + 0x10);
                let base = if bar0 & 6 == 4 {
                    (bar0 as u64 & !0xf) | (rd32(c + 0x14) as u64) << 32
                } else {
                    bar0 as u64 & !0xf
                };
                if bar0 & 1 != 0 || base == 0 || cmd & 2 == 0 {
                    log(&format!("{}: no usable bar0 (bar {:#x}, command {:#06x}), skipped", name, bar0, cmd));
                    continue;
                }
                if progif == 0x30 {
                    let hcc = rd32(base + 0x10);
                    if hcc == u32::MAX {
                        log(&format!("{name}: unreadable HCCPARAMS1, skipped"));
                        continue;
                    }
                    let xecp = hcc >> 16;
                    let mut read = |o: u32| rd32(base + o as u64);
                    let legacy = xhci_legacy_cap(xecp, &mut read);
                    match legacy {
                        Some(off) => take_ownership(base + off as u64, XHCI_SMI_ENABLES, stall_us, log, &name),
                        None => log(&format!("{}: xhci, no legacy cap (xecp {:#x})", name, xecp)),
                    }
                    if is_intel_pch_xhci(vendor, device) {
                        let (pssen, usb3prm, xusb2pr, xusb2prm) = (rd32(c + 0xd8), rd32(c + 0xdc), rd32(c + 0xd0), rd32(c + 0xd4));
                        wr32(c + 0xd8, usb3prm);
                        wr32(c + 0xd0, xusb2prm);
                        log(&format!(
                            "{}: port routing USB3_PSSEN {:#x} -> {:#x} (USB3PRM {:#x}), XUSB2PR {:#x} -> {:#x} (XUSB2PRM {:#x})",
                            name, pssen, rd32(c + 0xd8), usb3prm, xusb2pr, rd32(c + 0xd0), xusb2prm
                        ));
                    }
                    if reset.selects((b, d, f), vendor, device) {
                        if let Reset::One(_) = reset {
                            let caps = rd32(base);
                            let len = caps & 0xff;
                            if caps == u32::MAX || caps >> 16 == 0 || len < 0x20 || len & 3 != 0 || bar0 & 2 != 0 {
                                log(&format!("{name}: invalid xHCI capabilities, reset skipped"));
                                continue;
                            }
                            if let Some(off) = legacy {
                                let owner = rd32(base + off as u64);
                                if owner & (BIOS_OWNED | OS_OWNED) != OS_OWNED {
                                    log(&format!("{name}: legacy ownership {owner:#010x}, reset skipped"));
                                    continue;
                                }
                            }
                            found.selected = Some(Selected { cfg: c, id, bar: bar0, caps, hcc, legacy });
                            log(&format!("{name}: selected for reset, PCI command {cmd:#06x}, CAP {caps:#010x}, HCCPARAMS1 {hcc:#010x}"));
                        }
                        found.push(base);
                    }
                } else {
                    let eecp = rd32(base + 8) >> 8 & 0xff;
                    let mut read = |o: u32| rd32(c + o as u64);
                    match ehci_legacy_cap(eecp, &mut read) {
                        Some(off) => take_ownership(c + off as u64, EHCI_SMI_ENABLES, stall_us, log, &name),
                        None => log(&format!("{}: ehci, no legacy cap (eecp {:#x})", name, eecp)),
                    }
                }
            }
        }
    }
    found
}

#[cfg(test)]
#[test]
fn a_reset_is_not_successful_if_we_could_not_restore_the_pci_command() {
    #[repr(align(4096))]
    struct Bar([u32; 64]);
    for fault in ["none", "ignore enable", "ignore restore", "replaced"] {
        let mut bar = Bar([0; 64]);
        bar.0[0] = 0x0120_0040;
        bar.0[17] = 9;
        let base = bar.0.as_mut_ptr() as u64;
        let mut cfg = [0x2426_1b21, 0x0010_0401, 0x0c03_3001, 0, base as u32 | 4, (base >> 32) as u32];
        let c = cfg.as_mut_ptr() as u64;
        let mut found = Xhcis::default();
        found.push(base);
        found.selected = Some(Selected { cfg: c, id: cfg[0], bar: cfg[4], caps: bar.0[0], hcc: 0, legacy: None });
        let mut writes = Vec::new();
        let trace = core::cell::Cell::new(None);
        let skipped = core::cell::Cell::new(None);
        let result = unsafe {
            found.reset_with_writes(base, &|us| {
                assert_eq!(us, 1000);
                assert_eq!(rd32(base + 0x40), USBCMD_HCRST);
                wr32(base + 0x40, 0);
                if fault == "replaced" {
                    wr32(c, 0x2425_1b21);
                }
            }, &|label, value| {
                if label == "restored" {
                    trace.set(Some(value));
                } else if label == "restore-skipped" {
                    skipped.set(Some(value));
                }
            }, |p, v| {
                assert_eq!(p as u64, c + 4);
                writes.push(v);
                if !matches!((fault, v), ("ignore enable", 0x0403) | ("ignore restore", 0x0401)) {
                    core::ptr::write_volatile(p, v);
                }
            })
        };
        assert_eq!(result, if fault == "none" { Stopped::Reset } else { Stopped::Gone }, "{fault}");
        assert_eq!(cfg[1] >> 16, 0x0010);
        assert_eq!(skipped.get(), (fault == "replaced").then_some(0x0401));
        if fault == "replaced" {
            assert_eq!(writes, [0x0403]);
            assert_eq!(trace.get(), None);
        } else {
            assert_eq!(writes, [0x0403, 0x0401]);
            assert_eq!(trace.get(), Some(if fault == "ignore restore" { 0x0403 } else { 0x0401 }));
        }
    }
}
