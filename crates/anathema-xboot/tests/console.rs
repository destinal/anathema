#![cfg(feature = "console")]
use anathema_xboot::console::cmd::*;
use anathema_xboot::console::config::Config;
use anathema_xboot::console::human::{self, hexdump, parse_bdf, parse_num, Key, LineEdit};
use anathema_xboot::console::proto::*;
use anathema_xboot::console::usbser::*;
use anathema_xboot::console::wake::*;
use std::collections::HashMap;

// ---------- framing ----------

#[test]
fn checksum_matches_m1n1() {
    // m1n1 proxy.py: sum = 0xDEADBEEF; sum = sum * 31337 + (c ^ 0x5a); result ^ 0xADDEDBAD
    let py = |d: &[u8]| {
        let mut s: u64 = 0xDEADBEEF;
        for &c in d {
            s = (s * 31337 + (c ^ 0x5a) as u64) & 0xffff_ffff;
        }
        (s as u32) ^ 0xADDEDBAD
    };
    for d in [&b""[..], b"a", b"\xff\x55\xaa\x01", &[0u8; 60][..], &(0..=255).collect::<Vec<u8>>()[..]] {
        assert_eq!(checksum(d), py(d));
    }
    assert_eq!(checksum(b""), 0xDEADBEEF ^ 0xADDEDBAD);
}

#[test]
fn request_layout_is_m1n1s() {
    let r = Request::proxy(0x104, &[0x1000, 2, 3]);
    let b = r.encode();
    assert_eq!(&b[..4], &[0xff, 0x55, 0xaa, 0x01]);
    assert_eq!(u64::from_le_bytes(b[4..12].try_into().unwrap()), 0x104);
    assert_eq!(u64::from_le_bytes(b[12..20].try_into().unwrap()), 0x1000);
    assert_eq!(u64::from_le_bytes(b[28..36].try_into().unwrap()), 3);
    assert_eq!(u32::from_le_bytes(b[60..64].try_into().unwrap()), checksum(&b[..60]));
    let m = Request::mem(REQ_MEMWRITE, 0xdead0000, 0x40, 0x12345678).encode();
    assert_eq!(&m[..4], &[0xff, 0x55, 0xaa, 0x03]);
    assert_eq!(u64::from_le_bytes(m[4..12].try_into().unwrap()), 0xdead0000);
    assert_eq!(u64::from_le_bytes(m[12..20].try_into().unwrap()), 0x40);
    assert_eq!(u32::from_le_bytes(m[20..24].try_into().unwrap()), 0x12345678);
}

#[test]
fn reply_layout_and_decode() {
    let r = Reply::proxy(0x8010, -17, 0x1234);
    let b = r.encode();
    assert_eq!(b.len(), 36);
    assert_eq!(&b[..4], &[0xff, 0x55, 0xaa, 0x01]);
    assert_eq!(i32::from_le_bytes(b[4..8].try_into().unwrap()), ST_OK);
    let d = Reply::decode(&b).unwrap();
    assert_eq!(d.proxy_fields(), (0x8010, -17, 0x1234));
    let mut bad = b;
    bad[10] ^= 1;
    assert!(Reply::decode(&bad).is_none());
    let boot = Reply::boot(START_BOOT, 2, 0).encode();
    assert_eq!(&boot[..4], &[0xff, 0x55, 0xaa, 0x04]);
    let mem = Reply::mem(REQ_MEMREAD, ST_OK, 0xabcdef01).encode();
    assert_eq!(u32::from_le_bytes(mem[8..12].try_into().unwrap()), 0xabcdef01);
}

#[test]
fn event_layout() {
    let e = encode_event(1, b"abc");
    assert_eq!(&e[..4], &[0xff, 0x55, 0xaa, 0x05]);
    assert_eq!(u16::from_le_bytes([e[4], e[5]]), 3);
    assert_eq!(u16::from_le_bytes([e[6], e[7]]), 1);
    assert_eq!(u32::from_le_bytes(e[11..15].try_into().unwrap()), checksum(&e[..11]));
}

fn feed_all(f: &mut Framer, bytes: &[u8]) -> Vec<Fed> {
    bytes.iter().map(|&b| f.feed(b)).filter(|e| !matches!(e, Fed::Nothing | Fed::Started)).collect()
}

#[test]
fn framer_finds_packets_after_garbage_and_text() {
    let req = Request::proxy(P_NOP, &[]);
    let mut stream = b"hello\r\n\xff\x55garbage\xff\xff\x55".to_vec();
    stream.extend_from_slice(&req.encode());
    stream.extend_from_slice(b"more text");
    stream.extend_from_slice(&req.encode());
    let mut f = Framer::new();
    assert_eq!(feed_all(&mut f, &stream), vec![Fed::Packet(req), Fed::Packet(req)]);
}

#[test]
fn framer_reports_bad_checksum_and_resyncs() {
    let req = Request::proxy(0x8010, &[0x1b]);
    let mut bad = req.encode();
    bad[20] ^= 0x40;
    let mut f = Framer::new();
    let mut stream = bad.to_vec();
    stream.extend_from_slice(&req.encode());
    assert_eq!(feed_all(&mut f, &stream), vec![Fed::BadChecksum(REQ_PROXY), Fed::Packet(req)]);
}

#[test]
fn framer_reset_drops_a_half_packet() {
    let req = Request::proxy(P_NOP, &[]);
    let enc = req.encode();
    let mut f = Framer::new();
    for &b in &enc[..30] {
        f.feed(b);
    }
    assert!(f.collecting());
    f.reset();
    assert!(!f.collecting());
    assert_eq!(feed_all(&mut f, &enc), vec![Fed::Packet(req)]);
}

#[test]
fn framer_every_split_point() {
    // a packet whose bytes come in any two pieces is found once
    let req = Request::mem(REQ_MEMREAD, 0x1000, 16, 0);
    let enc = req.encode();
    for cut in 0..enc.len() {
        let mut f = Framer::new();
        let mut got = feed_all(&mut f, b"\x00\xff");
        got.extend(feed_all(&mut f, &enc[..cut]));
        got.extend(feed_all(&mut f, &enc[cut..]));
        assert_eq!(got, vec![Fed::Packet(req)], "cut {}", cut);
    }
}

// ---------- config ----------

