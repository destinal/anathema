// The UEFI half of the remote console (see src/console/ for the protocol and commands): the channels (the screen,
// COM1, USB serial adapters through EFI_USB_IO_PROTOCOL), guarded hardware access and the safe points where the loader
// stops for an operator. The console listens all the time (unless \anathema\xconsole says `off`), never waits and
// never stops a boot unless the wake sequence arrives; USB adapters get nothing at all until they woke the loader.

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
use anathema_xboot::console::wake::{self, Matcher};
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
/// COM1 woke the loader: the firmware's terminal is gone from it, so the console sends it the whole log.
static COM1_LOG: AtomicBool = AtomicBool::new(false);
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

/// The console listens (no `off` in \anathema\xconsole).
pub fn enabled() -> bool {
    ON.load(SeqCst)
}

/// fail_screen=1: the loader acts as if the firmware's screen console failed every write.
pub fn screen_failed() -> bool {
    FAIL_SCREEN.load(SeqCst)
}

/// The console sends COM1 the whole log (COM1 woke it), so the loader's own COM1 lines would come twice.
pub fn com1_has_log() -> bool {
    COM1_LOG.load(SeqCst)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Human,
    Proxy,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flow {
    /// Nobody woke the loader (or the session ended with `boot`): no more stops.
    Detached,
    /// The operator said `cont`: stop again at the next safe point.
    Next,
    /// The operator said `boot`: no more stops.
    Boot,
}

struct Con {
    cfg: Config,
    chans: Vec<Chan>,
    /// The channel that woke the loader, waiting for the next safe point or in a session.
    active: Option<usize>,
    mode: Mode,
    flow: Flow,
    disp: Dispatcher,
    xb: XbState,
    line: LineEdit,
    tsc_hz: u64,
    last_scan: u64,
    last_usb_poll: u64,
    allocs: Vec<(u64, u64, usize)>, // (handed out, page base, pages)
    usb_seen: Vec<Handle>,
    /// The firmware runs a terminal on COM1: what arrives there mostly comes in as key presses.
    fw_com1_term: bool,
    audit_flushed: usize,
}

// ---------------------------------------------------------------- channels

enum Port {
    Com1,
    Screen,
    Usb(UsbPort),
    /// a 16550 on a PCI/PCIe card (I/O BAR): the lab hypervisor's link; like a USB adapter it stays silent
    /// until our client wakes the loader on it
    #[cfg(feature = "hv")]
    PciUart(u16),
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
    /// Our client woke the loader on this channel: it may now be written to (USB adapters never before).
    awake: bool,
    matcher: Matcher,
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
    uart_set_baud(COM1, baud);
}

fn uart_set_baud(base: u16, baud: u32) {
    let div = (115_200 / baud.max(1)).clamp(1, 0xffff) as u16;
    outb(base + 1, 0);
    outb(base + 3, 0x80);
    outb(base, div as u8);
    outb(base + 1, (div >> 8) as u8);
    outb(base + 3, 0x03);
    outb(base + 2, 0xc7);
    outb(base + 4, 0x03);
}

/// The first PCI serial card with a 16550-class interface on an I/O BAR (WCH CH38x: its first port is 0xc0 in).
#[cfg(feature = "hv")]
fn pci_uart() -> Option<(u16, String)> {
    let rd = |bus: u32, dev: u32, func: u32, off: u32| {
        outl_cf8(0x8000_0000 | bus << 16 | dev << 11 | func << 8 | off);
        inl_cfc()
    };
    for bus in 0..256u32 {
        for dev in 0..32u32 {
            for func in 0..8u32 {
                let id = rd(bus, dev, func, 0);
                if id & 0xffff == 0xffff || id == 0 {
                    if func == 0 {
                        break;
                    }
                    continue;
                }
                let class = rd(bus, dev, func, 8) >> 8;
                let bar0 = rd(bus, dev, func, 0x10);
                if class >> 8 == 0x0700 && class & 0xff <= 0x06 && bar0 & 1 != 0 {
                    let off = if id & 0xffff == 0x1c00 { 0xc0 } else { 0 };
                    let base = ((bar0 & !3) + off) as u16;
                    let freed = release_firmware_pci(bus as usize, dev as usize, func as usize);
                    // the firmware's PCI driver turns decoding off when its serial driver lets go: I/O space back on
                    let cmd = rd(bus, dev, func, 4);
                    outl_cf8(0x8000_0000 | bus << 16 | dev << 11 | func << 8 | 4);
                    outl_cfc((cmd & 0xffff) | 1);
                    return Some((
                        base,
                        alloc::format!(
                            "pci-uart {:02x}:{:02x}.{} at {:#x}{}",
                            bus,
                            dev,
                            func,
                            base,
                            if freed { " (taken from the firmware's serial driver)" } else { "" }
                        ),
                    ));
                }
            }
        }
    }
    None
}

/// The debug card is ours alone: a firmware terminal on it (OVMF runs one on every serial device) would read what
/// our client sends. Disconnects the firmware's drivers from that PCI function.
#[cfg(feature = "hv")]
fn release_firmware_pci(bus: usize, dev: usize, func: usize) -> bool {
    let Ok(handles) = boot::find_handles::<super::PciIoLocation>() else { return false };
    for h in handles {
        let params = boot::OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None };
        let Ok(mut p) = (unsafe { boot::open_protocol::<super::PciIoLocation>(params, boot::OpenProtocolAttributes::GetProtocol) }) else {
            continue;
        };
        let me: *mut super::PciIoLocation = &mut *p;
        let (mut seg, mut b, mut d, mut f) = (0usize, 0usize, 0usize, 0usize);
        let st = unsafe { ((*me).get_location)(me, &mut seg, &mut b, &mut d, &mut f) };
        drop(p);
        if st.is_success() && seg == 0 && (b, d, f) == (bus, dev, func) {
            return boot::disconnect_controller(h, None, None).is_ok();
        }
    }
    false
}

