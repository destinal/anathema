//! Ready files for TEST installations (cargo feature `ready-files`, never in a release): translations an earlier
//! run of the same m27aot made from the same program with the same parameters are copied instead of made again.
//!
//! The store is one file, or a drive of its own in a VM: an append-only list of records. A test image names
//! itself with /etc/anathema/ready-files; only then are drives looked at. On a host ANATHEMA_READY=FILE names it.
//! Only m27aot's own output goes in, before importcheck changes the files for the caches of one build.
//! Every record carries its SHA-256, checked on each copy: a damaged one is translated again.

use crate::ev;
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// The first block of a store. The image scripts look for this text in programs, to keep them out of releases.
pub const MAGIC: &[u8] = b"ANATHEMA-TEST ready files 1\n";
const RECORD: &[u8; 8] = b"ANTRDY1\n";
const BLOCK: u64 = 512;
/// What a test image has and a release image must not have.
const MARKER: &str = "/etc/anathema/ready-files";

type Sum = [u8; 32];

pub struct Store {
    file: File,
    writable: bool,
    /// key -> (where the data starts, its length, its SHA-256)
    index: Mutex<HashMap<Sum, (u64, u64, Sum)>>,
    /// where the next record goes
    end: Mutex<u64>,
    pub taken: AtomicUsize,
    pub kept: AtomicUsize,
    size: u64,
}

fn padded(n: u64) -> u64 {
    n.div_ceil(BLOCK) * BLOCK
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let rw = OpenOptions::new().read(true).write(true).create(!path.exists()).open(path);
        let writable = rw.is_ok();
        let file = match rw {
            Ok(f) => f,
            Err(_) => File::open(path)?,
        };
        let is_file = file.metadata()?.is_file();
        let size = std::io::Seek::seek(&mut &file, std::io::SeekFrom::End(0))?;
        let mut first = [0u8; BLOCK as usize];
        if is_file && size == 0 && writable {
            first[..MAGIC.len()].copy_from_slice(MAGIC);
            file.write_all_at(&first, 0)?;
        } else {
            file.read_exact_at(&mut first, 0).context("the store has no first block")?;
            ensure!(first.starts_with(MAGIC), "{} is not a store of ready files", path.display());
        }
        // a drive ends where it ends; a plain file grows
        let limit = if is_file { u64::MAX } else { size };
        let (mut index, mut at) = (HashMap::new(), BLOCK);
        let mut h = [0u8; BLOCK as usize];
        while file.read_exact_at(&mut h, at).is_ok() {
            let sum: Sum = Sha256::digest(&h[..80]).into();
            if &h[..8] != RECORD || h[80..112] != sum {
                break;
            }
            let len = u64::from_le_bytes(h[8..16].try_into().unwrap());
            let Some(next) = (at + BLOCK).checked_add(padded(len)).filter(|&n| n <= limit) else { break };
            index.insert(h[16..48].try_into().unwrap(), (at + BLOCK, len, h[48..80].try_into().unwrap()));
            at = next;
        }
        Ok(Store { file, writable, index: Mutex::new(index), end: Mutex::new(at), taken: AtomicUsize::new(0), kept: AtomicUsize::new(0), size: limit })
    }

    pub fn len(&self) -> usize {
        self.index.lock().unwrap().len()
    }

    /// Copies the entry to `to`. False when there is none, or it is damaged.
    pub fn take(&self, key: &Sum, to: &Path) -> Result<bool> {
        let Some((start, len, want)) = self.index.lock().unwrap().get(key).copied() else { return Ok(false) };
        let tmp = to.with_extension("ready.tmp");
        let out = File::create(&tmp)?;
        let (mut h, mut buf, mut at) = (Sha256::new(), vec![0u8; 1 << 20], 0u64);
        let mut whole = true;
        while at < len {
            let n = (len - at).min(buf.len() as u64) as usize;
            if self.file.read_exact_at(&mut buf[..n], start + at).is_err() {
                whole = false;
                break;
            }
            h.update(&buf[..n]);
            out.write_all_at(&buf[..n], at)?;
            at += n as u64;
        }
        if !whole || Sum::from(h.finalize()) != want {
            let _ = fs::remove_file(&tmp);
            self.index.lock().unwrap().remove(key);
            ev::warn("a ready file is damaged: translating that program");
            return Ok(false);
        }
        // as m27aot leaves it
        fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        fs::rename(&tmp, to)?;
        self.taken.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    }

    /// Adds a file under `key`, when the store can be written and has room.
    pub fn keep(&self, key: &Sum, from: &Path) -> Result<bool> {
        if !self.writable || self.index.lock().unwrap().contains_key(key) {
            return Ok(false);
        }
        let data = fs::read(from)?;
        let sum: Sum = Sha256::digest(&data).into();
        let mut h = [0u8; BLOCK as usize];
        h[..8].copy_from_slice(RECORD);
        h[8..16].copy_from_slice(&(data.len() as u64).to_le_bytes());
        h[16..48].copy_from_slice(key);
        h[48..80].copy_from_slice(&sum);
        let hsum = Sha256::digest(&h[..80]);
        h[80..112].copy_from_slice(&hsum);
        let mut end = self.end.lock().unwrap();
        let at = *end;
        let next = at + BLOCK + padded(data.len() as u64);
        if next > self.size {
            return Ok(false);
        }
        let mut data = data;
        let len = data.len() as u64;
        data.resize(padded(len) as usize, 0);
        // the header last: a record cut off in the middle is not one
        self.file.write_all_at(&data, at + BLOCK)?;
        self.file.write_all_at(&h, at)?;
        *end = next;
        self.index.lock().unwrap().insert(*key, (at + BLOCK, len, sum));
        self.kept.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    }

    /// What this run took and added, said in the log and made to last.
    pub fn report(&self) {
        if self.writable {
            let _ = self.file.sync_all();
        }
        ev::log(format!(
            "TEST: uses ready files: {} programs taken from the store, {} added to it",
            self.taken.load(Ordering::Relaxed),
            self.kept.load(Ordering::Relaxed)
        ));
    }
}

