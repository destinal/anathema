//! xhv, the hardware side (`--features hv`): VMX on the boot CPU after ExitBootServices, an identity EPT, and xnu
//! started in VMX non-root at the same 32-bit entry `handoff()` would jump to. Exits are few (CPUID, XSETBV, the
//! VMX-owned CR bits, reset ports); a triple fault, a reset attempt or anything unexpected stops the guest and
//! prints a register dump on COM1 instead of rebooting the machine. Intel SDM vol. 3C is the reference throughout.
//!
//! This first step virtualizes the boot CPU only: xnu starts the other CPUs itself with INIT/SIPI and they run
//! natively. Everything here after `launch` begins runs without boot services and must not allocate.

use anathema_xboot::xhv::{self as x, Layout, Mem, TableAlloc};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use uefi::boot::{self, AllocateType, MemoryType};

const BLOCK_PAGES: usize = 1024; // 4 MiB: host tables, EPT, VMCS, stacks
/// The block, by offset: GDT, TSSs, IDT, I/O and MSR bitmaps, proxy result buffer, one context per CPU, the
/// REQ_MEMWRITE staging area, then one 32 KiB area per CPU (VMXON region, VMCS, 24 KiB stack), then page tables.
const GDT_OFF: u64 = 0x0000;
const TSS_OFF: u64 = 0x1000;
const IDT_OFF: u64 = 0x2000;
const IOA_OFF: u64 = 0x3000;
const IOB_OFF: u64 = 0x4000;
const MSRBM_OFF: u64 = 0x5000;
const RESULT_OFF: u64 = 0x6000;
const FREQ_OFF: u64 = 0x7000;
const CTX_OFF: u64 = 0x8000;
const CTX_STRIDE: u64 = 0x400;
/// staging for REQ_MEMWRITE: the data is checked before anything is written
const STAGE_OFF: u64 = 0x10000;
const STAGE_LEN: u64 = 0x10000;
const CPU_OFF: u64 = 0x20000;
const CPU_STRIDE: u64 = 0x8000;
pub const MAX_CPUS: usize = 32;
const TABLES_OFF: u64 = CPU_OFF + CPU_STRIDE * MAX_CPUS as u64;

/// What `prepare` set aside while boot services still ran.
pub struct Prep {
    block: u64,
    image: (u64, u64),
    /// `test=triple` in \\anathema\\xhv: make the guest triple-fault at its first instruction (tests the stop path)
    test_triple: bool,
    /// a page below 1 MiB for the application processors' start code (only used before xnu runs)
    tramp: u64,
    tsc_hz: u64,
    /// `cpus=boot` in \\anathema\\xhv: leave the other CPUs to xnu (they then run natively)
    boot_cpu_only: bool,
    link: Link,
    emulate_com1: bool,
    link_note: alloc::string::String,
}

#[repr(C)]
pub struct Regs {
    rax: u64,
    rcx: u64,
    rdx: u64,
    rbx: u64,
    rbp: u64,
    rsi: u64,
    rdi: u64,
    r8: u64,
    r9: u64,
    r10: u64,
    r11: u64,
    r12: u64,
    r13: u64,
    r14: u64,
    r15: u64,
}

#[allow(clippy::declare_interior_mutable_const)]
const NMI_INIT: AtomicBool = AtomicBool::new(false);
static NMI_PENDING: [AtomicBool; MAX_CPUS] = [NMI_INIT; MAX_CPUS];
static STOPPED: AtomicBool = AtomicBool::new(false);
static AP_READY: AtomicU32 = AtomicU32::new(0);
/// Set right before xnu starts: SIPIs before it are the tail of our own start sequence (the second SIPI of
/// INIT-SIPI-SIPI reaches a CPU that already parked itself) and are ignored.
static GUEST_STARTED: AtomicBool = AtomicBool::new(false);
static mut LAYOUT: Layout = Layout::new();
static mut VPID_ALL: bool = false;
static mut BLOCK: u64 = 0;
/// the firmware's framebuffer (base, pixels per line, width, height): the last place a dump can go
static mut FB: Option<(u64, u32, u32, u32)> = None;

/// Text for the screen dump, without allocating.
struct TextBuf {
    b: [u8; 1024],
    n: usize,
}

impl core::fmt::Write for TextBuf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &c in s.as_bytes() {
            if self.n < self.b.len() {
                self.b[self.n] = c;
                self.n += 1;
            }
        }
        Ok(())
    }
}

/// The stop, painted near the top of the screen below the loader's progress bands (white on black, 2-3x): for a photo or a capture-card grab when no
/// serial link is wired.
fn fb_dump(why: &str, c: &x::Ctx) {
    use core::fmt::Write;
    let Some((base, stride, w, h)) = (unsafe { FB }) else { return };
    let mut t = TextBuf { b: [0; 1024], n: 0 };
    let _ = write!(t, "xhv: guest stopped on cpu {}: {}\n", c.cpu, why);
    let _ = write!(t, "exit {:#x} qual {:#x} gpa {:#x}\n", c.exit_reason, c.exit_qual, c.guest_phys);
    let _ = write!(t, "rip {:#x} rsp {:#x} rflags {:#x}\n", c.rip, c.gpr[4], c.rflags);
    let _ = write!(t, "cr0 {:#x} cr2 {:#x} cr3 {:#x} cr4 {:#x} efer {:#x}\n", c.cr0, c.cr2, c.cr3, c.cr4, c.efer);
    let _ = write!(t, "rax {:#x} rbx {:#x} rcx {:#x} rdx {:#x}\n", c.gpr[0], c.gpr[3], c.gpr[1], c.gpr[2]);
    let _ = write!(t, "rsi {:#x} rdi {:#x} rbp {:#x}\n", c.gpr[6], c.gpr[7], c.gpr[5]);
    let _ = write!(t, "idt-vectoring {:#x} interruptibility {:#x}\n", c.idt_vectoring[0], c.interruptibility);
    let _ = write!(t, "held (no reset); m1n1 proxy on the debug link\n");
    let scale = if w >= 1600 { 3 } else { 2 };
    anathema_xboot::xhv_font::draw(&t.b[..t.n], 16, 64, scale, w, h, &mut |x, y, rgb| unsafe {
        core::ptr::write_volatile((base + (y as u64 * stride as u64 + x as u64) * 4) as *mut u32, rgb);
    });
}
/// Per CPU, at FREQ_OFF + cpu * 128: base and latest (TSC, APERF, MPERF), IA32_PERF_STATUS, IA32_PERF_CTL,
/// IA32_THERM_STATUS, sample count, flags (1 = APERF/MPERF readable). The host rebases with op 0x8104.
#[repr(C)]
struct FreqSlot {
    base: [u64; 3],
    last: [u64; 3],
    perf_status: u64,
    perf_ctl: u64,
    therm: u64,
    samples: u64,
    flags: u64,
    rebase: u64,
}
static REBASE_GEN: AtomicU32 = AtomicU32::new(0);

/// What every CPU needs to enter VMX the same way, filled in by the boot CPU.
#[derive(Clone, Copy)]
struct Shared {
    host_cr3: u64,
    cr0: u64,
    cr4: u64,
    ept_pml4: u64,
    pin: u32,
    proc1: u32,
    proc2: u32,
    exitc: u32,
    entryc: u32,
    vpid: bool,
    /// VMX-preemption timer reloads (0: no timer): the boot CPU polls the debug link every ~1 ms, the others look
    /// for a stop request every ~10 ms
    timer0: u32,
    timer_n: u32,
}
static mut SHARED: Shared =
    Shared { host_cr3: 0, cr0: 0, cr4: 0, ept_pml4: 0, pin: 0, proc1: 0, proc2: 0, exitc: 0, entryc: 0, vpid: false, timer0: 0, timer_n: 0 };
/// The host asked to stop the running guest (the wake sequence arrived on the boot CPU's link).
static BREAK_REQ: AtomicBool = AtomicBool::new(false);
static PARKED: AtomicU32 = AtomicU32::new(0);
static RESUME_GEN: AtomicU32 = AtomicU32::new(0);
/// cpu + 1 of the CPU that serves the proxy during a stop (0: none yet)
static SERVER: AtomicU32 = AtomicU32::new(0);
/// single step requested for this CPU at the next resume (monitor trap flag)
static STEP: [AtomicBool; MAX_CPUS] = [NMI_INIT; MAX_CPUS];
/// hardware breakpoints for every CPU: DR0-3 and the DR7 that enables them (0 = none)
static mut HWBP: [u64; 4] = [0; 4];
static mut HWBP_DR7: u64 = 0;
const PROC_MTF: u64 = 1 << 27;
static mut BREAK_WAKE: anathema_xboot::console::wake::Matcher = anathema_xboot::console::wake::Matcher::new();

/// This CPU's number (0 = boot CPU): from the task register, each CPU has its own TSS selector.
fn cpu_index() -> usize {
    let tr: u16;
    unsafe { asm!("str {0:x}", out(reg) tr, options(nomem, nostack)) };
    ((tr.saturating_sub(0x18)) / 16) as usize % MAX_CPUS
}

fn rdmsr(m: u32) -> u64 {
    let (lo, hi): (u32, u32);
    unsafe { asm!("rdmsr", in("ecx") m, out("eax") lo, out("edx") hi, options(nomem, nostack)) };
    (hi as u64) << 32 | lo as u64
}

fn wrmsr(m: u32, v: u64) {
    unsafe { asm!("wrmsr", in("ecx") m, in("eax") v as u32, in("edx") (v >> 32) as u32, options(nomem, nostack)) };
}

#[allow(unused_unsafe)]
fn cpuid(leaf: u32, sub: u32) -> [u32; 4] {
    let r = unsafe { core::arch::x86_64::__cpuid_count(leaf, sub) };
    [r.eax, r.ebx, r.ecx, r.edx]
}

fn vmread(f: u32) -> u64 {
    let v: u64;
    unsafe { asm!("vmread {}, {}", out(reg) v, in(reg) f as u64, options(nostack)) };
    v
}

fn vmwrite(f: u32, v: u64) {
    unsafe { asm!("vmwrite {}, {}", in(reg) f as u64, in(reg) v, options(nostack)) };
}

fn say(s: &str) {
    for b in s.bytes() {
        if b == b'\n' {
            uart_put(b'\r');
        }
        uart_put(b);
    }
}

fn hex_out(v: u64) {
    say("0x");
    let mut started = false;
    for i in (0..16).rev() {
        let d = (v >> (i * 4)) & 0xf;
        if d != 0 || started || i == 0 {
            started = true;
            uart_put(b"0123456789abcdef"[d as usize]);
        }
    }
}

fn kv(k: &str, v: u64) {
    say(" ");
    say(k);
    say("=");
    hex_out(v);
}

/// Pre-ExitBootServices: checks the CPU, reserves the hypervisor's memory, notes where this image is.
pub fn prepare(opts: &str) -> Result<Prep, &'static str> {
    if cpuid(1, 0)[2] & (1 << 5) == 0 {
        return Err("no VMX on this CPU");
    }
    let fc = rdmsr(x::MSR_FEATURE_CONTROL);
    if fc & 1 != 0 && fc & 4 == 0 {
        return Err("VMX is switched off in the firmware (IA32_FEATURE_CONTROL locked without VMXON outside SMX)");
    }
    let basic = rdmsr(x::MSR_VMX_BASIC);
    if basic & (1 << 55) == 0 {
        return Err("no VMX true controls");
    }
    let p2 = rdmsr(x::MSR_VMX_PROCBASED2) >> 32;
    if p2 & x::PROC2_EPT as u64 == 0 || p2 & x::PROC2_UNRESTRICTED as u64 == 0 {
        return Err("no EPT or unrestricted guest");
    }
    let ept = rdmsr(x::MSR_VMX_EPT_VPID_CAP);
    if ept & (1 << 6) == 0 || ept & (1 << 14) == 0 {
        return Err("EPT lacks 4-level walks or write-back tables");
    }
    let block = boot::allocate_pages(AllocateType::MaxAddress(0xffff_ffff), MemoryType::RESERVED, BLOCK_PAGES)
        .map_err(|_| "no memory below 4 GiB for the hypervisor")?
        .as_ptr() as u64;
    unsafe { core::ptr::write_bytes(block as *mut u8, 0, BLOCK_PAGES * 4096) };
    let me = boot::image_handle();
    let li = unsafe {
        boot::open_protocol::<uefi::proto::loaded_image::LoadedImage>(
            boot::OpenProtocolParams { handle: me, agent: me, controller: None },
            boot::OpenProtocolAttributes::GetProtocol,
        )
    }
    .map_err(|_| "no loaded image protocol")?;
    let (base, size) = li.info();
    let test_triple = opts.split_whitespace().any(|o| o == "test=triple");
    let opt = |k: &str| opts.split_whitespace().find_map(|o| o.strip_prefix(k).map(alloc::string::String::from));
    let (link, link_note) = choose_link(opt("link=").as_deref().unwrap_or("auto"));
    let div = opt("div=").and_then(|v| v.parse::<u16>().ok()).unwrap_or(1);
    unsafe { LINK = link };
    if !matches!(link, Link::Io(0x3f8)) {
        link_init(div);
    }
    let emulate_com1 = match opt("com1=").as_deref() {
        Some("emulate") => true,
        Some("pass") => false,
        _ => !matches!(link, Link::Io(0x3f8)),
    };
    let boot_cpu_only = opts.split_whitespace().any(|o| o == "cpus=boot");
    let tramp = boot::allocate_pages(AllocateType::MaxAddress(0x9_ffff), MemoryType::LOADER_DATA, 1)
        .map_err(|_| "no free page below 640 KiB for the CPU start code")?
        .as_ptr() as u64;
    let t0 = unsafe { core::arch::x86_64::_rdtsc() };
    boot::stall(core::time::Duration::from_millis(10));
    let tsc_hz = (unsafe { core::arch::x86_64::_rdtsc() } - t0) * 100;
    Ok(Prep { block, image: (base as u64, size), test_triple, tramp, tsc_hz, boot_cpu_only, link, emulate_com1, link_note })
}

