#![cfg(feature = "netboot")]
use anathema_xboot::netboot::{parse_manifest, parse_pubkey, Entry, Overlay};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

#[test]
fn manifest_parsing() {
    let h = hex(&[7u8; 64]);
    let m = format!("xhv-netboot-manifest 1\n# made by netboot.py\n{h} 12 anathema/xkernel\n\n{h} 3 anathema/xargs.txt\n");
    let v = parse_manifest(m.as_bytes()).unwrap();
    assert_eq!(v.len(), 2);
    assert_eq!(v[0], Entry { sha512: [7; 64], size: 12, name: "anathema/xkernel".into() });
    assert_eq!(v[0].esp_path(), "\\anathema\\xkernel");
    assert_eq!(v[1].tftp_path(), "xhv/anathema/xargs.txt");
    for bad in [
        format!("xhv-netboot-manifest 2\n{h} 1 a\n"),
        format!("xhv-netboot-manifest 1\n{h} 1 ../etc\n"),
        format!("xhv-netboot-manifest 1\n{h} 1 a/../b\n"),
        format!("xhv-netboot-manifest 1\n{h} 1 a b\n"),
        format!("xhv-netboot-manifest 1\n{} 1 a\n", &h[2..]),
        format!("xhv-netboot-manifest 1\n{h} x a\n"),
        format!("xhv-netboot-manifest 1\n{h} 1 a\n{h} 1 A\n"),
        format!("xhv-netboot-manifest 1\n{h} 999999999999 a\n"),
        format!("xhv-netboot-manifest 1\n{h} 1 a\\b\n"),
    ] {
        assert!(parse_manifest(bad.as_bytes()).is_err(), "accepted: {bad}");
    }
    assert!(parse_pubkey(&hex(&[1; 32])).is_some());
    assert!(parse_pubkey("abc").is_none());
}

#[test]
fn overlay_lookup_ignores_case_and_leading_backslash() {
    let o = Overlay { files: vec![("\\anathema\\xkernel".into(), vec![1, 2])] };
    assert_eq!(o.get("\\ANATHEMA\\XKERNEL"), Some(&[1u8, 2][..]));
    assert_eq!(o.get("anathema\\xkernel"), Some(&[1u8, 2][..]));
    assert_eq!(o.get("\\anathema\\xkc.bin"), None);
}

#[cfg(feature = "netboot")]
#[test]
fn signature_and_hashes() {
    use anathema_xboot::netboot::{file_ok, verify_manifest};
    use ed25519_compact::{KeyPair, Seed};
    let kp = KeyPair::from_seed(Seed::new([42; 32]));
    let data = b"kernel bytes";
    let m = format!("xhv-netboot-manifest 1\n{} {} anathema/xkernel\n", hex(&ed25519_compact::sha512::Hash::hash(data)), data.len());
    let sig = kp.sk.sign(m.as_bytes(), None);
    let pk: [u8; 32] = *kp.pk;
    assert!(verify_manifest(m.as_bytes(), sig.as_ref(), &pk).is_ok());
    let mut tampered = m.clone().into_bytes();
    tampered[30] ^= 1;
    assert!(verify_manifest(&tampered, sig.as_ref(), &pk).is_err());
    let other = KeyPair::from_seed(Seed::new([43; 32]));
    assert!(verify_manifest(m.as_bytes(), sig.as_ref(), &other.pk).is_err());
    assert!(verify_manifest(m.as_bytes(), &sig.as_ref()[..63], &pk).is_err());
    let e = &parse_manifest(m.as_bytes()).unwrap()[0];
    assert!(file_ok(e, data));
    assert!(!file_ok(e, b"kernel bytez"));
    assert!(!file_ok(e, b"kernel bytes!"));
}
