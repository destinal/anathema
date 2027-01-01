#[test]
fn apple_s_firmware_by_its_vendor() {
    use anathema_xboot::mac_firmware::is_apple;
    assert!(is_apple("Apple") && is_apple(" Apple Inc."));
    assert!(!is_apple("American Megatrends") && !is_apple("EDK II") && !is_apple(""));
}

// (device and vendor, class and revision): host bridge, graphics, usb, the drive (Samsung), wi-fi (Broadcom)
const AIR: [(u32, u32); 5] = [(0x1604_8086, 0x0600_0009), (0x1626_8086, 0x0300_0009), (0x9cb1_8086, 0x0c03_3003), (0xa801_144d, 0x0106_0101), (0x43a0_14e4, 0x0280_0003)];

fn told(apple: bool, args: &str, more: &[(u32, u32)]) -> (bool, &'static str) {
    let (yes, why) = anathema_xboot::mac_firmware::announce_macos(apple, args, || [&AIR, more].concat());
    (yes, why.unwrap_or(""))
}

#[test]
fn a_mac_with_only_intel_graphics_and_no_t2_is_not_told_that_macos_starts() {
    assert_eq!(told(true, "", &[]), (false, "not told that macOS starts, no T2 and no graphics chip but Intel's"));
    // the number of a T2 function under another vendor, another device of Apple's, a port with nothing behind it
    assert!(!told(true, "", &[(0x1801_8086, 0), (0x003f_106b, 0), (u32::MAX, u32::MAX)]).0);
    // AMD and NVIDIA make more than graphics chips: a bridge, a sound function; and a class nobody could read
    assert!(!told(true, "", &[(0x1470_1002, 0x0604_0000), (0x10f0_10de, 0x0403_0000), (0x6820_1002, u32::MAX)]).0);
}

#[test]
fn a_mac_with_a_t2_is_told() {
    for t2 in [0x1801_106b, 0x1802_106b, 0x1803_106b, 0x2005_106b] {
        let (yes, why) = told(true, "", &[(t2, 0x0880_0000)]);
        assert!(yes && why.contains("T2"), "{t2:#x}");
    }
}

#[test]
fn a_mac_with_a_second_graphics_chip_is_told() {
    // AMD as a vga controller, as "other display controller", NVIDIA as a 3d controller
    for card in [(0x6821_1002, 0x0300_0083), (0x67ef_1002, 0x0380_00c0), (0x0fe9_10de, 0x0302_00a2)] {
        let (yes, why) = told(true, "", &[card]);
        assert!(yes && why.contains("graphics chip"), "{card:x?}");
    }
    // the firmware has taken the Intel chip out of the list already
    let left = || vec![AIR[0], AIR[2], (0x6821_1002, 0x0300_0083)];
    assert!(anathema_xboot::mac_firmware::announce_macos(true, "", left).0);
}

#[test]
fn a_mac_whose_pci_list_cannot_be_read_is_told_as_before() {
    for list in [vec![], vec![(0, 0), (u32::MAX, u32::MAX)]] {
        let (yes, why) = anathema_xboot::mac_firmware::announce_macos(true, "", || list);
        assert!(yes && why.unwrap().contains("could be read"));
    }
}

#[test]
fn a_pc_is_not_asked_and_nothing_is_logged() {
    let asked = || panic!("the pci list of a pc was read");
    assert_eq!(anathema_xboot::mac_firmware::announce_macos(false, "-v anxsetos anxsetos=", asked), (true, None));
}

#[test]
fn anxsetos_decides_before_anything_is_read_and_is_named() {
    let asked = || panic!("read although it is decided");
    for (args, yes) in [("-v anxsetos=1", true), ("anxsetos=0 -v", false), ("anxsetos=1 anxsetos=0", false), ("anxsetos=0 anxsetos=1 anxsetos=2", true)] {
        for apple in [true, false] {
            let (got, why) = anathema_xboot::mac_firmware::announce_macos(apple, args, asked);
            assert!(got == yes && why.unwrap().contains(if yes { "anxsetos=1" } else { "anxsetos=0" }), "{args}");
        }
    }
}