unsafe fn cf8(bus: u8, dev: u8, func: u8, off: u8) -> u32 {
    let a = 0x8000_0000u32 | (bus as u32) << 16 | (dev as u32) << 11 | (func as u32) << 8 | (off as u32 & 0xfc);
    let v: u32;
    asm!("out dx, eax", in("dx") 0xcf8u16, in("eax") a, options(nomem, nostack));
    asm!("in eax, dx", out("eax") v, in("dx") 0xcfcu16, options(nomem, nostack));
    v
}

fn com1_present() -> bool {
    let v: u8;
    unsafe {
        asm!("out dx, al", in("dx") 0x3ffu16, in("al") 0x5au8, options(nomem, nostack));
        asm!("in al, dx", out("al") v, in("dx") 0x3ffu16, options(nomem, nostack));
    }
    v == 0x5a
}

/// `link=`: auto (COM1 if the board has one, else the first PCI 16550), com1, pci, io:0xPORT, mmio:0xADDR[:shift].
fn choose_link(want: &str) -> (Link, alloc::string::String) {
    let hex = |t: &str| u64::from_str_radix(t.trim_start_matches("0x"), 16).ok();
    if let Some(p) = want.strip_prefix("io:").and_then(hex) {
        return (Link::Io(p as u16), alloc::format!("link io {:#x} (given)", p));
    }
    if let Some(m) = want.strip_prefix("mmio:") {
        let mut it = m.split(':');
        let base = it.next().and_then(hex).unwrap_or(0);
        let shift = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        return (Link::Mmio(base, shift), alloc::format!("link mmio {:#x} shift {} (given)", base, shift));
    }
    if want == "com1" || (want == "auto" && com1_present()) {
        return (Link::Io(0x3f8), alloc::string::String::from("link COM1"));
    }
    // the first PCI serial controller with a 16550-compatible interface
    for bus in 0..=255u8 {
        for dev in 0..32u8 {
            for func in 0..8u8 {
                let id = unsafe { cf8(bus, dev, func, 0) };
                if id & 0xffff == 0xffff || id == 0 {
                    if func == 0 {
                        break;
                    }
                    continue;
                }
                let class = unsafe { cf8(bus, dev, func, 8) } >> 8;
                if class >> 8 != 0x0700 || class & 0xff > 0x06 {
                    continue;
                }
                let bar0 = unsafe { cf8(bus, dev, func, 0x10) };
                let vendor = id & 0xffff;
                // WCH CH38x: the first UART sits 0xc0 into the I/O BAR
                let off = if vendor == 0x1c00 { 0xc0 } else { 0 };
                let link = if bar0 & 1 != 0 {
                    Link::Io(((bar0 & !3) + off) as u16)
                } else {
                    Link::Mmio((bar0 & !0xf) as u64 + off as u64, 0)
                };
                let note = alloc::format!("link PCI serial {:02x}:{:02x}.{} {:04x}:{:04x} bar0 {:#x}", bus, dev, func, vendor, id >> 16, bar0);
                return (link, note);
            }
        }
    }
    (Link::Io(0x3f8), alloc::string::String::from("link: no COM1 and no PCI serial card found; using 0x3f8 blind"))
}

pub fn describe(p: &Prep) -> alloc::string::String {
    alloc::format!(
        "xhv: ready: {}; guest COM1 {}; {} KiB reserved at {:#x}, image {:#x}+{:#x}; VMX basic {:#x} misc {:#x} ept/vpid {:#x}",
        p.link_note,
        if p.emulate_com1 { "emulated, its output goes to the link" } else { "is the real one" },
        BLOCK_PAGES * 4,
        p.block,
        p.image.0,
        p.image.1,
        rdmsr(x::MSR_VMX_BASIC),
        rdmsr(x::MSR_VMX_MISC),
        rdmsr(x::MSR_VMX_EPT_VPID_CAP)
    )
}

/// Pages out of the reserved block, already zeroed.
#[derive(Clone, Copy)]
struct Bump {
    next: u64,
    end: u64,
}

impl Bump {
    fn page(&mut self) -> Option<u64> {
        (self.next < self.end).then(|| {
            let p = self.next;
            self.next += 4096;
            p
        })
    }
}

impl TableAlloc for Bump {
    fn alloc(&mut self) -> Option<u64> {
        self.page()
    }
    fn table(&mut self, pa: u64) -> &mut [u64; 512] {
        unsafe { &mut *(pa as *mut [u64; 512]) }
    }
}

extern "C" {
    static xhv_exit_stub: u8;
    static xhv_isr_table: [u64; 32];
    static xhv_nmi_stub: u8;
    static xhv_isr_other: u8;
}

global_asm!(
    ".global xhv_exit_stub",
    "xhv_exit_stub:",
    "push r15", "push r14", "push r13", "push r12", "push r11", "push r10", "push r9", "push r8",
    "push rdi", "push rsi", "push rbp", "push rbx", "push rdx", "push rcx", "push rax",
    "mov rdi, rsp",
    "sub rsp, 8",
    "call {exit}",
    "add rsp, 8",
    "pop rax", "pop rcx", "pop rdx", "pop rbx", "pop rbp", "pop rsi", "pop rdi",
    "pop r8", "pop r9", "pop r10", "pop r11", "pop r12", "pop r13", "pop r14", "pop r15",
    "vmresume",
    // only reached when VMRESUME failed
    "mov rdi, rsp",
    "and rsp, -16",
    "call {failed}",
    "2: hlt",
    "jmp 2b",
    ".global xhv_nmi_stub",
    "xhv_nmi_stub:",
    "push rax", "push rcx", "push rdx", "push rsi", "push rdi", "push r8", "push r9", "push r10", "push r11",
    "mov rax, rsp",
    "and rsp, -16",
    "push rax",
    "sub rsp, 8",
    "call {nmi}",
    "add rsp, 8",
    "pop rsp",
    "pop r11", "pop r10", "pop r9", "pop r8", "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rax",
    "iretq",
    ".global xhv_isr_other",
    "xhv_isr_other:",
    "iretq",
    exit = sym xhv_exit,
    failed = sym xhv_resume_failed,
    nmi = sym xhv_nmi,
);

// host exceptions 0-31: push a zero where the CPU pushes no error code, then the vector; print and stop
global_asm!(
    ".global xhv_isr_0", "xhv_isr_0:", "push 0", "push 0", "jmp xhv_isr_common",
    ".global xhv_isr_1", "xhv_isr_1:", "push 0", "push 1", "jmp xhv_isr_common",
    ".global xhv_isr_2", "xhv_isr_2:", "push 0", "push 2", "jmp xhv_isr_common",
    ".global xhv_isr_3", "xhv_isr_3:", "push 0", "push 3", "jmp xhv_isr_common",
    ".global xhv_isr_4", "xhv_isr_4:", "push 0", "push 4", "jmp xhv_isr_common",
    ".global xhv_isr_5", "xhv_isr_5:", "push 0", "push 5", "jmp xhv_isr_common",
    ".global xhv_isr_6", "xhv_isr_6:", "push 0", "push 6", "jmp xhv_isr_common",
    ".global xhv_isr_7", "xhv_isr_7:", "push 0", "push 7", "jmp xhv_isr_common",
    ".global xhv_isr_8", "xhv_isr_8:", "push 8", "jmp xhv_isr_common",
    ".global xhv_isr_9", "xhv_isr_9:", "push 0", "push 9", "jmp xhv_isr_common",
    ".global xhv_isr_10", "xhv_isr_10:", "push 10", "jmp xhv_isr_common",
    ".global xhv_isr_11", "xhv_isr_11:", "push 11", "jmp xhv_isr_common",
    ".global xhv_isr_12", "xhv_isr_12:", "push 12", "jmp xhv_isr_common",
    ".global xhv_isr_13", "xhv_isr_13:", "push 13", "jmp xhv_isr_common",
    ".global xhv_isr_14", "xhv_isr_14:", "push 14", "jmp xhv_isr_common",
    ".global xhv_isr_15", "xhv_isr_15:", "push 0", "push 15", "jmp xhv_isr_common",
    ".global xhv_isr_16", "xhv_isr_16:", "push 0", "push 16", "jmp xhv_isr_common",
    ".global xhv_isr_17", "xhv_isr_17:", "push 17", "jmp xhv_isr_common",
    ".global xhv_isr_18", "xhv_isr_18:", "push 0", "push 18", "jmp xhv_isr_common",
    ".global xhv_isr_19", "xhv_isr_19:", "push 0", "push 19", "jmp xhv_isr_common",
    ".global xhv_isr_20", "xhv_isr_20:", "push 0", "push 20", "jmp xhv_isr_common",
    ".global xhv_isr_21", "xhv_isr_21:", "push 21", "jmp xhv_isr_common",
    ".global xhv_isr_22", "xhv_isr_22:", "push 0", "push 22", "jmp xhv_isr_common",
    ".global xhv_isr_23", "xhv_isr_23:", "push 0", "push 23", "jmp xhv_isr_common",
    ".global xhv_isr_24", "xhv_isr_24:", "push 0", "push 24", "jmp xhv_isr_common",
    ".global xhv_isr_25", "xhv_isr_25:", "push 0", "push 25", "jmp xhv_isr_common",
    ".global xhv_isr_26", "xhv_isr_26:", "push 0", "push 26", "jmp xhv_isr_common",
    ".global xhv_isr_27", "xhv_isr_27:", "push 0", "push 27", "jmp xhv_isr_common",
    ".global xhv_isr_28", "xhv_isr_28:", "push 0", "push 28", "jmp xhv_isr_common",
    ".global xhv_isr_29", "xhv_isr_29:", "push 29", "jmp xhv_isr_common",
    ".global xhv_isr_30", "xhv_isr_30:", "push 30", "jmp xhv_isr_common",
    ".global xhv_isr_31", "xhv_isr_31:", "push 0", "push 31", "jmp xhv_isr_common",
    "xhv_isr_common:",
    "push rax", "push rcx", "push rdx", "push rsi", "push rdi", "push r8", "push r9", "push r10", "push r11",
    "lea rdi, [rsp + 72]",
    "mov rax, rsp",
    "and rsp, -16",
    "push rax",
    "sub rsp, 8",
    "call {fault}",
    "add rsp, 8",
    "pop rsp",
    "pop r11", "pop r10", "pop r9", "pop r8", "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rax",
    "add rsp, 16",
    "iretq",
    // xhv_safe_rdmsr(msr, *out) -> 0 ok, 1 the MSR does not exist (#GP skipped by the fault handler)
    ".global xhv_safe_rdmsr",
    "xhv_safe_rdmsr:",
    "mov ecx, edi",
    "mov byte ptr [rip + {flt}], 0",
    ".global xhv_safe_rdmsr_insn",
    "xhv_safe_rdmsr_insn:",
    "rdmsr",
    "shl rdx, 32",
    "or rax, rdx",
    "mov [rsi], rax",
    "movzx eax, byte ptr [rip + {flt}]",
    "ret",
    ".section .rdata",
    ".balign 8",
    ".global xhv_isr_table",
    "xhv_isr_table:",
    ".quad xhv_isr_0", ".quad xhv_isr_1", ".quad xhv_isr_2", ".quad xhv_isr_3", ".quad xhv_isr_4", ".quad xhv_isr_5", ".quad xhv_isr_6", ".quad xhv_isr_7", ".quad xhv_isr_8", ".quad xhv_isr_9", ".quad xhv_isr_10", ".quad xhv_isr_11", ".quad xhv_isr_12", ".quad xhv_isr_13", ".quad xhv_isr_14", ".quad xhv_isr_15", ".quad xhv_isr_16", ".quad xhv_isr_17", ".quad xhv_isr_18", ".quad xhv_isr_19", ".quad xhv_isr_20", ".quad xhv_isr_21", ".quad xhv_isr_22", ".quad xhv_isr_23", ".quad xhv_isr_24", ".quad xhv_isr_25", ".quad xhv_isr_26", ".quad xhv_isr_27", ".quad xhv_isr_28", ".quad xhv_isr_29", ".quad xhv_isr_30", ".quad xhv_isr_31",
    ".text",
    fault = sym xhv_host_fault,
    flt = sym SAFE_FAULT,
);

extern "sysv64" fn xhv_nmi() {
    NMI_PENDING[cpu_index()].store(true, SeqCst);
}

static SAFE_FAULT: AtomicBool = AtomicBool::new(false);

extern "C" {
    fn xhv_safe_rdmsr(msr: u32, out: *mut u64) -> u32;
    static xhv_safe_rdmsr_insn: u8;
}

