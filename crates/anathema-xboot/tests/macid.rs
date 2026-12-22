use anathema_xboot::macid::{generate, MacId, IMAC20_1};

// a small xorshift so every run sees the same many identities
fn rng(seed: u64) -> impl FnMut() -> u64 {
    let mut x = seed | 1;
    move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    }
}

const B34: &str = "0123456789ABCDEFGHJKLMNPQRSTUVWXYZ";

#[test]
fn generated_values_have_the_documented_form() {
    let mut r = rng(0x5eed);
    let mut serials = std::collections::HashSet::new();
    for _ in 0..5000 {
        let id = generate(&IMAC20_1, &mut r);
        assert!(id.valid(), "{id:?}");
        let s = id.serial.as_bytes();
        assert_eq!(s.len(), 12);
        assert!(["C02", "C07", "D25"].contains(&&id.serial[..3]));
        assert!("CDFGHJ".contains(s[3] as char), "a 2020..2022 year: {}", id.serial);
        assert!(id.serial[5..].chars().all(|c| B34.contains(c)));
        let m = id.mlb.as_bytes();
        assert_eq!(m.len(), 17);
        assert!(id.mlb.chars().all(|c| B34.contains(c)));
        assert!(["PHC1", "PHCD"].contains(&&id.mlb[11..15]));
        // FORMAT.md's checksum, written out separately from the crate's
        let sum: usize = m.iter().enumerate().map(|(i, &c)| (((i & 1) == (m.len() & 1)) as usize * 2 + 1) * B34.find(c as char).unwrap()).sum();
        assert_eq!(sum % 34, 0, "{}", id.mlb);
        assert_eq!(id.rom[0] & 1, 0, "unicast");
        serials.insert(id.serial.clone());
    }
    assert!(serials.len() > 4900, "random, not a fixed list: {}", serials.len());
}

#[test]
fn the_file_reads_back_the_same_identity_on_every_start() {
    let id = generate(&IMAC20_1, &mut rng(42));
    let text = id.render();
    assert!(text.contains("model=iMac20,1\n") && text.contains("board-id=Mac-CFF7D910A743CAAF\n"));
    // two starts read the same file: the same values
    assert_eq!(MacId::parse(&text), Some(id.clone()));
    assert_eq!(MacId::parse(&text), MacId::parse(&text));
    assert_eq!(MacId::parse(&text.replace('\n', "\r\n")), Some(id));
}

#[test]
fn a_damaged_file_gives_no_identity_at_all() {
    let id = generate(&IMAC20_1, &mut rng(7));
    let text = id.render();
    assert_eq!(MacId::parse(""), None);
    for (k, bad) in [("model", "MacPro7,1"), ("board-id", "Mac-0000000000000000"), ("serial", "C02D38RC"), ("rom", "01ffffffffff"), ("rom", "zz")] {
        let line = text.lines().find(|l| l.starts_with(&format!("{k}="))).unwrap();
        assert_eq!(MacId::parse(&text.replace(line, &format!("{k}={bad}"))), None, "{k}={bad}");
    }
    // one character of the MLB changed: the checksum no longer holds
    let mut mlb = id.mlb.clone().into_bytes();
    mlb[7] = if mlb[7] == b'1' { b'2' } else { b'1' };
    assert_eq!(MacId::parse(&text.replace(&id.mlb, std::str::from_utf8(&mlb).unwrap())), None);
    for k in ["model", "board-id", "serial", "mlb", "rom"] {
        let line = text.lines().find(|l| l.starts_with(&format!("{k}="))).unwrap();
        assert_eq!(MacId::parse(&text.replace(line, "")), None, "without {k}");
    }
}
