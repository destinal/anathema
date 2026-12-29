//! The firmware of the PC's Wi-Fi card, added by an update of the whole system: nobody clicks anything for it. There is no
//! password question of its own; the update has had one. So this takes nothing from anybody: the cards are the ones macOS
//! sees, the files come out of the file this very update has brought, each known by its SHA-256 in the built-in list, which
//! also names the folder. No network. It runs in [`System::exchange`], after the files have changed places and before the
//! restart, so the driver finds the firmware at the new system's first start.
//!
//! Whatever goes wrong here, the update goes on: the app still offers the firmware by its button.

use crate::system::System;
use anathema_firmware::{complete, for_cards, sha256, write, Item, List, Place};
use anathema_mediapack::firmware::Files;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// What the update brings, one file with the firmware of every card.
pub const PACK: &str = "/Library/Anathema/Firmware/macos.firmware";
/// Our Wi-Fi driver, by its name in the list. Other cards' firmware is left to the button.
const DRIVER: &str = "AnxWiFi80211";
const PART: &str = "Wi-Fi card";
/// Left free on the drive.
const SPARE: u64 = 500 << 20;
/// The first may have ended with a power cut. A second end is this step's own fault, and an update must come to its end.
const TRIES: u8 = 2;

#[derive(Clone, Copy)]
pub struct CardSide<'a> {
    /// (vendor, device) of the PCI cards macOS sees
    pub pci: &'a dyn Fn() -> Vec<(u16, u16)>,
    /// free bytes on the system's drive
    pub free: &'a dyn Fn(&Path) -> Option<u64>,
    pub list: &'a dyn Fn() -> Value,
}

/// A PC without cards.
pub const NO_CARDS: CardSide<'static> = CardSide { pci: &Vec::new, free: &|_| None, list: &anathema_firmware::ours };

/// In the journal, from before the first change on: what going back takes away again.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Added {
    tries: u8,
    /// path and SHA-256, a licence before the files under it
    files: Vec<(String, String)>,
    folders: Vec<String>,
}

fn path(p: &Place) -> String {
    format!("{}/{}", p.dir, p.name)
}

