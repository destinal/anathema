//! The typed console: a line editor and commands with hex dumps, run through the same [`Dispatcher`] as the
//! binary protocol so the permission rules are the same.

use super::cmd::*;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

pub const PROMPT: &str = "xboot> ";

pub const HELP: &str = "\
numbers: 0x1f is hex, 31 decimal. Every write is noted in boot.log (write=0 in \\anathema\\xconsole refuses them).
  state                      where the loader is, its command line, channels
  md ADDR [LEN]              hex dump of memory (default 0x100 bytes)
  mr8|mr16|mr32|mr64 ADDR    read one value       mw8|mw16|mw32|mw64 ADDR VAL   write one
  in8|in16|in32 PORT         read an I/O port     out8|out16|out32 PORT VAL     write one
  rdmsr MSR | wrmsr MSR VAL  model-specific registers
  cpuid LEAF [SUB]
  pci                        PCI functions with class and MSI/MSI-X vectors
  pci B:D.F [OFF [LEN]]      config space dump    pciw B:D.F OFF WIDTH VAL
  acpi | acpi SIG [N]        ACPI tables, or one dumped
  memmap                     the UEFI memory map
  vars | var GUID NAME       UEFI variables
  ls [PATH] | cat PATH | hd PATH   files on the boot volume
  args | args NEW LINE...    the kernel command line, or a new one for this boot
  patches | patch N|VA on|off   the loader's kernel patches, on or off for this boot
  usbmap | dt | bootlog      what the loader prepared (at the ready stop)
  log [N] | prevlog [N] | report   this run's log, the previous kernel run's log, report.txt (last N lines)
  watchdog                   the kernel timer and the TCO watchdog, and whether the timer fired last run
  watchdog kernel SECS|off   the kernel-spliced timer for this boot (needs report mode)
  watchdog report on|off     report mode for this boot (at the start stop)
  watchdog tco SECS|off      the Intel TCO watchdog for this boot
  baud N                     change the line speed of this channel
  cont | boot | reboot       go on to the next stop / boot without stopping / restart
";

/// Echo and line assembly for one channel.
#[derive(Default)]
pub struct LineEdit {
    buf: String,
    last_cr: bool,
}

pub enum Key {
    Nothing,
    /// Bytes to send back (echo).
    Echo(Vec<u8>),
    Line(String),
}

impl LineEdit {
    pub fn clear(&mut self) {
        self.buf.clear();
    }

    pub fn feed(&mut self, b: u8) -> Key {
        let cr = self.last_cr;
        self.last_cr = b == b'\r';
        match b {
            b'\r' | b'\n' => {
                if b == b'\n' && cr {
                    return Key::Nothing; // CR LF from a terminal: one line
                }
                Key::Line(core::mem::take(&mut self.buf))
            }
            0x08 | 0x7f => {
                if self.buf.pop().is_some() {
                    Key::Echo(alloc::vec![0x08, b' ', 0x08])
                } else {
                    Key::Nothing
                }
            }
            0x03 | 0x15 => {
                // ^C, ^U: drop the line
                self.buf.clear();
                Key::Echo(alloc::vec![b'^', b'C', b'\r', b'\n'])
            }
            0x20..=0x7e if self.buf.len() < 1000 => {
                self.buf.push(b as char);
                Key::Echo(alloc::vec![b])
            }
            _ => Key::Nothing,
        }
    }
}

pub fn parse_num(s: &str) -> Option<u64> {
    let s = s.trim().trim_end_matches(',');
    let s = s.replace('_', "");
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(h, 16).ok()
    } else if s.bytes().any(|c| c.is_ascii_alphabetic()) {
        u64::from_str_radix(&s, 16).ok()
    } else {
        s.parse().ok()
    }
}

/// `B:D.F` or `S:B:D.F` (hex) as segment << 16 | bus << 8 | dev << 3 | fn.
pub fn parse_bdf(s: &str) -> Option<u32> {
    let (front, f) = s.rsplit_once('.')?;
    let parts: Vec<&str> = front.split(':').collect();
    let (seg, bus, dev) = match parts.as_slice() {
        [b, d] => ("0", *b, *d),
        [s, b, d] => (*s, *b, *d),
        _ => return None,
    };
    let h = |x: &str| u32::from_str_radix(x, 16).ok();
    let (seg, bus, dev, f) = (h(seg)?, h(bus)?, h(dev)?, h(f)?);
    (seg <= 0xffff && bus <= 0xff && dev < 32 && f < 8).then_some(seg << 16 | bus << 8 | dev << 3 | f)
}

