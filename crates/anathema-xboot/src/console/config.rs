//! `\anathema\xconsole`: its presence turns the console on, its content can change the defaults.
//!
//! ```text
//! # comments start with #; keys are case-insensitive, one per line or separated by spaces
//! channel=all        all (default), com1, usb, or a list: com1,usb
//! baud=115200        line speed of COM1 and the USB serial adapters
//! wait=5             seconds to wait at the start for the wake key or a protocol packet (0..600)
//! write=1            allow memory/port/MSR/PCI writes, calls, file writes and loading an image (default 0)
//! fail_screen=1      test only: treat every write to the firmware's screen console as failed
//! ```
//! Unknown keys and bad values are reported and otherwise ignored.

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub com1: bool,
    pub usb: bool,
    pub baud: u32,
    pub wait_s: u32,
    pub write: bool,
    pub fail_screen: bool,
    /// What could not be understood, for the log.
    pub notes: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config { com1: true, usb: true, baud: 115_200, wait_s: 5, write: false, fail_screen: false, notes: Vec::new() }
    }
}

/// Baud rates every supported adapter and a 16550 with the 1.8432 MHz clock can do.
pub fn baud_ok(b: u32) -> bool {
    (300..=3_000_000).contains(&b)
}

fn yes(v: &str) -> Option<bool> {
    match v {
        "1" | "yes" | "on" | "true" => Some(true),
        "0" | "no" | "off" | "false" => Some(false),
        _ => None,
    }
}

impl Config {
    pub fn parse(text: &[u8]) -> Config {
        let mut c = Config::default();
        let text = String::from_utf8_lossy(text);
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("");
            for tok in line.split_whitespace() {
                let Some((k, v)) = tok.split_once('=') else {
                    c.notes.push(alloc::format!("xconsole: `{}` is not key=value, ignored", tok));
                    continue;
                };
                let (k, v) = (k.to_ascii_lowercase(), v.to_ascii_lowercase());
                let ok = match k.as_str() {
                    "channel" | "channels" => {
                        let (mut com1, mut usb, mut good) = (false, false, true);
                        for part in v.split(',') {
                            match part {
                                "all" => (com1, usb) = (true, true),
                                "com1" | "uart" | "serial" => com1 = true,
                                "usb" => usb = true,
                                _ => good = false,
                            }
                        }
                        if good && (com1 || usb) {
                            (c.com1, c.usb) = (com1, usb);
                        }
                        good && (com1 || usb)
                    }
                    "baud" => match v.parse::<u32>() {
                        Ok(b) if baud_ok(b) => {
                            c.baud = b;
                            true
                        }
                        _ => false,
                    },
                    "wait" => match v.trim_end_matches('s').parse::<u32>() {
                        Ok(w) if w <= 600 => {
                            c.wait_s = w;
                            true
                        }
                        _ => false,
                    },
                    "write" => yes(&v).map(|w| c.write = w).is_some(),
                    "fail_screen" => yes(&v).map(|w| c.fail_screen = w).is_some(),
                    _ => false,
                };
                if !ok {
                    c.notes.push(alloc::format!("xconsole: `{}` not understood, ignored", tok));
                }
            }
        }
        c
    }

    pub fn describe(&self) -> String {
        let ch = match (self.com1, self.usb) {
            (true, true) => "com1,usb",
            (true, false) => "com1",
            _ => "usb",
        };
        alloc::format!(
            "channel={} baud={} wait={} write={}",
            ch,
            self.baud,
            self.wait_s,
            self.write as u8,
        ) + if self.fail_screen { " fail_screen=1" } else { "" }
    }
}
