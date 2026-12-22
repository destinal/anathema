//! Boot log over a USB 3 debug cable: the xHCI Debug Capability (DbC, xHCI specification 1.2 section 7.6). The
//! controller itself shows up on the other computer as a small USB device with one bulk pipe each way, without the
//! firmware's or the kernel's USB drivers. On Linux its `usb_debug` driver makes that a /dev/ttyUSBn.
//!
//! Everything here is polled and never waits for the cable or the other side: `poll` does what can be done now and
//! returns. All state lives in the memory region the controller also uses, so the loader and the code it leaves in
//! the kernel (`kernel_pump`) work on the same rings, without the other computer noticing the hand-over.
//!
//! Output only: the pipe towards us never gets a buffer, so the controller holds off whatever the other computer
//! sends.

pub const REGION_LEN: u64 = 0x1_4000;
pub const REGION_ALIGN: u64 = 0x1000;

// ---- the region: our state, what the controller reads, the rings, the text ----
const ERST: u32 = 0x400;
const CTX: u32 = 0x480; // 3 x 64 bytes: info, OUT endpoint, IN endpoint
const STRINGS: u32 = 0x600; // 4 descriptors, 0x80 apart
const EVENTS: u32 = 0x1000;
const OUT: u32 = 0x2000;
const IN: u32 = 0x3000;
const TEXT: u32 = 0x4000;
pub const TEXT_LEN: u32 = 0x1_0000;
const TRBS: u32 = 256; // per ring; the last one of a transfer ring is the link back to the first
const LINK: u32 = TRBS - 1;
/// Bytes per transfer. Kept off multiples of the 1024-byte packet, so each one ends in a short packet and the other
/// computer hands it to its reader at once instead of waiting for its buffer to fill.
const CHUNK: u32 = 960;

// ---- state words in the region (u32 each) ----
const S_MAGIC: u32 = 0x00;
const S_CAP: u32 = 0x04; // the capability's offset from BAR0
const S_DCID: u32 = 0x08; // its first dword: a different value means the controller is not at this address now
const S_OP: u32 = 0x0c; // offset of the operational registers
const S_PA: u32 = 0x10; // physical address of the region (two words)
const S_TICKS: u32 = 0x18; // clock ticks per millisecond
const S_PHASE: u32 = 0x1c;
const S_ENQ: u32 = 0x20;
const S_CYCLE: u32 = 0x24;
const S_DEQ: u32 = 0x28; // oldest transfer the controller has not finished
const S_EVT: u32 = 0x2c;
const S_EVT_CYCLE: u32 = 0x30;
const S_HEAD: u32 = 0x34; // text bytes: written, handed to the controller, received by the other computer
const S_SUB: u32 = 0x38;
const S_DONE: u32 = 0x3c;
const S_DROPPED: u32 = 0x40;
const S_RUN: u32 = 0x44; // the other computer has configured us
const S_EVER: u32 = 0x48; // it did at least once
const S_KEEP: u32 = 0x4c; // start again after a USB driver has reset the controller
const S_HALTED: u32 = 0x50;
const S_ARMS: u32 = 0x54;
const S_T: u32 = 0x58; // time the current wait began (two words)
const MAGIC: u32 = 0x3043_6244;

const OFF: u32 = 0;
const ARMED: u32 = 1;
/// The controller was reset under us (a USB driver took it).
const LOST: u32 = 2;
/// Switched off by us for a moment, to start over.
const PAUSED: u32 = 3;

// ---- registers, from the capability ----
pub const CAP_ID: u32 = 10;
const DCDB: u32 = 0x04;
const DCERSTSZ: u32 = 0x08;
const DCERSTBA: u32 = 0x10;
const DCERDP: u32 = 0x18;
const DCCTRL: u32 = 0x20;
const DCPORTSC: u32 = 0x28;
const DCCP: u32 = 0x30;
const DCDDI1: u32 = 0x38;
const DCDDI2: u32 = 0x3c;

const DCR: u32 = 1;
const HOT: u32 = 1 << 2;
const DRC: u32 = 1 << 4;
const DCE: u32 = 1 << 31;
const CCS: u32 = 1;
const PED: u32 = 1 << 1;
const PORT_CHANGES: u32 = 1 << 17 | 7 << 21;
const HCRST: u32 = 1 << 1;
const CNR: u32 = 1 << 11;

const TRB_NORMAL: u32 = 1 << 10;
const TRB_LINK: u32 = 6 << 10;
const TRB_IOC: u32 = 1 << 5;
const LINK_TOGGLE: u32 = 1 << 1;
const EVENT_TRANSFER: u32 = 32;
const SUCCESS: u32 = 1;
const SHORT_PACKET: u32 = 13;
const STALL: u32 = 6;

