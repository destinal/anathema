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
fn xtx_on_the_first_bus_has_no_upstream_bridge_evidence() {
    let mut bus = fixture();
    // Include the parent on bus 2, then start the range at the card itself.
    let routed = sample(&mut bus, 2, 3).unwrap();
    let first = sample(&mut bus, 3, 3);
    assert_eq!(first, Err("no upstream bridge evidence"));
    assert_eq!(
        report(first, Ok(routed), GOP),
        "BAR32 failed before PCI survey: no upstream bridge evidence\n"
    );

    // A child with a missing parent fails at a different point in the walk.
    bus.0.remove(&((2, 0, 0), 0));
    assert_eq!(sample(&mut bus, 2, 3), Err("missing upstream bridge"));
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

#[test]
fn preservation_requires_a_test_build_and_one_shot_arguments() {
    let args = "anxbar32keep=1 npci=0x1000 anxpci64=1";
    assert_eq!(preserve::requested(args, false), Ok(false));
    assert_eq!(preserve::requested(args, true), Ok(cfg!(feature = "xtx-bar32")));
    for arg in [
        "",
        "anxbar32log=1",
        "anxbar32keep=0",
        "anxbar32keep=10",
        "noanxbar32keep=1",
    ] {
        assert_eq!(preserve::requested(arg, true), Ok(false));
    }
    let full = format!("{args} {}", "a".repeat(1023 - args.len() - 1));
    assert_eq!(preserve::requested(&full, true), Ok(cfg!(feature = "xtx-bar32")));
    for invalid in [
        &format!("{full}a"),
        "anxbar32keep=1 a\0 npci=0x1000 anxpci64=1",
        "anxbar32keep=1 npci=0x1000 anxpci64=1 npci",
        "anxbar32keep=1",
        "anxbar32keep=1 npci=0x3000 anxpci64=1",
        "anxbar32keep=1 npci=0x1000 anxpci64=1 anxrebar=0",
        "anxbar32keep=1 npci=0x1000 anxpci64=1 anxbar32keep=0",
        "anxbar32keep=1 npci=0x1000 anxpci64=1 npci=0x3000",
    ] {
        assert_eq!(preserve::requested(invalid, true).is_err(), cfg!(feature = "xtx-bar32"));
    }
}

#[test]
fn trial_keeps_only_the_validated_function() {
    use anathema_xboot::pci64::{survey, survey_with_bar32};
    let mut bus = fixture();
    // The XTX also supports 256 MiB, which the ordinary survey predicts.
    bus.0.insert((CARD, 0x104), (1 << 19) | (1 << 12));
    let keep = sample(&mut bus, 0, 3).unwrap();
    let normal = survey(&mut bus, 0, 3);
    assert_eq!(survey_with_bar32(&mut bus, 0, 3, None), normal);
    assert!(normal.too_large.is_empty());
    assert_eq!(normal.needs[0].align, 256 << 20);
    // BAR2 without a size entry would normally invoke the sizing callback.
    // Bus::size panics on any such request.
    bus.0.insert((CARD, 0x108), 0xf20);
    let trial = survey_with_bar32(&mut bus, 0, 3, Some(&keep));
    assert_eq!(trial.too_large, [(CARD, 0, 0x1000000000, 1 << 35)]);
    assert_eq!(trial.needs[0].align, 1 << 35);
    assert_eq!(preserve::skip(&keep, CARD, 0x744c1002), Ok(true));
    for id in [0x13c01002, 0x2f0410de] {
        assert_eq!(preserve::skip(&keep, (1, 0, 0), id), Ok(false));
        assert!(preserve::skip(&keep, CARD, id).is_err());
    }
    assert!(preserve::skip(&keep, (1, 0, 0), 0x744c1002).is_err());
    bus.0.insert((CARD, 0x108), 0x820);
    assert!(sample(&mut bus, 0, 3).is_err());
}

fn with_610m() -> Bus {
    let mut bus = fixture();
    bus.0.insert((CARD, 0x10c), 1 << 5);
    for port in [(2, 0, 0), (0, 1, 0)] {
        bus.0.insert((port, 0x2c), 0x18);
        bus.0.insert((port, 0x24), 0x00110001);
    }
    for (off, value) in [(0, 0x13c01002), (4, 6), (8, 0x03000000), (0x10, 0xb000000c), (0x14, 8)] {
        bus.0.insert(((1, 0, 0), off), value);
    }
    for (off, value) in [
        (0, 0x12341022),
        (4, 2),
        (8, 0x06040000),
        (12, 0x10000),
        (0x18, 0x10100),
        (0x24, 0xbff1b001),
        (0x28, 8),
        (0x2c, 8),
    ] {
        bus.0.insert(((0, 2, 0), off), value);
    }
    bus
}

#[test]
fn trial_refuses_a_610m_on_the_first_bus_even_with_a_routed_xtx() {
    let mut bus = with_610m();
    // Move only the display function to the root, keeping its GOP and BARs.
    for ((at, off), value) in bus.0.clone() {
        if at == (1, 0, 0) {
            bus.0.remove(&(at, off));
            bus.0.insert(((0, 3, 0), off), value);
        }
    }
    let keep = sample(&mut bus, 0, 3).unwrap();
    let fb = GOP.unwrap();
    assert_eq!(
        preserve::display(&mut bus, 0, 3, &keep, (0, 0, 3, 0), fb, fb.1),
        Err("no upstream bridge evidence")
    );
}

#[test]
fn require_the_actual_610m_picture_and_decode_path() {
    let mut bus = with_610m();
    let keep = sample(&mut bus, 0, 3).unwrap();
    let loc = (0, 1, 0, 0);
    let fb = GOP.unwrap();
    let display = |bus: &mut Bus, location, picture, len| preserve::display(bus, 0, 3, &keep, location, picture, len);
    let good = display(&mut bus, loc, fb, fb.1).unwrap();
    for invalid in [(0, 3, 0, 0), (1, 1, 0, 0), (0, 4, 0, 0), (0, 1, 32, 0), (0, 1, 0, 8)] {
        assert!(display(&mut bus, invalid, fb, fb.1).is_err());
    }
    assert!(display(&mut bus, loc, fb, fb.1 - 1).is_err());
    assert!(display(&mut bus, loc, (fb.0 + 4096, fb.1), fb.1).is_err());
    assert!(display(&mut bus, loc, fb, (256 << 20) + 1).is_err());
    for (at, off, value) in [
        ((1, 0, 0), 4, 0),
        ((1, 0, 0), 0x10, 0xb0000004),
        ((0, 2, 0), 4, 0),
        ((0, 2, 0), 0x18, 0),
        ((1, 1, 0), 0, 0x13c01002),
    ] {
        let mut bad = bus.clone();
        bad.0.insert((at, off), value);
        assert!(display(&mut bad, loc, fb, fb.1).is_err());
    }
    bus.0.insert(((0, 2, 0), 0x24), 0xbfe1b001);
    assert_ne!(display(&mut bus, loc, fb, fb.1).unwrap(), good);
    bus.0.insert(((1, 0, 0), 0x10), 12);
    bus.0.insert(((1, 0, 0), 0x14), 0x10);
    bus.0.insert(((0, 2, 0), 0x24), 0xfff10001);
    bus.0.insert(((0, 2, 0), 0x28), 0x10);
    bus.0.insert(((0, 2, 0), 0x2c), 0x17);
    assert!(display(&mut bus, loc, (0x1000000000, fb.1), fb.1).is_err());
}

#[test]
fn gop_geometry_is_checked_before_converting_to_boot_args() {
    assert_eq!(preserve::picture_bytes(1024, 768, 1024), Some(3 << 20));
    assert_eq!(preserve::picture_bytes(1024, 768, 1088), Some(1088 * 768 * 4));
    for (w, h, s) in [(0, 1, 1), (1, 0, 1), (2, 1, 1), (1, 1, usize::MAX), (1, 1, 1 << 30)] {
        assert!(preserve::picture_bytes(w, h, s).is_none());
    }
}

#[test]
fn doorbells_must_fit_and_stay_separate() {
    let mut bus = with_610m();
    let keep = sample(&mut bus, 0, 3).unwrap();
    assert_eq!(preserve::doorbell_end(&keep), Ok(0x1800200000));
    for (at, off, value) in [
        (CARD, 0x108, 0xf20),
        (CARD, 0x10c, 0),
        (CARD, 0x110, 0x202),
        (CARD, 0x18, 0x10000c),
        ((0, 1, 0), 0x24, 0x10001),
    ] {
        let mut bad = bus.clone();
        bad.0.insert((at, off), value);
        let changed = sample(&mut bad, 0, 3).unwrap();
        assert!(preserve::doorbell_end(&changed).is_err());
        assert_ne!(keep, changed);
    }
    // A picture beginning within BAR2 used to pass a start-address-only check.
    bus.0.insert(((1, 0, 0), 0x10), 0x10000c);
    bus.0.insert(((1, 0, 0), 0x14), 0x18);
    bus.0.insert(((0, 2, 0), 0x24), 0x0ff10001);
    bus.0.insert(((0, 2, 0), 0x28), 0x18);
    bus.0.insert(((0, 2, 0), 0x2c), 0x18);
    assert!(preserve::display(&mut bus, 0, 3, &keep, (0, 1, 0, 0), (0x1800100000, 3 << 20), 3 << 20).is_err());
}
