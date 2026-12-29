// SPDX-License-Identifier: MIT
use anathema_xboot::xhci::{cfg_addr, intx_wanted, mcfg_segment0, msi_vectors, reset_request, stop_and_reset, Reset, Stopped};
use std::cell::RefCell;

fn cfg(caps: &[(usize, u8, u16)]) -> Vec<u8> {
    let mut c = vec![0u8; 0x100];
    c[6] = 0x10;
    c[0x34] = caps.first().map_or(0, |x| x.0 as u8);
    for (i, &(at, id, ctl)) in caps.iter().enumerate() {
        c[at] = id;
        c[at + 1] = caps.get(i + 1).map_or(0, |x| x.0 as u8);
        c[at + 2..at + 4].copy_from_slice(&ctl.to_le_bytes());
    }
    c
}

#[test]
fn counts_msi_and_msix_vectors() {
    // krackan: msi with one vector, msi-x with one entry
    assert_eq!(msi_vectors(&cfg(&[(0x50, 0x01, 0), (0xa0, 0x05, 0x0080), (0xc0, 0x11, 0x0000)])), 1);
    // msi-x with eight entries
    assert_eq!(msi_vectors(&cfg(&[(0x50, 0x05, 0x0080), (0x70, 0x11, 0x0007)])), 8);
    // msi able to ask for 8 vectors (multiple message capable 3)
    assert_eq!(msi_vectors(&cfg(&[(0x50, 0x05, 0x0086)])), 8);
    // no capability list
    let mut none = cfg(&[]);
    none[6] = 0;
    assert_eq!(msi_vectors(&none), 0);
}

#[test]
fn reads_mcfg_segment0() {
    let mut mcfg = vec![0u8; 44 + 16];
    mcfg[44..52].copy_from_slice(&0xe000_0000u64.to_le_bytes());
    mcfg[54] = 0;
    mcfg[55] = 0x7f;
    assert_eq!(mcfg_segment0(&mcfg), Some((0xe000_0000, 0, 0x7f)));
    assert_eq!(cfg_addr(0xe000_0000, 0, 0x68, 0, 3), 0xe000_0000 + (0x68 << 20) + (3 << 12));
}

#[test]
fn patches_only_when_no_xhci_has_more_vectors() {
    // lenovo 83jn (krackan): four xhcis with one vector each
    assert!(intx_wanted(&[1, 1, 1, 1]));
    // a520 with a gtx 1650: the gpu's usb-c xhci has one, the chipset and cpu ones eight
    assert!(!intx_wanted(&[1, 8, 8, 8]));
    // one without msi does not get in the way, none with one vector has nothing to fix
    assert!(intx_wanted(&[0, 1]));
    assert!(!intx_wanted(&[16]));
    assert!(!intx_wanted(&[]));
}

#[test]
fn usb_handoff_helpers() {
    use anathema_xboot::xhci::{ehci_legacy_cap, is_intel_pch_xhci, legctl_cleared, xhci_legacy_cap};
    assert!(is_intel_pch_xhci(0x8086, 0x8c31) && is_intel_pch_xhci(0x8086, 0x1e31));
    assert!(!is_intel_pch_xhci(0x1022, 0x8c31) && !is_intel_pch_xhci(0x8086, 0xa0ed));
    assert_eq!(legctl_cleared(0xe000_e011, 1 | 1 << 4 | 7 << 13), 0xe000_0000);
    // xecp 4 dwords = 0x10: cap id 2 next 2 dwords, then id 1
    let mem = |o: u32| match o {
        0x10 => 0x0000_0202,
        0x18 => 0x0000_0001,
        _ => 0,
    };
    assert_eq!(xhci_legacy_cap(4, &mut |o| mem(o)), Some(0x18));
    assert_eq!(xhci_legacy_cap(0, &mut |o| mem(o)), None);
    let cfg = |o: u32| match o {
        0x68 => 0x0000_a001,
        _ => 0,
    };
    assert_eq!(ehci_legacy_cap(0x68, &mut |o| cfg(o)), Some(0x68));
    assert_eq!(ehci_legacy_cap(0, &mut |o| cfg(o)), None);
}

/// An xHCI with its operational registers at 0x40. `halt` and `reset`: milliseconds until each is done, None = never.
struct Fake {
    ms: u32,
    cmd: u32,
    halt: Option<u32>,
    reset: Option<u32>,
    stop_at: Option<u32>,
    reset_at: Option<u32>,
    contexts: bool,
}