/// The ids Linux's own debug capability console uses, which its `usb_debug` driver on the other side looks for.
const VENDOR: u32 = 0x1d6b;
const PRODUCT: u32 = 0x0010;
const REVISION: u32 = 0x0100;

const PAUSE_MS: u32 = 100;
const CONFIGURE_MS: u32 = 2000;
const HALT_MS: u32 = 1000;
const REARM_MS: u32 = 1000;

/// The controller's registers (offsets from BAR0), the region (offsets from its start) and a clock.
pub trait Hw {
    fn r32(&mut self, reg: u32) -> u32;
    fn w32(&mut self, reg: u32, v: u32);
    fn m32(&mut self, off: u32) -> u32;
    fn set32(&mut self, off: u32, v: u32);
    fn set8(&mut self, off: u32, v: u8);
    fn now(&mut self) -> u64;
}

/// Offset of the debug capability in the xHCI extended capabilities (`xecp` is HCCPARAMS1 bits 31:16).
pub fn find_cap(xecp: u32, read: &mut dyn FnMut(u32) -> u32) -> Option<u32> {
    let mut off = xecp << 2;
    for _ in 0..64 {
        if off == 0 || off > 0xf_ffc0 {
            return None;
        }
        let h = read(off);
        if h == u32::MAX {
            return None;
        }
        if h & 0xff == CAP_ID {
            return Some(off);
        }
        match (h >> 8 & 0xff) << 2 {
            0 => return None,
            next => off += next,
        }
    }
    None
}

// Everything a poll needs is inlined into its caller: `kernel_pump` is copied into the kernel on its own and can
// call nothing (tests/dbc_blob.rs checks the built loader for that).

#[inline(always)]
fn region_addr<H: Hw>(h: &mut H, off: u32) -> (u32, u32) {
    let pa = (h.m32(S_PA) as u64 | (h.m32(S_PA + 4) as u64) << 32).wrapping_add(off as u64);
    (pa as u32, (pa >> 32) as u32)
}

#[inline(always)]
fn set_addr<H: Hw>(h: &mut H, at: u32, off: u32, flags: u32) {
    let (lo, hi) = region_addr(h, off);
    h.set32(at, lo | flags);
    h.set32(at + 4, hi);
}

#[inline(always)]
fn reg_addr<H: Hw>(h: &mut H, reg: u32, off: u32) {
    let (lo, hi) = region_addr(h, off);
    h.w32(reg, lo);
    h.w32(reg + 4, hi);
}

#[inline(always)]
fn mark_time<H: Hw>(h: &mut H) {
    let t = h.now();
    h.set32(S_T, t as u32);
    h.set32(S_T + 4, (t >> 32) as u32);
}

#[inline(always)]
fn passed<H: Hw>(h: &mut H, ms: u32) -> bool {
    let t = h.m32(S_T) as u64 | (h.m32(S_T + 4) as u64) << 32;
    let ticks = h.m32(S_TICKS) as u64;
    h.now().wrapping_sub(t) >= ticks.wrapping_mul(ms as u64)
}

/// Prepares the region for the debug capability at `cap` and switches it on. `pa` is the region's physical address.
/// Does not wait: `poll` finds out about the cable.
pub fn start<H: Hw>(h: &mut H, cap: u32, pa: u64, ticks_per_ms: u32, keep: bool) {
    for off in (0..TEXT).step_by(4) {
        h.set32(off, 0);
    }
    h.set32(S_CAP, cap);
    let id = h.r32(cap);
    h.set32(S_DCID, id);
    let op = h.r32(0) & 0xff;
    h.set32(S_OP, op);
    h.set32(S_PA, pa as u32);
    h.set32(S_PA + 4, (pa >> 32) as u32);
    h.set32(S_TICKS, ticks_per_ms);
    h.set32(S_KEEP, keep as u32);
    let strings: [&[u16]; 4] = [&[0x0409], &utf16(b"Anathema"), &utf16(b"Anathema boot log"), &utf16(b"1")];
    let mut lens = 0;
    for (i, s) in strings.iter().enumerate() {
        let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        let at = STRINGS + 0x80 * i as u32;
        let len = 2 + 2 * n as u32;
        h.set8(at, len as u8);
        h.set8(at + 1, 3); // string descriptor
        for (k, c) in s[..n].iter().enumerate() {
            h.set8(at + 2 + 2 * k as u32, *c as u8);
            h.set8(at + 3 + 2 * k as u32, (*c >> 8) as u8);
        }
        set_addr(h, CTX + 8 * i as u32, at, 0);
        lens |= len << (8 * i);
    }
    h.set32(CTX + 0x20, lens);
    if h.r32(cap + DCCTRL) & DCE != 0 {
        h.w32(cap + DCCTRL, 0);
    }
    arm(h);
    h.set32(S_MAGIC, MAGIC);
}

