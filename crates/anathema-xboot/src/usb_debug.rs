//! The loader's side of the USB debug cable (dbc.rs): finds the controllers, sends what the loader prints, and leaves
//! the sender for the kernel's log in the kernel. Off without `\anathema\xdbc`; output only.

use anathema_xboot::dbc::{self, Mapped, Options, Pump};
use anathema_xboot::xhci;
use core::ptr::{read_volatile, write_volatile};
use uefi::boot::{self, AllocateType, MemoryType};
use uefi::mem::memory_map::MemoryMap;
use uefi::println;

const PORTS: usize = 4;
const COMMAND: u64 = 4;
const MEMORY_AND_MASTER: u32 = 6;

#[derive(Clone, Copy)]
struct Port {
    bus: (u8, u8, u8),
    config: u64,
    command: u32,
    bar: u64,
    region: u64,
}

impl Port {
    fn hw(&self) -> Mapped {
        Mapped { regs: self.bar, region: self.region }
    }
}

struct State {
    ports: [Option<Port>; PORTS],
    options: Options,
    ticks_per_ms: u32,
    /// after ExitBootServices: no allocation, no firmware calls
    alone: bool,
}

// the loader runs on one CPU and nothing here is called from an interrupt
static mut STATE: State = State {
    ports: [None; PORTS],
    options: Options { wait_ms: 0, keep: false, loader_only: false },
    ticks_per_ms: 1,
    alone: false,
};

fn state() -> &'static mut State {
    unsafe { &mut *(&raw mut STATE) }
}

fn ports() -> impl Iterator<Item = Port> {
    state().ports.into_iter().flatten()
}

unsafe fn rd32(a: u64) -> u32 {
    read_volatile(a as *const u32)
}

/// Restores the command register without its write-one-to-clear status half.
unsafe fn set_command(config: u64, v: u32) {
    write_volatile((config + COMMAND) as *mut u16, v as u16)
}

/// Switches the capability on where a controller has it, and gives the other computer a moment to see us.
pub fn start((ecam, first, last): (u64, u8, u8), options: Options) {
    let s = state();
    s.options = options;
    let t = unsafe { core::arch::x86_64::_rdtsc() };
    boot::stall(core::time::Duration::from_millis(5));
    s.ticks_per_ms = ((unsafe { core::arch::x86_64::_rdtsc() } - t) / 5).clamp(1, u32::MAX as u64) as u32;
    let elapsed = || (unsafe { core::arch::x86_64::_rdtsc() } - t) / state().ticks_per_ms as u64;
    let mut n = 0;
    // function 0 first: every other read is slow in a VM, and a device without it has no others
    let present = |b, d, f| unsafe { rd32(xhci::cfg_addr(ecam, first, b, d, f)) } as u16 != u16::MAX;
    let devices = (first..=last).flat_map(|b| (0..32u8).map(move |d| (b, d))).filter(|&(b, d)| present(b, d, 0));
    for (b, d, f) in devices.flat_map(|(b, d)| (0..8u8).map(move |f| (b, d, f))) {
        if n == PORTS {
            break;
        }
        if unsafe { rd32(xhci::cfg_addr(ecam, first, b, d, f) + 8) } >> 8 != 0x0c_0330 {
            continue;
        }
        match unsafe { open(xhci::cfg_addr(ecam, first, b, d, f), (b, d, f)) } {
            Ok(port) => {
                println!("usb debug cable: {:02x}:{:02x}.{} is ready for one", b, d, f);
                s.ports[n] = Some(port);
                n += 1;
            }
            Err(why) => println!("usb debug cable: {:02x}:{:02x}.{}: {}", b, d, f, why),
        }
    }
    if n == 0 {
        println!("usb debug cable: no controller can do it, off (looked for {} ms)", elapsed());
        return;
    }
    let mut ms = 0;
    while ms < options.wait_ms && !ports().any(|p| dbc::configured(&mut p.hw())) {
        boot::stall(core::time::Duration::from_millis(5));
        ms += 5;
        poll();
    }
    println!("usb debug cable: {} after {} ms", if ports().any(|p| dbc::configured(&mut p.hw())) { "connected" } else { "nobody there yet" }, elapsed());
    print(format_args!("anathema-xboot: boot log over the USB debug cable\n"));
}

unsafe fn open(config: u64, bus: (u8, u8, u8)) -> Result<Port, &'static str> {
    let (bar0, command) = (rd32(config + 0x10), rd32(config + COMMAND));
    let bar = if bar0 & 6 == 4 { (bar0 as u64 & !0xf) | (rd32(config + 0x14) as u64) << 32 } else { bar0 as u64 & !0xf };
    if bar0 & 1 != 0 || bar == 0 {
        return Err("no memory address");
    }
    set_command(config, command | MEMORY_AND_MASTER);
    let ready = ready(bar).and_then(|cap| {
        let region = boot::allocate_pages(
            AllocateType::MaxAddress(0xffff_ffff),
            // the kernel leaves this type alone: the controller goes on reading and writing here
            MemoryType::RESERVED,
            (dbc::REGION_LEN / 4096) as usize,
        );
        region.map(|r| (cap, r.as_ptr() as u64)).map_err(|_| "no memory")
    });
    match ready {
        Ok((cap, region)) => {
            let port = Port { bus, config, command, bar, region };
            dbc::start(&mut port.hw(), cap, region, state().ticks_per_ms, state().options.keep);
            Ok(port)
        }
        Err(why) => {
            set_command(config, command);
            Err(why)
        }
    }
}

