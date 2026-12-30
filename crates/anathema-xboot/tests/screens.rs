use anathema_xboot::screens::{choose, describe, display_path, Output};

/// PciRoot(0)/Pci(dev,0)/AcpiAdr(80010100+n), as OVMF names the output n of the card in slot dev
fn path(dev: u8, n: u8) -> Vec<u8> {
    let mut p = vec![2, 1, 12, 0, 0xd0, 0x41, 3, 0x0a, 0, 0, 0, 0, 1, 1, 6, 0, 0, dev];
    p.extend([2, 3, 8, 0, n, 1, 1, 0x80, 0x7f, 0xff, 4, 0]);
    p
}
fn out(path: Option<Vec<u8>>, fb: u64) -> Output {
    let format = if fb == 0 { "BltOnly" } else { "Bgr" }.into();
    Output { path, width: 1280, height: 800, stride: 1280, format, fb, fb_len: 0x3e8000, monitor: None }
}

// the three orders seen in OVMF with two display cards, before and after the cards were connected again
#[test]
fn the_consoles_own_output_without_memory_is_never_the_picture() {
    let (a, b, c) = (out(Some(path(1, 0)), 0x8000_0000), out(Some(path(5, 0)), 0x8100_0000), out(None, 0));
    assert_eq!(choose(&[a.clone(), b.clone(), c.clone()]), Some(0));
    assert_eq!(choose(&[c.clone(), a.clone(), b.clone()]), Some(1));
    assert_eq!(choose(&[b, c, a]), Some(0));
}

#[test]
fn two_screens_on_one_card() {
    let (a, b, c) = (out(Some(path(1, 0)), 0xc000_0000), out(Some(path(1, 1)), 0xc100_0000), out(None, 0));
    let outs = [c, a, b];
    assert_eq!(choose(&outs), Some(1));
    assert_eq!(display_path(&outs, choose(&outs)), outs[1].pci_path());
}

#[test]
fn an_output_without_memory_is_passed_over_for_one_with() {
    assert_eq!(choose(&[out(Some(path(1, 0)), 0), out(Some(path(5, 0)), 0x8100_0000)]), Some(1));
}

#[test]
fn one_screen_is_the_real_output_in_either_order() {
    let (a, c) = (out(Some(path(1, 0)), 0x8000_0000), out(None, 0x8000_0000));
    assert_eq!(choose(&[a.clone(), c.clone()]), Some(0));
    assert_eq!(choose(&[c.clone(), a]), Some(1));
    assert_eq!(choose(&[c]), Some(0));
}

// the console shows the second card's picture: that one is lit
#[test]
fn the_picture_the_console_uses_goes_first() {
    let outs = [out(Some(path(1, 0)), 0x8000_0000), out(Some(path(5, 0)), 0x8100_0000), out(None, 0x8100_0000)];
    assert_eq!(choose(&outs), Some(1));
}

// two cards, the monitor on the second one: the order OVMF gives with a second display device in front of the card
#[test]
fn the_output_with_a_monitor_goes_before_an_empty_one() {
    let with = |mut o: Output, m| {
        o.monitor = m;
        o
    };
    let (a, b, c) = (out(Some(path(2, 0)), 0x8400_0000), out(Some(path(1, 0)), 0x8_0000_0000), out(None, 0));
    for empty in [None, Some(false)] {
        let outs = [with(a.clone(), empty), with(b.clone(), Some(true)), c.clone()];
        assert_eq!(choose(&outs), Some(1));
        assert_eq!(display_path(&outs, choose(&outs)), outs[1].pci_path());
    }
    // no monitor read anywhere, or on both: the firmware's order, as before
    for m in [None, Some(false), Some(true)] {
        assert_eq!(choose(&[with(a.clone(), m), with(b.clone(), m), c.clone()]), Some(0));
    }
    // a monitor on an output without memory helps nobody
    assert_eq!(choose(&[with(a.clone(), None), with(out(Some(path(1, 0)), 0), Some(true))]), Some(0));
    // what the console shows is seen by somebody, whatever the firmware says about monitors
    assert_eq!(choose(&[with(b, Some(true)), a, out(None, 0x8400_0000)]), Some(1));
}

#[test]
fn the_boot_display_is_the_card_with_the_picture() {
    let outs = [out(Some(path(1, 0)), 0), out(Some(path(5, 0)), 0x8100_0000)];
    assert_eq!(display_path(&outs, choose(&outs)), outs[1].pci_path());
    let only_console = [out(None, 0x8000_0000), out(Some(path(1, 0)), 0)];
    assert_eq!(display_path(&only_console, choose(&only_console)), only_console[1].pci_path());
}

#[test]
fn nothing_to_choose() {
    assert_eq!(choose(&[]), None);
    assert_eq!(display_path(&[], None), None);
    let outs = [out(None, 0), out(Some(path(1, 0)), 0)];
    assert_eq!(choose(&outs), Some(0));
    assert!(describe(&outs, Some(0)).contains("macOS gets NO picture"));
}

#[test]
fn the_record_names_every_output() {
    let mut b = out(Some(path(1, 1)), 0x8100_0000);
    b.monitor = Some(true);
    let text = describe(&[out(None, 0), b], Some(1));
    assert_eq!(
        text,
        "screens: 2 graphics output(s)\n\
         screen 1: the console's own (no device path) 1280x800 stride 1280 BltOnly no memory\n\
         screen 2: Pci(1,0)/Adr(80010101) 1280x800 stride 1280 Bgr memory 0x81000000+0x3e8000, monitor read <- macOS\n"
    );
}