fn utf16(s: &[u8]) -> [u16; 32] {
    let mut out = [0; 32];
    for (o, c) in out.iter_mut().zip(s) {
        *o = *c as u16;
    }
    out
}

/// Fresh rings, registers, enable. Text the other computer has not confirmed goes out again.
#[inline(always)]
fn arm<H: Hw>(h: &mut H) {
    let cap = h.m32(S_CAP);
    let mut off = EVENTS;
    while off < TEXT {
        h.set32(off, 0);
        off += 4;
    }
    set_addr(h, ERST, EVENTS, 0);
    h.set32(ERST + 8, TRBS);
    h.set32(ERST + 12, 0);
    let burst = h.r32(cap + DCCTRL) >> 16 & 0xff;
    // endpoint types 2 (bulk OUT) and 6 (bulk IN), as the xHC's driver sees them: OUT carries our text
    let mut ep = 0;
    while ep < 2 {
        let at = CTX + 0x40 + 0x40 * ep;
        let mut i = 0;
        while i < 0x40 {
            h.set32(at + i, 0);
            i += 4;
        }
        h.set32(at + 4, 1024 << 16 | burst << 8 | (2 + 4 * ep) << 3);
        set_addr(h, at + 8, OUT + (IN - OUT) * ep, 1);
        h.set32(at + 16, CHUNK);
        ep += 1;
    }
    set_addr(h, OUT + LINK * 16, OUT, 0);
    let done = h.m32(S_DONE);
    h.set32(S_SUB, done);
    h.set32(S_ENQ, 0);
    h.set32(S_CYCLE, 1);
    h.set32(S_DEQ, 0);
    h.set32(S_EVT, 0);
    h.set32(S_EVT_CYCLE, 1);
    h.set32(S_RUN, 0);
    h.set32(S_HALTED, 0);
    let arms = h.m32(S_ARMS);
    h.set32(S_ARMS, arms.wrapping_add(1));
    h.w32(cap + DCERSTSZ, 1);
    reg_addr(h, cap + DCERSTBA, ERST);
    reg_addr(h, cap + DCERDP, EVENTS);
    reg_addr(h, cap + DCCP, CTX);
    h.w32(cap + DCDDI1, VENDOR << 16);
    h.w32(cap + DCDDI2, REVISION << 16 | PRODUCT);
    h.w32(cap + DCCTRL, DCE);
    h.set32(S_PHASE, ARMED);
    mark_time(h);
}

/// Off for good; the port is a normal one again.
pub fn stop<H: Hw>(h: &mut H) {
    if present(h) {
        let cap = h.m32(S_CAP);
        h.w32(cap + DCCTRL, 0);
    }
    h.set32(S_PHASE, OFF);
}

/// The capability still answers at the address we know. Nothing may be written when it does not: PCI probing switches
/// a card's memory off for a moment or moves it.
#[inline(always)]
fn present<H: Hw>(h: &mut H) -> bool {
    let (cap, id) = (h.m32(S_CAP), h.m32(S_DCID));
    h.r32(cap) == id
}

#[inline(always)]
fn pause<H: Hw>(h: &mut H) {
    let cap = h.m32(S_CAP);
    h.w32(cap + DCCTRL, 0);
    h.set32(S_RUN, 0);
    h.set32(S_PHASE, PAUSED);
    mark_time(h);
}

#[inline(always)]
fn next(i: u32) -> u32 {
    if i + 1 == LINK {
        0
    } else {
        i + 1
    }
}

/// Transfers up to and including the one at `idx` reached the other computer.
#[inline(always)]
fn complete<H: Hw>(h: &mut H, idx: u32) {
    let (mut deq, enq) = (h.m32(S_DEQ), h.m32(S_ENQ));
    let pending = |i: u32| if enq >= deq { i >= deq && i < enq } else { i >= deq || i < enq };
    if idx >= LINK || !pending(idx) {
        return;
    }
    let mut done = h.m32(S_DONE);
    let mut n = 0;
    while n < TRBS {
        done = done.wrapping_add(h.m32(OUT + deq * 16 + 8) & 0x1_ffff);
        let last = deq == idx;
        deq = next(deq);
        n += 1;
        if last {
            break;
        }
    }
    h.set32(S_DONE, done);
    h.set32(S_DEQ, deq);
}