/// An MSR that may not exist on this CPU (or under a hypervisor below us): None instead of a host #GP.
fn rdmsr_safe(msr: u32) -> Option<u64> {
    let f: extern "sysv64" fn(u32, *mut u64) -> u32 = unsafe { core::mem::transmute(xhv_safe_rdmsr as *const ()) };
    let mut v = 0u64;
    (f(msr, &mut v) == 0).then_some(v)
}

/// Returns when the fault was the probing RDMSR (skipped, flagged); anything else prints and stops for good.
extern "sysv64" fn xhv_host_fault(frame: *mut u64) {
    let f = unsafe { core::slice::from_raw_parts_mut(frame, 7) };
    if f[0] == 13 && f[2] == core::ptr::addr_of!(xhv_safe_rdmsr_insn) as u64 {
        SAFE_FAULT.store(true, SeqCst);
        f[2] += 2; // past RDMSR (0f 32)
        return;
    }
    say("\nxhv: HOST EXCEPTION in the hypervisor:");
    kv("vector", f[0]);
    kv("error", f[1]);
    kv("rip", f[2]);
    kv("cs", f[3]);
    kv("rflags", f[4]);
    kv("rsp", f[5]);
    let cr2: u64;
    unsafe { asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack)) };
    kv("cr2", cr2);
    say("\nxhv: stopped\n");
    loop {
        unsafe { asm!("cli; hlt", options(nomem, nostack)) };
    }
}

extern "sysv64" fn xhv_resume_failed(_r: *const Regs) -> ! {
    say("\nxhv: VMRESUME failed:");
    kv("vm-instruction-error", vmread(x::VM_INSTR_ERROR));
    say("\n");
    dump_and_stop("vmresume failed", None)
}

fn seg(name: &str, sel: u32) {
    kv(name, vmread(sel));
}

fn dump_and_stop(why: &str, r: Option<&Regs>) -> ! {
    if STOPPED.swap(true, SeqCst) {
        // another CPU already owns the line: leave this one's context for the host and halt
        let _ = fill_ctx(why, r);
        loop {
            unsafe { asm!("cli; hlt", options(nomem, nostack)) };
        }
    }
    say("\nxhv: ==== guest stopped on cpu ");
    hex_out(cpu_index() as u64);
    say(": ");
    say(why);
    say(" ====\nxhv:");
    let reason = vmread(x::EXIT_REASON);
    kv("exit", reason);
    say(" (");
    say(x::exit_name(reason as u32));
    say(")");
    kv("qual", vmread(x::EXIT_QUAL));
    kv("gpa", vmread(x::GUEST_PHYS_ADDR));
    kv("gla", vmread(x::GUEST_LINEAR_ADDR));
    say("\nxhv:");
    kv("rip", vmread(x::GUEST_RIP));
    kv("rsp", vmread(x::GUEST_RSP));
    kv("rflags", vmread(x::GUEST_RFLAGS));
    kv("cr0", vmread(x::GUEST_CR0));
    kv("cr3", vmread(x::GUEST_CR3));
    kv("cr4", vmread(x::GUEST_CR4));
    kv("efer", vmread(x::GUEST_EFER));
    say("\nxhv:");
    seg("cs", x::GUEST_CS_SEL);
    kv("cs.base", vmread(x::GUEST_CS_BASE));
    kv("cs.ar", vmread(x::GUEST_CS_AR));
    seg("ss", x::GUEST_SS_SEL);
    kv("gdtr", vmread(x::GUEST_GDTR_BASE));
    kv("idtr", vmread(x::GUEST_IDTR_BASE));
    kv("idtr.limit", vmread(x::GUEST_IDTR_LIMIT));
    say("\nxhv:");
    kv("idt-vectoring", vmread(x::IDT_VECTORING_INFO));
    kv("idt-vec-err", vmread(x::IDT_VECTORING_ERRCODE));
    kv("exit-intr", vmread(x::EXIT_INTR_INFO));
    kv("exit-intr-err", vmread(x::EXIT_INTR_ERRCODE));
    kv("interruptibility", vmread(x::GUEST_INTERRUPTIBILITY));
    kv("activity", vmread(x::GUEST_ACTIVITY));
    if let Some(r) = r {
        say("\nxhv:");
        kv("rax", r.rax);
        kv("rbx", r.rbx);
        kv("rcx", r.rcx);
        kv("rdx", r.rdx);
        kv("rsi", r.rsi);
        kv("rdi", r.rdi);
        kv("rbp", r.rbp);
        say("\nxhv:");
        kv("r8", r.r8);
        kv("r9", r.r9);
        kv("r10", r.r10);
        kv("r11", r.r11);
        kv("r12", r.r12);
        kv("r13", r.r13);
        kv("r14", r.r14);
        kv("r15", r.r15);
    }
    let ctx = fill_ctx(why, r);
    fb_dump(why, unsafe { &*(ctx as *const x::Ctx) });
    say("\nxhv: the machine is held here (no reset). The m1n1 proxy answers on COM1: REQ_BOOT START_HV with the\n");
    say("xhv: context at");
    kv("ctx", ctx);
    say("; tools/xhv/m1n1x/xhv_stop.py reads it. P_REBOOT resets.\n");
    serve(reason as u32, ctx)
}

fn fill_ctx(why: &str, r: Option<&Regs>) -> u64 {
    let cpu = cpu_index();
    let pa = unsafe { BLOCK } + CTX_OFF + cpu as u64 * CTX_STRIDE;
    let c = unsafe { &mut *(pa as *mut x::Ctx) };
    *c = x::Ctx::default();
    c.magic = x::CTX_MAGIC;
    c.cpu = cpu as u64;
    c.exit_reason = vmread(x::EXIT_REASON);
    c.exit_qual = vmread(x::EXIT_QUAL);
    c.guest_phys = vmread(x::GUEST_PHYS_ADDR);
    c.guest_linear = vmread(x::GUEST_LINEAR_ADDR);
    if let Some(r) = r {
        c.gpr = [r.rax, r.rcx, r.rdx, r.rbx, 0, r.rbp, r.rsi, r.rdi, r.r8, r.r9, r.r10, r.r11, r.r12, r.r13, r.r14, r.r15];
    }
    c.gpr[4] = vmread(x::GUEST_RSP);
    c.rip = vmread(x::GUEST_RIP);
    c.rflags = vmread(x::GUEST_RFLAGS);
    c.cr0 = vmread(x::GUEST_CR0);
    unsafe { asm!("mov {}, cr2", out(reg) c.cr2, options(nomem, nostack)) };
    c.cr3 = vmread(x::GUEST_CR3);
    c.cr4 = vmread(x::GUEST_CR4);
    c.efer = vmread(x::GUEST_EFER);
    c.dr7 = vmread(x::GUEST_DR7);
    let segs = [
        (x::GUEST_ES_SEL, x::GUEST_ES_BASE, x::GUEST_ES_LIMIT, x::GUEST_ES_AR),
        (x::GUEST_CS_SEL, x::GUEST_CS_BASE, x::GUEST_CS_LIMIT, x::GUEST_CS_AR),
        (x::GUEST_SS_SEL, x::GUEST_SS_BASE, x::GUEST_SS_LIMIT, x::GUEST_SS_AR),
        (x::GUEST_DS_SEL, x::GUEST_DS_BASE, x::GUEST_DS_LIMIT, x::GUEST_DS_AR),
        (x::GUEST_FS_SEL, x::GUEST_FS_BASE, x::GUEST_FS_LIMIT, x::GUEST_FS_AR),
        (x::GUEST_GS_SEL, x::GUEST_GS_BASE, x::GUEST_GS_LIMIT, x::GUEST_GS_AR),
        (x::GUEST_LDTR_SEL, x::GUEST_LDTR_BASE, x::GUEST_LDTR_LIMIT, x::GUEST_LDTR_AR),
        (x::GUEST_TR_SEL, x::GUEST_TR_BASE, x::GUEST_TR_LIMIT, x::GUEST_TR_AR),
    ];
    for (i, (a, b, l, ar)) in segs.iter().enumerate() {
        c.seg[i] = [vmread(*a), vmread(*b), vmread(*l), vmread(*ar)];
    }
    c.gdtr = [vmread(x::GUEST_GDTR_BASE), vmread(x::GUEST_GDTR_LIMIT)];
    c.idtr = [vmread(x::GUEST_IDTR_BASE), vmread(x::GUEST_IDTR_LIMIT)];
    c.idt_vectoring = [vmread(x::IDT_VECTORING_INFO), vmread(x::IDT_VECTORING_ERRCODE)];
    c.exit_intr = [vmread(x::EXIT_INTR_INFO), vmread(x::EXIT_INTR_ERRCODE)];
    c.interruptibility = vmread(x::GUEST_INTERRUPTIBILITY);
    c.activity = vmread(x::GUEST_ACTIVITY);
    c.instr_len = vmread(x::EXIT_INSTR_LEN);
    c.entry_ctls = vmread(x::ENTRY_CTLS);
    c.tsc = unsafe { core::arch::x86_64::_rdtsc() };
    use anathema_xboot::patches::{LOG_AREA_PA, LOG_HDR_LEN, LOG_PANIC_LEN, LOG_RING_LEN, LOG_SERIAL_LEN};
    c.log_area = [LOG_AREA_PA, LOG_HDR_LEN, LOG_RING_LEN, LOG_PANIC_LEN, LOG_SERIAL_LEN];
    let n = why.len().min(63);
    c.why[..n].copy_from_slice(&why.as_bytes()[..n]);
    pa
}

// ---------------------------------------------------------------- the m1n1 proxy on a stopped guest

/// The debug link: a 16550 at an I/O port (COM1 or a PCI card's I/O BAR) or memory-mapped (a PCI card's MMIO BAR,
/// registers `1 << shift` bytes apart). Chosen before ExitBootServices (`link=` in \\anathema\\xhv).
#[derive(Clone, Copy)]
pub enum Link {
    Io(u16),
    Mmio(u64, u32),
}
static mut LINK: Link = Link::Io(0x3f8);
/// guest COM1 is emulated (no 16550 at 0x3f8 for xnu, or the link is elsewhere): its output goes to the link
static mut EMULATE_COM1: bool = false;

fn link_rd(reg: u16) -> u8 {
    unsafe {
        match LINK {
            Link::Io(base) => {
                let v: u8;
                asm!("in al, dx", out("al") v, in("dx") base + reg, options(nomem, nostack));
                v
            }
            Link::Mmio(base, shift) => core::ptr::read_volatile((base + ((reg as u64) << shift)) as *const u8),
        }
    }
}

fn link_wr(reg: u16, v: u8) {
    unsafe {
        match LINK {
            Link::Io(base) => asm!("out dx, al", in("dx") base + reg, in("al") v, options(nomem, nostack)),
            Link::Mmio(base, shift) => core::ptr::write_volatile((base + ((reg as u64) << shift)) as *mut u8, v),
        }
    }
}

/// 115200 8N1 with FIFOs, for a 1.8432 MHz UART clock (`div=` in \\anathema\\xhv for cards with another clock).
pub fn link_init(div: u16) {
    for (r, v) in [(1u16, 0u8), (3, 0x80), (0, div as u8), (1, (div >> 8) as u8), (3, 0x03), (2, 0xc7), (4, 0x03)] {
        link_wr(r, v);
    }
}

fn uart_put(b: u8) {
    for _ in 0..1_000_000 {
        if link_rd(5) & 0x20 != 0 {
            break;
        }
    }
    link_wr(0, b);
}

fn uart_get() -> Option<u8> {
    (link_rd(5) & 1 != 0).then(|| link_rd(0))
}

fn uart_get_wait() -> u8 {
    loop {
        if let Some(b) = uart_get() {
            return b;
        }
    }
}

fn send(b: &[u8]) {
    for &c in b {
        uart_put(c);
    }
}

static LINK_LOCK: AtomicBool = AtomicBool::new(false);

/// Bytes that must reach the host in one piece (an event packet, a guest console byte) while other CPUs also send.
fn send_locked(b: &[u8]) {
    while LINK_LOCK.compare_exchange(false, true, SeqCst, SeqCst).is_err() {
        core::hint::spin_loop();
    }
    send(b);
    LINK_LOCK.store(false, SeqCst);
}

/// m1n1's REQ_EVENT framing; `kind` 1 = EVT_MMIOTRACE (struct hv_evt_mmiotrace), 0x80 = MSR trace (same layout,
/// addr = MSR number).
fn send_event(kind: u16, flags: u32, pc: u64, addr: u64, data: u64) {
    use anathema_xboot::console::proto as p;
    let mut pkt = [0u8; 8 + 32 + 4];
    pkt[0..4].copy_from_slice(&p::REQ_EVENT.to_le_bytes());
    pkt[4..6].copy_from_slice(&32u16.to_le_bytes());
    pkt[6..8].copy_from_slice(&kind.to_le_bytes());
    pkt[8..12].copy_from_slice(&flags.to_le_bytes());
    pkt[16..24].copy_from_slice(&pc.to_le_bytes());
    pkt[24..32].copy_from_slice(&addr.to_le_bytes());
    pkt[32..40].copy_from_slice(&data.to_le_bytes());
    let c = p::checksum(&pkt[..40]);
    pkt[40..44].copy_from_slice(&c.to_le_bytes());
    send_locked(&pkt);
}