pub fn fmt_bdf(sbdf: u32) -> String {
    alloc::format!("{:02x}:{:02x}.{}", sbdf >> 8 & 0xff, sbdf >> 3 & 0x1f, sbdf & 7)
}

/// Classic hex dump, 16 bytes a line, addresses from `base`.
pub fn hexdump(base: u64, data: &[u8]) -> String {
    let mut s = String::new();
    for (i, chunk) in data.chunks(16).enumerate() {
        let _ = write!(s, "{:016x} ", base + i as u64 * 16);
        for j in 0..16 {
            match chunk.get(j) {
                Some(b) => {
                    let _ = write!(s, "{}{:02x}", if j == 8 { "  " } else { " " }, b);
                }
                None => s.push_str(if j == 8 { "    " } else { "   " }),
            }
        }
        s.push_str("  |");
        for &b in chunk {
            s.push(if (0x20..0x7f).contains(&b) { b as char } else { '.' });
        }
        s.push_str("|\n");
    }
    s
}

pub fn mem_type_name(t: u32) -> &'static str {
    const N: [&str; 16] = [
        "reserved", "loader code", "loader data", "boot code", "boot data", "runtime code", "runtime data",
        "conventional", "unusable", "acpi reclaim", "acpi nvs", "mmio", "mmio port", "pal code", "persistent",
        "unaccepted",
    ];
    N.get(t as usize).copied().unwrap_or("other")
}

fn tail(text: &str, n: usize) -> &str {
    if n == 0 {
        return text;
    }
    let mut seen = 0;
    for (i, c) in text.char_indices().rev() {
        if c == '\n' && i + 1 < text.len() {
            seen += 1;
            if seen == n {
                return &text[i + 1..];
            }
        }
    }
    text
}