/// Takes the controller's reports. True if a transfer failed for another reason than a halted pipe.
#[inline(always)]
fn events<H: Hw>(h: &mut H) -> bool {
    let (mut at, mut cycle) = (h.m32(S_EVT), h.m32(S_EVT_CYCLE));
    let out = region_addr(h, OUT).0;
    let mut failed = false;
    let mut n = 0;
    while n < TRBS {
        let e = EVENTS + at * 16;
        let kind = h.m32(e + 12);
        if kind & 1 != cycle {
            break;
        }
        if kind >> 10 & 0x3f == EVENT_TRANSFER {
            let code = h.m32(e + 8) >> 24;
            if code == SUCCESS || code == SHORT_PACKET {
                let idx = h.m32(e).wrapping_sub(out) >> 4;
                complete(h, idx);
            } else if code != STALL {
                failed = true;
            }
        }
        at += 1;
        if at == TRBS {
            at = 0;
            cycle ^= 1;
        }
        n += 1;
    }
    if n != 0 {
        h.set32(S_EVT, at);
        h.set32(S_EVT_CYCLE, cycle);
        let cap = h.m32(S_CAP);
        reg_addr(h, cap + DCERDP, EVENTS + at * 16);
    }
    failed
}

/// Hands waiting text to the controller.
#[inline(always)]
fn submit<H: Hw>(h: &mut H, mut ring_bell: bool) {
    let head = h.m32(S_HEAD);
    let deq = h.m32(S_DEQ);
    loop {
        let (sub, enq, cycle) = (h.m32(S_SUB), h.m32(S_ENQ), h.m32(S_CYCLE));
        if sub == head || next(enq) == deq {
            break;
        }
        let at = sub & (TEXT_LEN - 1);
        let (lo, hi) = region_addr(h, TEXT + at);
        let mut n = head.wrapping_sub(sub);
        // one transfer is one piece of memory: not past the end of the text ring nor over a 64 KiB line
        let limits = [CHUNK, TEXT_LEN - at, 0x1_0000 - (lo & 0xffff)];
        let mut i = 0;
        while i < 3 {
            if n > limits[i] {
                n = limits[i];
            }
            i += 1;
        }
        let trb = OUT + enq * 16;
        h.set32(trb, lo);
        h.set32(trb + 4, hi);
        h.set32(trb + 8, n);
        h.set32(trb + 12, TRB_NORMAL | TRB_IOC | cycle);
        h.set32(S_SUB, sub.wrapping_add(n));
        let to = next(enq);
        if to == 0 {
            h.set32(OUT + LINK * 16 + 12, TRB_LINK | LINK_TOGGLE | cycle);
            h.set32(S_CYCLE, cycle ^ 1);
        }
        h.set32(S_ENQ, to);
        ring_bell = true;
    }
    if ring_bell {
        let cap = h.m32(S_CAP);
        h.w32(cap + DCDB, 0); // target 0: the OUT pipe
    }
}

/// Moves everything on as far as it goes right now. Never waits.
#[inline(always)]
pub fn poll<H: Hw>(h: &mut H) {
    let phase = h.m32(S_PHASE);
    // a USB driver that has taken the controller is not disturbed, unless `keep` asks for it
    if phase == OFF || phase == LOST && h.m32(S_KEEP) == 0 || !present(h) {
        return;
    }
    let cap = h.m32(S_CAP);
    if phase != ARMED {
        // a controller that is still resetting must not be touched
        let op = h.m32(S_OP);
        let busy = h.r32(op) & HCRST != 0 || h.r32(op + 4) & CNR != 0;
        let wait = if phase == PAUSED { PAUSE_MS } else { REARM_MS };
        if !busy && passed(h, wait) {
            arm(h);
        }
        return;
    }
    let ctrl = h.r32(cap + DCCTRL);
    if ctrl & DCE == 0 {
        h.set32(S_PHASE, LOST);
        h.set32(S_RUN, 0);
        mark_time(h);
        return;
    }
    let port = h.r32(cap + DCPORTSC);
    // writing 0 to PED would disable the port, so the changes are only confirmed while it is on
    if port & PORT_CHANGES != 0 && port & PED != 0 {
        h.w32(cap + DCPORTSC, port & PORT_CHANGES | PED);
    }
    let failed = events(h);
    let run = h.m32(S_RUN) != 0;
    if run && (ctrl & DCR == 0 || ctrl & DRC != 0 || failed) {
        // cable pulled, port reset or a failed transfer: the unconfirmed text goes out again on fresh rings
        return pause(h);
    }
    if ctrl & DCR == 0 {
        if port & CCS == 0 {
            mark_time(h);
        } else if passed(h, CONFIGURE_MS) {
            pause(h);
        }
        return;
    }
    let mut ring_bell = false;
    if !run {
        if ctrl & DRC != 0 {
            h.w32(cap + DCCTRL, DCE | DRC);
        }
        h.set32(S_RUN, 1);
        h.set32(S_EVER, 1);
        ring_bell = true;
    }
    // a halted pipe starts again when the other computer clears it; if it does not, start over
    let halted = h.m32(S_HALTED) != 0;
    if ctrl & HOT != 0 {
        if !halted {
            h.set32(S_HALTED, 1);
            mark_time(h);
        } else if passed(h, HALT_MS) {
            pause(h);
        }
        return;
    }
    if halted {
        h.set32(S_HALTED, 0);
        ring_bell = true;
    }
    submit(h, ring_bell);
}