/// Offset of the debug capability of a controller that is up.
unsafe fn ready(bar: u64) -> Result<u32, &'static str> {
    let caps = rd32(bar);
    if caps == u32::MAX || caps & 0xff < 0x20 {
        return Err("does not answer");
    }
    let cap = dbc::find_cap(rd32(bar + 0x10) >> 16, &mut |o| rd32(bar + o as u64)).ok_or("no debug capability")?;
    if rd32(bar + (caps as u64 & 0xff) + 4) & 1 << 11 != 0 {
        return Err("still resetting");
    }
    Ok(cap)
}

fn poll() {
    for p in ports() {
        dbc::poll(&mut p.hw());
    }
}

struct Out;

impl core::fmt::Write for Out {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for p in ports() {
            dbc::text(&mut p.hw(), s.as_bytes());
        }
        Ok(())
    }
}

/// Text the loader shows. Never waits; does nothing when the console is off.
pub fn print(args: core::fmt::Arguments) {
    if state().ports[0].is_some() {
        let _ = core::fmt::Write::write_fmt(&mut Out, args);
        poll();
    }
}

/// Text for COM1. While the firmware runs, the screen has the same and more.
pub fn com1(s: &str) {
    if state().alone {
        print(format_args!("{}", s));
    }
}

/// Decides for one controller, the one with a cable, and gives the others back. True if the kernel's log is to go out
/// there too. Without a cable everything is off from here on.
pub fn settle() -> bool {
    let s = state();
    if s.ports[0].is_none() {
        return false;
    }
    poll();
    let mut seen = [(false, false); PORTS];
    for (o, p) in seen.iter_mut().zip(ports()) {
        *o = (dbc::ever_configured(&mut p.hw()), dbc::connected(&mut p.hw()));
    }
    let chosen = dbc::pick(&seen);
    for (i, slot) in s.ports.iter_mut().enumerate() {
        if let Some(p) = slot.filter(|_| Some(i) != chosen) {
            *slot = None;
            close(p);
        }
    }
    match chosen {
        Some(i) => {
            s.ports.swap(0, i);
            let (b, d, f) = s.ports[0].unwrap().bus;
            println!("usb debug cable: in use on {:02x}:{:02x}.{}", b, d, f);
        }
        None => println!("usb debug cable: nobody there, off"),
    }
    let Some(p) = s.ports[0].filter(|_| !s.options.loader_only) else { return false };
    let mapped = kernel_map_end();
    if p.bar + 0x1_0000 > mapped {
        println!("usb debug cable: loader output only, the kernel cannot reach the controller at {:#x} (its map ends at {:#x})", p.bar, mapped);
        return false;
    }
    true
}

/// Where the kernel's map of physical memory ends: as much as there is RAM, and 4 GiB for devices.
fn kernel_map_end() -> u64 {
    let ram = boot::memory_map(MemoryType::LOADER_DATA).map_or(0, |m| {
        m.entries().filter(|d| (1..=7).contains(&d.ty.0) || d.ty == MemoryType::ACPI_RECLAIM).map(|d| d.page_count * 4096).sum()
    });
    ram + (4 << 30)
}

fn close(p: Port) {
    dbc::stop(&mut p.hw());
    unsafe { set_command(p.config, p.command) };
    // the region stays reserved: a transfer already under way may still land in it
}

/// The pause before the kernel starts.
pub fn pause(ms: u32) {
    if state().ports[0].is_none() {
        return boot::stall(core::time::Duration::from_millis(ms as u64));
    }
    for _ in 0..ms / 5 {
        boot::stall(core::time::Duration::from_millis(5));
        poll();
    }
}

/// Last call with the firmware there. Without a sender in the kernel the capability goes off here.
pub fn finish(kernel: bool) {
    let s = state();
    if let Some(p) = s.ports[0] {
        dbc::flush(&mut p.hw(), 200);
        if !kernel {
            s.ports[0] = None;
            close(p);
        }
    }
}

pub fn boot_services_gone() {
    state().alone = true;
    if let Some(p) = state().ports[0] {
        unsafe { set_command(p.config, rd32(p.config + COMMAND) | MEMORY_AND_MASTER) };
        if dbc::resume(&mut p.hw(), 100) {
            com1("usb debug cable: the firmware reset the controller, started again\n");
        }
    }
}

/// Puts the sender at `at` (physical, and the kernel's text address + `at`), with `pump` completed. The two stubs are
/// always written, since other code calls them. False if there is nothing to send with.
///
/// # Safety
/// `at` must be `KERNEL_LEN` bytes of memory that belong to the kernel image.
pub unsafe fn install_kernel_part(at: u64, mut pump: Pump) -> bool {
    core::ptr::write_bytes(at as *mut u8, 0, dbc::KERNEL_LEN as usize);
    let stubs = (at + dbc::KERNEL_STUBS) as *mut u8;
    let (Some(p), Some((code, entry))) = (state().ports[0], dbc::kernel_code()) else {
        for i in 0..2 {
            stubs.add(i * dbc::STUB_LEN).write(0xc3); // ret
        }
        return false;
    };
    core::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len());
    for flush in [false, true] {
        let to = at + dbc::KERNEL_STUBS + flush as u64 * dbc::STUB_LEN as u64;
        let stub = dbc::stub(to, at + entry as u64, at + dbc::KERNEL_PARAMS, flush);
        core::ptr::copy_nonoverlapping(stub.as_ptr(), to as *mut u8, stub.len());
    }
    pump.bar_pa = p.bar;
    pump.region_pa = p.region;
    pump.ticks_per_ms = state().ticks_per_ms as u64;
    ((at + dbc::KERNEL_PARAMS) as *mut Pump).write(pump);
    com1("usb debug cable: the kernel's log follows\n");
    true
}

/// Right before the jump into the kernel.
pub fn last_words() {
    if let Some(p) = state().ports[0] {
        dbc::flush(&mut p.hw(), 200);
    }
}
