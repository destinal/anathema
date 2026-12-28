//! The start menu while an update goes in. Where another system is first there, each of an update's restarts would end in
//! that one: the PC comes up in Windows, and the update stands half done until somebody picks macOS. macOS can't set the
//! firmware's variable the installer uses for its one start of macOS, so the menu's settings say macOS until the update is
//! confirmed or taken back.
use crate::state::write_atomic;
use crate::updater::{open_fs, sha_hex, whole, Fs, Updater, PENDING, ROLLED_BACK};
use std::fs;
use std::io::{Seek, SeekFrom, Write};

const SETTINGS: &str = "anathema/start.cfg";
const OTHER: &str = "default=other";
const MACOS: &str = "default=macos";

/// `text` with the other choice, and where that word begins. Both are as long, so the file keeps its place and its size.
fn changed(text: &[u8], from: &str, to: &str) -> Option<(usize, Vec<u8>)> {
    let text = std::str::from_utf8(text).ok()?;
    let at = text.split_inclusive('\n').scan(0, |at, l| { let here = *at; *at += l.len(); Some((here, l)) }).find(|(_, l)| l.trim_end() == from)?.0;
    let word = at + "default=".len();
    // one write to one sector: a power cut leaves the one or the other
    (word / 512 == (at + from.len() - 1) / 512).then(|| (word, [&text[..at], to, &text[at + from.len()..]].concat().into_bytes()))
}

impl Updater<'_> {
    /// Before the first restart of an undo. Never a reason not to go back: without it somebody has to pick macOS.
    pub(crate) fn macos_goes_first(&self) {
        let done = open_fs(self.esp).and_then(|fs| self.macos_first(&fs).and_then(|_| fs.unmount().map_err(|e| e.to_string())));
        if let Err(e) = done {
            self.log(&format!("the start menu keeps its first system: {e}"));
        }
    }

    /// An error means that the boot partition takes no writes; settings that are missing or say something else are none.
    pub(crate) fn macos_first(&self, fs: &Fs) -> Result<(), String> {
        let note = self.paths.other_first();
        let Some(text) = whole(&fs.root_dir(), SETTINGS) else { return Ok(()) };
        let new = match changed(&text, OTHER, MACOS) {
            Some((_, new)) => new,
            // an undo while the update is still on trial: from now on this session is the one to be restarted
            None if self.noted().is_some_and(|(_, sha)| sha == sha_hex(&text)) => text,
            None => return Ok(()),
        };
        // the note first: cut short in between, it fits no settings and is dropped
        (self.before_write)();
        write_atomic(&note, format!("{}\n{}\n", self.session, sha_hex(&new)).as_bytes(), 0o600).map_err(|e| e.to_string())?;
        if self.choose(fs, OTHER, MACOS)? {
            self.log("the start menu starts macOS until the update is done");
        }
        Ok(())
    }

    /// The session that changed the settings, and what they were changed to.
    fn noted(&self) -> Option<(String, String)> {
        let t = fs::read_to_string(self.paths.other_first()).ok()?;
        t.split_once('\n').map(|(s, sha)| (s.into(), sha.trim_end().into()))
    }

    /// The other system first again, once no restart of an update is left. `now`: nothing was installed after all.
    pub(crate) fn menu_as_before(&self, now: bool) {
        if let Err(e) = self.other_first_again(now) {
            self.log(&format!("the start menu still starts macOS first: {e}"));
        }
    }

    fn other_first_again(&self, now: bool) -> Result<(), String> {
        let note = self.paths.other_first();
        if !note.exists() {
            return Ok(());
        }
        let noted = self.noted();
        if !now && !self.session.is_empty() && noted.as_ref().is_some_and(|(s, _)| *s == self.session) {
            return Ok(()); // the restart is still to come
        }
        let fs = open_fs(self.esp)?;
        let root = fs.root_dir();
        let waits = [PENDING, ROLLED_BACK].iter().any(|p| root.open_file(p).is_ok());
        let text = whole(&root, SETTINGS);
        drop(root);
        if waits && !now {
            return Ok(());
        }
        // settings somebody wrote since then stay
        if text.zip(noted).is_some_and(|(t, (_, sha))| sha_hex(&t) == sha) && self.choose(&fs, MACOS, OTHER)? {
            self.log("the start menu starts the other system first again");
        }
        fs.unmount().map_err(|e| e.to_string())?;
        (self.before_write)();
        fs::remove_file(note).map_err(|e| e.to_string())
    }

    fn choose(&self, fs: &Fs, from: &str, to: &str) -> Result<bool, String> {
        let fe = |e: std::io::Error| e.to_string();
        let root = fs.root_dir();
        let Some((at, new)) = whole(&root, SETTINGS).and_then(|t| changed(&t, from, to)) else { return Ok(false) };
        (self.before_write)();
        let mut f = root.open_file(SETTINGS).map_err(fe)?;
        f.seek(SeekFrom::Start(at as u64)).map_err(fe)?;
        f.write_all(&to.as_bytes()["default=".len()..]).map_err(fe)?;
        f.flush().map_err(fe)?;
        drop(f);
        self.esp.settle()?;
        let there = whole(&open_fs(self.esp)?.root_dir(), SETTINGS);
        (there.as_deref() == Some(&new[..])).then_some(true).ok_or_else(|| "it did not read back correctly".into())
    }
}
