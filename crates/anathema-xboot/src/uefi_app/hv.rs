//! xhv, the hardware side (`--features hv`): VMX on the boot CPU after ExitBootServices, an identity EPT, and xnu
//! started in VMX non-root at the same 32-bit entry `handoff()` would jump to. Exits are few (CPUID, XSETBV, the
//! VMX-owned CR bits, reset ports); a triple fault, a reset attempt or anything unexpected stops the guest and
//! prints a register dump on COM1 instead of rebooting the machine. Intel SDM vol. 3C is the reference throughout.
//!
//! This first step virtualizes the boot CPU only: xnu starts the other CPUs itself with INIT/SIPI and they run
//! natively. Everything here after `launch` begins runs without boot services and must not allocate.

use super::{com1, com1_hex};
use anathema_xboot::xhv::{self as x, Layout, Mem, TableAlloc};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicBool, Ordering::SeqCst};
use uefi::boot::{self, AllocateType, MemoryType};

const BLOCK_PAGES: usize = 1024; // 4 MiB: host tables, EPT, VMCS, stacks
const STACK_PAGES: u64 = 8;

/// What `prepare` set aside while boot services still ran.
pub struct Prep {
    block: u64,
    image: (u64, u64),
    /// `test=triple` in \\anathema\\xhv: make the guest triple-fault at its first instruction (tests the stop path)
    test_triple: bool,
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

static NMI_PENDING: AtomicBool = AtomicBool::new(false);
static mut LAYOUT: Layout = Layout::new();
static mut VPID_ALL: bool = false;
static mut BLOCK: u64 = 0;
const CTX_OFF: u64 = 0x7000;
const RESULT_OFF: u64 = 0x7800;
/// staging for REQ_MEMWRITE: the data is checked before anything is written
const STAGE_OFF: u64 = 0x10000;
const STAGE_LEN: u64 = 0x10000;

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
    com1(s);
}

fn kv(k: &str, v: u64) {
    com1(" ");
    com1(k);
    com1("=");
    com1_hex(v);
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
    Ok(Prep { block, image: (base as u64, size), test_triple })
}

pub fn describe(p: &Prep) -> alloc::string::String {
    alloc::format!(
        "xhv: ready: {} KiB reserved at {:#x}, image {:#x}+{:#x}; VMX basic {:#x} misc {:#x} ept/vpid {:#x}",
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
    "mov byte ptr [rip + {nmi}], 1",
    "iretq",
    ".global xhv_isr_other",
    "xhv_isr_other:",
    "iretq",
    exit = sym xhv_exit,
    failed = sym xhv_resume_failed,
    nmi = sym NMI_PENDING,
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
    "mov rdi, rsp",
    "and rsp, -16",
    "call {fault}",
    "3: hlt",
    "jmp 3b",
    ".section .rdata",
    ".balign 8",
    ".global xhv_isr_table",
    "xhv_isr_table:",
    ".quad xhv_isr_0", ".quad xhv_isr_1", ".quad xhv_isr_2", ".quad xhv_isr_3", ".quad xhv_isr_4", ".quad xhv_isr_5", ".quad xhv_isr_6", ".quad xhv_isr_7", ".quad xhv_isr_8", ".quad xhv_isr_9", ".quad xhv_isr_10", ".quad xhv_isr_11", ".quad xhv_isr_12", ".quad xhv_isr_13", ".quad xhv_isr_14", ".quad xhv_isr_15", ".quad xhv_isr_16", ".quad xhv_isr_17", ".quad xhv_isr_18", ".quad xhv_isr_19", ".quad xhv_isr_20", ".quad xhv_isr_21", ".quad xhv_isr_22", ".quad xhv_isr_23", ".quad xhv_isr_24", ".quad xhv_isr_25", ".quad xhv_isr_26", ".quad xhv_isr_27", ".quad xhv_isr_28", ".quad xhv_isr_29", ".quad xhv_isr_30", ".quad xhv_isr_31",
    ".text",
    fault = sym xhv_host_fault,
);

extern "sysv64" fn xhv_host_fault(frame: *const u64) -> ! {
    let f = unsafe { core::slice::from_raw_parts(frame, 7) };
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
    say("\nxhv: ==== guest stopped: ");
    say(why);
    say(" ====\nxhv:");
    let reason = vmread(x::EXIT_REASON);
    kv("exit", reason);
    com1(" (");
    com1(x::exit_name(reason as u32));
    com1(")");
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
    say("\nxhv: the machine is held here (no reset). The m1n1 proxy answers on COM1: REQ_BOOT START_HV with the\n");
    say("xhv: context at");
    kv("ctx", ctx);
    say("; tools/xhv/m1n1x/xhv_stop.py reads it. P_REBOOT resets.\n");
    serve(reason as u32, ctx)
}

fn fill_ctx(why: &str, r: Option<&Regs>) -> u64 {
    let pa = unsafe { BLOCK } + CTX_OFF;
    let c = unsafe { &mut *(pa as *mut x::Ctx) };
    *c = x::Ctx::default();
    c.magic = x::CTX_MAGIC;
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

fn uart_put(b: u8) {
    for _ in 0..1_000_000 {
        let st: u8;
        unsafe { asm!("in al, dx", out("al") st, in("dx") 0x3fdu16, options(nomem, nostack)) };
        if st & 0x20 != 0 {
            break;
        }
    }
    unsafe { asm!("out dx, al", in("dx") 0x3f8u16, in("al") b, options(nomem, nostack)) };
}

fn uart_get() -> Option<u8> {
    let st: u8;
    unsafe { asm!("in al, dx", out("al") st, in("dx") 0x3fdu16, options(nomem, nostack)) };
    (st & 1 != 0).then(|| {
        let b: u8;
        unsafe { asm!("in al, dx", out("al") b, in("dx") 0x3f8u16, options(nomem, nostack)) };
        b
    })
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
            0x8100 => (0, ctx),
            0x8101 => (0, reason as u64),
            _ => (-1, 0),
        }
    }
}

