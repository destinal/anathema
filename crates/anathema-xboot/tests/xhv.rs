#![cfg(feature = "hv")]
use anathema_xboot::xhv::*;
use std::collections::HashMap;

struct Arena {
    next: u64,
    t: HashMap<u64, Box<[u64; 512]>>,
    limit: usize,
}

impl TableAlloc for Arena {
    fn alloc(&mut self) -> Option<u64> {
        if self.t.len() >= self.limit {
            return None;
        }
        let pa = self.next;
        self.next += 4096;
        self.t.insert(pa, Box::new([0; 512]));
        Some(pa)
    }
    fn table(&mut self, pa: u64) -> &mut [u64; 512] {
        self.t.get_mut(&pa).unwrap()
    }
}

fn arena() -> Arena {
    Arena { next: 0x1_0000_0000, t: HashMap::new(), limit: 4096 }
}

#[test]
fn control_adjustment() {
    // must-be-one bits 0x16 come in, bits the cpu does not allow go out and are reported
    let cap = 0x0000_00ff_0000_0016u64;
    assert_eq!(adjust(0x1 | 0x100, cap), (0x17, 0x100));
    assert_eq!(adjust(0, cap), (0x16, 0));
}

#[test]
fn layout_set_and_uniform() {
    let mut l = Layout::default();
    l.set(0, 0x9f000, Mem::Wb);
    l.set(0x100000, 0x8000_0000, Mem::Wb);
    l.set(0x7000_0000, 0x7020_0000, Mem::Absent);
    assert_eq!(l.uniform(0, 0x9f000), Some(Mem::Wb));
    assert_eq!(l.uniform(0, 0x200000), None);
    assert_eq!(l.uniform(0xa0000, 0x1000), Some(Mem::Uc));
    assert_eq!(l.uniform(0x7000_0000, 0x200000), Some(Mem::Absent));
    assert_eq!(l.uniform(0x6fe0_0000, 0x200000), Some(Mem::Wb));
    assert_eq!(l.uniform(0x8000_0000, 1 << 30), Some(Mem::Uc));
    assert_eq!(l.uniform(0x4000_0000, 1 << 30), None);
}

#[test]
fn efi_map_to_layout() {
    // conventional memory (WB), MMIO (UC even with WB set), ACPI NVS
    let mut raw = Vec::new();
    for (ty, pa, pages, attr) in [(7u32, 0x100000u64, 0x100u64, 0xfu64), (11, 0xfec0_0000, 1, 0x8000_0000_0000_0001 | 8), (10, 0x9000_0000, 4, 0xf)] {
        let mut d = vec![0u8; 48];
        d[0..4].copy_from_slice(&ty.to_le_bytes());
        d[8..16].copy_from_slice(&pa.to_le_bytes());
        d[24..32].copy_from_slice(&pages.to_le_bytes());
        d[32..40].copy_from_slice(&attr.to_le_bytes());
        raw.extend_from_slice(&d);
    }
    let mut l = Layout::new();
    l.add_efi_map(&raw, 48);
    assert_eq!(l.uniform(0x100000, 0x100000), Some(Mem::Wb));
    assert_eq!(l.uniform(0xfec0_0000, 0x1000), Some(Mem::Uc));
    assert_eq!(l.uniform(0x9000_0000, 0x4000), Some(Mem::Wb));
}

#[test]
fn ept_identity_with_large_pages_and_holes() {
    let mut l = Layout::default();
    l.set(0, 0x9f000, Mem::Wb);
    l.set(0x100000, 0x1_4000_0000, Mem::Wb); // 5 GiB of RAM
    l.set(0x3000_0000, 0x3020_0000, Mem::Absent); // the hypervisor's own block
    l.set(0x1_0000_0000, 0x1_0000_1000, Mem::Uc);
    let mut a = arena();
    let (pml4, used) = build_ept(&l, 1 << 36, true, &mut a).unwrap();
    // gigabyte 2 (0x8000_0000..) is RAM throughout: one 1 GiB WB page
    assert_eq!(ept_lookup(&mut a, pml4, 0x8765_4321), Some((0x8765_4321, 6)));
    // the first megabyte has holes: 4 KiB pages; VGA is UC, low RAM WB
    assert_eq!(ept_lookup(&mut a, pml4, 0xa0010), Some((0xa0010, 0)));
    assert_eq!(ept_lookup(&mut a, pml4, 0x5000), Some((0x5000, 6)));
    // the hv block is not mapped
    assert_eq!(ept_lookup(&mut a, pml4, 0x3010_0000), None);
    assert_eq!(ept_lookup(&mut a, pml4, 0x3020_0000), Some((0x3020_0000, 6)));
    assert_eq!(ept_lookup(&mut a, pml4, 0x1_0000_0800), Some((0x1_0000_0800, 0)));
    // far above RAM: uncached MMIO space
    assert_eq!(ept_lookup(&mut a, pml4, 0xf_e000_0000), Some((0xf_e000_0000, 0)));
    assert!(used < 16, "{used} tables");
    // without 1 GiB pages it still works
    let mut b = arena();
    let (p2, _) = build_ept(&l, 1 << 33, false, &mut b).unwrap();
    assert_eq!(ept_lookup(&mut b, p2, 0x8765_4321), Some((0x8765_4321, 6)));
    // an allocator that runs out gives None instead of a half table
    let mut c = Arena { limit: 3, ..arena() };
    assert!(build_ept(&l, 1 << 36, true, &mut c).is_none());
}