/// hv_evt_mmiotrace.flags: width (log2 bytes) 4:0, write 5, cpu 23:16
fn trace_flags(log2: u32, write: bool) -> u32 {
    log2 & 0x1f | (write as u32) << 5 | (cpu_index() as u32 & 0xff) << 16
}

/// MSRs whose accesses are traced (the MSR bitmap holds the exits, this the wish to see them)
static mut MSR_TRACE_ON: bool = false;
/// what is left of the block for tables made later (EPT splits for MMIO tracing)
static mut BUMP: Bump = Bump { next: 0, end: 0 };
/// guest-physical ranges whose accesses are emulated and traced (EPT: no access)
static mut MMIO_TRACE: [(u64, u64); 8] = [(0, 0); 8];
static EPT_GEN: AtomicU32 = AtomicU32::new(0);
static mut EPT_SEEN: [u32; MAX_CPUS] = [0; MAX_CPUS];

fn invept_all() {
    let desc = [0u64; 2];
    unsafe { asm!("invept {}, [{}]", in(reg) 2u64, in(reg) desc.as_ptr(), options(nostack)) };
}

/// Sets the access rights (bits 2:0) of one 4 KiB guest page, splitting a large page above it first.
unsafe fn ept_set_page(gpa: u64, rights: u64) -> bool {
    const ADDR: u64 = 0x000f_ffff_ffff_f000;
    let mut t = SHARED.ept_pml4;
    for (level, shift) in [(4u32, 39u32), (3, 30), (2, 21), (1, 12)] {
        let ep = (t + ((gpa >> shift) & 511) * 8) as *mut u64;
        let e = *ep;
        if level == 1 {
            *ep = (e & !7) | rights;
            return true;
        }
        if e & 7 == 0 {
            return false; // not mapped at all (our own block): leave it
        }
        if level < 4 && e & (1 << 7) != 0 {
            // a large page: replace it with a table of the next size down, same type and rights
            let Some(nt) = (*core::ptr::addr_of_mut!(BUMP)).page() else { return false };
            let child = 1u64 << (shift - 9);
            let base = e & ADDR & !((1u64 << shift) - 1);
            for i in 0..512u64 {
                let large = if level == 3 { 1 << 7 } else { 0 };
                *((nt + i * 8) as *mut u64) = (base + i * child) | (e & 0x3f & !0) | large;
            }
            *ep = nt | 7;
            t = nt;
            continue;
        }
        t = e & ADDR;
    }
    false
}

fn mmio_traced(gpa: u64) -> bool {
    unsafe { (*core::ptr::addr_of!(MMIO_TRACE)).iter().any(|&(a, b)| gpa >= a && gpa < b) }
}

fn guest_reg(r: &mut Regs, n: u8) -> u64 {
    if n == 4 { vmread(x::GUEST_RSP) } else { *reg(r, n as u64) }
}

fn set_guest_reg(r: &mut Regs, n: u8, v: u64) {
    if n == 4 { vmwrite(x::GUEST_RSP, v) } else { *reg(r, n as u64) = v }
}

/// An access to a traced MMIO page: decode the one faulting instruction, do the access for the guest, report it
/// in m1n1's EVT_MMIOTRACE layout, and step over the instruction.
fn mmio_emulate(r: &mut Regs) -> Result<(), &'static str> {
    let gpa = vmread(x::GUEST_PHYS_ADDR);
    let rip = vmread(x::GUEST_RIP);
    let read = |pa: u64| Some(unsafe { core::ptr::read_volatile(pa as *const u64) });
    let (cr0, cr3, efer) = (vmread(x::GUEST_CR0), vmread(x::GUEST_CR3), vmread(x::GUEST_EFER));
    let mut code = [0u8; 15];
    for (i, c) in code.iter_mut().enumerate() {
        let Some(pa) = x::translate(&read, cr0, cr3, efer, rip + i as u64) else { return Err("MMIO trace: code page not mapped") };
        *c = unsafe { core::ptr::read_volatile(pa as *const u8) };
    }
    let Some(m) = x::decode_mov(&code) else { return Err("MMIO trace: an access the hypervisor cannot emulate") };
    let log2 = m.size.trailing_zeros();
    let data = if m.store {
        let v = match m.imm {
            Some(i) => i,
            None if m.high8 => guest_reg(r, m.reg) >> 8,
            None => guest_reg(r, m.reg),
        };
        unsafe {
            match m.size {
                1 => core::ptr::write_volatile(gpa as *mut u8, v as u8),
                2 => core::ptr::write_volatile(gpa as *mut u16, v as u16),
                4 => core::ptr::write_volatile(gpa as *mut u32, v as u32),
                _ => core::ptr::write_volatile(gpa as *mut u64, v),
            }
        }
        v & if m.size == 8 { u64::MAX } else { (1u64 << (m.size * 8)) - 1 }
    } else {
        let v = unsafe {
            match m.size {
                1 => core::ptr::read_volatile(gpa as *const u8) as u64,
                2 => core::ptr::read_volatile(gpa as *const u16) as u64,
                4 => core::ptr::read_volatile(gpa as *const u32) as u64,
                _ => core::ptr::read_volatile(gpa as *const u64),
            }
        };
        let old = guest_reg(r, m.reg);
        set_guest_reg(r, m.reg, x::merge_load(old, &m, v));
        v
    };
    send_event(1, trace_flags(log2, m.store), rip, gpa, data);
    vmwrite(x::GUEST_RIP, rip + m.len as u64);
    let i = vmread(x::GUEST_INTERRUPTIBILITY);
    if i & 3 != 0 {
        vmwrite(x::GUEST_INTERRUPTIBILITY, i & !3);
    }
    Ok(())
}

fn msr_bitmap_set(msr: u32, on: bool) -> bool {
    let (base, bit) = match msr {
        0..=0x1fff => (0u64, msr as u64),
        0xc000_0000..=0xc000_1fff => (0x400u64, (msr - 0xc000_0000) as u64),
        _ => return false,
    };
    for off in [base, base + 0x800] {
        let p = unsafe { (BLOCK + MSRBM_OFF + off + bit / 8) as *mut u8 };
        unsafe {
            if on {
                *p |= 1 << (bit % 8);
            } else {
                *p &= !(1 << (bit % 8));
            }
        }
    }
    true
}

fn result(data: &[u8]) -> u64 {
    let pa = unsafe { BLOCK } + RESULT_OFF;
    unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), pa as *mut u8, data.len().min(0x800)) };
    data.len() as u64
}

fn proxy(op: u64, a: [u64; 6], reason: u32, ctx: u64) -> (i64, u64) {
    use anathema_xboot::console::cmd as c;
    unsafe {
        match op {
            c::P_NOP => (0, 0),
            0x104 => (0, core::ptr::read_volatile(a[0] as *const u64)),
            0x105 => (0, core::ptr::read_volatile(a[0] as *const u32) as u64),
            0x106 => (0, core::ptr::read_volatile(a[0] as *const u16) as u64),
            0x107 => (0, core::ptr::read_volatile(a[0] as *const u8) as u64),
            0x100 => {
                core::ptr::write_volatile(a[0] as *mut u64, a[1]);
                (0, 0)
            }
            0x101 => {
                core::ptr::write_volatile(a[0] as *mut u32, a[1] as u32);
                (0, 0)
            }
            0x102 => {
                core::ptr::write_volatile(a[0] as *mut u16, a[1] as u16);
                (0, 0)
            }
            0x103 => {
                core::ptr::write_volatile(a[0] as *mut u8, a[1] as u8);
                (0, 0)
            }
            c::P_REBOOT => {
                // 0xCF9: 0x06 full reset, 0x04 (a0 = 1) CPU-only reset that leaves RAM alone
                let v: u8 = if a[0] == 1 { 0x04 } else { 0x06 };
                asm!("out dx, al", in("dx") 0xcf9u16, in("al") v, options(nomem, nostack));
                (0, 0)
            }
            c::P_X_RDMSR => (0, rdmsr(a[0] as u32)),
            c::P_X_CPUID => {
                let v = cpuid(a[0] as u32, a[1] as u32);
                let mut b = [0u8; 16];
                for i in 0..4 {
                    b[i * 4..i * 4 + 4].copy_from_slice(&v[i].to_le_bytes());
                }
                (0, result(&b))
            }
            c::P_X_IN8 => {
                let v: u8;
                asm!("in al, dx", out("al") v, in("dx") a[0] as u16, options(nomem, nostack));
                (0, v as u64)
            }
            c::P_X_OUT8 => {
                asm!("out dx, al", in("dx") a[0] as u16, in("al") a[1] as u8, options(nomem, nostack));
                (0, 0)
            }
            c::P_X_INFO => (0, 1 | 1 << 8 | 3 << 16 | 64 << 32),
            c::P_X_RESULT => (0, BLOCK + RESULT_OFF),
            // m1n1's P_HV_TRANSLATE (0xc03): guest virtual to guest physical through the guest's page tables
            0xc03 => {
                let cx = &*(ctx as *const x::Ctx);
                let read = |pa: u64| Some(core::ptr::read_volatile(pa as *const u64));
                (0, x::translate(&read, cx.cr0, cx.cr3, cx.efer, a[0]).unwrap_or(u64::MAX))
            }
            // ours: where the stopped guest's context is, and why it stopped
            0x8100 => (0, if a[0] == 0 { ctx } else { BLOCK + CTX_OFF + (a[0] - 1) % MAX_CPUS as u64 * CTX_STRIDE }),
            0x8101 => (0, reason as u64),
            // MSR trace: a0 = MSR, a1 = 1 on / 0 off (events 0x80 on the link while the guest runs). EFER and PAT
            // switch with the guest through the VMCS and are not traceable this way.
            0x8106 => {
                if a[0] == 0xc000_0080 || a[0] == 0x277 || !msr_bitmap_set(a[0] as u32, a[1] != 0) {
                    return (-2, 0);
                }
                MSR_TRACE_ON = true;
                (0, 0)
            }
            // MMIO trace: a0 = guest-physical start, a1 = length, a2 = 1 on / 0 off; every access to those pages is
            // emulated and reported as EVT_MMIOTRACE while the guest runs
            0x8107 => {
                let (start, end) = (a[0] & !0xfff, (a[0] + a[1] + 0xfff) & !0xfff);
                let slots = &mut *core::ptr::addr_of_mut!(MMIO_TRACE);
                if a[2] != 0 {
                    let Some(s) = slots.iter_mut().find(|s| s.1 == 0) else { return (-2, 0) };
                    *s = (start, end);
                } else if let Some(s) = slots.iter_mut().find(|s| s.0 == start) {
                    *s = (0, 0);
                }
                let mut pa = start;
                while pa < end {
                    if !ept_set_page(pa, if a[2] != 0 { 0 } else { 7 }) {
                        return (-19, pa);
                    }
                    pa += 0x1000;
                }
                invept_all();
                EPT_GEN.fetch_add(1, SeqCst);
                EPT_SEEN[cpu_index()] = EPT_GEN.load(SeqCst);
                (0, (end - start) / 0x1000)
            }
            // the per-CPU frequency slots (FreqSlot); a0 = 1 also starts a new measuring window
            0x8104 => {
                if a[0] == 1 {
                    REBASE_GEN.fetch_add(1, SeqCst);
                }
                (0, BLOCK + FREQ_OFF)
            }
            // power-management MSRs as (msr, value or u64::MAX when absent) pairs in the result buffer
            0x8105 => {
                let list = [0xceu32, 0x1a0, 0x1ad, 0x198, 0x199, 0x19c, 0x1b1, 0x1a2, 0x606, 0x610, 0x611, 0x639, 0x770, 0x771, 0x774, 0xe2, 0x1fc, 0x64e];
                let mut b = [0u8; 18 * 16];
                for (i, m) in list.iter().enumerate() {
                    b[i * 16..i * 16 + 8].copy_from_slice(&(*m as u64).to_le_bytes());
                    b[i * 16 + 8..i * 16 + 16].copy_from_slice(&rdmsr_safe(*m).unwrap_or(u64::MAX).to_le_bytes());
                }
                (0, result(&b))
            }
            // single-step this CPU (a0 = cpu) at the next P_EXIT
            0x8102 => {
                STEP[a[0] as usize % MAX_CPUS].store(true, SeqCst);
                (0, 0)
            }
            // hardware breakpoint slot a0 (0-3): a1 address, a2 kind (0 off, 1 execute, 2 write, 3 read/write),
            // a3 length (1, 2, 4, 8); every CPU takes it at the next P_EXIT
            0x8103 => {
                let i = a[0] as usize;
                if i > 3 || a[2] > 3 {
                    return (-2, 0);
                }
                HWBP[i] = a[1];
                let rw = match a[2] {
                    1 => 0u64,
                    2 => 1,
                    _ => 3,
                };
                let len = match a[3] {
                    2 => 1u64,
                    8 => 2,
                    4 => 3,
                    _ => 0,
                };
                let mut d = HWBP_DR7 & !(3 << (i * 2)) & !(0xf << (16 + i * 4));
                if a[2] != 0 {
                    d |= 1 << (i * 2) | (rw | if a[2] == 1 { 0 } else { len << 2 }) << (16 + i * 4);
                }
                HWBP_DR7 = d;
                (0, d)
            }
            _ => (-1, 0),
        }
    }
}

