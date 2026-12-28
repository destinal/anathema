//! `firmware`: puts a card's firmware onto an installed system that could not fetch it when macOS was installed.
//! Whoever asks sends bytes, and only bytes count: each file is known by its SHA-256 in the list built into this program.
//! Its name and folder come from that list, never from the caller; one file the list doesn't have, and nothing is written.

use crate::engine::{Answer, Bad, Engine, Peer, Proof, World};
use crate::files::Files;
use anathema_media::hash::sha256;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// The one list of the installer, the kexts and this.
const LIST: &str = include_str!("../../anathema-core/data/firmware.json");

/// One file as the list has it.
#[derive(Clone)]
struct Place {
    dir: String,
    name: String,
    licence: String,
    /// None: a licence or a notice
    part: Option<&'static str>,
}

/// By content. One content may have several names, for chips that want the same bytes under different ones.
pub struct List(BTreeMap<String, Vec<Place>>);

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

fn rows<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}

impl List {
    pub fn ours() -> Self {
        Self::of(&serde_json::from_str(LIST).expect("data/firmware.json, checked by the tests"))
    }

    pub fn of(l: &Value) -> Self {
        let mut all: BTreeMap<String, Vec<Place>> = BTreeMap::new();
        for licence in rows(l, "licences") {
            let dir = licence["dir"].as_str().or(l["dir"].as_str()).unwrap_or_default().to_string();
            let of = text(licence, "name");
            let mut add = |f: &Value, name: String, part| {
                all.entry(text(f, "sha256")).or_default().push(Place { dir: dir.clone(), name, licence: of.clone(), part });
            };
            for f in rows(l, "files").filter(|f| f["licence"] == licence["name"]) {
                let mut kexts = rows(l, "cards").filter(|c| rows(c, "files").any(|n| *n == f["file"])).flat_map(|c| rows(c, "kexts"));
                let part = match kexts.next().and_then(Value::as_str) {
                    Some("NVClean") => "graphics card",
                    Some("AnathemaBTFirmware") => "Bluetooth adapter",
                    _ => "Wi-Fi card",
                };
                add(f, text(f, "file"), Some(part));
            }
            add(licence, of.clone(), None);
            for n in rows(licence, "notices") {
                add(n, text(n, "path").replace('/', "-"), None);
            }
        }
        List(all)
    }

    /// The names of the files with this content.
    pub fn names(&self, sha256: &str) -> impl Iterator<Item = &str> {
        self.0.get(sha256).into_iter().flatten().map(|p| p.name.as_str())
    }

    /// What a person calls the card this file is for.
    pub fn part(&self, sha256: &str) -> Option<&'static str> {
        self.0.get(sha256)?.iter().find_map(|p| p.part)
    }
}

/// Opens `name` in the folder `at`, never through a link.
fn open_at(at: &File, name: &str, flags: i32) -> io::Result<File> {
    let c = CString::new(name)?;
    // SAFETY: an open folder and a string that ends in 0; the descriptor is ours alone
    unsafe {
        let fd = libc::openat(at.as_raw_fd(), c.as_ptr(), flags | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o600 as libc::c_uint);
        if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(File::from_raw_fd(fd)) }
    }
}

fn done(r: i32) -> io::Result<()> {
    if r == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// `dir` below `root`, made where it is missing. Every folder on the way is `owner`'s and nobody else can write in it.
fn folder(root: &Path, dir: &str, owner: u32) -> io::Result<File> {
    let mut at = File::open(root)?;
    for part in dir.split('/').filter(|p| !p.is_empty()) {
        let c = CString::new(part)?;
        // SAFETY: as in open_at
        let made = unsafe { libc::mkdirat(at.as_raw_fd(), c.as_ptr(), 0o755) } == 0;
        at = open_at(&at, part, libc::O_RDONLY | libc::O_DIRECTORY)?;
        if made {
            // SAFETY: an open folder
            done(unsafe { libc::fchmod(at.as_raw_fd(), 0o755) })?;
        }
        let m = at.metadata()?;
        if m.uid() != owner || m.mode() & 0o022 != 0 {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("others can write in the folder {part}")));
        }
    }
    Ok(at)
}