/// The store of this run, looked for once.
pub fn store() -> Option<&'static Store> {
    static STORE: OnceLock<Option<Store>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            let path = find()?;
            match Store::open(&path) {
                Ok(s) => {
                    ev::warn(format!("TEST: uses ready files: {} with {} programs{}", path.display(), s.len(), if s.writable { "" } else { ", read-only" }));
                    Some(s)
                }
                Err(e) => {
                    ev::warn(format!("TEST: the store of ready files cannot be used: {e:#}"));
                    None
                }
            }
        })
        .as_ref()
}

fn find() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("ANATHEMA_READY") {
        return Some(p.into());
    }
    if !Path::new(MARKER).exists() {
        return None;
    }
    let mut drives: Vec<_> = fs::read_dir("/sys/block").ok()?.flatten().map(|e| Path::new("/dev").join(e.file_name())).collect();
    drives.sort();
    let found = drives.into_iter().find(|d| {
        let mut b = [0u8; 64];
        File::open(d).and_then(|f| f.read_exact_at(&mut b, 0)).is_ok() && b.starts_with(MAGIC)
    });
    if found.is_none() {
        ev::warn("TEST: this image can use ready files, but no drive has any");
    }
    found
}

/// Set by `ready-fill`: root::aot() ends with the translations.
pub static FILLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `ready-fill --out OUT --assets ASSETS [--jobs N]`: the aot step alone, over OUT/inputs of an earlier extraction,
/// with the arguments the graphical installer uses. Fills the store ANATHEMA_READY names without an installation.
pub fn fill(a: &crate::Args) -> Result<()> {
    ensure!(std::env::var_os("ANATHEMA_READY").is_some(), "ANATHEMA_READY has to name the store");
    let out = PathBuf::from(a.need("out")?);
    let ctx = crate::build::Ctx {
        cache: out.join("no-cache"),
        out: out.clone(),
        assets: crate::build::assets_dir(a)?,
        jobs: a.opt("jobs").map(str::parse).transpose().context("--jobs")?.unwrap_or(4),
        store: anathema_media::m27::Store::Tree,
        image_from_entries: true,
        clang: None,
        aot_backend: "cranelift".into(),
        aot_glue: "cranelift".into(),
        test_vm: false,
        every_program: true,
        pci: None,
        classes: Vec::new(),
    };
    FILLING.store(true, Ordering::Relaxed);
    crate::root::aot(&ctx, "all", None, &out.join("aot"))
}