fn stopped(halt: Option<u32>, reset: Option<u32>, cmd: u32) -> (Stopped, bool, u32) {
    let halted_already = cmd & 1 == 0;
    let x = RefCell::new(Fake { ms: 0, cmd, halt, reset, stop_at: halted_already.then_some(0), reset_at: None, contexts: true });
    let halted = |x: &Fake| match x.halt {
        Some(h) => x.stop_at.is_some_and(|t| x.ms >= t + h),
        None => false,
    };
    let r = stop_and_reset(
        &|o| {
            let mut x = x.borrow_mut();
            assert!(x.reset_at != Some(x.ms), "read in the first millisecond of the reset");
            let done = matches!((x.reset_at, x.reset), (Some(t), Some(r)) if x.ms >= t + r);
            if done {
                x.cmd &= !2;
                x.contexts = false;
            }
            match o {
                0 => 0x0100_0040,
                0x40 => x.cmd,
                0x44 => halted(&x) as u32 | ((x.reset_at.is_some() && !done) as u32) << 11,
                _ => panic!("read at {o:#x}"),
            }
        },
        &|o, v| {
            let mut x = x.borrow_mut();
            assert_eq!(o, 0x40);
            if v & 1 == 0 && x.stop_at.is_none() {
                x.stop_at = Some(x.ms);
            }
            if v & 2 != 0 {
                assert!(halted(&x), "reset while it runs");
                x.reset_at = Some(x.ms);
            }
            x.cmd = v;
        },
        &|us| x.borrow_mut().ms += us / 1000,
    );
    let x = x.into_inner();
    (r, x.contexts, x.ms)
}

#[test]
fn a_controller_forgets_the_firmwares_contexts() {
    // running, and halted by the firmware already: either way it has to be reset
    assert_eq!(stopped(Some(5), Some(3), 5), (Stopped::Reset, false, 8));
    assert_eq!(stopped(Some(0), Some(1), 4), (Stopped::Reset, false, 1));
}

#[test]
fn a_controller_that_does_not_answer_holds_nothing_up() {
    let (r, _, ms) = stopped(None, Some(1), 1);
    assert_eq!(r, Stopped::Running);
    assert!(ms <= 40);
    let (r, _, ms) = stopped(Some(1), None, 1);
    assert_eq!(r, Stopped::ResetPending);
    assert!(ms <= 1100);
    assert_eq!(stop_and_reset(&|_| u32::MAX, &|_, _| panic!("written to"), &|_| ()), Stopped::Gone);
}

#[test]
fn the_reset_after_boot_services_is_only_done_when_asked_for() {
    assert_eq!(reset_request("-v anxusbreset=1 keepsyms=1"), Reset::All);
    for args in ["", "-v keepsyms=1", "anxusbreset=0", "anxusbreset", "anxusbreset=10", "xanxusbreset=1"] {
        assert_eq!(reset_request(args), Reset::Off, "{args}");
    }
}

#[test]
fn unreadable_handoff_never_becomes_a_reset_command() {
    use std::cell::Cell;
    // Normal sequence: caps, command, halted status, command, reset, ready.
    for lost in 0..6 {
        let count = Cell::new(0);
        let writes = RefCell::new(Vec::new());
        let r = stop_and_reset(
            &|o| {
                let i = count.get();
                count.set(i + 1);
                if i >= lost { return u32::MAX; }
                assert_eq!(o, [0, 64, 68, 64, 64, 68][i]);
                [0x0100_0040, 5, 1, 4, 4, 1][i]
            },
            &|o, v| writes.borrow_mut().push((o, v)),
            &|_| (),
        );
        assert_eq!(r, Stopped::Gone, "read {lost}");
        assert_eq!(count.get(), lost + 1);
        let n = if lost < 2 { 0 } else if lost < 4 { 1 } else { 2 };
        assert_eq!(writes.borrow().as_slice(), &[(64, 4), (64, 6)][..n]);
    }
    for caps in [0, 0x0100_0010, 0x0100_0021, 0x0100_00ff] {
        assert_eq!(stop_and_reset(&|offset| { assert_eq!(offset, 0); caps },
            &|_, _| panic!("invalid capability length"), &|_| ()), Stopped::Gone);
    }
}

#[test]
fn halt_and_reset_include_the_last_poll_but_never_wait_beyond_it() {
    assert_eq!(stopped(Some(33), Some(1), 1), (Stopped::Running, true, 32));
    // Reset has a mandatory quiet millisecond before the 1000 ms polling budget.
    assert_eq!(stopped(Some(32), Some(1001), 1), (Stopped::Reset, false, 1033));
    assert_eq!(stopped(Some(32), Some(1002), 1), (Stopped::ResetPending, true, 1033));
}

