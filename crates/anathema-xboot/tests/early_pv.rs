//! Runs the loader's early pv repair on a small copy of the kernel's memory: what does it leave in the table that says
//! which pages are managed, and in the table that says where each page is mapped? The kernel maps a page that isn't marked
//! as managed uncached, so a mark lost here makes every later use of the page slow.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use anathema_xboot::macho::KBASE;
use anathema_xboot::patches::EARLY_VM_PATCHES;
use std::cell::Cell;

const SIZE: usize = 0x120_0000; // kernel text and data up to the variables below, then our own tables
const PV_HEAD_TABLE: usize = 0xed_8388; // pointer
const LAST_MANAGED: usize = 0xff_9008; // u32
const ATTRIBUTES: usize = 0xff_9010; // pointer, one byte per page, bit 0: managed
const FIND_PHYS: usize = 0x3d_ce30;
const REMOVE_OPTIONS: usize = 0x3e_0ae0;
const ATTR: usize = 0x110_0000;
const PV: usize = 0x110_1000;
const VA: u64 = 0xffff_ff8b_1364_9000;
const PMAP: u64 = 0xffff_ff80_1234_5678;

extern "C" {
    fn mmap(at: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, offset: i64) -> *mut u8;
    fn munmap(at: *mut u8, len: usize) -> i32;
}

const OPTIONS: u64 = 0x17;

thread_local!(static REMOVED: Cell<(u32, u64, u64, u64)> = const { Cell::new((0, 0, 0, 0)) });

// page n of the range is physical page n + 1; the sixth isn't mapped
extern "sysv64" fn find_phys(pmap: u64, va: u64) -> u64 {
    if pmap != PMAP || va & 0xfff != 0 {
        return 0; // asked for another map, or for the middle of a page
    }
    let n = (va - VA) >> 12;
    if n == 5 { 0 } else { (n + 1) << 12 }
}
extern "sysv64" fn remove_options(pmap: u64, start: u64, end: u64, options: u64) {
    let n = if options == OPTIONS { 1 } else { 100 };
    REMOVED.with(|r| r.set((r.get().0 + n, pmap, start, end)));
}

struct Kernel(*mut u8);
impl Drop for Kernel {
    fn drop(&mut self) {
        unsafe { munmap(self.0, SIZE) };
    }
}
impl Kernel {
    fn new() -> Kernel {
        // read, write, execute; private, anonymous
        let k = Kernel(unsafe { mmap(std::ptr::null_mut(), SIZE, 7, 0x22, -1, 0) });
        assert!(k.0 as isize != -1, "no memory that may be executed");
        let p = EARLY_VM_PATCHES.iter().find(|p| p.why == "early pv repair code").unwrap();
        let mut code = p.replace.to_vec();
        // the kernel's addresses in it (mov reg, imm64) become ours
        for i in 0..code.len() - 9 {
            let v = u64::from_le_bytes(code[i + 2..i + 10].try_into().unwrap());
            if matches!(code[i], 0x48 | 0x49) && code[i + 1] & 0xf8 == 0xb8 && v >> 32 == KBASE >> 32 {
                code[i + 2..i + 10].copy_from_slice(&(k.0 as u64 + (v - KBASE)).to_le_bytes());
            }
        }
        k.put((p.va - KBASE) as usize, &code);
        k.put(REMOVE_OPTIONS, &[0x48, 0xb8]); // mov rax, to; jmp rax
        k.put(REMOVE_OPTIONS + 2, &(remove_options as *const () as u64).to_le_bytes());
        k.put(REMOVE_OPTIONS + 10, &[0xff, 0xe0]);
        // the lookup comes back with nothing of its arguments left, as any function may: sub rsp, 8; mov rax, to; call rax;
        // add rsp, 8; xor edi, edi; xor esi, esi; xor edx, edx; xor ecx, ecx; ret
        k.put(FIND_PHYS, &[0x48, 0x83, 0xec, 8, 0x48, 0xb8]);
        k.put(FIND_PHYS + 6, &(find_phys as *const () as u64).to_le_bytes());
        k.put(FIND_PHYS + 14, &[0xff, 0xd0, 0x48, 0x83, 0xc4, 8, 0x31, 0xff, 0x31, 0xf6, 0x31, 0xd2, 0x31, 0xc9, 0xc3]);
        k.put(PV_HEAD_TABLE, &(k.0 as u64 + PV as u64).to_le_bytes());
        k.put(ATTRIBUTES, &(k.0 as u64 + ATTR as u64).to_le_bytes());
        k.put(LAST_MANAGED, &7u32.to_le_bytes());
        k
    }
    fn put(&self, at: usize, b: &[u8]) {
        assert!(at + b.len() <= SIZE);
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), self.0.add(at), b.len()) };
    }
    fn attr(&self, page: usize) -> u8 {
        unsafe { *self.0.add(ATTR + page) }
    }
    fn entry(&self, page: usize) -> [u64; 4] {
        std::array::from_fn(|i| unsafe { (self.0.add(PV + page * 32 + i * 8) as *const u64).read() })
    }
    fn itself(&self, page: usize) -> u64 {
        self.0 as u64 + (PV + page * 32) as u64
    }
    /// The call of pmap_remove_options the loader sends to the repair code. Gives what the kernel's function was told.
    fn remove(&self, end: u64) -> (u32, u64, u64, u64) {
        self.remove_from(VA, end)
    }
    fn remove_from(&self, start: u64, end: u64) -> (u32, u64, u64, u64) {
        REMOVED.with(|r| r.set((0, 0, 0, 0)));
        let entry: extern "sysv64" fn(u64, u64, u64, u64) = unsafe { std::mem::transmute(self.0.add(0xc4_d800)) };
        entry(PMAP, start, end, OPTIONS);
        REMOVED.with(|r| r.get())
    }
}