#[test]
fn config_defaults_and_overrides() {
    // no file: listening, no wait, writes allowed
    let c = Config::default();
    assert_eq!((c.off, c.com1, c.usb, c.baud, c.wait_s, c.write), (false, true, true, 115200, Some(0), true));
    assert_eq!(Config::parse(b""), c);
    let c = Config::parse(b"# test\nchannel=usb baud=9600\r\nwait=20\nWRITE=0\n");
    assert_eq!((c.com1, c.usb, c.baud, c.wait_s, c.write), (false, true, 9600, Some(20), false));
    assert!(c.notes.is_empty());
    assert_eq!(Config::parse(b"wait=forever").wait_s, None);
    assert!(Config::parse(b"off").off);
    assert!(Config::parse(b"  OFF # no console\n").off);
    assert!(Config::parse(b"console=0").off);
    let c = Config::parse(b"channel=com1,usb baud=12 wait=9999 frob=1 lonely");
    assert_eq!((c.com1, c.usb, c.baud, c.wait_s), (true, true, 115200, Some(0)));
    assert_eq!(c.notes.len(), 4);
    let c = Config::parse(b"channel=com1");
    assert_eq!((c.com1, c.usb), (true, false));
    assert!(Config::parse(b"fail_screen=1").fail_screen);
    assert_eq!(Config::parse(b"wait=forever write=0").describe(), "channel=com1,usb baud=115200 wait=forever write=0");
}

// ---------- wake sequence ----------

fn naive_hits(stream: &[u8]) -> usize {
    stream.windows(WAKE.len()).filter(|w| *w == &WAKE[..]).count()
}

fn matcher_hits(stream: &[u8]) -> usize {
    let mut m = Matcher::default();
    stream.iter().filter(|&&b| m.feed(b)).count()
}

#[test]
fn wake_sequence_found_in_any_surroundings() {
    let mut s = b"~~xboot-wake~".to_vec();
    s.extend_from_slice(WAKE);
    s.extend_from_slice(b"~xboot");
    s.extend_from_slice(WAKE);
    s.extend_from_slice(WAKE);
    assert_eq!(matcher_hits(&s), 3);
    assert_eq!(naive_hits(&s), 3);
    // split anywhere between two feeds
    for cut in 0..WAKE.len() {
        let mut m = Matcher::default();
        assert!(!m.feed_all(&WAKE[..cut]));
        assert!(m.feed_all(&WAKE[cut..]), "cut {}", cut);
    }
    // the answer carries a REQ_BOOT message a client can find
    let a = ack();
    let at = a.windows(4).position(|w| w == [0xff, 0x55, 0xaa, 0x04]).unwrap();
    let r = Reply::decode(a[at..at + 36].try_into().unwrap()).unwrap();
    assert_eq!(u32::from_le_bytes(r.body[4..8].try_into().unwrap()), CODE_WOKEN);
}

/// xorshift, so the noise tests are the same on every run
fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

#[test]
fn noise_and_other_devices_never_wake() {
    // random line noise, 16 MiB
    let n = noise(16 << 20, 0x9e3779b97f4a7c15);
    assert_eq!(matcher_hits(&n), 0);
    // random printable text (a floating line at the wrong baud often looks like this)
    let t: Vec<u8> = noise(4 << 20, 7).iter().map(|b| 0x20 + b % 95).collect();
    assert_eq!(matcher_hits(&t), 0);
    // a Microsoft serial mouse moving: 3-byte packets with bit 6 set on the first
    let mut mouse = Vec::new();
    for (i, d) in noise(300_000, 3).chunks(2).enumerate() {
        mouse.extend_from_slice(&[0x40 | (i as u8 & 0x3f), d[0] & 0x3f, d.get(1).copied().unwrap_or(0) & 0x3f]);
    }
    assert_eq!(matcher_hits(&mouse), 0);
    // a 3D printer and an Arduino talking on their own
    let printer = b"ok T:210.0 /210.0 B:60.0 /60.0 @:64 B@:0\necho:busy: processing\nok\nwait\n// action:pause\n";
    let arduino = b"sensor=512 ~ temp=21.5C ~ xboot? wake? no\r\n";
    let mut talk = Vec::new();
    for _ in 0..20000 {
        talk.extend_from_slice(printer);
        talk.extend_from_slice(arduino);
    }
    assert_eq!(matcher_hits(&talk), 0);
    // almost the sequence: every single-byte change of it, back to back
    let mut near = Vec::new();
    for i in 0..WAKE.len() {
        let mut w = WAKE.to_vec();
        w[i] ^= 0x01;
        near.extend_from_slice(&w);
    }
    assert_eq!(matcher_hits(&near), 0);
    // and the matcher agrees with a plain search on noise with the sequence planted
    let mut planted = noise(100_000, 11);
    planted.splice(5000..5000, WAKE.iter().copied());
    planted.splice(70_000..70_000, WAKE.iter().copied());
    assert_eq!(matcher_hits(&planted), naive_hits(&planted));
    assert_eq!(matcher_hits(&planted), 2);
}

// ---------- usb serial ----------

#[test]
fn ftdi_divisors_match_an232b05() {
    // the 3 MHz (BM/R) clock: divisor rounded to the nearest eighth (AN232B-05)
    assert_eq!(ftdi_divisor(115200, false), (0x001a, 0));
    assert_eq!(ftdi_divisor(9600, false), (0x4138, 0));
    assert_eq!(ftdi_divisor(57600, false), (0xc034, 0)); // 52.083 -> 52 + 1/8
    assert_eq!(ftdi_divisor(38400, false), (0xc04e, 0));
    assert_eq!(ftdi_divisor(3_000_000, false), (0, 0));
    assert_eq!(ftdi_divisor(2_000_000, false), (1, 0));
    // H chips: 12 MHz base, bit 17 set; 115200 = 104 + 1/8
    assert_eq!(ftdi_divisor(115200, true), (0xc068, 2));
}

#[test]
fn ch34x_divisor() {
    // 48 MHz / (8 * 52) = 115384; ps 3, f 0, 256 - 52 = 0xcc
    assert_eq!(anathema_xboot::console::usbser::ch34x_divisor(115200), 0xcc83);
    let v = anathema_xboot::console::usbser::ch34x_divisor(9600);
    let (ps, f, div) = ((v & 3) as u32, (v >> 2 & 1) as u32, 256 - (v >> 8) as u64);
    let got = 48_000_000 / ((1u64 << (12 - 3 * ps - f)) * div);
    assert!(got.abs_diff(9600) * 100 / 9600 < 1, "{} for 9600", got);
}

fn ident(vid: u16, pid: u16, bcd: u16, ifn: u8, class: u8) -> Ident {
    Ident { vid, pid, bcd_device: bcd, if_number: ifn, if_class: class, ..Default::default() }
}

