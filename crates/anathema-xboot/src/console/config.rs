//! `\anathema\xconsole`: optional. Without it the console listens on COM1 and the USB serial adapters while the
//! loader works, never waits and never stops a boot unless the wake sequence arrives. The file only overrides:
//!
//! ```text
//! # comments start with #; keys are case-insensitive, one per line or separated by spaces
//! off                no listening at all (the loader behaves as it did before the console)
//! wait=5             stop at the start and wait this many seconds for the wake sequence (0..600)
//! wait=forever       stop at the start until a client wakes the loader
//! channel=all        all (default), com1, usb, or a list: com1,usb
//! baud=115200        line speed of COM1 and the USB serial adapters
//! write=0            refuse writes (memory, ports, MSRs, PCI, calls, files, images, watchdogs) in a session
//! fail_screen=1      test only: treat every write to the firmware's screen console as failed
//! ```
//! Unknown keys and bad values are reported and otherwise ignored.

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub off: bool,
    pub com1: bool,
    pub usb: bool,
    pub baud: u32,
    /// Seconds to wait at the start; None: until woken.
    pub wait_s: Option<u32>,
    pub write: bool,
    pub fail_screen: bool,
    /// What could not be understood, for the log.
    pub notes: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config { off: false, com1: true, usb: true, baud: 115_200, wait_s: Some(0), write: true, fail_screen: false, notes: Vec::new() }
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
                if tok.eq_ignore_ascii_case("off") {
                    c.off = true;
                    continue;
                }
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
                    "wait" => match v.as_str() {
                        "forever" | "always" => {
                            c.wait_s = None;
                            true
                        }
                        _ => match v.trim_end_matches('s').parse::<u32>() {
                            Ok(w) if w <= 600 => {
                                c.wait_s = Some(w);
                                true
                            }
                            _ => false,
                        },
                    },
                    "write" => yes(&v).map(|w| c.write = w).is_some(),
                    "fail_screen" => yes(&v).map(|w| c.fail_screen = w).is_some(),
                    "console" => yes(&v).map(|w| c.off = !w).is_some(),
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
        if self.off {
            return String::from("off");
        }
        let ch = match (self.com1, self.usb) {
            (true, true) => "com1,usb",
            (true, false) => "com1",
            _ => "usb",
        };
        let wait = match self.wait_s {
            None => String::from("forever"),
            Some(n) => alloc::format!("{}", n),
        };
        alloc::format!("channel={} baud={} wait={} write={}", ch, self.baud, wait, self.write as u8)
            + if self.fail_screen { " fail_screen=1" } else { "" }
    }
}
