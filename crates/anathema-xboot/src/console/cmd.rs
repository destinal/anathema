//! Proxy commands: m1n1 1.9.9's generic ones with its numbers and argument order (`src/proxy.h`, `src/proxy.c`,
//! MIT, Copyright The Asahi Linux Contributors), and the loader's own x86 and xboot commands from 0x8000 on, a range
//! m1n1 does not use. The hardware side is the [`Machine`] trait, so the decoding and the permission rules are
//! tested on the host.

use super::proto::REQ_SIZE;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

// m1n1 1.9.9 opcodes the loader answers (all others answer S_BADCMD)
pub const P_NOP: u64 = 0x000;
pub const P_EXIT: u64 = 0x001;
pub const P_CALL: u64 = 0x002;
pub const P_GET_BOOTARGS: u64 = 0x003;
pub const P_GET_BASE: u64 = 0x004;
pub const P_SET_BAUD: u64 = 0x005;
pub const P_UDELAY: u64 = 0x006;
pub const P_SET_EXC_GUARD: u64 = 0x007;
pub const P_GET_EXC_COUNT: u64 = 0x008;
pub const P_REBOOT: u64 = 0x010;

pub const P_WRITE64: u64 = 0x100;
pub const P_READ64: u64 = 0x104;
pub const P_SET64: u64 = 0x108;
pub const P_CLEAR64: u64 = 0x10c;
pub const P_MASK64: u64 = 0x110;
pub const P_WRITEREAD64: u64 = 0x114;
pub const P_WRITEREAD8: u64 = 0x117;

pub const P_MEMCPY64: u64 = 0x200;
pub const P_MEMSET64: u64 = 0x204;
pub const P_MEMSET8: u64 = 0x207;

pub const P_XZDEC: u64 = 0x400;
pub const P_GZDEC: u64 = 0x401;

pub const P_HEAPBLOCK_ALLOC: u64 = 0x600;
pub const P_MALLOC: u64 = 0x601;
pub const P_MEMALIGN: u64 = 0x602;
pub const P_FREE: u64 = 0x603;

pub const P_IODEV_SET_USAGE: u64 = 0x900;
pub const P_IODEV_CAN_READ: u64 = 0x901;
pub const P_IODEV_CAN_WRITE: u64 = 0x902;
pub const P_IODEV_READ: u64 = 0x903;
pub const P_IODEV_WRITE: u64 = 0x904;
pub const P_IODEV_WHOAMI: u64 = 0x905;

// the loader's own commands
pub const P_X_IN8: u64 = 0x8000;
pub const P_X_IN16: u64 = 0x8001;
pub const P_X_IN32: u64 = 0x8002;
pub const P_X_OUT8: u64 = 0x8003;
pub const P_X_OUT16: u64 = 0x8004;
pub const P_X_OUT32: u64 = 0x8005;
pub const P_X_RDMSR: u64 = 0x8010;
pub const P_X_WRMSR: u64 = 0x8011;
pub const P_X_CPUID: u64 = 0x8020;
pub const P_X_PCI_READ: u64 = 0x8030;
pub const P_X_PCI_WRITE: u64 = 0x8031;
pub const P_X_PCI_LIST: u64 = 0x8032;
pub const P_X_ACPI_LIST: u64 = 0x8040;
pub const P_X_ACPI_GET: u64 = 0x8041;
pub const P_X_MEMMAP: u64 = 0x8050;
pub const P_X_VAR_READ: u64 = 0x8060;
pub const P_X_VAR_LIST: u64 = 0x8061;
pub const P_X_VAR_WRITE: u64 = 0x8062;
pub const P_X_FILE_LIST: u64 = 0x8070;
pub const P_X_FILE_READ: u64 = 0x8071;
pub const P_X_FILE_WRITE: u64 = 0x8072;
pub const P_X_FILE_DELETE: u64 = 0x8073;
pub const P_X_STATE: u64 = 0x8080;
pub const P_X_ARGS_GET: u64 = 0x8081;
pub const P_X_ARGS_SET: u64 = 0x8082;
pub const P_X_PATCHES: u64 = 0x8083;
pub const P_X_PATCH_SET: u64 = 0x8084;
pub const P_X_USBMAP: u64 = 0x8085;
pub const P_X_DEVTREE: u64 = 0x8086;
pub const P_X_LOG: u64 = 0x8087;
pub const P_X_PREV_LOG: u64 = 0x8088;
pub const P_X_REPORT: u64 = 0x8089;
pub const P_X_BOOT_LOG: u64 = 0x808a;
pub const P_X_WDT_INFO: u64 = 0x80a0;
pub const P_X_WDT_SET: u64 = 0x80a1;
pub const P_X_TCO_SET: u64 = 0x80a2;
pub const P_X_REPORT_MODE: u64 = 0x80a3;
pub const P_X_BOOT: u64 = 0x8090;
pub const P_X_LOAD_IMAGE: u64 = 0x8091;
pub const P_X_INFO: u64 = 0x80fe;
pub const P_X_RESULT: u64 = 0x80ff;

/// Version of the loader's own commands, in P_X_INFO.
pub const X_VERSION: u64 = 1;

pub const S_OK: i64 = 0;
/// Unknown, or an m1n1 command this x86 loader does not have (ARM, Apple, hypervisor).
pub const S_BADCMD: i64 = -1;
/// A write while \anathema\xconsole says `write=0`.
pub const S_DENIED: i64 = -16;
/// The access faulted (a #GP or #PF caught by the console), or the address is not mapped.
pub const S_FAULT: i64 = -17;
/// Bad argument.
pub const S_INVAL: i64 = -18;
/// The firmware call failed; retval holds its EFI status.
pub const S_FAILED: i64 = -19;
/// Not known at this stop (the device tree before `ready`).
pub const S_NOTYET: i64 = -20;

pub fn status_name(s: i64) -> &'static str {
    match s {
        S_OK => "ok",
        S_BADCMD => "unsupported command",
        S_DENIED => "denied (\\anathema\\xconsole has write=0)",
        S_FAULT => "fault (address not accessible)",
        S_INVAL => "invalid argument",
        S_FAILED => "firmware call failed",
        S_NOTYET => "not available at this stop",
        _ => "error",
    }
}

