// The UEFI half of the remote console (see src/console/ for the protocol and commands): the channels (the screen,
// COM1, USB serial adapters through EFI_USB_IO_PROTOCOL), guarded hardware access and the stops where the loader
// waits for the operator. Everything is off unless \anathema\xconsole exists.

use super::{acpi_find, acpi_rsdp, acpi_xsdt_tables, com1, LpcHw};
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use anathema_xboot::console::cmd::{self, After, Dispatcher, Machine, Stage, XbState};
use anathema_xboot::console::config::Config;
use anathema_xboot::console::human::{self, Key, LineEdit};
use anathema_xboot::console::proto::{self, Fed, Framer, Reply, Request};
use anathema_xboot::console::usbser::{self, Ident, Kind};
use core::arch::asm;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use uefi::boot::{self, MemoryType};
use uefi::fs::FileSystem;
use uefi::mem::memory_map::MemoryMap;
use uefi::proto::usb::io::{ControlTransfer, UsbIo};
use uefi::{cstr16, Handle, Identify};

// ---------------------------------------------------------------- global state

struct Racy<T>(UnsafeCell<T>);
// the loader is single-threaded and never runs this from an interrupt
unsafe impl<T> Sync for Racy<T> {}

static CON: Racy<Option<Box<Con>>> = Racy(UnsafeCell::new(None));
static ON: AtomicBool = AtomicBool::new(false);
static FAIL_SCREEN: AtomicBool = AtomicBool::new(false);
static HAS_COM1: AtomicBool = AtomicBool::new(false);
/// Text printed while a stop holds the console state; it is logged when the stop gives it back.
static STASH: Racy<Vec<u8>> = Racy(UnsafeCell::new(Vec::new()));

fn con() -> Option<&'static mut Con> {
    unsafe { (*CON.0.get()).as_deref_mut() }
}

fn take() -> Option<Box<Con>> {
    unsafe { (*CON.0.get()).take() }
}

fn put(c: Box<Con>) {
    unsafe { *CON.0.get() = Some(c) };
    let stash = unsafe { core::mem::take(&mut *STASH.0.get()) };
    if !stash.is_empty() {
        log(&String::from_utf8_lossy(&stash));
    }
}

/// The console is configured (the flag file exists).
pub fn enabled() -> bool {
    ON.load(SeqCst)
}

/// fail_screen=1: the loader acts as if the firmware's screen console failed every write.
pub fn screen_failed() -> bool {
    FAIL_SCREEN.load(SeqCst)
}

/// COM1 is one of the console's channels (so the screen fallback must not write it a second time).
pub fn has_com1() -> bool {
    HAS_COM1.load(SeqCst)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Human,
    Proxy,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flow {
    /// No operator: boot without stopping again.
    Detached,
    /// The operator said `cont`: stop again at the next stop.
    Next,
    /// The operator said `boot`: no more stops.
    Boot,
}

struct Con {
    cfg: Config,
    chans: Vec<Chan>,
    active: Option<usize>,
    mode: Mode,
    flow: Flow,
    disp: Dispatcher,
    xb: XbState,
    line: LineEdit,
    tsc_hz: u64,
    last_scan: u64,
    allocs: Vec<(u64, u64, usize)>, // (handed out, page base, pages)
    usb_seen: Vec<Handle>,
}

// ---------------------------------------------------------------- channels

enum Port {
    Com1,
    Screen,
    Usb(UsbPort),
}

struct UsbPort {
    handle: Handle,
    kind: Kind,
    ep_in: u8,
    ep_out: u8,
    mps: usize,
}

struct Chan {
    /// m1n1 iodev number: 0 COM1, 2 screen, 4.. USB.
    id: u64,
    name: String,
    port: Port,
    /// m1n1 usage bits: 1 console (gets the log), 2 proxy (takes requests).
    usage: u64,
    framer: Framer,
    rx: VecDeque<u8>,
    dead: bool,
    errors: u32,
    prev_ff: bool,
    baud: u32,
}

fn rdtsc() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}

fn inb(port: u16) -> u8 {
    let v: u8;
    unsafe { asm!("in al, dx", out("al") v, in("dx") port, options(nomem, nostack)) };
    v
}

fn outb(port: u16, v: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack)) };
}

const COM1: u16 = 0x3f8;

fn com1_set_baud(baud: u32) {
    let div = (115_200 / baud.max(1)).clamp(1, 0xffff) as u16;
    outb(COM1 + 1, 0);
    outb(COM1 + 3, 0x80);
    outb(COM1, div as u8);
    outb(COM1 + 1, (div >> 8) as u8);
    outb(COM1 + 3, 0x03);
    outb(COM1 + 2, 0xc7);
    outb(COM1 + 4, 0x03);
}

fn usb_open(h: Handle) -> Option<boot::ScopedProtocol<UsbIo>> {
    let params = boot::OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None };
    unsafe { boot::open_protocol::<UsbIo>(params, boot::OpenProtocolAttributes::GetProtocol) }.ok()
}

fn usb_control(io: &mut UsbIo, c: &usbser::Ctl) -> bool {
    let mut inbuf = alloc::vec![0u8; c.data_in as usize];
    let t = if c.data_in > 0 {
        ControlTransfer::DataIn(&mut inbuf)
    } else if !c.data.is_empty() {
        ControlTransfer::DataOut(&c.data)
    } else {
        ControlTransfer::None
    };
    io.control_transfer(c.request_type, c.request, c.value, c.index, t, 1000).is_ok()
}

impl Chan {
    fn new(id: u64, name: String, port: Port, baud: u32) -> Chan {
        Chan { id, name, port, usage: 3, framer: Framer::new(), rx: VecDeque::new(), dead: false, errors: 0, prev_ff: false, baud }
    }