#[test]
fn reset_matches_one_address_and_id_together() {
    let dock = (0x73, 0, 0);
    let request = reset_request("-v anxusbreset=73:00.0@1B21:2426 keepsyms=1");
    assert!(request.selects(dock, 0x1b21, 0x2426));
    assert!(!request.selects((0x74, 0, 0), 0x1b21, 0x2426));
    assert!(!request.selects((0x73, 1, 0), 0x1b21, 0x2426));
    assert!(!request.selects((0x73, 0, 1), 0x1b21, 0x2426));
    assert!(!request.selects(dock, 0x1b21, 0x2425));
    assert!(!request.selects(dock, 0x1022, 0x2426));
    assert!(!request.selects((0x0b, 0, 0), 0x1022, 0x43fc));
    for args in [
        "anxusbreset=73:00.0", "anxusbreset=1b21:2426", "anxusbreset=73:00.0@1b21:2426x",
        "anxusbreset=73:00.0@1b21:2426 anxusbreset=1", "anxusbreset=1 anxusbreset=0", "anxusbreset anxusbreset=1",
        "anxusbreset=73:00.0*1b21:2426", "anxusbreset=73:00.0@1b21:2425",
    ] {
        assert!(!reset_request(args).selects(dock, 0x1b21, 0x2426), "{args}");
    }
}

#[test]
fn scoped_handoff_keeps_the_boot_controller_and_usb4_router_out_of_the_reset_list() {
    // A single bus, two identical 64-bit xHCIs and a USB4 function. The test
    // uses aligned RAM for configuration space and both register windows.
    use anathema_xboot::xhci::usb_handoff;
    #[repr(align(4096))]
    struct Bar([u32; 1024]);
    let mut bars = [Bar([0; 1024]), Bar([0; 1024])];
    let mut ecam = vec![u32::MAX; 1 << 18];
    for (dev, bar) in bars.iter_mut().enumerate() {
        bar.0[0] = 0x0120_0040;
        let base = bar.0.as_ptr() as u64;
        let cfg = &mut ecam[dev << 13..];
        cfg[0] = 0x2426_1b21;
        cfg[1] = 6;
        cfg[2] = 0x0c03_3001;
        cfg[4] = (base as u32) | 4;
        cfg[5] = (base >> 32) as u32;
    }
    ecam[2 << 13] = 0x2425_1b21;
    ecam[(2 << 13) + 2] = 0x0c03_4001;
    let run = |args: &str, cfg: &[u32]| unsafe {
        usb_handoff(cfg.as_ptr() as u64, 0x73, 0x73, reset_request(args), &|_| panic!(), &mut |_| {})
    };
    let one = "anxusbreset=73:01.0@1b21:2426";
    assert!(run("", &ecam).bases().is_empty());
    assert_eq!(run("anxusbreset=1", &ecam).bases().len(), 2);
    assert_eq!(run(one, &ecam).bases(), &[bars[1].0.as_ptr() as u64]);
    assert!(run("anxusbreset=73:02.0@1b21:2425", &ecam).bases().is_empty());
    bars[1].0[4] = u32::MAX;
    assert_eq!(run("anxusbreset=1", &ecam).bases(), &[bars[0].0.as_ptr() as u64]);
    assert!(run(one, &ecam).bases().is_empty());
    bars[1].0[4] = 0;
    bars[1].0[0] = 0x0120_0001;
    assert!(run(one, &ecam).bases().is_empty());
    bars[1].0[0] = 0x0120_0040;
    assert_eq!(run(one, &ecam).bases(), &[bars[1].0.as_ptr() as u64]);
    assert_eq!(bars[1].0[0], 0x0120_0040);
    ecam[(1 << 13) + 1] = 0;
    assert!(run(one, &ecam).bases().is_empty());
}