/// Where the loader is waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Right after the console came up: files are read, nothing prepared yet.
    Start = 1,
    /// Everything is prepared (command line, patches, device tree); boot services end next.
    Ready = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PatchRow {
    pub va: u64,
    pub list: &'static str,
    pub why: &'static str,
    /// The list is applied on this boot (AMD patches on an Intel CPU, for example, are not).
    pub used: bool,
}

/// What the loader knows and can still change, shared with the console.
#[derive(Clone, Debug)]
pub struct XbState {
    pub stage: Stage,
    /// The kernel command line; None until the loader has read it.
    pub args: Option<String>,
    /// The console changed `args`; the loader takes it at its next step.
    pub args_dirty: bool,
    /// At `ready`: the boot-uuid the device tree was built with (it can no longer change).
    pub uuid_fixed: Option<Option<String>>,
    pub patches: Vec<PatchRow>,
    /// \anathema\xskip as the loader read it; None before.
    pub xskip: Option<Vec<u64>>,
    /// Patches the console turned off / back on, by kernel VA.
    pub off: Vec<u64>,
    pub on: Vec<u64>,
    pub usb_map: Option<String>,
    pub dt: Option<Vec<u8>>,
    /// The boot_args page the loader prepares (0 before the ready stop).
    pub boot_args_addr: u64,
    pub prev_log: Vec<u8>,
    pub report: Option<Vec<u8>>,
    pub boot_log: Option<String>,
    pub config: String,
    /// The kernel-spliced timer (\anathema\xwatchdog, needs report mode): seconds this boot uses, where that came
    /// from, and whether its trampoline went in (None until the loader prepared the hooks).
    pub wdt_secs: Option<u64>,
    pub wdt_source: &'static str,
    pub wdt_hooked: Option<bool>,
    pub wdt_dirty: bool,
    /// Report mode (\anathema\xreport) for this boot; None until known. `report_set`: the console's choice.
    pub report_mode: Option<bool>,
    pub report_set: Option<bool>,
    /// Intel TCO watchdog: \anathema\watchdog seconds, the console's choice (Some(None) = off), what the loader did.
    pub tco_file: Option<u32>,
    pub tco_set: Option<Option<u32>>,
    pub tco_done: Option<String>,
    /// The previous run's panic text names the spliced watchdog.
    pub prev_watchdog_fired: bool,
    log: Vec<u8>,
    log_base: u64,
}

const LOG_CAP: usize = 4 << 20;

impl XbState {
    pub fn new(config: String) -> XbState {
        XbState {
            stage: Stage::Start,
            args: None,
            args_dirty: false,
            uuid_fixed: None,
            patches: Vec::new(),
            xskip: None,
            off: Vec::new(),
            on: Vec::new(),
            usb_map: None,
            dt: None,
            boot_args_addr: 0,
            prev_log: Vec::new(),
            report: None,
            boot_log: None,
            config,
            wdt_secs: None,
            wdt_source: "not read yet",
            wdt_hooked: None,
            wdt_dirty: false,
            report_mode: None,
            report_set: None,
            tco_file: None,
            tco_set: None,
            tco_done: None,
            prev_watchdog_fired: false,
            log: Vec::new(),
            log_base: 0,
        }
    }

    /// Everything printed so far, kept for `log` (the oldest part goes past 4 MiB).
    pub fn push_log(&mut self, s: &[u8]) {
        self.log.extend_from_slice(s);
        if self.log.len() > LOG_CAP {
            let cut = self.log.len() - LOG_CAP / 2;
            self.log.drain(..cut);
            self.log_base += cut as u64;
        }
    }

    /// The log from absolute offset `from` (0 = everything still kept) and the offset its end has.
    pub fn log_from(&self, from: u64) -> (&[u8], u64) {
        let start = from.saturating_sub(self.log_base).min(self.log.len() as u64) as usize;
        (&self.log[start..], self.log_base + self.log.len() as u64)
    }

    pub fn skipped(&self, va: u64) -> bool {
        if self.off.contains(&va) {
            true
        } else if self.on.contains(&va) {
            false
        } else {
            self.xskip.as_ref().is_some_and(|s| s.contains(&va))
        }
    }

    /// \anathema\xskip with the console's changes.
    pub fn effective_skip(&self, xskip: &[u64]) -> Vec<u64> {
        let mut v: Vec<u64> = xskip.iter().copied().filter(|va| !self.on.contains(va)).collect();
        for &va in &self.off {
            if !v.contains(&va) {
                v.push(va);
            }
        }
        v
    }

    pub fn set_patch(&mut self, va: u64, on: bool) {
        self.off.retain(|&v| v != va);
        self.on.retain(|&v| v != va);
        if on {
            self.on.push(va);
        } else {
            self.off.push(va);
        }
    }

    pub fn patch_table(&self) -> String {
        let mut s = String::new();
        if self.patches.is_empty() {
            s.push_str("patch list not known yet\n");
        }
        for (i, p) in self.patches.iter().enumerate() {
            let state = match (self.skipped(p.va), p.used) {
                (true, _) => "off",
                (false, true) => "on",
                (false, false) => "on (list not applied on this boot)",
            };
            let _ = writeln!(s, "{:3} {:#018x} {:<14} {:<36} {}", i, p.va, p.list, state, p.why);
        }
        s
    }

    /// Report mode this boot will have, with the console's choice.
    pub fn report_on(&self) -> Option<bool> {
        self.report_set.or(self.report_mode)
    }

