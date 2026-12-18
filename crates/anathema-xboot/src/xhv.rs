//! xhv, the lab's thin hypervisor (`--features hv`): the parts that need no hardware, so they can be tested on the
//! host. VMCS field encodings and control adjustment follow the Intel SDM (vol. 3C, appendix B and section 25-27);
//! the EPT builder makes an identity map of guest-physical memory with the largest pages a range allows.

// VMCS field encodings (SDM appendix B)
pub const VPID: u32 = 0x0000;
pub const GUEST_ES_SEL: u32 = 0x0800;
pub const GUEST_CS_SEL: u32 = 0x0802;
pub const GUEST_SS_SEL: u32 = 0x0804;
pub const GUEST_DS_SEL: u32 = 0x0806;
pub const GUEST_FS_SEL: u32 = 0x0808;
pub const GUEST_GS_SEL: u32 = 0x080a;
pub const GUEST_LDTR_SEL: u32 = 0x080c;
pub const GUEST_TR_SEL: u32 = 0x080e;
pub const HOST_ES_SEL: u32 = 0x0c00;
pub const HOST_CS_SEL: u32 = 0x0c02;
pub const HOST_SS_SEL: u32 = 0x0c04;
pub const HOST_DS_SEL: u32 = 0x0c06;
pub const HOST_FS_SEL: u32 = 0x0c08;
pub const HOST_GS_SEL: u32 = 0x0c0a;
pub const HOST_TR_SEL: u32 = 0x0c0c;
pub const IO_BITMAP_A: u32 = 0x2000;
pub const IO_BITMAP_B: u32 = 0x2002;
pub const MSR_BITMAP: u32 = 0x2004;
pub const EPT_POINTER: u32 = 0x201a;
pub const GUEST_PHYS_ADDR: u32 = 0x2400;
pub const VMCS_LINK_PTR: u32 = 0x2800;
pub const GUEST_DEBUGCTL: u32 = 0x2802;
pub const GUEST_PAT: u32 = 0x2804;
pub const GUEST_EFER: u32 = 0x2806;
pub const HOST_PAT: u32 = 0x2c00;
pub const HOST_EFER: u32 = 0x2c02;
pub const PIN_CTLS: u32 = 0x4000;
pub const PROC_CTLS: u32 = 0x4002;
pub const EXCEPTION_BITMAP: u32 = 0x4004;
pub const CR3_TARGET_COUNT: u32 = 0x400a;
pub const EXIT_CTLS: u32 = 0x400c;
pub const EXIT_MSR_STORE_COUNT: u32 = 0x400e;
pub const EXIT_MSR_LOAD_COUNT: u32 = 0x4010;
pub const ENTRY_CTLS: u32 = 0x4012;
pub const ENTRY_MSR_LOAD_COUNT: u32 = 0x4014;
pub const ENTRY_INTR_INFO: u32 = 0x4016;
pub const ENTRY_EXC_ERRCODE: u32 = 0x4018;
pub const ENTRY_INSTR_LEN: u32 = 0x401a;
pub const PROC_CTLS2: u32 = 0x401e;
pub const VM_INSTR_ERROR: u32 = 0x4400;
pub const EXIT_REASON: u32 = 0x4402;
pub const EXIT_INTR_INFO: u32 = 0x4404;
pub const EXIT_INTR_ERRCODE: u32 = 0x4406;
pub const IDT_VECTORING_INFO: u32 = 0x4408;
pub const IDT_VECTORING_ERRCODE: u32 = 0x440a;
pub const EXIT_INSTR_LEN: u32 = 0x440c;
pub const EXIT_INSTR_INFO: u32 = 0x440e;
pub const GUEST_ES_LIMIT: u32 = 0x4800;
pub const GUEST_CS_LIMIT: u32 = 0x4802;
pub const GUEST_SS_LIMIT: u32 = 0x4804;
pub const GUEST_DS_LIMIT: u32 = 0x4806;
pub const GUEST_FS_LIMIT: u32 = 0x4808;
pub const GUEST_GS_LIMIT: u32 = 0x480a;
pub const GUEST_LDTR_LIMIT: u32 = 0x480c;
pub const GUEST_TR_LIMIT: u32 = 0x480e;
pub const GUEST_GDTR_LIMIT: u32 = 0x4810;
pub const GUEST_IDTR_LIMIT: u32 = 0x4812;
pub const GUEST_ES_AR: u32 = 0x4814;
pub const GUEST_CS_AR: u32 = 0x4816;
pub const GUEST_SS_AR: u32 = 0x4818;
pub const GUEST_DS_AR: u32 = 0x481a;
pub const GUEST_FS_AR: u32 = 0x481c;
pub const GUEST_GS_AR: u32 = 0x481e;
pub const GUEST_LDTR_AR: u32 = 0x4820;
pub const GUEST_TR_AR: u32 = 0x4822;
pub const GUEST_INTERRUPTIBILITY: u32 = 0x4824;
pub const GUEST_ACTIVITY: u32 = 0x4826;
pub const GUEST_SYSENTER_CS: u32 = 0x482a;
pub const PREEMPT_TIMER: u32 = 0x482e;
pub const HOST_SYSENTER_CS: u32 = 0x4c00;
pub const CR0_MASK: u32 = 0x6000;
pub const CR4_MASK: u32 = 0x6002;
pub const CR0_SHADOW: u32 = 0x6004;
pub const CR4_SHADOW: u32 = 0x6006;
pub const EXIT_QUAL: u32 = 0x6400;
pub const GUEST_LINEAR_ADDR: u32 = 0x640a;
pub const GUEST_CR0: u32 = 0x6800;
pub const GUEST_CR3: u32 = 0x6802;
pub const GUEST_CR4: u32 = 0x6804;
pub const GUEST_ES_BASE: u32 = 0x6806;
pub const GUEST_CS_BASE: u32 = 0x6808;
pub const GUEST_SS_BASE: u32 = 0x680a;
pub const GUEST_DS_BASE: u32 = 0x680c;
pub const GUEST_FS_BASE: u32 = 0x680e;
pub const GUEST_GS_BASE: u32 = 0x6810;
pub const GUEST_LDTR_BASE: u32 = 0x6812;
pub const GUEST_TR_BASE: u32 = 0x6814;
pub const GUEST_GDTR_BASE: u32 = 0x6816;
pub const GUEST_IDTR_BASE: u32 = 0x6818;
pub const GUEST_DR7: u32 = 0x681a;
pub const GUEST_RSP: u32 = 0x681c;
pub const GUEST_RIP: u32 = 0x681e;
pub const GUEST_RFLAGS: u32 = 0x6820;
pub const GUEST_PENDING_DBG: u32 = 0x6822;
pub const GUEST_SYSENTER_ESP: u32 = 0x6824;
pub const GUEST_SYSENTER_EIP: u32 = 0x6826;
pub const HOST_CR0: u32 = 0x6c00;
pub const HOST_CR3: u32 = 0x6c02;
pub const HOST_CR4: u32 = 0x6c04;
pub const HOST_FS_BASE: u32 = 0x6c06;
pub const HOST_GS_BASE: u32 = 0x6c08;
pub const HOST_TR_BASE: u32 = 0x6c0a;
pub const HOST_GDTR_BASE: u32 = 0x6c0c;
pub const HOST_IDTR_BASE: u32 = 0x6c0e;
pub const HOST_SYSENTER_ESP: u32 = 0x6c10;
pub const HOST_SYSENTER_EIP: u32 = 0x6c12;
pub const HOST_RSP: u32 = 0x6c14;
pub const HOST_RIP: u32 = 0x6c16;