#[cfg(feature = "hv")]
fn outl_cf8(v: u32) {
    unsafe { asm!("out dx, eax", in("dx") 0xcf8u16, in("eax") v, options(nomem, nostack)) };
}

#[cfg(feature = "hv")]
fn outl_cfc(v: u32) {
    unsafe { asm!("out dx, eax", in("dx") 0xcfcu16, in("eax") v, options(nomem, nostack)) };
}

#[cfg(feature = "hv")]
fn inl_cfc() -> u32 {
    let v: u32;
    unsafe { asm!("in eax, dx", out("eax") v, in("dx") 0xcfcu16, options(nomem, nostack)) };
    v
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
        Chan {
            id,
            name,
            port,
            usage: 3,
            framer: Framer::new(),
            rx: VecDeque::new(),
            dead: false,
            errors: 0,
            prev_ff: false,
            baud,
            awake: false,
            matcher: Matcher::default(),
        }
    }

    /// Whatever arrived, into `rx`. Never waits longer than a few milliseconds.
    fn poll(&mut self) {
        if self.dead {
            return;
        }
        match &mut self.port {
            #[cfg(feature = "hv")]
            Port::PciUart(base) => {
                let base = *base;
                for _ in 0..64 {
                    let lsr = inb(base + 5);
                    if lsr == 0xff || lsr & 1 == 0 {
                        break;
                    }
                    let b = inb(base);
                    if lsr & 0x1c == 0 {
                        self.rx.push_back(b);
                    }
                }
            }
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
            #[cfg(feature = "hv")]
            Port::PciUart(base) => {
                let base = *base;
                for &b in data {
                    let mut tries = 0u32;
                    while inb(base + 5) & 0x20 == 0 {
                        tries += 1;
                        if tries > 200_000 {
                            self.dead = true;
                            return;
                        }
                    }
                    outb(base, b);
                }
            }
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
            #[cfg(feature = "hv")]
            Port::PciUart(base) => {
                uart_set_baud(*base, baud);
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

/// Text the loader printed: into the log, out to the channels a client woke, and a look at the input.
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
        if gets_log(ch) {
            ch.send_text(s);
        }
    }
    listen(c, false);
}

/// A channel a client woke gets the log; COM1 only once the firmware's terminal is off it (until then the terminal
/// copies the screen there itself).
fn gets_log(ch: &Chan) -> bool {
    ch.awake
        && ch.usage & 1 != 0
        && match ch.port {
            Port::Screen => false,
            Port::Com1 => COM1_LOG.load(SeqCst),
            Port::Usb(_) => true,
            #[cfg(feature = "hv")]
            Port::PciUart(_) => true,
        }
}

/// One look at every channel for the wake sequence, without waiting. USB adapters at most every 20 ms (a quiet
/// adapter costs a short bulk-in timeout). `com1_raised`: COM1 is read with the firmware's timers held off, so its
/// terminal does not take the bytes first.
fn listen(c: &mut Con, com1_raised: bool) {
    if c.active.is_some() {
        return;
    }
    let now = rdtsc();
    let usb_due = now - c.last_usb_poll > c.tsc_hz / 50;
    if usb_due {
        c.last_usb_poll = now;
        if c.cfg.usb && now - c.last_scan > c.tsc_hz {
            let mut notes = Vec::new();
            scan_usb(c, &mut notes);
            for n in notes {
                c.xb.push_log(n.as_bytes());
                c.xb.push_log(b"\n");
                screen_write(&n);
                screen_write("\n");
            }
        }
    }
    let com1 = c.chans.iter().position(|ch| matches!(ch.port, Port::Com1));
    for i in 0..c.chans.len() {
        let ch = &mut c.chans[i];
        if ch.dead || ch.usage & 2 == 0 {
            continue;
        }
        match ch.port {
            Port::Usb(_) if !usb_due => continue,
            Port::Com1 if com1_raised => {
                let _tpl = unsafe { boot::raise_tpl(boot::Tpl::NOTIFY) };
                let t0 = rdtsc();
                while rdtsc() - t0 < c.tsc_hz / 200 {
                    ch.poll();
                }
            }
            // the firmware may run a terminal on the card too (OVMF does): hold its timers off the same way
            #[cfg(feature = "hv")]
            Port::PciUart(_) if com1_raised => {
                let _tpl = unsafe { boot::raise_tpl(boot::Tpl::NOTIFY) };
                let t0 = rdtsc();
                while rdtsc() - t0 < c.tsc_hz / 200 {
                    ch.poll();
                }
            }
            _ => ch.poll(),
        }
        let bytes: Vec<u8> = c.chans[i].rx.drain(..).collect();
        // key presses from the firmware's COM1 terminal belong to COM1's matcher
        let target = if matches!(c.chans[i].port, Port::Screen) && c.fw_com1_term { com1.unwrap_or(i) } else { i };
        if c.chans[target].matcher.feed_all(&bytes) {
            woken(c, target);
            return;
        }
    }
}

/// The wake sequence arrived on channel `i`: answer at once (the client stops repeating it) and stop at the next
/// safe point.
fn woken(c: &mut Con, i: usize) {
    c.active = Some(i);
    c.mode = Mode::Proxy;
    let ch = &mut c.chans[i];
    if let Port::Usb(u) = &ch.port {
        let (h, kind) = (u.handle, u.kind);
        if let Some(mut io) = usb_open(h) {
            for r in usbser::wake_requests(&kind) {
                let _ = usb_control(&mut io, &r);
            }
        }
    }
    ch.awake = true;
    ch.framer.reset();
    if matches!(ch.port, Port::Screen) {
        screen_write("\nxboot: awake, stopping at the next safe point\n");
    } else {
        ch.send(&wake::ack());
    }
    let line = alloc::format!("xconsole: woken on {}, stopping at the next safe point\n", ch.name);
    c.xb.push_log(line.as_bytes());
    screen_write(&line);
}

// ---------------------------------------------------------------- set-up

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

/// A firmware terminal sits on COM1 (a SerialIo handle for ACPI PNP0501 UID 0).
fn firmware_com1_terminal() -> bool {
    use uefi::proto::console::serial::Serial;
    use uefi::proto::device_path::DevicePath;
    let Ok(handles) = boot::locate_handle_buffer(boot::SearchType::ByProtocol(&Serial::GUID)) else { return false };
    handles.iter().any(|&h| {
        let params = boot::OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None };
        let Ok(dp) = (unsafe { boot::open_protocol::<DevicePath>(params, boot::OpenProtocolAttributes::GetProtocol) }) else {
            return false;
        };
        dp.node_iter().any(|node| {
            let d = node.data();
            node.device_type().0 == 2 && node.sub_type().0 == 1 && d.len() >= 8 && d[..8] == [0xd0, 0x41, 0x01, 0x05, 0, 0, 0, 0]
        })
    })
}