/// Runs one typed line. Output goes to `out`; the return value tells the session what to do next.
pub fn run_line(d: &mut Dispatcher, m: &mut dyn Machine, line: &str, out: &mut dyn FnMut(&str)) -> After {
    let t: Vec<&str> = line.split_whitespace().collect();
    let Some(&cmd) = t.first() else { return After::Stay };
    d.result.clear();
    let n = |i: usize| t.get(i).and_then(|s| parse_num(s));
    let mut s = String::new();
    // runs a proxy command and says why when it failed
    let mut call = |d: &mut Dispatcher, m: &mut dyn Machine, op: u64, a: &[u64]| -> Option<(u64, After)> {
        let mut args = [0u64; 6];
        args[..a.len()].copy_from_slice(a);
        let o = d.run(m, op, args);
        if o.status == S_OK {
            Some((o.retval, o.after))
        } else {
            let why = String::from_utf8_lossy(&d.result).into_owned();
            let extra = if o.status == S_INVAL && !why.is_empty() && op == P_X_ARGS_SET { alloc::format!(": {}", why) } else { String::new() };
            let efi = if o.status == S_FAILED { alloc::format!(" (efi status {:#x})", o.retval) } else { String::new() };
            out(&alloc::format!("error: {}{}{}\n", status_name(o.status), efi, extra));
            None
        }
    };
    let rw = |c: &str| -> Option<(u64, u8)> {
        let w = match &c[2..] {
            "8" => 8u8,
            "16" => 16,
            "32" => 32,
            "64" => 64,
            _ => return None,
        };
        let i = [64u8, 32, 16, 8].iter().position(|&x| x == w)? as u64;
        Some((i, w))
    };
    match cmd {
        "help" | "?" => s.push_str(HELP),
        "state" | "info" => {
            if call(d, m, P_X_STATE, &[]).is_some() {
                s.push_str(&String::from_utf8_lossy(&d.result));
            }
        }
        "md" | "x" => {
            let (Some(a), len) = (n(1), n(2).unwrap_or(0x100)) else {
                s.push_str("usage: md ADDR [LEN]\n");
                out(&s);
                return After::Stay;
            };
            let len = len.min(1 << 20) as usize;
            let mut buf = alloc::vec![0u8; len];
            if m.copy_in(a, &mut buf) {
                s.push_str(&hexdump(a, &buf));
            } else {
                // part of it may be readable: go 16 bytes at a time and stop at the first hole
                let mut got = 0;
                while got < len && m.copy_in(a + got as u64, &mut buf[got..(got + 16).min(len)]) {
                    got = (got + 16).min(len);
                }
                s.push_str(&hexdump(a, &buf[..got]));
                let _ = writeln!(s, "fault at or after {:#x}", a + got as u64);
            }
        }
        c if c.starts_with("mr") && rw(c).is_some() => {
            let (i, w) = rw(c).unwrap();
            match n(1) {
                Some(a) => {
                    if let Some((v, _)) = call(d, m, P_READ64 + i, &[a]) {
                        let _ = writeln!(s, "{:#x}: {:#0width$x}", a, v, width = w as usize / 4 + 2);
                    }
                }
                None => s.push_str("usage: mrN ADDR\n"),
            }
        }
        c if c.starts_with("mw") && rw(c).is_some() => {
            let (i, _) = rw(c).unwrap();
            match (n(1), n(2)) {
                (Some(a), Some(v)) => {
                    if call(d, m, P_WRITE64 + i, &[a, v]).is_some() {
                        s.push_str("ok\n");
                    }
                }
                _ => s.push_str("usage: mwN ADDR VAL\n"),
            }
        }
        "in8" | "in16" | "in32" | "out8" | "out16" | "out32" => {
            let i = match &cmd[cmd.len() - 1..] {
                "8" => 0,
                "6" => 1,
                _ => 2,
            };
            if cmd.starts_with("in") {
                match n(1) {
                    Some(p) => {
                        if let Some((v, _)) = call(d, m, P_X_IN8 + i, &[p]) {
                            let _ = writeln!(s, "port {:#x}: {:#x}", p, v);
                        }
                    }
                    None => s.push_str("usage: inN PORT\n"),
                }
            } else {
                match (n(1), n(2)) {
                    (Some(p), Some(v)) => {
                        if call(d, m, P_X_OUT8 + i, &[p, v]).is_some() {
                            s.push_str("ok\n");
                        }
                    }
                    _ => s.push_str("usage: outN PORT VAL\n"),
                }
            }
        }
        "rdmsr" => match n(1) {
            Some(r) => {
                if let Some((v, _)) = call(d, m, P_X_RDMSR, &[r]) {
                    let _ = writeln!(s, "msr {:#x} = {:#018x}", r, v);
                }
            }
            None => s.push_str("usage: rdmsr MSR\n"),
        },
        "wrmsr" => match (n(1), n(2)) {
            (Some(r), Some(v)) => {
                if call(d, m, P_X_WRMSR, &[r, v]).is_some() {
                    s.push_str("ok\n");
                }
            }
            _ => s.push_str("usage: wrmsr MSR VAL\n"),
        },
        "cpuid" => match n(1) {
            Some(l) => {
                let sub = n(2).unwrap_or(0);
                if call(d, m, P_X_CPUID, &[l, sub]).is_some() {
                    let r: Vec<u32> = d.result.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
                    let _ = writeln!(s, "cpuid {:#x}.{}: eax {:#010x} ebx {:#010x} ecx {:#010x} edx {:#010x}", l, sub, r[0], r[1], r[2], r[3]);
                }
            }
            None => s.push_str("usage: cpuid LEAF [SUB]\n"),
        },
        "pci" if t.len() == 1 => {
            if call(d, m, P_X_PCI_LIST, &[0]).is_some() {
                s.push_str("b:d.f   vendor:device class    hdr msi msi-x\n");
                for r in d.result.chunks_exact(16) {
                    let u = |o: usize| u32::from_le_bytes(r[o..o + 4].try_into().unwrap());
                    let msix = u16::from_le_bytes([r[14], r[15]]);
                    let _ = writeln!(
                        s,
                        "{} {:04x}:{:04x}     {:06x}.{:02x} {:02x}  {:<3} {}",
                        fmt_bdf(u(0)),
                        u(4) & 0xffff,
                        u(4) >> 16,
                        u(8) >> 8,
                        u(8) & 0xff,
                        r[12],
                        if r[13] == 0 { String::from("-") } else { alloc::format!("{}", r[13]) },
                        if msix == 0 { String::from("-") } else { alloc::format!("{}", msix) }
                    );
                }
            }
        }
        "pci" => match t.get(1).and_then(|x| parse_bdf(x)) {
            Some(bdf) => {
                let off = n(2).unwrap_or(0).min(0xfff);
                let len = n(3).unwrap_or(if t.len() > 2 { 4 } else { 0x100 }).min(0x1000 - off);
                let mut buf = Vec::new();
                let mut o = off & !3;
                while o < off + len {
                    match m.pci_read(bdf, o as u16, 4) {
                        Some(v) => buf.extend_from_slice(&v.to_le_bytes()),
                        None => break,
                    }
                    o += 4;
                }
                s.push_str(&hexdump(off & !3, &buf));
            }
            None => s.push_str("usage: pci [B:D.F [OFF [LEN]]]\n"),
        },
        "pciw" => match (t.get(1).and_then(|x| parse_bdf(x)), n(2), n(3), n(4)) {
            (Some(bdf), Some(off), Some(w), Some(v)) => {
                if call(d, m, P_X_PCI_WRITE, &[bdf as u64, off, w, v]).is_some() {
                    s.push_str("ok\n");
                }
            }
            _ => s.push_str("usage: pciw B:D.F OFF WIDTH(1,2,4) VAL\n"),
        },
        "acpi" if t.len() == 1 => {
            if call(d, m, P_X_ACPI_LIST, &[]).is_some() {
                for r in d.result.chunks_exact(16) {
                    let len = u32::from_le_bytes(r[4..8].try_into().unwrap());
                    let addr = u64::from_le_bytes(r[8..16].try_into().unwrap());
                    let _ = writeln!(s, "{} {:#012x} {:7} bytes", String::from_utf8_lossy(&r[..4]), addr, len);
                }
            }
        }
        "acpi" => {
            let mut sig = [b' '; 4];
            for (i, c) in t[1].bytes().take(4).enumerate() {
                sig[i] = c.to_ascii_uppercase();
            }
            if call(d, m, P_X_ACPI_GET, &[sig_u32(&sig), n(2).unwrap_or(0)]).is_some() {
                s.push_str(&hexdump(0, &d.result));
            }
        }
        "memmap" => {
            if call(d, m, P_X_MEMMAP, &[]).is_some() {
                let mut total = 0u64;
                for r in d.result.chunks_exact(40) {
                    let ty = u32::from_le_bytes(r[..4].try_into().unwrap());
                    let q = |o: usize| u64::from_le_bytes(r[o..o + 8].try_into().unwrap());
                    let (phys, pages, attr) = (q(8), q(24), q(32));
                    if ty == 7 {
                        total += pages;
                    }
                    let _ = writeln!(s, "{:#014x}-{:#014x} {:<13} attr {:#x}", phys, phys + pages * 4096, mem_type_name(ty), attr);
                }
                let _ = writeln!(s, "{} MiB conventional", total * 4096 >> 20);
            }
        }
        "vars" => {
            if call(d, m, P_X_VAR_LIST, &[]).is_some() {
                s.push_str(&String::from_utf8_lossy(&d.result));
            }
        }
        "var" => match (t.get(1).and_then(|g| parse_guid(g)), t.get(2)) {
            (Some(g), Some(name)) => {
                // arguments go by address, as in the binary protocol
                let (gp, np) = (g.as_ptr() as u64, name.as_ptr() as u64);
                if call(d, m, P_X_VAR_READ, &[gp, np, name.len() as u64]).is_some() {
                    let attr = u32::from_le_bytes(d.result[..4].try_into().unwrap());
                    let _ = writeln!(s, "attributes {:#x}, {} bytes", attr, d.result.len() - 4);
                    s.push_str(&hexdump(0, &d.result[4..]));
                }
            }
            _ => s.push_str("usage: var GUID NAME\n"),
        },
        "ls" | "cat" | "hd" => {
            let path = t.get(1).copied().unwrap_or("\\");
            if cmd != "ls" && t.len() < 2 {
                s.push_str("usage: cat|hd PATH\n");
            } else {
                let op = if cmd == "ls" { P_X_FILE_LIST } else { P_X_FILE_READ };
                if call(d, m, op, &[path.as_ptr() as u64, path.len() as u64]).is_some() {
                    if cmd == "hd" {
                        s.push_str(&hexdump(0, &d.result[..d.result.len().min(1 << 16)]));
                    } else {
                        s.push_str(&String::from_utf8_lossy(&d.result));
                        if !s.ends_with('\n') {
                            s.push('\n');
                        }
                    }
                }
            }
        }
        "args" if t.len() == 1 => {
            if call(d, m, P_X_ARGS_GET, &[]).is_some() {
                let _ = writeln!(s, "{}", String::from_utf8_lossy(&d.result));
            }
        }
        "args" => {
            let rest = line.trim_start()[4..].trim();
            if call(d, m, P_X_ARGS_SET, &[rest.as_ptr() as u64, rest.len() as u64]).is_some() {
                let _ = writeln!(s, "command line for this boot: {}", rest);
            }
        }
        "patches" => {
            if call(d, m, P_X_PATCHES, &[]).is_some() {
                s.push_str(&String::from_utf8_lossy(&d.result));
            }
        }
        "patch" => match (n(1), t.get(2).copied()) {
            (Some(i), Some(v @ ("on" | "off"))) => {
                // a number in the list, or the patch's kernel address
                let a = if i >= 0xffff_ff80_0000_0000 { [u64::MAX, (v == "on") as u64, i] } else { [i, (v == "on") as u64, 0] };
                if call(d, m, P_X_PATCH_SET, &a).is_some() {
                    let _ = writeln!(s, "patch {} {} for this boot", i, v);
                }
            }
            _ => s.push_str("usage: patch N on|off\n"),
        },
        "usbmap" | "bootlog" | "report" => {
            let op = match cmd {
                "usbmap" => P_X_USBMAP,
                "bootlog" => P_X_BOOT_LOG,
                _ => P_X_REPORT,
            };
            if call(d, m, op, &[]).is_some() {
                s.push_str(&String::from_utf8_lossy(&d.result));
            }
        }
        "dt" => {
            if call(d, m, P_X_DEVTREE, &[]).is_some() {
                s.push_str(&hexdump(0, &d.result));
            }
        }
        "log" | "prevlog" => {
            let lines = n(1).unwrap_or(40) as usize;
            let (op, skip) = if cmd == "log" { (P_X_LOG, 8) } else { (P_X_PREV_LOG, 0) };
            if call(d, m, op, &[0]).is_some() {
                let text = String::from_utf8_lossy(&d.result[skip..]).into_owned();
                s.push_str(tail(&text, lines));
                if !s.ends_with('\n') {
                    s.push('\n');
                }
            }
        }
        "watchdog" | "wdt" => match (t.get(1).copied(), t.get(2).copied()) {
            (None, _) => {
                if call(d, m, P_X_WDT_INFO, &[]).is_some() {
                    s.push_str(&String::from_utf8_lossy(&d.result));
                }
            }
            (Some("kernel"), Some(v)) => {
                let secs = if v == "off" { Some(0) } else { parse_num(v) };
                match secs {
                    Some(x) => {
                        if call(d, m, P_X_WDT_SET, &[x]).is_some() {
                            let _ = writeln!(s, "kernel timer for this boot: {}", if x == 0 { String::from("off") } else { alloc::format!("{} s", x) });
                        } else if !d.result.is_empty() {
                            let _ = writeln!(s, "{}", String::from_utf8_lossy(&d.result));
                        }
                    }
                    None => s.push_str("usage: watchdog kernel SECS|off\n"),
                }
            }
            (Some("report"), Some(v @ ("on" | "off"))) => {
                if call(d, m, P_X_REPORT_MODE, &[(v == "on") as u64]).is_some() {
                    let _ = writeln!(s, "report mode for this boot: {}", v);
                }
            }
            (Some("tco"), Some(v)) => {
                let secs = if v == "off" { Some(0) } else { parse_num(v) };
                match secs {
                    Some(x) => {
                        let r = call(d, m, P_X_TCO_SET, &[(x != 0) as u64, x]);
                        s.push_str(&String::from_utf8_lossy(&d.result));
                        if !s.is_empty() && !s.ends_with('\n') {
                            s.push('\n');
                        }
                        if r.is_some() {
                            let _ = writeln!(s, "tco for this boot: {}", if x == 0 { String::from("off") } else { alloc::format!("{} s", x) });
                        }
                    }
                    None => s.push_str("usage: watchdog tco SECS|off\n"),
                }
            }
            _ => s.push_str("usage: watchdog [kernel SECS|off | report on|off | tco SECS|off]\n"),
        },
        "baud" => match n(1) {
            Some(b) => {
                if let Some((_, after)) = call(d, m, P_SET_BAUD, &[b, 0, 0]) {
                    let _ = writeln!(s, "switching to {} baud", b);
                    out(&s);
                    return after;
                }
            }
            None => s.push_str("usage: baud N\n"),
        },
        "cont" | "c" => return call(d, m, P_X_BOOT, &[1]).map_or(After::Stay, |r| r.1),
        "boot" => return call(d, m, P_X_BOOT, &[0]).map_or(After::Stay, |r| r.1),
        "reboot" => return call(d, m, P_REBOOT, &[]).map_or(After::Stay, |r| r.1),
        _ => {
            let _ = writeln!(s, "unknown command `{}`; help lists them", cmd);
        }
    }
    out(&s);
    After::Stay
}