/// The stopped guest's proxy, for ever (the guest is dead).
fn serve(reason: u32, ctx: u64) -> ! {
    serve_loop(reason, ctx, false);
    loop {
        unsafe { asm!("cli; hlt", options(nomem, nostack)) };
    }
}

/// Answers the xconsole wake sequence and m1n1 1.9.9 requests on COM1. `live`: the guest was stopped by the host
/// and m1n1's P_EXIT lets it go on (returns then).
fn serve_loop(reason: u32, ctx: u64, live: bool) {
    use anathema_xboot::console::proto::{self as p, Fed, Framer, Reply};
    use anathema_xboot::console::wake::{Matcher, CODE_WOKEN};
    let hello = |r: u32| {
        send(&Reply::boot(p::START_BOOT, CODE_WOKEN, 0).encode());
        send(&Reply::boot(p::START_HV, r, ctx).encode());
    };
    hello(reason);
    let mut fr = Framer::new();
    let mut wake = Matcher::default();
    loop {
        let b = uart_get_wait();
        if wake.feed(b) {
            hello(reason);
            fr.reset();
            continue;
        }
        match fr.feed(b) {
            Fed::Packet(req) => match req.kind {
                p::REQ_NOP => send(&Reply::features(0).encode()),
                p::REQ_PROXY if live && req.opcode() == anathema_xboot::console::cmd::P_EXIT => {
                    send(&Reply::proxy(req.opcode(), 0, 0).encode());
                    return;
                }
                p::REQ_PROXY => {
                    let (st, rv) = proxy(req.opcode(), req.args(), reason, ctx);
                    send(&Reply::proxy(req.opcode(), st, rv).encode());
                }
                p::REQ_MEMREAD => {
                    let (addr, size) = (req.addr(), req.size().min(16 << 20));
                    let data = unsafe { core::slice::from_raw_parts(addr as *const u8, size as usize) };
                    send(&Reply::mem(p::REQ_MEMREAD, p::ST_OK, p::checksum(data)).encode());
                    send(data);
                }
                p::REQ_MEMWRITE => {
                    let (addr, size, sum) = (req.addr(), req.size(), req.dchecksum());
                    if size > STAGE_LEN {
                        send(&Reply::mem(p::REQ_MEMWRITE, p::ST_INVAL, 0).encode());
                        continue;
                    }
                    let stage = unsafe { core::slice::from_raw_parts_mut((BLOCK + STAGE_OFF) as *mut u8, size as usize) };
                    for x in stage.iter_mut() {
                        *x = uart_get_wait();
                    }
                    if p::checksum(stage) != sum {
                        send(&Reply::mem(p::REQ_MEMWRITE, p::ST_CSUMERR, 0).encode());
                    } else {
                        unsafe { core::ptr::copy_nonoverlapping(stage.as_ptr(), addr as *mut u8, size as usize) };
                        send(&Reply::mem(p::REQ_MEMWRITE, p::ST_OK, sum).encode());
                    }
                }
                k => send(&Reply::new(k, p::ST_BADCMD).encode()),
            },
            Fed::BadChecksum(k) => send(&Reply::new(k, p::ST_CSUMERR).encode()),
            _ => {}
        }
    }
}

fn reg(r: &mut Regs, i: u64) -> &mut u64 {
    match i {
        0 => &mut r.rax,
        1 => &mut r.rcx,
        2 => &mut r.rdx,
        3 => &mut r.rbx,
        5 => &mut r.rbp,
        6 => &mut r.rsi,
        7 => &mut r.rdi,
        8 => &mut r.r8,
        9 => &mut r.r9,
        10 => &mut r.r10,
        11 => &mut r.r11,
        12 => &mut r.r12,
        13 => &mut r.r13,
        14 => &mut r.r14,
        _ => &mut r.r15,
    }
}

fn skip_instruction() {
    vmwrite(x::GUEST_RIP, vmread(x::GUEST_RIP) + vmread(x::EXIT_INSTR_LEN));
    // the skipped instruction ends any STI / MOV SS shadow
    let i = vmread(x::GUEST_INTERRUPTIBILITY);
    if i & 3 != 0 {
        vmwrite(x::GUEST_INTERRUPTIBILITY, i & !3);
    }
}

fn inject_ud() {
    vmwrite(x::ENTRY_INTR_INFO, 1 << 31 | 3 << 8 | 6);
}

fn flush_guest_tlb() {
    // INVVPID all contexts (type 2); the descriptor is ignored for that type but must be readable
    if unsafe { VPID_ALL } {
        let desc = [0u64; 2];
        unsafe { asm!("invvpid {}, [{}]", in(reg) 2u64, in(reg) desc.as_ptr(), options(nostack)) };
    }
}

/// A 16550 for xnu's serial console on a board without one: whatever it sends goes out on the debug link; it never
/// receives; the line is always ready.
static mut COM1_REGS: [u8; 10] = [0; 10]; // RBR/THR, IER, IIR/FCR, LCR, MCR, LSR, MSR, SCR, DLL, DLM

fn com1_emulate(r: &mut Regs, reg: u16, inp: bool) {
    let regs = unsafe { &mut *core::ptr::addr_of_mut!(COM1_REGS) };
    let dlab = regs[3] & 0x80 != 0;
    if inp {
        let v = match reg {
            0 if dlab => regs[8],
            1 if dlab => regs[9],
            0 => 0,
            2 => 0xc1, // FIFOs on, no interrupt pending
            5 => 0x60, // transmitter empty
            6 => 0xb0, // DCD, DSR, CTS
            n => regs[n as usize],
        };
        r.rax = (r.rax & !0xff) | v as u64;
    } else {
        let v = r.rax as u8;
        match reg {
            0 if dlab => regs[8] = v,
            1 if dlab => regs[9] = v,
            0 => send_locked(&[v]),
            2 | 5 | 6 => {}
            n => regs[n as usize] = v,
        }
    }
}

fn cr_access(r: &mut Regs, q: u64) -> Result<(), &'static str> {
    let (cr, ty, gpr) = (q & 15, (q >> 4) & 3, (q >> 8) & 15);
    if ty != 0 {
        return Err("CR access other than MOV to CR");
    }
    let val = if gpr == 4 { vmread(x::GUEST_RSP) } else { *reg(r, gpr) };
    match cr {
        0 => {
            let f0 = rdmsr(x::MSR_VMX_CR0_FIXED0) & !(1 | 1 << 31); // unrestricted guest: PE and PG are the guest's
            let f1 = rdmsr(x::MSR_VMX_CR0_FIXED1);
            let old = vmread(x::GUEST_CR0);
            vmwrite(x::GUEST_CR0, (val | f0) & f1);
            vmwrite(x::CR0_SHADOW, val);
            // paging switched by a write we emulate: keep EFER.LMA and the IA-32e entry control in step
            let (pg_old, pg_new) = (old >> 31 & 1, val >> 31 & 1);
            if pg_old != pg_new {
                let mut efer = vmread(x::GUEST_EFER);
                let mut entry = vmread(x::ENTRY_CTLS);
                if pg_new == 1 && efer & (1 << 8) != 0 {
                    efer |= 1 << 10;
                    entry |= x::ENTRY_IA32E as u64;
                } else if pg_new == 0 {
                    efer &= !(1 << 10);
                    entry &= !(x::ENTRY_IA32E as u64);
                }
                vmwrite(x::GUEST_EFER, efer);
                vmwrite(x::ENTRY_CTLS, entry);
                flush_guest_tlb();
            }
        }
        4 => {
            let f0 = rdmsr(x::MSR_VMX_CR4_FIXED0);
            let f1 = rdmsr(x::MSR_VMX_CR4_FIXED1);
            vmwrite(x::GUEST_CR4, (val | f0) & f1);
            vmwrite(x::CR4_SHADOW, val);
            flush_guest_tlb();
        }
        _ => return Err("MOV to a CR we do not intercept"),
    }
    Ok(())
}

fn io(r: &mut Regs, q: u64) -> Result<(), &'static str> {
    let size = (q & 7) + 1;
    let inp = q & 8 != 0;
    if q & 0x10 != 0 {
        return Err("string I/O on an intercepted port");
    }
    let port = (q >> 16) as u16;
    if unsafe { EMULATE_COM1 } && (0x3f8..=0x3ff).contains(&port) {
        com1_emulate(r, port - 0x3f8, inp);
        return Ok(());
    }
    if !inp {
        let v = r.rax;
        // reset attempts: the reset control register (bit 2 = do the reset) and the keyboard controller's pulse
        if (port == 0xcf9 && size == 1 && v & 4 != 0) || (port == 0x64 && size == 1 && v & 0xff == 0xfe) {
            return Err("the guest asked for a reset");
        }
        unsafe {
            match size {
                1 => asm!("out dx, al", in("dx") port, in("al") v as u8, options(nomem, nostack)),
                2 => asm!("out dx, ax", in("dx") port, in("ax") v as u16, options(nomem, nostack)),
                _ => asm!("out dx, eax", in("dx") port, in("eax") v as u32, options(nomem, nostack)),
            }
        }
    } else {
        unsafe {
            match size {
                1 => {
                    let b: u8;
                    asm!("in al, dx", in("dx") port, out("al") b, options(nomem, nostack));
                    r.rax = (r.rax & !0xff) | b as u64;
                }
                2 => {
                    let b: u16;
                    asm!("in ax, dx", in("dx") port, out("ax") b, options(nomem, nostack));
                    r.rax = (r.rax & !0xffff) | b as u64;
                }
                _ => {
                    let b: u32;
                    asm!("in eax, dx", in("dx") port, out("eax") b, options(nomem, nostack));
                    r.rax = b as u64;
                }
            }
        }
    }
    Ok(())
}

extern "sysv64" fn xhv_exit(r: &mut Regs) {
    let reason = vmread(x::EXIT_REASON) as u32;
    let q = vmread(x::EXIT_QUAL);
    let res: Result<(), &'static str> = match reason & 0xffff {
        x::EXIT_CPUID => {
            let v = x::filter_cpuid(r.rax as u32, cpuid(r.rax as u32, r.rcx as u32));
            r.rax = v[0] as u64;
            r.rbx = v[1] as u64;
            r.rcx = v[2] as u64;
            r.rdx = v[3] as u64;
            skip_instruction();
            Ok(())
        }
        x::EXIT_XSETBV => {
            unsafe { asm!("xsetbv", in("ecx") r.rcx as u32, in("eax") r.rax as u32, in("edx") r.rdx as u32, options(nomem, nostack)) };
            skip_instruction();
            Ok(())
        }
        x::EXIT_INVD => {
            unsafe { asm!("wbinvd", options(nomem, nostack)) };
            skip_instruction();
            Ok(())
        }
        x::EXIT_CR_ACCESS => cr_access(r, q).map(|_| skip_instruction()),
        x::EXIT_IO => io(r, q).map(|_| skip_instruction()),
        x::EXIT_RDMSR => {
            // a traced MSR: do it (no #GP: a missing MSR gives 0), then tell the host
            let v = rdmsr_safe(r.rcx as u32).unwrap_or(0);
            r.rax = v & 0xffff_ffff;
            r.rdx = v >> 32;
            if unsafe { MSR_TRACE_ON } {
                send_event(0x80, trace_flags(3, false), vmread(x::GUEST_RIP), r.rcx & 0xffff_ffff, v);
            }
            skip_instruction();
            Ok(())
        }
        x::EXIT_WRMSR => {
            let v = (r.rdx << 32) | (r.rax & 0xffff_ffff);
            wrmsr(r.rcx as u32, v);
            if unsafe { MSR_TRACE_ON } {
                send_event(0x80, trace_flags(3, true), vmread(x::GUEST_RIP), r.rcx & 0xffff_ffff, v);
            }
            skip_instruction();
            Ok(())
        }
        x::EXIT_GETSEC | x::EXIT_VMCALL | 19..=27 | 50 | 53 | 59 => {
            inject_ud();
            Ok(())
        }
        x::EXIT_PREEMPT_TIMER => {
            timer_tick(r);
            Ok(())
        }
        37 => {
            // monitor trap flag: one guest instruction done
            vmwrite(x::PROC_CTLS, vmread(x::PROC_CTLS) & !PROC_MTF);
            park(r, "single step", 37, true);
            Ok(())
        }
        x::EXIT_EXCEPTION_NMI => debug_exception(r),
        x::EXIT_TRIPLE_FAULT => Err("triple fault (the machine would have reset here)"),
        x::EXIT_INIT if cpu_index() != 0 => {
            // an application processor restarted by xnu: back to waiting for its SIPI, as the hardware would
            set_init_state(r, true);
            Ok(())
        }
        x::EXIT_INIT => Err("INIT on the boot CPU (a reset)"),
        x::EXIT_SIPI if !GUEST_STARTED.load(SeqCst) => Ok(()),
        x::EXIT_SIPI => {
            set_init_state(r, false);
            let v = q & 0xff;
            vmwrite(x::GUEST_CS_SEL, v << 8);
            vmwrite(x::GUEST_CS_BASE, v << 12);
            vmwrite(x::GUEST_RIP, 0);
            vmwrite(x::GUEST_ACTIVITY, 0);
            Ok(())
        }
        x::EXIT_EPT_VIOLATION if mmio_traced(vmread(x::GUEST_PHYS_ADDR)) => mmio_emulate(r),
        x::EXIT_EPT_VIOLATION => Err("EPT violation (the guest touched memory it may not)"),
        x::EXIT_EPT_MISCONFIG => Err("EPT misconfiguration"),
        x::EXIT_ENTRY_FAIL_GUEST => Err("VM entry failed: invalid guest state"),
        _ => Err("unexpected VM exit"),
    };
    if let Err(why) = res {
        dump_and_stop(why, Some(r));
    }
    // an NMI that arrived while we ran goes to the guest
    if NMI_PENDING[cpu_index()].swap(false, SeqCst) && vmread(x::ENTRY_INTR_INFO) & (1 << 31) == 0 {
        vmwrite(x::ENTRY_INTR_INFO, 1 << 31 | 2 << 8 | 2);
    }
}