/// Room for text.
#[inline(always)]
pub fn room<H: Hw>(h: &mut H) -> u32 {
    TEXT_LEN - h.m32(S_HEAD).wrapping_sub(h.m32(S_DONE))
}

/// After ExitBootServices: some firmware resets the controllers there, which switches the capability off. Switches it on
/// again, waiting at most `ms` for the reset to end.
pub fn resume<H: Hw>(h: &mut H, ms: u32) -> bool {
    let (phase, cap, op) = (h.m32(S_PHASE), h.m32(S_CAP), h.m32(S_OP));
    if phase == OFF {
        return false;
    }
    mark_time(h);
    while !present(h) || h.r32(op) & HCRST != 0 || h.r32(op + 4) & CNR != 0 {
        if passed(h, ms) {
            return false;
        }
        core::hint::spin_loop();
    }
    if h.r32(cap + DCCTRL) & DCE == 0 {
        arm(h);
        return true;
    }
    false
}

/// Adds one byte; the caller has looked at `room`.
#[inline(always)]
fn push<H: Hw>(h: &mut H, b: u8) {
    let head = h.m32(S_HEAD);
    h.set8(TEXT + (head & (TEXT_LEN - 1)), b);
    h.set32(S_HEAD, head.wrapping_add(1));
}

/// Adds text, line ends as CR LF. What does not fit is dropped, and a line says how much once there is room again.
pub fn text<H: Hw>(h: &mut H, s: &[u8]) {
    if h.m32(S_PHASE) == OFF {
        return;
    }
    let dropped = h.m32(S_DROPPED);
    if dropped != 0 && room(h) > 4096 {
        h.set32(S_DROPPED, 0);
        let mut digits = [0u8; 10];
        let (mut v, mut n) = (dropped, 0);
        while v != 0 {
            digits[n] = b'0' + (v % 10) as u8;
            v /= 10;
            n += 1;
        }
        for &b in b"\r\n[dbc] ".iter().chain(digits[..n].iter().rev()).chain(b" bytes dropped, the other computer was not reading\r\n") {
            push(h, b);
        }
    }
    for (i, &b) in s.iter().enumerate() {
        if room(h) < 2 || h.m32(S_DROPPED) != 0 {
            let left = (s.len() - i) as u32;
            let dropped = h.m32(S_DROPPED);
            h.set32(S_DROPPED, dropped.saturating_add(left));
            return;
        }
        if b == b'\n' {
            push(h, b'\r');
        }
        push(h, b);
    }
}

#[inline(always)]
pub fn configured<H: Hw>(h: &mut H) -> bool {
    h.m32(S_PHASE) == ARMED && h.m32(S_RUN) != 0
}

/// The other computer has configured us at least once since `start`.
pub fn ever_configured<H: Hw>(h: &mut H) -> bool {
    h.m32(S_EVER) != 0
}

/// A cable with another computer on it.
pub fn connected<H: Hw>(h: &mut H) -> bool {
    let cap = h.m32(S_CAP);
    h.m32(S_PHASE) == ARMED && present(h) && h.r32(cap + DCPORTSC) & CCS != 0
}

#[inline(always)]
pub fn all_sent<H: Hw>(h: &mut H) -> bool {
    h.m32(S_HEAD) == h.m32(S_DONE)
}

/// Sends what is waiting, for at most `ms`: at once done when nobody has configured us.
#[inline(always)]
pub fn flush<H: Hw>(h: &mut H, ms: u32) {
    let t = h.now();
    let ticks = (h.m32(S_TICKS) as u64).wrapping_mul(ms as u64);
    loop {
        poll(h);
        if all_sent(h) || !configured(h) || h.now().wrapping_sub(t) >= ticks {
            return;
        }
        core::hint::spin_loop();
    }
}

/// At the end of the loader: of the controllers (configured, connected) the first configured one stays, else the
/// first with a cable; the others are switched off.
pub fn pick(state: &[(bool, bool)]) -> Option<usize> {
    state.iter().position(|s| s.0).or_else(|| state.iter().position(|s| s.1))
}

/// What `\anathema\xdbc` asks for. The file being there switches the console on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Options {
    /// longest wait for a cable at the start, in ms
    pub wait_ms: u32,
    /// start again after macOS's USB driver has reset the controller
    pub keep: bool,
    /// leave the kernel alone, the loader's own output only
    pub loader_only: bool,
}

