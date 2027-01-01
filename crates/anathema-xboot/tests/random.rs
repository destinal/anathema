use anathema_xboot::random::{gather, has_rdrand, Random, Source};

// a clock whose steps vary, from a start value
fn clock(mut at: u64) -> impl FnMut() -> u64 {
    move || {
        at = at.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        at >> 20
    }
}

fn without_generator(start: u64, saved: Option<[u8; 32]>) -> Random<80> {
    gather(|| None, || None, || saved, clock(start), b"pc")
}

// what a working generator gives: words that differ
fn good(first: u8) -> [u8; 64] {
    core::array::from_fn(|i| first.wrapping_add(i as u8))
}

#[test]
fn rdrand_is_read_from_cpuid() {
    // leaf 1 ECX of a Core i5-2540M (Sandy Bridge) and of an i5-3570 (Ivy Bridge)
    assert!(!has_rdrand(0x1fba_e3bf));
    assert!(has_rdrand(0x7fba_e3ff));
}

#[test]
fn the_best_source_is_used_and_the_others_are_not_asked() {
    let r: Random<80> = gather(|| Some(good(1)), || panic!("firmware"), || panic!("nvram"), clock(1), b"");
    assert_eq!((r.source, r.keep), (Source::Processor, None));
    let r: Random<80> = gather(|| None, || Some(good(2)), || panic!("nvram"), clock(1), b"");
    assert_eq!((r.source, r.keep), (Source::Firmware, None));
    assert_eq!(without_generator(1, Some([3; 32])).source, Source::TimingAndSaved);
    assert_eq!(without_generator(1, None).source, Source::Timing);
}

// a clock that says the same at every start is the worst case: the kept seed alone has to make each start different
#[test]
fn no_start_gets_the_bytes_of_an_earlier_one() {
    let (mut saved, mut seen) = (None, std::collections::BTreeSet::new());
    for _ in 0..20 {
        let r = without_generator(7, saved);
        assert!(seen.insert(r.bytes.to_vec()), "the same bytes twice");
        saved = r.keep;
        assert!(saved.is_some());
    }
}

#[test]
fn every_source_changes_all_of_the_output() {
    let base = without_generator(1, Some([3; 32]));
    let others: [Random<80>; 4] = [
        without_generator(2, Some([3; 32])),
        without_generator(1, Some([4; 32])),
        gather(|| None, || None, || Some([3; 32]), clock(1), b"other pc"),
        gather(|| Some(good(1)), || None, || None, clock(1), b"pc"),
    ];
    for o in &others {
        let same = base.bytes.iter().zip(&o.bytes).filter(|(a, b)| a == b).count();
        assert!(same < 8, "{same} of 80 bytes are the same");
    }
}

#[test]
fn what_is_kept_is_not_what_is_used() {
    let r = without_generator(1, None);
    let keep = r.keep.unwrap();
    assert!(!r.bytes.windows(8).any(|w| keep.windows(8).any(|k| k == w)));
    assert!(r.bytes.chunks(16).all(|c| c.iter().any(|&b| b != 0)));
}

// RDRAND that hangs (all ones, reported as a success) and a firmware that says yes and writes nothing
#[test]
fn a_generator_that_hangs_does_not_count() {
    let r: Random<80> = gather(|| Some([0xff; 64]), || Some([0; 64]), || Some([3; 32]), clock(1), b"pc");
    assert_eq!(r.source, Source::TimingAndSaved);
    assert!(r.keep.is_some());
    let r: Random<80> = gather(|| Some([0xff; 64]), || Some(good(2)), || panic!("nvram"), clock(1), b"pc");
    assert_eq!(r.source, Source::Firmware);
}

// a firmware with the same "random" numbers at every start: the timing makes the difference, one late tick is enough
#[test]
fn timing_counts_beside_the_firmware() {
    let run = |late: u64| -> Random<80> {
        let mut n = 0;
        gather(|| None, || Some(good(2)), || None, move || { n += 1; n * 1000 + (n == late) as u64 }, b"pc")
    };
    let base = run(0);
    assert_eq!(base.bytes, run(0).bytes);
    for late in [2, 4000, 8000] {
        let same = base.bytes.iter().zip(&run(late).bytes).filter(|(a, b)| a == b).count();
        assert!(same < 8, "tick {late}: {same} of 80 bytes are the same");
    }
}
