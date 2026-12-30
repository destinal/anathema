//! Which of the firmware's graphics outputs macOS gets its first picture on.
//!
//! With one screen, the first handle that has a graphics output is as good as any. With two, EDK2-based firmware also
//! makes an output of its own on the console handle, which draws on both: it has no device path, and as two pictures
//! have no common memory its modes are BltOnly. The order of the handles is the order in which they were made, so a
//! firmware that connects a card (again) after its console has that one first, and macOS would start without any
//! picture. With one screen the same output is a copy of the real one, memory included, which is why it only shows
//! with two.
use alloc::{format, string::String, vec::Vec};

use crate::dt::display_pci_path;

/// One graphics output as the firmware describes it, in its current mode.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    /// The handle's device path, raw, with its end node; None for the console's own output.
    pub path: Option<Vec<u8>>,
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    /// The pixel format, for the record only.
    pub format: String,
    /// The picture's memory; 0 when the mode is BltOnly or the firmware names none.
    pub fb: u64,
    pub fb_len: u64,
    /// The firmware has read this output's monitor (EDID); None when it says nothing about it.
    pub monitor: Option<bool>,
}

impl Output {
    pub fn pci_path(&self) -> Option<Vec<u8>> {
        display_pci_path(self.path.as_deref()?)
    }
}

/// The output to hand over: one with memory, and a real one before the console's copy of it. When the console's own
/// output has memory, that is the picture people are looking at, so the real one with the same memory goes first.
/// Otherwise the first one whose monitor the firmware has read: macOS draws on this one alone until a graphics driver
/// runs, and with a second card nobody plugged anything into, that can be the wrong one. Then the firmware's order. With
/// no memory anywhere the first one, so the record names something.
pub fn choose(outs: &[Output]) -> Option<usize> {
    let real = |o: &Output| o.fb != 0 && o.pci_path().is_some();
    let console = outs.iter().find(|o| o.fb != 0 && o.path.is_none()).map(|o| o.fb);
    outs.iter()
        .position(|o| real(o) && Some(o.fb) == console)
        .or_else(|| outs.iter().position(|o| real(o) && o.monitor == Some(true)))
        .or_else(|| outs.iter().position(real))
        .or_else(|| outs.iter().position(|o| o.fb != 0))
        .or(if outs.is_empty() { None } else { Some(0) })
}

/// The card macOS calls the boot display: the one with the chosen picture. Only when that output has no PCI path, the
/// first one that has.
pub fn display_path(outs: &[Output], chosen: Option<usize>) -> Option<Vec<u8>> {
    chosen.and_then(|i| outs[i].pci_path()).or_else(|| outs.iter().find_map(Output::pci_path))
}

/// The lines for boot.log, one per output, so that a report from a PC with several screens says what the loader saw.
pub fn describe(outs: &[Output], chosen: Option<usize>) -> String {
    let mut s = format!("screens: {} graphics output(s)\n", outs.len());
    for (i, o) in outs.iter().enumerate() {
        let path = match &o.path {
            None => String::from("the console's own (no device path)"),
            Some(p) => path_text(p),
        };
        let memory = if o.fb == 0 { String::from("no memory") } else { format!("memory {:#x}+{:#x}", o.fb, o.fb_len) };
        let monitor = match o.monitor {
            None => "",
            Some(true) => ", monitor read",
            Some(false) => ", no monitor read",
        };
        let mark = if chosen != Some(i) { "" } else if o.fb == 0 { " <- first one, but macOS gets NO picture" } else { " <- macOS" };
        s.push_str(&format!("screen {}: {} {}x{} stride {} {} {}{}{}\n", i + 1, path, o.width, o.height, o.stride, o.format, memory, monitor, mark));
    }
    s
}

/// Pci(1,0)/Pci(0,0)/Adr(80010100): the parts that tell cards and their outputs apart; other nodes as type.subtype.
fn path_text(raw: &[u8]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut off = 0;
    while off + 4 <= raw.len() {
        let len = u16::from_le_bytes([raw[off + 2], raw[off + 3]]) as usize;
        if len < 4 || off + len > raw.len() || raw[off] == 0x7f {
            break;
        }
        let n = &raw[off..off + len];
        match (n[0], n[1]) {
            (2, 1) => {}
            (1, 1) if len == 6 => parts.push(format!("Pci({:x},{:x})", n[5], n[4])),
            (2, 3) if len >= 8 => {
                parts.push(format!("Adr({:x})", u32::from_le_bytes([n[4], n[5], n[6], n[7]])));
            }
            (t, st) => parts.push(format!("{:x}.{:x}", t, st)),
        }
        off += len;
    }
    parts.join("/")
}