#[test]
fn a_managed_page_without_an_entry_gets_one_and_stays_managed() {
    let k = Kernel::new();
    k.put(ATTR, &[0x01, 0x41, 0x01, 0x40, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01]);
    let end = VA + 9 * 4096;
    assert_eq!(k.remove(end), (1, PMAP, VA, end), "the kernel's own function runs once, with its arguments");
    for page in [1usize, 2, 4, 5, 7] {
        assert_eq!(k.attr(page) & 1, 1, "page {page} is still managed: the kernel would map it uncached");
        assert_eq!(k.entry(page), [k.itself(page), k.itself(page), VA + (page as u64 - 1) * 4096, PMAP], "page {page}");
    }
    assert_eq!(k.attr(1), 0x41, "its other marks stay");
    for (page, attr) in [(0usize, 1u8), (3, 0x40), (6, 1), (8, 1), (9, 1)] {
        // outside the range, unmanaged, not mapped, and two above the last managed page
        assert_eq!((k.attr(page), k.entry(page)), (attr, [0; 4]), "page {page} is none of ours");
    }
}

#[test]
fn a_range_that_starts_inside_a_page_repairs_that_page() {
    let k = Kernel::new();
    k.put(ATTR, &[1; 10]);
    let end = VA + 2 * 4096;
    assert_eq!(k.remove_from(VA + 8, end), (1, PMAP, VA + 8, end), "the kernel's function still gets the start as it was");
    for page in [1usize, 2] {
        assert_eq!(k.entry(page), [k.itself(page), k.itself(page), VA + (page as u64 - 1) * 4096, PMAP], "page {page}");
    }
    assert_eq!(k.entry(3), [0; 4]);
}

#[test]
fn an_entry_that_is_there_is_not_overwritten() {
    let k = Kernel::new();
    k.put(ATTR, &[1; 10]);
    let there = [k.itself(2), k.itself(2), 0xffff_ff80_0abc_d000u64, 0x1234];
    for (i, v) in there.iter().enumerate() {
        k.put(PV + 2 * 32 + i * 8, &v.to_le_bytes());
    }
    k.remove(VA + 3 * 4096);
    assert_eq!(k.entry(2), there);
    assert_eq!((k.attr(1), k.attr(2), k.attr(3)), (1, 0, 1), "only the page mapped elsewhere loses its mark");
}

#[test]
fn an_empty_or_huge_range_only_reaches_the_kernel() {
    for end in [VA, VA - 4096, VA + 0x1000_0001] {
        let k = Kernel::new();
        k.put(ATTR, &[1; 10]);
        assert_eq!(k.remove(end), (1, PMAP, VA, end));
        assert!((0..10).all(|p| k.attr(p) == 1 && k.entry(p) == [0; 4]), "end {end:#x}");
    }
}