#[test]
fn identify_adapters_from_recorded_descriptors() {
    // descriptor fields as QEMU's usb-serial (FT232BM) and common adapters report them
    assert_eq!(identify(&ident(0x0403, 0x6001, 0x0400, 0, 0xff)), Some(Kind::Ftdi { h_clock: false, port: 0, multi: false }));
    assert_eq!(identify(&ident(0x0403, 0x6001, 0x0600, 0, 0xff)), Some(Kind::Ftdi { h_clock: false, port: 0, multi: false }));
    assert_eq!(identify(&ident(0x0403, 0x6014, 0x0900, 0, 0xff)), Some(Kind::Ftdi { h_clock: true, port: 1, multi: true }));
    assert_eq!(identify(&ident(0x0403, 0x6010, 0x0700, 1, 0xff)), Some(Kind::Ftdi { h_clock: true, port: 2, multi: true }));
    assert_eq!(identify(&ident(0x10c4, 0xea60, 0x0100, 0, 0xff)), Some(Kind::Cp210x { iface: 0 }));
    assert_eq!(identify(&ident(0x1a86, 0x7523, 0x0263, 0, 0xff)), Some(Kind::Ch34x));
    assert_eq!(identify(&ident(0x067b, 0x2303, 0x0300, 0, 0xff)), Some(Kind::Pl2303 { hxn: false }));
    assert_eq!(identify(&ident(0x067b, 0x23a3, 0x0605, 0, 0xff)), Some(Kind::Pl2303 { hxn: true }));
    // CDC-ACM (a Pico or an Arduino): the data interface 1 is driven, requests go to interface 0
    assert_eq!(identify(&ident(0x2e8a, 0x000a, 0x0100, 1, 0x0a)), Some(Kind::CdcAcm { comm: 0 }));
    assert_eq!(identify(&ident(0x2e8a, 0x000a, 0x0100, 0, 0x02)), None);
    // a keyboard, a mass storage stick
    assert_eq!(identify(&ident(0x0627, 0x0001, 0, 0, 0x03)), None);
    assert_eq!(identify(&ident(0x46f4, 0x0001, 0, 0, 0x08)), None);
}

#[test]
fn listen_then_wake_sequences() {
    // listening touches no modem line and sends nothing: a device at the other end notices nothing
    // the requests that move DTR/RTS (or reset the chip) on each kind
    let modem_of = |k: &Kind, c: &Ctl| match k {
        Kind::Ftdi { .. } => matches!((c.request_type, c.request), (0x40, 0) | (0x40, 1)),
        Kind::Cp210x { .. } => matches!((c.request_type, c.request), (0x41, 0x07) | (0x41, 0x13)),
        Kind::Ch34x => matches!((c.request_type, c.request), (0x40, 0xa4)),
        Kind::Pl2303 { .. } | Kind::CdcAcm { .. } => matches!((c.request_type, c.request), (0x21, 0x22)),
    };
    for k in [
        Kind::Ftdi { h_clock: false, port: 0, multi: false },
        Kind::Ftdi { h_clock: true, port: 1, multi: true },
        Kind::Cp210x { iface: 0 },
        Kind::Ch34x,
        Kind::Pl2303 { hxn: false },
        Kind::Pl2303 { hxn: true },
        Kind::CdcAcm { comm: 0 },
    ] {
        let l = listen_requests(&k, 115200);
        assert!(!l.is_empty());
        assert!(!l.iter().any(|c| modem_of(&k, c)), "{:?} listens with a modem-line request", k);
        let w = wake_requests(&k);
        assert_eq!(w.len(), 1);
        assert!(modem_of(&k, &w[0]));
    }
    let ftdi = listen_requests(&Kind::Ftdi { h_clock: false, port: 0, multi: false }, 115200);
    let t: Vec<(u8, u8, u16, u16)> = ftdi.iter().map(|c| (c.request_type, c.request, c.value, c.index)).collect();
    assert_eq!(t, vec![(0x40, 2, 0, 0), (0x40, 4, 8, 0), (0x40, 3, 0x1a, 0), (0x40, 9, 2, 0)]);
    assert_eq!(wake_requests(&Kind::Ftdi { h_clock: false, port: 0, multi: false })[0].value, 0x0303);
    let cp = listen_requests(&Kind::Cp210x { iface: 0 }, 115200);
    assert_eq!(cp[0].request, 0x00);
    assert_eq!((cp[2].request_type, cp[2].request, &cp[2].data[..]), (0x41, 0x1e, &115200u32.to_le_bytes()[..]));
    let acm = listen_requests(&Kind::CdcAcm { comm: 2 }, 115200);
    assert_eq!((acm[0].request_type, acm[0].request, acm[0].index), (0x21, 0x20, 2));
    assert_eq!(acm[0].data, vec![0x00, 0xc2, 0x01, 0x00, 0, 0, 8]);
    assert_eq!((wake_requests(&Kind::CdcAcm { comm: 2 })[0].index, wake_requests(&Kind::CdcAcm { comm: 2 })[0].value), (2, 3));
    let ch = listen_requests(&Kind::Ch34x, 115200);
    assert_eq!(ch[0].data_in, 2);
    assert!(ch.iter().any(|c| c.request == 0x9a && c.value == 0x1312 && c.index == 0xcc83));
    let pl = listen_requests(&Kind::Pl2303 { hxn: false }, 115200);
    assert_eq!(pl.len(), 12);
    assert_eq!(pl[11].request, 0x20);
    assert_eq!(listen_requests(&Kind::Pl2303 { hxn: true }, 115200).len(), 1);
}

#[test]
fn ftdi_status_bytes_are_stripped() {
    let k = Kind::Ftdi { h_clock: false, port: 0, multi: false };
    let mut out = Vec::new();
    strip_in(&k, &[0x01, 0x60], 64, &mut out);
    assert!(out.is_empty());
    let mut pkt = vec![0x01, 0x60];
    pkt.extend((0..62).map(|i| i as u8));
    pkt.extend([0x01, 0x60, 0xaa, 0xbb]);
    strip_in(&k, &pkt, 64, &mut out);
    assert_eq!(out.len(), 64);
    assert_eq!(&out[62..], &[0xaa, 0xbb]);
    let mut raw = Vec::new();
    strip_in(&Kind::Ch34x, b"xy", 32, &mut raw);
    assert_eq!(raw, b"xy");
}

// ---------- commands ----------

#[derive(Default)]
struct Mock {
    mem: HashMap<u64, u8>,
    ports: HashMap<u16, u32>,
    msrs: HashMap<u32, u64>,
    pci: HashMap<(u32, u16), u32>,
    files: HashMap<String, Vec<u8>>,
    vars: Vec<([u8; 16], String, Vec<u8>)>,
    xb: Option<XbState>,
    allocs: Vec<u64>,
    next: u64,
    calls: Vec<(u64, [u64; 5])>,
    tco_hw: Vec<Option<u32>>,
}