/// Every preemption-timer exit: reload; the boot CPU drains its link looking for the wake sequence; any CPU that
/// sees a stop request parks until the host lets the guest go on.
fn timer_tick(r: &mut Regs) {
    let cpu = cpu_index();
    let sh = unsafe { SHARED };
    vmwrite(x::PREEMPT_TIMER, if cpu == 0 { sh.timer0 } else { sh.timer_n } as u64);
    sample_freq(cpu);
    if cpu == 0 {
        let mut woken = false;
        while let Some(b) = uart_get() {
            woken |= unsafe { (*core::ptr::addr_of_mut!(BREAK_WAKE)).feed(b) };
        }
        if woken {
            park(r, "stopped by the host", x::EXIT_PREEMPT_TIMER, true);
            return;
        }
    }
    if BREAK_REQ.load(SeqCst) {
        park(r, "parked: another CPU is stopped", x::EXIT_PREEMPT_TIMER, false);
    }
}

/// Stops this CPU: its context goes to the host. With `serve`, this CPU (the first one to want it) stops the
/// others and runs the proxy until the host's P_EXIT; the others wait. Then every CPU takes back what the host
/// changed in its context (registers), the breakpoints and a requested single step.
fn park(r: &mut Regs, why: &str, reason: u32, serve: bool) {
    let cpu = cpu_index();
    // read the generation before anything else: a resume racing with this never strands the CPU
    let generation = RESUME_GEN.load(SeqCst);
    BREAK_REQ.store(true, SeqCst);
    let ctx = fill_ctx(why, Some(r));
    PARKED.fetch_add(1, SeqCst);
    if serve && SERVER.compare_exchange(0, cpu as u32 + 1, SeqCst, SeqCst).is_ok() {
        let sh = unsafe { SHARED };
        // give the other CPUs two of their timer periods to park
        let t0 = unsafe { core::arch::x86_64::_rdtsc() };
        while unsafe { core::arch::x86_64::_rdtsc() } - t0 < ((sh.timer_n as u64) << (rdmsr(x::MSR_VMX_MISC) & 0x1f)) * 2 {
            core::hint::spin_loop();
        }
        say("\nxhv: guest stopped (");
        say(why);
        say(") on cpu ");
        hex_out(cpu as u64);
        kv("cpus-parked", PARKED.load(SeqCst) as u64);
        kv("rip", vmread(x::GUEST_RIP));
        say("; m1n1 P_EXIT lets it go on\n");
        serve_loop(reason, ctx, true);
        BREAK_REQ.store(false, SeqCst);
        PARKED.store(0, SeqCst);
        SERVER.store(0, SeqCst);
        RESUME_GEN.fetch_add(1, SeqCst);
        say("xhv: guest resumed\n");
    } else {
        while RESUME_GEN.load(SeqCst) == generation {
            core::hint::spin_loop();
        }
    }
    resume_cpu(r, ctx);
}

fn resume_cpu(r: &mut Regs, ctx: u64) {
    // the EPT changed while we were stopped (a trace set up): drop what this CPU cached of it
    let g = EPT_GEN.load(SeqCst);
    let cpu = cpu_index();
    unsafe {
        if EPT_SEEN[cpu] != g {
            invept_all();
            EPT_SEEN[cpu] = g;
        }
    }
    let c = unsafe { &*(ctx as *const x::Ctx) };
    let g = c.gpr;
    *r = Regs { rax: g[0], rcx: g[1], rdx: g[2], rbx: g[3], rbp: g[5], rsi: g[6], rdi: g[7], r8: g[8], r9: g[9], r10: g[10], r11: g[11], r12: g[12], r13: g[13], r14: g[14], r15: g[15] };
    vmwrite(x::GUEST_RSP, g[4]);
    vmwrite(x::GUEST_RIP, c.rip);
    vmwrite(x::GUEST_RFLAGS, c.rflags);
    unsafe {
        let bp = HWBP;
        asm!("mov dr0, {}", in(reg) bp[0]);
        asm!("mov dr1, {}", in(reg) bp[1]);
        asm!("mov dr2, {}", in(reg) bp[2]);
        asm!("mov dr3, {}", in(reg) bp[3]);
        vmwrite(x::GUEST_DR7, 0x400 | HWBP_DR7);
        vmwrite(x::EXCEPTION_BITMAP, if HWBP_DR7 != 0 { 1 << 1 } else { 0 });
    }
    let p = vmread(x::PROC_CTLS);
    let step = STEP[cpu_index()].swap(false, SeqCst);
    vmwrite(x::PROC_CTLS, if step { p | PROC_MTF } else { p & !PROC_MTF });
}

/// A debug exception in the guest: ours (a hardware breakpoint we set) stops the guest; anything else goes back
/// to the guest as it would have arrived.
fn debug_exception(r: &mut Regs) -> Result<(), &'static str> {
    let info = vmread(x::EXIT_INTR_INFO);
    let vector = info & 0xff;
    let q = vmread(x::EXIT_QUAL);
    if vector == 1 && unsafe { HWBP_DR7 } & 0xff != 0 && q & 0xf != 0 {
        // an instruction breakpoint must not fire again on resume: RF
        vmwrite(x::GUEST_RFLAGS, vmread(x::GUEST_RFLAGS) | 1 << 16);
        park(r, "hardware breakpoint", x::EXIT_EXCEPTION_NMI, true);
        return Ok(());
    }
    // re-inject what the guest itself caused (type and vector as delivered, error code if any)
    vmwrite(x::ENTRY_INTR_INFO, info & 0x8000_0fff);
    if info & (1 << 11) != 0 {
        vmwrite(x::ENTRY_EXC_ERRCODE, vmread(x::EXIT_INTR_ERRCODE));
    }
    vmwrite(x::ENTRY_INSTR_LEN, vmread(x::EXIT_INSTR_LEN));
    Ok(())
}

/// Clock evidence for the host (the Dell's slowness question): effective frequency from APERF/MPERF, C0 residency
/// from MPERF/TSC, the P-state asked for and the one in effect.
fn sample_freq(cpu: usize) {
    let s = unsafe { &mut *((BLOCK + FREQ_OFF + cpu as u64 * 128) as *mut FreqSlot) };
    let tsc = unsafe { core::arch::x86_64::_rdtsc() };
    let (a, m) = match (rdmsr_safe(0xe8), rdmsr_safe(0xe7)) {
        (Some(a), Some(m)) => (a, m),
        _ => (0, 0),
    };
    s.flags = (a != 0 || m != 0) as u64;
    let g = REBASE_GEN.load(SeqCst) as u64;
    if s.rebase != g || s.samples == 0 {
        s.base = [tsc, a, m];
        s.rebase = g;
        s.samples = 0;
    }
    s.last = [tsc, a, m];
    s.perf_status = rdmsr_safe(0x198).unwrap_or(0);
    s.perf_ctl = rdmsr_safe(0x199).unwrap_or(0);
    s.therm = rdmsr_safe(0x19c).unwrap_or(0);
    s.samples += 1;
}

fn gdt_entry_tss(base: u64, limit: u32) -> (u64, u64) {
    let lo = (limit as u64 & 0xffff)
        | (base & 0xff_ffff) << 16
        | 0x89u64 << 40 // present, 64-bit available TSS
        | ((limit as u64 >> 16) & 0xf) << 48
        | ((base >> 24) & 0xff) << 56;
    (lo, base >> 32)
}

/// The architectural state after INIT (SDM vol. 3A 9.1.1), in VMX terms; `wait` parks the CPU in wait-for-SIPI.
fn set_init_state(r: &mut Regs, wait: bool) {
    let sh = unsafe { SHARED };
    let cr0 = 0x6000_0010u64;
    vmwrite(x::GUEST_CR0, cr0 | (sh.cr0 & (1 << 5)));
    vmwrite(x::CR0_SHADOW, cr0);
    vmwrite(x::GUEST_CR3, 0);
    vmwrite(x::GUEST_CR4, rdmsr(x::MSR_VMX_CR4_FIXED0));
    vmwrite(x::CR4_SHADOW, 0);
    vmwrite(x::GUEST_EFER, 0);
    vmwrite(x::ENTRY_CTLS, vmread(x::ENTRY_CTLS) & !(x::ENTRY_IA32E as u64));
    vmwrite(x::GUEST_RFLAGS, 2);
    vmwrite(x::GUEST_RIP, 0xfff0);
    vmwrite(x::GUEST_RSP, 0);
    vmwrite(x::GUEST_DR7, 0x400);
    vmwrite(x::GUEST_CS_SEL, 0xf000);
    vmwrite(x::GUEST_CS_BASE, 0xffff_0000);
    vmwrite(x::GUEST_CS_LIMIT, 0xffff);
    vmwrite(x::GUEST_CS_AR, 0x9b);
    for (sel, base, lim, ar) in [
        (x::GUEST_SS_SEL, x::GUEST_SS_BASE, x::GUEST_SS_LIMIT, x::GUEST_SS_AR),
        (x::GUEST_DS_SEL, x::GUEST_DS_BASE, x::GUEST_DS_LIMIT, x::GUEST_DS_AR),
        (x::GUEST_ES_SEL, x::GUEST_ES_BASE, x::GUEST_ES_LIMIT, x::GUEST_ES_AR),
        (x::GUEST_FS_SEL, x::GUEST_FS_BASE, x::GUEST_FS_LIMIT, x::GUEST_FS_AR),
        (x::GUEST_GS_SEL, x::GUEST_GS_BASE, x::GUEST_GS_LIMIT, x::GUEST_GS_AR),
    ] {
        vmwrite(sel, 0);
        vmwrite(base, 0);
        vmwrite(lim, 0xffff);
        vmwrite(ar, 0x93);
    }
    vmwrite(x::GUEST_LDTR_SEL, 0);
    vmwrite(x::GUEST_LDTR_BASE, 0);
    vmwrite(x::GUEST_LDTR_LIMIT, 0xffff);
    vmwrite(x::GUEST_LDTR_AR, 0x82);
    vmwrite(x::GUEST_TR_SEL, 0);
    vmwrite(x::GUEST_TR_BASE, 0);
    vmwrite(x::GUEST_TR_LIMIT, 0xffff);
    vmwrite(x::GUEST_TR_AR, 0x8b);
    vmwrite(x::GUEST_GDTR_BASE, 0);
    vmwrite(x::GUEST_GDTR_LIMIT, 0xffff);
    vmwrite(x::GUEST_IDTR_BASE, 0);
    vmwrite(x::GUEST_IDTR_LIMIT, 0xffff);
    vmwrite(x::GUEST_INTERRUPTIBILITY, 0);
    vmwrite(x::GUEST_PENDING_DBG, 0);
    vmwrite(x::ENTRY_INTR_INFO, 0);
    *r = Regs { rax: 0, rcx: 0, rdx: cpuid(1, 0)[0] as u64, rbx: 0, rbp: 0, rsi: 0, rdi: 0, r8: 0, r9: 0, r10: 0, r11: 0, r12: 0, r13: 0, r14: 0, r15: 0 };
    vmwrite(x::GUEST_ACTIVITY, if wait { 3 } else { 0 });
    flush_guest_tlb();
}