/// Brings up the listening channels (\anathema\xconsole may say `off`, or change them). Nothing is written to any
/// channel here: COM1 keeps getting just what the loader always sent it, USB adapters are only read.
pub fn init(fs: &mut FileSystem, prev_log: &[u8], prev_watchdog_fired: bool) -> bool {
    let (cfg, from_file) = match fs.read(cstr16!("\\anathema\\xconsole")) {
        Ok(t) => (Config::parse(&t), true),
        Err(_) => (Config::default(), false),
    };
    init_cfg(fs, cfg, from_file, prev_log, prev_watchdog_fired)
}

/// `init` with the settings already chosen (stage0 reads its own file and waits by default).
pub fn init_cfg(fs: &mut FileSystem, cfg: Config, from_file: bool, prev_log: &[u8], prev_watchdog_fired: bool) -> bool {
    if cfg.off {
        return false;
    }
    FAIL_SCREEN.store(cfg.fail_screen, SeqCst);
    let t0 = rdtsc();
    boot::stall(core::time::Duration::from_micros(10_000));
    let tsc_hz = (rdtsc() - t0) * 100;
    let mut notes: Vec<String> = cfg.notes.clone();
    let mut chans = alloc::vec![Chan::new(2, String::from("screen"), Port::Screen, 0)];
    let mut fw_com1_term = false;
    if cfg.com1 && com1_present() {
        // the loader set COM1 to 115200 8N1 at its start; another rate only when the file asks for it
        if cfg.baud != 115_200 {
            com1_set_baud(cfg.baud);
        }
        fw_com1_term = firmware_com1_terminal();
        chans.push(Chan::new(0, String::from("com1"), Port::Com1, cfg.baud));
    }
    // the lab hypervisor's link card, if there is one: m1n1 iodev 16
    #[cfg(feature = "hv")]
    if let Some((base, name)) = pci_uart() {
        uart_set_baud(base, cfg.baud);
        notes.push(alloc::format!("xconsole: {}", name));
        chans.push(Chan::new(16, String::from("pci-uart"), Port::PciUart(base), cfg.baud));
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
        mode: Mode::Proxy,
        flow: Flow::Detached,
        xb,
        line: LineEdit::default(),
        tsc_hz,
        last_scan: 0,
        last_usb_poll: 0,
        allocs: Vec::new(),
        usb_seen: Vec::new(),
        fw_com1_term,
        audit_flushed: 0,
    });
    unsafe { *CON.0.get() = Some(c) };
    ON.store(true, SeqCst);
    let c = con().unwrap();
    if c.cfg.usb {
        scan_usb(c, &mut notes);
    }
    let names: Vec<&str> = c.chans.iter().map(|ch| ch.name.as_str()).collect();
    let line = alloc::format!(
        "xconsole: listening on {}{}{}",
        names.join(", "),
        if from_file { alloc::format!(" ({})", c.cfg.describe()) } else { String::new() },
        if guard_ok() { "" } else { "; fault guard NOT available" }
    );
    notes.push(line);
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
        if !usbser::listen_requests(&kind, c.cfg.baud).iter().all(|r| usb_control(&mut io, r)) {
            notes.push(alloc::format!("xconsole: {}: set-up requests failed, skipped", name));
            continue;
        }
        drop(io);
        let ch = Chan::new(id, name, Port::Usb(UsbPort { handle: h, kind, ep_in, ep_out, mps }), c.cfg.baud);
        notes.push(alloc::format!("xconsole: listening on {}", ch.name));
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