fn unlink(at: &File, name: &str) {
    if let Ok(c) = CString::new(name) {
        // SAFETY: as in open_at
        unsafe { libc::unlinkat(at.as_raw_fd(), c.as_ptr(), 0) };
    }
}

/// Writes one file under a name of its own, and reads back what is there now.
fn write_new(at: &File, name: &str, bytes: &[u8], sha: &str, owner: (u32, u32)) -> io::Result<()> {
    unlink(at, name);
    let mut f = open_at(at, name, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL)?;
    f.write_all(bytes)?;
    // SAFETY: an open file
    unsafe {
        done(libc::fchown(f.as_raw_fd(), owner.0, owner.1))?;
        done(libc::fchmod(f.as_raw_fd(), 0o644))?;
    }
    f.sync_all()?;
    f.rewind()?;
    let mut there = Vec::with_capacity(bytes.len());
    f.read_to_end(&mut there)?;
    if sha256(&there) != sha {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{name} is not what was written")));
    }
    Ok(())
}

/// All of them or none: the names change only when every file is written and right.
fn write(root: &Path, owner: (u32, u32), all: &[(&Place, &str, &[u8])]) -> io::Result<()> {
    let mut new: Vec<(File, String, &str)> = Vec::new();
    let mut put = || -> io::Result<()> {
        for (p, sha, bytes) in all {
            let at = folder(root, &p.dir, owner.0)?;
            let tmp = format!(".{}.new", p.name);
            new.push((at, tmp, &p.name));
            let (at, tmp, _) = new.last().expect("just added");
            write_new(at, tmp, bytes, sha, owner)?;
        }
        Ok(())
    };
    let r = put().and_then(|()| {
        new.iter().try_for_each(|(at, tmp, name)| {
            let (a, b) = (CString::new(tmp.as_str())?, CString::new(*name)?);
            // SAFETY: as in open_at; a link that has the name is replaced, not followed
            done(unsafe { libc::renameat(at.as_raw_fd(), a.as_ptr(), at.as_raw_fd(), b.as_ptr()) })
        })?;
        new.iter().try_for_each(|(at, _, _)| at.sync_all())
    });
    if r.is_err() {
        new.iter().for_each(|(at, tmp, _)| unlink(at, tmp));
    }
    r
}

/// `sent` in its folders below `root`, after the password.
pub fn add<W: World>(e: &Engine<W>, list: &List, root: &Path, owner: (u32, u32), peer: &Peer, sent: &Files, proof: &Proof, tell: &mut dyn FnMut(&str)) -> Answer {
    e.admin(peer)?;
    let no = |why: &str| Err(Bad("not-firmware", json!({"detail": why})));
    let mut all: Vec<(&Place, &str, &[u8])> = Vec::new();
    let mut seen = BTreeSet::new();
    for (_, bytes) in sent.iter() {
        let sha = sha256(bytes);
        let Some((sha, places)) = list.0.get_key_value(&sha) else { return no("a file that is not in the list") };
        if seen.insert(sha) {
            all.extend(places.iter().map(|p| (p, sha.as_str(), bytes.as_slice())));
        }
    }
    let parts: BTreeSet<&str> = all.iter().filter_map(|(p, ..)| p.part).collect();
    if parts.is_empty() {
        return no("no firmware in it");
    }
    // the maker's terms stay beside its files
    if all.iter().any(|(p, ..)| !all.iter().any(|(l, ..)| l.part.is_none() && l.name == p.licence)) {
        return no("without its licence");
    }
    let _work = e.work.lock().unwrap_or_else(|e| e.into_inner());
    tell("password");
    let parts = parts.into_iter().collect::<Vec<_>>().join(" and the ");
    e.world.password(peer, proof, &format!("Anathema wants to add the firmware for the {parts}.")).map_err(|c| Bad(c, json!({})))?;
    tell("writing");
    let _changes = e.changing();
    write(root, owner, &all).map_err(crate::engine::internal)?;
    Ok(json!({"files": all.len()}))
}