impl Mock {
    fn new() -> Mock {
        let mut m = Mock { xb: Some(XbState::new("test".into())), next: 0x10_0000, ..Default::default() };
        for a in 0x1000..0x2000u64 {
            m.mem.insert(a, a as u8);
        }
        m
    }
    // host strings handed over by address: read them for real
    fn host(addr: u64, out: &mut [u8]) -> bool {
        if addr < 0x1_0000_0000 {
            return false;
        }
        unsafe { std::ptr::copy_nonoverlapping(addr as *const u8, out.as_mut_ptr(), out.len()) };
        true
    }
}

impl Machine for Mock {
    fn read(&mut self, addr: u64, width: u8) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..width as u64 {
            v |= (*self.mem.get(&(addr + i))? as u64) << (8 * i);
        }
        Some(v)
    }
    fn write(&mut self, addr: u64, width: u8, v: u64) -> bool {
        if (0..width as u64).any(|i| !self.mem.contains_key(&(addr + i))) {
            return false;
        }
        for i in 0..width as u64 {
            self.mem.insert(addr + i, (v >> (8 * i)) as u8);
        }
        true
    }
    fn copy_in(&mut self, addr: u64, out: &mut [u8]) -> bool {
        if Mock::host(addr, out) {
            return true;
        }
        for (i, b) in out.iter_mut().enumerate() {
            match self.mem.get(&(addr + i as u64)) {
                Some(v) => *b = *v,
                None => return false,
            }
        }
        true
    }
    fn copy_out(&mut self, addr: u64, data: &[u8]) -> bool {
        if (0..data.len() as u64).any(|i| !self.mem.contains_key(&(addr + i))) {
            return false;
        }
        for (i, b) in data.iter().enumerate() {
            self.mem.insert(addr + i as u64, *b);
        }
        true
    }
    fn memcpy(&mut self, dst: u64, src: u64, len: u64, _w: u8) -> bool {
        let mut b = vec![0; len as usize];
        self.copy_in(src, &mut b) && self.copy_out(dst, &b)
    }
    fn memset(&mut self, dst: u64, v: u64, len: u64, w: u8) -> bool {
        let pat: Vec<u8> = (0..len).map(|i| (v >> (8 * (i % w as u64))) as u8).collect();
        self.copy_out(dst, &pat)
    }
    fn port_in(&mut self, port: u16, width: u8) -> u32 {
        let v = *self.ports.get(&port).unwrap_or(&0xffff_ffff);
        if width == 4 { v } else { v & ((1 << (8 * width)) - 1) }
    }
    fn port_out(&mut self, port: u16, _width: u8, v: u32) {
        self.ports.insert(port, v);
    }
    fn rdmsr(&mut self, msr: u32) -> Option<u64> {
        self.msrs.get(&msr).copied()
    }
    fn wrmsr(&mut self, msr: u32, v: u64) -> bool {
        self.msrs.insert(msr, v);
        true
    }
    fn cpuid(&mut self, leaf: u32, sub: u32) -> [u32; 4] {
        [leaf, sub, 0x6c65746e, 0x49656e69]
    }
    fn pci_read(&mut self, sbdf: u32, off: u16, width: u8) -> Option<u32> {
        let v = *self.pci.get(&(sbdf, off & !3)).unwrap_or(&0xffff_ffff);
        let v = v >> (8 * (off & 3));
        Some(if width == 4 { v } else { v & ((1 << (8 * width)) - 1) })
    }
    fn pci_write(&mut self, sbdf: u32, off: u16, _width: u8, v: u32) -> bool {
        self.pci.insert((sbdf, off), v);
        true
    }
    fn acpi_tables(&mut self) -> Vec<AcpiEntry> {
        vec![AcpiEntry { sig: *b"FACP", addr: 0x1000, len: 16 }, AcpiEntry { sig: *b"SSDT", addr: 0x1100, len: 8 }, AcpiEntry { sig: *b"SSDT", addr: 0x1200, len: 4 }]
    }
    fn memory_map(&mut self) -> Vec<MemDesc> {
        vec![MemDesc { ty: 7, phys: 0x100000, virt: 0, pages: 256, attr: 0xf }]
    }
    fn var_read(&mut self, guid: &[u8; 16], name: &str) -> Result<(u32, Vec<u8>), u64> {
        self.vars.iter().find(|v| &v.0 == guid && v.1 == name).map(|v| (7, v.2.clone())).ok_or(0x8000_0000_0000_000e)
    }
    fn var_list(&mut self) -> Vec<([u8; 16], String)> {
        self.vars.iter().map(|v| (v.0, v.1.clone())).collect()
    }
    fn var_write(&mut self, guid: &[u8; 16], name: &str, _attrs: u32, data: &[u8]) -> Result<(), u64> {
        self.vars.push((*guid, name.into(), data.to_vec()));
        Ok(())
    }
    fn file_list(&mut self, path: &str) -> Result<Vec<DirEntry>, u64> {
        Ok(self.files.iter().filter(|(k, _)| k.starts_with(path)).map(|(k, v)| DirEntry { dir: false, size: v.len() as u64, name: k.clone() }).collect())
    }
    fn file_read(&mut self, path: &str) -> Result<Vec<u8>, u64> {
        self.files.get(path).cloned().ok_or(0x8000_0000_0000_000e)
    }
    fn file_write(&mut self, path: &str, data: &[u8]) -> Result<(), u64> {
        self.files.insert(path.into(), data.to_vec());
        Ok(())
    }
    fn file_delete(&mut self, path: &str) -> Result<(), u64> {
        self.files.remove(path).map(|_| ()).ok_or(0x8000_0000_0000_000e)
    }
    fn alloc(&mut self, size: u64, _align: u64) -> Option<u64> {
        let p = self.next;
        self.next += (size + 0xfff) & !0xfff;
        for a in p..p + size {
            self.mem.insert(a, 0);
        }
        self.allocs.push(p);
        Some(p)
    }
    fn free(&mut self, addr: u64) -> bool {
        self.allocs.retain(|&a| a != addr);
        true
    }
    fn udelay(&mut self, _us: u64) {}
    fn call(&mut self, f: u64, args: [u64; 5]) -> u64 {
        self.calls.push((f, args));
        42
    }
    fn image_base(&mut self) -> u64 {
        0x7000_0000
    }
    fn take_faults(&mut self) -> u64 {
        3
    }
    fn iodev_can_read(&mut self, id: u64) -> Option<u64> {
        (id == 0).then_some(0)
    }
    fn iodev_can_write(&mut self, id: u64) -> Option<bool> {
        (id == 0).then_some(true)
    }
    fn iodev_read(&mut self, id: u64, buf: &mut [u8]) -> Option<usize> {
        (id == 0).then(|| {
            buf[..2].copy_from_slice(b"hi");
            2
        })
    }
    fn iodev_write(&mut self, id: u64, data: &[u8]) -> Option<usize> {
        (id == 0).then_some(data.len())
    }
    fn iodev_set_usage(&mut self, id: u64, _usage: u64) -> bool {
        id == 0
    }
    fn iodev_whoami(&mut self) -> u64 {
        0
    }
    fn channels(&mut self) -> String {
        "0 com1\n".into()
    }
    fn xb(&mut self) -> &mut XbState {
        self.xb.as_mut().unwrap()
    }
    fn tco_probe(&mut self) -> String {
        "lpc 8086:2918".into()
    }
    fn tco_now(&mut self, secs: Option<u32>) -> Result<String, String> {
        self.tco_hw.push(secs);
        Ok("done".into())
    }
}

