use anathema_xboot::patches::{amd_topology, amd_topology_from_cpuid, amd_topology_patches, AmdTopology};

fn t(cores: u32, threads: u32, llc_threads: u32) -> AmdTopology {
    AmdTopology { cores, threads, llc_threads, id_threads: threads }
}

#[test]
fn counts_from_cpuid_values() {
    // arguments: threads per package, threads per core, threads sharing the last level cache
    assert_eq!(amd_topology(12, 2, 12), t(6, 12, 12)); // ryzen 5600x
    assert_eq!(amd_topology(24, 2, 12), t(12, 24, 12)); // 5900x: two ccds
    assert_eq!(amd_topology(32, 2, 16), t(16, 32, 16)); // 7950x
    assert_eq!(amd_topology(8, 1, 8), t(8, 8, 8)); // smt off
    assert_eq!(amd_topology(16, 2, 32), t(8, 16, 16)); // cache id space larger than the package
}

#[test]
fn inconsistent_values_never_give_a_zero_divisor() {
    // a sharing count that does not divide the threads falls back to one cache for the whole package
    assert_eq!(amd_topology(12, 2, 16), t(6, 12, 12));
    assert_eq!(amd_topology(12, 2, 5), t(6, 12, 12));
    assert_eq!(amd_topology(24, 2, 3), t(12, 24, 24)); // would split a core
    assert_eq!(amd_topology(7, 2, 7), t(7, 7, 7)); // odd thread count: treat as one thread per core
    assert_eq!(amd_topology(0, 0, 0), t(1, 1, 1));
}

#[test]
fn patches_carry_the_counts() {
    let p = amd_topology_patches(&t(6, 12, 12));
    assert!(p.iter().all(|x| x.expect.len() == x.replace.len()));
    // MSR_CORE_THREAD_COUNT value: cores in the high half, threads in the low half
    assert_eq!(p.iter().filter(|x| x.replace.starts_with(&[0xb8, 12, 0, 6, 0, 0x85, 0xc0])).count(), 2);
    assert!(p.iter().any(|x| x.replace == [0xba, 6, 0, 0, 0])); // cores per package
    assert_eq!(p.iter().filter(|x| x.replace == [0xb9, 12, 0, 0, 0, 0x90]).count(), 2); // cache sharing
    assert!(p.iter().any(|x| x.replace == [0xb8, 12, 0, 0, 0, 0x66, 0x90])); // logical per package
}

#[test]
fn flat_topology_is_one_core_one_thread() {
    let p = amd_topology_patches(&AmdTopology::FLAT);
    assert_eq!(p.iter().filter(|x| x.replace.starts_with(&[0xb8, 1, 0, 1, 0])).count(), 2);
}

/// CPUID as printed inside a VM on a Ryzen 9 5900HS (leaf, subleaf, eax, ebx, ecx, edx); what is not listed is zero, as
/// an AMD processor answers a leaf above its highest.
type Table = &'static [[u32; 6]];

fn from(table: Table) -> AmdTopology {
    amd_topology_from_cpuid(|l, s| {
        table.iter().find(|r| r[0] == l && r[1] == s).map_or([0; 4], |r| [r[2], r[3], r[4], r[5]])
    })
}

/// `-cpu Haswell-noTSX` with AMD's name: no leaf after 0x80000008
const HASWELL_ON_AMD: Table = &[
    [0x8000_0000, 0, 0x8000_0008, 0x6874_7541, 0x444d_4163, 0x6974_6e65],
    [0x8000_0008, 0, 0x3028, 0, 0x2003, 0],
];

/// `-cpu host`
const HOST: Table = &[
    [0x8000_0000, 0, 0x8000_0022, 0x6874_7541, 0x444d_4163, 0x6974_6e65],
    [0x8000_0008, 0, 0x30_3030, 0x1302_d205, 0x2003, 0],
    [0x8000_001d, 0, 0x121, 0x40_003f, 0x1ff, 1],
    [0x8000_001d, 1, 0x122, 0x40_003f, 0x1ff, 1],
    [0x8000_001d, 2, 0x43, 0x3c0_003f, 0x1ff, 0],
    [0x8000_001d, 3, 0xc163, 0x3c0_003f, 0x3fff, 2],
];

