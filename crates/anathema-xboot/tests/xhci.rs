use anathema_xboot::xhci::{cfg_addr, intx_wanted, mcfg_segment0, msi_vectors, reset_wanted, stop_and_reset, Stopped};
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
    assert!(reset_wanted("-v anxusbreset=1 keepsyms=1"));
    for args in ["", "-v keepsyms=1", "anxusbreset=0", "anxusbreset", "anxusbreset=10", "xanxusbreset=1"] {
        assert!(!reset_wanted(args), "{args}");
    }
}

// SPDX-License-Identifier: MIT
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