// capability MSRs
pub const MSR_FEATURE_CONTROL: u32 = 0x3a;
pub const MSR_VMX_BASIC: u32 = 0x480;
pub const MSR_VMX_MISC: u32 = 0x485;
pub const MSR_VMX_CR0_FIXED0: u32 = 0x486;
pub const MSR_VMX_CR0_FIXED1: u32 = 0x487;
pub const MSR_VMX_CR4_FIXED0: u32 = 0x488;
pub const MSR_VMX_CR4_FIXED1: u32 = 0x489;
pub const MSR_VMX_PROCBASED2: u32 = 0x48b;
pub const MSR_VMX_EPT_VPID_CAP: u32 = 0x48c;
pub const MSR_VMX_TRUE_PINBASED: u32 = 0x48d;
pub const MSR_VMX_TRUE_PROCBASED: u32 = 0x48e;
pub const MSR_VMX_TRUE_EXIT: u32 = 0x48f;
pub const MSR_VMX_TRUE_ENTRY: u32 = 0x490;

// control bits
pub const PROC_USE_IO_BITMAPS: u32 = 1 << 25;
pub const PROC_USE_MSR_BITMAPS: u32 = 1 << 28;
pub const PROC_SECONDARY: u32 = 1 << 31;
pub const PROC2_EPT: u32 = 1 << 1;
pub const PROC2_RDTSCP: u32 = 1 << 3;
pub const PROC2_VPID: u32 = 1 << 5;
pub const PROC2_UNRESTRICTED: u32 = 1 << 7;
pub const PROC2_INVPCID: u32 = 1 << 12;
pub const PROC2_XSAVES: u32 = 1 << 20;
pub const EXIT_HOST_64: u32 = 1 << 9;
pub const EXIT_SAVE_PAT: u32 = 1 << 18;
pub const EXIT_LOAD_PAT: u32 = 1 << 19;
pub const EXIT_SAVE_EFER: u32 = 1 << 20;
pub const EXIT_LOAD_EFER: u32 = 1 << 21;
pub const ENTRY_IA32E: u32 = 1 << 9;
pub const ENTRY_LOAD_PAT: u32 = 1 << 14;
pub const ENTRY_LOAD_EFER: u32 = 1 << 15;

