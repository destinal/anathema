//! What the driver manager changes on the boot partition: the two places for a collection with added drivers and their two
//! records (anathema-xboot's `added`). xkc.bin is only read. Every step leaves a partition the PC starts from: the
//! collection is written and read back before the record names it, and a record is one sector written over in place.
//! That sector is all that is written while macOS has the partition mounted, through the mount.

use anathema_media::hash::sha256;
use anathema_update::esp::{write_over, EspOpener, MOUNTED};
use anathema_update::mounted::Mounted;
use anathema_update::updater::{open_fs, remove_if, whole, Root, Untouched};
use anathema_xboot::added::{self, Record, KEPT, PLACES, RECORD_LEN, TRIAL};
use anathema_xboot::panicloop;
use std::io::{Read, Seek, SeekFrom, Write};

pub const USUAL: &str = "anathema/xkc.bin";
/// Left free for the loader's own notes.
const SPARE: u64 = 2 << 20;

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    NoRoom { needed: u64, free: u64 },
    Other(String),
}

impl From<String> for Fault {
    fn from(s: String) -> Self {
        Fault::Other(s)
    }
}

/// `whole`, but what the drive (not the file system on it) has against reading is an error.
fn or_the_drive_failed(root: &Root, path: &str) -> std::io::Result<Option<Vec<u8>>> {
    let read = || -> std::io::Result<_> {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        for e in root.open_dir(dir)?.iter() {
            let e = e?;
            if e.is_file() && e.file_name().eq_ignore_ascii_case(name) {
                let mut b = Vec::new();
                e.to_file().read_to_end(&mut b)?;
                return Ok((b.len() as u64 == e.len()).then_some(b));
            }
        }
        Ok(None)
    };
    match read() {
        Err(e) if e.raw_os_error().is_none() => Ok(None),
        r => r,
    }
}

pub struct Boot<'a>(pub &'a dyn EspOpener);

fn text<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