impl System<'_> {
    /// `brought`: [`PACK`] is a file of this update. `save` writes the journal with what it is given.
    pub(crate) fn add_firmware(&self, brought: bool, done: &mut Added, save: &dyn Fn(&Added) -> Result<(), String>) -> String {
        if !brought {
            return "this update brings no firmware".into();
        }
        if done.tries >= TRIES {
            self.firmware_back(done);
            return "no Wi-Fi firmware added: it was tried before and never came to an end".into();
        }
        done.tries += 1;
        match self.try_firmware(done, save) {
            Ok(n) => n,
            Err(e) => {
                self.firmware_back(done);
                format!("no Wi-Fi firmware added, the app offers it: {e}")
            }
        }
    }

    fn try_firmware(&self, done: &mut Added, save: &dyn Fn(&Added) -> Result<(), String>) -> Result<String, String> {
        save(done)?;
        let raw = (self.cards.list)();
        let (list, pci) = (List::of(&raw), (self.cards.pci)());
        let wanted = for_cards(&raw, DRIVER, &pci);
        if wanted.is_empty() {
            return Ok(format!("no Wi-Fi card here that needs firmware ({} PCI devices)", pci.len()));
        }
        let at = self.paths.system(PACK);
        let pack = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(&at).map_err(|e| format!("{PACK}: {e}"))?;
        let room = pack.metadata().map_err(|e| e.to_string())?.len();
        let pack = Files::open(pack, 0, room).map_err(|e| format!("{PACK}: {e}"))?;
        let mut bytes = Vec::new();
        for sha in &wanted {
            let (sha, places) = list.get(sha).ok_or("the list names a file it doesn't have")?;
            let mut raw = [0u8; 32];
            for (i, b) in raw.iter_mut().enumerate() {
                *b = u8::from_str_radix(sha.get(2 * i..2 * i + 2).unwrap_or(""), 16).map_err(|e| e.to_string())?;
            }
            bytes.push((sha, places, pack.read(&raw).map_err(|e| format!("{}: {e}", places[0].name))?));
        }
        let mut all: Vec<Item> = bytes.iter().flat_map(|(sha, places, b)| places.iter().filter(|p| p.part.is_none_or(|x| x == PART)).map(move |p| (p, *sha, b.as_slice()))).collect();
        if !complete(&all) {
            return Err("a licence is missing".into());
        }
        all.sort_by_key(|(p, ..)| (p.part.is_some(), &p.name));
        let mut new = Vec::new();
        for i in all {
            let p = path(i.0);
            match fs::symlink_metadata(self.paths.system(&p)) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => new.push(i),
                Err(e) => return Err(format!("{p}: {e}")),
                Ok(m) if m.is_file() && fs::read(self.paths.system(&p)).is_ok_and(|b| sha256(&b) == i.1) => {}
                // going back could not bring it back
                Ok(_) => return Err(format!("{p} is there already, with something else in it")),
            }
        }
        if new.is_empty() {
            return Ok("the Wi-Fi card's firmware is there already".into());
        }
        let need: u64 = new.iter().map(|(.., b)| b.len() as u64).sum::<u64>() + SPARE;
        if let Some(free) = (self.cards.free)(self.paths.root()).filter(|f| *f < need) {
            return Err(format!("the drive is almost full ({} MB free)", free >> 20));
        }
        for (p, sha, _) in &new {
            let f = (path(p), sha.to_string());
            if !done.files.contains(&f) {
                done.files.push(f);
            }
            for (i, _) in p.dir.match_indices('/').skip(1).chain([(p.dir.len(), "")]) {
                let d = p.dir[..i].to_string();
                if fs::symlink_metadata(self.paths.system(&d)).is_err() && !done.folders.contains(&d) {
                    done.folders.push(d);
                }
            }
        }
        save(done)?;
        // SAFETY: no arguments
        let me = unsafe { (libc::geteuid(), libc::getegid()) };
        let owner = if me.0 == 0 { (0, 0) } else { me };
        write(&self.paths.system("/"), owner, &new, self.before_write).map_err(|e| e.to_string())?;
        Ok(format!("{} files of the Wi-Fi card's firmware added, without a password question of its own", new.len()))
    }

    /// Takes away what [`System::add_firmware`] added, and only that: a file with other contents stays, and so do a licence
    /// and its notices while files are under it (the button may have added some since). Can be done again after a power cut.
    pub(crate) fn firmware_back(&self, done: &Added) {
        if done.files.is_empty() {
            return;
        }
        let list = List::of(&(self.cards.list)());
        let ours: BTreeSet<&str> = done.files.iter().map(|f| f.0.as_str()).collect();
        let root = fs::canonicalize(self.paths.system("/")).unwrap_or_default();
        for (p, sha) in done.files.iter().rev() {
            let (at, (dir, name)) = (self.paths.system(p), p.rsplit_once('/').unwrap_or_default());
            // through a link it would be somebody else's file
            if dir.is_empty() || fs::canonicalize(at.parent().unwrap()).ok() != Some(root.join(&dir[1..])) {
                continue;
            }
            let _ = fs::remove_file(self.paths.system(&format!("{dir}/.{name}.new")));
            let needed = list.get(sha).is_some_and(|(_, places)| {
                let terms = places.iter().find(|q| q.part.is_none() && path(q) == *p);
                terms.is_some_and(|t| list.places().any(|q| q.part.is_some() && q.licence == t.licence && !ours.contains(path(q).as_str()) && self.paths.system(&path(q)).exists()))
            });
            if !needed && fs::symlink_metadata(&at).is_ok_and(|m| m.is_file()) && fs::read(&at).is_ok_and(|b| sha256(&b) == *sha) {
                (self.before_write)();
                let _ = fs::remove_file(&at);
            }
        }
        for d in done.folders.iter().rev() {
            let _ = fs::remove_dir(self.paths.system(d));
        }
    }
}