// exit reasons (SDM appendix C)
pub const EXIT_EXCEPTION_NMI: u32 = 0;
pub const EXIT_EXTERNAL_INT: u32 = 1;
pub const EXIT_TRIPLE_FAULT: u32 = 2;
pub const EXIT_INIT: u32 = 3;
pub const EXIT_SIPI: u32 = 4;
pub const EXIT_CPUID: u32 = 10;
pub const EXIT_GETSEC: u32 = 11;
pub const EXIT_HLT: u32 = 12;
pub const EXIT_INVD: u32 = 13;
pub const EXIT_VMCALL: u32 = 18;
pub const EXIT_CR_ACCESS: u32 = 28;
pub const EXIT_IO: u32 = 30;
pub const EXIT_RDMSR: u32 = 31;
pub const EXIT_WRMSR: u32 = 32;
pub const EXIT_ENTRY_FAIL_GUEST: u32 = 33;
pub const EXIT_ENTRY_FAIL_MSR: u32 = 34;
pub const EXIT_EPT_VIOLATION: u32 = 48;
pub const EXIT_EPT_MISCONFIG: u32 = 49;
pub const EXIT_PREEMPT_TIMER: u32 = 52;
pub const EXIT_XSETBV: u32 = 55;

pub fn exit_name(r: u32) -> &'static str {
    match r & 0xffff {
        0 => "exception or NMI",
        1 => "external interrupt",
        2 => "triple fault",
        3 => "INIT",
        4 => "SIPI",
        10 => "CPUID",
        11 => "GETSEC",
        12 => "HLT",
        13 => "INVD",
        18 => "VMCALL",
        19..=27 | 50 | 53 => "VMX instruction",
        28 => "CR access",
        30 => "I/O",
        31 => "RDMSR",
        32 => "WRMSR",
        33 => "VM entry: invalid guest state",
        34 => "VM entry: MSR loading",
        41 => "machine check on VM entry",
        48 => "EPT violation",
        49 => "EPT misconfiguration",
        52 => "preemption timer",
        55 => "XSETBV",
        _ => "other",
    }
}

/// A control value the CPU accepts: bits the capability MSR says must be 1 set, bits it does not allow cleared.
/// Returns (value, wanted bits that were dropped).
pub fn adjust(want: u32, cap: u64) -> (u32, u32) {
    let must = cap as u32;
    let may = (cap >> 32) as u32;
    let v = (want | must) & may;
    (v, want & !may)
}