impl Boot<'_> {
    /// The mount to go through, when `e` says that there is one. Else it stays the error it was.
    fn mount(&self, e: String) -> Result<Box<dyn Mounted>, String> {
        if e != MOUNTED {
            return Err(e);
        }
        self.0.mounted()?.ok_or(e)
    }

    /// `read`, also while macOS has the partition mounted.
    pub fn read_anyway(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        match self.read(path) {
            Err(e) => self.mount(e)?.read(path, 1 << 30).map_err(|e| format!("Could not read {path}: {e}")),
            r => r,
        }
    }

    pub fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let fs = open_fs(self.0)?;
        let data = whole(&fs.root_dir(), path);
        Ok(data)
    }

    /// The record in `path`. A drive that fails to read it is an error: `None` lets go of the collection it names. One that
    /// is cut short or says nothing is `None`, for the loader too.
    pub fn record(&self, path: &str) -> Result<Option<Record>, String> {
        let data = match open_fs(self.0) {
            Ok(fs) => or_the_drive_failed(&fs.root_dir(), path),
            Err(e) => self.mount(e)?.read(path, 1 << 16),
        }
        .map_err(|e| format!("Could not read {path}: {e}"))?;
        Ok(data.and_then(|r| Record::parse(&r)))
    }

    /// Writes over the record in place. A new file starts switched off, so that its first use is one sector too.
    fn set_record(&self, path: &str, want: &str) -> Result<(), String> {
        debug_assert_eq!(want.len(), RECORD_LEN);
        if self.read_anyway(path)?.map(|r| r.len()) != Some(RECORD_LEN) {
            let fs = open_fs(self.0)?;
            {
                let root = fs.root_dir();
                remove_if(&root, path)?;
                let mut f = root.create_file(path).map_err(text)?;
                f.write_all(added::off().as_bytes()).map_err(text)?;
                f.flush().map_err(text)?;
            }
            fs.unmount().map_err(text)?;
            self.0.settle()?;
        }
        let fs = match open_fs(self.0) {
            Ok(fs) => fs,
            Err(e) => return write_over(&*self.mount(e)?, path, 0, want.as_bytes()),
        };
        {
            let root = fs.root_dir();
            let mut f = root.open_file(path).map_err(text)?;
            f.seek(SeekFrom::Start(0)).map_err(text)?;
            f.write_all(want.as_bytes()).map_err(text)?;
            f.flush().map_err(text)?;
        }
        fs.unmount().map_err(text)?;
        self.0.settle()?;
        if self.read(path)?.as_deref() != Some(want.as_bytes()) {
            return Err(format!("{path} did not read back correctly"));
        }
        Ok(())
    }

    /// How the last starts went, by the loader's own count. None: it has not written one, or half of one.
    pub fn starts(&self) -> Result<Option<panicloop::Record>, String> {
        Ok(self.read_anyway(panicloop::RECORD)?.and_then(|r| panicloop::Record::parse(&r)))
    }

    /// This start is good. True: it had to be written.
    pub fn close_start(&self) -> Result<bool, String> {
        let r = self.starts()?.unwrap_or_default();
        if !r.is_open() {
            return Ok(false);
        }
        self.set_record(panicloop::RECORD, &r.closed().text())?;
        Ok(true)
    }

    pub fn put_starts(&self, r: &panicloop::Record) -> Result<(), String> {
        self.set_record(panicloop::RECORD, &r.text())
    }

    /// The next start uses all drivers again.
    pub fn use_all(&self) -> Result<(), String> {
        match self.starts()? {
            Some(r) if r != r.all_on() => self.set_record(panicloop::RECORD, &r.all_on().text()),
            _ => Ok(()),
        }
    }

    /// Whether the record on the drive says so.
    pub fn all_on(&self) -> bool {
        matches!(self.starts(), Ok(Some(r)) if r == r.all_on())
    }

    pub fn off(&self, path: &str) -> Result<(), String> {
        match self.read_anyway(path)? {
            None => Ok(()),
            Some(r) if added::is_off(&r) => Ok(()),
            Some(_) => self.set_record(path, &added::off()),
        }
    }

    fn free_place(&self) -> Result<&'static str, String> {
        let kept = self.record(KEPT)?.map(|r| r.file);
        Ok(if kept.as_deref() == Some(PLACES[0]) { PLACES[1] } else { PLACES[0] })
    }

    /// Whether a collection of this size will find room in the free place, before anybody is asked for a password.
    pub fn room_for(&self, len: u64) -> Result<(), Fault> {
        let old = self.read(self.free_place()?)?.map_or(0, |d| d.len() as u64);
        let fs = open_fs(&Untouched(self.0))?;
        let s = fs.stats().map_err(text)?;
        let free = s.free_clusters() as u64 * s.cluster_size() as u64 + old;
        if free < len + SPARE { Err(Fault::NoRoom { needed: len + SPARE, free }) } else { Ok(()) }
    }

    /// Puts `xkc` into the free place and names it in `path`, with no start counted yet.
    pub fn put(&self, path: &str, xkc: &[u8], base: &str, names: &str) -> Result<(), Fault> {
        // what a power cut left half removed would share its space with the new file
        let mut fat = self.0.open().and_then(anathema_fat::Fat::open)?;
        fat.mend()?;
        // The folder grows before the new names are written, in an order that a cut may stop anywhere. Failing is no
        // reason to stop: writing them says better what is wrong
        let new: usize = [PLACES[0], PLACES[1], TRIAL, KEPT].iter().map(|p| anathema_fat::places(p)).sum();
        let _ = fat.room("anathema", new, &mut || self.0.settle());
        drop(fat);
        // a waiting trial may point at the place that is written now
        self.off(TRIAL)?;
        let place = self.free_place()?;
        let fs = open_fs(self.0)?;
        let wrote = (|| {
            let root = fs.root_dir();
            remove_if(&root, place)?;
            let s = fs.stats().map_err(text)?;
            let free = s.free_clusters() as u64 * s.cluster_size() as u64;
            let needed = xkc.len() as u64 + SPARE;
            if free < needed {
                return Err(Fault::NoRoom { needed, free });
            }
            let mut f = root.create_file(place).map_err(text)?;
            f.write_all(xkc).map_err(text)?;
            f.flush().map_err(text)?;
            Ok(())
        })();
        fs.unmount().map_err(text)?;
        wrote?;
        self.0.settle()?;
        if self.read(place)?.as_deref() != Some(xkc) {
            return Err(Fault::Other(format!("{place} did not read back correctly")));
        }
        let r = Record { base: base.into(), file: place.into(), sha256: sha256(xkc), names: names.into(), tries: 0 };
        self.set_record(path, &r.text())?;
        Ok(())
    }

    /// The trial's collection becomes the kept one.
    pub fn keep_trial(&self) -> Result<Record, String> {
        let t = self.record(TRIAL)?.ok_or("the record of the trial is gone")?;
        let r = Record { tries: 0, ..t };
        self.set_record(KEPT, &r.text())?;
        self.off(TRIAL)?;
        self.tidy()?;
        Ok(r)
    }

    /// This start got to macOS: the next ones may fail again before the drivers are left out.
    pub fn good_start(&self) -> Result<(), String> {
        match self.record(KEPT)? {
            Some(r) if r.tries > 0 => self.set_record(KEPT, &Record { tries: 0, ..r }.text()),
            _ => Ok(()),
        }
    }

    /// Takes away collections no record names.
    pub fn tidy(&self) -> Result<(), String> {
        // a record that can't be read may name one of them: then nothing is taken away
        let used = [self.record(TRIAL)?, self.record(KEPT)?].map(|r| r.map(|r| r.file));
        let fs = match open_fs(self.0) {
            // only leftovers, which can lie there: the next one put there takes the place of the last
            Err(e) if e == MOUNTED => return Ok(()),
            fs => fs?,
        };
        let r = PLACES.iter().filter(|p| !used.iter().any(|u| u.as_deref() == Some(**p))).try_for_each(|p| remove_if(&fs.root_dir(), p));
        fs.unmount().map_err(text)?;
        r?;
        self.0.settle()
    }
}