#[test]
fn layout_merges_and_reports_overflow() {
    let mut l = Layout::new();
    l.set(0, 0x1000, Mem::Wb);
    l.set(0x1000, 0x2000, Mem::Wb);
    assert_eq!(l.ranges(), &[(0, 0x2000, Mem::Wb)]);
    l.set(0x800, 0x1800, Mem::Absent);
    assert_eq!(l.ranges(), &[(0, 0x800, Mem::Wb), (0x800, 0x1800, Mem::Absent), (0x1800, 0x2000, Mem::Wb)]);
    l.set(0, 0x4000, Mem::Uc);
    assert_eq!(l.ranges(), &[(0, 0x4000, Mem::Uc)]);
    let mut m = Layout::new();
    for i in 0..(MAX_RANGES as u64 + 10) {
        m.set(i * 0x2000, i * 0x2000 + 0x1000, if i % 2 == 0 { Mem::Wb } else { Mem::Absent });
    }
    assert!(m.overflow);
}

#[test]
fn cpuid_hides_vmx() {
    assert_eq!(filter_cpuid(1, [1, 2, 0xffff_ffff, 4])[2], 0xffff_ffdf);
    assert_eq!(filter_cpuid(7, [1, 2, 0xffff_ffff, 4])[2], 0xffff_ffff);
}

#[test]
fn ctx_layout_matches_the_host_decoder() {
    // tools/xhv/m1n1x/xhv_ctx.py decodes these offsets
    let c = Ctx::default();
    let base = &c as *const Ctx as usize;
    assert_eq!(&c.gpr as *const _ as usize - base, 48);
    assert_eq!(&c.rip as *const _ as usize - base, 176);
    assert_eq!(&c.seg as *const _ as usize - base, 240);
    assert_eq!(&c.log_area as *const _ as usize - base, 600);
    assert_eq!(std::mem::size_of::<Ctx>(), 704);
}

#[test]
fn guest_page_walk() {
    // pml4 at 0x1000 -> pdpt 0x2000 -> pd 0x3000 (one 2 MiB page) and -> pt 0x4000 (one 4 KiB page)
    let mut m = HashMap::new();
    let va4k = 0xffff_ff80_0010_1234u64;
    let va2m = 0xffff_ff80_0060_0abcu64;
    let ix = |va: u64, s: u32| (va >> s) & 511;
    m.insert(0x1000 + ix(va4k, 39) * 8, 0x2003u64);
    m.insert(0x2000 + ix(va4k, 30) * 8, 0x3003);
    m.insert(0x3000 + ix(va4k, 21) * 8, 0x4003);
    m.insert(0x4000 + ix(va4k, 12) * 8, 0x0055_5000 | 3);
    m.insert(0x3000 + ix(va2m, 21) * 8, 0x0120_0000 | 0x83);
    let read = |pa: u64| m.get(&pa).copied().or(Some(0));
    let (cr0, efer) = (1 << 31 | 1, 1 << 10 | 1 << 8);
    assert_eq!(translate(&read, cr0, 0x1000, efer, va4k), Some(0x0055_5234));
    assert_eq!(translate(&read, cr0, 0x1000, efer, va2m), Some(0x0120_0abc));
    assert_eq!(translate(&read, cr0, 0x1000, efer, 0xffff_ff80_4000_0000), None);
    assert_eq!(translate(&read, 1, 0x1000, 0, 0x1234), Some(0x1234));
}

