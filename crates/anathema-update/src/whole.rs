//! The update of the whole system (`system`) and the boot files belong together. This is what the helper does about it
//! at every start, before the update is confirmed and before anybody logs in: both new, or both old.

use crate::manifest::at_least;
use crate::state::read_install;
use crate::system::{BootFiles, Parts, Settled, Stage, System};
use crate::programs::on_disk;
use crate::trustlist::{List, LAST_UPDATE, WHOLE_UPDATE};
use crate::{macho, trustlist};
use crate::updater::{exists, fe, open_fs, Outcome, Updater, PENDING, ROLLED_BACK};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;

impl Updater<'_> {
    pub fn system(&self) -> System<'_> {
        System { paths: self.paths.clone(), session: self.session.clone(), first_uid: crate::home::FIRST_UID, before_write: self.before_write, forget_items: self.forget_items, login_list: self.login_list, pmset: self.pmset, apps: self.apps, cards: crate::firmware::CardSide { free: self.free, ..self.cards } }
    }

    /// `key=` of a file the updater or the loader left on the boot partition; None: no such file.
    fn on_esp(&self, file: &str, keys: [&str; 3]) -> Result<Option<[String; 3]>, String> {
        let fs = open_fs(self.esp)?;
        let root = fs.root_dir();
        if !exists(&root, file)? {
            return Ok(None);
        }
        let mut b = Vec::new();
        root.open_file(file).map_err(fe)?.read_to_end(&mut b).map_err(fe)?;
        let text = String::from_utf8_lossy(&b);
        Ok(Some(keys.map(|k| text.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("").to_string())))
    }

    /// Which boot files are in place, as seen from the update to `version`.
    fn boot_files(&self, version: &str) -> Result<BootFiles, String> {
        if let Some([v, previous, reason]) = self.on_esp(ROLLED_BACK, ["version=", "previous=", "reason="])? {
            // the installer's spare copy of the collection replaces one file and undoes no update
            if v == version && !(reason == "damaged" && previous == v) {
                return Ok(BootFiles::Old);
            }
        }
        let applied: Value = fs::read(self.paths.applied()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if applied["version"] == version && !applied["undoing"].is_null() {
            return Ok(BootFiles::Old);
        }
        // a later update of the boot files alone stands on this one's system files
        let has = read_install(&self.paths)?["system"].as_str().unwrap_or("").to_string();
        Ok(if at_least(&has, version)? { BootFiles::New } else { BootFiles::Old })
    }

    /// The list of system programs for this Mac, and the installed collection with it. The update's collection is the one
    /// macOS starts with after a cut anywhere in the exchange, and the installed one is what the loader goes back to, with
    /// the new programs in place: so both list the old and the new programs. What is on it comes from the update's signed
    /// list and from this Mac's, nothing else. Out go the programs the update before this one replaced: the list never
    /// holds more than two versions.
    pub(crate) fn system_list(&self, parts: &Parts, installed: &[u8], new: &[u8]) -> Result<(List, Option<Vec<u8>>), String> {
        let theirs = trustlist::read(new).ok_or("its kext collection has no whole list of system programs")?;
        let ours = match trustlist::slot_there(installed)? {
            // up to 0.1.2: every program may run, and the update's list has the old ones
            false => None,
            true => Some(trustlist::read(installed).ok_or("this Mac's list of system programs is damaged")?),
        };
        let mut list = theirs.clone();
        if let Some(ours) = &ours {
            let marked: BTreeSet<_> = ours.entries.iter().filter(|(_, e)| e.1 & (LAST_UPDATE | WHOLE_UPDATE) != 0).map(|(h, _)| *h).collect();
            let there = on_disk(&self.paths.system("/"), &marked);
            for (h, e) in ours.entries.iter().filter(|(h, _)| !marked.contains(*h) || there.contains(*h)) {
                list.entries.entry(*h).or_insert(*e);
            }
        }
        let dir = self.system().prepared(&parts.version);
        let mut sides = [BTreeSet::new(), BTreeSet::new()];
        for p in parts.files.iter().filter(|p| !p.own) {
            for (i, (file, on)) in [(self.paths.system(&p.path), &list), (dir.join(&p.path[1..]), &theirs)].into_iter().enumerate() {
                let Some(s) = fs::File::open(&file).ok().and_then(|mut f| macho::read(&mut f, false)) else { continue };
                if !s.hashes.iter().any(|(h, _)| on.has(h)) {
                    return Err(format!("{} is not on the list of system programs", p.path));
                }
                sides[i].extend(s.hashes.iter().map(|(h, _)| *h));
            }
        }
        for (h, e) in &mut list.entries {
            e.1 &= !(LAST_UPDATE | WHOLE_UPDATE);
            if sides[0].contains(h) != sides[1].contains(h) {
                e.1 |= WHOLE_UPDATE;
            }
        }
        let earlier = match ours {
            None => None,
            Some(_) => {
                let mut kc = installed.to_vec();
                trustlist::put(&mut kc, &list)?;
                Some(kc)
            }
        };
        Ok((list, earlier))
    }

    /// Looks at every file once more, then writes down that the exchange begins.
    pub(crate) fn system_begins(&self, parts: &Parts, old_items: bool) -> Result<(), String> {
        if self.session.is_empty() {
            return Err("this start can't be told from the next one".into());
        }
        let (s, said) = (self.system(), std::cell::Cell::new(0));
        s.ready_saying(parts, &|done| {
            // the app takes silence for a helper that hangs
            if (done * 100.0) as u32 > said.get() {
                said.set((done * 100.0) as u32);
                self.set("working", "apply", &parts.version, "copy", 0.1 + 0.2 * done, "Checking the new system files.");
            }
        })?;
        if let Some(l) = &parts.layer {
            self.set("working", "apply", &parts.version, "copy", 0.3, "Copying the graphics drivers.");
            s.place_layer(l, &self.whole_folder(&parts.version).join("kit/layer"))?;
        }
        s.begin(old_items)
    }

    /// The exchange itself is only ever made here, at a start: the kernel that installed the update knows nothing of the new
    /// programs and refuses them, and then not even the restart works. The one that runs now came with the update and lists
    /// both sides. True: restart now.
    pub(crate) fn settle_system(&self) -> Result<bool, String> {
        let s = self.system();
        let Some((version, before)) = s.stage()? else { return Ok(false) };
        if let Some([at, ..]) = self.on_esp(PENDING, ["session=", "version=", "previous="])? {
            if !self.session.is_empty() && at == self.session {
                return Ok(false); // installed in this session, by a kernel that would refuse the new programs
            }
        }
        if s.begun_here()? {
            // the helper ended before it touched the boot files, and so before any system file: no need to restart
            return self.system_undone(&version).map(|_| false);
        }
        // the boot files first: an update cut short among them goes back, an undo goes on
        self.mend();
        self.finish_cut()?;
        if s.stage()?.map(|x| x.1) != Some(before) {
            return Ok(true);
        }
        let boot = self.boot_files(&version)?;
        let moves = matches!((before, boot), (Stage::Exchanging, BootFiles::New) | (Stage::GoingBack, _) | (Stage::Exchanging | Stage::New | Stage::Confirmed, BootFiles::Old));
        // on nobody's desktop; but files of both sides must not stay beside each other, and then macOS asks before it restarts
        let can_wait = moves && before == Stage::Exchanging && boot == BootFiles::New && s.untouched()?;
        if can_wait && self.room_to_start().is_err() {
            self.wait_for_room(&version);
            return Ok(false);
        }
        if moves && !(self.hold)() && can_wait {
            self.wait_for_the_next_start();
            return Ok(false);
        }
        if s.settle(boot)? == Settled::Restart {
            if before == Stage::Exchanging && s.stage()?.is_some_and(|x| x.1 == Stage::New) {
                // nobody could log in to the new system yet: it still has all its starts
                self.start_does_not_count("its files are in place");
                self.room_was_made(&version);
            }
            return Ok(true);
        }
        if boot == BootFiles::New && read_install(&self.paths)?["system"] == version.as_str() && s.stage()?.is_some_and(|x| x.1 == Stage::Old) {
            // the system's files could not all be replaced and went back
            self.log(&format!("system update {version}: its files went back, now the boot files"));
            if self.rollback() == Outcome::Failed {
                return Err("the boot files could not go back".into());
            }
            let old = read_install(&self.paths)?["system"].as_str().unwrap_or("").to_string();
            self.set("rolled-back", "rollback", &version, "check", 1.0, &format!("The new system files of {version} could not be put in place, so Anathema went back to {old}."));
            return Ok(true);
        }
        Ok(false)
    }

    /// Before the boot files go back: the collection in use lists the old and the new programs, the earlier one doesn't.
    pub(crate) fn system_undone(&self, version: &str) -> Result<(), String> {
        let s = self.system();
        match s.stage()? {
            Some((v, stage)) if v == version && !matches!(stage, Stage::Ready | Stage::Old) => s.undo(),
            _ => Ok(()),
        }
    }

    /// A start on new system files that nobody confirmed yet: reaching the helper is not enough, somebody has to get in.
    pub fn system_on_trial(&self) -> bool {
        let s = self.system();
        matches!(s.stage(), Ok(Some((_, Stage::New)))) && !s.begun_here().unwrap_or(false)
    }

    pub(crate) fn confirm_system(&self) {
        let s = self.system();
        // the helper can run again in the start that installed the update
        if let Err(e) = s.begun_here().and_then(|here| if here { Ok(()) } else { s.confirm() }) {
            self.log(&format!("system update: {e}"));
        }
    }
}