fn run(d: &mut Dispatcher, m: &mut Mock, op: u64, a: &[u64]) -> (i64, u64) {
    let mut args = [0u64; 6];
    args[..a.len()].copy_from_slice(a);
    let o = d.run(m, op, args);
    (o.status, o.retval)
}

#[test]
fn m1n1_numbers_are_m1n1s() {
    // from m1n1 1.9.9 src/proxy.h
    assert_eq!((P_NOP, P_EXIT, P_CALL, P_GET_BOOTARGS, P_GET_BASE, P_SET_BAUD, P_UDELAY, P_REBOOT), (0, 1, 2, 3, 4, 5, 6, 0x10));
    assert_eq!((P_WRITE64, P_READ64, P_SET64, P_CLEAR64, P_MASK64, P_WRITEREAD64), (0x100, 0x104, 0x108, 0x10c, 0x110, 0x114));
    assert_eq!((P_MEMCPY64, P_MEMSET64, P_XZDEC, P_GZDEC), (0x200, 0x204, 0x400, 0x401));
    assert_eq!((P_MALLOC, P_MEMALIGN, P_FREE), (0x601, 0x602, 0x603));
    assert_eq!((P_IODEV_SET_USAGE, P_IODEV_WHOAMI), (0x900, 0x905));
}

#[test]
fn register_commands_and_widths() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(true);
    assert_eq!(run(&mut d, &mut m, P_READ64, &[0x1000]), (S_OK, 0x0706050403020100));
    assert_eq!(run(&mut d, &mut m, P_READ32 , &[0x1004]), (S_OK, 0x07060504));
    assert_eq!(run(&mut d, &mut m, P_READ64 + 2, &[0x1002]), (S_OK, 0x0302));
    assert_eq!(run(&mut d, &mut m, P_READ64 + 3, &[0x10ff]), (S_OK, 0xff));
    assert_eq!(run(&mut d, &mut m, P_WRITE64 + 1, &[0x1100, 0x1_aabbccdd]), (S_OK, 0));
    assert_eq!(run(&mut d, &mut m, P_READ32, &[0x1100]), (S_OK, 0xaabbccdd));
    assert_eq!(run(&mut d, &mut m, P_SET64 + 1, &[0x1100, 0x0f]), (S_OK, 0xaabbccdf));
    assert_eq!(run(&mut d, &mut m, P_CLEAR64 + 1, &[0x1100, 0xff]), (S_OK, 0xaabbcc00));
    // mask: (args[1] = clear, args[2] = set)
    assert_eq!(run(&mut d, &mut m, P_MASK64 + 1, &[0x1100, 0xffff0000, 0x12340000]), (S_OK, 0x1234cc00));
    assert_eq!(run(&mut d, &mut m, P_WRITEREAD8, &[0x1100, 0x5a]), (S_OK, 0x5a));
    // unmapped: a fault, not a crash
    assert_eq!(run(&mut d, &mut m, P_READ64, &[0x9000_0000]).0, S_FAULT);
    assert_eq!(run(&mut d, &mut m, P_WRITE64, &[0x9000_0000, 1]).0, S_FAULT);
}
const P_READ32: u64 = P_READ64 + 1;

#[test]
fn writes_need_write_1_except_scratch() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(false);
    assert_eq!(run(&mut d, &mut m, P_READ64, &[0x1000]).0, S_OK);
    for (op, a) in [
        (P_WRITE64, vec![0x1000, 1]),
        (P_SET64, vec![0x1000, 1]),
        (P_MEMSET64, vec![0x1000, 0, 8]),
        (P_MEMCPY64, vec![0x1000, 0x1100, 8]),
        (P_CALL, vec![0x1000]),
        (P_X_OUT8, vec![0x80, 1]),
        (P_X_WRMSR, vec![0x10, 1]),
        (P_X_PCI_WRITE, vec![0, 4, 2, 6]),
        (P_X_FILE_WRITE, vec![0, 0, 0, 0]),
        (P_X_FILE_DELETE, vec![0, 0]),
        (P_X_LOAD_IMAGE, vec![0x1000, 0x1000]),
        (P_X_VAR_WRITE, vec![0; 6]),
    ] {
        assert_eq!(run(&mut d, &mut m, op, &a).0, S_DENIED, "op {:#x}", op);
    }
    assert!(m.calls.is_empty());
    assert_eq!(m.ports.get(&0x80), None);
    // the host's own buffer is writable without write=1
    let (st, p) = run(&mut d, &mut m, P_MALLOC, &[64]);
    assert_eq!(st, S_OK);
    assert_eq!(run(&mut d, &mut m, P_WRITE64, &[p + 8, 0x1122]).0, S_OK);
    assert_eq!(run(&mut d, &mut m, P_WRITE64, &[p + 60, 0x1122]).0, S_DENIED, "8 bytes at +60 cross the end");
    assert_eq!(run(&mut d, &mut m, P_MEMSET8, &[p, 0xaa, 64]).0, S_OK);
    assert!(d.may_write(p, 64));
    assert_eq!(run(&mut d, &mut m, P_FREE, &[p]).0, S_OK);
    assert!(!d.may_write(p, 1));
    assert_eq!(run(&mut d, &mut m, P_FREE, &[0x1000]).0, S_INVAL, "never frees what it did not hand out");
}