pub const WAIT_MAX_MS: u32 = 500;

pub fn options(file: &str) -> Options {
    let mut o = Options { wait_ms: 300, keep: false, loader_only: false };
    for t in file.split_whitespace() {
        match t.split_once('=') {
            Some(("wait", v)) => o.wait_ms = v.parse().unwrap_or(o.wait_ms).min(WAIT_MAX_MS),
            None if t == "keep" => o.keep = true,
            None if t == "loader-only" => o.loader_only = true,
            _ => {}
        }
    }
    o
}

// ---- memory-mapped access, for the loader and the kernel ----

/// Registers and region at addresses this code can use directly.
#[cfg(target_arch = "x86_64")]
pub struct Mapped {
    pub regs: u64,
    pub region: u64,
}

#[cfg(target_arch = "x86_64")]
impl Hw for Mapped {
    #[inline(always)]
    fn r32(&mut self, reg: u32) -> u32 {
        unsafe { core::ptr::read_volatile((self.regs + reg as u64) as *const u32) }
    }
    #[inline(always)]
    fn w32(&mut self, reg: u32, v: u32) {
        unsafe { core::ptr::write_volatile((self.regs + reg as u64) as *mut u32, v) }
    }
    #[inline(always)]
    fn m32(&mut self, off: u32) -> u32 {
        unsafe { core::ptr::read_volatile((self.region + off as u64) as *const u32) }
    }
    #[inline(always)]
    fn set32(&mut self, off: u32, v: u32) {
        unsafe { core::ptr::write_volatile((self.region + off as u64) as *mut u32, v) }
    }
    #[inline(always)]
    fn set8(&mut self, off: u32, v: u8) {
        unsafe { core::ptr::write_volatile((self.region + off as u64) as *mut u8, v) }
    }
    #[inline(always)]
    fn now(&mut self) -> u64 {
        unsafe { core::arch::x86_64::_rdtsc() }
    }
}

// ---- the kernel's side ----

/// What `kernel_pump` works with, next to its code in the kernel. Addresses are the kernel's virtual ones unless
/// they say otherwise.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Pump {
    /// physical: BAR0 of the controller, the region
    pub bar_pa: u64,
    pub region_pa: u64,
    /// the kernel's `physmap_base` and `physmap_max`: where it maps physical memory, 0 until it does
    pub physmap_base: u64,
    pub physmap_max: u64,
    /// xnu's `struct msgbuf`
    pub msgbuf: u64,
    /// `debug_buf_base`, followed by `debug_buf_ptr`: the panic text; 0 = leave out
    pub panic: u64,
    /// kprintf ring: byte count, data, length (a power of two)
    pub kprintf_count: u64,
    pub kprintf_ring: u64,
    pub kprintf_len: u64,
    pub ticks_per_ms: u64,
    /// the message buffer's data is not below this address
    pub lowest: u64,
    // from here on the pump's own
    pub next: u64,
    pub lock: u64,
    /// read positions: message buffer, kprintf, panic text
    pub read: [u64; 3],
    /// since when each one ends in an unfinished line
    pub partial: [u64; 3],
}

const MSG_MAGIC: u32 = 0x06_3061;
/// An unfinished line goes out after this long.
const PARTIAL_MS: u64 = 200;
const FLUSH_MS: u32 = 2000;

#[inline(always)]
unsafe fn rd32(a: u64) -> u32 {
    core::ptr::read_volatile(a as *const u32)
}
#[inline(always)]
unsafe fn rd64(a: u64) -> u64 {
    core::ptr::read_volatile(a as *const u64)
}

/// Where source `i` has its text: (data, ring length, read position in the ring, bytes waiting).
#[inline(always)]
unsafe fn source(p: *const Pump, i: usize) -> (u64, u64, u64, u64) {
    let read = core::ptr::read_volatile((&raw const (*p).read).cast::<u64>().add(i));
    let none = (0, 1, 0, 0);
    if i == 0 {
        let m = (*p).msgbuf;
        if m == 0 || rd32(m) != MSG_MAGIC {
            return none;
        }
        let (size, x, data) = (rd32(m + 4) as u64, rd32(m + 8) as u64, rd64(m + 16));
        if size == 0 || size > 0x400_0000 || x >= size || data < (*p).lowest {
            return none;
        }
        // a buffer that was made smaller under us: from its start again
        let at = if read < size { read } else { 0 };
        (data, size, at, if x >= at { x - at } else { size - at + x })
    } else if i == 1 {
        let len = (*p).kprintf_len;
        if (*p).kprintf_count == 0 || len == 0 {
            return none;
        }
        let waiting = rd64((*p).kprintf_count).wrapping_sub(read);
        let waiting = if waiting > len { len } else { waiting };
        let at = rd64((*p).kprintf_count).wrapping_sub(waiting) & (len - 1);
        ((*p).kprintf_ring, len, at, waiting)
    } else {
        if (*p).panic == 0 {
            return none;
        }
        let (base, end) = (rd64((*p).panic), rd64((*p).panic + 8));
        let have = end.wrapping_sub(base);
        if base == 0 || have > 0x10_0000 || have <= read {
            return none;
        }
        (base, u64::MAX, read, have - read)
    }
}