    /// Whatever arrived, into `rx`. Never waits longer than a few milliseconds.
    fn poll(&mut self) {
        if self.dead {
            return;
        }
        match &mut self.port {
            Port::Com1 => {
                for _ in 0..64 {
                    let lsr = inb(COM1 + 5);
                    if lsr == 0xff || lsr & 1 == 0 {
                        break;
                    }
                    let b = inb(COM1);
                    // parity, framing errors and breaks: a floating line, not a character
                    if lsr & 0x1c == 0 {
                        self.rx.push_back(b);
                    }
                }
            }
            Port::Screen => {
                for _ in 0..16 {
                    let k = uefi::system::with_stdin(|i| i.read_key());
                    match k {
                        Ok(Some(uefi::proto::console::text::Key::Printable(c))) => {
                            let c = u16::from(c);
                            if c < 0x80 {
                                self.rx.push_back(c as u8);
                            }
                        }
                        Ok(Some(uefi::proto::console::text::Key::Special(s))) => {
                            if s == uefi::proto::console::text::ScanCode::ESCAPE {
                                self.rx.push_back(0x1b);
                            }
                        }
                        _ => break,
                    }
                }
            }
            Port::Usb(u) => {
                let Some(mut io) = usb_open(u.handle) else {
                    self.dead = true;
                    return;
                };
                let mut buf = alloc::vec![0u8; u.mps];
                match io.sync_bulk_receive(u.ep_in, &mut buf, 2) {
                    Ok(n) => {
                        self.errors = 0;
                        let mut got = Vec::new();
                        usbser::strip_in(&u.kind, &buf[..n], u.mps, &mut got);
                        self.rx.extend(got);
                    }
                    Err(e) => {
                        // a timeout is a quiet line; anything else counts towards giving the adapter up
                        if e.status() != uefi::Status::TIMEOUT {
                            self.errors += 1;
                            if self.errors > 20 {
                                self.dead = true;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Sends bytes; a channel that keeps failing is given up, never waited on for long.
    fn send(&mut self, data: &[u8]) {
        if self.dead || data.is_empty() {
            return;
        }
        match &mut self.port {
            Port::Com1 => {
                for &b in data {
                    let mut tries = 0u32;
                    while inb(COM1 + 5) & 0x20 == 0 {
                        tries += 1;
                        if tries > 200_000 {
                            self.dead = true;
                            return;
                        }
                    }
                    outb(COM1, b);
                }
            }
            Port::Screen => screen_write(&String::from_utf8_lossy(data)),
            Port::Usb(u) => {
                let Some(mut io) = usb_open(u.handle) else {
                    self.dead = true;
                    return;
                };
                for chunk in data.chunks(4096) {
                    if io.sync_bulk_send(u.ep_out, chunk, 1000).is_err() {
                        self.errors += 1;
                        if self.errors > 3 {
                            self.dead = true;
                        }
                        return;
                    }
                }
                self.errors = 0;
            }
        }
    }

    /// Log text with CR LF line ends (the screen does its own).
    fn send_text(&mut self, s: &str) {
        if matches!(self.port, Port::Screen) {
            self.send(s.as_bytes());
            return;
        }
        let mut v = Vec::with_capacity(s.len() + 16);
        for b in s.bytes() {
            if b == b'\n' {
                v.push(b'\r');
            }
            v.push(b);
        }
        self.send(&v);
    }

    fn set_baud(&mut self, baud: u32) -> bool {
        self.baud = baud;
        match &self.port {
            Port::Com1 => {
                com1_set_baud(baud);
                true
            }
            Port::Screen => true,
            Port::Usb(u) => {
                let kind = u.kind;
                let Some(mut io) = usb_open(u.handle) else { return false };
                usbser::baud_requests(&kind, baud).iter().all(|c| usb_control(&mut io, c))
            }
        }
    }

    fn describe(&self) -> String {
        alloc::format!(
            "{} {}{}{} usage {}\n",
            self.id,
            self.name,
            if self.dead { " (gone)" } else { "" },
            if matches!(self.port, Port::Screen) { String::new() } else { alloc::format!(" {} baud", self.baud) },
            self.usage
        )
    }
}

fn screen_write(s: &str) {
    if screen_failed() {
        return;
    }
    let usable = uefi::table::system_table_raw().is_some_and(|st| {
        let st = unsafe { st.as_ref() };
        !st.boot_services.is_null() && !st.stdout.is_null()
    });
    if usable {
        let _ = uefi::system::with_stdout(|o| core::fmt::Write::write_str(o, s));
    }
}

/// Text the loader printed: into the log and out to every serial channel that takes the log.
pub fn log(s: &str) {
    if !enabled() {
        return;
    }
    let Some(c) = con() else {
        unsafe { (*STASH.0.get()).extend_from_slice(s.as_bytes()) };
        return;
    };
    c.xb.push_log(s.as_bytes());
    for ch in c.chans.iter_mut() {
        if ch.usage & 1 != 0 && !matches!(ch.port, Port::Screen) {
            ch.send_text(s);
        }
    }
}

// ---------------------------------------------------------------- set-up

/// USB host controllers the firmware has not started (fast boot) are connected, so adapters on them enumerate.
fn connect_usb_controllers() -> usize {
    use uefi::proto::device_path::DevicePath;
    let Ok(handles) = boot::locate_handle_buffer(boot::SearchType::ByProtocol(&DevicePath::GUID)) else { return 0 };
    let Some((ecam, first, last)) = acpi_find(b"MCFG").and_then(anathema_xboot::xhci::mcfg_segment0) else { return 0 };
    let mut n = 0;
    for &h in handles.iter() {
        let params = boot::OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None };
        let Ok(dp) = (unsafe { boot::open_protocol::<DevicePath>(params, boot::OpenProtocolAttributes::GetProtocol) }) else {
            continue;
        };
        // PciRoot(0)/Pci(d,f)/Pci(d,f)...: follow the bridges' secondary bus numbers
        let mut bus = first as u64;
        let mut bdf = None;
        let mut only_pci = true;
        for node in dp.node_iter() {
            let (t, s) = (node.device_type().0, node.sub_type().0);
            let data = node.data();
            if t == 2 && s == 1 {
                continue; // ACPI (the root)
            }
            if t == 1 && s == 1 && data.len() >= 2 {
                if let Some((b, d, f)) = bdf {
                    let cfg = ecam + ((b as u64 - first as u64) << 20 | (d as u64) << 15 | (f as u64) << 12);
                    bus = unsafe { core::ptr::read_volatile((cfg + 0x18) as *const u32) } as u64 >> 8 & 0xff;
                }
                bdf = Some((bus as u8, data[1], data[0]));
                continue;
            }
            only_pci = false;
        }
        let Some((b, d, f)) = bdf.filter(|_| only_pci) else { continue };
        if b < first || b > last || d >= 32 || f >= 8 {
            continue;
        }
        let cfg = ecam + ((b as u64 - first as u64) << 20 | (d as u64) << 15 | (f as u64) << 12);
        let class = unsafe { core::ptr::read_volatile((cfg + 8) as *const u32) } >> 16;
        if class == 0x0c03 && boot::connect_controller(h, &[], None, true).is_ok() {
            n += 1;
        }
    }
    n
}

/// The firmware's own terminal on COM1 reads the port too and would take the console's input: take it away.
fn release_firmware_com1() -> usize {
    use uefi::proto::console::serial::Serial;
    use uefi::proto::device_path::DevicePath;
    let Ok(handles) = boot::locate_handle_buffer(boot::SearchType::ByProtocol(&Serial::GUID)) else { return 0 };
    let mut n = 0;
    for &h in handles.iter() {
        let params = boot::OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None };
        let Ok(dp) = (unsafe { boot::open_protocol::<DevicePath>(params, boot::OpenProtocolAttributes::GetProtocol) }) else {
            continue;
        };
        // ACPI(PNP0501, UID 0): the first 16550, at 0x3f8
        let com1 = dp.node_iter().any(|node| {
            let d = node.data();
            node.device_type().0 == 2 && node.sub_type().0 == 1 && d.len() >= 8 && d[..8] == [0xd0, 0x41, 0x01, 0x05, 0, 0, 0, 0]
        });
        drop(dp);
        if com1 && boot::disconnect_controller(h, None, None).is_ok() {
            n += 1;
        }
    }
    n
}

/// A 16550 at 0x3f8 keeps what is written to its scratch register.
fn com1_present() -> bool {
    [0x5au8, 0xa5].iter().all(|&v| {
        outb(COM1 + 7, v);
        inb(COM1 + 7) == v
    })
}

fn acpi_lists_pnp0501() -> bool {
    // EISAID("PNP0501") as an AML DWordConst
    super::aml_tables().is_some_and(|t| t.iter().any(|a| a.windows(5).any(|w| w == [0x0c, 0x41, 0xd0, 0x05, 0x01])))
}

/// Reads \anathema\xconsole and brings up the channels. Without the file nothing at all happens.
pub fn init(fs: &mut FileSystem, prev_log: &[u8], prev_watchdog_fired: bool) -> bool {
    let Ok(text) = fs.read(cstr16!("\\anathema\\xconsole")) else { return false };
    let cfg = Config::parse(&text);
    FAIL_SCREEN.store(cfg.fail_screen, SeqCst);
    let t0 = rdtsc();
    boot::stall(core::time::Duration::from_micros(20_000));
    let tsc_hz = (rdtsc() - t0) * 50;
    let mut notes: Vec<String> = cfg.notes.clone();
    let mut chans = alloc::vec![Chan::new(2, String::from("screen"), Port::Screen, 0)];
    if cfg.com1 {
        let released = release_firmware_com1();
        if com1_present() {
            com1_set_baud(cfg.baud);
            chans.push(Chan::new(0, String::from("com1 (16550 at 0x3f8)"), Port::Com1, cfg.baud));
            HAS_COM1.store(true, SeqCst);
            notes.push(alloc::format!(
                "xconsole: com1 found{}{}",
                if acpi_lists_pnp0501() { ", ACPI lists PNP0501" } else { "" },
                if released > 0 { ", taken from the firmware's terminal" } else { "" }
            ));
        } else {
            notes.push(String::from("xconsole: no 16550 at 0x3f8"));
        }
    }
    let mut xb = XbState::new(cfg.describe());
    xb.prev_log = prev_log.to_vec();
    xb.prev_watchdog_fired = prev_watchdog_fired;
    // what the loader will most likely use; it is replaced with the real command line once read
    let guess = fs.read(cstr16!("\\anathema\\xargs-try.txt")).or_else(|_| fs.read(cstr16!("\\anathema\\xargs.txt")));
    xb.args = Some(match guess {
        Ok(d) => String::from(String::from_utf8_lossy(&d).trim()),
        Err(_) => String::from(anathema_xboot::boot_data::DEFAULT_ARGS),
    });
    let c = Box::new(Con {
        disp: Dispatcher::new(cfg.write),
        cfg,
        chans,
        active: None,
        mode: Mode::Human,
        flow: Flow::Detached,
        xb,
        line: LineEdit::default(),
        tsc_hz,
        last_scan: 0,
        allocs: Vec::new(),
        usb_seen: Vec::new(),
    });
    unsafe { *CON.0.get() = Some(c) };
    ON.store(true, SeqCst);
    let c = con().unwrap();
    if c.cfg.usb {
        let n = connect_usb_controllers();
        if n > 0 {
            notes.push(alloc::format!("xconsole: connected {} usb controller(s)", n));
        }
        scan_usb(c, &mut notes);
    }
    notes.push(alloc::format!("xconsole: on ({}), guard {}", c.cfg.describe(), if guard_ok() { "on" } else { "NOT available" }));
    for ch in &c.chans {
        notes.push(alloc::format!("xconsole: channel {}", ch.describe().trim_end()));
    }
    for n in notes {
        super::con_write(&n);
        super::con_write("\n");
    }
    true
}

fn scan_usb(c: &mut Con, notes: &mut Vec<String>) {
    c.last_scan = rdtsc();
    let Ok(handles) = boot::locate_handle_buffer(boot::SearchType::ByProtocol(&UsbIo::GUID)) else { return };
    for &h in handles.iter() {
        if c.usb_seen.contains(&h) {
            continue;
        }
        c.usb_seen.push(h);
        let Some(mut io) = usb_open(h) else { continue };
        let (Ok(dd), Ok(id)) = (io.device_descriptor(), io.interface_descriptor()) else { continue };
        let ident = Ident {
            vid: dd.id_vendor,
            pid: dd.id_product,
            bcd_device: dd.bcd_device,
            dev_class: dd.device_class,
            if_number: id.interface_number,
            if_class: id.interface_class,
            if_subclass: id.interface_subclass,
            if_protocol: id.interface_protocol,
        };
        let Some(kind) = usbser::identify(&ident) else { continue };
        let (mut ep_in, mut ep_out, mut mps) = (0u8, 0u8, 64usize);
        for i in 0..id.num_endpoints {
            let Ok(ep) = io.endpoint_descriptor(i) else { continue };
            if ep.attributes & 3 != 2 {
                continue;
            }
            if ep.endpoint_address & 0x80 != 0 {
                ep_in = ep.endpoint_address;
                mps = (ep.max_packet_size & 0x7ff).max(8) as usize;
            } else {
                ep_out = ep.endpoint_address;
            }
        }
        let name = alloc::format!("usb {} {:04x}:{:04x} if {}", kind.name(), ident.vid, ident.pid, ident.if_number);
        if ep_in == 0 || ep_out == 0 {
            notes.push(alloc::format!("xconsole: {}: no bulk endpoints, skipped", name));
            continue;
        }
        let used: Vec<u64> = c.chans.iter().map(|ch| ch.id).collect();
        let Some(id) = (4..12u64).find(|i| !used.contains(i)) else {
            notes.push(alloc::format!("xconsole: {}: more than 8 adapters, skipped", name));
            continue;
        };
        if !usbser::init_requests(&kind, c.cfg.baud).iter().all(|r| usb_control(&mut io, r)) {
            notes.push(alloc::format!("xconsole: {}: set-up requests failed, skipped", name));
            continue;
        }
        drop(io);
        let ch = Chan::new(id, name, Port::Usb(UsbPort { handle: h, kind, ep_in, ep_out, mps }), c.cfg.baud);
        notes.push(alloc::format!("xconsole: channel {}", ch.describe().trim_end()));
        c.chans.push(ch);
    }
}

// ---------------------------------------------------------------- fault guard

// EFI_CPU_ARCH_PROTOCOL: RegisterInterruptHandler is its sixth member. While a console access runs, #GP and #PF go to
// on_fault, which resumes after the access; the rest of the time the firmware's own handlers are in place.
const CPU_ARCH_GUID: uefi::Guid = uefi::guid!("26baccb1-6f42-11d4-bce7-0080c73c8881");
type Handler = unsafe extern "efiapi" fn(isize, *mut u8);
#[repr(C)]
struct CpuArch {
    _fns: [usize; 5],
    register: unsafe extern "efiapi" fn(*mut CpuArch, isize, Option<Handler>) -> uefi::Status,
}

static RECOVER: AtomicU64 = AtomicU64::new(0);
static FAULTS: AtomicU64 = AtomicU64::new(0);
static FAULTS_TAKEN: AtomicU64 = AtomicU64::new(0);
// EFI_SYSTEM_CONTEXT_X64: ExceptionData, the 512-byte FXSAVE area, DR0-3/6/7, CR0-4/8, RFLAGS, LDTR, TR, GDTR[2],
// IDTR[2], then RIP
const CTX_RIP: usize = 8 + 512 + 6 * 8 + 6 * 8 + 8 + 2 * 8 + 4 * 8;

unsafe extern "efiapi" fn on_fault(_vector: isize, ctx: *mut u8) {
    let to = RECOVER.swap(0, SeqCst);
    if to != 0 {
        core::ptr::write_volatile(ctx.add(CTX_RIP) as *mut u64, to);
        FAULTS.fetch_add(1, SeqCst);
        return;
    }
    com1("xconsole: unexpected fault outside a guarded access, halting\n");
    loop {
        asm!("cli; hlt");
    }
}

fn cpu_arch() -> Option<*mut CpuArch> {
    let st = uefi::table::system_table_raw()?;
    unsafe {
        let bs = (*st.as_ptr()).boot_services;
        if bs.is_null() {
            return None;
        }
        let mut p: *mut core::ffi::c_void = core::ptr::null_mut();
        let s = ((*bs).locate_protocol)(&CPU_ARCH_GUID as *const _ as *const _, core::ptr::null_mut(), &mut p);
        (s == uefi_status_ok() && !p.is_null()).then_some(p as *mut CpuArch)
    }
}

fn uefi_status_ok() -> uefi::Status {
    uefi::Status::SUCCESS
}

static GUARD_OK: AtomicU64 = AtomicU64::new(2); // 2 = not tried

fn guard_ok() -> bool {
    if GUARD_OK.load(SeqCst) == 2 {
        let ok = unsafe { guarded(|| ()).is_some() };
        GUARD_OK.store(ok as u64, SeqCst);
    }
    GUARD_OK.load(SeqCst) == 1
}

/// Runs `f` with the fault handlers in place. None when they could not be installed (another handler is there).
unsafe fn guarded<R>(f: impl FnOnce() -> R) -> Option<R> {
    let cpu = cpu_arch()?;
    let _tpl = boot::raise_tpl(boot::Tpl::NOTIFY);
    let mut took = Vec::new();
    for v in [13isize, 14] {
        if ((*cpu).register)(cpu, v, Some(on_fault)) == uefi::Status::SUCCESS {
            took.push(v);
        }
    }
    let r = (took.len() == 2).then(f);
    for v in took {
        let _ = ((*cpu).register)(cpu, v, None);
    }
    r
}

macro_rules! guarded_asm {
    ($($t:tt)*) => {{
        let before = FAULTS.load(SeqCst);
        asm!(
            "lea {t}, [rip + 2f]",
            "mov qword ptr [{rec}], {t}",
            $($t)*
            t = out(reg) _,
            rec = in(reg) RECOVER.as_ptr(),
        );
        RECOVER.store(0, SeqCst);
        FAULTS.load(SeqCst) == before
    }};
}

unsafe fn g_read(addr: u64, width: u8) -> Option<u64> {
    let mut v: u64 = 0;
    let ok = match width {
        1 => guarded_asm!("movzx {v:e}, byte ptr [{a}]", "2:", a = in(reg) addr, v = inout(reg) v,),
        2 => guarded_asm!("movzx {v:e}, word ptr [{a}]", "2:", a = in(reg) addr, v = inout(reg) v,),
        4 => guarded_asm!("mov {v:e}, dword ptr [{a}]", "2:", a = in(reg) addr, v = inout(reg) v,),
        _ => guarded_asm!("mov {v}, qword ptr [{a}]", "2:", a = in(reg) addr, v = inout(reg) v,),
    };
    ok.then_some(v)
}

unsafe fn g_write(addr: u64, width: u8, v: u64) -> bool {
    match width {
        1 => guarded_asm!("mov byte ptr [{a}], {v:l}", "2:", a = in(reg) addr, v = in(reg) v,),
        2 => guarded_asm!("mov word ptr [{a}], {v:x}", "2:", a = in(reg) addr, v = in(reg) v,),
        4 => guarded_asm!("mov dword ptr [{a}], {v:e}", "2:", a = in(reg) addr, v = in(reg) v,),
        _ => guarded_asm!("mov qword ptr [{a}], {v}", "2:", a = in(reg) addr, v = in(reg) v,),
    }
}

/// `rep movs` with `width`-byte accesses (len a multiple of width).
unsafe fn g_movs(dst: u64, src: u64, len: u64, width: u8) -> bool {
    let n = len / width as u64;
    match width {
        8 => guarded_asm!("rep movsq", "2:", inout("rdi") dst => _, inout("rsi") src => _, inout("rcx") n => _,),
        4 => guarded_asm!("rep movsd", "2:", inout("rdi") dst => _, inout("rsi") src => _, inout("rcx") n => _,),
        2 => guarded_asm!("rep movsw", "2:", inout("rdi") dst => _, inout("rsi") src => _, inout("rcx") n => _,),
        _ => guarded_asm!("rep movsb", "2:", inout("rdi") dst => _, inout("rsi") src => _, inout("rcx") n => _,),
    }
}

unsafe fn g_stos(dst: u64, v: u64, len: u64, width: u8) -> bool {
    let n = len / width as u64;
    match width {
        8 => guarded_asm!("rep stosq", "2:", inout("rdi") dst => _, in("rax") v, inout("rcx") n => _,),
        4 => guarded_asm!("rep stosd", "2:", inout("rdi") dst => _, in("rax") v, inout("rcx") n => _,),
        2 => guarded_asm!("rep stosw", "2:", inout("rdi") dst => _, in("rax") v, inout("rcx") n => _,),
        _ => guarded_asm!("rep stosb", "2:", inout("rdi") dst => _, in("rax") v, inout("rcx") n => _,),
    }
}

unsafe fn g_rdmsr(msr: u32) -> Option<u64> {
    let (mut lo, mut hi) = (0u32, 0u32);
    let ok = guarded_asm!("rdmsr", "2:", in("ecx") msr, inout("eax") lo, inout("edx") hi,);
    ok.then_some((hi as u64) << 32 | lo as u64)
}

unsafe fn g_wrmsr(msr: u32, v: u64) -> bool {
    guarded_asm!("wrmsr", "2:", in("ecx") msr, in("eax") v as u32, in("edx") (v >> 32) as u32,)
}

fn canonical(addr: u64, len: u64) -> bool {
    let ok = |a: u64| a < 0x0000_8000_0000_0000 || a >= 0xffff_8000_0000_0000;
    len == 0 || (ok(addr) && addr.checked_add(len - 1).is_some_and(ok))
}

// ---------------------------------------------------------------- the machine under the console

struct Hw<'a> {
    chans: &'a mut Vec<Chan>,
    active: Option<usize>,
    xb: &'a mut XbState,
    fs: &'a mut FileSystem,
    allocs: &'a mut Vec<(u64, u64, usize)>,
}

fn efi_err(e: &uefi::Error<impl core::fmt::Debug>) -> u64 {
    e.status().0 as u64
}

fn fs_err(e: &uefi::fs::Error) -> u64 {
    match e {
        uefi::fs::Error::Io(io) => io.uefi_error.status().0 as u64,
        uefi::fs::Error::Path(_) => uefi::Status::INVALID_PARAMETER.0 as u64,
        _ => uefi::Status::ABORTED.0 as u64,
    }
}

fn efi_path(p: &str) -> Result<uefi::fs::PathBuf, u64> {
    let p: String = p.chars().map(|c| if c == '/' { '\\' } else { c }).collect();
    let p = if p.starts_with('\\') { p } else { alloc::format!("\\{}", p) };
    uefi::CString16::try_from(p.as_str()).map(uefi::fs::PathBuf::from).map_err(|_| uefi::Status::INVALID_PARAMETER.0 as u64)
}

fn pci_ecam() -> Option<(u64, u8, u8)> {
    acpi_find(b"MCFG").and_then(anathema_xboot::xhci::mcfg_segment0)
}

impl Machine for Hw<'_> {
    fn read(&mut self, addr: u64, width: u8) -> Option<u64> {
        if !canonical(addr, width as u64) {
            return None;
        }
        unsafe { guarded(|| g_read(addr, width)).flatten() }
    }
    fn write(&mut self, addr: u64, width: u8, v: u64) -> bool {
        canonical(addr, width as u64) && unsafe { guarded(|| g_write(addr, width, v)).unwrap_or(false) }
    }
    fn copy_in(&mut self, addr: u64, out: &mut [u8]) -> bool {
        let p = out.as_mut_ptr() as u64;
        canonical(addr, out.len() as u64) && unsafe { guarded(|| g_movs(p, addr, out.len() as u64, 1)).unwrap_or(false) }
    }
    fn copy_out(&mut self, addr: u64, data: &[u8]) -> bool {
        let p = data.as_ptr() as u64;
        canonical(addr, data.len() as u64) && unsafe { guarded(|| g_movs(addr, p, data.len() as u64, 1)).unwrap_or(false) }
    }
    fn memcpy(&mut self, dst: u64, src: u64, len: u64, width: u8) -> bool {
        canonical(dst, len) && canonical(src, len) && unsafe { guarded(|| g_movs(dst, src, len, width)).unwrap_or(false) }
    }
    fn memset(&mut self, dst: u64, v: u64, len: u64, width: u8) -> bool {
        canonical(dst, len) && unsafe { guarded(|| g_stos(dst, v, len, width)).unwrap_or(false) }
    }
    fn port_in(&mut self, port: u16, width: u8) -> u32 {
        unsafe {
            match width {
                1 => inb(port) as u32,
                2 => {
                    let v: u16;
                    asm!("in ax, dx", out("ax") v, in("dx") port, options(nomem, nostack));
                    v as u32
                }
                _ => {
                    let v: u32;
                    asm!("in eax, dx", out("eax") v, in("dx") port, options(nomem, nostack));
                    v
                }
            }
        }
    }
    fn port_out(&mut self, port: u16, width: u8, v: u32) {
        unsafe {
            match width {
                1 => outb(port, v as u8),
                2 => asm!("out dx, ax", in("dx") port, in("ax") v as u16, options(nomem, nostack)),
                _ => asm!("out dx, eax", in("dx") port, in("eax") v, options(nomem, nostack)),
            }
        }
    }
    fn rdmsr(&mut self, msr: u32) -> Option<u64> {
        unsafe { guarded(|| g_rdmsr(msr)).flatten() }
    }
    fn wrmsr(&mut self, msr: u32, v: u64) -> bool {
        unsafe { guarded(|| g_wrmsr(msr, v)).unwrap_or(false) }
    }
    fn cpuid(&mut self, leaf: u32, sub: u32) -> [u32; 4] {
        let r = core::arch::x86_64::__cpuid_count(leaf, sub);
        [r.eax, r.ebx, r.ecx, r.edx]
    }
    fn pci_read(&mut self, sbdf: u32, off: u16, width: u8) -> Option<u32> {
        let (bus, dev, func) = (sbdf >> 8 & 0xff, sbdf >> 3 & 0x1f, sbdf & 7);
        if sbdf >> 16 != 0 {
            return None;
        }
        match pci_ecam() {
            Some((ecam, first, last)) if (first as u32..=last as u32).contains(&bus) => {
                let a = ecam + ((bus - first as u32) << 20 | dev << 15 | func << 12) as u64 + off as u64;
                self.read(a, width).map(|v| v as u32)
            }
            _ if off < 256 => {
                let addr = 0x8000_0000u32 | bus << 16 | dev << 11 | func << 8 | (off as u32 & 0xfc);
                self.port_out(0xcf8, 4, addr);
                let v = self.port_in(0xcfc, 4) >> (8 * (off & 3));
                Some(if width == 4 { v } else { v & ((1 << (8 * width)) - 1) })
            }
            _ => None,
        }
    }
    fn pci_write(&mut self, sbdf: u32, off: u16, width: u8, v: u32) -> bool {
        let (bus, dev, func) = (sbdf >> 8 & 0xff, sbdf >> 3 & 0x1f, sbdf & 7);
        if sbdf >> 16 != 0 {
            return false;
        }
        match pci_ecam() {
            Some((ecam, first, last)) if (first as u32..=last as u32).contains(&bus) => {
                let a = ecam + ((bus - first as u32) << 20 | dev << 15 | func << 12) as u64 + off as u64;
                self.write(a, width, v as u64)
            }
            _ if off < 256 => {
                let addr = 0x8000_0000u32 | bus << 16 | dev << 11 | func << 8 | (off as u32 & 0xfc);
                self.port_out(0xcf8, 4, addr);
                self.port_out(0xcfc + (off & 3), width, v);
                true
            }
            _ => false,
        }
    }
    fn acpi_tables(&mut self) -> Vec<cmd::AcpiEntry> {
        let mut v = Vec::new();
        let entry = |t: &[u8]| cmd::AcpiEntry { sig: t[..4].try_into().unwrap(), addr: t.as_ptr() as u64, len: t.len() as u32 };
        if let Some(rsdp) = unsafe { acpi_rsdp() } {
            let len = unsafe { core::ptr::read_unaligned((rsdp + 20) as *const u32) };
            v.push(cmd::AcpiEntry { sig: *b"RSD ", addr: rsdp, len: len.min(64) });
            let xsdt = unsafe { super::acpi_table(core::ptr::read_unaligned((rsdp + 24) as *const u64)) };
            v.push(entry(xsdt));
        }
        for t in acpi_xsdt_tables() {
            v.push(entry(t));
            if &t[..4] == b"FACP" {
                let x = t.get(140..148).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap()));
                let d = if x != 0 { x } else { t.get(40..44).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as u64) };
                if d != 0 {
                    v.push(entry(unsafe { super::acpi_table(d) }));
                }
                let fx = t.get(132..140).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap()));
                let f = if fx != 0 { fx } else { t.get(36..40).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as u64) };
                if f != 0 {
                    v.push(entry(unsafe { super::acpi_table(f) }));
                }
            }
        }
        v
    }
    fn memory_map(&mut self) -> Vec<cmd::MemDesc> {
        let Ok(mm) = boot::memory_map(MemoryType::LOADER_DATA) else { return Vec::new() };
        mm.entries()
            .map(|e| cmd::MemDesc { ty: e.ty.0, phys: e.phys_start, virt: e.virt_start, pages: e.page_count, attr: e.att.bits() })
            .collect()
    }
    fn var_read(&mut self, guid: &[u8; 16], name: &str) -> Result<(u32, Vec<u8>), u64> {
        let n = uefi::CString16::try_from(name).map_err(|_| uefi::Status::INVALID_PARAMETER.0 as u64)?;
        let vendor = uefi::runtime::VariableVendor(uefi::Guid::from_bytes(*guid));
        let mut buf = alloc::vec![0u8; 64 << 10];
        match uefi::runtime::get_variable(&n, &vendor, &mut buf) {
            Ok((d, attr)) => Ok((attr.bits(), d.to_vec())),
            Err(e) => Err(e.status().0 as u64),
        }
    }
    fn var_list(&mut self) -> Vec<([u8; 16], String)> {
        uefi::runtime::variable_keys().flatten().map(|k| (k.vendor.0.to_bytes(), alloc::format!("{}", k.name))).collect()
    }
    fn var_write(&mut self, guid: &[u8; 16], name: &str, attrs: u32, data: &[u8]) -> Result<(), u64> {
        let n = uefi::CString16::try_from(name).map_err(|_| uefi::Status::INVALID_PARAMETER.0 as u64)?;
        let vendor = uefi::runtime::VariableVendor(uefi::Guid::from_bytes(*guid));
        let attrs = uefi::runtime::VariableAttributes::from_bits_truncate(attrs);
        uefi::runtime::set_variable(&n, &vendor, attrs, data).map_err(|e| efi_err(&e))
    }
    fn file_list(&mut self, path: &str) -> Result<Vec<cmd::DirEntry>, u64> {
        let p = efi_path(path)?;
        let it = self.fs.read_dir(&p).map_err(|e| fs_err(&e))?;
        Ok(it
            .flatten()
            .map(|i| cmd::DirEntry { dir: i.is_directory(), size: i.file_size(), name: alloc::format!("{}", i.file_name()) })
            .collect())
    }
    fn file_read(&mut self, path: &str) -> Result<Vec<u8>, u64> {
        self.fs.read(efi_path(path)?).map_err(|e| fs_err(&e))
    }
    fn file_write(&mut self, path: &str, data: &[u8]) -> Result<(), u64> {
        self.fs.write(efi_path(path)?, data).map_err(|e| fs_err(&e))
    }
    fn file_delete(&mut self, path: &str) -> Result<(), u64> {
        self.fs.remove_file(efi_path(path)?).map_err(|e| fs_err(&e))
    }
    fn alloc(&mut self, size: u64, align: u64) -> Option<u64> {
        let extra = if align > 4096 { align } else { 0 };
        let pages = ((size + extra + 4095) / 4096) as usize;
        let p = boot::allocate_pages(boot::AllocateType::AnyPages, MemoryType::LOADER_DATA, pages).ok()?;
        let base = p.as_ptr() as u64;
        let at = (base + align - 1) & !(align - 1);
        unsafe { core::ptr::write_bytes(base as *mut u8, 0, pages * 4096) };
        self.allocs.push((at, base, pages));
        Some(at)
    }
    fn free(&mut self, addr: u64) -> bool {
        let Some(i) = self.allocs.iter().position(|a| a.0 == addr) else { return false };
        let (_, base, pages) = self.allocs.remove(i);
        unsafe { boot::free_pages(core::ptr::NonNull::new(base as *mut u8).unwrap(), pages).is_ok() }
    }
    fn udelay(&mut self, us: u64) {
        boot::stall(core::time::Duration::from_micros(us));
    }
    fn call(&mut self, f: u64, a: [u64; 5]) -> u64 {
        let f: extern "efiapi" fn(u64, u64, u64, u64, u64) -> u64 = unsafe { core::mem::transmute(f as usize) };
        f(a[0], a[1], a[2], a[3], a[4])
    }
    fn image_base(&mut self) -> u64 {
        use uefi::proto::loaded_image::LoadedImage;
        boot::open_protocol_exclusive::<LoadedImage>(boot::image_handle()).map_or(0, |li| li.info().0 as u64)
    }
    fn take_faults(&mut self) -> u64 {
        let now = FAULTS.load(SeqCst);
        now - FAULTS_TAKEN.swap(now, SeqCst)
    }
    fn iodev_can_read(&mut self, id: u64) -> Option<u64> {
        let c = self.chans.iter_mut().find(|c| c.id == id)?;
        c.poll();
        Some(c.rx.len() as u64)
    }
    fn iodev_can_write(&mut self, id: u64) -> Option<bool> {
        self.chans.iter().find(|c| c.id == id).map(|c| !c.dead)
    }
    fn iodev_read(&mut self, id: u64, buf: &mut [u8]) -> Option<usize> {
        let c = self.chans.iter_mut().find(|c| c.id == id)?;
        c.poll();
        let n = buf.len().min(c.rx.len());
        for b in buf.iter_mut().take(n) {
            *b = c.rx.pop_front().unwrap();
        }
        Some(n)
    }
    fn iodev_write(&mut self, id: u64, data: &[u8]) -> Option<usize> {
        let c = self.chans.iter_mut().find(|c| c.id == id)?;
        c.send(data);
        Some(data.len())
    }
    fn iodev_set_usage(&mut self, id: u64, usage: u64) -> bool {
        match self.chans.iter_mut().find(|c| c.id == id) {
            Some(c) => {
                c.usage = usage & 3;
                true
            }
            None => false,
        }
    }
    fn iodev_whoami(&mut self) -> u64 {
        self.active.map_or(u64::MAX, |i| self.chans[i].id)
    }
    fn channels(&mut self) -> String {
        let mut s = String::new();
        for (i, c) in self.chans.iter().enumerate() {
            if Some(i) == self.active {
                s.push_str("* ");
            } else {
                s.push_str("  ");
            }
            s.push_str(&c.describe());
        }
        s
    }
    fn xb(&mut self) -> &mut XbState {
        self.xb
    }
    fn tco_probe(&mut self) -> String {
        anathema_xboot::tco::probe(&mut LpcHw)
    }
    fn tco_now(&mut self, secs: Option<u32>) -> Result<String, String> {
        let mut log = String::new();
        let ok = match secs {
            Some(s) => anathema_xboot::tco::arm(&mut LpcHw, s, &mut |l| {
                log.push_str(l);
                log.push('\n');
            }),
            None => anathema_xboot::tco::disarm(&mut LpcHw, &mut |l| {
                log.push_str(l);
                log.push('\n');
            }),
        };
        if ok { Ok(log) } else { Err(log) }
    }
}

