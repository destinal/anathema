//! The signed sums of an installer release: `SHA256SUMS` (`sha256sum` format, with a first line `version: X.Y.Z`) and
//! `SHA256SUMS.sig`, the base64 of a raw Ed25519 signature over the exact bytes of SHA256SUMS. tools/release/sign-sums.sh
//! makes both. The key is the project's release key, the same one anathema-update and the apps embed.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};

/// The project's Ed25519 release key (raw 32 bytes, base64). A test checks it against crates/anathema-update.
pub const PUBLIC_KEY_B64: &str = "bo++Osqea+ROdaIokT0764V8K63te7v+SF35kVCUTZw=";

pub const MAX_SUMS_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Sums {
    pub version: Option<String>,
    /// (lowercase hex digest, file name)
    pub files: Vec<(String, String)>,
}

impl Sums {
    pub fn digest_of(&self, name: &str) -> Option<&str> {
        self.files.iter().find(|(_, n)| n == name).map(|(d, _)| d.as_str())
    }
}

pub fn embedded_key() -> VerifyingKey {
    // debug builds only: CI signs a test release with a throwaway key
    #[cfg(debug_assertions)]
    if let Some(k) = std::env::var("ANATHEMA_FLASH_TEST_KEY").ok().filter(|k| !k.is_empty()) {
        return parse_key(&k).expect("ANATHEMA_FLASH_TEST_KEY is not a valid key");
    }
    parse_key(PUBLIC_KEY_B64).expect("the embedded key is valid")
}

pub fn parse_key(b64: &str) -> Result<VerifyingKey, String> {
    let raw = STANDARD.decode(b64.trim()).map_err(|_| "the public key is not base64".to_string())?;
    let arr: [u8; 32] = raw.try_into().map_err(|_| "the public key is not 32 bytes".to_string())?;
    VerifyingKey::from_bytes(&arr).map_err(|_| "the public key is not a valid Ed25519 key".to_string())
}

pub fn verify_signature(sums: &[u8], sig_b64: &[u8], key: &VerifyingKey) -> Result<(), String> {
    let text = std::str::from_utf8(sig_b64).map_err(|_| "the signature file is not text".to_string())?;
    let raw = STANDARD.decode(text.trim()).map_err(|_| "the signature file is not valid base64".to_string())?;
    let arr: [u8; 64] = raw.try_into().map_err(|_| "the signature is not 64 bytes".to_string())?;
    key.verify_strict(sums, &Signature::from_bytes(&arr)).map_err(|_| "the signature of the release does not match".to_string())
}

pub fn parse(bytes: &[u8]) -> Result<Sums, String> {
    if bytes.len() > MAX_SUMS_BYTES {
        return Err("SHA256SUMS is too big".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "SHA256SUMS is not text".to_string())?;
    let mut sums = Sums { version: None, files: Vec::new() };
    for (i, line) in text.lines().enumerate() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        if let Some(v) = line.strip_prefix("version:") {
            if i != 0 {
                return Err("`version:` must be the first line of SHA256SUMS".into());
            }
            sums.version = Some(v.trim().to_string());
            continue;
        }
        let (digest, rest) = line.split_once(char::is_whitespace).ok_or_else(|| format!("line {} of SHA256SUMS is not `digest  name`", i + 1))?;
        let name = rest.trim_start().trim_start_matches('*');
        if digest.len() != 64 || !digest.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("line {} of SHA256SUMS has no SHA-256 digest", i + 1));
        }
        if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
            return Err(format!("line {} of SHA256SUMS names a file that is not a plain name", i + 1));
        }
        sums.files.push((digest.to_ascii_lowercase(), name.to_string()));
    }
    Ok(sums)
}

/// Checks the signature first and only then reads the text.
pub fn verified(sums: &[u8], sig_b64: &[u8]) -> Result<Sums, String> {
    verify_signature(sums, sig_b64, &embedded_key())?;
    parse(sums)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn pair() -> (SigningKey, VerifyingKey) {
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let vk = sk.verifying_key();
        (sk, vk)
    }
    fn sign(sk: &SigningKey, data: &[u8]) -> Vec<u8> {
        let mut s = STANDARD.encode(sk.sign(data).to_bytes()).into_bytes();
        s.push(b'\n');
        s
    }
    const D: &str = "191005f844f1f3b00fc143cc222bcacf6aa97dbcca493eb857e4c1315b66ab56";

    #[test]
    fn embedded_key_matches_the_updater() {
        let updater = include_str!("../../anathema-update/src/lib.rs");
        assert!(updater.contains(&format!("\"{PUBLIC_KEY_B64}\"")), "the key differs from crates/anathema-update");
        assert!(parse_key(PUBLIC_KEY_B64).is_ok());
    }

    #[test]
    fn signed_sums_verify_and_a_changed_byte_does_not() {
        let (sk, vk) = pair();
        let text = format!("version: 0.1.0\n{D}  anathema-online-installer-0.1.0-x86_64.img\n");
        let sig = sign(&sk, text.as_bytes());
        assert!(verify_signature(text.as_bytes(), &sig, &vk).is_ok());
        let mut bad = text.clone().into_bytes();
        bad[20] ^= 1;
        assert!(verify_signature(&bad, &sig, &vk).is_err());
        let (other, _) = (SigningKey::from_bytes(&[9u8; 32]), 0);
        assert!(verify_signature(text.as_bytes(), &sign(&other, text.as_bytes()), &vk).is_err());
    }

    #[test]
    fn the_embedded_key_refuses_a_stranger() {
        let (sk, _) = pair();
        let text = format!("{D}  a.img\n");
        assert!(verified(text.as_bytes(), &sign(&sk, text.as_bytes())).is_err());
    }

    #[test]
    fn parse_reads_version_and_digests() {
        let s = parse(format!("version: 1.2.3\n{D}  a.img\n{}  *b.img\n", D.to_uppercase()).as_bytes()).unwrap();
        assert_eq!(s.version.as_deref(), Some("1.2.3"));
        assert_eq!(s.digest_of("a.img"), Some(D));
        assert_eq!(s.digest_of("b.img"), Some(D));
        assert_eq!(s.digest_of("c.img"), None);
    }

    #[test]
    fn parse_refuses_bad_lines() {
        assert!(parse(b"nothex  a.img\n").is_err());
        assert!(parse(format!("{D}  ../a.img\n").as_bytes()).is_err());
        assert!(parse(format!("{D}  a.img\nversion: 1.0.0\n").as_bytes()).is_err());
        assert!(parse(&vec![b'a'; MAX_SUMS_BYTES + 1]).is_err());
    }
}