/// Moves kernel text into the text ring: whole lines, so the sources do not mix within one.
#[inline(always)]
unsafe fn collect<H: Hw>(h: &mut H, p: *mut Pump, all: bool) {
    let mut i = 0;
    // the panic text only from the flush hooks: while the kernel saves it to NVRAM the buffer holds a packed copy, and
    // a kprintf in that moment gets here too
    let sources = if all { 3 } else { 2 };
    while i < sources {
        let (data, len, at, waiting) = source(p, i);
        let read = (&raw mut (*p).read).cast::<u64>().add(i);
        let partial = (&raw mut (*p).partial).cast::<u64>().add(i);
        let byte = |k: u64| {
            let mut o = at + k;
            if o >= len {
                o -= len;
            }
            core::ptr::read_volatile((data + o) as *const u8)
        };
        // a line end takes two bytes in the text ring
        let room = room(h) as u64 / 2;
        let mut n = if waiting < room { waiting } else { room };
        if n > 4096 && !all {
            n = 4096;
        }
        let most = n;
        if !all {
            while n != 0 && byte(n - 1) != b'\n' {
                n -= 1;
            }
            if n == 0 && most != 0 {
                let (now, since) = (h.now(), core::ptr::read_volatile(partial));
                if since == 0 {
                    core::ptr::write_volatile(partial, now);
                } else if most == 4096 || now.wrapping_sub(since) > (*p).ticks_per_ms.wrapping_mul(PARTIAL_MS) {
                    n = most;
                }
            }
        }
        if n != 0 {
            let mut k = 0;
            while k < n {
                let b = byte(k);
                if b == b'\n' {
                    push(h, b'\r');
                }
                if b != 0 {
                    push(h, b);
                }
                k += 1;
            }
            core::ptr::write_volatile(partial, 0);
            let to = if i == 1 {
                rd64((*p).kprintf_count).wrapping_sub(waiting).wrapping_add(n)
            } else if i == 0 && at + n >= len {
                at + n - len
            } else {
                at + n
            };
            core::ptr::write_volatile(read, to);
        }
        i += 1;
    }
}

/// Called from the kernel (see `stub`): sends new kernel log text over the debug cable, at most once per
/// millisecond and never waiting. With `flush`, on the kernel's way into a panic or a restart, it sends everything,
/// for at most two seconds and only while the other computer is reading.
///
/// The loader copies this function's code into the kernel by itself: it must not call or refer to anything outside.
///
/// # Safety
/// `p` must be a `Pump` whose addresses are valid in the current address space.
#[cfg(target_arch = "x86_64")]
#[cfg_attr(target_os = "uefi", link_section = ".dbc$m")]
#[inline(never)]
pub unsafe extern "sysv64" fn kernel_pump(p: *mut Pump, flush: u32) {
    let now = core::arch::x86_64::_rdtsc();
    let next = core::ptr::read_volatile(&raw const (*p).next);
    if flush == 0 && now < next {
        return;
    }
    let base = rd64((*p).physmap_base);
    let size = rd64((*p).physmap_max).wrapping_sub(base);
    let end = |pa: u64, len: u64| pa.wrapping_add(len);
    if base == 0 || end((*p).bar_pa, 0x1_0000) > size || end((*p).region_pa, REGION_LEN) > size {
        return;
    }
    let ms = (*p).ticks_per_ms;
    // one CPU at a time. In a panic the holder may be stopped for good: after 10 ms it is ours
    let lock = &*(&raw const (*p).lock).cast::<core::sync::atomic::AtomicU64>();
    while lock.swap(1, core::sync::atomic::Ordering::Acquire) != 0 {
        if flush == 0 {
            return;
        }
        if core::arch::x86_64::_rdtsc().wrapping_sub(now) > ms.wrapping_mul(10) {
            break;
        }
        core::hint::spin_loop();
    }
    core::ptr::write_volatile(&raw mut (*p).next, now.wrapping_add(ms));
    let mut h = Mapped { regs: base.wrapping_add((*p).bar_pa), region: base.wrapping_add((*p).region_pa) };
    let h = &mut h;
    if h.m32(S_MAGIC) == MAGIC {
        let t = h.now();
        loop {
            collect(h, p, flush != 0);
            poll(h);
            if flush == 0 || !configured(h) {
                break;
            }
            let empty = source(p, 0).3 == 0 && source(p, 1).3 == 0 && source(p, 2).3 == 0;
            if empty && all_sent(h) || h.now().wrapping_sub(t) > ms.wrapping_mul(FLUSH_MS as u64) {
                break;
            }
            core::hint::spin_loop();
        }
    }
    lock.store(0, core::sync::atomic::Ordering::Release);
}