/// Everything m27aot's output depends on. `aot_key` covers m27aot's own bytes, the runtime, backend, glue and build.
pub fn key(aot_key: &str, program: &str, src: &Path) -> Result<Sum> {
    let mut env: Vec<(String, String)> =
        std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())).filter(|(k, _)| k.starts_with("M27AOT_")).collect();
    env.sort();
    key_of(aot_key, program, &fs::read(src)?, &env)
}

fn key_of(aot_key: &str, program: &str, src: &[u8], env: &[(String, String)]) -> Result<Sum> {
    let mut h = Sha256::new();
    // each part with its length: no two lists of parts give the same bytes
    let mut part = |b: &[u8]| {
        h.update((b.len() as u64).to_le_bytes());
        h.update(b);
    };
    part(b"translation 1");
    part(aot_key.as_bytes());
    part(program.as_bytes());
    part(src);
    for (k, v) in env {
        part(k.as_bytes());
        part(v.as_bytes());
    }
    Ok(h.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("anathema-ready-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_file_comes_back_as_it_went_in_also_after_opening_again() {
        let d = dir("round");
        let (a, b, out) = (d.join("a"), d.join("b"), d.join("out"));
        fs::write(&a, vec![7u8; 1_300_001]).unwrap();
        fs::write(&b, b"small").unwrap();
        let s = Store::open(&d.join("store")).unwrap();
        assert!(!s.take(&[1; 32], &out).unwrap());
        assert!(s.keep(&[1; 32], &a).unwrap() && s.keep(&[2; 32], &b).unwrap());
        assert!(!s.keep(&[1; 32], &b).unwrap(), "an entry is never replaced");
        drop(s);
        let s = Store::open(&d.join("store")).unwrap();
        assert_eq!(s.len(), 2);
        assert!(s.take(&[1; 32], &out).unwrap());
        assert_eq!(fs::read(&out).unwrap(), fs::read(&a).unwrap());
        assert!(s.take(&[2; 32], &out).unwrap());
        assert_eq!(fs::read(&out).unwrap(), b"small");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_damaged_entry_is_not_used() {
        let d = dir("damaged");
        let (a, st, out) = (d.join("a"), d.join("store"), d.join("out"));
        fs::write(&a, vec![7u8; 5000]).unwrap();
        Store::open(&st).unwrap().keep(&[1; 32], &a).unwrap();
        // one byte of the data: block 0 is the store's, block 1 the record's header
        OpenOptions::new().write(true).open(&st).unwrap().write_all_at(&[8], 2 * BLOCK + 100).unwrap();
        let s = Store::open(&st).unwrap();
        assert!(!s.take(&[1; 32], &out).unwrap());
        assert!(!out.exists());
        // and it can be put right
        assert!(s.keep(&[1; 32], &a).unwrap() && s.take(&[1; 32], &out).unwrap());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_record_cut_off_is_written_over() {
        let d = dir("cut");
        let (a, st) = (d.join("a"), d.join("store"));
        fs::write(&a, vec![7u8; 5000]).unwrap();
        let s = Store::open(&st).unwrap();
        s.keep(&[1; 32], &a).unwrap();
        let end = *s.end.lock().unwrap();
        s.keep(&[2; 32], &a).unwrap();
        s.file.write_all_at(&[0; 512], end).unwrap();
        let s = Store::open(&st).unwrap();
        assert_eq!((s.len(), *s.end.lock().unwrap()), (1, end));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn every_input_of_the_translation_is_in_the_key() {
        let env = |v: &str| vec![("M27AOT_X".to_string(), v.to_string())];
        let k = |a: &str, p: &str, s: &[u8], e: &[(String, String)]| key_of(a, p, s, e).unwrap();
        let all = [k("t", "p", b"s", &[]), k("u", "p", b"s", &[]), k("t", "q", b"s", &[]), k("t", "p", b"x", &[]), k("t", "p", b"s", &env("1")), k("t", "p", b"s", &env("2")), k("tp", "", b"s", &[])];
        for (i, a) in all.iter().enumerate() {
            assert!(all[i + 1..].iter().all(|b| a != b));
        }
        assert_eq!(all[0], k("t", "p", b"s", &[]));
    }

    #[test]
    fn something_else_is_not_taken_for_a_store() {
        let d = dir("other");
        fs::write(d.join("x"), vec![0u8; 4096]).unwrap();
        assert!(Store::open(&d.join("x")).is_err());
        fs::remove_dir_all(&d).unwrap();
    }
}