#[test]
fn calls_ports_msrs_cpuid() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(true);
    assert_eq!(run(&mut d, &mut m, P_CALL, &[0xf000, 1, 2, 3, 4, 5]), (S_OK, 42));
    assert_eq!(m.calls, vec![(0xf000, [1, 2, 3, 4, 5])]);
    m.ports.insert(0x3fd, 0x60);
    assert_eq!(run(&mut d, &mut m, P_X_IN8, &[0x3fd]), (S_OK, 0x60));
    assert_eq!(run(&mut d, &mut m, P_X_IN8, &[0x10000]).0, S_INVAL);
    assert_eq!(run(&mut d, &mut m, P_X_OUT16, &[0x70, 0x1234]).0, S_OK);
    assert_eq!(m.ports[&0x70], 0x1234);
    assert_eq!(run(&mut d, &mut m, P_X_RDMSR, &[0x1b]).0, S_FAULT, "an msr the cpu does not have");
    assert_eq!(run(&mut d, &mut m, P_X_WRMSR, &[0x1b, 0xfee00900]).0, S_OK);
    assert_eq!(run(&mut d, &mut m, P_X_RDMSR, &[0x1b]), (S_OK, 0xfee00900));
    assert_eq!(run(&mut d, &mut m, P_X_CPUID, &[0x8000_0002, 1]), (S_OK, 16));
    assert_eq!(&d.result[..8], &[2, 0, 0, 0x80, 1, 0, 0, 0]);
    assert_eq!(run(&mut d, &mut m, P_X_RESULT, &[]).1, d.result.as_ptr() as u64);
    assert_eq!(run(&mut d, &mut m, P_GET_BASE, &[]), (S_OK, 0x7000_0000));
    assert_eq!(run(&mut d, &mut m, P_GET_EXC_COUNT, &[]), (S_OK, 3));
    assert_eq!(run(&mut d, &mut m, P_GET_BOOTARGS, &[]), (S_OK, 0));
}

#[test]
fn unsupported_commands_answer_badcmd() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(true);
    // EL calls, cache ops, SMP, kboot, pmgr, DART, hypervisor, framebuffer, NVMe, display, XZ
    for op in [0x009u64, 0x00a, 0x011, 0x013, 0x300, 0x30b, 0x500, 0x700, 0x800, 0xb00, 0xc00, 0xc02, 0xd00, 0xf00, 0x1100, 0x1400, P_XZDEC, 0x7fff, 0x80aa] {
        assert_eq!(run(&mut d, &mut m, op, &[]).0, S_BADCMD, "op {:#x}", op);
    }
}

#[test]
fn memcpy_memset_and_gzdec() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(true);
    assert_eq!(run(&mut d, &mut m, P_MEMCPY64 + 3, &[0x1800, 0x1000, 16]).0, S_OK);
    assert_eq!(m.read(0x1808, 8), Some(0x0f0e0d0c0b0a0908));
    assert_eq!(run(&mut d, &mut m, P_MEMSET64 + 1, &[0x1800, 0xdeadbeef, 8]).0, S_OK);
    assert_eq!(m.read(0x1800, 8), Some(0xdeadbeefdeadbeef));
    // python gzip (mtime 0) of "hello hello hello\n"
    let gz: &[u8] = &[
        0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x40,
        0x90, 0x5c, 0x00, 0x3b, 0x7c, 0x8a, 0xdf, 0x12, 0x00, 0x00, 0x00,
    ];
    let (_, src) = run(&mut d, &mut m, P_MALLOC, &[gz.len() as u64]);
    m.copy_out(src, gz);
    let (_, dst) = run(&mut d, &mut m, P_MALLOC, &[64]);
    assert_eq!(run(&mut d, &mut m, P_GZDEC, &[src, gz.len() as u64, dst, 64]), (S_OK, 18));
    let mut out = [0u8; 18];
    m.copy_in(dst, &mut out);
    assert_eq!(&out, b"hello hello hello\n");
    // too small a buffer / broken data
    assert_eq!(run(&mut d, &mut m, P_GZDEC, &[src, gz.len() as u64, dst, 4]).1 as i64, -5);
    m.write(src + 12, 1, 0);
    assert_eq!(run(&mut d, &mut m, P_GZDEC, &[src, gz.len() as u64, dst, 64]).1 as i64, -3);
}

#[test]
fn tables_files_vars() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(false);
    assert_eq!(run(&mut d, &mut m, P_X_ACPI_LIST, &[]), (S_OK, 48));
    assert_eq!(&d.result[16..20], b"SSDT");
    assert_eq!(run(&mut d, &mut m, P_X_ACPI_GET, &[sig_u32(b"SSDT"), 1]), (S_OK, 4));
    assert_eq!(d.result, vec![0, 1, 2, 3]);
    assert_eq!(run(&mut d, &mut m, P_X_ACPI_GET, &[sig_u32(b"SSDT"), 2]).0, S_INVAL);
    assert_eq!(run(&mut d, &mut m, P_X_MEMMAP, &[]), (S_OK, 40));
    m.files.insert("\\anathema\\xargs.txt".into(), b"-v".to_vec());
    let p = "\\anathema\\xargs.txt";
    assert_eq!(run(&mut d, &mut m, P_X_FILE_READ, &[p.as_ptr() as u64, p.len() as u64]), (S_OK, 2));
    assert_eq!(run(&mut d, &mut m, P_X_FILE_LIST, &[p.as_ptr() as u64, 9]).0, S_OK);
    assert_eq!(String::from_utf8_lossy(&d.result), "f 2 \\anathema\\xargs.txt\n");
    let missing = "\\nope";
    assert_eq!(run(&mut d, &mut m, P_X_FILE_READ, &[missing.as_ptr() as u64, 5]), (S_FAILED, 0x8000_0000_0000_000e));
    // variables: read anywhere, write only to Anathema's own GUID
    let g = parse_guid("8be4df61-93ca-11d2-aa0d-00e098032b8c").unwrap();
    assert_eq!(fmt_guid(&g), "8be4df61-93ca-11d2-aa0d-00e098032b8c");
    m.vars.push((g, "BootOrder".into(), vec![1, 0]));
    let n = "BootOrder";
    assert_eq!(run(&mut d, &mut m, P_X_VAR_READ, &[g.as_ptr() as u64, n.as_ptr() as u64, n.len() as u64]), (S_OK, 6));
    assert_eq!(&d.result[4..], &[1, 0]);
    let mut d = Dispatcher::new(true);
    let data = [9u8];
    assert_eq!(run(&mut d, &mut m, P_X_VAR_WRITE, &[g.as_ptr() as u64, n.as_ptr() as u64, 9, 7, data.as_ptr() as u64, 1]).0, S_DENIED);
    let own = ANATHEMA_VAR_GUID;
    assert_eq!(run(&mut d, &mut m, P_X_VAR_WRITE, &[own.as_ptr() as u64, n.as_ptr() as u64, 9, 7, data.as_ptr() as u64, 1]).0, S_OK);
    assert_eq!(fmt_guid(&ANATHEMA_VAR_GUID), "a5b3c1f0-7e2d-4c8a-9b61-3d0e5f2a8c47");
}

