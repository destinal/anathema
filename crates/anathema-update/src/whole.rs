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
use std::time::Duration;

const LOOK_EVERY: Duration = Duration::from_secs(5);
const STEADY: u32 = 120 / 5;
const GIVE_UP: u32 = 900 / 5;

/// `look`: which processes show the login window, None while one is missing. True once they stayed the same for two
/// minutes, false after a quarter of an hour without that.
pub fn steady(look: &dyn Fn() -> Option<String>, nap: &dyn Fn(Duration)) -> bool {
    let (mut last, mut same) = (None, 0);
    for _ in 0..GIVE_UP {
        let now = look();
        same = if now.is_some() && now == last { same + 1 } else { 0 };
        if same == STEADY {
            return true;
        }
        last = now;
        nap(LOOK_EVERY);
    }
    false
}

/// The process ids of WindowServer and loginwindow, out of `ps -axo pid=,comm=`.
pub fn login_window(ps: &str) -> Option<String> {
    let of = |name: &str| ps.lines().find(|l| l.ends_with(name)).and_then(|l| l.split_whitespace().next());
    Some(format!("{} {}", of("/WindowServer")?, of("/loginwindow")?))
}

impl Updater<'_> {
    pub(crate) fn system(&self) -> System<'_> {
        System { paths: self.paths.clone(), session: self.session.clone(), first_uid: crate::home::FIRST_UID, before_write: self.before_write, forget_items: self.forget_items, login_list: self.login_list, apps: self.apps }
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

    pub(crate) fn system_moves(&self) -> Result<(), String> {
        self.system().exchange()
    }

    /// True: restart now.
    pub(crate) fn settle_system(&self) -> Result<bool, String> {
        let s = self.system();
        let Some((version, before)) = s.stage()? else { return Ok(false) };
        if let Some([at, ..]) = self.on_esp(PENDING, ["session=", "version=", "previous="])? {
            if !self.session.is_empty() && at == self.session {
                return Ok(false); // installed in this session: the restart is still to come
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
        if s.settle(boot)? == Settled::Restart {
            return Ok(true);
        }
        if boot == BootFiles::New && read_install(&self.paths)?["system"] == version.as_str() && s.stage()?.is_some_and(|x| x.1 == Stage::Old) {
            // the system's files could not all be replaced and went back
            self.log(&format!("system update {version}: its files went back, now the boot files"));
            return match self.rollback() {
                Outcome::Failed => Err("the boot files could not go back".into()),
                _ => Ok(true),
            };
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

    /// A start on new system files that nobody confirmed yet: reaching the helper is not enough, the login window has to.
    pub(crate) fn system_on_trial(&self) -> bool {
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
