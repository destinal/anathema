//! The wake sequence: the only thing that stops a boot. It is long and fixed, so line noise, a serial mouse or a
//! device that talks on its own (a 3D printer, an Arduino) cannot produce it; the client sends it again and again
//! until the loader answers with [`ack`]. Printable ASCII only, so it also gets through a firmware terminal that
//! turns serial input into key presses.

use super::proto::{Reply, START_BOOT};

pub const WAKE: &[u8; 20] = b"~xboot-wake-7e1c9a5~";

/// REQ_BOOT code of the answer to the wake sequence: the loader stops at its next safe point.
pub const CODE_WOKEN: u32 = 0x100;

/// What the loader sends on the channel that woke it: a line for terminals and a REQ_BOOT message for clients.
pub fn ack() -> alloc::vec::Vec<u8> {
    let mut v = b"\r\nxboot: awake, stopping at the next safe point\r\n".to_vec();
    v.extend_from_slice(&Reply::boot(START_BOOT, CODE_WOKEN, 0).encode());
    v
}

/// Finds WAKE in a byte stream fed one byte at a time.
#[derive(Clone, Default)]
pub struct Matcher {
    have: usize,
}

impl Matcher {
    pub const fn new() -> Matcher {
        Matcher { have: 0 }
    }

    pub fn feed(&mut self, b: u8) -> bool {
        // WAKE has no proper prefix that is also a suffix of a longer prefix except the first byte, so falling back
        // to "matched the first byte or nothing" is exact
        if b == WAKE[self.have] {
            self.have += 1;
            if self.have == WAKE.len() {
                self.have = 0;
                return true;
            }
        } else {
            self.have = (b == WAKE[0]) as usize;
        }
        false
    }

    pub fn feed_all(&mut self, bytes: &[u8]) -> bool {
        let mut hit = false;
        for &b in bytes {
            hit |= self.feed(b);
        }
        hit
    }
}