// ---------------------------------------------------------------- EPT

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mem {
    /// Not mapped: any guest access is an EPT violation.
    Absent,
    Uc,
    Wb,
}

const MT_UC: u64 = 0;
const MT_WB: u64 = 6;

/// How many ranges a layout holds; a UEFI memory map has a few hundred entries at most, and neighbours of the same
/// type are merged.
pub const MAX_RANGES: usize = 512;

/// Guest-physical layout: sorted, non-overlapping [start, end) ranges, everything else uncached. Fixed size: it is
/// built after ExitBootServices, when nothing may allocate.
#[derive(Clone, Debug)]
pub struct Layout {
    r: [(u64, u64, Mem); MAX_RANGES],
    n: usize,
    /// A `set` did not fit; the layout is incomplete and must not be used.
    pub overflow: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self::new()
    }
}

impl Layout {
    pub const fn new() -> Layout {
        Layout { r: [(0, 0, Mem::Uc); MAX_RANGES], n: 0, overflow: false }
    }

    pub fn ranges(&self) -> &[(u64, u64, Mem)] {
        &self.r[..self.n]
    }

    fn push(out: &mut [(u64, u64, Mem); MAX_RANGES], k: &mut usize, v: (u64, u64, Mem)) -> bool {
        if v.1 <= v.0 {
            return true;
        }
        if *k > 0 && out[*k - 1].1 == v.0 && out[*k - 1].2 == v.2 {
            out[*k - 1].1 = v.1;
            return true;
        }
        if *k == MAX_RANGES {
            return false;
        }
        out[*k] = v;
        *k += 1;
        true
    }

    /// Sets [start, end) to `m`, replacing what was there.
    pub fn set(&mut self, start: u64, end: u64, m: Mem) {
        if end <= start {
            return;
        }
        let mut out = [(0u64, 0u64, Mem::Uc); MAX_RANGES];
        let mut k = 0;
        let mut ok = true;
        // what lies below `start` (whole ranges and the left parts of overlapping ones), the new range, then what
        // lies above `end`: the input is sorted and disjoint, so the output is too
        for i in 0..self.n {
            let (s, e, t) = self.r[i];
            if s < start {
                ok &= Self::push(&mut out, &mut k, (s, e.min(start), t));
            }
        }
        ok &= Self::push(&mut out, &mut k, (start, end, m));
        for i in 0..self.n {
            let (s, e, t) = self.r[i];
            if e > end {
                ok &= Self::push(&mut out, &mut k, (s.max(end), e, t));
            }
        }
        self.r = out;
        self.n = k;
        self.overflow |= !ok;
    }

    /// The memory type all of [start, start+len) has, or None if it is mixed.
    pub fn uniform(&self, start: u64, len: u64) -> Option<Mem> {
        let end = start + len;
        let mut at = start;
        let mut kind: Option<Mem> = None;
        for &(s, e, k) in self.ranges() {
            if e <= at {
                continue;
            }
            if s >= end {
                break;
            }
            if s > at {
                // a gap (uncached) before this range
                match kind {
                    None => kind = Some(Mem::Uc),
                    Some(Mem::Uc) => {}
                    _ => return None,
                }
            }
            match kind {
                None => kind = Some(k),
                Some(x) if x == k => {}
                _ => return None,
            }
            at = e;
            if at >= end {
                return kind;
            }
        }
        match kind {
            None | Some(Mem::Uc) => Some(Mem::Uc),
            _ => None,
        }
    }