/// The stopped guest's proxy: answers the xconsole wake sequence and m1n1 1.9.9 requests on COM1, for ever.
fn serve(reason: u32, ctx: u64) -> ! {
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
            let v = rdmsr(r.rcx as u32);
            r.rax = v & 0xffff_ffff;
            r.rdx = v >> 32;
            skip_instruction();
            Ok(())
        }
        x::EXIT_WRMSR => {
            wrmsr(r.rcx as u32, (r.rdx << 32) | (r.rax & 0xffff_ffff));
            skip_instruction();
            Ok(())
        }
        x::EXIT_GETSEC | x::EXIT_VMCALL | 19..=27 | 50 | 53 | 59 => {
            inject_ud();
            Ok(())
        }
        x::EXIT_TRIPLE_FAULT => Err("triple fault (the machine would have reset here)"),
        x::EXIT_INIT => Err("INIT on the boot CPU (a reset or a CPU restart)"),
        x::EXIT_EPT_VIOLATION => Err("EPT violation (the guest touched memory it may not)"),
        x::EXIT_EPT_MISCONFIG => Err("EPT misconfiguration"),
        x::EXIT_ENTRY_FAIL_GUEST => Err("VM entry failed: invalid guest state"),
        _ => Err("unexpected VM exit"),
    };
    if let Err(why) = res {
        dump_and_stop(why, Some(r));
    }
    // an NMI that arrived while we ran goes to the guest
    if NMI_PENDING.swap(false, SeqCst) && vmread(x::ENTRY_INTR_INFO) & (1 << 31) == 0 {
        vmwrite(x::ENTRY_INTR_INFO, 1 << 31 | 2 << 8 | 2);
    }
}

fn gdt_entry_tss(base: u64, limit: u32) -> (u64, u64) {
    let lo = (limit as u64 & 0xffff)
        | (base & 0xff_ffff) << 16
        | 0x89u64 << 40 // present, 64-bit available TSS
        | ((limit as u64 >> 16) & 0xf) << 48
        | ((base >> 24) & 0xff) << 56;
    (lo, base >> 32)
}