// ---------------------------------------------------------------- the stops

const MEM_MAX: u64 = 256 << 20;

/// What a session does with one byte of the console channel. Returns Some when the session ends.
fn session(c: &mut Con, fs: &mut FileSystem, first: Option<Vec<u8>>) -> Flow {
    let Some(ai) = c.active else { return Flow::Detached };
    let mut pending: VecDeque<u8> = first.map(VecDeque::from).unwrap_or_default();
    let mut last_rx = rdtsc();
    loop {
        if c.chans[ai].dead {
            // the operator's adapter went away: wait for a wake on any channel again
            c.active = None;
            match wait_wake(c, None) {
                Some((i, bytes)) => {
                    return {
                        c.active = Some(i);
                        session(c, fs, Some(bytes))
                    };
                }
                None => return Flow::Boot,
            }
        }
        if pending.is_empty() {
            c.chans[ai].poll();
            pending.extend(c.chans[ai].rx.drain(..));
            if pending.is_empty() {
                if c.chans[ai].framer.collecting() && rdtsc() - last_rx > c.tsc_hz / 2 {
                    c.chans[ai].framer.reset();
                }
                if rdtsc() - c.last_scan > c.tsc_hz && c.cfg.usb {
                    let mut notes = Vec::new();
                    scan_usb(c, &mut notes);
                    for n in notes {
                        send_log_line(c, &n);
                    }
                }
                continue;
            }
            last_rx = rdtsc();
        }
        let b = pending.pop_front().unwrap();
        let fed = c.chans[ai].framer.feed(b);
        let after = match fed {
            Fed::Started => {
                c.mode = Mode::Proxy;
                c.line.clear();
                None
            }
            Fed::Packet(req) => {
                // the rest of what arrived may belong to a memory write's data
                c.chans[ai].rx.extend(pending.drain(..));
                Some(packet(c, fs, ai, &req))
            }
            Fed::BadChecksum(kind) => {
                let r = Reply::new(kind, proto::ST_CSUMERR).encode();
                c.chans[ai].send(&r);
                None
            }
            Fed::Nothing if c.chans[ai].framer.collecting() => None,
            Fed::Nothing => {
                let prev_ff = core::mem::replace(&mut c.chans[ai].prev_ff, b == 0xff);
                if c.mode == Mode::Proxy {
                    if b == b'\r' {
                        c.mode = Mode::Human;
                        c.chans[ai].send_text("\nxconsole: typed mode (help lists the commands)\n");
                        c.chans[ai].send_text(human::PROMPT);
                    }
                    None
                } else if prev_ff && b == 0x55 {
                    None // the second byte of a packet's magic: no echo
                } else {
                    match c.line.feed(b) {
                        Key::Nothing => None,
                        Key::Echo(e) => {
                            if c.chans[ai].id == 2 {
                                screen_write(&String::from_utf8_lossy(&e));
                            } else {
                                c.chans[ai].send(&e);
                            }
                            None
                        }
                        Key::Line(l) => {
                            c.chans[ai].send_text("\n");
                            let a = typed(c, fs, ai, &l);
                            Some(a)
                        }
                    }
                }
            }
        };
        if let Some(a) = after {
            match act(c, fs, ai, a) {
                Some(f) => return f,
                None => {
                    if c.mode == Mode::Human && !matches!(fed, Fed::Packet(_)) {
                        c.chans[ai].send_text(human::PROMPT);
                    }
                }
            }
        }
        // a packet's handling may have read more bytes than it used; give them back to the loop
        pending.extend(c.chans[ai].rx.drain(..));
    }
}