    /// Adds a UEFI memory map (raw descriptors): memory with the write-back attribute is WB, the rest UC.
    pub fn add_efi_map(&mut self, raw: &[u8], desc_size: usize) {
        let mut o = 0;
        while desc_size >= 40 && o + 40 <= raw.len() {
            let ty = u32::from_le_bytes(raw[o..o + 4].try_into().unwrap());
            let pa = u64::from_le_bytes(raw[o + 8..o + 16].try_into().unwrap());
            let pages = u64::from_le_bytes(raw[o + 24..o + 32].try_into().unwrap());
            let attr = u64::from_le_bytes(raw[o + 32..o + 40].try_into().unwrap());
            // memory-mapped I/O (11, 12) is always uncached; everything the firmware says can be write-back is
            let wb = attr & 0x8 != 0 && ty != 11 && ty != 12;
            self.set(pa, pa + pages * 4096, if wb { Mem::Wb } else { Mem::Uc });
            o += desc_size;
        }
        // the legacy VGA window is never RAM
        self.set(0xa0000, 0xc0000, Mem::Uc);
    }
}

/// Where EPT tables live: hands out zeroed 4 KiB tables and gives access to them by physical address.
pub trait TableAlloc {
    fn alloc(&mut self) -> Option<u64>;
    fn table(&mut self, pa: u64) -> &mut [u64; 512];
}

fn leaf(pa: u64, m: Mem, large: bool) -> u64 {
    match m {
        Mem::Absent => 0,
        Mem::Uc => pa | 7 | MT_UC << 3 | (large as u64) << 7,
        Mem::Wb => pa | 7 | MT_WB << 3 | (large as u64) << 7,
    }
}

/// An identity EPT for [0, top): 1 GiB pages where a whole gigabyte has one type (if `gb_pages`), else 2 MiB, else
/// 4 KiB. Returns the PML4's address and the number of tables used, or None when the allocator ran out.
pub fn build_ept(l: &Layout, top: u64, gb_pages: bool, a: &mut dyn TableAlloc) -> Option<(u64, usize)> {
    const GB: u64 = 1 << 30;
    const MB2: u64 = 2 << 20;
    let mut used = 1;
    let pml4 = a.alloc()?;
    let top = top.min(512 * 512 * GB);
    let mut gb = 0u64;
    while gb * GB < top {
        let pml4i = (gb / 512) as usize;
        if a.table(pml4)[pml4i] == 0 {
            let p = a.alloc()?;
            used += 1;
            a.table(pml4)[pml4i] = p | 7;
        }
        let pdpt = a.table(pml4)[pml4i] & !0xfff;
        let base = gb * GB;
        let e = match l.uniform(base, GB) {
            Some(m) if gb_pages => leaf(base, m, true),
            _ => {
                let pd = a.alloc()?;
                used += 1;
                for i in 0..512u64 {
                    let b2 = base + i * MB2;
                    let e2 = match l.uniform(b2, MB2) {
                        Some(m) => leaf(b2, m, true),
                        None => {
                            let pt = a.alloc()?;
                            used += 1;
                            for j in 0..512u64 {
                                let b4 = b2 + j * 4096;
                                let m = l.uniform(b4, 4096).unwrap_or(Mem::Uc);
                                a.table(pt)[j as usize] = leaf(b4, m, false);
                            }
                            pt | 7
                        }
                    };
                    a.table(pd)[i as usize] = e2;
                }
                pd | 7
            }
        };
        a.table(pdpt)[(gb % 512) as usize] = e;
        gb += 1;
    }
    Some((pml4, used))
}

/// Walks an EPT built by `build_ept`: (host physical address, memory type) of a guest-physical address.
pub fn ept_lookup(a: &mut dyn TableAlloc, pml4: u64, gpa: u64) -> Option<(u64, u64)> {
    let mut t = pml4;
    for (level, shift) in [(4, 39u32), (3, 30), (2, 21), (1, 12)] {
        let e = a.table(t)[((gpa >> shift) & 511) as usize];
        if e & 7 == 0 {
            return None;
        }
        if level == 1 || (level < 4 && e & (1 << 7) != 0) {
            let mask = (1u64 << shift) - 1;
            return Some(((e & 0x000f_ffff_ffff_f000 & !mask) | (gpa & mask), (e >> 3) & 7));
        }
        t = e & 0x000f_ffff_ffff_f000;
    }
    None
}

