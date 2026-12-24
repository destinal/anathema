//! The update of the whole system (`system`) and the boot files belong together. This is what the helper does about it
//! at every start, before the update is confirmed and before anybody logs in: both new, or both old.

use crate::state::read_install;
use crate::system::{BootFiles, Settled, Stage, System};
use crate::updater::{exists, fe, open_fs, Outcome, Updater, PENDING, ROLLED_BACK};
use serde_json::Value;
use std::fs;
use std::io::Read;

impl Updater<'_> {
    fn system(&self) -> System<'_> {
        System { paths: self.paths.clone(), session: self.session.clone(), first_uid: crate::home::FIRST_UID, before_write: self.before_write }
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
        Ok(if read_install(&self.paths)?["system"] == version { BootFiles::New } else { BootFiles::Old })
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
        if boot == BootFiles::New && s.stage()?.is_some_and(|x| x.1 == Stage::Old) {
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

    pub(crate) fn confirm_system(&self) {
        if let Err(e) = self.system().confirm() {
            self.log(&format!("system update: {e}"));
        }
    }
}