fn send_log_line(c: &mut Con, s: &str) {
    let line = alloc::format!("{}\n", s);
    screen_write(&line);
    c.xb.push_log(line.as_bytes());
    for ch in c.chans.iter_mut() {
        if ch.usage & 1 != 0 && !matches!(ch.port, Port::Screen) {
            ch.send_text(&line);
        }
    }
}

fn typed(c: &mut Con, fs: &mut FileSystem, ai: usize, line: &str) -> After {
    let mut out = String::new();
    let a = {
        let Con { chans, active, xb, disp, allocs, .. } = c;
        let mut hw = Hw { chans, active: *active, xb, fs, allocs };
        human::run_line(disp, &mut hw, line, &mut |s| out.push_str(s))
    };
    c.chans[ai].send_text(&out);
    a
}

/// Reads `n` bytes from the console channel, giving up after two quiet seconds.
fn read_exact(c: &mut Con, ai: usize, n: usize) -> Option<Vec<u8>> {
    let mut v = Vec::with_capacity(n);
    let mut last = rdtsc();
    while v.len() < n {
        if c.chans[ai].rx.is_empty() {
            c.chans[ai].poll();
            if c.chans[ai].rx.is_empty() {
                if rdtsc() - last > 2 * c.tsc_hz || c.chans[ai].dead {
                    return None;
                }
                continue;
            }
            last = rdtsc();
        }
        let take = (n - v.len()).min(c.chans[ai].rx.len());
        v.extend(c.chans[ai].rx.drain(..take));
    }
    Some(v)
}