/// The guest's view of CPUID: VMX hidden (leaf 1 ECX bit 5), so the guest never tries VMXON under us.
pub fn filter_cpuid(leaf: u32, regs: [u32; 4]) -> [u32; 4] {
    let mut r = regs;
    if leaf == 1 {
        r[2] &= !(1 << 5);
    }
    r
}

/// What a stopped guest looked like, at a fixed place in the hypervisor's memory; the host reads it with
/// REQ_MEMREAD after a REQ_BOOT(START_HV, exit reason, address of this). All u64, little-endian; tools/xhv/m1n1x
/// decodes it by these names in this order.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    /// b"XHVCTX01"
    pub magic: u64,
    pub cpu: u64,
    pub exit_reason: u64,
    pub exit_qual: u64,
    pub guest_phys: u64,
    pub guest_linear: u64,
    /// rax rcx rdx rbx rsp rbp rsi rdi r8-r15, in the CPU's register-number order
    pub gpr: [u64; 16],
    pub rip: u64,
    pub rflags: u64,
    pub cr0: u64,
    pub cr2: u64,
    pub cr3: u64,
    pub cr4: u64,
    pub efer: u64,
    pub dr7: u64,
    /// es cs ss ds fs gs ldtr tr: selector, base, limit, access rights
    pub seg: [[u64; 4]; 8],
    pub gdtr: [u64; 2],
    pub idtr: [u64; 2],
    pub idt_vectoring: [u64; 2],
    pub exit_intr: [u64; 2],
    pub interruptibility: u64,
    pub activity: u64,
    pub instr_len: u64,
    pub entry_ctls: u64,
    pub tsc: u64,
    /// xboot's log area: physical address, header, kernel log ring, panic buffer and kprintf ring lengths
    pub log_area: [u64; 5],
    /// why the guest was stopped, NUL-padded text
    pub why: [u8; 64],
}

impl Default for Ctx {
    fn default() -> Self {
        // all zero is a valid Ctx: plain integers only
        unsafe { core::mem::zeroed() }
    }
}

pub const CTX_MAGIC: u64 = u64::from_le_bytes(*b"XHVCTX01");

/// A guest virtual address to guest physical, by walking the guest's own page tables (4-level long mode; with
/// paging off the address is physical). `read` fetches a u64 of guest-physical memory.
pub fn translate(read: &dyn Fn(u64) -> Option<u64>, cr0: u64, cr3: u64, efer: u64, va: u64) -> Option<u64> {
    if cr0 & (1 << 31) == 0 {
        return Some(va);
    }
    if efer & (1 << 10) == 0 {
        return None; // 32-bit paging: xnu never runs like that past its first instructions
    }
    const ADDR: u64 = 0x000f_ffff_ffff_f000;
    let mut table = cr3 & ADDR;
    for (level, shift) in [(4, 39u32), (3, 30), (2, 21), (1, 12)] {
        let e = read(table + ((va >> shift) & 511) * 8)?;
        if e & 1 == 0 {
            return None;
        }
        if level == 1 || ((level == 3 || level == 2) && e & (1 << 7) != 0) {
            let mask = (1u64 << shift) - 1;
            return Some((e & ADDR & !mask) | (va & mask));
        }
        table = e & ADDR;
    }
    None
}

/// One faulting MOV, decoded only far enough to emulate an MMIO access (owner-approved run-time decoding of the
/// single faulting instruction; nothing is listed or stored): direction, size, the register or immediate involved,
/// and the instruction's length. Covers the forms compilers emit for device registers: MOV r/m,r and r,r/m (8/16/32/
/// 64-bit), MOV r/m,imm (8/32), MOVZX/MOVSX r,m8/m16. Anything else is None (the hypervisor then stops the guest).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mov {
    pub store: bool,
    /// access size in bytes
    pub size: u8,
    /// register number 0-15 (rax rcx rdx rbx rsp rbp rsi rdi r8-r15); for loads the destination
    pub reg: u8,
    /// AH/CH/DH/BH: byte 1 of register reg-4 (8-bit forms without REX)
    pub high8: bool,
    /// MOV r/m, imm: the immediate (sign-extended to 64 bits for the 32-bit form)
    pub imm: Option<u64>,
    /// loads: destination width when it differs from `size` (MOVZX/MOVSX), else 0
    pub dest_size: u8,
    pub sign_extend: bool,
    pub len: u8,
}