#[test]
fn firmware_disables_decode_on_exit_and_we_restore_its_exact_command() {
    use anathema_xboot::xhci::usb_handoff;
    // RAM emulates the volatile registers, including the high half of a 64-bit BAR.
    #[repr(align(4096))]
    struct Bar([u32; 1024]);
    let mut bar = Bar([0; 1024]);
    bar.0[0] = 0x0100_0040;
    bar.0[4] = 0x0000_7001;
    let base = bar.0.as_mut_ptr() as u64;
    let mut cfg = vec![u32::MAX; 1 << 18];
    cfg[0] = 0x000d_1b36;
    cfg[1] = 0x0010_0007;
    cfg[2] = 0x0c03_3001;
    cfg[4] = base as u32 | 4;
    cfg[5] = (base >> 32) as u32;
    let command = cfg.as_mut_ptr().wrapping_add(1);
    let handoff = unsafe {
        usb_handoff(cfg.as_mut_ptr() as u64, 0, 0, reset_request("anxusbreset=00:00.0@1b36:000d"), &|_| panic!(), &mut |_| {})
    };
    let trace = RefCell::new(Vec::new());
    for saved in [0x0000, 0x0401, 0x0006] {
        cfg[1] = 0x0010_0000 | saved;
        bar.0[16] = 0;
        bar.0[17] = 9;
        trace.borrow_mut().clear();
        let result = unsafe {
            handoff.reset_at(base, &|us| {
                assert_eq!(us, 1000);
                assert_eq!(core::ptr::read_volatile(command), 0x0010_0002 | saved);
                let cmd = (base + 0x40) as *mut u32;
                assert_eq!(core::ptr::read_volatile(cmd), 2);
                core::ptr::write_volatile(cmd, 0);
            }, &|name, value| trace.borrow_mut().push((name.to_string(), value)))
        };
        assert_eq!(result, Stopped::Reset);
        assert_eq!(cfg[1], 0x0010_0000 | saved);
        assert_eq!(trace.borrow()[1], ("decode".into(), saved | 2));
        assert_eq!(trace.borrow().len(), if saved & 2 == 0 { 6 } else { 5 });
    }

    // A changed identity must block even a temporary command write.
    // Exercise this with decoding off. With it on, a later identity
    // check could mask a missing check before the first write.
    cfg[1] = 0x0010_0000;
    for index in [0, 2, 4, 5] {
        let old = cfg[index];
        cfg[index] ^= 0x100;
        let result = unsafe { handoff.reset_at(base, &|_| panic!(), &|_, _| panic!("reached command access")) };
        assert_eq!(result, Stopped::Gone);
        assert_eq!(cfg[1], 0x0010_0000);
        cfg[index] = old;
    }
    cfg[1] = 0x0010_0006;
    // No reset on changed identity/class/BAR, unexpected bus mastering,
    // device loss, reset already underway or Controller Not Ready.
    for (index, value) in [(0, 0x000e_1b36), (1, 4), (1, 0xffff), (2, 0x0c03_4001), (4, 4), (5, cfg[5] ^ 1)] {
        let old = cfg[index];
        cfg[index] = value;
        let result = unsafe { handoff.reset_at(base, &|_| panic!(), &|_, _| ()) };
        assert_eq!(result, Stopped::Gone);
        assert_eq!(cfg[index], value);
        assert_eq!(bar.0[16], 0);
        cfg[index] = old;
    }
    cfg[1] = 0x0010_0000;
    for (index, value) in [(0, 0x0120_0040), (4, 0xffff_ffff), (16, 2), (17, 1 << 11)] {
        let old = bar.0[index];
        bar.0[index] = value;
        let result = unsafe { handoff.reset_at(base, &|_| panic!(), &|_, _| ()) };
        assert_eq!(result, Stopped::Gone);
        assert_eq!(cfg[1], 0x0010_0000);
        assert_eq!(bar.0[index], value);
        bar.0[index] = old;
    }
}

#[test]
fn a_selected_controller_must_still_belong_to_the_os() {
    use anathema_xboot::xhci::usb_handoff;
    const BIOS: u32 = 1 << 16;
    const OS: u32 = 1 << 24;
    #[repr(align(4096))]
    struct Bar([u32; 1024]);
    let mut bar = Bar([0; 1024]);
    let base = bar.0.as_mut_ptr() as u64;
    bar.0[0] = 0x0120_0040;
    bar.0[4] = 0x0020_7001; // xECP 0x20 dwords, legacy capability at 0x80
    bar.0[16] = 1;
    bar.0[17] = 1;
    let mut cfg = vec![u32::MAX; 1 << 18];
    cfg[..6].copy_from_slice(&[0x2426_1b21, 0x0010_0006, 0x0c03_3001, 0, base as u32 | 4, (base >> 32) as u32]);
    let request = reset_request("anxusbreset=73:00.0@1b21:2426");
    let ecam = cfg.as_mut_ptr() as u64;
    for flags in [0, BIOS, BIOS | OS, u32::MAX] {
        bar.0[32] = 1;
        cfg[1] = 0x0010_0006;
        // Simulate firmware retaking the semaphore between the final
        // handoff readback and the choice of controller.
        let lost = unsafe {
            usb_handoff(ecam, 0x73, 0x73, request, &|_| panic!(), &mut |line| {
                if line.contains("after: legacy support") {
                    core::ptr::write_volatile((base + 0x80) as *mut u32, flags | 1);
                }
            })
        };
        assert_eq!(bar.0[32], flags | 1);
        assert!(lost.bases().is_empty(), "ownership {flags:#010x} before selection");

        bar.0[32] = 1;
        let good = unsafe { usb_handoff(ecam, 0x73, 0x73, request, &|_| panic!(), &mut |_| {}) };
        assert_eq!(good.bases(), &[base]);
        assert_eq!(bar.0[32], OS | 1);
        // This time ownership changes after the controller has been chosen.
        bar.0[32] = flags | 1;
        cfg[1] = 0x0010_0000;
        let result = unsafe { good.reset_at(base, &|_| panic!("unexpected reset"), &|_, _| {}) };
        assert_eq!(result, Stopped::Gone);
        assert_eq!(cfg[1], 0x0010_0000);
        assert_eq!(bar.0[16], 1);
        assert_eq!(bar.0[32], flags | 1);
    }
}
