//! The password goes in last: `build --password-last` makes the volume with a stand-in where the user record holds what
//! macOS checks the password against, and writes down where that is. Whoever finishes the drive puts the real bytes there
//! (they are as long as the stand-in). Until then the drive holds nothing a password could be guessed from.
//!
//! The record is a plain file of one block, and APFS has no checksum over the contents of files, so changing those bytes
//! where they lie changes nothing else on the volume.

use crate::payload::{self, ENTROPY, SALT};
use anathema_media::{apfs, durable};
use anathema_rootapply::Account;
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::path::Path;

/// In OUT: where the bytes are ([`Place`]), and the random id an installation has instead of one made from its password.
pub const PLACE: &str = "login-place.json";
const ID: &str = "login-id";

/// What the stand-in says. No password leads to it: it would have to be one whose PBKDF2 output is this text.
const STAND_IN: &[u8; 16] = b"no password yet ";

/// Where the salt and the entropy are on the volume.
#[derive(Debug, PartialEq)]
pub struct Place {
    /// the user record: its first byte, counted from the start of the container, and its length
    pub file: (u64, u64),
    /// both counted from the start of the file
    pub salt: u64,
    pub entropy: u64,
    /// sha256 of the file with zeros in both places: whoever writes there makes sure first that it is this file
    pub sum: String,
}

impl Place {
    pub fn text(&self) -> String {
        serde_json::json!({"file": [self.file.0, self.file.1], "salt": self.salt, "entropy": self.entropy, "sum": self.sum}).to_string()
    }
}

/// The account as it is built into the volume, and the stamp that stands for it. A new password changes neither.
pub fn stand_in(names: &Account, out: &Path) -> Result<(Account, String)> {
    ensure!(names.kcpassword.is_none(), "an account that logs in by itself cannot get its password last");
    let file = out.join(ID);
    let id = match std::fs::read_to_string(&file) {
        Ok(s) if s.len() == 32 => s,
        _ => {
            let s: String = payload::random::<16>()?.iter().map(|b| format!("{b:02x}")).collect();
            durable::write(&file, s.as_bytes())?;
            s
        }
    };
    let a = Account { user: names.user.clone(), full_name: names.full_name.clone(), shd: payload::shadow(&STAND_IN.repeat(SALT / 16), &STAND_IN.repeat(ENTROPY / 16))?, kcpassword: None };
    let stamp = format!("{} {id}", payload::account_stamp(&a));
    Ok((a, stamp))
}

/// Finds the stand-in on the volume that was written to `volume` (a partition or an image of the bare container).
pub fn find(volume: &Path, user: &str) -> Result<Place> {
    let c = apfs::open_image(volume)?;
    let v = c.open_volume(0)?;
    let ino = v.lookup(&format!("private/var/db/dslocal/nodes/Default/users/{user}.plist"), false).context("the user record")?;
    ensure!(!ino.compressed(), "the user record is compressed");
    let bytes = v.read_file(&ino)?;
    let at = v.one_piece(&ino)?.context("the user record is not in one piece")?;
    // a binary plist: data of N bytes is 0x4f 0x10 N and the bytes, also inside the plist the record holds as data
    let one = |n: usize| -> Result<u64> {
        let mut want = vec![0x4f, 0x10, n as u8];
        want.extend(STAND_IN.repeat(n / 16));
        let hits: Vec<usize> = bytes.windows(want.len()).enumerate().filter(|(_, w)| *w == want).map(|(i, _)| i + 3).collect();
        ensure!(hits.len() == 1, "the user record has the stand-in of {n} bytes {} times", hits.len());
        Ok(hits[0] as u64)
    };
    let (salt, entropy) = (one(SALT)?, one(ENTROPY)?);
    let mut blank = bytes;
    blank[salt as usize..][..SALT].fill(0);
    blank[entropy as usize..][..ENTROPY].fill(0);
    Ok(Place { file: (at, blank.len() as u64), salt, entropy, sum: format!("{:x}", Sha256::digest(&blank)) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::FileExt;

    fn has(all: &[u8], what: &[u8]) -> bool {
        all.windows(what.len()).any(|w| w == what)
    }

    /// The volume as it lies on the drive until the last step holds neither the hash nor its salt; with both put in place
    /// it is byte for byte the volume that would have been built with them.
    #[test]
    fn the_volume_gets_the_hash_last_and_is_then_the_same() {
        let d = std::env::temp_dir().join(format!("anathema-login-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (real, stamp) = payload::credentials(&d.join("account.json"), "ada", "Ada Lovelace", "correct horse", false).unwrap();
        let (stand, id) = stand_in(&real, &d).unwrap();
        assert_eq!(stand_in(&real, &d).unwrap(), (stand.clone(), id.clone()), "carried on: the same");
        assert!(!id.contains(&stamp) && stand.shd.len() == real.shd.len());
        let other = payload::credentials(&d.join("other.json"), "ada", "Ada Lovelace", "another one", false).unwrap().0;
        assert_eq!(stand_in(&other, &d).unwrap().1, id, "a new password builds nothing again");

        let image = |name: &str, a: &Account| {
            let users = d.join(name).join("private/var/db/dslocal/nodes/Default/users");
            std::fs::create_dir_all(&users).unwrap();
            let mut r = plist::Dictionary::new();
            r.insert("name".into(), plist::Value::Array(vec!["ada".into()]));
            r.insert("ShadowHashData".into(), plist::Value::Array(vec![plist::Value::Data(payload::unbase64(&a.shd).unwrap())]));
            plist::Value::Dictionary(r).to_file_binary(users.join("ada.plist")).unwrap();
            let (t, _) = crate::build::host_tree(&d.join(name), "").unwrap();
            let img = d.join(format!("{name}.img"));
            anathema_media::apfs_tree_write::write(&t, &img, &crate::build::volume_opts("x", false, 600 << 20)).unwrap();
            img
        };
        let (a, b) = (image("stand", &stand), image("real", &real));
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(d.join("account.json")).unwrap()).unwrap();
        let last = |k: &str| -> Vec<u8> { let s = saved["last"][k].as_str().unwrap(); (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect() };
        let (salt, entropy) = (last("salt"), last("entropy"));
        assert_eq!((salt.len(), entropy.len()), (SALT, ENTROPY));
        let before = std::fs::read(&a).unwrap();
        for secret in [&salt[..], &entropy[..], &b"correct horse"[..]] {
            assert!(!has(&before, secret));
        }
        let p = find(&a, "ada").unwrap();
        assert!(find(&b, "ada").is_err(), "no stand-in there");
        let f = std::fs::File::options().write(true).open(&a).unwrap();
        f.write_all_at(&salt, p.file.0 + p.salt).unwrap();
        f.write_all_at(&entropy, p.file.0 + p.entropy).unwrap();
        let (now, want) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        assert!(now != before && now == want);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
