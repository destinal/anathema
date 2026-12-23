//! The password goes onto the drive last. The volume is built with a stand-in where macOS keeps what it checks a password
//! against (`build --password-last`), so an unfinished drive holds nothing a password could be guessed from. The real bytes
//! are in RAM until the drive is finished and go in right before the loader gets its name.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Where they belong: what the core left in `out/login-place.json`. Offsets in `file` count from the start of the macOS
/// partition, the other two from the start of the file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub file: (u64, u64),
    pub salt: u64,
    pub entropy: u64,
    pub sum: String,
}

pub struct Login {
    place: Place,
    salt: Vec<u8>,
    entropy: Vec<u8>,
}

/// Bytes 32 and 128 long, as macOS stores them.
const SIZES: (usize, usize) = (32, 128);

pub fn place(out: &Path) -> Result<Place, String> {
    let text = std::fs::read(out.join("login-place.json")).map_err(|e| format!("where the password belongs: {e}"))?;
    serde_json::from_slice(&text).map_err(|e| format!("where the password belongs: {e}"))
}

impl Login {
    /// From the account file the core made, in RAM.
    pub fn load(place: &Place, account: &Path) -> Result<Login, String> {
        let bad = || "the account is missing or damaged".to_string();
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(account).map_err(|_| bad())?).map_err(|_| bad())?;
        let bytes = |k: &str, n: usize| -> Option<Vec<u8>> {
            let s = v["last"][k].as_str().filter(|s| s.len() == 2 * n && s.is_ascii())?;
            (0..n).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()).collect()
        };
        Ok(Login { place: place.clone(), salt: bytes("salt", SIZES.0).ok_or_else(bad)?, entropy: bytes("entropy", SIZES.1).ok_or_else(bad)? })
    }

    #[cfg(target_os = "linux")]
    pub fn put(&self, dev: &std::fs::File, macos: u64) -> Result<(), String> {
        self.write(dev, macos, &self.salt, &self.entropy)
    }

    /// The drive did not become one that starts: it may not keep the password's bytes either.
    #[cfg(target_os = "linux")]
    pub fn take_back(&self, dev: &std::fs::File, macos: u64) -> Result<(), String> {
        self.write(dev, macos, &[0; SIZES.0], &[0; SIZES.1])
    }

    /// `dev` is the whole drive and `macos` where its macOS partition begins. Nothing is written unless the user record is
    /// found there, and it is read back from the drive itself.
    #[cfg(target_os = "linux")]
    fn write(&self, dev: &std::fs::File, macos: u64, salt: &[u8], entropy: &[u8]) -> Result<(), String> {
        use std::os::{fd::AsRawFd, unix::fs::FileExt};
        let p = &self.place;
        let (at, len) = (macos + p.file.0, p.file.1 as usize);
        let inside = |o: u64, n: usize| o.checked_add(n as u64).is_some_and(|end| end <= len as u64);
        if len > 1 << 20 || !inside(p.salt, salt.len()) || !inside(p.entropy, entropy.len()) {
            return Err("the place for the password makes no sense".into());
        }
        // the volume was written through another device: what this one has cached of these blocks may be older
        let forget = || unsafe { libc::posix_fadvise(dev.as_raw_fd(), (at & !4095) as libc::off_t, (len + 8192) as libc::off_t, libc::POSIX_FADV_DONTNEED) };
        let read = || -> Result<Vec<u8>, String> {
            forget();
            let mut b = vec![0u8; len];
            dev.read_exact_at(&mut b, at).map_err(|e| format!("reading the user record: {e}"))?;
            Ok(b)
        };
        let with = |mut b: Vec<u8>, salt: &[u8], entropy: &[u8]| {
            b[p.salt as usize..][..salt.len()].copy_from_slice(salt);
            b[p.entropy as usize..][..entropy.len()].copy_from_slice(entropy);
            b
        };
        let blank = with(read()?, &[0; SIZES.0], &[0; SIZES.1]);
        if Sha256::digest(&blank).iter().map(|x| format!("{x:02x}")).collect::<String>() != p.sum {
            return Err("the user record is not where it was written".into());
        }
        let now = with(blank, salt, entropy);
        dev.write_all_at(&now, at).map_err(|e| format!("writing the user record: {e}"))?;
        dev.sync_data().map_err(|e| format!("flushing the user record: {e}"))?;
        if read()? != now { Err("the drive did not keep the user record".into()) } else { Ok(()) }
    }
}

#[cfg(all(test, target_os = "linux"))]
pub mod tests {
    use super::*;
    use std::os::unix::fs::FileExt;

    pub const SALT: [u8; 32] = [0xa5; 32];
    pub const ENTROPY: [u8; 128] = [0xc3; 128];
    /// A user record with a stand-in at `at` of `dev`'s macOS partition, and the login that belongs there.
    pub fn record(dev: &std::fs::File, macos: u64, at: u64) -> Login {
        let mut f = b"record".to_vec();
        f.resize(500, b'.');
        let mut blank = f.clone();
        for (o, n) in [(20, 32), (100, 128)] {
            f[o..o + n].fill(b'?');
            blank[o..o + n].fill(0);
        }
        dev.write_all_at(&f, macos + at).unwrap();
        let sum = Sha256::digest(&blank).iter().map(|x| format!("{x:02x}")).collect();
        Login { place: Place { file: (at, 500), salt: 20, entropy: 100, sum }, salt: SALT.into(), entropy: ENTROPY.into() }
    }
    pub fn read(dev: &std::fs::File, macos: u64, l: &Login) -> (Vec<u8>, Vec<u8>) {
        let mut b = vec![0u8; 500];
        dev.read_exact_at(&mut b, macos + l.place.file.0).unwrap();
        (b[20..52].to_vec(), b[100..228].to_vec())
    }

    #[test]
    fn the_password_goes_only_into_the_user_record() {
        let path = std::env::temp_dir().join(format!("anathema-login-{}", std::process::id()));
        let f = std::fs::File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        f.set_len(1 << 20).unwrap();
        let l = record(&f, 8192, 4096);
        // at another place there is something else: nothing is written
        let before = std::fs::read(&path).unwrap();
        assert!(l.put(&f, 4096).unwrap_err().contains("not where it was written"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        // put in, put in again after another cut with another password, taken back
        l.put(&f, 8192).unwrap();
        assert_eq!(read(&f, 8192, &l), (SALT.to_vec(), ENTROPY.to_vec()));
        let other = Login { place: l.place.clone(), salt: vec![1; 32], entropy: vec![2; 128] };
        other.put(&f, 8192).unwrap();
        assert_eq!(read(&f, 8192, &l), (vec![1; 32], vec![2; 128]));
        l.take_back(&f, 8192).unwrap();
        assert_eq!(read(&f, 8192, &l), (vec![0; 32], vec![0; 128]));
        let _ = std::fs::remove_file(&path);
    }
}
