use anathema_xboot::patches::{our_driver, pat_pa6_wc, pat_wc, Patch, AMD_PATCHES};

#[test]
fn pat_wc_turns_only_pa6_into_write_combining() {
    let pats: Vec<&Patch> = AMD_PATCHES.iter().filter(|p| p.why.contains("fix PAT")).collect();
    assert_eq!(pats.len(), 2);
    for p in pats {
        let mut site = p.replace.to_vec();
        assert!(pat_pa6_wc(&mut site, p));
        let lo = u32::from_le_bytes(site[3..7].try_into().unwrap());
        let hi = u32::from_le_bytes(site[8..12].try_into().unwrap());
        // amd_vanilla's 0x0007010600070106 with PA6 (byte 6) 0x07 UC- -> 0x01 WC, everything else as before
        assert_eq!(((hi as u64) << 32) | lo as u64, 0x0001_0106_0007_0106);
        // a site where the patch did not land stays as it is
        let mut other = p.expect.to_vec();
        assert!(!pat_pa6_wc(&mut other, p));
        assert_eq!(other, p.expect);
    }
}

const CEZANNE: (u16, u16) = (0x1002, 0x1638);
const BARCELO: (u16, u16) = (0x1002, 0x15e7);
const RENOIR: (u16, u16) = (0x1002, 0x1636);
const POLARIS: (u16, u16) = (0x1002, 0x67df);
const AMD_860M: (u16, u16) = (0x1002, 0x1114);
const PASCAL: (u16, u16) = (0x10de, 0x1b80);
const TURING: (u16, u16) = (0x10de, 0x1e00);
const BLACKWELL: (u16, u16) = (0x10de, 0x2d04);
const ARC: (u16, u16) = (0x8086, 0x56a5);
const VIRTIO: (u16, u16) = (0x1af4, 0x1050);
const SVGA: (u16, u16) = (0x15ad, 0x0405);
const STDVGA: (u16, u16) = (0x1234, 0x1111);
/// what every installation has
const INSTALLED: &str = "-v keepsyms=1 anfb=5";

fn on(args: &str, displays: &[(u16, u16)]) -> bool {
    pat_wc(args, Some(displays)).0
}

#[test]
fn a_radeon_that_our_driver_takes_by_itself_keeps_the_old_value() {
    // the guard of december looked for radeon= only and said yes to these two
    assert!(!on("", &[CEZANNE]));
    assert!(!on(INSTALLED, &[CEZANNE]));
    assert_eq!(pat_wc(INSTALLED, Some(&[CEZANNE])).1, "AnathemaRadeon takes 1002:1638");
    assert!(!on("radeon=sdma", &[CEZANNE]));
    assert!(!on("anfb=0", &[CEZANNE]), "the 3D side starts without the panel, too");
}

#[test]
fn a_radeon_that_was_switched_off_gets_it() {
    assert!(on("-v radeon=off anfb=5", &[CEZANNE]));
    assert!(on("-v anx_off=hsw,radeon,bdw anfb=5", &[CEZANNE]));
    assert!(on("radeon=off anfb=0", &[CEZANNE]));
    assert!(!on("anx_off=hsw,radeonx", &[CEZANNE]), "another name");
    assert!(!on("radeon=off anfb=1", &[CEZANNE]), "AnathemaFB takes the panel without the 3D side");
    assert!(!on("anx_off=radeon anfb=3", &[CEZANNE]));
    assert!(!on("radeon=off radeon=gfx", &[CEZANNE]), "said twice");
    assert!(!on("anx_off=radeon anx_off=hsw", &[CEZANNE]), "said twice");
}

#[test]
fn barcelo_is_ours_only_when_asked_for() {
    assert!(on(INSTALLED, &[BARCELO]));
    assert!(on("radeonbarcelo=0", &[BARCELO]));
    assert!(!on("radeonbarcelo=1 anfb=5", &[BARCELO]));
    assert!(on("radeonbarcelo=1 radeon=off anfb=5", &[BARCELO]));
}

#[test]
fn a_radeon_stage_by_hand_keeps_the_old_value_on_every_card() {
    for card in [POLARIS, AMD_860M, RENOIR] {
        assert!(on(INSTALLED, &[card]), "{card:x?} has no driver of ours");
        assert!(!on("-v radeon=gfx", &[card]));
        assert!(on("-v radeon=off", &[card]));
    }
    assert_eq!(pat_wc("radeon=gfx", Some(&[POLARIS])).1, "radeon= starts AnathemaRadeon");
}

#[test]
fn nvidia_cards_from_turing_on_keep_the_old_value() {
    for card in [TURING, BLACKWELL, (0x10de, 0xffff)] {
        assert!(!on(INSTALLED, &[card]));
        assert!(!on("nvc=1", &[card]));
        assert!(!on("nvc=0 nvc=1", &[card]));
        assert!(!on("nvc_accel=0", &[card]));
        assert!(on("nvc=0", &[card]));
    }
    assert!(on(INSTALLED, &[PASCAL, (0x10de, 0x1dff)]), "NVClean leaves them alone");
}

#[test]
fn intel_and_virtual_screens() {
    assert!(!on("anfb=0", &[ARC]));
    for card in [VIRTIO, SVGA] {
        assert!(!on("", &[card]), "taken without an argument");
        assert!(!on(INSTALLED, &[card]));
        assert!(on("anfb=0", &[card]));
    }
    assert!(on("", &[STDVGA]), "only with anfb=");
    assert!(on("anfb=0", &[STDVGA]));
    assert!(!on(INSTALLED, &[STDVGA]));
    // the same device number of another maker
    assert!(our_driver((0x10de, 0x1638), "").is_none() && our_driver((0x1002, 0x1e00), "").is_none());
}

#[test]
fn one_card_of_ours_decides_for_the_whole_pc() {
    assert!(!on(INSTALLED, &[POLARIS, BLACKWELL]));
    assert!(!on(INSTALLED, &[BLACKWELL, POLARIS]));
    assert!(!on("nvc=0", &[BLACKWELL, CEZANNE]));
    assert!(on("nvc=0 radeon=off", &[BLACKWELL, CEZANNE]));
}

#[test]
fn what_is_not_known_keeps_the_old_value() {
    assert_eq!(pat_wc("", None), (false, "the graphics cards could not be read".into()));
    assert_eq!(pat_wc("", Some(&[])), (false, "no graphics card found".into()));
}

#[test]
fn the_argument_decides_by_hand() {
    for cards in [None, Some(&[CEZANNE][..]), Some(&[POLARIS][..])] {
        assert_eq!(pat_wc("-v radeon=gfx anxpatwc=1", cards), (true, "anxpatwc=1".into()));
        assert_eq!(pat_wc("anxpatwc=0 radeon=off", cards), (false, "anxpatwc=0".into()));
    }
    // neither of the two values, or another name: as without it
    for a in ["anxpatwc=01", "anxpatwc=", "xanxpatwc=0"] {
        assert!(on(a, &[POLARIS]), "{a}");
    }
    for a in ["anxpatwc=11", "anxpatwc=", "xanxpatwc=1"] {
        assert!(!on(a, &[CEZANNE]), "{a}");
    }
}