fn packet(c: &mut Con, fs: &mut FileSystem, ai: usize, req: &Request) -> After {
    match req.kind {
        proto::REQ_NOP => {
            // data checksums can only be turned off on links that cannot lose bytes; these are all serial lines
            c.chans[ai].send(&Reply::features(0).encode());
            After::Stay
        }
        proto::REQ_PROXY => {
            let o = {
                let Con { chans, active, xb, disp, allocs, .. } = c;
                let mut hw = Hw { chans, active: *active, xb, fs, allocs };
                disp.run(&mut hw, req.opcode(), req.args())
            };
            let reply = Reply::proxy(req.opcode(), o.status, o.retval).encode();
            if let After::SetBaud { baud, count, pattern } = o.after {
                // m1n1: the new rate first, then the pattern, then the reply
                if c.chans[ai].set_baud(baud) {
                    for _ in 0..count {
                        c.chans[ai].send(&pattern.to_le_bytes());
                    }
                }
                c.chans[ai].send(&reply);
                return After::Stay;
            }
            c.chans[ai].send(&reply);
            o.after
        }
        proto::REQ_MEMREAD => {
            let (addr, size) = (req.addr(), req.size());
            if size == 0 {
                c.chans[ai].send(&Reply::mem(req.kind, proto::ST_OK, 0).encode());
                return After::Stay;
            }
            if size > MEM_MAX {
                c.chans[ai].send(&Reply::mem(req.kind, proto::ST_XFRERR, 0).encode());
                return After::Stay;
            }
            let mut buf = alloc::vec![0u8; size as usize];
            let ok = {
                let Con { chans, active, xb, allocs, .. } = c;
                let mut hw = Hw { chans, active: *active, xb, fs, allocs };
                hw.copy_in(addr, &mut buf)
            };
            if !ok {
                c.chans[ai].send(&Reply::mem(req.kind, proto::ST_XFRERR, 0).encode());
                return After::Stay;
            }
            let mut out = Reply::mem(req.kind, proto::ST_OK, proto::checksum(&buf)).encode().to_vec();
            out.extend_from_slice(&buf);
            c.chans[ai].send(&out);
            After::Stay
        }
        proto::REQ_MEMWRITE => {
            let (addr, size) = (req.addr(), req.size());
            if size > MEM_MAX {
                c.chans[ai].send(&Reply::mem(req.kind, proto::ST_INVAL, 0).encode());
                return After::Stay;
            }
            // the data comes whatever the answer; take it all before answering
            let Some(data) = read_exact(c, ai, size as usize) else {
                c.chans[ai].send(&Reply::mem(req.kind, proto::ST_XFRERR, 0).encode());
                return After::Stay;
            };
            let sum = proto::checksum(&data);
            let st = if sum != req.dchecksum() {
                proto::ST_XFRERR
            } else if !c.disp.may_write(addr, size) {
                proto::ST_INVAL
            } else {
                let Con { chans, active, xb, allocs, .. } = c;
                let mut hw = Hw { chans, active: *active, xb, fs, allocs };
                if hw.copy_out(addr, &data) { proto::ST_OK } else { proto::ST_XFRERR }
            };
            c.chans[ai].send(&Reply::mem(req.kind, st, sum).encode());
            After::Stay
        }
        _ => {
            c.chans[ai].send(&Reply::new(req.kind, proto::ST_BADCMD).encode());
            After::Stay
        }
    }
}

