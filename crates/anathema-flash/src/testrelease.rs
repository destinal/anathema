//! Debug builds only: `anathema-flash test-release --out DIR` makes a small signed release that the debug build accepts
//! (`ANATHEMA_FLASH_TEST_KEY`), so CI can run the whole download, check and write flow of the apps and the TUI. The key
//! is derived from a fixed word: it is public on purpose and worthless, and release builds do not read it.

use anathema_flash::download::image_name;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};
use std::path::Path;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// valid zstd made of raw and RLE blocks (see crates/anathema-flash/tests/flash.rs)
fn zstd_frame(data: &[u8]) -> Vec<u8> {
    let mut f = vec![0x28, 0xB5, 0x2F, 0xFD, 0x00, 0x38];
    let blocks: Vec<&[u8]> = data.chunks(100_000).collect();
    for (i, b) in blocks.iter().enumerate() {
        let last = (i + 1 == blocks.len()) as u32;
        let rle = b.iter().all(|x| *x == b[0]);
        let header = last | ((rle as u32) << 1) | ((b.len() as u32) << 3);
        f.extend_from_slice(&header.to_le_bytes()[..3]);
        if rle {
            f.push(b[0]);
        } else {
            f.extend_from_slice(b);
        }
    }
    f
}

pub fn run(out: &Path, version: &str, mb: usize) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let sk = SigningKey::from_bytes(&Sha256::digest(b"anathema-flash test release key, public and worthless").into());
    let mut raw = Vec::with_capacity(mb << 20);
    let mut x = 0x9E3779B97F4A7C15u64;
    while raw.len() < mb << 20 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        raw.extend_from_slice(&x.to_le_bytes());
    }
    raw.truncate((mb << 20) - 777); // not a whole number of sectors
    raw.extend(std::iter::repeat_n(0u8, 300_000));
    let z = zstd_frame(&raw);
    let name = image_name(version);
    std::fs::write(out.join(&name), &z).map_err(|e| e.to_string())?;
    let sums = format!("version: {version}\n{}  {name}\n", hex(&Sha256::digest(&z)));
    std::fs::write(out.join("SHA256SUMS"), &sums).map_err(|e| e.to_string())?;
    std::fs::write(out.join("SHA256SUMS.sig"), format!("{}\n", STANDARD.encode(sk.sign(sums.as_bytes()).to_bytes()))).map_err(|e| e.to_string())?;
    println!(
        "{}",
        serde_json::json!({
            "dir": out.display().to_string(),
            "version": version,
            "test_key": STANDARD.encode(sk.verifying_key().to_bytes()),
            "image": name,
            "file_sha256": hex(&Sha256::digest(&z)),
            "raw_sha256": hex(&Sha256::digest(&raw)),
            "raw_bytes": raw.len(),
        })
    );
    Ok(())
}