    pub fn watchdog_text(&self) -> String {
        let mut s = String::new();
        let rep = match (self.report_on(), self.report_set) {
            (Some(true), Some(_)) => "on (set by the console)",
            (Some(false), Some(_)) => "off (set by the console)",
            (Some(true), None) => "on (\\anathema\\xreport)",
            (Some(false), None) => "off",
            (None, _) => "not read yet",
        };
        let _ = writeln!(s, "report mode: {}", rep);
        let armed = match (self.wdt_secs, self.wdt_hooked) {
            (None, _) => String::from("off"),
            (Some(n), Some(true)) => alloc::format!("armed, panic {} s after the kernel starts", n),
            (Some(n), Some(false)) => alloc::format!("{} s asked, but NOT spliced in (needs report mode and the _lapic_interrupt checkpoint)", n),
            (Some(n), None) => alloc::format!("{} s, spliced in when the loader prepares the kernel{}", n,
                if self.report_on() == Some(false) { " (report mode is off: it will not be)" } else { "" }),
        };
        let _ = writeln!(s, "kernel timer: {} (from {})", armed, self.wdt_source);
        let tco = match (self.tco_set, self.tco_file) {
            (Some(Some(n)), _) => alloc::format!("arm {} s before boot services end (set by the console)", n),
            (Some(None), _) => String::from("off (set by the console)"),
            (None, Some(n)) => alloc::format!("arm {} s before boot services end (\\anathema\\watchdog)", n),
            (None, None) => String::from("off"),
        };
        let _ = writeln!(s, "tco: {}", tco);
        if let Some(d) = &self.tco_done {
            let _ = writeln!(s, "tco: {}", d);
        }
        if self.report_mode.is_none() {
            s.push_str("(the stick's xreport, xwatchdog and watchdog files are read after this stop: until then this shows the console's own settings)\n");
        }
        let _ = writeln!(s, "previous run: the kernel timer {}", if self.prev_watchdog_fired { "FIRED (its panic is in the report)" } else { "did not fire" });
        s
    }