/// What a command asked for after its answer went out. Some ends the session.
fn act(c: &mut Con, fs: &mut FileSystem, ai: usize, a: After) -> Option<Flow> {
    match a {
        After::Stay => None,
        After::Continue => Some(Flow::Next),
        After::Boot => Some(Flow::Boot),
        After::Reboot => {
            c.chans[ai].send_text("xconsole: restarting\n");
            boot::stall(core::time::Duration::from_micros(100_000));
            uefi::runtime::reset(uefi::runtime::ResetType::COLD, uefi::Status::SUCCESS, None);
            #[allow(unreachable_code)]
            Some(Flow::Boot)
        }
        After::SetBaud { baud, .. } => {
            c.chans[ai].set_baud(baud);
            None
        }
        After::LoadImage { addr, len } => {
            let mut data = alloc::vec![0u8; len as usize];
            let ok = {
                let Con { chans, active, xb, allocs, .. } = c;
                let mut hw = Hw { chans, active: *active, xb, fs, allocs };
                hw.copy_in(addr, &mut data)
            };
            if !ok {
                c.chans[ai].send_text("xconsole: image not readable\n");
                return None;
            }
            let msg = start_image(&data);
            send_log_line(c, &msg);
            None
        }
    }
}

/// Loads an EFI image from memory and starts it on the loader's own boot volume, so a new loader build can run
/// without rewriting the stick. Returns only when the image returns.
fn start_image(data: &[u8]) -> String {
    use uefi::proto::loaded_image::LoadedImage;
    let me = boot::image_handle();
    let (dev, path) = match boot::open_protocol_exclusive::<LoadedImage>(me) {
        Ok(li) => (li.device(), li.file_path().map(|p| p as *const _ as *const u8)),
        Err(_) => (None, None),
    };
    let h = match boot::load_image(me, boot::LoadImageSource::FromBuffer { buffer: data, file_path: None }) {
        Ok(h) => h,
        Err(e) => return alloc::format!("xconsole: LoadImage failed: {:?}", e.status()),
    };
    // a buffer has no device: give it ours, so it finds \anathema on the same volume
    if let Ok(mut li) = boot::open_protocol_exclusive::<LoadedImage>(h) {
        #[repr(C)]
        struct Raw {
            revision: u32,
            parent: *mut u8,
            system_table: *mut u8,
            device: *mut u8,
            file_path: *const u8,
        }
        let raw = &mut *li as *mut LoadedImage as *mut Raw;
        unsafe {
            if let Some(d) = dev {
                (*raw).device = d.as_ptr() as *mut u8;
            }
            if let Some(p) = path {
                (*raw).file_path = p;
            }
        }
    }
    com1("xconsole: starting the uploaded image\n");
    // the new loader brings its own console up; ours is quiet until it returns
    ON.store(false, SeqCst);
    let r = boot::start_image(h);
    ON.store(true, SeqCst);
    alloc::format!("xconsole: the uploaded image returned: {:?}", r.map_err(|e| e.status()))
}

