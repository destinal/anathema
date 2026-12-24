//! Settings an update brings: single keys in preference files that are not the system's alone, such as the one that keeps
//! dasd from waiting for ever. macOS and the person write into the same files, so the file as a whole can't be exchanged.
//!
//! * The signed list names file, key, the new value and every state a released version left the key in (null: not there).
//!   A key in any other state is the person's, or macOS's, and stays as it is.
//! * What the key was goes into the journal before the first change. The way back puts exactly that back, and only when
//!   the key still has the update's value.
//! * macOS keeps such files in memory and may write one back without the change while the old system still runs: the next
//!   start looks once more.

use crate::state::write_atomic;
use crate::updater::fe;
use plist::{Dictionary, Value as Plist};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::Cursor;
use std::os::unix::fs::{chown, MetadataExt};
use std::path::Path;

/// Computer-wide settings, those of root's services, and the launchd jobs that are switched off or on.
const PLACES: [&str; 2] = ["/Library/Preferences/", "/private/var/root/Library/Preferences/"];
const JOBS: &str = "/private/var/db/com.apple.xpc.launchd/disabled.plist";
const MAX: u64 = 16 << 20;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub file: String,
    pub key: String,
    /// the states it may be in now; null: the key is not there
    pub old: Vec<Option<Value>>,
    /// null: the key goes away
    pub new: Option<Value>,
    /// of the file, when there is none: a new one, or one that went with its last key and comes back
    pub mode: u32,
}

/// A setting that is to change, in the journal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Change {
    file: String,
    key: String,
    was: Option<Value>,
    new: Option<Value>,
    mode: u32,
    /// there was no such file: an empty one goes away again, as one does that the update takes the last key out of
    made: bool,
}

impl Setting {
    pub fn check(&self) -> Result<(), String> {
        let name = |r: &str| r.ends_with(".plist") && r.split('/').all(|p| !matches!(p, "" | "." | "..")) && !r.contains('\0');
        let place = self.file == JOBS || PLACES.iter().any(|d| self.file.strip_prefix(d).is_some_and(name));
        if !place || self.key.is_empty() || self.old.is_empty() || self.old.contains(&self.new) || !matches!(self.mode, 0o644 | 0o600) || !self.new.iter().chain(self.old.iter().flatten()).all(|v| to_plist(v).is_some()) {
            return Err(format!("{} in {}: bad entry", self.key, self.file));
        }
        Ok(())
    }
}

/// None: null has no place in a preference file.
fn to_plist(v: &Value) -> Option<Plist> {
    Some(match v {
        Value::Null => return None,
        Value::Bool(b) => Plist::Boolean(*b),
        Value::String(s) => Plist::String(s.clone()),
        Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => Plist::Integer(i.into()),
            (_, Some(u)) => Plist::Integer(u.into()),
            _ => Plist::Real(n.as_f64()?),
        },
        Value::Array(a) => Plist::Array(a.iter().map(to_plist).collect::<Option<_>>()?),
        Value::Object(o) => Plist::Dictionary(o.iter().map(|(k, v)| Some((k.clone(), to_plist(v)?))).collect::<Option<_>>()?),
    })
}

struct Open {
    keys: Dictionary,
    binary: bool,
    meta: Option<fs::Metadata>,
}

fn open(at: &Path) -> Result<Open, String> {
    let why = |w: &str| format!("{}: {w}", at.display());
    let meta = match fs::symlink_metadata(at) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Open { keys: Dictionary::new(), binary: true, meta: None }),
        m => m.map_err(|e| why(&e.to_string()))?,
    };
    // SAFETY: no arguments
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > MAX || meta.uid() != unsafe { libc::geteuid() } {
        return Err(why("not a plain file of the system's"));
    }
    let b = fs::read(at).map_err(|e| why(&e.to_string()))?;
    let keys = Plist::from_reader(Cursor::new(&b)).ok().and_then(Plist::into_dictionary).ok_or_else(|| why("not a list of settings"))?;
    Ok(Open { keys, binary: b.starts_with(b"bplist"), meta: Some(meta) })
}

impl Open {
    fn is(&self, key: &str, state: &Option<Value>) -> bool {
        self.keys.get(key).cloned() == state.as_ref().and_then(to_plist)
    }
    fn put(mut self, at: &Path, key: &str, state: &Option<Value>, mode: u32, may_go: bool) -> Result<(), String> {
        match state.as_ref().and_then(to_plist) {
            Some(v) => drop(self.keys.insert(key.into(), v)),
            None => drop(self.keys.remove(key)),
        }
        if may_go && self.keys.is_empty() {
            return fs::remove_file(at).map_err(fe);
        }
        let mut b = Vec::new();
        let v = Plist::Dictionary(self.keys);
        if self.binary { v.to_writer_binary(&mut b) } else { v.to_writer_xml(&mut b) }.map_err(fe)?;
        write_atomic(at, &b, self.meta.as_ref().map_or(mode, |m| m.mode() & 0o777)).map_err(fe)?;
        match self.meta {
            Some(m) => chown(at, None, Some(m.gid())).map_err(fe),
            None => Ok(()),
        }
    }
}

/// What of the list there is to do on this Mac. `at`: where a path of the list lies. The rest is left alone, in `say`'s
/// words: no setting is worth refusing a whole system for.
pub(crate) fn plan(list: &[Setting], at: &dyn Fn(&str) -> std::path::PathBuf, say: &dyn Fn(String)) -> Vec<Change> {
    let mut out = Vec::new();
    for s in list {
        let file = at(&s.file);
        match open(&file) {
            _ if !file.parent().is_some_and(Path::is_dir) => say(format!("setting {} of {}: no such folder", s.key, s.file)),
            Err(e) => say(format!("setting {}: {e}", s.key)),
            Ok(o) if o.is(&s.key, &s.new) => {}
            Ok(o) => match s.old.iter().find(|x| o.is(&s.key, x)) {
                Some(was) => out.push(Change { file: s.file.clone(), key: s.key.clone(), was: was.clone(), new: s.new.clone(), mode: s.mode, made: o.meta.is_none() }),
                None => say(format!("setting {} of {} is this Mac's own and stays", s.key, s.file)),
            },
        }
    }
    out
}

/// Every change that isn't made yet, or none that still is. How many it took. An error only on the way forward.
pub(crate) fn turn(list: &[Change], forward: bool, at: &dyn Fn(&str) -> std::path::PathBuf, before_write: &dyn Fn(), say: &dyn Fn(String)) -> Result<usize, String> {
    let mut done = 0;
    for c in list {
        let (from, to) = if forward { (&c.was, &c.new) } else { (&c.new, &c.was) };
        let file = at(&c.file);
        let r = open(&file).and_then(|o| {
            if o.is(&c.key, to) || !o.is(&c.key, from) {
                return Ok(0);
            }
            before_write();
            o.put(&file, &c.key, to, c.mode, if forward { c.new.is_none() } else { c.made }).map(|_| 1)
        });
        match r {
            Ok(n) => done += n,
            Err(e) if forward => return Err(format!("setting {}: {e}", c.key)),
            Err(e) => say(format!("setting {}: {e}", c.key)),
        }
    }
    Ok(done)
}