    pub fn stage_name(&self) -> &'static str {
        match self.stage {
            Stage::Start => "start",
            Stage::Ready => "ready",
        }
    }

    pub fn summary(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(s, "stop: {}", self.stage_name());
        let _ = writeln!(s, "console: {}", self.config);
        let _ = writeln!(s, "command line: {}", self.args.as_deref().unwrap_or("(not read yet)"));
        if self.args_dirty {
            let _ = writeln!(s, "command line changed by the console");
        }
        let off = self.patches.iter().filter(|p| self.skipped(p.va)).count();
        let _ = writeln!(s, "patches: {} known, {} off", self.patches.len(), off);
        let _ = writeln!(s, "device tree: {}", self.dt.as_ref().map_or(String::from("not built yet"), |d| alloc::format!("{} bytes", d.len())));
        let _ = writeln!(s, "previous kernel log: {} bytes", self.prev_log.len());
        s
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiEntry {
    pub sig: [u8; 4],
    pub addr: u64,
    pub len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemDesc {
    pub ty: u32,
    pub phys: u64,
    pub virt: u64,
    pub pages: u64,
    pub attr: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub dir: bool,
    pub size: u64,
    pub name: String,
}

/// The hardware and firmware under the console. Memory accesses are guarded: a fault answers None/false.
pub trait Machine {
    fn read(&mut self, addr: u64, width: u8) -> Option<u64>;
    fn write(&mut self, addr: u64, width: u8, v: u64) -> bool;
    fn copy_in(&mut self, addr: u64, out: &mut [u8]) -> bool;
    fn copy_out(&mut self, addr: u64, data: &[u8]) -> bool;
    /// `len` bytes with accesses of `width` bytes.
    fn memcpy(&mut self, dst: u64, src: u64, len: u64, width: u8) -> bool;
    fn memset(&mut self, dst: u64, v: u64, len: u64, width: u8) -> bool;
    fn port_in(&mut self, port: u16, width: u8) -> u32;
    fn port_out(&mut self, port: u16, width: u8, v: u32);
    fn rdmsr(&mut self, msr: u32) -> Option<u64>;
    fn wrmsr(&mut self, msr: u32, v: u64) -> bool;
    fn cpuid(&mut self, leaf: u32, sub: u32) -> [u32; 4];
    /// `sbdf`: segment << 16 | bus << 8 | device << 3 | function.
    fn pci_read(&mut self, sbdf: u32, off: u16, width: u8) -> Option<u32>;
    fn pci_write(&mut self, sbdf: u32, off: u16, width: u8, v: u32) -> bool;
    fn acpi_tables(&mut self) -> Vec<AcpiEntry>;
    fn memory_map(&mut self) -> Vec<MemDesc>;
    fn var_read(&mut self, guid: &[u8; 16], name: &str) -> Result<(u32, Vec<u8>), u64>;
    fn var_list(&mut self) -> Vec<([u8; 16], String)>;
    fn var_write(&mut self, guid: &[u8; 16], name: &str, attrs: u32, data: &[u8]) -> Result<(), u64>;
    fn file_list(&mut self, path: &str) -> Result<Vec<DirEntry>, u64>;
    fn file_read(&mut self, path: &str) -> Result<Vec<u8>, u64>;
    fn file_write(&mut self, path: &str, data: &[u8]) -> Result<(), u64>;
    fn file_delete(&mut self, path: &str) -> Result<(), u64>;
    fn alloc(&mut self, size: u64, align: u64) -> Option<u64>;
    fn free(&mut self, addr: u64) -> bool;
    fn udelay(&mut self, us: u64);
    /// Calls `f` with the UEFI (Microsoft x64) convention.
    fn call(&mut self, f: u64, args: [u64; 5]) -> u64;
    fn image_base(&mut self) -> u64;
    /// Faults caught since the last call.
    fn take_faults(&mut self) -> u64;
    /// The console's channels as m1n1 iodevs (0 COM1, 2 screen, 4.. USB serial).
    fn iodev_can_read(&mut self, id: u64) -> Option<u64>;
    fn iodev_can_write(&mut self, id: u64) -> Option<bool>;
    fn iodev_read(&mut self, id: u64, buf: &mut [u8]) -> Option<usize>;
    fn iodev_write(&mut self, id: u64, data: &[u8]) -> Option<usize>;
    fn iodev_set_usage(&mut self, id: u64, usage: u64) -> bool;
    fn iodev_whoami(&mut self) -> u64;
    fn channels(&mut self) -> String;
    /// The TCO watchdog: what the hardware says (read only).
    fn tco_probe(&mut self) -> String;
    /// Arm it now for `secs` (Some) or stop it (None); the log of what was done, Err when refused.
    fn tco_now(&mut self, secs: Option<u32>) -> Result<String, String>;
    fn xb(&mut self) -> &mut XbState;
}

/// What the session does after the reply went out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    Stay,
    /// Leave the console and go on to the next stop (or the end when there is none).
    Continue,
    /// Leave the console and boot without stopping again.
    Boot,
    Reboot,
    /// m1n1's P_SET_BAUD: new rate, then `count` times the 4-byte `pattern` at the new rate before the reply.
    SetBaud { baud: u32, count: u32, pattern: u32 },
    /// Load an EFI image from memory and start it.
    LoadImage { addr: u64, len: u64 },
}

/// Decodes and runs one proxy request. Keeps the scratch buffers the host allocated (it may always write those,
/// so read-only commands can take string and buffer arguments) and the result of the last data command.
pub struct Dispatcher {
    pub write_ok: bool,
    scratch: Vec<(u64, u64)>,
    pub result: Vec<u8>,
    /// One line per write or change the host asked for (what, where, how much, and how it went), for boot.log.
    pub audit: Vec<String>,
}

pub struct Outcome {
    pub status: i64,
    pub retval: u64,
    pub after: After,
}

fn ok(retval: u64) -> Outcome {
    Outcome { status: S_OK, retval, after: After::Stay }
}

fn err(status: i64) -> Outcome {
    Outcome { status, retval: 0, after: After::Stay }
}

const WIDTHS: [u8; 4] = [8, 4, 2, 1];
/// Biggest string or buffer argument the console reads from memory in one command.
pub const MAX_ARG: u64 = 64 << 20;

pub fn sig_u32(sig: &[u8; 4]) -> u64 {
    u32::from_le_bytes(*sig) as u64
}

impl Dispatcher {
    pub fn new(write_ok: bool) -> Dispatcher {
        Dispatcher { write_ok, scratch: Vec::new(), result: Vec::new(), audit: Vec::new() }
    }

    /// The host may write here: everything unless the file says write=0, else only its own scratch buffers.
    pub fn may_write(&self, addr: u64, len: u64) -> bool {
        self.write_ok
            || self.scratch.iter().any(|&(a, n)| addr >= a && addr.checked_add(len).is_some_and(|e| e <= a + n))
    }

    pub fn note_scratch(&mut self, addr: u64, len: u64) {
        self.scratch.push((addr, len));
    }

    fn data(&mut self, d: Vec<u8>) -> Outcome {
        let n = d.len() as u64;
        self.result = d;
        ok(n)
    }

    fn text(&mut self, s: String) -> Outcome {
        self.data(s.into_bytes())
    }

    fn arg_bytes(m: &mut dyn Machine, addr: u64, len: u64) -> Option<Vec<u8>> {
        if len > MAX_ARG {
            return None;
        }
        let mut v = alloc::vec![0u8; len as usize];
        m.copy_in(addr, &mut v).then_some(v)
    }

    fn arg_str(m: &mut dyn Machine, addr: u64, len: u64) -> Option<String> {
        if len > 4096 {
            return None;
        }
        String::from_utf8(Self::arg_bytes(m, addr, len)?).ok()
    }

    fn fail(retval: u64) -> Outcome {
        Outcome { status: S_FAILED, retval, after: After::Stay }
    }

    pub fn run(&mut self, m: &mut dyn Machine, op: u64, a: [u64; 6]) -> Outcome {
        let what = write_note(m, op, &a);
        let o = self.exec(m, op, a);
        if let Some(w) = what {
            let how = if o.status == S_OK { String::from("done") } else { String::from(status_name(o.status)) };
            self.audit.push(alloc::format!("xconsole write: {}: {}", w, how));
        }
        o
    }

    fn exec(&mut self, m: &mut dyn Machine, op: u64, a: [u64; 6]) -> Outcome {
        match op {
            P_NOP => ok(0),
            P_EXIT => Outcome { status: S_OK, retval: a[0], after: After::Boot },
            P_CALL => {
                if !self.write_ok {
                    return err(S_DENIED);
                }
                ok(m.call(a[0], [a[1], a[2], a[3], a[4], a[5]]))
            }
            P_GET_BOOTARGS => ok(m.xb().boot_args_addr),
            P_GET_BASE => ok(m.image_base()),
            P_SET_BAUD => {
                if !super::config::baud_ok(a[0] as u32) || a[0] > u32::MAX as u64 || a[1] > 1024 {
                    return err(S_INVAL);
                }
                Outcome { status: S_OK, retval: 0, after: After::SetBaud { baud: a[0] as u32, count: a[1] as u32, pattern: a[2] as u32 } }
            }
            P_UDELAY => {
                m.udelay(a[0].min(10_000_000));
                ok(0)
            }
            P_SET_EXC_GUARD => ok(0), // the console guards every access; the mode is ignored
            P_GET_EXC_COUNT => ok(m.take_faults()),
            P_REBOOT => Outcome { status: S_OK, retval: 0, after: After::Reboot },
            P_WRITE64..=P_WRITEREAD8 => self.rw(m, op, a),
            P_MEMCPY64..=P_MEMSET8 => {
                let i = (op - P_MEMCPY64) as usize;
                let w = WIDTHS[i % 4];
                let (dst, len) = (a[0], a[2]);
                if !self.may_write(dst, len) {
                    return err(S_DENIED);
                }
                let done = if i < 4 { m.memcpy(dst, a[1], len, w) } else { m.memset(dst, a[1], len, w) };
                if done { ok(0) } else { err(S_FAULT) }
            }
            P_XZDEC => err(S_BADCMD),
            P_GZDEC => {
                // (src, srclen, dst, dstlen) -> decompressed length; a negative tinf-like code on failure
                let Some(src) = Self::arg_bytes(m, a[0], a[1]) else { return err(S_FAULT) };
                match super::gz::gunzip(&src, a[3] as usize) {
                    Ok(out) => {
                        if !self.may_write(a[2], out.len() as u64) {
                            return err(S_DENIED);
                        }
                        if m.copy_out(a[2], &out) { ok(out.len() as u64) } else { err(S_FAULT) }
                    }
                    Err(code) => ok(code as u64),
                }
            }
            P_HEAPBLOCK_ALLOC | P_MALLOC | P_MEMALIGN => {
                let (size, align) = match op {
                    P_MEMALIGN => (a[1], a[0]),
                    _ => (a[0], 16),
                };
                if size == 0 || size > 1 << 32 || !align.is_power_of_two() || align > 1 << 21 {
                    return ok(0);
                }
                match m.alloc(size, align) {
                    Some(p) => {
                        self.scratch.push((p, size));
                        ok(p)
                    }
                    None => ok(0),
                }
            }
            P_FREE => {
                // only what the console handed out; anything else is refused instead of corrupting the pool
                match self.scratch.iter().position(|&(p, _)| p == a[0]) {
                    Some(i) => {
                        self.scratch.remove(i);
                        if m.free(a[0]) { ok(0) } else { err(S_FAULT) }
                    }
                    None => err(S_INVAL),
                }
            }
            P_IODEV_SET_USAGE => if m.iodev_set_usage(a[0], a[1]) { ok(0) } else { err(S_INVAL) },
            P_IODEV_CAN_READ => m.iodev_can_read(a[0]).map_or(err(S_INVAL), ok),
            P_IODEV_CAN_WRITE => m.iodev_can_write(a[0]).map_or(err(S_INVAL), |w| ok(w as u64)),
            P_IODEV_READ => {
                if a[2] > MAX_ARG {
                    return err(S_INVAL);
                }
                if !self.may_write(a[1], a[2]) {
                    return err(S_DENIED);
                }
                let mut buf = alloc::vec![0u8; a[2] as usize];
                match m.iodev_read(a[0], &mut buf) {
                    Some(n) => {
                        if m.copy_out(a[1], &buf[..n]) { ok(n as u64) } else { err(S_FAULT) }
                    }
                    None => err(S_INVAL),
                }
            }
            P_IODEV_WRITE => {
                let Some(d) = Self::arg_bytes(m, a[1], a[2]) else { return err(S_FAULT) };
                m.iodev_write(a[0], &d).map_or(err(S_INVAL), |n| ok(n as u64))
            }
            P_IODEV_WHOAMI => ok(m.iodev_whoami()),
            P_X_IN8..=P_X_IN32 => {
                let w = [1u8, 2, 4][(op - P_X_IN8) as usize];
                if a[0] > 0xffff {
                    return err(S_INVAL);
                }
                ok(m.port_in(a[0] as u16, w) as u64)
            }
            P_X_OUT8..=P_X_OUT32 => {
                let w = [1u8, 2, 4][(op - P_X_OUT8) as usize];
                if !self.write_ok {
                    return err(S_DENIED);
                }
                if a[0] > 0xffff {
                    return err(S_INVAL);
                }
                m.port_out(a[0] as u16, w, a[1] as u32);
                ok(0)
            }
            P_X_RDMSR => match m.rdmsr(a[0] as u32) {
                Some(v) => ok(v),
                None => err(S_FAULT),
            },
            P_X_WRMSR => {
                if !self.write_ok {
                    return err(S_DENIED);
                }
                if m.wrmsr(a[0] as u32, a[1]) { ok(0) } else { err(S_FAULT) }
            }
            P_X_CPUID => {
                let r = m.cpuid(a[0] as u32, a[1] as u32);
                let mut d = Vec::with_capacity(16);
                for v in r {
                    d.extend_from_slice(&v.to_le_bytes());
                }
                self.data(d)
            }
            P_X_PCI_READ => {
                let w = a[2] as u8;
                if !matches!(w, 1 | 2 | 4) || a[1] > 0xfff || a[1] % w as u64 != 0 {
                    return err(S_INVAL);
                }
                m.pci_read(a[0] as u32, a[1] as u16, w).map_or(err(S_FAULT), |v| ok(v as u64))
            }
            P_X_PCI_WRITE => {
                let w = a[2] as u8;
                if !self.write_ok {
                    return err(S_DENIED);
                }
                if !matches!(w, 1 | 2 | 4) || a[1] > 0xfff || a[1] % w as u64 != 0 {
                    return err(S_INVAL);
                }
                if m.pci_write(a[0] as u32, a[1] as u16, w, a[3] as u32) { ok(0) } else { err(S_FAULT) }
            }
            P_X_PCI_LIST => {
                // records of 16 bytes: sbdf u32, vendor u16, device u16, class u32 (rev in the low byte), header type u8,
                // MSI vectors u8 (0: no MSI capability), MSI-X table size u16 (0: no MSI-X)
                let mut d = Vec::new();
                let seg = (a[0] & 0xffff) as u32;
                for bus in 0..=255u32 {
                    for dev in 0..32u32 {
                        for func in 0..8u32 {
                            let sbdf = seg << 16 | bus << 8 | dev << 3 | func;
                            let Some(id) = m.pci_read(sbdf, 0, 4) else { continue };
                            if id & 0xffff == 0xffff || id == 0 {
                                if func == 0 {
                                    break;
                                }
                                continue;
                            }
                            let class = m.pci_read(sbdf, 8, 4).unwrap_or(0);
                            let hdr = m.pci_read(sbdf, 0xc, 4).unwrap_or(0) >> 16 & 0xff;
                            let (msi, msix) = msi_vectors(m, sbdf);
                            d.extend_from_slice(&sbdf.to_le_bytes());
                            d.extend_from_slice(&id.to_le_bytes());
                            d.extend_from_slice(&class.to_le_bytes());
                            d.push(hdr as u8);
                            d.push(msi);
                            d.extend_from_slice(&msix.to_le_bytes());
                            if func == 0 && hdr & 0x80 == 0 {
                                break;
                            }
                        }
                    }
                }
                self.data(d)
            }
            P_X_ACPI_LIST => {
                // records of 16 bytes: signature, length u32, address u64
                let mut d = Vec::new();
                for t in m.acpi_tables() {
                    d.extend_from_slice(&t.sig);
                    d.extend_from_slice(&t.len.to_le_bytes());
                    d.extend_from_slice(&t.addr.to_le_bytes());
                }
                self.data(d)
            }
            P_X_ACPI_GET => {
                // (signature as u32 LE, index among tables with it) -> the table
                let sig = (a[0] as u32).to_le_bytes();
                let Some(t) = m.acpi_tables().into_iter().filter(|t| t.sig == sig).nth(a[1] as usize) else {
                    return err(S_INVAL);
                };
                let mut v = alloc::vec![0u8; t.len as usize];
                if !m.copy_in(t.addr, &mut v) {
                    return err(S_FAULT);
                }
                self.data(v)
            }
            P_X_MEMMAP => {
                // records of 40 bytes: type u32, pad u32, phys, virt, pages, attribute (u64 each)
                let mut d = Vec::new();
                for e in m.memory_map() {
                    d.extend_from_slice(&e.ty.to_le_bytes());
                    d.extend_from_slice(&[0; 4]);
                    for v in [e.phys, e.virt, e.pages, e.attr] {
                        d.extend_from_slice(&v.to_le_bytes());
                    }
                }
                self.data(d)
            }
            P_X_VAR_READ => {
                // (guid ptr, name ptr, name len) -> attributes u32 then the data
                let Some(g) = Self::arg_bytes(m, a[0], 16) else { return err(S_FAULT) };
                let Some(name) = Self::arg_str(m, a[1], a[2]) else { return err(S_INVAL) };
                match m.var_read(&g.try_into().unwrap(), &name) {
                    Ok((attr, data)) => {
                        let mut d = attr.to_le_bytes().to_vec();
                        d.extend_from_slice(&data);
                        self.data(d)
                    }
                    Err(e) => Self::fail(e),
                }
            }
            P_X_VAR_LIST => {
                // text: one "GUID name" per line
                let mut s = String::new();
                for (g, n) in m.var_list() {
                    let _ = writeln!(s, "{} {}", fmt_guid(&g), n);
                }
                self.text(s)
            }
            P_X_VAR_WRITE => {
                // (guid ptr, name ptr, name len, attributes, data ptr, data len); only the loader's own namespace
                if !self.write_ok {
                    return err(S_DENIED);
                }
                let Some(g) = Self::arg_bytes(m, a[0], 16) else { return err(S_FAULT) };
                let g: [u8; 16] = g.try_into().unwrap();
                if g != ANATHEMA_VAR_GUID {
                    return err(S_DENIED);
                }
                let Some(name) = Self::arg_str(m, a[1], a[2]) else { return err(S_INVAL) };
                let Some(data) = Self::arg_bytes(m, a[4], a[5]) else { return err(S_FAULT) };
                match m.var_write(&g, &name, a[3] as u32, &data) {
                    Ok(()) => ok(0),
                    Err(e) => Self::fail(e),
                }
            }
            P_X_FILE_LIST => {
                // text: "d - name" or "f size name" per line
                let Some(p) = Self::arg_str(m, a[0], a[1]) else { return err(S_INVAL) };
                match m.file_list(&p) {
                    Ok(list) => {
                        let mut s = String::new();
                        for e in list {
                            if e.dir {
                                let _ = writeln!(s, "d - {}", e.name);
                            } else {
                                let _ = writeln!(s, "f {} {}", e.size, e.name);
                            }
                        }
                        self.text(s)
                    }
                    Err(e) => Self::fail(e),
                }
            }
            P_X_FILE_READ => {
                let Some(p) = Self::arg_str(m, a[0], a[1]) else { return err(S_INVAL) };
                match m.file_read(&p) {
                    Ok(d) => self.data(d),
                    Err(e) => Self::fail(e),
                }
            }
            P_X_FILE_WRITE | P_X_FILE_DELETE => {
                if !self.write_ok {
                    return err(S_DENIED);
                }
                let Some(p) = Self::arg_str(m, a[0], a[1]) else { return err(S_INVAL) };
                let r = if op == P_X_FILE_WRITE {
                    let Some(d) = Self::arg_bytes(m, a[2], a[3]) else { return err(S_FAULT) };
                    m.file_write(&p, &d)
                } else {
                    m.file_delete(&p)
                };
                match r {
                    Ok(()) => ok(0),
                    Err(e) => Self::fail(e),
                }
            }
            P_X_STATE => {
                let mut s = m.xb().summary();
                s.push_str("channels:\n");
                s.push_str(&m.channels());
                self.text(s)
            }
            P_X_ARGS_GET => match m.xb().args.clone() {
                Some(a) => self.text(a),
                None => err(S_NOTYET),
            },
            P_X_ARGS_SET => {
                let Some(s) = Self::arg_str(m, a[0], a[1]) else { return err(S_INVAL) };
                match set_args(m.xb(), s.trim()) {
                    Ok(()) => ok(0),
                    Err(why) => {
                        self.result = why.into_bytes();
                        err(S_INVAL)
                    }
                }
            }
            P_X_PATCHES => {
                let t = m.xb().patch_table();
                self.text(t)
            }
            P_X_PATCH_SET => {
                // (index in the patch list, on) or, with index u64::MAX, (_, on, kernel va)
                let xb = m.xb();
                let va = if a[0] == u64::MAX { a[2] } else {
                    match xb.patches.get(a[0] as usize) {
                        Some(p) => p.va,
                        None => return err(S_INVAL),
                    }
                };
                if !xb.patches.iter().any(|p| p.va == va) {
                    return err(S_INVAL);
                }
                xb.set_patch(va, a[1] != 0);
                ok(0)
            }
            P_X_USBMAP => match m.xb().usb_map.clone() {
                Some(t) => self.text(t),
                None => err(S_NOTYET),
            },
            P_X_DEVTREE => match m.xb().dt.clone() {
                Some(d) => self.data(d),
                None => err(S_NOTYET),
            },
            P_X_LOG => {
                // (absolute offset) -> u64 offset of the log's end, then the log from that offset on
                let (chunk, end) = {
                    let (c, e) = m.xb().log_from(a[0]);
                    (c.to_vec(), e)
                };
                let mut d = end.to_le_bytes().to_vec();
                d.extend_from_slice(&chunk);
                self.data(d)
            }
            P_X_PREV_LOG => {
                let d = m.xb().prev_log.clone();
                self.data(d)
            }
            P_X_REPORT => {
                // report.txt, after one line on whether the kernel timer ended the previous run
                let xb = m.xb();
                let Some(r) = xb.report.clone() else { return err(S_NOTYET) };
                let mut d = if xb.prev_watchdog_fired {
                    b"watchdog: the kernel timer (\\anathema\\xwatchdog) FIRED in the previous run\n".to_vec()
                } else {
                    b"watchdog: the kernel timer did not fire in the previous run\n".to_vec()
                };
                d.extend_from_slice(&r);
                self.data(d)
            }
            P_X_BOOT_LOG => match m.xb().boot_log.clone() {
                Some(t) => self.text(t),
                None => err(S_NOTYET),
            },
            P_X_WDT_INFO => {
                let mut t = m.xb().watchdog_text();
                t.push_str("tco hardware: ");
                t.push_str(&m.tco_probe());
                t.push('\n');
                self.text(t)
            }
            P_X_WDT_SET => {
                // (seconds, 0 = off) for the kernel-spliced timer of this boot
                if !self.write_ok {
                    return err(S_DENIED);
                }
                let secs = a[0];
                if secs != 0 && !(10..=7200).contains(&secs) {
                    return err(S_INVAL);
                }
                let xb = m.xb();
                if xb.stage == Stage::Ready && secs != 0 && xb.wdt_hooked != Some(true) {
                    self.result = b"the timer was not spliced into the kernel on this boot; set it at the start stop".to_vec();
                    return err(S_INVAL);
                }
                xb.wdt_secs = (secs != 0).then_some(secs);
                xb.wdt_source = "the console";
                xb.wdt_dirty = true;
                ok(0)
            }
            P_X_REPORT_MODE => {
                // (on) report mode for this boot; only before the loader prepared the kernel hooks
                if !self.write_ok {
                    return err(S_DENIED);
                }
                let xb = m.xb();
                if xb.stage != Stage::Start {
                    return err(S_NOTYET);
                }
                xb.report_set = Some(a[0] != 0);
                ok(0)
            }
            P_X_TCO_SET => {
                // (0 = off, 1 = arm; seconds): at the start stop it replaces \anathema\watchdog for this boot, at
                // the ready stop it acts on the hardware at once
                if !self.write_ok {
                    return err(S_DENIED);
                }
                let want = if a[0] == 0 { None } else { Some((a[1] as u32).clamp(crate::tco::MIN_SECS, crate::tco::MAX_SECS)) };
                if m.xb().stage == Stage::Start {
                    m.xb().tco_set = Some(want);
                    return ok(0);
                }
                match m.tco_now(want) {
                    Ok(log) => {
                        let xb = m.xb();
                        xb.tco_set = Some(want);
                        xb.tco_done = Some(match want {
                            Some(n) => alloc::format!("armed by the console for {} s", n),
                            None => String::from("stopped by the console"),
                        });
                        self.result = log.into_bytes();
                        ok(0)
                    }
                    Err(why) => {
                        self.result = why.into_bytes();
                        err(S_FAILED)
                    }
                }
            }
            P_X_BOOT => {
                // (1 = go on to the next stop, 0 = boot) -> 1 when there is a next stop to wait for
                let more = a[0] == 1 && m.xb().stage == Stage::Start;
                Outcome { status: S_OK, retval: more as u64, after: if a[0] == 1 { After::Continue } else { After::Boot } }
            }
            P_X_LOAD_IMAGE => {
                if !self.write_ok {
                    return err(S_DENIED);
                }
                if a[1] < 64 || a[1] > MAX_ARG {
                    return err(S_INVAL);
                }
                Outcome { status: S_OK, retval: 0, after: After::LoadImage { addr: a[0], len: a[1] } }
            }
            P_X_INFO => {
                // bits 0..7 version, 8 write allowed, 16..23 stop, 32..47 request size
                let stage = m.xb().stage as u64;
                ok(X_VERSION | (self.write_ok as u64) << 8 | stage << 16 | (REQ_SIZE as u64) << 32)
            }
            P_X_RESULT => ok(self.result.as_ptr() as u64),
            _ => err(S_BADCMD),
        }
    }

    fn rw(&mut self, m: &mut dyn Machine, op: u64, a: [u64; 6]) -> Outcome {
        let i = (op - P_WRITE64) as usize;
        let w = WIDTHS[i % 4];
        let addr = a[0];
        let mask = if w == 8 { u64::MAX } else { (1u64 << (w * 8)) - 1 };
        let group = i / 4; // 0 write, 1 read, 2 set, 3 clear, 4 mask, 5 writeread
        if group != 1 && !self.may_write(addr, w as u64) {
            return err(S_DENIED);
        }
        let r = match group {
            0 => m.write(addr, w, a[1] & mask).then_some(0),
            1 => m.read(addr, w),
            2 | 3 | 4 => m.read(addr, w).and_then(|v| {
                let n = match group {
                    2 => v | a[1],
                    3 => v & !a[1],
                    _ => v & !a[1] | a[2],
                } & mask;
                m.write(addr, w, n).then_some(n)
            }),
            _ => {
                if m.write(addr, w, a[1] & mask) { m.read(addr, w) } else { None }
            }
        };
        r.map_or(err(S_FAULT), ok)
    }
}

/// What a write-class command changes, for the audit; None for reads.
fn write_note(m: &mut dyn Machine, op: u64, a: &[u64; 6]) -> Option<String> {
    let path = |m: &mut dyn Machine, p: u64, n: u64| {
        if n > 4096 {
            return String::from("?");
        }
        let mut v = alloc::vec![0u8; n as usize];
        if m.copy_in(p, &mut v) { String::from_utf8_lossy(&v).into_owned() } else { String::from("?") }
    };
    Some(match op {
        P_CALL => alloc::format!("call {:#x} ({:#x}, {:#x}, {:#x}, {:#x}, {:#x})", a[0], a[1], a[2], a[3], a[4], a[5]),
        P_WRITE64..=P_WRITEREAD8 if (op - P_WRITE64) / 4 != 1 => {
            let i = op - P_WRITE64;
            let kind = ["write", "read", "set", "clear", "mask", "writeread"][(i / 4) as usize];
            alloc::format!("{} {} bytes at {:#x} value {:#x}", kind, WIDTHS[(i % 4) as usize], a[0], a[1])
        }
        P_MEMCPY64..=P_MEMSET8 => {
            let i = op - P_MEMCPY64;
            if i < 4 { alloc::format!("memcpy {} bytes to {:#x} from {:#x}", a[2], a[0], a[1]) } else { alloc::format!("memset {} bytes at {:#x} to {:#x}", a[2], a[0], a[1]) }
        }
        P_GZDEC => alloc::format!("gzip output to {:#x} (at most {} bytes)", a[2], a[3]),
        P_IODEV_READ => alloc::format!("iodev {} input into {:#x} (at most {} bytes)", a[0], a[1], a[2]),
        P_X_OUT8..=P_X_OUT32 => alloc::format!("port {:#x} out {} bytes value {:#x}", a[0], [1, 2, 4][(op - P_X_OUT8) as usize], a[1]),
        P_X_WRMSR => alloc::format!("msr {:#x} value {:#x}", a[0], a[1]),
        P_X_PCI_WRITE => alloc::format!("pci {:x}:{:02x}.{} offset {:#x} {} bytes value {:#x}", a[0] >> 8 & 0xff, a[0] >> 3 & 0x1f, a[0] & 7, a[1], a[2], a[3]),
        P_X_FILE_WRITE => alloc::format!("file {} ({} bytes)", path(m, a[0], a[1]), a[3]),
        P_X_FILE_DELETE => alloc::format!("delete file {}", path(m, a[0], a[1])),
        P_X_VAR_WRITE => alloc::format!("uefi variable {} ({} bytes)", path(m, a[1], a[2]), a[5]),
        P_X_LOAD_IMAGE => alloc::format!("load and start an image of {} bytes from {:#x}", a[1], a[0]),
        P_X_ARGS_SET => alloc::format!("command line for this boot: {}", path(m, a[0], a[1])),
        P_X_PATCH_SET => alloc::format!("patch {} {} for this boot", if a[0] == u64::MAX { alloc::format!("at {:#x}", a[2]) } else { alloc::format!("{}", a[0]) }, if a[1] != 0 { "on" } else { "off" }),
        P_X_WDT_SET => alloc::format!("kernel timer for this boot: {} s (0 = off)", a[0]),
        P_X_REPORT_MODE => alloc::format!("report mode for this boot: {}", a[0] != 0),
        P_X_TCO_SET => alloc::format!("tco watchdog: {}", if a[0] == 0 { String::from("off") } else { alloc::format!("{} s", a[1]) }),
        P_SET_BAUD => alloc::format!("line speed {} baud", a[0]),
        _ => return None,
    })
}

/// (MSI vectors the function can request, MSI-X table size), 0 where it has no such capability.
pub fn msi_vectors(m: &mut dyn Machine, sbdf: u32) -> (u8, u16) {
    let status = m.pci_read(sbdf, 4, 4).unwrap_or(0) >> 16;
    if status & 0x10 == 0 {
        return (0, 0);
    }
    let (mut msi, mut msix) = (0u8, 0u16);
    let mut at = m.pci_read(sbdf, 0x34, 1).unwrap_or(0) & 0xfc;
    for _ in 0..48 {
        if at < 0x40 {
            break;
        }
        let Some(h) = m.pci_read(sbdf, at as u16, 4) else { break };
        match h & 0xff {
            0x05 => msi = 1 << (h >> 17 & 7).min(5),
            0x11 => msix = (h >> 16 & 0x7ff) as u16 + 1,
            _ => {}
        }
        at = h >> 8 & 0xfc;
    }
    (msi, msix)
}

/// The variable namespace the console may write: Anathema's own vendor GUID
/// (a5b3c1f0-7e2d-4c8a-9b61-3d0e5f2a8c47; nothing in the firmware or macOS reads it).
pub const ANATHEMA_VAR_GUID: [u8; 16] = [
    0xf0, 0xc1, 0xb3, 0xa5, 0x2d, 0x7e, 0x8a, 0x4c, 0x9b, 0x61, 0x3d, 0x0e, 0x5f, 0x2a, 0x8c, 0x47,
];

/// A GUID in its usual text form (first three fields little-endian).
pub fn fmt_guid(g: &[u8; 16]) -> String {
    alloc::format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        u32::from_le_bytes(g[..4].try_into().unwrap()),
        u16::from_le_bytes([g[4], g[5]]),
        u16::from_le_bytes([g[6], g[7]]),
        g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]
    )
}