/// Polls every channel until one gets the wake key (Enter) or a protocol packet. `secs` None: no time limit.
fn wait_wake(c: &mut Con, secs: Option<u32>) -> Option<(usize, Vec<u8>)> {
    let t0 = rdtsc();
    let mut last_tick = 0;
    loop {
        if let Some(s) = secs {
            let el = (rdtsc() - t0) / c.tsc_hz.max(1);
            if el >= s as u64 {
                return None;
            }
            if el != last_tick {
                last_tick = el;
            }
        }
        if c.cfg.usb && rdtsc() - c.last_scan > c.tsc_hz / 2 {
            let mut notes = Vec::new();
            scan_usb(c, &mut notes);
            for n in notes {
                send_log_line(c, &n);
            }
        }
        for i in 0..c.chans.len() {
            if c.chans[i].dead || c.chans[i].usage & 2 == 0 {
                continue;
            }
            c.chans[i].poll();
            while let Some(b) = c.chans[i].rx.pop_front() {
                match c.chans[i].framer.feed(b) {
                    Fed::Started => {
                        // hand the magic back so the session's framer sees the whole packet
                        let mut first = alloc::vec![0xff, 0x55, 0xaa, b];
                        c.chans[i].framer.reset();
                        first.extend(c.chans[i].rx.drain(..));
                        c.mode = Mode::Proxy;
                        return Some((i, first));
                    }
                    _ if b == b'\r' || b == b'\n' => {
                        c.chans[i].framer.reset();
                        c.mode = Mode::Human;
                        c.chans[i].rx.clear();
                        return Some((i, Vec::new()));
                    }
                    _ => {}
                }
            }
        }
    }
}

