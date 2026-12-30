// SPDX-License-Identifier: MIT
use anathema_xboot::pci64::{bar32::*, Bdf, Pci};
use std::collections::BTreeMap;

const CARD: Bdf = (3, 0, 0);
const GOP: Option<(u64, u64)> = Some((0x8b0000000, 3 << 20));

#[derive(Clone)]
struct Bus(BTreeMap<(Bdf, u16), u32>);

impl Pci for Bus {
    fn read32(&mut self, at: Bdf, off: u16) -> u32 {
        assert!(at.0 <= 3 && at.1 < 32 && at.2 < 8 && off <= 0xffc && off % 4 == 0);
        self.0
            .get(&(at, off))
            .copied()
            .unwrap_or(if off == 0 { u32::MAX } else { 0 })
    }

    fn size(&mut self, _: Bdf, _: u16) -> u64 {
        panic!("a diagnostic must never size a BAR")
    }
}

fn fixture() -> Bus {
    let mut bus = Bus(BTreeMap::new());
    for (off, value) in [
        (0, 0x744c1002),
        (4, 6),
        (8, 0x030000c8),
        (0x2c, 0x79011eae),
        (0x10, 12),
        (0x14, 0x10),
        (0x18, 12),
        (0x1c, 0x18),
        (0x24, 0xdd200000),
        (0x100, 0x10015),
        (0x104, 1 << 19),
        (0x108, 0xf40),
        (0x110, 0x102),
    ] {
        bus.0.insert((CARD, off), value);
    }
    for (at, child) in [((2, 0, 0), 3), ((0, 1, 0), 2)] {
        for (off, value) in [
            (0, 0x12341022),
            (4, 2),
            (8, 0x06040000),
            (12, 0x10000),
            (0x18, (3 << 16) | (child << 8) | u32::from(at.0)),
            (0x24, 0xfff10001),
            (0x28, 0x10),
            (0x2c, 0x17),
        ] {
            bus.0.insert((at, off), value);
        }
    }
    bus
}

#[test]
fn opt_in_only() {
    assert!(requested("-v anxbar32log=1 other"));
    for args in [
        "",
        "anxrebar=0",
        "anxbar32log=0",
        "anxbar32log=10",
        "noanxbar32log=1",
        "anxbar32log=1 anxbar32log=0",
        "anxbar32log=1 anxbar32log=1",
    ] {
        assert!(!requested(args));
    }
}

#[test]
fn matches_driver_records() {
    let mut bus = fixture();
    let text = report(sample(&mut bus, 0, 3), sample(&mut bus, 0, 3), GOP);
    assert_eq!(
        text,
        concat!(
            "BAR32 preflight 03:00.0 1002:744c BAR0 base=0x1000000000 bytes=34359738368 code=15 ",
            "bridges=[((2, 0, 0), 1000000000, 17ffffffff), ((0, 1, 0), 1000000000, 17ffffffff)]\n",
            "XTX config command=0x6 memory_decode=true BAR2=0x1800000000 BAR5=0xdd200000\n",
            "rebar 03:00.0 1002:744c: BAR0 preserved 32768 MiB at 0x1000000000 (BAR32)\n",
            "BAR32 final readback OK before ExitBootServices\n"
        )
    );
    print!("{text}");
    for fb in [(0xfffffffff, 1), (0x1800000000, 1)] {
        assert_eq!(report(sample(&mut bus, 0, 3), sample(&mut bus, 0, 3), Some(fb)), text);
    }
}

#[test]
fn incomplete_or_ambiguous_assignments() {
    let bridge = (2, 0, 0);
    for (at, off, value) in [
        (CARD, 0, u32::MAX),
        ((3, 1, 0), 0, 0x744c1002),
        (CARD, 4, 0),
        (CARD, 4, u32::MAX),
        (CARD, 8, 0x030000c7),
        (CARD, 0x2c, 0),
        (CARD, 0x100, 0xffc10001),
        (CARD, 0x108, 0xf00),
        (CARD, 0x108, 0x840),
        (CARD, 0x104, 0),
        (CARD, 0x104, u32::MAX),
        (CARD, 0x110, 0xf00),
        (CARD, 0x10, 4),
        (CARD, 0x14, 0),
        (CARD, 0x14, 0x11),
        (CARD, 0x14, 0xfffffff8),
        (CARD, 0x1c, 0x17),
        (CARD, 0x24, u32::MAX),
        (bridge, 4, 0),
        (bridge, 4, u32::MAX),
        (bridge, 0x18, 0x20302),
        (bridge, 0x24, 0xffe10001),
        (bridge, 0x24, 0xfff10011),
        (bridge, 0x24, 0xfff00000),
        (bridge, 0x28, 17),
        (bridge, 0x2c, 22),
        (bridge, 0x2c, u32::MAX),
        ((0, 1, 0), 0, u32::MAX),
    ] {
        let mut bus = fixture();
        bus.0.insert((at, off), value);
        bus.0.insert((CARD, 0xffc), 0x10015);
        assert!(sample(&mut bus, 0, 3).is_err(), "{at:?} {off:x} {value:x}");
    }
    let mut bus = fixture();
    for ((at, off), v) in bus.0.clone() {
        if at == bridge {
            bus.0.insert(((2, 1, 0), off), v);
        }
    }
    assert!(sample(&mut bus, 0, 3).is_err());
}

#[test]
fn never_claim_preservation_after_change_or_unknown_picture() {
    let mut bus = fixture();
    let check = |log: String| {
        assert!(log.contains("BAR32 failed"));
        assert!(!log.contains("preserved") && !log.contains("readback OK"));
    };
    for fb in [
        None,
        Some((0, 1)),
        Some((1, 0)),
        Some((u64::MAX, 8)),
        Some((0xfffffffff, 2)),
        Some((0x17ffffffff, 1)),
    ] {
        check(report(sample(&mut bus, 0, 3), sample(&mut bus, 0, 3), fb));
    }
    for (at, off, value) in [
        (CARD, 0x108, 0x840),
        (CARD, 0x18, 4),
        (CARD, 0x24, 0xdd200008),
        (CARD, 0x24, 0xde000000),
        ((2, 0, 0), 0x2c, 0x18),
    ] {
        let mut changed = bus.clone();
        changed.0.insert((at, off), value);
        check(report(sample(&mut bus, 0, 3), sample(&mut changed, 0, 3), GOP));
    }
    check(report(Err("missing MCFG"), sample(&mut bus, 0, 3), GOP));
}