/// After ExitBootServices: marks our memory reserved in the map xnu gets, builds the host and EPT tables, enters
/// VMX and starts xnu as a guest. Returns only when that failed (the caller then hands off natively).
///
/// # Safety
/// Boot services are gone; `mmap` is the copy of the memory map the kernel will read; the other arguments are
/// exactly what `handoff()` would use.
pub unsafe fn launch(p: &Prep, mmap: &mut [u8], desc_size: usize, entry: u32, bootargs: u32, gdtr_pa: u64) -> &'static str {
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
    if lay.overflow {
        return "xhv: memory map too fragmented for the layout";
    }

    // block: 0 gdt+tss, 1 idt, 2 vmxon, 3 vmcs, 4-5 io bitmaps, 6 msr bitmap, 8.. stack, then tables
    let b = p.block;
    BLOCK = b;
    let (gdt, tss, idt, vmxon, vmcs, io_a, io_b, msrbm) = (b, b + 0x100, b + 0x1000, b + 0x2000, b + 0x3000, b + 0x4000, b + 0x5000, b + 0x6000);
    let stack_top = b + 0x8000 + STACK_PAGES * 4096;
    let mut bump = Bump { next: b + STAGE_OFF + STAGE_LEN, end: b + BLOCK_PAGES as u64 * 4096 };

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

    // host GDT: null, code64 0x08, data 0x10, TSS 0x18 (16 bytes)
    let g = gdt as *mut u64;
    *g = 0;
    *g.add(1) = 0x00af_9a00_0000_ffff;
    *g.add(2) = 0x00cf_9200_0000_ffff;
    let (t0, t1) = gdt_entry_tss(tss, 0x67);
    *g.add(3) = t0;
    *g.add(4) = t1;
    // host IDT: exceptions print and stop, NMIs are passed on to the guest, the rest is ignored
    for v in 0..256u64 {
        let h = if v == 2 {
            core::ptr::addr_of!(xhv_nmi_stub) as u64
        } else if v < 32 {
            xhv_isr_table[v as usize]
        } else {
            core::ptr::addr_of!(xhv_isr_other) as u64
        };
        let e = (idt + v * 16) as *mut u64;
        *e = (h & 0xffff) | 0x08 << 16 | 0x8e00u64 << 32 | ((h >> 16) & 0xffff) << 48;
        *e.add(1) = h >> 32;
    }
    let gdtr: [u16; 5] = [5 * 8 - 1, gdt as u16, (gdt >> 16) as u16, (gdt >> 32) as u16, (gdt >> 48) as u16];
    let idtr: [u16; 5] = [256 * 16 - 1, idt as u16, (idt >> 16) as u16, (idt >> 32) as u16, (idt >> 48) as u16];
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
        "mov {t:e}, 0x18",
        "ltr {t:x}",
        "mov cr3, {p}",
        g = in(reg) gdtr.as_ptr(),
        i = in(reg) idtr.as_ptr(),
        p = in(reg) pml4,
        t = out(reg) _,
    );

    // VMX on
    let fc = rdmsr(x::MSR_FEATURE_CONTROL);
    if fc & 1 == 0 {
        wrmsr(x::MSR_FEATURE_CONTROL, fc | 5);
    }
    let mut cr0: u64;
    let mut cr4: u64;
    asm!("mov {}, cr0", out(reg) cr0);
    asm!("mov {}, cr4", out(reg) cr4);
    cr0 = (cr0 | rdmsr(x::MSR_VMX_CR0_FIXED0)) & rdmsr(x::MSR_VMX_CR0_FIXED1);
    cr4 = (cr4 | rdmsr(x::MSR_VMX_CR4_FIXED0)) & rdmsr(x::MSR_VMX_CR4_FIXED1);
    if cpuid(1, 0)[2] & (1 << 26) != 0 {
        cr4 |= 1 << 18; // OSXSAVE, so XSETBV exits can be carried out here
    }
    asm!("mov cr0, {}", in(reg) cr0);
    asm!("mov cr4, {}", in(reg) cr4);
    let rev = rdmsr(x::MSR_VMX_BASIC) & 0x7fff_ffff;
    *(vmxon as *mut u32) = rev as u32;
    *(vmcs as *mut u32) = rev as u32;
    let ok: u8;
    asm!("vmxon [{}]", "setna {}", in(reg) &vmxon, out(reg_byte) ok);
    if ok != 0 {
        return "xhv: VMXON failed";
    }
    let (c, l): (u8, u8);
    asm!("vmclear [{}]", "setna {}", in(reg) &vmcs, out(reg_byte) c);
    asm!("vmptrld [{}]", "setna {}", in(reg) &vmcs, out(reg_byte) l);
    if c != 0 || l != 0 {
        asm!("vmxoff");
        return "xhv: VMCLEAR/VMPTRLD failed";
    }

    // controls
    let (pin, _) = x::adjust(0, rdmsr(x::MSR_VMX_TRUE_PINBASED));
    let (proc1, _) = x::adjust(x::PROC_SECONDARY | x::PROC_USE_IO_BITMAPS | x::PROC_USE_MSR_BITMAPS, rdmsr(x::MSR_VMX_TRUE_PROCBASED));
    let ept_cap = rdmsr(x::MSR_VMX_EPT_VPID_CAP);
    let vpid_ok = ept_cap & (1 << 32) != 0 && ept_cap & (1 << 42) != 0;
    VPID_ALL = vpid_ok;
    let want2 = x::PROC2_EPT | x::PROC2_UNRESTRICTED | x::PROC2_RDTSCP | x::PROC2_INVPCID | x::PROC2_XSAVES
        | if vpid_ok { x::PROC2_VPID } else { 0 };
    let (proc2, _) = x::adjust(want2, rdmsr(x::MSR_VMX_PROCBASED2));
    let (exitc, _) = x::adjust(
        x::EXIT_HOST_64 | x::EXIT_SAVE_PAT | x::EXIT_LOAD_PAT | x::EXIT_SAVE_EFER | x::EXIT_LOAD_EFER,
        rdmsr(x::MSR_VMX_TRUE_EXIT),
    );
    let (entryc, _) = x::adjust(x::ENTRY_LOAD_PAT | x::ENTRY_LOAD_EFER, rdmsr(x::MSR_VMX_TRUE_ENTRY));
    vmwrite(x::PIN_CTLS, pin as u64);
    vmwrite(x::PROC_CTLS, proc1 as u64);
    vmwrite(x::PROC_CTLS2, proc2 as u64);
    vmwrite(x::EXIT_CTLS, exitc as u64);
    vmwrite(x::ENTRY_CTLS, entryc as u64);
    vmwrite(x::EXCEPTION_BITMAP, 0);
    vmwrite(x::CR3_TARGET_COUNT, 0);
    vmwrite(x::EXIT_MSR_STORE_COUNT, 0);
    vmwrite(x::EXIT_MSR_LOAD_COUNT, 0);
    vmwrite(x::ENTRY_MSR_LOAD_COUNT, 0);
    vmwrite(x::ENTRY_INTR_INFO, 0);
    // I/O bitmap A: the reset ports
    for port in [0x64u64, 0xcf9] {
        *((io_a + port / 8) as *mut u8) |= 1 << (port % 8);
    }
    vmwrite(x::IO_BITMAP_A, io_a);
    vmwrite(x::IO_BITMAP_B, io_b);
    vmwrite(x::MSR_BITMAP, msrbm);
    vmwrite(x::EPT_POINTER, ept_pml4 | 3 << 3 | 6);
    if vpid_ok {
        vmwrite(x::VPID, 1);
    }
    vmwrite(x::VMCS_LINK_PTR, u64::MAX);

    // host state
    let hcr3: u64;
    asm!("mov {}, cr3", out(reg) hcr3);
    vmwrite(x::HOST_CR0, cr0);
    vmwrite(x::HOST_CR3, hcr3);
    vmwrite(x::HOST_CR4, cr4);
    vmwrite(x::HOST_CS_SEL, 0x08);
    for f in [x::HOST_SS_SEL, x::HOST_DS_SEL, x::HOST_ES_SEL, x::HOST_FS_SEL, x::HOST_GS_SEL] {
        vmwrite(f, 0x10);
    }
    vmwrite(x::HOST_TR_SEL, 0x18);
    vmwrite(x::HOST_FS_BASE, 0);
    vmwrite(x::HOST_GS_BASE, 0);
    vmwrite(x::HOST_TR_BASE, tss);
    vmwrite(x::HOST_GDTR_BASE, gdt);
    vmwrite(x::HOST_IDTR_BASE, idt);
    vmwrite(x::HOST_SYSENTER_CS, 0);
    vmwrite(x::HOST_SYSENTER_ESP, 0);
    vmwrite(x::HOST_SYSENTER_EIP, 0);
    vmwrite(x::HOST_PAT, rdmsr(0x277));
    vmwrite(x::HOST_EFER, rdmsr(0xc000_0080));
    vmwrite(x::HOST_RSP, stack_top);
    vmwrite(x::HOST_RIP, core::ptr::addr_of!(xhv_exit_stub) as u64);

    // guest: what handoff() leaves the CPU in - 32-bit protected mode, paging off, flat segments of the loader's GDT
    let gcr0 = (cr0 & !(1u64 << 31)) | 1;
    vmwrite(x::GUEST_CR0, gcr0);
    vmwrite(x::CR0_SHADOW, gcr0);
    vmwrite(x::CR0_MASK, 1 << 5); // NE: VMX needs it set; the guest sees its own value
    let gcr4 = rdmsr(x::MSR_VMX_CR4_FIXED0);
    vmwrite(x::GUEST_CR4, gcr4);
    vmwrite(x::CR4_SHADOW, 0);
    vmwrite(x::CR4_MASK, 1 << 13); // VMXE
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
    vmwrite(x::GUEST_DEBUGCTL, 0);
    vmwrite(x::GUEST_PAT, rdmsr(0x277));
    vmwrite(x::GUEST_EFER, 0);
    vmwrite(x::GUEST_SYSENTER_CS, 0);
    vmwrite(x::GUEST_SYSENTER_ESP, 0);
    vmwrite(x::GUEST_SYSENTER_EIP, 0);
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
    kv("ept-tables", ept_tables as u64);
    kv("layout-ranges", lay.ranges().len() as u64);
    kv("proc", proc1 as u64);
    kv("proc2", proc2 as u64);
    kv("exit", exitc as u64);
    kv("entry-ctls", entryc as u64);
    say("\n");
    let failed: u8;
    // on success this never comes back: exits run on the hypervisor's own stack (HOST_RSP)
    asm!(
        "vmlaunch",
        "setna {f}",
        f = out(reg_byte) failed,
        in("rax") bootargs as u64,
        in("rdi") bootargs as u64,
    );
    let _ = failed;
    say("xhv: VMLAUNCH failed:");
    kv("vm-instruction-error", vmread(x::VM_INSTR_ERROR));
    say("\n");
    dump_and_stop("vmlaunch failed", None)
}
