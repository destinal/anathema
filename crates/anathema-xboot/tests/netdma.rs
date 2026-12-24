//! which functions the loader takes bus mastering from before the kernel starts, and that it writes nothing else
use anathema_xboot::netdma::{quiet, wanted, Card, Config};
use std::collections::BTreeMap;

type At = (u8, u8, u8);

/// functions with their first four dwords, as a PC answers: all ones where nothing is, and a status register whose bits
/// are cleared by writing 1
#[derive(Default)]
struct Pc {
    f: BTreeMap<At, [u32; 4]>,
    writes: Vec<(At, u8, u32)>,
}

impl Pc {
    fn add(&mut self, at: At, id: u32, class: u32, header: u32, command: u16) {
        self.f.insert(at, [id, 0x0010_0000 | command as u32 | 0x2000_0000, class << 8 | 1, header << 16]);
    }
}

impl Config for Pc {
    fn read32(&mut self, at: At, off: u8) -> u32 {
        self.f.get(&at).map_or(u32::MAX, |d| d[off as usize / 4])
    }
    fn write32(&mut self, at: At, off: u8, v: u32) {
        self.writes.push((at, off, v));
        let d = self.f.get_mut(&at).expect("a write to a function that isn't there");
        assert_eq!(off, 4);
        d[1] = (d[1] & !(v & 0xf900_0000)) & 0xffff_0000 | v & 0xffff;
    }
}

fn pc() -> Pc {
    let mut p = Pc::default();
    p.add((0, 0, 0), 0x9b43_8086, 0x060000, 0x00, 0x0006); // host bridge
    p.add((0, 2, 0), 0x9bc5_8086, 0x030000, 0x00, 0x0407); // graphics
    p.add((0, 0x14, 0), 0x06ed_8086, 0x0c0330, 0x80, 0x0406); // usb, keyboard
    p.add((0, 0x14, 3), 0x06f0_8086, 0x028000, 0x00, 0x0406); // wi-fi, function 3 without 1 and 2
    p.add((0, 0x17, 0), 0x06d2_8086, 0x010601, 0x00, 0x0407); // sata
    p.add((0, 0x1c, 0), 0x06b8_8086, 0x060400, 0x81, 0x0407); // bridge
    p.add((1, 0, 0), 0xa808_144d, 0x010802, 0x00, 0x0406); // nvme
    p.add((3, 0, 0), 0x8125_10ec, 0x020000, 0x00, 0x0407); // ethernet, running
    p.add((4, 0, 0), 0x1521_8086, 0x020000, 0x80, 0x0402); // two ports, the first already quiet
    p.add((4, 0, 1), 0x1521_8086, 0x020000, 0x80, 0x0406);
    p.add((0xff, 0x1f, 7), 0x1533_8086, 0x020000, 0x00, 0x0006); // no function 0: not a device
    p.add((0xff, 0x1e, 0), 0x1533_8086, 0x020000, 0x00, 0x0006); // the last bus
    p
}

#[test]
fn only_network_functions_lose_it() {
    let mut p = pc();
    let before = p.f.clone();
    let mut seen: Vec<Card> = Vec::new();
    quiet(&mut p, &mut |c| seen.push(c));
    let at: Vec<At> = seen.iter().map(|c| c.at).collect();
    assert_eq!(at, [(0, 0x14, 3), (3, 0, 0), (4, 0, 0), (4, 0, 1), (0xff, 0x1e, 0)]);
    assert_eq!((seen[1].id, seen[1].before, seen[1].after), (0x8125_10ec, 0x0407, 0x0403));
    assert!(seen.iter().all(|c| c.after == c.before & !4));
    for (at, d) in &before {
        if !seen.iter().any(|c| c.at == *at) {
            assert_eq!(p.f[at], *d, "{at:x?} was changed");
        }
    }
    // a card that is quiet already isn't written to, and the status register keeps its latched errors
    assert!(!p.writes.iter().any(|w| w.0 == (4, 0, 0)));
    for c in &seen {
        assert_eq!(p.f[&c.at][1] >> 16, before[&c.at][1] >> 16);
        assert_eq!(p.f[&c.at][1] as u16, c.after);
    }
}

#[test]
fn a_bridge_with_a_network_class_is_no_card() {
    let mut p = Pc::default();
    p.add((0, 1, 0), 0x1234_8086, 0x020000, 0x01, 0x0007);
    quiet(&mut p, &mut |c| panic!("{c:x?}"));
    assert!(p.writes.is_empty());
}

#[test]
fn only_when_asked_for() {
    assert!(wanted("-v anxnetdma=0 serial=3"));
    assert!(!wanted("-v serial=3"));
    assert!(!wanted("anxnetdma=1"));
    assert!(!wanted("xanxnetdma=0 anxnetdma=00"));
}
