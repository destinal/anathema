use anathema_xboot::boot_data::{
    gop_framebuffer_base, init_boot_args, parse_gop_mode, set_boot_args_video,
};

#[test]
fn blt_only_skips_framebuffer_access_and_leaves_video_unset() {
    let mut ba = init_boot_args("-v", 0, 0, 0, 0, 0, 0);
    let before = ba.clone();
    let fb = gop_framebuffer_base(true, || panic!("BltOnly has no framebuffer"));
    assert!(!set_boot_args_video(&mut ba, fb, 1024, 1024, 768, true));
    assert_eq!(ba, before);
}

#[test]
fn direct_modes_preserve_the_full_framebuffer_address() {
    for base in [0, 0xe000_0000, 0xc_7000_0000] {
        assert_eq!(gop_framebuffer_base(false, || base), base);
    }
}

#[test]
fn gop_mode_file_is_parsed() {
    assert_eq!(parse_gop_mode("1440x900\n"), Some((1440, 900)));
    assert_eq!(parse_gop_mode(" 1920 X 1200 "), Some((1920, 1200)));
    assert_eq!(parse_gop_mode("1440"), None);
    assert_eq!(parse_gop_mode("x900"), None);
    assert_eq!(parse_gop_mode(""), None);
}

#[test]
fn a_vm_does_not_wait_for_a_reader() {
    assert_eq!(anathema_xboot::boot_data::pause_before_kernel_us(true), 0);
    assert_eq!(anathema_xboot::boot_data::pause_before_kernel_us(false), 4_000_000);
}
