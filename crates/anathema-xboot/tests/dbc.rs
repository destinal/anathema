//! The debug capability console against a mock controller that also plays the other computer (xHCI 1.2, section 7.6).
#![cfg(target_arch = "x86_64")]
use anathema_xboot::dbc::*;
use std::collections::VecDeque;

const PA: u64 = 0x7654_3000; // the 64 KiB text ring crosses a 64 KiB line here
const CAP: u32 = 0x500;
const DB: usize = 0x04 / 4;
const CTRL: usize = 0x20 / 4;
const PORT: usize = 0x28 / 4;

const DCE: u32 = 1 << 31;

struct Mock {
    mem: Vec<u8>,
    r: [u32; 16],
    usbsts: u32,
    clock: u64,
    // the other computer
    plugged: bool,
    enumerates: bool,
    reading: bool,
    got: Vec<u8>,
    packets: Vec<usize>,
    // the controller's view of the rings
    deq: u64,
    cycle: u32,
    evt: u32,
    evt_cycle: u32,
    armed: bool,
    enable_at: u64,
    away: bool,
    writes_while_away: u32,
    enables: u32,
    fail_next: Option<u32>,
    events: VecDeque<u32>,
}

impl Mock {
    fn new() -> Self {
        let mut r = [0; 16];
        r[0] = 10 | 3 << 16;
        r[CTRL] = 4 << 16; // max burst
        Mock {
            mem: vec![0xa5; REGION_LEN as usize],
            r,
            usbsts: 0,
            clock: 0,
            plugged: false,
            enumerates: true,
            reading: true,
            got: vec![],
            packets: vec![],
            deq: 0,
            cycle: 1,
            evt: 0,
            evt_cycle: 1,
            armed: false,
            enable_at: 0,
            away: false,
            writes_while_away: 0,
            enables: 0,
            fail_next: None,
            events: VecDeque::new(),
        }
    }
    fn dma(&self, pa: u64) -> usize {
        let o = pa.checked_sub(PA).expect("dma below the region") as usize;
        assert!(o < self.mem.len(), "dma past the region: {o:#x}");
        o
    }
    fn mem32(&self, pa: u64) -> u32 {
        let o = self.dma(pa);
        u32::from_le_bytes(self.mem[o..o + 4].try_into().unwrap())
    }
    fn mem64(&self, pa: u64) -> u64 {
        self.mem32(pa) as u64 | (self.mem32(pa + 4) as u64) << 32
    }
    fn put32(&mut self, pa: u64, v: u32) {
        let o = self.dma(pa);
        self.mem[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn reg64(&self, off: usize) -> u64 {
        self.r[off / 4] as u64 | (self.r[off / 4 + 1] as u64) << 32
    }
    fn event(&mut self, trb: u64, code: u32) {
        let seg = self.mem64(self.reg64(0x10));
        let size = self.mem32(self.reg64(0x10) + 8);
        let at = seg + self.evt as u64 * 16;
        let next = (self.evt + 1) % size;
        assert_ne!(seg + next as u64 * 16, self.reg64(0x18) & !0xf, "event ring full");
        self.put32(at, trb as u32);
        self.put32(at + 4, (trb >> 32) as u32);
        self.put32(at + 8, code << 24);
        self.put32(at + 12, 32 << 10 | self.evt_cycle);
        self.evt = next;
        if next == 0 {
            self.evt_cycle ^= 1;
        }
        self.events.push_back(code);
    }
    /// leaves the configured state, failing the transfer under way
    fn deconfigure(&mut self) {
        if self.r[CTRL] & 1 != 0 {
            self.r[CTRL] = self.r[CTRL] & !(1 | 1 << 2) | 1 << 4;
            if self.mem32(self.deq + 12) & 1 == self.cycle {
                self.event(self.deq, 4);
            }
        }
    }
    fn unplug(&mut self) {
        self.plugged = false;
        self.deconfigure();
        self.r[PORT] = 1 << 17;
    }
    /// the controller and the other computer do what they can
    fn step(&mut self) {
        if self.r[CTRL] & DCE == 0 || self.away {
            return;
        }
        if self.plugged && self.r[PORT] & 1 == 0 {
            self.r[PORT] = 1 | 1 << 1 | 1 << 17 | 4 << 10;
            self.enable_at = self.clock + 50_000;
        }
        if self.plugged && self.enumerates && self.r[CTRL] & 1 == 0 && self.clock >= self.enable_at {
            // descriptors: strings with the lengths the info context gives
            let info = self.reg64(0x30);
            let lens = self.mem32(info + 0x20).to_le_bytes();
            for (i, len) in lens.iter().enumerate() {
                let s = self.mem64(info + 8 * i as u64);
                assert_eq!(self.mem[self.dma(s)], *len);
                assert_eq!(self.mem[self.dma(s) + 1], 3);
            }
            assert_eq!(self.r[0x38 / 4] >> 16, 0x1d6b);
            let out = info + 0x40;
            assert_eq!(self.mem32(out + 4), 1024 << 16 | 4 << 8 | 2 << 3);
            assert_eq!(self.mem32(info + 0x84) >> 3 & 7, 6);
            self.deq = self.mem64(out + 8) & !0xf;
            self.cycle = self.mem32(out + 8) & 1;
            self.r[CTRL] |= 1;
            self.armed = false;
        }
        if self.r[CTRL] & 1 == 0 || self.r[CTRL] & (1 << 2) != 0 || !self.armed || !self.reading {
            return;
        }
        loop {
            let (ptr, len, ctl) = (self.mem64(self.deq), self.mem32(self.deq + 8), self.mem32(self.deq + 12));
            if ctl & 1 != self.cycle {
                self.armed = false; // ring empty: the next doorbell starts it again
                return;
            }
            match ctl >> 10 & 0x3f {
                6 => {
                    assert!(ctl & 2 != 0);
                    self.deq = ptr;
                    self.cycle ^= 1;
                }
                1 => {
                    if let Some(code) = self.fail_next.take() {
                        self.event(self.deq, code);
                        if code == 6 {
                            self.r[CTRL] |= 1 << 2;
                        }
                        return;
                    }
                    assert!(ptr >> 16 == (ptr + len as u64 - 1) >> 16, "buffer over a 64 KiB line");
                    let o = self.dma(ptr);
                    let data = self.mem[o..o + len as usize].to_vec();
                    self.packets.push(data.len());
                    self.got.extend(data);
                    self.event(self.deq, 1);
                    self.deq += 16;
                }
                t => panic!("trb type {t}"),
            }
        }
    }
    fn run(&mut self, ms: u64) {
        for _ in 0..ms {
            self.clock += 1000;
            self.step();
            poll(self);
            self.step();
        }
    }
    fn received(&self) -> String {
        String::from_utf8(self.got.clone()).unwrap()
    }
}

impl Hw for Mock {
    fn r32(&mut self, reg: u32) -> u32 {
        if self.away {
            return u32::MAX;
        }
        match reg {
            0 => 0x0110_0020,
            0x20 => 0,
            0x24 => self.usbsts,
            _ => self.r[(reg - CAP) as usize / 4],
        }
    }
    fn w32(&mut self, reg: u32, v: u32) {
        if self.away {
            self.writes_while_away += 1;
            return;
        }
        let i = (reg - CAP) as usize / 4;
        match i {
            DB => {
                assert_eq!(v, 0, "only the OUT pipe is ever used");
                if self.r[CTRL] & (1 << 4) == 0 && self.r[CTRL] & 1 != 0 {
                    self.armed = true;
                }
            }
            CTRL => {
                let old = self.r[CTRL];
                if v & DCE == 0 {
                    self.r[CTRL] = 4 << 16;
                    self.r[PORT] = 0;
                } else if old & DCE == 0 {
                    assert!(self.reg64(0x10) != 0 && self.reg64(0x18) != 0 && self.reg64(0x30) != 0);
                    self.r[CTRL] = old | DCE;
                    self.enables += 1;
                    self.evt = 0;
                    self.evt_cycle = 1;
                    self.armed = false;
                } else {
                    self.r[CTRL] = old & !(v & 1 << 4) | v & 0xc;
                }
            }
            PORT => {
                assert!(v & 2 != 0, "this would disable the port");
                self.r[PORT] &= !(v & 0xe2_0000);
            }
            _ => self.r[i] = v,
        }
    }
    fn m32(&mut self, off: u32) -> u32 {
        self.mem32(PA + off as u64)
    }
    fn set32(&mut self, off: u32, v: u32) {
        self.put32(PA + off as u64, v)
    }
    fn set8(&mut self, off: u32, v: u8) {
        self.mem[off as usize] = v
    }
    fn now(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }
}

fn started(keep: bool) -> Mock {
    let mut m = Mock::new();
    start(&mut m, CAP, PA, 1000, keep);
    m
}

#[test]
fn text_from_before_the_cable_arrives() {
    let mut m = started(false);
    text(&mut m, b"first\nsecond\n");
    m.run(500);
    assert!(!configured(&mut m) && !connected(&mut m) && m.got.is_empty());
    m.plugged = true;
    m.run(100);
    assert!(configured(&mut m) && ever_configured(&mut m) && all_sent(&mut m));
    assert_eq!(m.received(), "first\r\nsecond\r\n");
    assert_eq!(m.r[PORT] & 0xe2_0000, 0, "port changes confirmed");
}

#[test]
fn both_rings_wrap() {
    let mut m = started(false);
    m.plugged = true;
    m.run(100);
    let mut want = String::new();
    for i in 0..60_000 {
        let line = format!("line {i} of a longer log\n");
        text(&mut m, line.as_bytes());
        want.push_str(&line.replace('\n', "\r\n"));
        m.clock += 10;
        poll(&mut m);
        m.step();
    }
    m.run(50);
    assert!(m.packets.len() > 1000 && want.len() > 20 * TEXT_LEN as usize);
    assert!(m.received() == want, "text differs");
    assert_eq!(m.enables, 1);
    // every transfer ends in a short packet, so the reader gets it at once
    assert!(m.packets.iter().all(|n| n % 1024 != 0));
}

#[test]
fn a_reader_that_stops_costs_text_not_time() {
    let mut m = started(false);
    m.plugged = true;
    m.run(100);
    m.reading = false;
    let line = [b'x'; 99];
    for _ in 0..1000 {
        text(&mut m, &line);
        text(&mut m, b"\n");
        poll(&mut m);
    }
    let t = m.clock;
    flush(&mut m, 200);
    assert!(m.clock - t < 210_000, "flush is bounded");
    assert!(!all_sent(&mut m));
    m.reading = true;
    m.run(100);
    text(&mut m, b"after\n");
    m.run(10);
    let got = m.received();
    assert!(got.ends_with(" bytes dropped, the other computer was not reading\r\nafter\r\n"), "{}", &got[got.len() - 90..]);
    let n: usize = got.split("[dbc] ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
    let sent = got.bytes().filter(|&b| b == b'x').count() + got.split("[dbc]").next().unwrap().matches('\n').count();
    assert!(n + sent == 100_000 || n + sent == 100_001, "{n} + {sent}");
}

#[test]
fn cable_pulled_in_the_middle() {
    let mut m = started(false);
    m.plugged = true;
    m.run(100);
    text(&mut m, b"one\n");
    m.run(5);
    m.reading = false;
    text(&mut m, b"two\n");
    m.run(5);
    m.unplug();
    text(&mut m, b"three\n");
    m.run(3000);
    assert!(!configured(&mut m));
    let t = m.clock;
    flush(&mut m, 200);
    assert!(m.clock - t < 1000, "nobody there: no waiting");
    m.reading = true;
    m.plugged = true;
    m.run(300);
    assert_eq!(m.received(), "one\r\ntwo\r\nthree\r\n");
    assert_eq!(m.enables, 2);
}

#[test]
fn stalled_pipe() {
    // cleared by the other computer: goes on where it was
    let mut m = started(false);
    m.plugged = true;
    m.run(100);
    m.fail_next = Some(6);
    text(&mut m, b"stalled\n");
    m.run(300);
    assert_eq!(m.received(), "");
    m.r[CTRL] &= !(1 << 2);
    m.run(5);
    assert_eq!((m.received().as_str(), m.enables), ("stalled\r\n", 1));
    // never cleared: starts over after a second
    m.fail_next = Some(6);
    text(&mut m, b"again\n");
    m.run(1500);
    assert_eq!((m.received().as_str(), m.enables), ("stalled\r\nagain\r\n", 2));
    // a transfer error
    m.fail_next = Some(4);
    text(&mut m, b"error\n");
    m.run(300);
    assert_eq!((m.received().as_str(), m.enables), ("stalled\r\nagain\r\nerror\r\n", 3));
}

#[test]
fn enumeration_that_hangs_is_tried_again() {
    let mut m = started(false);
    m.plugged = true;
    m.enumerates = false;
    m.run(2500);
    assert!(connected(&mut m) && !configured(&mut m));
    assert_eq!(m.enables, 2);
    m.enumerates = true;
    m.run(200);
    assert!(configured(&mut m));
}

#[test]
fn a_usb_driver_takes_the_controller() {
    for keep in [false, true] {
        let mut m = started(keep);
        m.plugged = true;
        m.run(100);
        text(&mut m, b"before\n");
        m.run(5);
        // HCRST: everything in the capability is gone, and it must not be touched until the reset is over
        let id = m.r[0];
        m.r = [0; 16];
        m.r[0] = id;
        m.r[CTRL] = 4 << 16;
        m.usbsts = 1 << 11;
        m.run(2000);
        assert_eq!(m.enables, 1);
        m.usbsts = 0;
        text(&mut m, b"after\n");
        m.run(3000);
        assert_eq!(m.enables, 1 + keep as u32);
        assert_eq!(m.received(), if keep { "before\r\nafter\r\n" } else { "before\r\n" });
    }
}

#[test]
fn firmware_reset_at_exit() {
    let mut m = started(false);
    m.plugged = true;
    m.run(100);
    assert!(!resume(&mut m, 100), "still on: left alone");
    let id = m.r[0];
    m.r = [0; 16];
    m.r[0] = id;
    m.r[CTRL] = 4 << 16;
    text(&mut m, b"kept\n");
    assert!(resume(&mut m, 100));
    m.run(100);
    assert_eq!(m.received(), "kept\r\n");
    // a reset that does not end
    m.r = [0; 16];
    m.r[0] = id;
    m.r[CTRL] = 4 << 16;
    m.usbsts = 1 << 11;
    let t = m.clock;
    assert!(!resume(&mut m, 100));
    assert!(m.clock - t < 110_000);
}

#[test]
fn registers_switched_off_for_a_moment() {
    let mut m = started(false);
    m.plugged = true;
    m.run(100);
    m.away = true;
    text(&mut m, b"pci probing\n");
    m.run(50);
    stop(&mut Mock { away: true, ..Mock::new() });
    assert_eq!(m.writes_while_away, 0);
    m.away = false;
    m.run(5);
    assert_eq!((m.received().as_str(), m.enables), ("pci probing\r\n", 1));
}

#[test]
fn nothing_without_the_capability() {
    // Supported Protocol (2) twice, then the end of the list
    let caps = |o: u32| match o {
        0x20 => 0x0000_0402,
        0x30 => 0x0000_0002,
        _ => panic!("read at {o:#x}"),
    };
    assert_eq!(find_cap(8, &mut |o| caps(o)), None);
    assert_eq!(find_cap(0, &mut |o| caps(o)), None);
    assert_eq!(find_cap(8, &mut |_| u32::MAX), None);
    assert_eq!(find_cap(8, &mut |o| if o == 0x30 { 0x0f_000a } else { caps(o) }), Some(0x30));
    // a list that never ends
    assert_eq!(find_cap(8, &mut |_| 0x0000_0101), None);
}

#[test]
fn several_controllers_and_options() {
    assert_eq!(pick(&[(false, false), (true, true)]), Some(1));
    assert_eq!(pick(&[(false, true), (true, true)]), Some(1));
    assert_eq!(pick(&[(false, false), (false, true)]), Some(1));
    assert_eq!(pick(&[(false, false), (false, false)]), None);
    let d = options("");
    assert_eq!((d.wait_ms, d.keep, d.loader_only), (300, false, false));
    assert_eq!(options("wait=60000\r\nkeep").wait_ms, WAIT_MAX_MS);
    assert!(options("wait=x keep").keep && options("loader-only").loader_only);
}

// ---- the kernel's part, against memory the test owns, with a controller on another thread ----

mod kernel {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[repr(C, align(4096))]
    struct Space {
        bar: [u32; 0x4000],
        region: [u8; REGION_LEN as usize],
        text: [u8; 0x1000],
        msgbuf: [u64; 3],
        panic: [u64; 2],
        panic_text: [u8; 256],
        kcount: u64,
        kring: [u8; 256],
        physmap: [u64; 2],
        pump: Pump,
    }

    /// Runs the real memory-mapped code; between the calls a Mock over the same bytes is the controller.
    struct Kernel {
        s: Box<Space>,
        m: Mock,
        call: unsafe extern "sysv64" fn(*mut Pump, u32),
    }

    impl Kernel {
        fn new(call: unsafe extern "sysv64" fn(*mut Pump, u32)) -> Self {
            let mut s: Box<Space> = unsafe { Box::new(std::mem::zeroed()) };
            let base = &raw const *s as u64;
            let mut m = Mock::new();
            start(&mut m, CAP, PA, 1000, false);
            m.plugged = true;
            m.run(1000);
            assert!(configured(&mut m));
            s.physmap = [base, base + std::mem::size_of::<Space>() as u64];
            s.msgbuf = [0x06_3061 | 0x1000 << 32, 0, s.text.as_ptr() as u64];
            s.panic = [s.panic_text.as_ptr() as u64; 2];
            s.pump = Pump {
                bar_pa: 0,
                region_pa: s.region.as_ptr() as u64 - base,
                physmap_base: s.physmap.as_ptr() as u64,
                physmap_max: s.physmap.as_ptr() as u64 + 8,
                msgbuf: s.msgbuf.as_ptr() as u64,
                panic: s.panic.as_ptr() as u64,
                kprintf_count: &raw const s.kcount as u64,
                kprintf_ring: s.kring.as_ptr() as u64,
                kprintf_len: 256,
                ticks_per_ms: 1,
                ..Default::default()
            };
            Kernel { s, m, call }
        }
        fn log(&mut self, t: &str) {
            for b in t.bytes() {
                let x = self.s.msgbuf[1] as usize;
                self.s.text[x] = b;
                self.s.msgbuf[1] = ((x + 1) % 0x1000) as u64;
            }
        }
        fn pump(&mut self, flush: bool) {
            self.s.region.copy_from_slice(&self.m.mem);
            self.s.bar[0] = 0x0110_0020;
            self.s.bar[CAP as usize / 4..][..16].copy_from_slice(&self.m.r);
            self.s.bar[CAP as usize / 4 + DB] = 0xffff;
            let p = &raw mut self.s.pump;
            unsafe { (self.call)(p, flush as u32) };
            self.m.mem.copy_from_slice(&self.s.region);
            let after: [u32; 16] = self.s.bar[CAP as usize / 4..][..16].try_into().unwrap();
            let before = self.m.r;
            for i in (4..16).filter(|&i| after[i] != before[i]) {
                self.m.w32(CAP + 4 * i as u32, after[i]);
            }
            if after[DB] != 0xffff {
                self.m.w32(CAP + 4, after[DB]);
            }
            self.m.clock += 1_000_000;
            self.m.step();
            std::thread::sleep(std::time::Duration::from_micros(10));
        }
    }

    pub fn check(call: unsafe extern "sysv64" fn(*mut Pump, u32)) {
        let mut k = Kernel::new(call);
        // before the kernel has its map of physical memory nothing happens
        let map = std::mem::take(&mut k.s.physmap);
        k.log("Darwin\n");
        k.pump(false);
        assert_eq!(k.s.pump.read, [0; 3]);
        k.s.physmap = map;
        // whole lines only, from each source
        k.log("line\nhalf");
        k.s.kring[..4].copy_from_slice(b"kp1\n");
        k.s.kcount = 4;
        k.s.pump.ticks_per_ms = 1 << 40;
        k.s.pump.next = 0;
        k.pump(false);
        k.s.pump.next = 0;
        k.pump(false);
        assert_eq!(k.m.received(), "Darwin\r\nline\r\nkp1\r\n");
        // at most once per millisecond
        k.log(" done\n");
        k.pump(false);
        assert_eq!(k.m.received().len(), 19);
        // another CPU has it
        k.s.pump.next = 0;
        k.s.pump.lock = 1;
        k.pump(false);
        assert_eq!(k.m.received().len(), 19);
        k.s.pump.lock = 0;
        k.pump(false);
        assert!(k.m.received().ends_with("half done\r\n"));
        // the message buffer goes round
        k.s.pump.ticks_per_ms = 1;
        k.s.pump.next = 0;
        let before = k.m.got.len();
        let mut want = String::new();
        for i in 0..400 {
            let l = format!("message {i} in a buffer of 4096\n");
            k.log(&l);
            want += &l.replace('\n', "\r\n");
            k.pump(false);
        }
        k.pump(false);
        assert_eq!(String::from_utf8_lossy(&k.m.got[before..]), want);
        // a panic: the text without a line end goes too, though a stopped CPU holds the lock
        k.log("last words");
        k.s.panic_text[..9].copy_from_slice(b"panic(cpu");
        k.s.panic[1] += 9;
        // a line of the log while the panic text is not to be read (packed for NVRAM)
        k.s.pump.next = 0;
        k.pump(false);
        assert_eq!(k.s.pump.read[2], 0);
        k.s.pump.lock = 1;
        k.s.pump.ticks_per_ms = 1000;
        k.pump(true);
        k.pump(true);
        assert!(k.m.received().ends_with("last wordspanic(cpu"), "{:?}", &k.m.received()[before..]);
        // the controller is gone: silent, and the kernel is not held up
        k.m.r[CTRL] = 0;
        k.log("later\n");
        k.pump(false);
        let t = std::time::Instant::now();
        k.pump(true);
        assert!(t.elapsed().as_millis() < 500);
        assert!(k.m.received().ends_with("panic(cpu"));
        assert_eq!(k.m.enables, 1);
    }

    #[test]
    fn sends_the_kernel_log() {
        check(kernel_pump);
    }

    /// A flush ends as soon as the other side has everything, and in time when it stops reading.
    #[test]
    fn flush_is_bounded() {
        let mut k = Kernel::new(kernel_pump);
        k.m.reading = false;
        k.s.pump.ticks_per_ms = 100_000;
        k.log("stuck\n");
        let done = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                for _ in 0..200 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    if done.load(Ordering::Relaxed) {
                        return;
                    }
                }
                eprintln!("flush did not come back");
                std::process::abort();
            });
            k.pump(true);
            done.store(true, Ordering::Relaxed);
        });
    }

    extern "C" {
        fn mmap(a: usize, n: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    }

    /// The code as the built loader copies it (ANATHEMA_XBOOT_EFI = the .efi): moved elsewhere it does the same, so it
    /// needs nothing outside itself.
    #[test]
    fn built_code_runs_on_its_own() {
        let Ok(path) = std::env::var("ANATHEMA_XBOOT_EFI") else {
            eprintln!("ANATHEMA_XBOOT_EFI not set, skipped");
            return;
        };
        let f = std::fs::read(path).unwrap();
        let r32 = |o: usize| u32::from_le_bytes(f[o..o + 4].try_into().unwrap()) as usize;
        let pe = r32(0x3c);
        let sections = pe + 24 + (r32(pe + 20) & 0xffff);
        let n = r32(pe + 4) >> 16;
        let sec = (0..n).map(|i| sections + 40 * i).find(|&s| &f[s..s + 5] == b".dbc\0").expect("no .dbc section");
        let code = &f[r32(sec + 20)..][..r32(sec + 8)];
        assert!(code.len() <= KERNEL_CODE_MAX);
        // code_start comes first and ends in the section's first ret; kernel_pump follows
        let entry = code.iter().position(|&b| b == 0xc3).unwrap() + 1;
        let entry = entry + code[entry..].iter().position(|&b| b != 0xcc && b != 0).unwrap();
        unsafe {
            let anonymous = if cfg!(target_os = "macos") { 0x1000 } else { 0x20 };
            let at = mmap(0, 0x4000, 7, 2 | anonymous, -1, 0);
            assert!(at as isize > 0);
            std::ptr::copy_nonoverlapping(code.as_ptr(), at, code.len());
            check(std::mem::transmute::<*mut u8, unsafe extern "sysv64" fn(*mut Pump, u32)>(at.add(entry)));
            // through the stub, which must keep the registers
            let stub_at = at as u64 + 0x3000;
            let mut k = Kernel::new(kernel_pump);
            k.log("stub\n");
            let params = at.add(0x3800).cast::<Pump>();
            params.write(k.s.pump);
            let s = stub(stub_at, at as u64 + entry as u64, params as u64, false);
            std::ptr::copy_nonoverlapping(s.as_ptr(), stub_at as *mut u8, s.len());
            k.s.region.copy_from_slice(&k.m.mem);
            k.s.bar[0] = 0x0110_0020;
            k.s.bar[CAP as usize / 4..][..16].copy_from_slice(&k.m.r);
            let mut regs = [1u64, 2, 3, 4, 5, 6, 7, 8, 9];
            std::arch::asm!("sub rsp, 8", "call {s}", "add rsp, 8", s = in(reg) stub_at,
                inout("rax") regs[0], inout("rcx") regs[1], inout("rdx") regs[2], inout("rsi") regs[3], inout("rdi") regs[4],
                inout("r8") regs[5], inout("r9") regs[6], inout("r10") regs[7], inout("r11") regs[8]);
            assert_eq!(regs, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
            assert_eq!(params.read().read[0], 5);
        }
    }
}