/// Functions the kernel passes through often enough early on; each one lets the pump run. `_lapic_interrupt` is every
/// timer tick on every CPU, the others cover the time before the first one.
pub const POLL_HOOKS: &[&str] = &[
    "_i386_vm_init",
    "_PE_init_platform",
    "_machine_startup",
    "_smp_init",
    "_lapic_init",
    "_cpu_thread_init",
    "_rtclock_init",
    "_PE_init_iokit",
    "_InitIOKit",
    "_StartIOKitMatching",
    "_bsd_autoconf",
    "_vfs_mountroot",
    "_load_init_program",
    "_lapic_interrupt",
];

/// Where a panic or a restart passes: everything that is left goes out.
pub const FLUSH_HOOKS: &[&str] = &[
    "_DebuggerWithContext",
    // the panic text is complete here; this packs it in place for NVRAM
    "_paniclog_flush_internal",
    "_kdp_raise_exception",
    "_panic_spin_forever",
    "_halt_all_cpus",
    "_PEHaltRestart",
    "_kdp_machine_reboot",
];

pub const STUB_LEN: usize = 64;

/// Calls `kernel_pump(params, flush)` keeping every register but the flags, on an aligned stack. Reached by a `call`
/// at the hooked function's start.
pub fn stub(stub_pa: u64, pump_pa: u64, params_pa: u64, flush: bool) -> [u8; STUB_LEN] {
    let mut c = [0xccu8; STUB_LEN];
    let mut n = 0;
    let mut put = |b: &[u8]| {
        c[n..n + b.len()].copy_from_slice(b);
        n += b.len();
        n
    };
    let rel = |from: usize, to: u64| ((to as i64 - (stub_pa + from as u64) as i64) as i32).to_le_bytes();
    // push rax rcx rdx rsi rdi r8 r9 r10 r11 rbp; mov rbp, rsp; and rsp, -16
    put(&[0x50, 0x51, 0x52, 0x56, 0x57, 0x41, 0x50, 0x41, 0x51, 0x41, 0x52, 0x41, 0x53, 0x55]);
    put(&[0x48, 0x89, 0xe5, 0x48, 0x83, 0xe4, 0xf0]);
    let at = put(&[0xbe, flush as u8, 0, 0, 0, 0x48, 0x8d, 0x3d]); // mov esi, flush; lea rdi, [rip + params]
    let at = put(&rel(at + 4, params_pa));
    put(&[0xe8]);
    put(&rel(at + 5, pump_pa));
    // mov rsp, rbp; pop everything; ret
    put(&[0x48, 0x89, 0xec, 0x5d, 0x41, 0x5b, 0x41, 0x5a, 0x41, 0x59, 0x41, 0x58, 0x5f, 0x5e, 0x5a, 0x59, 0x58, 0xc3]);
    c
}

// the ends of the section `kernel_pump` is in; different bodies, so the linker does not make them one
#[cfg(target_os = "uefi")]
#[link_section = ".dbc$a"]
#[inline(never)]
extern "sysv64" fn code_start() {
    unsafe { core::arch::asm!("nop", "int3") }
}
#[cfg(target_os = "uefi")]
#[link_section = ".dbc$z"]
#[inline(never)]
extern "sysv64" fn code_end() {
    unsafe { core::arch::asm!("nop", "nop", "int3") }
}

/// The code to copy into the kernel, and where in it `kernel_pump` starts. None in an unoptimised build, whose code
/// calls into the rest of the loader.
#[cfg(target_os = "uefi")]
pub fn kernel_code() -> Option<(&'static [u8], usize)> {
    let (a, z, f) = (code_start as *const () as usize, code_end as *const () as usize, kernel_pump as *const () as usize);
    if cfg!(debug_assertions) || !(a <= f && f < z) || z - a > KERNEL_CODE_MAX {
        return None;
    }
    Some((unsafe { core::slice::from_raw_parts(a as *const u8, z - a) }, f - a))
}

/// Layout of the kernel's piece, behind the log area: code, then this many bytes in the stubs and the `Pump`.
pub const KERNEL_CODE_MAX: usize = 0x3000;
pub const KERNEL_STUBS: u64 = 0x3000;
pub const KERNEL_PARAMS: u64 = 0x3800;
pub const KERNEL_LEN: u64 = 0x4000;
