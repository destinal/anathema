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