/// Per CPU: this CPU's host GDT/IDT/TR and page tables, VMXON, its VMCS with the shared controls and host state.
unsafe fn vmx_enter(idx: usize) -> Result<(), &'static str> {
    let b = BLOCK;
    let sh = SHARED;
    let (gdt, idt) = (b + GDT_OFF, b + IDT_OFF);
    let area = b + CPU_OFF + idx as u64 * CPU_STRIDE;
    let (vmxon, vmcs, stack_top) = (area, area + 0x1000, area + CPU_STRIDE);
    let gdtr: [u16; 5] = [(3 * 8 + MAX_CPUS * 16 - 1) as u16, gdt as u16, (gdt >> 16) as u16, (gdt >> 32) as u16, (gdt >> 48) as u16];
    let idtr: [u16; 5] = [256 * 16 - 1, idt as u16, (idt >> 16) as u16, (idt >> 32) as u16, (idt >> 48) as u16];
    let trsel = 0x18 + idx as u64 * 16;
    asm!(
        "lgdt [{g}]",
        "lidt [{i}]",
        "push 0x08",
        "lea {t}, [rip + 2f]",
        "push {t}",
        "retfq",
        "2:",
        "mov {t:e}, 0x10",
        "mov ss, {t:e}",
        "mov ds, {t:e}",
        "mov es, {t:e}",
        "mov fs, {t:e}",
        "mov gs, {t:e}",
        "ltr {s:x}",
        "mov cr3, {p}",
        g = in(reg) gdtr.as_ptr(),
        i = in(reg) idtr.as_ptr(),
        p = in(reg) sh.host_cr3,
        s = in(reg) trsel,
        t = out(reg) _,
    );
    let fc = rdmsr(x::MSR_FEATURE_CONTROL);
    if fc & 1 == 0 {
        wrmsr(x::MSR_FEATURE_CONTROL, fc | 5);
    }
    asm!("mov cr0, {}", in(reg) sh.cr0);
    asm!("mov cr4, {}", in(reg) sh.cr4);
    let rev = rdmsr(x::MSR_VMX_BASIC) & 0x7fff_ffff;
    core::ptr::write_bytes(area as *mut u8, 0, 0x2000);
    *(vmxon as *mut u32) = rev as u32;
    *(vmcs as *mut u32) = rev as u32;
    let ok: u8;
    asm!("vmxon [{}]", "setna {}", in(reg) &vmxon, out(reg_byte) ok);
    if ok != 0 {
        return Err("VMXON failed");
    }
    let (c, l): (u8, u8);
    asm!("vmclear [{}]", "setna {}", in(reg) &vmcs, out(reg_byte) c);
    asm!("vmptrld [{}]", "setna {}", in(reg) &vmcs, out(reg_byte) l);
    if c != 0 || l != 0 {
        asm!("vmxoff");
        return Err("VMCLEAR/VMPTRLD failed");
    }
    vmwrite(x::PIN_CTLS, sh.pin as u64);
    vmwrite(x::PROC_CTLS, sh.proc1 as u64);
    vmwrite(x::PROC_CTLS2, sh.proc2 as u64);
    vmwrite(x::EXIT_CTLS, sh.exitc as u64);
    vmwrite(x::ENTRY_CTLS, sh.entryc as u64);
    vmwrite(x::EXCEPTION_BITMAP, 0);
    vmwrite(x::CR3_TARGET_COUNT, 0);
    vmwrite(x::EXIT_MSR_STORE_COUNT, 0);
    vmwrite(x::EXIT_MSR_LOAD_COUNT, 0);
    vmwrite(x::ENTRY_MSR_LOAD_COUNT, 0);
    vmwrite(x::ENTRY_INTR_INFO, 0);
    vmwrite(x::IO_BITMAP_A, b + IOA_OFF);
    vmwrite(x::IO_BITMAP_B, b + IOB_OFF);
    vmwrite(x::MSR_BITMAP, b + MSRBM_OFF);
    vmwrite(x::EPT_POINTER, sh.ept_pml4 | 3 << 3 | 6);
    if sh.vpid {
        vmwrite(x::VPID, 1);
    }
    vmwrite(x::VMCS_LINK_PTR, u64::MAX);
    if sh.timer0 != 0 {
        vmwrite(x::PREEMPT_TIMER, if idx == 0 { sh.timer0 } else { sh.timer_n } as u64);
    }
    vmwrite(x::CR0_MASK, 1 << 5); // NE: VMX needs it set; the guest sees its own value
    vmwrite(x::CR4_MASK, 1 << 13); // VMXE
    vmwrite(x::HOST_CR0, sh.cr0);
    vmwrite(x::HOST_CR3, sh.host_cr3);
    vmwrite(x::HOST_CR4, sh.cr4);
    vmwrite(x::HOST_CS_SEL, 0x08);
    for f in [x::HOST_SS_SEL, x::HOST_DS_SEL, x::HOST_ES_SEL, x::HOST_FS_SEL, x::HOST_GS_SEL] {
        vmwrite(f, 0x10);
    }
    vmwrite(x::HOST_TR_SEL, trsel);
    vmwrite(x::HOST_FS_BASE, 0);
    vmwrite(x::HOST_GS_BASE, 0);
    vmwrite(x::HOST_TR_BASE, b + TSS_OFF + idx as u64 * 0x80);
    vmwrite(x::HOST_GDTR_BASE, gdt);
    vmwrite(x::HOST_IDTR_BASE, idt);
    vmwrite(x::HOST_SYSENTER_CS, 0);
    vmwrite(x::HOST_SYSENTER_ESP, 0);
    vmwrite(x::HOST_SYSENTER_EIP, 0);
    vmwrite(x::HOST_PAT, rdmsr(0x277));
    vmwrite(x::HOST_EFER, rdmsr(0xc000_0080));
    vmwrite(x::HOST_RSP, stack_top);
    vmwrite(x::HOST_RIP, core::ptr::addr_of!(xhv_exit_stub) as u64);
    vmwrite(x::GUEST_DEBUGCTL, 0);
    vmwrite(x::GUEST_PAT, rdmsr(0x277));
    vmwrite(x::GUEST_SYSENTER_CS, 0);
    vmwrite(x::GUEST_SYSENTER_ESP, 0);
    vmwrite(x::GUEST_SYSENTER_EIP, 0);
    Ok(())
}

// The application processors' start code, copied to a page below 1 MiB: real mode -> protected mode -> long mode on
// the hypervisor's page tables, then xhv_ap_main(cpu number) on that CPU's own stack. %esi holds the page's address.
global_asm!(
    ".global xhv_tramp_start",
    ".global xhv_tramp_end",
    ".global xhv_tramp_gdtr",
    ".global xhv_tramp_pm32",
    ".global xhv_tramp_lm64",
    ".global xhv_tramp_cr3",
    ".global xhv_tramp_count",
    ".global xhv_tramp_entry",
    ".global xhv_tramp_areas",
    ".global xhv_tramp_pm32_code",
    ".global xhv_tramp_lm64_code",
    ".balign 16",
    "xhv_tramp_start:",
    ".code16",
    "cli",
    "movw %cs, %ax",
    "movw %ax, %ds",
    "xorl %esi, %esi",
    "movw %ax, %si",
    "shll $4, %esi",
    "lgdtl (xhv_tramp_gdtr - xhv_tramp_start)",
    "movl %cr0, %eax",
    "orl $1, %eax",
    "movl %eax, %cr0",
    "ljmpl *(xhv_tramp_pm32 - xhv_tramp_start)",
    ".code32",
    "xhv_tramp_pm32_code:",
    "movw $0x10, %ax",
    "movw %ax, %ds",
    "movw %ax, %es",
    "movw %ax, %ss",
    "movl %cr4, %eax",
    "orl $0x20, %eax",
    "movl %eax, %cr4",
    "movl (xhv_tramp_cr3 - xhv_tramp_start)(%esi), %eax",
    "movl %eax, %cr3",
    "movl $0xC0000080, %ecx",
    "rdmsr",
    "orl $0x100, %eax",
    "wrmsr",
    "movl %cr0, %eax",
    "orl $0x80000001, %eax",
    "movl %eax, %cr0",
    "ljmpl *(xhv_tramp_lm64 - xhv_tramp_start)(%esi)",
    ".code64",
    "xhv_tramp_lm64_code:",
    "movl %esi, %esi",
    "movl $1, %eax",
    "lock xaddl %eax, (xhv_tramp_count - xhv_tramp_start)(%rsi)",
    "incl %eax",
    "movl %eax, %edi",
    "movl %eax, %edx",
    "shlq $15, %rdx",
    "addq (xhv_tramp_areas - xhv_tramp_start)(%rsi), %rdx",
    "addq $0x8000, %rdx",
    "movq %rdx, %rsp",
    "movq (xhv_tramp_entry - xhv_tramp_start)(%rsi), %rax",
    "jmpq *%rax",
    ".balign 8",
    "xhv_tramp_gdt:",
    ".quad 0",
    ".quad 0x00cf9a000000ffff",
    ".quad 0x00cf92000000ffff",
    ".quad 0x00af9a000000ffff",
    "xhv_tramp_gdtr:",
    ".word 31",
    ".long 0",
    ".balign 8",
    "xhv_tramp_pm32:",
    ".long 0",
    ".word 0x08",
    ".balign 8",
    "xhv_tramp_lm64:",
    ".long 0",
    ".word 0x18",
    ".balign 8",
    "xhv_tramp_cr3:",
    ".long 0",
    "xhv_tramp_count:",
    ".long 0",
    "xhv_tramp_entry:",
    ".quad 0",
    "xhv_tramp_areas:",
    ".quad 0",
    "xhv_tramp_end:",
    options(att_syntax),
);

extern "C" {
    static xhv_tramp_start: u8;
    static xhv_tramp_end: u8;
    static xhv_tramp_gdtr: u8;
    static xhv_tramp_pm32: u8;
    static xhv_tramp_lm64: u8;
    static xhv_tramp_cr3: u8;
    static xhv_tramp_count: u8;
    static xhv_tramp_entry: u8;
    static xhv_tramp_areas: u8;
    static xhv_tramp_pm32_code: u8;
    static xhv_tramp_lm64_code: u8;
}

/// An application processor arrives here from the start code: VMX on, then park as a guest in wait-for-SIPI.
extern "sysv64" fn xhv_ap_main(idx: u64) -> ! {
    let idx = idx as usize;
    unsafe {
        if idx >= MAX_CPUS {
            loop {
                asm!("cli; hlt", options(nomem, nostack));
            }
        }
        if vmx_enter(idx).is_err() {
            loop {
                asm!("cli; hlt", options(nomem, nostack));
            }
        }
        let mut r = Regs { rax: 0, rcx: 0, rdx: 0, rbx: 0, rbp: 0, rsi: 0, rdi: 0, r8: 0, r9: 0, r10: 0, r11: 0, r12: 0, r13: 0, r14: 0, r15: 0 };
        set_init_state(&mut r, true);
        AP_READY.fetch_add(1, SeqCst);
        asm!("vmlaunch", options(noreturn));
    }
}

fn lapic_icr(v: u32) {
    let base = rdmsr(0x1b);
    if base & (1 << 10) != 0 {
        wrmsr(0x830, v as u64); // x2APIC: one write, no delivery status
        return;
    }
    let icr = (base & 0xf_ffff_f000) + 0x300;
    unsafe {
        core::ptr::write_volatile((icr + 0x10) as *mut u32, 0);
        core::ptr::write_volatile(icr as *mut u32, v);
        for _ in 0..1_000_000 {
            if core::ptr::read_volatile(icr as *const u32) & (1 << 12) == 0 {
                break;
            }
        }
    }
}

fn spin_us(tsc_hz: u64, us: u64) {
    let t0 = unsafe { core::arch::x86_64::_rdtsc() };
    while unsafe { core::arch::x86_64::_rdtsc() } - t0 < tsc_hz / 1_000_000 * us {
        core::hint::spin_loop();
    }
}

/// Starts every other CPU into the hypervisor (INIT, SIPI, SIPI to all but self); returns how many arrived.
unsafe fn start_aps(p: &Prep) -> u32 {
    let start = core::ptr::addr_of!(xhv_tramp_start) as u64;
    let len = core::ptr::addr_of!(xhv_tramp_end) as u64 - start;
    let page = p.tramp;
    core::ptr::copy_nonoverlapping(start as *const u8, page as *mut u8, len as usize);
    let off = |sym: *const u8| sym as u64 - start;
    let at = |sym: *const u8| page + off(sym);
    *((at(core::ptr::addr_of!(xhv_tramp_gdtr)) + 2) as *mut u32) = (page + off(core::ptr::addr_of!(xhv_tramp_gdtr)) - 32) as u32;
    *(at(core::ptr::addr_of!(xhv_tramp_pm32)) as *mut u32) = at(core::ptr::addr_of!(xhv_tramp_pm32_code)) as u32;
    *(at(core::ptr::addr_of!(xhv_tramp_lm64)) as *mut u32) = at(core::ptr::addr_of!(xhv_tramp_lm64_code)) as u32;
    *(at(core::ptr::addr_of!(xhv_tramp_cr3)) as *mut u32) = SHARED.host_cr3 as u32;
    *(at(core::ptr::addr_of!(xhv_tramp_count)) as *mut u32) = 0;
    *(at(core::ptr::addr_of!(xhv_tramp_entry)) as *mut u64) = xhv_ap_main as *const () as u64;
    *(at(core::ptr::addr_of!(xhv_tramp_areas)) as *mut u64) = BLOCK + CPU_OFF;
    lapic_icr(0x000c_4500); // INIT, all excluding self
    spin_us(p.tsc_hz, 10_000);
    for _ in 0..2 {
        lapic_icr(0x000c_4600 | (page >> 12) as u32); // SIPI
        spin_us(p.tsc_hz, 200);
    }
    // wait until the count of started CPUs stops growing
    let mut last = 0;
    for _ in 0..50 {
        spin_us(p.tsc_hz, 10_000);
        let n = AP_READY.load(SeqCst);
        if n == last && n > 0 {
            break;
        }
        last = n;
    }
    AP_READY.load(SeqCst)
}