#[test]
fn pci_list_with_msi() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(false);
    let xhci = 0x0000_0010u32; // 00:02.0
    m.pci.insert((xhci, 0), 0x000d_1b36);
    m.pci.insert((xhci, 4), 0x0010_0006);
    m.pci.insert((xhci, 8), 0x0c03_3001);
    m.pci.insert((xhci, 0xc), 0);
    m.pci.insert((xhci, 0x34), 0x90);
    m.pci.insert((xhci, 0x90), 0x000f_7011); // msi-x, 16 entries, next 0x70
    m.pci.insert((xhci, 0x70), 0x0086_0005); // msi, multiple message capable 8 (3 << 1... 0x86 >> 1 & 7 = 3)
    assert_eq!(run(&mut d, &mut m, P_X_PCI_LIST, &[0]), (S_OK, 16));
    let r = &d.result;
    assert_eq!(u32::from_le_bytes(r[0..4].try_into().unwrap()), xhci);
    assert_eq!((r[13], u16::from_le_bytes([r[14], r[15]])), (8, 16));
    assert_eq!(run(&mut d, &mut m, P_X_PCI_READ, &[xhci as u64, 2, 2]), (S_OK, 0x000d));
    assert_eq!(run(&mut d, &mut m, P_X_PCI_READ, &[xhci as u64, 3, 2]).0, S_INVAL);
}

#[test]
fn xboot_state_args_and_patches() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(false);
    assert_eq!(run(&mut d, &mut m, P_X_ARGS_GET, &[]).0, S_NOTYET);
    assert_eq!(run(&mut d, &mut m, P_X_DEVTREE, &[]).0, S_NOTYET);
    let a = "-v keepsyms=1";
    assert_eq!(run(&mut d, &mut m, P_X_ARGS_SET, &[a.as_ptr() as u64, a.len() as u64]).0, S_OK);
    assert_eq!(m.xb().args.as_deref(), Some("-v keepsyms=1"));
    assert!(m.xb().args_dirty);
    // at ready the boot-uuid is in the device tree already
    let u = "boot-uuid=96FF3B73-D914-4135-B7C8-1319DE894F26";
    m.xb().uuid_fixed = Some(Some(u[10..].into()));
    let same = format!("{} -v", u);
    assert_eq!(run(&mut d, &mut m, P_X_ARGS_SET, &[same.as_ptr() as u64, same.len() as u64]).0, S_OK);
    assert_eq!(run(&mut d, &mut m, P_X_ARGS_SET, &[a.as_ptr() as u64, a.len() as u64]).0, S_INVAL);
    assert!(String::from_utf8_lossy(&d.result).contains("boot-uuid"));
    m.xb().patches = vec![
        PatchRow { va: 0xffffff8000100000, list: "early-vm", why: "one", used: true },
        PatchRow { va: 0xffffff8000200000, list: "amd", why: "two", used: false },
    ];
    m.xb().xskip = Some(vec![0xffffff8000200000]);
    assert!(m.xb().patch_table().contains("off"));
    assert_eq!(run(&mut d, &mut m, P_X_PATCH_SET, &[0, 0]).0, S_OK);
    assert_eq!(run(&mut d, &mut m, P_X_PATCH_SET, &[1, 1]).0, S_OK);
    assert_eq!(run(&mut d, &mut m, P_X_PATCH_SET, &[5, 1]).0, S_INVAL);
    assert_eq!(run(&mut d, &mut m, P_X_PATCH_SET, &[u64::MAX, 1, 0x1234]).0, S_INVAL);
    let xb = m.xb();
    assert!(xb.skipped(0xffffff8000100000) && !xb.skipped(0xffffff8000200000));
    assert_eq!(xb.effective_skip(&[0xffffff8000200000, 7]), vec![7, 0xffffff8000100000]);
    // the log keeps everything and can be read from an offset
    xb.push_log(b"line one\n");
    xb.push_log(b"line two\n");
    assert_eq!(run(&mut d, &mut m, P_X_LOG, &[9]), (S_OK, 17));
    assert_eq!(u64::from_le_bytes(d.result[..8].try_into().unwrap()), 18);
    assert_eq!(&d.result[8..], b"line two\n");
    let info = run(&mut d, &mut m, P_X_INFO, &[]).1;
    assert_eq!((info & 0xff, info >> 8 & 1, info >> 16 & 0xff, info >> 32), (X_VERSION, 0, 1, 64));
    assert_eq!(d.run(&mut m, P_X_BOOT, [1, 0, 0, 0, 0, 0]).after, After::Continue);
    assert_eq!(d.run(&mut m, P_X_BOOT, [1, 0, 0, 0, 0, 0]).retval, 1, "at start there is a ready stop to come");
    m.xb().stage = Stage::Ready;
    assert_eq!(d.run(&mut m, P_X_BOOT, [1, 0, 0, 0, 0, 0]).retval, 0, "after ready the loader boots");
    m.xb().stage = Stage::Start;
    assert_eq!(d.run(&mut m, P_X_BOOT, [0; 6]).after, After::Boot);
    assert_eq!(d.run(&mut m, P_EXIT, [0; 6]).after, After::Boot);
    assert_eq!(d.run(&mut m, P_REBOOT, [0; 6]).after, After::Reboot);
    assert_eq!(d.run(&mut m, P_SET_BAUD, [9600, 2, 0x55aa55aa, 0, 0, 0]).after, After::SetBaud { baud: 9600, count: 2, pattern: 0x55aa55aa });
    assert_eq!(d.run(&mut m, P_SET_BAUD, [7, 0, 0, 0, 0, 0]).status, S_INVAL);
}

#[test]
fn iodev_commands() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(false);
    let (_, p) = run(&mut d, &mut m, P_MALLOC, &[16]);
    assert_eq!(run(&mut d, &mut m, P_IODEV_READ, &[0, p, 16]), (S_OK, 2));
    assert_eq!(m.read(p, 2), Some(0x6968));
    assert_eq!(run(&mut d, &mut m, P_IODEV_READ, &[0, 0x1000, 16]).0, S_DENIED);
    assert_eq!(run(&mut d, &mut m, P_IODEV_WRITE, &[0, 0x1000, 5]), (S_OK, 5));
    assert_eq!(run(&mut d, &mut m, P_IODEV_READ, &[7, p, 16]).0, S_INVAL);
    assert_eq!(run(&mut d, &mut m, P_IODEV_WHOAMI, &[]), (S_OK, 0));
    assert_eq!(run(&mut d, &mut m, P_IODEV_CAN_WRITE, &[0]), (S_OK, 1));
}

// ---------- typed console ----------

fn typed(d: &mut Dispatcher, m: &mut Mock, line: &str) -> (String, After) {
    let mut s = String::new();
    let a = human::run_line(d, m, line, &mut |t| s.push_str(t));
    (s, a)
}

#[test]
fn line_editor() {
    let mut e = LineEdit::default();
    let mut line = None;
    for &b in b"mdx\x7f 0x1000\r\n" {
        if let Key::Line(l) = e.feed(b) {
            line = Some(l);
        }
    }
    assert_eq!(line.as_deref(), Some("md 0x1000"));
    assert!(matches!(e.feed(b'\n'), Key::Line(l) if l.is_empty()));
}