/// Commands from the channel that woke the loader until it says `cont` or `boot`.
fn session(c: &mut Con, fs: &mut FileSystem) -> Flow {
    let Some(ai) = c.active else { return Flow::Detached };
    begin(c, ai);
    let mut pending: VecDeque<u8> = VecDeque::new();
    let mut last_rx = rdtsc();
    loop {
        if c.chans[ai].dead {
            // the operator's adapter went away: the loader stays stopped until a client wakes it again
            c.active = None;
            flush_audit(c, fs);
            wait(c, None);
            return session(c, fs);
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
        // a client that lost track (or a new one) sends the wake sequence again: tell it where the loader is
        if c.chans[ai].matcher.feed(b) && !c.chans[ai].framer.collecting() {
            c.line.clear();
            c.chans[ai].send(&wake::ack());
            c.chans[ai].send(&Reply::boot(proto::START_BOOT, c.xb.stage as u32, 0).encode());
            continue;
        }
        let fed = c.chans[ai].framer.feed(b);
        let after = match fed {
            // a packet does not change the mode: typed commands and packets can follow each other
            Fed::Started => {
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
        if gets_log(ch) {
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
            let how = match st {
                proto::ST_OK => "done",
                proto::ST_INVAL => "denied (write=0)",
                _ => "failed",
            };
            c.disp.audit.push(alloc::format!("xconsole write: memwrite {} bytes at {:#x}: {}", size, addr, how));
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
            flush_audit(c, fs);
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
            flush_audit(c, fs);
            let msg = start_image(&data);
            send_log_line(c, &msg);
            None
        }
    }
}

/// Loads an EFI image from memory and starts it on the loader's own boot volume, so a new loader build can run
/// without rewriting the stick. Returns only when the image returns.
pub fn start_image(data: &[u8]) -> String {
    use uefi::proto::loaded_image::LoadedImage;
    let me = boot::image_handle();
    let get = |h: Handle| unsafe {
        boot::open_protocol::<LoadedImage>(
            boot::OpenProtocolParams { handle: h, agent: me, controller: None },
            boot::OpenProtocolAttributes::GetProtocol,
        )
    };
    let (dev, path) = match get(me) {
        Ok(li) => (li.device(), li.file_path().map(|p| p as *const _ as *const u8)),
        Err(_) => (None, None),
    };
    let h = match boot::load_image(me, boot::LoadImageSource::FromBuffer { buffer: data, file_path: None }) {
        Ok(h) => h,
        Err(e) => return alloc::format!("xconsole: LoadImage failed: {:?}", e.status()),
    };
    // a buffer has no device: give it ours, so it finds \anathema on the same volume
    let given = match (get(h), dev) {
        (Ok(mut li), Some(d)) => {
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
                (*raw).device = d.as_ptr() as *mut u8;
                if let Some(p) = path {
                    (*raw).file_path = p;
                }
            }
            true
        }
        _ => false,
    };
    com1(if given { "xconsole: starting the uploaded image on this boot volume\n" } else { "xconsole: starting the uploaded image (no boot volume handed over)\n" });
    // the new loader brings its own console up; ours is quiet until it returns
    ON.store(false, SeqCst);
    let r = boot::start_image(h);
    ON.store(true, SeqCst);
    alloc::format!("xconsole: the uploaded image returned: {:?}", r.map_err(|e| e.status()))
}

/// Listens until a client wakes the loader or `secs` pass (None: no limit). COM1 is read with the firmware's
/// timers held off in short slices, so a firmware terminal on it does not take the wake sequence first.
fn wait(c: &mut Con, secs: Option<u32>) {
    let t0 = rdtsc();
    while c.active.is_none() {
        if let Some(s) = secs {
            if rdtsc() - t0 >= s as u64 * c.tsc_hz {
                return;
            }
        }
        listen(c, true);
    }
}

/// The start of a session on channel `ai`: COM1 is taken from the firmware's terminal (so input reaches only the
/// console), and the client learns where the loader stopped.
fn begin(c: &mut Con, ai: usize) {
    if matches!(c.chans[ai].port, Port::Com1) && !COM1_LOG.load(SeqCst) {
        release_firmware_com1();
        COM1_LOG.store(true, SeqCst);
    }
    c.chans[ai].awake = true;
    let stage = c.xb.stage as u32;
    let text = alloc::format!(
        "\nxboot console on {} at the {} stop (writes {}). Enter for typed commands (help lists them); cont goes on, boot boots.\n",
        c.chans[ai].name,
        c.xb.stage_name(),
        if c.disp.write_ok { "allowed, each noted in boot.log" } else { "refused: write=0" }
    );
    let ch = &mut c.chans[ai];
    if matches!(ch.port, Port::Screen) {
        c.mode = Mode::Human;
        screen_write(&text);
        screen_write(human::PROMPT);
        return;
    }
    ch.send_text(&text);
    // a client waiting with wait_boot sees the loader stop here
    ch.send(&Reply::boot(proto::START_BOOT, stage, 0).encode());
    if c.mode == Mode::Human {
        ch.send_text(human::PROMPT);
    }
}

/// Writes the session's audit lines that are not in boot.log yet (the loader's own boot.log later repeats them all).
fn flush_audit(c: &mut Con, fs: &mut FileSystem) {
    if c.audit_flushed >= c.disp.audit.len() {
        return;
    }
    let mut blog = fs.read(cstr16!("\\anathema\\boot.log")).unwrap_or_default();
    for l in &c.disp.audit[c.audit_flushed..] {
        blog.extend_from_slice(l.as_bytes());
        blog.push(b'\n');
    }
    let _ = fs.write(cstr16!("\\anathema\\boot.log"), &blog);
    c.audit_flushed = c.disp.audit.len();
}

/// Every write a session made, one line each, for boot.log.
pub fn audit_text() -> String {
    let mut s = String::new();
    if let Some(c) = con() {
        for l in &c.disp.audit {
            s.push_str(l);
            s.push('\n');
        }
    }
    s
}

/// A safe point. `update` brings the shared state up to date first. At the start the file's wait= applies; a session
/// runs when a client woke the loader (now or earlier). Returns what the operator chose, None when no session ran.
pub fn stop(stage: Stage, fs: &mut FileSystem, update: impl FnOnce(&mut XbState)) -> Option<Flow> {
    let Some(mut c) = take() else { return None };
    c.xb.stage = stage;
    update(&mut c.xb);
    if stage == Stage::Start && c.active.is_none() && c.cfg.wait_s != Some(0) {
        let note = alloc::format!(
            "xconsole: waiting {} for the wake sequence on: {}",
            c.cfg.wait_s.map_or(String::from("until a client wakes the loader"), |s| alloc::format!("{} s", s)),
            c.chans.iter().filter(|ch| !ch.dead).map(|ch| ch.name.as_str()).collect::<Vec<_>>().join(", ")
        );
        send_log_line(&mut c, &note);
        let secs = c.cfg.wait_s;
        wait(&mut c, secs);
    }
    let ran = c.active.is_some();
    let flow = if ran { session(&mut c, fs) } else { c.flow };
    if ran {
        flush_audit(&mut c, fs);
        let s = if flow == Flow::Next { "xconsole: going on to the next stop" } else { "xconsole: booting" };
        send_log_line(&mut c, s);
        // `boot`: the session is over (a new wake sequence makes a new one); `cont`: it goes on at the next stop
        if flow != Flow::Next {
            c.active = None;
        }
    }
    c.flow = flow;
    put(c);
    ran.then_some(flow)
}

/// The loader's pause before boot services end, listening the whole time. Returns early when a client woke it.
pub fn idle(us: u64) {
    let Some(c) = con() else {
        boot::stall(core::time::Duration::from_micros(us));
        return;
    };
    let t0 = rdtsc();
    let end = us * (c.tsc_hz / 1_000_000).max(1);
    while rdtsc() - t0 < end {
        if c.active.is_some() {
            return;
        }
        listen(c, true);
    }
}

/// Reads the shared state without a stop.
pub fn with_state<R>(f: impl FnOnce(&mut XbState) -> R) -> Option<R> {
    con().map(|c| f(&mut c.xb))
}

/// The last words before boot services end: after this only COM1 works (the loader's own lines, as always).
pub fn finish() {
    if !enabled() {
        return;
    }
    if let Some(c) = con() {
        if c.chans.iter().any(|ch| ch.awake) {
            send_log_line(c, "xconsole: boot services end now; the console closes");
        }
    }
    ON.store(false, SeqCst);
    COM1_LOG.store(false, SeqCst);
}

/// stage0 hands the machine to the next loader, which brings its own console up: ours goes quiet.
#[cfg_attr(not(feature = "stage0"), allow(dead_code))]
pub fn handover() {
    if let Some(c) = con() {
        if c.chans.iter().any(|ch| ch.awake) {
            send_log_line(c, "xconsole: handing over to the next loader");
        }
    }
    ON.store(false, SeqCst);
    COM1_LOG.store(false, SeqCst);
}

/// The operator asked to stop again before boot services end.
pub fn stops_at_ready() -> bool {
    con().is_some_and(|c| c.flow == Flow::Next && c.active.is_some())
}

/// A client woke the loader and waits for the next safe point.
pub fn is_woken() -> bool {
    con().is_some_and(|c| c.active.is_some())
}