/// After ExitBootServices: marks our memory reserved in the map xnu gets, builds the host and EPT tables, enters
/// VMX on every CPU and starts xnu as a guest on the boot CPU. Returns only when that failed (the caller then
/// hands off natively).
///
/// # Safety
/// Boot services are gone; `mmap` is the copy of the memory map the kernel will read; the other arguments are
/// exactly what `handoff()` would use.
pub unsafe fn launch(
    p: &Prep,
    mmap: &mut [u8],
    desc_size: usize,
    entry: u32,
    bootargs: u32,
    gdtr_pa: u64,
    video: Option<(u64, u32, u32, u32)>,
) -> &'static str {
    FB = video;
    let (img0, img1) = (p.image.0, p.image.0 + p.image.1);
    // this image holds the hypervisor's code: xnu must not reuse its pages
    let mut o = 0;
    while desc_size >= 40 && o + 40 <= mmap.len() {
        let ty = u32::from_le_bytes(mmap[o..o + 4].try_into().unwrap());
        let pa = u64::from_le_bytes(mmap[o + 8..o + 16].try_into().unwrap());
        let n = u64::from_le_bytes(mmap[o + 24..o + 32].try_into().unwrap());
        if (ty == 1 || ty == 2) && pa >= img0 && pa + n * 4096 <= img1 {
            mmap[o..o + 4].copy_from_slice(&0u32.to_le_bytes());
        }
        o += desc_size;
    }
    let lay = &mut *core::ptr::addr_of_mut!(LAYOUT);
    lay.add_efi_map(mmap, desc_size);
    lay.set(p.block, p.block + BLOCK_PAGES as u64 * 4096, Mem::Absent);
    lay.set(img0 & !0xfff, (img1 + 0xfff) & !0xfff, Mem::Absent);
    // the framebuffer: write-back in the EPT so the guest's own PAT choice (write-combining) decides; UC here would
    // force every pixel the software compositor writes to be uncached
    if let Some((fb, stride, _w, h)) = video {
        let end = (fb + stride as u64 * h as u64 * 4 + 0xfff) & !0xfff;
        lay.set(fb & !0xfff, end, Mem::Wb);
    }
    if lay.overflow {
        return "xhv: memory map too fragmented for the layout";
    }
    let b = p.block;
    BLOCK = b;
    let mut bump = Bump { next: b + TABLES_OFF, end: b + BLOCK_PAGES as u64 * 4096 };

    // host page tables: identity, 1 GiB pages when the CPU has them, else 2 MiB pages for the first 64 GiB
    let gb_pages = cpuid(0x8000_0001, 0)[3] & (1 << 26) != 0;
    let pml4 = bump.page().unwrap();
    let pdpt = bump.page().unwrap();
    *(pml4 as *mut u64) = pdpt | 3;
    if gb_pages {
        for i in 0..512u64 {
            *((pdpt + i * 8) as *mut u64) = i << 30 | 0x83;
        }
    } else {
        for i in 0..64u64 {
            let Some(pd) = bump.page() else { return "xhv: no room for host tables" };
            *((pdpt + i * 8) as *mut u64) = pd | 3;
            for j in 0..512u64 {
                *((pd + j * 8) as *mut u64) = (i << 30) + (j << 21) | 0x83;
            }
        }
    }

    // EPT
    let maxphys = (cpuid(0x8000_0008, 0)[0] & 0xff).min(39);
    let ept_gb = rdmsr(x::MSR_VMX_EPT_VPID_CAP) & (1 << 17) != 0;
    let Some((ept_pml4, ept_tables)) = x::build_ept(lay, 1u64 << maxphys, ept_gb, &mut bump) else {
        return "xhv: no room for the EPT tables";
    };
    BUMP = bump;

    // host GDT: null, code64 0x08, data 0x10, then one 16-byte TSS descriptor per CPU from 0x18
    let g = (b + GDT_OFF) as *mut u64;
    *g = 0;
    *g.add(1) = 0x00af_9a00_0000_ffff;
    *g.add(2) = 0x00cf_9200_0000_ffff;
    for i in 0..MAX_CPUS {
        let (t0, t1) = gdt_entry_tss(b + TSS_OFF + i as u64 * 0x80, 0x67);
        *g.add(3 + i * 2) = t0;
        *g.add(4 + i * 2) = t1;
    }
    // host IDT: exceptions print and stop, NMIs are passed on to the guest, the rest is ignored
    for v in 0..256u64 {
        let h = if v == 2 {
            core::ptr::addr_of!(xhv_nmi_stub) as u64
        } else if v < 32 {
            xhv_isr_table[v as usize]
        } else {
            core::ptr::addr_of!(xhv_isr_other) as u64
        };
        let e = (b + IDT_OFF + v * 16) as *mut u64;
        *e = (h & 0xffff) | 0x08 << 16 | 0x8e00u64 << 32 | ((h >> 16) & 0xffff) << 48;
        *e.add(1) = h >> 32;
    }
    // I/O bitmap A: the reset ports, and COM1 when xnu gets an emulated one
    for port in [0x64u64, 0xcf9] {
        *((b + IOA_OFF + port / 8) as *mut u8) |= 1 << (port % 8);
    }
    LINK = p.link;
    EMULATE_COM1 = p.emulate_com1;
    if p.emulate_com1 {
        *((b + IOA_OFF + 0x3f8 / 8) as *mut u8) = 0xff; // 0x3f8-0x3ff
    }

    // what every CPU shares
    let mut cr0: u64;
    let mut cr4: u64;
    asm!("mov {}, cr0", out(reg) cr0);
    asm!("mov {}, cr4", out(reg) cr4);
    cr0 = (cr0 | rdmsr(x::MSR_VMX_CR0_FIXED0)) & rdmsr(x::MSR_VMX_CR0_FIXED1);
    cr4 = (cr4 | rdmsr(x::MSR_VMX_CR4_FIXED0)) & rdmsr(x::MSR_VMX_CR4_FIXED1);
    if cpuid(1, 0)[2] & (1 << 26) != 0 {
        cr4 |= 1 << 18; // OSXSAVE, so XSETBV exits can be carried out here
    }
    // the VMX-preemption timer (pin-based bit 6), saved across exits (exit control bit 22) so it keeps counting
    let (pin, no_timer) = x::adjust(1 << 6, rdmsr(x::MSR_VMX_TRUE_PINBASED));
    let (proc1, _) = x::adjust(x::PROC_SECONDARY | x::PROC_USE_IO_BITMAPS | x::PROC_USE_MSR_BITMAPS, rdmsr(x::MSR_VMX_TRUE_PROCBASED));
    let ept_cap = rdmsr(x::MSR_VMX_EPT_VPID_CAP);
    let vpid_ok = ept_cap & (1 << 32) != 0 && ept_cap & (1 << 42) != 0;
    VPID_ALL = vpid_ok;
    let want2 = x::PROC2_EPT | x::PROC2_UNRESTRICTED | x::PROC2_RDTSCP | x::PROC2_INVPCID | x::PROC2_XSAVES
        | if vpid_ok { x::PROC2_VPID } else { 0 };
    let (proc2, _) = x::adjust(want2, rdmsr(x::MSR_VMX_PROCBASED2));
    let (exitc, no_save) = x::adjust(
        x::EXIT_HOST_64 | x::EXIT_SAVE_PAT | x::EXIT_LOAD_PAT | x::EXIT_SAVE_EFER | x::EXIT_LOAD_EFER | 1 << 22 | 1 << 2,
        rdmsr(x::MSR_VMX_TRUE_EXIT),
    );
    let rate = rdmsr(x::MSR_VMX_MISC) & 0x1f;
    let (timer0, timer_n) = if no_timer == 0 && no_save == 0 {
        (((p.tsc_hz / 1000) >> rate).clamp(1, u32::MAX as u64) as u32, ((p.tsc_hz / 100) >> rate).clamp(1, u32::MAX as u64) as u32)
    } else {
        say("xhv: no VMX-preemption timer: the host cannot stop a running guest\n");
        (0, 0)
    };
    // DR7 and DEBUGCTL switch with the guest (entry bit 2, exit bit 2): the host never sees the guest's breakpoints
    let (entryc, _) = x::adjust(x::ENTRY_LOAD_PAT | x::ENTRY_LOAD_EFER | 1 << 2, rdmsr(x::MSR_VMX_TRUE_ENTRY));
    SHARED = Shared { host_cr3: pml4, cr0, cr4, ept_pml4, pin, proc1, proc2, exitc, entryc, vpid: vpid_ok, timer0, timer_n };

    if let Err(e) = vmx_enter(0) {
        return e;
    }
    let aps = if p.boot_cpu_only { 0 } else { start_aps(p) };

    // guest: what handoff() leaves the CPU in - 32-bit protected mode, paging off, flat segments of the loader's GDT
    let gcr0 = (cr0 & !(1u64 << 31)) | 1;
    vmwrite(x::GUEST_CR0, gcr0);
    vmwrite(x::CR0_SHADOW, gcr0);
    vmwrite(x::GUEST_CR4, rdmsr(x::MSR_VMX_CR4_FIXED0));
    vmwrite(x::CR4_SHADOW, 0);
    vmwrite(x::GUEST_CR3, 0);
    vmwrite(x::GUEST_DR7, 0x400);
    vmwrite(x::GUEST_RFLAGS, 2);
    vmwrite(x::GUEST_RIP, entry as u64);
    vmwrite(x::GUEST_RSP, 0x7000);
    vmwrite(x::GUEST_CS_SEL, 0x08);
    vmwrite(x::GUEST_CS_BASE, 0);
    vmwrite(x::GUEST_CS_LIMIT, 0xffff_ffff);
    vmwrite(x::GUEST_CS_AR, 0xc09b);
    for (sel, base, lim, ar) in [
        (x::GUEST_SS_SEL, x::GUEST_SS_BASE, x::GUEST_SS_LIMIT, x::GUEST_SS_AR),
        (x::GUEST_DS_SEL, x::GUEST_DS_BASE, x::GUEST_DS_LIMIT, x::GUEST_DS_AR),
        (x::GUEST_ES_SEL, x::GUEST_ES_BASE, x::GUEST_ES_LIMIT, x::GUEST_ES_AR),
        (x::GUEST_FS_SEL, x::GUEST_FS_BASE, x::GUEST_FS_LIMIT, x::GUEST_FS_AR),
        (x::GUEST_GS_SEL, x::GUEST_GS_BASE, x::GUEST_GS_LIMIT, x::GUEST_GS_AR),
    ] {
        vmwrite(sel, 0x10);
        vmwrite(base, 0);
        vmwrite(lim, 0xffff_ffff);
        vmwrite(ar, 0xc093);
    }
    vmwrite(x::GUEST_LDTR_SEL, 0);
    vmwrite(x::GUEST_LDTR_BASE, 0);
    vmwrite(x::GUEST_LDTR_LIMIT, 0);
    vmwrite(x::GUEST_LDTR_AR, 1 << 16);
    vmwrite(x::GUEST_TR_SEL, 0);
    vmwrite(x::GUEST_TR_BASE, 0);
    vmwrite(x::GUEST_TR_LIMIT, 0xffff);
    vmwrite(x::GUEST_TR_AR, 0x8b);
    let glimit = *(gdtr_pa as *const u16) as u64;
    let gbase = *((gdtr_pa + 2) as *const u64) & 0xffff_ffff;
    vmwrite(x::GUEST_GDTR_BASE, gbase);
    vmwrite(x::GUEST_GDTR_LIMIT, glimit);
    vmwrite(x::GUEST_IDTR_BASE, 0);
    vmwrite(x::GUEST_IDTR_LIMIT, 0x3ff);
    vmwrite(x::GUEST_EFER, 0);
    vmwrite(x::GUEST_INTERRUPTIBILITY, 0);
    vmwrite(x::GUEST_ACTIVITY, 0);
    vmwrite(x::GUEST_PENDING_DBG, 0);
    if p.test_triple {
        // test only: an exception with an empty IDT cannot be delivered, so the first instruction triple-faults
        vmwrite(x::GUEST_IDTR_LIMIT, 0);
        core::ptr::write_volatile(entry as u64 as *mut [u8; 2], [0x0f, 0x0b]);
        say("xhv: test=triple: ud2 at the kernel entry, empty IDT\n");
    }

    say("xhv: launching the guest:");
    kv("entry", entry as u64);
    kv("aps-in-wait-for-sipi", aps as u64);
    kv("ept-tables", ept_tables as u64);
    kv("layout-ranges", lay.ranges().len() as u64);
    kv("proc", proc1 as u64);
    kv("proc2", proc2 as u64);
    kv("exit", exitc as u64);
    kv("entry-ctls", entryc as u64);
    say("\n");
    GUEST_STARTED.store(true, SeqCst);
    let failed: u8;
    // on success this never comes back: exits run on the hypervisor's own stack (HOST_RSP); most other registers
    // start at zero (rbx and rbp belong to the compiler here)
    asm!(
        "xor ecx, ecx", "xor edx, edx", "xor esi, esi",
        "xor r8d, r8d", "xor r9d, r9d", "xor r10d, r10d", "xor r11d, r11d",
        "vmlaunch",
        "setna {f}",
        f = out(reg_byte) failed,
        in("rax") bootargs as u64,
        in("rdi") bootargs as u64,
        out("rcx") _, out("rdx") _, out("rsi") _,
        out("r8") _, out("r9") _, out("r10") _, out("r11") _,
    );
    let _ = failed;
    say("xhv: VMLAUNCH failed:");
    kv("vm-instruction-error", vmread(x::VM_INSTR_ERROR));
    say("\n");
    dump_and_stop("vmlaunch failed", None)
}