#[test]
fn typed_commands() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(false);
    let (out, _) = typed(&mut d, &mut m, "md 0x1000 0x20");
    assert_eq!(out, hexdump(0x1000, &(0..32).collect::<Vec<u8>>()));
    assert!(out.starts_with("0000000000001000  00 01 02 03 04 05 06 07  08 09"));
    let (out, _) = typed(&mut d, &mut m, "md 0x1ff0 0x40");
    assert!(out.contains("fault at or after 0x2000"), "{}", out);
    let (out, _) = typed(&mut d, &mut m, "mw32 0x1000 5");
    assert!(out.contains("denied") && out.contains("write=0"));
    let (out, _) = typed(&mut d, &mut m, "mr16 0x1002");
    assert_eq!(out, "0x1002: 0x0302\n");
    let (out, _) = typed(&mut d, &mut m, "cpuid 1");
    assert!(out.starts_with("cpuid 0x1.0: eax 0x00000001"));
    let (out, _) = typed(&mut d, &mut m, "acpi");
    assert!(out.contains("SSDT 0x0000001100       8 bytes"), "{}", out);
    let (out, _) = typed(&mut d, &mut m, "args -v debug=0x100");
    assert!(out.contains("command line for this boot: -v debug=0x100"));
    let (out, _) = typed(&mut d, &mut m, "args");
    assert_eq!(out, "-v debug=0x100\n");
    let (out, _) = typed(&mut d, &mut m, "memmap");
    assert!(out.contains("conventional") && out.contains("1 MiB conventional"));
    let (out, _) = typed(&mut d, &mut m, "frobnicate");
    assert!(out.contains("unknown command"));
    assert_eq!(typed(&mut d, &mut m, "cont").1, After::Continue);
    assert_eq!(typed(&mut d, &mut m, "boot").1, After::Boot);
    assert!(typed(&mut d, &mut m, "help").0.contains("md ADDR"));
}

#[test]
fn numbers_and_bdf() {
    assert_eq!(parse_num("0x1f"), Some(31));
    assert_eq!(parse_num("31"), Some(31));
    assert_eq!(parse_num("fee00000"), Some(0xfee00000));
    assert_eq!(parse_num("0xffff_ffff"), Some(0xffffffff));
    assert_eq!(parse_bdf("00:1f.3"), Some(0x1f << 3 | 3));
    assert_eq!(parse_bdf("1:02:00.0"), Some(1 << 16 | 2 << 8));
    assert_eq!(parse_bdf("00:20.0"), None);
}

#[test]
fn watchdog_commands() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(false);
    m.xb().report_mode = Some(false);
    m.xb().wdt_source = "none";
    let (out, _) = typed(&mut d, &mut m, "watchdog");
    assert!(out.contains("report mode: off") && out.contains("kernel timer: off") && out.contains("tco: off"), "{}", out);
    assert!(out.contains("did not fire") && out.contains("lpc 8086:2918"));
    assert_eq!(run(&mut d, &mut m, P_X_WDT_SET, &[60]).0, S_DENIED, "write=0 refuses watchdog changes");
    let mut d = Dispatcher::new(true);
    assert_eq!(run(&mut d, &mut m, P_X_WDT_SET, &[5]).0, S_INVAL);
    assert_eq!(run(&mut d, &mut m, P_X_WDT_SET, &[60]).0, S_OK);
    assert_eq!(run(&mut d, &mut m, P_X_REPORT_MODE, &[1]).0, S_OK);
    let xb = m.xb();
    assert_eq!((xb.wdt_secs, xb.wdt_dirty, xb.report_on()), (Some(60), true, Some(true)));
    assert!(xb.watchdog_text().contains("60 s, spliced in when the loader prepares"));
    // at start the tco setting is only remembered
    assert_eq!(run(&mut d, &mut m, P_X_TCO_SET, &[1, 5]).0, S_OK);
    assert_eq!(m.xb().tco_set, Some(Some(60)), "clamped to the 60 s minimum");
    assert!(m.tco_hw.is_empty());
    // at ready it acts at once, and the kernel timer can only change if it was spliced in
    m.xb().stage = Stage::Ready;
    m.xb().wdt_hooked = Some(false);
    assert_eq!(run(&mut d, &mut m, P_X_TCO_SET, &[0, 0]).0, S_OK);
    assert_eq!(m.tco_hw, vec![None]);
    assert_eq!(run(&mut d, &mut m, P_X_WDT_SET, &[30]).0, S_INVAL);
    assert_eq!(run(&mut d, &mut m, P_X_WDT_SET, &[0]).0, S_OK);
    assert_eq!(run(&mut d, &mut m, P_X_REPORT_MODE, &[1]).0, S_NOTYET);
    // the report says whether the timer fired
    m.xb().report = Some(b"# Anathema boot report".to_vec());
    m.xb().prev_watchdog_fired = true;
    assert_eq!(run(&mut d, &mut m, P_X_REPORT, &[]).0, S_OK);
    assert!(String::from_utf8_lossy(&d.result).starts_with("watchdog: the kernel timer (\\anathema\\xwatchdog) FIRED"));
}

#[test]
fn every_write_is_audited() {
    let mut m = Mock::new();
    let mut d = Dispatcher::new(true);
    run(&mut d, &mut m, P_WRITE64 + 1, &[0x1100, 0xabcd]);
    run(&mut d, &mut m, P_READ64, &[0x1100]);
    run(&mut d, &mut m, P_X_OUT8, &[0x80, 0x12]);
    run(&mut d, &mut m, P_X_WRMSR, &[0x1b, 5]);
    run(&mut d, &mut m, P_MEMSET64 + 3, &[0x1800, 0, 32]);
    run(&mut d, &mut m, P_WRITE64, &[0x9000_0000, 1]);
    let p = "\\anathema\\x";
    run(&mut d, &mut m, P_X_FILE_WRITE, &[p.as_ptr() as u64, p.len() as u64, 0x1000, 3]);
    assert_eq!(d.audit, vec![
        "xconsole write: write 4 bytes at 0x1100 value 0xabcd: done",
        "xconsole write: port 0x80 out 1 bytes value 0x12: done",
        "xconsole write: msr 0x1b value 0x5: done",
        "xconsole write: memset 32 bytes at 0x1800 to 0x0: done",
        "xconsole write: write 8 bytes at 0x90000000 value 0x1: fault (address not accessible)",
        "xconsole write: file \\anathema\\x (3 bytes): done",
    ]);
    let mut d = Dispatcher::new(false);
    run(&mut d, &mut m, P_X_OUT8, &[0x80, 0x12]);
    assert_eq!(d.audit, vec!["xconsole write: port 0x80 out 1 bytes value 0x12: denied (\\anathema\\xconsole has write=0)"]);
}