pub fn decode_mov(b: &[u8]) -> Option<Mov> {
    let mut i = 0;
    let mut opsize16 = false;
    let mut rex = 0u8;
    while i < b.len().min(14) {
        match b[i] {
            0x66 => opsize16 = true,
            0x67 | 0x2e | 0x36 | 0x3e | 0x26 | 0x64 | 0x65 => {}
            _ => break,
        }
        i += 1;
    }
    if let Some(&r) = b.get(i) {
        if (0x40..=0x4f).contains(&r) {
            rex = r;
            i += 1;
        }
    }
    let w = rex & 8 != 0;
    let full = if w { 8 } else if opsize16 { 2 } else { 4 };
    let op = *b.get(i)?;
    i += 1;
    let (store, size, imm_len, two, sx) = match op {
        0x88 => (true, 1, 0, false, false),
        0x89 => (true, full, 0, false, false),
        0x8a => (false, 1, 0, false, false),
        0x8b => (false, full, 0, false, false),
        0xc6 => (true, 1, 1, false, false),
        0xc7 => (true, full, if opsize16 { 2 } else { 4 }, false, false),
        0x0f => {
            let o2 = *b.get(i)?;
            i += 1;
            match o2 {
                0xb6 => (false, 1, 0, true, false),
                0xb7 => (false, 2, 0, true, false),
                0xbe => (false, 1, 0, true, true),
                0xbf => (false, 2, 0, true, true),
                _ => return None,
            }
        }
        _ => return None,
    };
    let modrm = *b.get(i)?;
    i += 1;
    let (md, regf, rm) = (modrm >> 6, (modrm >> 3) & 7, modrm & 7);
    if md == 3 {
        return None; // register to register: not a memory access
    }
    if (op == 0xc6 || op == 0xc7) && regf != 0 {
        return None;
    }
    if rm == 4 {
        let sib = *b.get(i)?;
        i += 1;
        if md == 0 && sib & 7 == 5 {
            i += 4;
        }
    }
    match md {
        0 if rm == 5 => i += 4,
        1 => i += 1,
        2 => i += 4,
        _ => {}
    }
    let imm = if imm_len > 0 {
        let bytes = b.get(i..i + imm_len)?;
        i += imm_len;
        Some(match imm_len {
            1 => bytes[0] as u64,
            2 => u16::from_le_bytes([bytes[0], bytes[1]]) as u64,
            _ => {
                let v = i32::from_le_bytes(bytes.try_into().ok()?) as i64 as u64;
                if size == 4 { v & 0xffff_ffff } else { v }
            }
        })
    } else {
        None
    };
    if i > 15 || i > b.len() {
        return None;
    }
    let reg = regf | if rex & 4 != 0 { 8 } else { 0 };
    let high8 = size == 1 && !two && rex == 0 && regf >= 4 && imm.is_none();
    let dest_size = if two { full.max(2) } else { 0 };
    Some(Mov { store, size, reg: if high8 { regf - 4 } else { reg }, high8, imm, dest_size, sign_extend: sx, len: i as u8 })
}

/// A load's result merged into the old register value the way the CPU would (32-bit writes clear the upper half,
/// 8/16-bit writes keep the rest).
pub fn merge_load(old: u64, m: &Mov, raw: u64) -> u64 {
    let v = if m.sign_extend {
        match m.size {
            1 => raw as u8 as i8 as i64 as u64,
            _ => raw as u16 as i16 as i64 as u64,
        }
    } else {
        raw
    };
    let width = if m.dest_size != 0 { m.dest_size } else { m.size };
    match width {
        8 => v,
        4 => v & 0xffff_ffff,
        2 => (old & !0xffff) | (v & 0xffff),
        _ if m.high8 => (old & !0xff00) | ((v & 0xff) << 8),
        _ => (old & !0xff) | (v & 0xff),
    }
}