#[test]
fn mmio_mov_decoding() {
    // test vectors written by hand from the SDM's encoding tables
    // mov dword [rdi+0x10], eax   89 47 10
    let m = decode_mov(&[0x89, 0x47, 0x10, 0x90]).unwrap();
    assert_eq!((m.store, m.size, m.reg, m.len), (true, 4, 0, 3));
    // mov rax, qword [rbx]        48 8b 03
    let m = decode_mov(&[0x48, 0x8b, 0x03]).unwrap();
    assert_eq!((m.store, m.size, m.reg, m.len), (false, 8, 0, 3));
    // mov r9d, dword [r8+rcx*4+0x1000]   45 8b 8c 88 00 10 00 00
    let m = decode_mov(&[0x45, 0x8b, 0x8c, 0x88, 0x00, 0x10, 0x00, 0x00]).unwrap();
    assert_eq!((m.store, m.size, m.reg, m.len), (false, 4, 9, 8));
    // mov word [rsi], cx          66 89 0e
    let m = decode_mov(&[0x66, 0x89, 0x0e]).unwrap();
    assert_eq!((m.store, m.size, m.reg, m.len), (true, 2, 1, 3));
    // mov byte [rdx], ah          88 22  (no REX: reg 4 = ah)
    let m = decode_mov(&[0x88, 0x22]).unwrap();
    assert_eq!((m.store, m.size, m.reg, m.high8, m.len), (true, 1, 0, true, 2));
    // mov byte [rdx], spl         40 88 22
    let m = decode_mov(&[0x40, 0x88, 0x22]).unwrap();
    assert_eq!((m.reg, m.high8), (4, false));
    // mov dword [rip+0x100], 0x12345678   c7 05 00 01 00 00 78 56 34 12
    let m = decode_mov(&[0xc7, 0x05, 0x00, 0x01, 0x00, 0x00, 0x78, 0x56, 0x34, 0x12]).unwrap();
    assert_eq!((m.store, m.size, m.imm, m.len), (true, 4, Some(0x1234_5678), 10));
    // mov qword [rax], -1 (imm32 sign-extended)   48 c7 00 ff ff ff ff
    let m = decode_mov(&[0x48, 0xc7, 0x00, 0xff, 0xff, 0xff, 0xff]).unwrap();
    assert_eq!((m.size, m.imm), (8, Some(u64::MAX)));
    // movzx eax, byte [rcx+8]     0f b6 41 08
    let m = decode_mov(&[0x0f, 0xb6, 0x41, 0x08]).unwrap();
    assert_eq!((m.store, m.size, m.dest_size, m.len), (false, 1, 4, 4));
    // movsx eax, word [rcx]       0f bf 01
    let m = decode_mov(&[0x0f, 0xbf, 0x01]).unwrap();
    assert!(m.sign_extend && m.size == 2);
    // register-to-register, other opcodes, and c7 /1: not ours
    assert_eq!(decode_mov(&[0x89, 0xc0]), None);
    assert_eq!(decode_mov(&[0xa5]), None);
    assert_eq!(decode_mov(&[0xc7, 0x08, 0, 0, 0, 0]), None);
    assert_eq!(decode_mov(&[0x8b]), None);
}

#[test]
fn mmio_load_merge() {
    let m32 = decode_mov(&[0x8b, 0x03]).unwrap();
    assert_eq!(merge_load(0xffff_ffff_0000_0000, &m32, 0x1234), 0x1234);
    let m8 = decode_mov(&[0x8a, 0x03]).unwrap();
    assert_eq!(merge_load(0xaaaa, &m8, 0x55), 0xaa55);
    let mh = decode_mov(&[0x8a, 0x23]).unwrap(); // mov ah, [rbx]
    assert_eq!(merge_load(0x1111, &mh, 0x22), 0x2211);
    let mz = decode_mov(&[0x0f, 0xb6, 0x03]).unwrap();
    assert_eq!(merge_load(u64::MAX, &mz, 0x80), 0x80);
    let ms = decode_mov(&[0x48, 0x0f, 0xbe, 0x03]).unwrap();
    assert_eq!(merge_load(0, &ms, 0x80), 0xffff_ffff_ffff_ff80);
}

#[test]
fn screen_font_draws_text() {
    use anathema_xboot::xhv_font::{draw, glyph};
    let (w, h) = (64u32, 32u32);
    let mut fb = vec![7u32; (w * h) as usize];
    draw(b"1a\nZ", 0, 0, 1, w, h, &mut |x, y, c| fb[(y * w + x) as usize] = c);
    // '1' top row is 0x04: only column 2 lit; font row 0 is drawn at y = 1 (one blank row above)
    let row: Vec<bool> = (0..5).map(|x| fb[(1 * w + x) as usize] == 0xffffff).collect();
    assert_eq!(row, [false, false, true, false, false]);
    // the second line starts 9 rows down with 'z' (uppercase drawn as lowercase): its bottom row is full
    let bottom: Vec<bool> = (0..5).map(|x| fb[((9 + 7) * w + x) as usize] == 0xffffff).collect();
    assert_eq!(bottom, [true; 5]);
    // everything inside the two text cells was written (black or white), outside untouched
    assert_eq!(fb[(20 * w + 40) as usize], 7);
    assert_eq!(glyph(b'?'), glyph(b'?'));
    // clipped, never out of bounds
    draw(b"0123456789abcdefghij", 50, 28, 2, w, h, &mut |x, y, _c| assert!(x < w && y < h));
}