fn banner(c: &mut Con, ai: usize) {
    let s = alloc::format!(
        "\nanathema-xboot console on {} at the {} stop (write {}). help lists the commands; cont goes on, boot boots.\n",
        c.chans[ai].name,
        c.xb.stage_name(),
        if c.disp.write_ok { "allowed" } else { "not allowed" }
    );
    c.chans[ai].send_text(&s);
    c.chans[ai].send_text(human::PROMPT);
}

/// A stop. `update` brings the shared state up to date first. Returns what the operator chose.
pub fn stop(stage: Stage, fs: &mut FileSystem, update: impl FnOnce(&mut XbState)) -> Flow {
    let Some(mut c) = take() else { return Flow::Detached };
    c.xb.stage = stage;
    update(&mut c.xb);
    let flow = match (stage, c.flow) {
        (Stage::Start, _) => {
            let secs = c.cfg.wait_s;
            let note = alloc::format!(
                "xconsole: waiting {} s for Enter or a proxy packet on: {}",
                secs,
                c.chans.iter().filter(|ch| !ch.dead).map(|ch| ch.name.as_str()).collect::<Vec<_>>().join(", ")
            );
            send_log_line(&mut c, &note);
            match wait_wake(&mut c, Some(secs)) {
                Some((i, first)) => {
                    c.active = Some(i);
                    let name = c.chans[i].name.clone();
                    send_log_line(&mut c, &alloc::format!("xconsole: attached on {}", name));
                    if c.mode == Mode::Human {
                        banner(&mut c, i);
                    }
                    session(&mut c, fs, Some(first))
                }
                None => {
                    send_log_line(&mut c, "xconsole: nobody attached, booting");
                    Flow::Detached
                }
            }
        }
        (Stage::Ready, Flow::Next) => {
            let i = c.active.unwrap_or(0);
            if c.mode == Mode::Human {
                banner(&mut c, i);
            } else {
                // a proxy client waiting with wait_boot sees the loader stop here
                let r = Reply::boot(proto::START_BOOT, Stage::Ready as u32, 0).encode();
                c.chans[i].send(&r);
            }
            session(&mut c, fs, None)
        }
        (_, f) => f,
    };
    c.flow = flow;
    if matches!(flow, Flow::Next | Flow::Boot) {
        let s = if flow == Flow::Next { "xconsole: going on to the next stop" } else { "xconsole: booting" };
        send_log_line(&mut c, s);
    }
    put(c);
    flow
}

/// Reads the shared state without a stop.
pub fn with_state<R>(f: impl FnOnce(&mut XbState) -> R) -> Option<R> {
    con().map(|c| f(&mut c.xb))
}

/// The last words before boot services end: after this only COM1 works (the loader's own lines).
pub fn finish() {
    if !enabled() {
        return;
    }
    log("xconsole: boot services end now; the console closes\n");
    ON.store(false, SeqCst);
}

/// The operator asked to stop again before boot services end.
pub fn stops_at_ready() -> bool {
    con().is_some_and(|c| c.flow == Flow::Next)
}
