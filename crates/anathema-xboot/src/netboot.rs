//! Lab network boot: the manifest that says which payload files xboot may take from the lab PC's TFTP server.
//!
//! When the firmware loaded xboot over PXE (and xboot was built with `--features netboot`), xboot fetches
//! `xhv/manifest.txt` and `xhv/manifest.sig` from the server that answered, checks the ed25519 signature against the
//! lab key compiled in from `XHV_NETBOOT_PUBKEY`, then fetches each listed file and checks its SHA-512. Only when
//! everything checks out do the files replace the stick's copies, in memory only; any failure and the stick's own
//! files are used as they are. Nothing is ever written to the stick from the network.
//!
//! ```text
//! xhv-netboot-manifest 1
//! # comments
//! <sha512 hex> <size> anathema/xkernel
//! <sha512 hex> <size> anathema/xargs.txt
//! ```
//! Names are relative to the TFTP directory `xhv/` and to the root of the stick's ESP, `/`-separated, only
//! `[A-Za-z0-9._-]` parts, no `..`.

use alloc::string::String;
use alloc::vec::Vec;

pub const MAGIC: &str = "xhv-netboot-manifest 1";
pub const TFTP_DIR: &str = "xhv/";
pub const MAX_FILES: usize = 64;
/// Bigger than any kernel collection we build, small enough that a broken manifest cannot ask for all of RAM.
pub const MAX_FILE: u64 = 512 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub sha512: [u8; 64],
    pub size: u64,
    pub name: String,
}

impl Entry {
    /// The file's path on the ESP, as xboot's file reads spell it: `\anathema\xkernel`.
    pub fn esp_path(&self) -> String {
        let mut s = String::from("\\");
        s.push_str(&self.name.replace('/', "\\"));
        s
    }

    pub fn tftp_path(&self) -> String {
        let mut s = String::from(TFTP_DIR);
        s.push_str(&self.name);
        s
    }
}

fn unhex(s: &str, out: &mut [u8]) -> bool {
    if s.len() != out.len() * 2 {
        return false;
    }
    for (i, o) in out.iter_mut().enumerate() {
        match u8::from_str_radix(&s[i * 2..i * 2 + 2], 16) {
            Ok(v) => *o = v,
            Err(_) => return false,
        }
    }
    true
}

fn name_ok(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 128
        && n.split('/').all(|p| {
            !p.is_empty() && p != "." && p != ".." && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
}

/// Parses a manifest (after its signature was checked).
pub fn parse_manifest(text: &[u8]) -> Result<Vec<Entry>, String> {
    let text = core::str::from_utf8(text).map_err(|_| String::from("manifest is not UTF-8"))?;
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some(MAGIC) {
        return Err(String::from("manifest: wrong first line"));
    }
    let mut v: Vec<Entry> = Vec::new();
    for (i, l) in lines.enumerate() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let mut f = l.split_whitespace();
        let (Some(h), Some(sz), Some(name), None) = (f.next(), f.next(), f.next(), f.next()) else {
            return Err(alloc::format!("manifest line {}: expected 'sha512 size name'", i + 2));
        };
        let mut sha512 = [0u8; 64];
        if !unhex(h, &mut sha512) {
            return Err(alloc::format!("manifest line {}: bad sha512", i + 2));
        }
        let size: u64 = sz.parse().map_err(|_| alloc::format!("manifest line {}: bad size", i + 2))?;
        if size > MAX_FILE {
            return Err(alloc::format!("manifest line {}: file too big", i + 2));
        }
        if !name_ok(name) {
            return Err(alloc::format!("manifest line {}: bad name", i + 2));
        }
        if v.iter().any(|e| e.name.eq_ignore_ascii_case(name)) {
            return Err(alloc::format!("manifest line {}: {} listed twice", i + 2, name));
        }
        v.push(Entry { sha512, size, name: String::from(name) });
        if v.len() > MAX_FILES {
            return Err(String::from("manifest: too many files"));
        }
    }
    Ok(v)
}

/// The lab public key from its 64-hex-digit form.
pub fn parse_pubkey(hex: &str) -> Option<[u8; 32]> {
    let mut k = [0u8; 32];
    unhex(hex.trim(), &mut k).then_some(k)
}

#[cfg(feature = "netboot")]
pub fn verify_manifest(manifest: &[u8], sig: &[u8], pubkey: &[u8; 32]) -> Result<(), &'static str> {
    let pk = ed25519_compact::PublicKey::new(*pubkey);
    let sig = ed25519_compact::Signature::from_slice(sig).map_err(|_| "signature is not 64 bytes")?;
    pk.verify(manifest, &sig).map_err(|_| "signature does not match the lab key")
}

#[cfg(feature = "netboot")]
pub fn file_ok(e: &Entry, data: &[u8]) -> bool {
    data.len() as u64 == e.size && ed25519_compact::sha512::Hash::hash(data) == e.sha512
}

/// The overlay xboot reads through: the checked files by ESP path (case-insensitive, like FAT).
#[derive(Default)]
pub struct Overlay {
    pub files: Vec<(String, Vec<u8>)>,
}

impl Overlay {
    pub fn get(&self, esp_path: &str) -> Option<&[u8]> {
        let p = esp_path.trim_start_matches('\\');
        self.files.iter().find(|(n, _)| n.trim_start_matches('\\').eq_ignore_ascii_case(p)).map(|(_, d)| d.as_slice())
    }
}