pub fn parse_guid(s: &str) -> Option<[u8; 16]> {
    let h: String = s.chars().filter(|c| *c != '-').collect();
    if h.len() != 32 || s.len() != 36 {
        return None;
    }
    let b: Vec<u8> = (0..16).map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()).collect::<Option<_>>()?;
    let mut g = [0u8; 16];
    g[..4].copy_from_slice(&[b[3], b[2], b[1], b[0]]);
    g[4..6].copy_from_slice(&[b[5], b[4]]);
    g[6..8].copy_from_slice(&[b[7], b[6]]);
    g[8..].copy_from_slice(&b[8..]);
    Some(g)
}

/// A new command line from the console. At `start` it replaces the one the loader will read; at `ready` the
/// device tree is built, so its boot-uuid must stay.
pub fn set_args(xb: &mut XbState, new: &str) -> Result<(), String> {
    if new.len() > 1000 {
        return Err(String::from("command line too long (the kernel takes 1024 bytes)"));
    }
    if let Some(fixed) = &xb.uuid_fixed {
        let now = crate::dt::boot_uuid_arg(new);
        if now != fixed.as_deref() {
            return Err(String::from("boot-uuid cannot change at the ready stop (the device tree has it); change it at the start stop"));
        }
    }
    xb.args = Some(String::from(new));
    xb.args_dirty = true;
    Ok(())
}