/// The kernel's sums in cpu_threads.c (xnu, initTopoParms) with the values the loader writes. `leaf`: does the kernel
/// find a cache in leaf 0x8000001d? If not it never comes to our cores per package and takes 1.
fn kernel_divides(t: &AmdTopology, leaf: bool) -> Result<(), &'static str> {
    let imm = |va: u64| {
        let p = amd_topology_patches(t).into_iter().find(|p| p.va == va).unwrap();
        u32::from_le_bytes(p.replace[1..5].try_into().unwrap())
    };
    let count = imm(0xffff_ff80_003e_7e84);
    let (cores, threads) = (count >> 16, count & 0xffff);
    let cores_per_package = if leaf { imm(0xffff_ff80_003e_8a35) } else { 1 };
    let sharing = imm(0xffff_ff80_003e_a4ee);
    let div = |a: u32, b: u32, what| if b == 0 { Err(what) } else { Ok(a / b) };
    div(threads, cores, "core_count")?;
    let per_core = div(imm(0xffff_ff80_003e_a5c2), cores_per_package, "cpuid_cores_per_package")?;
    let cores_per_die = div(sharing, per_core, "nPThreadsPerCore")?;
    let dies = div(cores_per_package, cores_per_die, "maxSharingLLC / nPThreadsPerCore")?;
    // the package number of a processor is its id over this
    div(1, per_core * cores_per_die * dies, "nPThreadsPerPackage").map(|_| ())
}

#[test]
fn no_cache_leaf_gives_no_zero_divisor() {
    // what the loader said before: one core of four threads for the kernel, one thread to a cache. The panic
    let before = AmdTopology { cores: 4, threads: 4, llc_threads: 1, id_threads: 4 };
    assert_eq!(kernel_divides(&before, false), Err("maxSharingLLC / nPThreadsPerCore"));

    let t = from(HASWELL_ON_AMD);
    assert_eq!(t, AmdTopology { cores: 4, threads: 4, llc_threads: 1, id_threads: 1 });
    assert_eq!(kernel_divides(&t, false), Ok(()));
    // the highest leaf is not the question: a leaf that is there and empty is the same
    let mut empty = HOST[..2].to_vec();
    empty.push([0x8000_001d, 0, 0, 0, 0, 0]);
    assert_eq!(kernel_divides(&from(empty.leak()), false), Ok(()));
    // any number of processors, and one so old that it has no leaf 0x80000008
    for n in 0..=255 {
        let table = vec![HASWELL_ON_AMD[0], [0x8000_0008, 0, 0x3028, 0, 0x2000 | n, 0]].leak();
        assert_eq!(kernel_divides(&from(table), false), Ok(()), "{} processors", n + 1);
    }
    assert_eq!(from(&[[0x8000_0000, 0, 0x8000_0004, 0, 0, 0]]), AmdTopology::FLAT);
}

#[test]
fn a_processor_with_the_leaf_gets_the_same_bytes_as_before() {
    let zen = |ncores: u32, per_core: u32, llc: u32| -> Table {
        vec![
            [0x8000_0000, 0, 0x8000_0023, 0, 0, 0],
            [0x8000_0008, 0, 0x30_3030, 0, 0x7000 | (ncores - 1), 0],
            [0x8000_001d, 0, 0x4121, 0, 0, 0],
            [0x8000_001d, 1, 0x4122, 0, 0, 0],
            [0x8000_001d, 2, 0x4143, 0, 0, 0],
            [0x8000_001d, 3, 0x163 | (llc - 1) << 14, 0, 0, 0],
            [0x8000_001e, 0, 0, (per_core - 1) << 8, 0, 0],
        ]
        .leak()
    };
    // the replacements of 0.2.0 before the guard, in order: twice the count, cores, twice the sharing, threads, ret
    let bytes = |c: u8, n: u8, llc: u8| -> Vec<Vec<u8>> {
        let count = vec![0xb8, n, 0, c, 0, 0x85, 0xc0, 0x66, 0x90];
        let sharing = vec![0xb9, llc, 0, 0, 0, 0x90];
        vec![count.clone(), count, vec![0xba, c, 0, 0, 0], sharing.clone(), sharing, vec![0xb8, n, 0, 0, 0, 0x66, 0x90], vec![0xc3]]
    };
    let made = |t: Table| amd_topology_patches(&from(t)).into_iter().map(|p| p.replace).collect::<Vec<_>>();
    assert_eq!(made(HOST), bytes(4, 4, 4));
    assert_eq!(made(zen(12, 2, 12)), bytes(6, 12, 12)); // ryzen 5600x
    assert_eq!(made(zen(24, 2, 12)), bytes(12, 24, 12)); // 5900x
    assert_eq!(made(zen(32, 2, 16)), bytes(16, 32, 16)); // 7950x
    assert_eq!(made(zen(8, 1, 8)), bytes(8, 8, 8)); // smt off
    assert_eq!(kernel_divides(&from(zen(16, 2, 16)), true), Ok(()));
}
