//! The requests, one by one. Everything about the running PC (who asks, the password, the boot partition, its devices)
//! comes through [`World`], so all of this runs in tests.

use crate::boot::{Boot, Fault, USUAL};
use crate::files::{Files, No};
use crate::listed::{self, Hardware};
use crate::store::{self, Driver, Listing, Start, Store};
use anathema_kc::{add, bundles::Bundle, parts};
use anathema_media::{hash::sha256, plist::Value as Plist, trustcache};
use anathema_update::esp::EspOpener;
use anathema_update::state::{now_rfc3339, write_atomic};
use anathema_update::updater::{give_back, note_space};
use anathema_xboot::added::{self, KEPT, TRIAL};
use anathema_xboot::panicloop::{Record as Starts, Safe};
use ed25519_dalek::VerifyingKey;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// Next to builtin.json: which parts it was made from.
const LIST_OF: &str = "builtin.of";
/// Beside checked bytes: what the signed list of ours calls them, as it names them.
const FROM_US: &str = "listed";
/// The loader puts the collection below its log.
const MOST_COLLECTION: usize = (0x600_0000 - 0x200_0000) as usize;
/// How long checked bytes wait for their `try`.
const CHECK_LASTS: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub uid: u32,
    pub admin: bool,
    /// The process put a sandbox on itself (or could not be asked). It gets nothing.
    pub sandboxed: bool,
}

/// How somebody shows that an administrator is there, now.
pub enum Proof {
    /// an AuthorizationExternalForm of the app
    Form(Vec<u8>),
    /// typed into the Terminal tool
    Password { user: String, password: String },
    None,
}

pub trait World: Send + Sync {
    fn esp(&self) -> &dyn EspOpener;
    /// Nobody else writes to the boot partition while the answer lives. None: somebody does.
    fn hold_boot(&self) -> Option<Box<dyn std::any::Any>>;
    /// The same for a PC that is going down: it asks for a moment only.
    fn hold_boot_briefly(&self) -> Option<Box<dyn std::any::Any>> {
        self.hold_boot()
    }
    fn session(&self) -> String;
    fn boot_args(&self) -> String;
    fn unpack(&self, uid: u32, name: &str, sent: Files) -> Result<(String, Files), No>;
    /// Asks for the password, with `why` for people. Ok only if it was given for this very request.
    fn password(&self, peer: &Peer, proof: &Proof, why: &str) -> Result<(), &'static str>;
    /// What `kext` finds in this PC, and which of `ours` (id, .kext) are for the same device.
    fn device(&self, kext: &Path, ours: &[(String, PathBuf)]) -> Device;
    /// ids of the drivers (anybody's) that run something in this start
    fn in_use(&self) -> Option<Vec<String>>;
    /// Runs the window after login (or not any more).
    fn login_window(&self, on: bool);
    /// What a drivers release is matched against.
    fn hardware(&self) -> Hardware;
    /// "26C62"
    fn build(&self) -> String;
    /// Who signs what counts as from Anathema.
    fn release_key(&self) -> VerifyingKey {
        anathema_update::embedded_key()
    }
}

#[derive(Debug, Default)]
pub struct Device {
    /// "yes", "no" or "unknown"
    pub fits: &'static str,
    pub name: Option<String>,
    pub shared: Vec<String>,
}

/// An answer that is an error: its code and what goes with it.
#[derive(Debug, PartialEq)]
pub struct Bad(pub &'static str, pub Value);

pub type Answer = Result<Value, Bad>;

fn bad<T>(code: &'static str) -> Result<T, Bad> {
    Err(Bad(code, json!({})))
}

pub(crate) fn internal(e: impl std::fmt::Display) -> Bad {
    let e = e.to_string();
    // ENOSPC, however deep it comes from: a full drive is nothing that "went wrong"
    if e.contains("(os error 28)") {
        return Bad("disk-full", json!({}));
    }
    Bad("internal", json!({"detail": e}))
}

fn boot_fault(e: Fault) -> Bad {
    match e {
        Fault::NoRoom { needed, free } => Bad("no-room", json!({"needed_mb": needed.div_ceil(1 << 20), "free_mb": free >> 20})),
        Fault::Other(e) => Bad("internal", json!({"detail": e})),
    }
}

fn no_esp(e: String) -> Bad {
    Bad(esp_fault(&e), json!({"detail": e}))
}

/// EBUSY: macOS has the partition mounted.
fn esp_fault(e: &str) -> &'static str {
    if e.contains(anathema_update::esp::READ_ONLY) { "boot-partition-read-only" } else if e.contains(anathema_update::esp::MOUNTED) { "boot-partition-open" } else { "no-boot-partition" }
}

/// The last line of every answer.
pub fn line(a: Answer) -> Value {
    let (ok, mut m) = match a {
        Ok(Value::Object(m)) => (true, m),
        Ok(v) => (true, Map::from_iter([("value".to_string(), v)])),
        Err(Bad(code, more)) => {
            let mut m = more.as_object().cloned().unwrap_or_default();
            m.insert("code".into(), code.into());
            (false, m)
        }
    };
    m.insert("v".into(), 1.into());
    m.insert("ok".into(), ok.into());
    Value::Object(m)
}

pub struct Engine<W> {
    /// /Library/Anathema/Drivers
    pub dir: PathBuf,
    /// a system update that waits for its restart leaves this
    pub update_pending: PathBuf,
    pub world: W,
    pub work: Mutex<()>,
    /// Held while something lasting is changed; taken after `work`. A shutdown waits for this one alone: launchd kills
    /// whoever isn't gone after 5 s, and reading the boot partition takes up to a minute after a start.
    pub changes: Mutex<()>,
}

/// The parts unpacked, with the installed collection they belong to.
struct Parts {
    dir: PathBuf,
    installed: Vec<u8>,
}

impl Drop for Parts {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[path = "again.rs"]
mod again;

impl<W: World> Engine<W> {
    fn boot(&self) -> Boot<'_> {
        Boot(self.world.esp())
    }

    /// Every change on the boot partition, with the updater's record of what is free or ours: a cut in the middle of a
    /// collection leaves tens of megabytes in use that no file has.
    fn change<T, E>(&self, f: impl FnOnce(Boot) -> Result<T, E>) -> Result<T, E> {
        let (esp, record) = (self.world.esp(), self.dir.with_file_name("boot-space"));
        // none of this is a reason not to go on: a driver has to come off a damaged partition too, and it only costs space
        let _ = esp.open().and_then(anathema_fat::Fat::open).and_then(|mut f| f.mend()).and_then(|_| esp.settle());
        let _ = give_back(esp, &record);
        let _ = note_space(esp, &record);
        let done = f(self.boot());
        let _ = give_back(esp, &record);
        done
    }

    fn put(&self, path: &str, xkc: &[u8], base: &str, names: &str) -> Result<(), Fault> {
        self.change(|b| b.put(path, xkc, base, names))
    }

    fn work_dir(&self, name: &str) -> PathBuf {
        self.dir.join("work").join(name)
    }

    pub fn load(&self) -> Store {
        fs::read(self.dir.join("store.json")).ok().and_then(|b| Store::from_disk(&b)).unwrap_or_default()
    }

    /// Returns the published state: making it reads the whole installed collection, so an answer takes this one.
    fn save(&self, s: &Store) -> Result<Value, Bad> {
        self.remember(s)?;
        self.publish(s)
    }

    fn remember(&self, s: &Store) -> Result<(), Bad> {
        write_atomic(&self.dir.join("store.json"), &s.to_disk().map_err(internal)?, 0o600).map_err(internal)
    }

    /// The memory as it will be once the boot partition is changed, on the drive before that is touched: a full drive
    /// must be able to say "nothing was changed" and be right.
    fn prepare(&self, s: &Store) -> Result<PathBuf, Bad> {
        let next = self.dir.join("store.next");
        write_atomic(&next, &s.to_disk().map_err(internal)?, 0o600).map_err(internal)?;
        Ok(next)
    }

    /// The boot partition is changed, so whatever fails from here on, it is done: the next start reads the same there.
    fn done(&self, next: &Path, s: &Store) {
        if fs::rename(next, self.dir.join("store.json")).is_ok() {
            let _ = self.publish(s);
            self.sweep(s);
        }
    }

    /// What follows from a saved store: the list everybody reads, and the window after login. It reads the whole
    /// installed collection, so what runs at every start calls it without [`Self::changing`]: a shutdown waits for that.
    fn publish(&self, s: &Store) -> Result<Value, Bad> {
        let state = self.state_of(s);
        write_atomic(&self.dir.join("state.json"), &serde_json::to_vec_pretty(&state).map_err(internal)?, 0o644).map_err(internal)?;
        let news = s.notice.is_some() && s.notice_session == s.session || s.left_out.as_ref().is_some_and(|l| l.new);
        self.world.login_window(news || s.drivers.iter().any(|d| [store::WAITING, store::ON_TRIAL].contains(&d.state.as_str())));
        Ok(state)
    }

    /// The news of this start before the installed collection and the devices are looked at: about these it says what was
    /// known last.
    fn publish_early(&self, s: &Store) -> Result<(), Bad> {
        let last: Value = fs::read(self.dir.join("state.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut state = self.state_with(s, &Err("starting"), None);
        for k in ["ready", "why_not", "builtin"] {
            if !last[k].is_null() || k == "why_not" && last["ready"] == true {
                state[k] = last[k].clone();
            }
        }
        write_atomic(&self.dir.join("state.json"), &serde_json::to_vec_pretty(&state).map_err(internal)?, 0o644).map_err(internal)?;
        self.world.login_window(true);
        Ok(())
    }

    // ------------------------------------------------------------- what is there

    fn installed(&self) -> Result<Vec<u8>, Bad> {
        self.boot().read(USUAL).map_err(no_esp)?.ok_or_else(|| no_esp("it has no kernel collection".into()))
    }

    /// Whether a driver can be added: the drivers of the parts that the installed collection does without, or why not.
    fn left_out(&self) -> Result<Vec<String>, &'static str> {
        let record = match parts::record(&self.dir.join("parts")) {
            Ok(Some(r)) => r,
            Ok(None) => return Err("no-parts"),
            Err(_) => return Err("parts-other"),
        };
        let x = self.installed().map_err(|b| b.0)?;
        record.made(&x).map(<[String]>::to_vec).ok_or("parts-other")
    }

    fn builtin_names(&self) -> Vec<Value> {
        fs::read(self.dir.join("builtin.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn builtin(&self, s: &Store, left_out: &[String]) -> Vec<Value> {
        let used = self.world.in_use();
        let mut all = self.builtin_names();
        // the list was written before the loader went back to the collection without the new drivers
        all.retain(|b| !left_out.iter().any(|l| b["id"] == l.as_str()));
        for b in all.iter_mut() {
            let id = b["id"].as_str().unwrap_or("").to_string();
            let by = s.drivers.iter().find(|d| d.running && (d.id == id || d.replaces.contains(&id)));
            b["replaced_by"] = by.map(|d| d.id.clone().into()).unwrap_or(Value::Null);
            b["in_use"] = if by.is_some() { false.into() } else { used.as_ref().map(|u| u.contains(&id).into()).unwrap_or(Value::Null) };
        }
        all
    }

    pub fn state_of(&self, s: &Store) -> Value {
        self.state_with(s, &self.left_out(), self.world.in_use())
    }

    fn state_with(&self, s: &Store, left_out: &Result<Vec<String>, &'static str>, used: Option<Vec<String>>) -> Value {
        let why = left_out.as_ref().err();
        // in the collection is not at work: with two drivers for a device macOS takes one of them
        let in_use = |d: &Driver| used.as_ref().map(|u| d.running && u.contains(&d.id));
        // who has the device: the added driver, or one of ours it was to stand in for
        let names = self.builtin_names();
        let name = |id: &String| match s.drivers.iter().find(|d| d.id == *id) {
            Some(d) => d.shown_name().into(),
            None => names.iter().find(|b| b["id"] == id.as_str()).and_then(|b| b["name"].as_str()).unwrap_or(id).to_string(),
        };
        let ours = |d: &Driver| d.instead_of.iter().find(|o| d.running && used.as_ref().is_some_and(|u| u.contains(o))).map(|o| json!({"id": o, "name": name(o)}));
        let has = |d: &Driver| if in_use(d) == Some(true) { Some(json!({"id": d.id, "name": d.shown_name()})) } else { ours(d) };
        let drivers: Vec<Value> = s.drivers.iter().map(|d| json!({
            "id": d.id, "name": d.shown_name(), "version": d.shown_version(), "file": d.file, "sha256": d.sha256,
            "maker": {"anathema": d.anathema, "signer": d.signer, "copyright": d.copyright, "verified": false},
            "replaces_builtin": !d.replaces.is_empty(), "state": d.state, "reason": d.reason, "running": d.running, "in_use": in_use(d), "since": d.since,
            "instead_of": d.instead_of, "device_has": has(d),
        })).collect();
        let trial = s.drivers.iter().any(|d| d.state == store::ON_TRIAL);
        // what is on trial is gone or kept with the next start: neither is a change that needs one
        let restart = s.drivers.iter().any(|d| match d.state.as_str() {
            store::WAITING | store::REMOVING => true,
            store::KEPT => !d.running,
            store::OFF_BAD => d.running,
            _ => false,
        }) || s.left_out.as_ref().is_some_and(|l| l.back);
        let retry_waits = self.retry_waits();
        json!({
            "v": 1, "written": now_rfc3339(), "ready": why.is_none(), "why_not": why, "restart_needed": restart || retry_waits,
            "turned_off": left_out.as_ref().map(|l| self.left_out_here(l)).unwrap_or_default(), "retry_waits": retry_waits,
            "this_start": if trial { "trial" } else { "normal" }, "drivers": drivers,
            "notice": s.notice, "notice_new": s.notice.is_some() && s.notice_session == s.session, "session": s.session, "left_out": s.left_out,
            "builtin": left_out.as_ref().map(|l| self.builtin(s, l)).unwrap_or_default(), "untold": self.untold_in(&self.world.session()),
        })
    }

    fn answer(&self, s: &Store) -> Answer {
        Ok(json!({"state": self.state_of(s)}))
    }

    pub fn state(&self) -> Answer {
        self.answer(&self.load())
    }

    fn unpacked(&self) -> Result<Parts, Bad> {
        let from = self.dir.join("parts");
        let record = match parts::record(&from) {
            Ok(None) => return bad("no-parts"),
            Err(_) => return bad("parts-other"),
            Ok(Some(r)) => r,
        };
        let installed = self.installed()?;
        // the loader may have gone back to the collection without the new drivers: a driver joins that one then
        let Some(left_out) = record.made(&installed) else { return bad("parts-other") };
        let dir = self.work_dir("parts");
        let _ = fs::remove_dir_all(&dir);
        private(&dir).map_err(internal)?;
        let p = Parts { dir, installed };
        parts::unpack(&from, &p.dir).and_then(|_| parts::leave_out(&p.dir, left_out)).map_err(|e| match e.downcast_ref::<std::io::Error>().map(std::io::Error::kind) {
            Some(std::io::ErrorKind::StorageFull) => Bad("disk-full", json!({})),
            _ => Bad("parts-other", json!({"detail": format!("{e:#}")})),
        })?;
        self.list_builtin(&p.dir);
        Ok(p)
    }

    /// The drivers that come with Anathema.
    fn ours(unpacked: &Path) -> Vec<(add::Kext, PathBuf)> {
        let Ok(cfg) = parts::config(unpacked) else { return Vec::new() };
        let mut all: Vec<(add::Kext, PathBuf)> = Vec::new();
        let folders = cfg.overrides.iter().map(|(_, p)| p.clone()).chain(cfg.ext.iter().cloned());
        for (id, b) in folders.flat_map(|p| add::kexts_of(&p)) {
            if id.starts_with("net.summyt.anathema.") && !all.iter().any(|(k, _)| k.id == id) {
                all.push((add::describe(&id, &b), b.path));
            }
        }
        all
    }

    /// The record of the parts the app's list was made from: an update brings others, with other drivers in them.
    fn list_is_current(&self) -> bool {
        let made_from = fs::read(self.dir.join(LIST_OF)).ok();
        self.dir.join("builtin.json").exists() && made_from.is_some() && made_from == self.parts_mark()
    }

    fn parts_mark(&self) -> Option<Vec<u8>> {
        fs::read(self.dir.join("parts/parts.json")).ok().map(|r| sha256(&r).into_bytes())
    }

    /// The same for the app's list: written once per collection.
    fn list_builtin(&self, unpacked: &Path) {
        let mut all: Vec<Value> = Self::ours(unpacked).iter().map(|(k, _)| json!({"id": k.id, "name": k.name, "version": k.version})).collect();
        if all.is_empty() {
            return;
        }
        all.sort_by_key(|a| a["name"].as_str().unwrap_or("").to_lowercase());
        if write_atomic(&self.dir.join("builtin.json"), &serde_json::to_vec(&all).unwrap_or_default(), 0o644).is_ok() {
            if let Some(m) = self.parts_mark() {
                let _ = write_atomic(&self.dir.join(LIST_OF), &m, 0o644);
            }
        }
    }

    /// The folder with the .kext of a kept or tried driver.
    fn kext_in(dir: &Path) -> Result<PathBuf, Bad> {
        let mut all = fs::read_dir(dir).map_err(internal)?.flatten().map(|e| e.path());
        all.find(|p| p.is_dir()).ok_or_else(|| internal("a driver's files are gone"))
    }

    fn kept_kexts(&self, s: &Store, without: Option<&str>) -> Result<Vec<PathBuf>, Bad> {
        s.drivers.iter().filter(|d| d.state == store::KEPT && Some(d.id.as_str()) != without).map(|d| Self::kext_in(&self.dir.join("added").join(&d.sha256))).collect()
    }

    fn collection(linked: anathema_kc::link::Output, installed: &[u8]) -> Result<Vec<u8>, Bad> {
        let list = trustcache::embedded(installed).map_err(internal)?.ok_or_else(|| Bad("parts-other", json!({"detail": "the installed collection has no list of system programs"})))?;
        let xkc = parts::complete(linked, &list).map_err(internal)?;
        if xkc.len() > MOST_COLLECTION {
            return Err(refused("too-big", 0, &[]));
        }
        Ok(xkc)
    }

    // ------------------------------------------------------------- requests

    pub fn check(&self, peer: &Peer, name: &str, sent: Files) -> Answer {
        let file = match sent.iter().next() {
            Some((p, _)) if sent.len() == 1 => p.clone(),
            _ => name.to_string(),
        };
        let (name, files) = match self.world.unpack(peer.uid, name, sent) {
            Ok(f) => f,
            Err(n) => return Ok(json!({"sha256": null, "drivers": [], "refused": {"code": n.code, "count": n.names.len(), "names": n.names}})),
        };
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        self.look_at(peer, &file, &name, files, None)
    }

    /// "check" for a driver of a signed release. Only this makes one count as from Anathema.
    pub fn check_listed(&self, peer: &Peer, sent: Files) -> Answer {
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        private(&self.dir).map_err(internal)?;
        let l = listed::verify(&self.world.release_key(), &self.dir, &sent, &self.world.hardware(), &self.world.build())?;
        self.look_at(peer, &l.file, &l.name, l.files, Some(l.listing))
    }

    /// "check" again for an added driver that was switched off, from the bytes that are already here. Nothing comes back
    /// by this: it takes "try", with the password, for one start. One of a signed release is not taken this way: it is
    /// offered in the list, where the release is checked again.
    pub fn check_again(&self, peer: &Peer, name: &str) -> Answer {
        self.admin(peer)?;
        self.new_start()?;
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let s = self.load();
        let Some(i) = s.find(name, &[store::OFF_BAD]).filter(|i| s.drivers[*i].listed.is_none()) else { return bad("unknown-driver") };
        let d = &s.drivers[i];
        let kext = Self::kext_in(&self.dir.join("added").join(&d.sha256))?;
        let mut files = Files::default();
        for (path, data) in crate::files::from_folder(&kext).map_err(|n| internal(n.code))?.iter() {
            files.add(path, data.clone()).map_err(|n| internal(n.code))?;
        }
        if files.digest() != d.sha256 {
            return bad("check-first");
        }
        let folder = kext.file_name().and_then(|n| n.to_str()).ok_or_else(|| internal("the driver is gone"))?;
        self.look_at(peer, &d.file, folder, files, None)
    }

    /// What a driver is and whether it fits, and its bytes kept for "try". Under the lock `work`.
    fn look_at(&self, peer: &Peer, file: &str, name: &str, files: Files, listed: Option<Listing>) -> Answer {
        let p = self.unpacked()?;
        let sha = files.digest();
        let dir = self.staged(peer.uid, &sha);
        let _ = fs::remove_dir_all(&dir);
        self.few_staged(peer.uid);
        private(&dir).map_err(internal)?;
        let kext = dir.join(name);
        files.write(&kext).map_err(|e| if e.kind() == std::io::ErrorKind::StorageFull { Bad("disk-full", json!({})) } else { internal(e) })?;
        fs::write(dir.join("file"), file.rsplit('/').next().unwrap_or(file)).map_err(internal)?;
        if let Some(l) = &listed {
            fs::write(dir.join(FROM_US), serde_json::to_vec(l).map_err(internal)?).map_err(internal)?;
        }
        let ours = listed.is_some();
        let warnings: &[&str] = if ours { &[] } else { &["not-from-anathema"] };
        let s = self.load();
        let kexts = add::kexts_of(&kext);
        let main = kexts.first().map(|(_, b)| b.info.clone());
        let signer = main.as_ref().and_then(|_| signer_of(&files));
        let copyright = main.as_ref().and_then(|i| i.get("NSHumanReadableCopyright")).and_then(Plist::as_str).map(short);
        let role = |i: usize| if i == 0 { "main" } else { "plugin" };
        let drivers: Vec<Value> = kexts.iter().enumerate().map(|(i, (id, b))| {
            let k = add::describe(id, b);
            let (name, version) = listed.as_ref().filter(|_| i == 0).map_or((k.name, k.version), |l| (l.name.clone(), l.version.clone()));
            json!({"id": k.id, "name": name, "version": version, "role": role(i)})
        }).collect();
        let mut out = json!({
            "sha256": sha, "size": files.size(), "drivers": drivers, "refused": null, "replaces": [], "instead_of": [], "warnings": warnings,
            "maker": {"anathema": ours, "signer": signer, "copyright": copyright, "verified": false},
        });
        match add::check(&p.dir, &self.kept_kexts(&s, None)?, &kext).map_err(|e| internal(format!("{e:#}")))? {
            Err(r) => out["refused"] = json!({"code": r.code, "count": r.count, "names": r.names}),
            Ok(f) => {
                let mut warn = warnings.to_vec();
                let has = [(f.replaces.iter().any(|r| r.older), "older-than-builtin"), (!f.replaces.is_empty(), "replaces-builtin"), (!f.private.is_empty(), "private-functions"), (!f.versions.is_empty(), "other-version")];
                warn.extend(has.iter().filter(|(h, _)| *h).map(|(_, w)| w));
                // a name is what people type and read: the same one with another id is another driver
                let namesakes: Vec<Value> = Self::ours(&p.dir).iter().map(|(k, _)| (&k.id, &k.name, true))
                    .chain(s.drivers.iter().map(|d| (&d.id, &d.name, false)))
                    .filter(|(id, name, _)| kexts.first().is_some_and(|(mine, b)| mine != *id && add::describe(mine, b).name.eq_ignore_ascii_case(name)))
                    .map(|(id, name, builtin)| json!({"id": id, "name": name, "builtin": builtin}))
                    .collect();
                if !namesakes.is_empty() {
                    warn.push("same-name");
                }
                out["same_name"] = json!(namesakes);
                out["warnings"] = json!(warn);
                out["replaces"] = f.replaces.iter().map(|r| json!({"id": r.kext.id, "name": r.kext.name, "version": r.kext.version, "builtin": true})).collect();
                out["trial_uses_mb"] = (f.linked.xkc.len().div_ceil(1 << 20)).into();
                let (on, shared) = self.device(&p.dir, &s, &kext, &kexts);
                out["fits_this_pc"] = on.fits.into();
                out["device"] = on.name.into();
                out["instead_of"] = shared.iter().map(|k| json!({"id": k.id, "name": k.name, "version": k.version})).collect();
                // the same limit "try" has: nobody types a password for a driver that can't go in
                match Self::collection(f.linked, &p.installed) {
                    Ok(_) => {}
                    Err(Bad("refused", r)) => out["refused"] = r["refused"].clone(),
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(out)
    }

    /// What the driver finds in this PC, and the drivers, ours and the kept ones, that stay, but come second for that device.
    fn device(&self, unpacked: &Path, s: &Store, kext: &Path, kexts: &[(String, Bundle)]) -> (Device, Vec<add::Kext>) {
        let mut ours = Self::ours(unpacked);
        for d in s.drivers.iter().filter(|d| d.state == store::KEPT) {
            if let Ok(p) = Self::kext_in(&self.dir.join("added").join(&d.sha256)) {
                ours.retain(|(k, _)| k.id != d.id);
                ours.push((add::Kext { id: d.id.clone(), name: d.shown_name().into(), version: d.shown_version().into() }, p));
            }
        }
        ours.retain(|(k, _)| !kexts.iter().any(|(id, _)| *id == k.id));
        let on = self.world.device(kext, &ours.iter().map(|(k, p)| (k.id.clone(), p.clone())).collect::<Vec<_>>());
        let shared = ours.into_iter().map(|(k, _)| k).filter(|k| on.shared.contains(&k.id)).collect();
        (on, shared)
    }

    fn staged(&self, uid: u32, sha: &str) -> PathBuf {
        self.work_dir("staged").join(format!("{uid}-{sha}"))
    }

    /// Anybody may ask for a check: only the last few wait for their `try`, so nobody can fill the drive with them.
    fn few_staged(&self, uid: u32) {
        let age = |p: &Path| fs::metadata(p.join("file")).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        let all = fs::read_dir(self.work_dir("staged")).into_iter().flatten().flatten().map(|e| e.path());
        let (mut mine, others): (Vec<PathBuf>, Vec<PathBuf>) = all.partition(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&format!("{uid}-"))));
        mine.sort_by_key(|p| std::cmp::Reverse(age(p)));
        let old = others.into_iter().filter(|p| age(p).elapsed().is_ok_and(|a| a > CHECK_LASTS));
        for p in mine.into_iter().skip(3).chain(old) {
            let _ = fs::remove_dir_all(p);
        }
    }

    pub(crate) fn admin(&self, peer: &Peer) -> Result<(), Bad> {
        if peer.uid == 0 || peer.admin { Ok(()) } else { bad("not-admin") }
    }

    fn quiet(&self) -> Result<Box<dyn std::any::Any>, Bad> {
        let held = self.world.hold_boot().ok_or(Bad("busy", json!({})))?;
        if self.update_pending.exists() || self.boot().read("anathema/update-pending").map_err(no_esp)?.is_some() {
            return bad("update-waiting");
        }
        Ok(held)
    }

    pub fn try_it(&self, peer: &Peer, sha: &str, proof: &Proof, tell: &mut dyn FnMut(&str)) -> Answer {
        self.admin(peer)?;
        // the first request can be faster than the look at this start
        self.new_start()?;
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = self.load();
        if s.drivers.iter().any(|d| d.state == store::ON_TRIAL) {
            return bad("trial-running");
        }
        let dir = self.staged(peer.uid, sha);
        let fresh = fs::metadata(dir.join("file")).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
        if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit()) || fresh.is_none_or(|a| a > CHECK_LASTS) {
            return bad("check-first");
        }
        drop(self.quiet()?);
        // everything that can fail comes before the password: nobody types it for nothing
        tell("building");
        let p = self.unpacked()?;
        let kext = Self::kext_in(&dir)?;
        // only check_listed leaves it, and every check begins with an empty folder
        let listed: Option<Listing> = fs::read(dir.join(FROM_US)).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let kexts = add::kexts_of(&kext);
        let main = kexts.first().map(|(id, b)| add::describe(id, b)).ok_or_else(|| internal("the driver is gone"))?;
        let fits = match add::check(&p.dir, &self.kept_kexts(&s, None)?, &kext).map_err(|e| internal(format!("{e:#}")))? {
            Ok(f) => f,
            Err(r) => return Err(refused(r.code, r.count, &r.names)),
        };
        let base = sha256(&p.installed);
        let replaces: Vec<String> = fits.replaces.iter().map(|r| r.kext.id.clone()).collect();
        let instead_of = self.device(&p.dir, &s, &kext, &kexts).1.into_iter().map(|k| k.id).collect();
        let xkc = Self::collection(fits.linked, &p.installed)?;
        drop(p);
        self.boot().room_for(xkc.len() as u64).map_err(boot_fault)?;
        tell("password");
        self.world.password(peer, proof, &format!("Anathema wants to add the driver \"{}\" (checksum {}...) for one start on trial.", listed.as_ref().map_or(&main.name, |l| &l.name), &sha[..12])).map_err(|c| Bad(c, json!({})))?;
        tell("writing");
        let _changes = self.changing();
        let _held = self.quiet()?;
        if sha256(&self.installed()?) != base {
            return bad("update-waiting");
        }
        let mut files = Files::default();
        for (path, data) in crate::files::from_folder(&kext).map_err(|n| internal(n.code))?.iter() {
            files.add(path, data.clone()).map_err(|n| internal(n.code))?;
        }
        // the bytes that were linked are the bytes that were asked for
        if files.digest() != sha {
            return bad("check-first");
        }
        let mut names: Vec<&str> = s.drivers.iter().filter(|d| d.state == store::KEPT && d.id != main.id).map(Driver::shown_name).collect();
        names.insert(0, listed.as_ref().map_or(&main.name, |l| &l.name));
        let names = names.join(", ");
        let to = self.dir.join("added").join(sha);
        if !to.is_dir() {
            private(&self.dir.join("added")).map_err(internal)?;
            fs::rename(&dir, &to).map_err(internal)?;
        }
        // only one can wait: whoever adds another is told which one it pushed out
        let pushed_out = s.drivers.iter().find(|d| d.state == store::WAITING && d.sha256 != sha).map(|d| d.shown_name().to_string());
        let replaced = |d: &Driver| d.state == store::WAITING || d.id == main.id && ![store::KEPT, store::REMOVING].contains(&d.state.as_str());
        let gone: Vec<Driver> = s.drivers.iter().filter(|d| replaced(d)).cloned().collect();
        s.drivers.retain(|d| !replaced(d));
        gone.iter().for_each(|d| s.unsay(d));
        let info = kexts[0].1.info.get("NSHumanReadableCopyright").and_then(Plist::as_str).map(short);
        s.drivers.push(Driver {
            id: main.id, name: main.name, version: main.version, file: fs::read_to_string(to.join("file")).unwrap_or_default(), sha256: sha.into(), anathema: listed.is_some(), listed,
            signer: signer_of(&files), copyright: info, replaces, instead_of, state: store::WAITING.into(), reason: None, since: now_rfc3339(), running: false, aside: false, removed_from: None,
        });
        s.trial = Some(sha256(&xkc));
        // first the memory, then the record: with the record alone a start would have a driver nobody can name
        self.save(&s)?;
        if let Err(e) = self.put(TRIAL, &xkc, &base, &names) {
            // the record may be there in spite of the error: the driver is forgotten only when it surely isn't, else the
            // next start tells (Store::new_start)
            if self.change(|b| b.off(TRIAL)).is_ok() {
                s.drivers.retain(|d| d.state != store::WAITING);
                s.trial = None;
                self.save(&s)?;
            }
            return Err(boot_fault(e));
        }
        self.sweep(&s);
        let mut out = self.answer(&s)?;
        out["replaced_waiting"] = pushed_out.into();
        Ok(out)
    }

    pub fn keep(&self, peer: &Peer, name: &str, proof: &Proof, tell: &mut dyn FnMut(&str)) -> Answer {
        self.admin(peer)?;
        // the first request can be faster than the look at this start
        self.new_start()?;
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = self.load();
        let Some(i) = s.find(name, &[store::ON_TRIAL]) else {
            if let Some(i) = s.find(name, &[store::SET_ASIDE]) {
                return self.take_back(peer, s, i, proof, tell);
            }
            return bad(if s.find(name, &[store::WAITING, store::KEPT, store::TRIAL_OVER, store::TRIAL_FAILED]).is_some() { "not-in-trial" } else { "unknown-driver" });
        };
        tell("password");
        self.world.password(peer, proof, &format!("Anathema wants to keep the driver \"{}\" for every start.", s.drivers[i].shown_name())).map_err(|c| Bad(c, json!({})))?;
        tell("writing");
        let _changes = self.changing();
        let _held = self.quiet()?;
        let r = self.boot().record(TRIAL).map_err(no_esp)?;
        if r.map(|r| r.sha256) != s.trial || s.trial.is_none() {
            return bad("not-in-trial");
        }
        s.keep(&now_rfc3339());
        let next = self.prepare(&s)?;
        if let Err(e) = self.change(|b| b.keep_trial()) {
            // the record may be there in spite of the error: then the next start takes it for kept (Store::new_start)
            let _ = fs::remove_file(&next);
            // mounted, and there is no record to write over yet
            return Err(if e == anathema_update::esp::MOUNTED { no_esp(e) } else { internal(e) });
        }
        self.done(&next, &s);
        self.answer(&s)
    }

    pub fn cancel(&self, peer: &Peer) -> Answer {
        self.admin(peer)?;
        // the first request can be faster than the look at this start
        self.new_start()?;
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let _changes = self.changing();
        let mut s = self.load();
        if !s.drivers.iter().any(|d| d.state == store::WAITING) {
            return bad("unknown-driver");
        }
        let _held = self.world.hold_boot().ok_or(Bad("busy", json!({})))?;
        s.drivers.retain(|d| d.state != store::WAITING);
        s.trial = None;
        let next = self.prepare(&s)?;
        if let Err(e) = self.change(|b| b.off(TRIAL)) {
            let _ = fs::remove_file(&next);
            return Err(no_esp(e));
        }
        // only leftovers: the next start tidies too
        let _ = self.change(|b| b.tidy());
        self.done(&next, &s);
        self.answer(&s)
    }

    pub fn remove(&self, peer: &Peer, name: &str, proof: &Proof, tell: &mut dyn FnMut(&str)) -> Answer {
        self.admin(peer)?;
        self.new_start()?;
        let ids = self.load().named(name);
        if ids.len() > 1 {
            return Err(Bad("several-named", json!({"ids": ids})));
        }
        if self.load().find(name, &[store::WAITING]).is_some() {
            return self.cancel(peer);
        }
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = self.load();
        let Some(i) = s.find(name, &[store::ON_TRIAL, store::KEPT, store::TRIAL_OVER, store::TRIAL_FAILED, store::OFF_UPDATE, store::OFF_BAD, store::SET_ASIDE]) else {
            return bad("unknown-driver");
        };
        let (id, was) = (s.drivers[i].id.clone(), s.drivers[i].state.clone());
        if was != store::ON_TRIAL && was != store::KEPT {
            let _changes = self.changing();
            let gone = s.drivers.remove(i);
            s.unsay(&gone);
            let state = self.save(&s)?;
            self.sweep(&s);
            return Ok(json!({"state": state}));
        }
        // the collection without it, before anybody types a password. With none left there is nothing to join.
        let rest = if was == store::KEPT { self.kept_kexts(&s, Some(&id))? } else { Vec::new() };
        let mut new = None;
        if !rest.is_empty() {
            tell("building");
            let p = self.unpacked()?;
            match add::join(&p.dir, &rest).map_err(|e| internal(format!("{e:#}")))? {
                Ok(l) => {
                    let xkc = Self::collection(l, &p.installed)?;
                    self.boot().room_for(xkc.len() as u64).map_err(boot_fault)?;
                    new = Some((xkc, sha256(&p.installed)));
                }
                Err((_, r)) => return Err(refused(r.code, r.count, &r.names)),
            }
        }
        tell("password");
        self.world.password(peer, proof, &format!("Anathema wants to remove the driver \"{}\".", s.drivers[i].shown_name())).map_err(|c| Bad(c, json!({})))?;
        tell("writing");
        let _changes = self.changing();
        let _held = self.quiet()?;
        if let Some((_, base)) = &new {
            if sha256(&self.installed()?) != *base {
                return bad("update-waiting");
            }
        }
        let runs = s.drivers[i].running;
        let since = std::mem::replace(&mut s.drivers[i].since, now_rfc3339());
        s.drivers[i].state = store::REMOVING.into();
        s.drivers[i].removed_from = s.kept.clone().filter(|_| was == store::KEPT);
        let mut after = s.clone();
        if was == store::KEPT {
            after.kept = new.as_ref().map(|(xkc, _)| sha256(xkc));
        }
        if !runs {
            after.drivers.remove(i);
        }
        // how it will be, on the drive first: without room for that nothing is begun, and the driver stays kept
        let next = self.prepare(&after)?;
        // then that it is being removed: a start that finds this and the old collection keeps the driver
        self.save(&s)?;
        if was == store::KEPT {
            let done = match &new {
                Some((xkc, base)) => {
                    let names: Vec<&str> = s.drivers.iter().filter(|d| d.state == store::KEPT).map(Driver::shown_name).collect();
                    self.put(KEPT, xkc, base, &names.join(", ")).map_err(boot_fault)
                }
                None => self.change(|b| b.off(KEPT)).map_err(no_esp),
            };
            if let Err(e) = done {
                let _ = fs::remove_file(&next);
                // The next start still has it: it is kept, and "remove" can be asked for again. If the record can't be
                // read, or is the new one in spite of the error, the next start decides (Store::new_start).
                if s.kept.is_some() && self.boot().record(KEPT).ok().flatten().map(|r| r.sha256) == s.kept {
                    s.drivers[i].state = was;
                    s.drivers[i].since = since;
                    s.drivers[i].removed_from = None;
                    self.save(&s)?;
                }
                return Err(e);
            }
        }
        let _ = self.change(|b| b.tidy());
        self.done(&next, &after);
        self.answer(&after)
    }

    /// Plain text for a bug report: nothing that says who or where somebody is.
    pub fn report(&self, peer: &Peer) -> Answer {
        self.admin(peer)?;
        let state = self.state_of(&self.load());
        let mut t = String::from("Anathema driver report\n");
        for k in ["ready", "why_not", "this_start", "restart_needed"] {
            t += &format!("{k}: {}\n", state[k]);
        }
        for d in state["drivers"].as_array().into_iter().flatten() {
            t += &format!("driver: {} {} {} state {} reason {} running {} in use {} instead of {} device has {} sha256 {}\n", d["name"], d["id"], d["version"], d["state"], d["reason"], d["running"], d["in_use"], d["instead_of"], d["device_has"], d["sha256"]);
        }
        for d in state["builtin"].as_array().into_iter().flatten() {
            t += &format!("built in: {} {} in use {} replaced by {}\n", d["name"], d["version"], d["in_use"], d["replaced_by"]);
        }
        let boot = self.boot();
        let args = self.world.boot_args();
        let running = added::started_with(&args);
        for p in [TRIAL, KEPT] {
            match boot.record(p) {
                // the loader counts a start before it uses the collection: the one that runs now hasn't failed
                Ok(Some(r)) => {
                    let failed = r.tries.saturating_sub(running.is_some_and(|(_, sum)| r.sha256.starts_with(sum)).into());
                    t += &format!("{p}: {} {} made for {} failed starts {failed}\n", r.file, &r.sha256[..16], &r.base[..16]);
                }
                Ok(None) => t += &format!("{p}: off\n"),
                Err(e) => t += &format!("{p}: {e}\n"),
            }
        }
        Ok(json!({"text": t}))
    }

    // ------------------------------------------------------------- the start

    /// Once per start, before any request. True: somebody has to call [`Engine::good_start`] when macOS is up.
    pub fn new_start(&self) -> Result<bool, Bad> {
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = self.load();
        let session = self.world.session();
        let args = self.world.boot_args();
        let with = added::started_with(&args);
        if s.session == session && !session.is_empty() {
            return Ok(with.is_some());
        }
        let _ = fs::remove_dir_all(self.work_dir("staged"));
        let boot = self.boot();
        // only added drivers are compared with it, and it is the long part of this look
        let base = if s.drivers.is_empty() { String::new() } else { sha256(&boot.read_anyway(USUAL).map_err(no_esp)?.ok_or_else(|| no_esp("it has no kernel collection".into()))?) };
        let (untold, before) = (self.untold_in(&s.session), s.left_out.clone());
        let now = now_rfc3339();
        let todo = s.new_start(&Start {
            session: &session, now: &now, with, base: &base, ended_well: self.ended_well(&s.session.clone()),
            trial: boot.record(TRIAL).map_err(no_esp)?, kept: boot.record(KEPT).map_err(no_esp)?,
            left_out: boot.starts().map_err(no_esp)?.and_then(|r| {
                let words = |v: Vec<&str>| v.into_iter().map(Into::into).collect();
                Some((why_out(&r)?, words(r.left_out()), words(r.stay_off())))
            }),
        });
        if let Some(l) = s.left_out.as_mut().filter(|l| ["once", "stay"].contains(&l.why.as_str())) {
            l.untold = untold.or_else(|| before.filter(|b| b.why == "stay" && l.why == b.why).and_then(|b| b.untold));
        }
        // it can take a minute after a login until all is read, and the PC can be off again by then
        if s.left_out.as_ref().is_some_and(|l| l.new) {
            self.publish_early(&s)?;
        }
        // all that takes long comes before the changes. Joining unpacks the parts too, which writes this list.
        if !self.list_is_current() && !todo.join_again {
            let _ = self.unpacked();
        }
        self.list_left_out();
        let mut changes = None;
        if todo != Default::default() {
            // not "quiet": a system update that waits for its restart has nothing to do with these files
            let _held = self.world.hold_boot().ok_or(Bad("busy", json!({})))?;
            if todo.join_again {
                // that takes more than records: mounted, it has to wait, and must not end with the drivers switched off
                boot.read(KEPT).map_err(no_esp)?;
            }
            let told = todo.join_again && self.set_aside(&mut s, &now);
            let joined = (todo.join_again && s.drivers.iter().any(|d| d.state == store::KEPT)).then(|| self.joined(&s));
            changes = Some(self.changing());
            if todo.trial_off {
                boot.off(TRIAL).map_err(no_esp)?;
            }
            if todo.kept_off {
                boot.off(KEPT).map_err(no_esp)?;
            }
            if todo.join_again {
                self.join_again(&mut s, joined, told, &now)?;
            }
            boot.tidy().map_err(no_esp)?;
        }
        let changes = changes.unwrap_or_else(|| self.changing());
        self.remember(&s)?;
        self.sweep(&s);
        drop(changes);
        self.publish(&s)?;
        Ok(with.is_some())
    }

    /// The kept drivers that Anathema now brings itself, as new or newer, stop being kept. A driver is only ever
    /// judged by its own identifiers: anything that Anathema doesn't have under the same one stays as it is.
    fn set_aside(&self, s: &mut Store, now: &str) -> bool {
        let Ok(p) = self.unpacked() else { return false };
        let ours = Self::ours(&p.dir);
        let covered = |id: &str, b: &_| {
            let theirs = add::version(&add::describe(id, b).version);
            ours.iter().any(|(k, _)| k.id == id && theirs.is_some() && add::version(&k.version) >= theirs)
        };
        let mut gone = Vec::new();
        for d in s.drivers.iter_mut().filter(|d| d.state == store::KEPT) {
            let Ok(kext) = Self::kext_in(&self.dir.join("added").join(&d.sha256)) else { continue };
            let kexts = add::kexts_of(&kext);
            if !kexts.is_empty() && kexts.iter().all(|(id, b)| covered(id, b)) {
                d.state = store::SET_ASIDE.into();
                d.since = now.into();
                d.running = false;
                gone.push(d.clone());
            }
        }
        s.say(store::SET_ASIDE, &gone, now);
        !gone.is_empty()
    }

    /// The user wants a set aside driver after all. It stays until an update decides again.
    fn take_back(&self, peer: &Peer, mut s: Store, i: usize, proof: &Proof, tell: &mut dyn FnMut(&str)) -> Answer {
        tell("password");
        self.world.password(peer, proof, &format!("Anathema wants to use the driver \"{}\" instead of its own.", s.drivers[i].shown_name())).map_err(|c| Bad(c, json!({})))?;
        tell("writing");
        let changes = self.changing();
        let _held = self.quiet()?;
        s.drivers[i].state = store::KEPT.into();
        s.drivers[i].since = now_rfc3339();
        let (xkc, base) = self.joined(&s)?;
        s.kept = Some(sha256(&xkc));
        let next = self.prepare(&s)?;
        let names: Vec<&str> = s.drivers.iter().filter(|d| d.state == store::KEPT).map(Driver::shown_name).collect();
        if let Err(e) = self.put(KEPT, &xkc, &base, &names.join(", ")) {
            let _ = fs::remove_file(&next);
            return Err(boot_fault(e));
        }
        // publishing reads the whole collection, and a shutdown doesn't wait for that
        if fs::rename(&next, self.dir.join("store.json")).is_ok() {
            drop(changes);
            let _ = self.publish(&s);
            self.sweep(&s);
        }
        self.answer(&s)
    }

    /// The collection of now with the kept drivers, and the checksum of the one without them. Only reads.
    fn joined(&self, s: &Store) -> Result<(Vec<u8>, String), Bad> {
        self.unpacked().and_then(|p| match add::join(&p.dir, &self.kept_kexts(s, None)?).map_err(|e| internal(format!("{e:#}")))? {
            Ok(l) => Ok((Self::collection(l, &p.installed)?, sha256(&p.installed))),
            Err((_, r)) => Err(refused(r.code, r.count, &r.names)),
        })
    }

    /// An update brought another xkc.bin: with its parts the kept drivers go into the new one, or they are out.
    fn join_again(&self, s: &mut Store, joined: Option<Result<(Vec<u8>, String), Bad>>, told: bool, now: &str) -> Result<(), Bad> {
        // every kept one was set aside
        let Some(joined) = joined else {
            self.change(|b| b.off(KEPT)).map_err(no_esp)?;
            s.kept = None;
            return Ok(());
        };
        let kept: Vec<Driver> = s.drivers.iter().filter(|d| d.state == store::KEPT).cloned().collect();
        let names: Vec<&str> = kept.iter().map(Driver::shown_name).collect();
        let why = match joined {
            Ok((xkc, base)) => match self.put(KEPT, &xkc, &base, &names.join(", ")) {
                Ok(()) => {
                    s.kept = Some(sha256(&xkc));
                    // the window shows one thing: that a driver was set aside matters more
                    if !told {
                        s.say("rejoined", &kept, now);
                    }
                    return Ok(());
                }
                Err(Fault::NoRoom { .. }) => "no-room".to_string(),
                Err(e) => return Err(boot_fault(e)),
            },
            Err(Bad("refused", v)) => v["refused"]["code"].as_str().unwrap_or("parts-other").to_string(),
            Err(Bad(code, _)) => code.to_string(),
        };
        self.change(|b| b.off(KEPT)).map_err(no_esp)?;
        s.kept = None;
        let off: Vec<Driver> = s.kept_become(store::OFF_UPDATE, Some(&why), now).into_iter().map(|(_, d)| d).collect();
        s.say(store::OFF_UPDATE, &off, now);
        Ok(())
    }

    /// The start `session` was ended in order (launchd told the service), or lasted long enough.
    fn ended_well(&self, session: &str) -> bool {
        fs::read_to_string(self.dir.join("ended")).is_ok_and(|e| e == session)
    }

    /// `well`: this start ends in order now, or has lasted long. Else it goes on, and nobody knows yet.
    pub fn end(&self, well: bool) {
        let at = self.dir.join("ended");
        let r = if well { write_atomic(&at, self.world.session().as_bytes(), 0o600) } else { Ok(drop(fs::remove_file(&at))) };
        if let Err(e) = r {
            eprintln!("the end of this start was not noted: {e}");
        }
    }

    pub(crate) fn changing(&self) -> MutexGuard<'_, ()> {
        self.changes.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// macOS goes down. What is being changed ends whole and nothing new begins while the answer is held; what is only
    /// read is given up, the next start looks again.
    pub fn stop(&self) -> MutexGuard<'_, ()> {
        // A start that was not looked at yet leaves the word about the one before it, which the next look asks for.
        if self.load().session == self.world.session() {
            self.end(true);
        }
        self.changing()
    }

    /// The loader knows that this start is good.
    pub fn boot_is_closed(&self) -> Result<bool, Bad> {
        Ok(self.boot().starts().map_err(no_esp)?.is_some_and(|r| !r.is_open()))
    }

    /// Why the loader could not be told that the start `session` was good. It takes that one for a bad one then.
    fn untold_in(&self, session: &str) -> Option<String> {
        let t = fs::read_to_string(self.dir.join("untold")).ok()?;
        let (of, code) = t.split_once(' ')?;
        (of == session && !session.is_empty()).then(|| code.into())
    }

    /// Kept for the next start, which has to say why it is without drivers, and shown in the list of now. Reads nothing
    /// from the boot partition: a shutdown can be waiting.
    fn untold(&self, code: Option<&str>) {
        let session = self.world.session();
        let (at, list) = (self.dir.join("untold"), self.dir.join("state.json"));
        let noted = match code {
            _ if self.untold_in(&session).as_deref() == code => Ok(()),
            Some(c) => write_atomic(&at, format!("{session} {c}").as_bytes(), 0o600).map_err(|e| e.to_string()),
            None => fs::remove_file(&at).map_err(|e| e.to_string()),
        };
        let shown = || -> Option<()> {
            let mut state: Value = serde_json::from_slice(&fs::read(&list).ok()?).ok()?;
            // also when it was noted before: another writer of the list may not have known
            if state["untold"].as_str() == code {
                return None;
            }
            state.as_object_mut()?.insert("untold".into(), code.into());
            write_atomic(&list, &serde_json::to_vec_pretty(&state).ok()?, 0o644).ok()
        };
        shown();
        if let Err(e) = noted {
            eprintln!("why the loader was not told was not noted: {e}");
        }
    }

    /// Somebody could use this start: the loader need not leave anything out of the next one. `going_down`: there is no
    /// time to wait for others.
    pub fn close_start(&self, going_down: bool) -> Result<bool, Bad> {
        let r = self.close_the_start(going_down).map_err(|b| match b {
            // no start is counted before there is a record, and that is only made without a mount: nothing is lost
            Bad("boot-partition-open", v) if matches!(self.boot().starts(), Ok(None)) => Bad("no-starts-noted-yet", v),
            b => b,
        });
        match &r {
            Ok(_) => self.untold(None),
            Err(Bad(code @ ("boot-partition-read-only" | "boot-partition-open"), _)) => self.untold(Some(code)),
            Err(_) => {}
        }
        r
    }

    fn close_the_start(&self, going_down: bool) -> Result<bool, Bad> {
        // most often there is nothing to write, and then nobody has to be kept waiting
        if self.boot_is_closed()? {
            return Ok(false);
        }
        let busy = || Bad("busy", json!({}));
        if going_down {
            // what is being changed ends first, and may still want the partition
            let _changes = self.changing();
            let _held = self.world.hold_boot_briefly().ok_or_else(busy)?;
            return self.boot().close_start().map_err(no_esp);
        }
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let _held = self.world.hold_boot().ok_or_else(busy)?;
        let _changes = self.changing();
        self.boot().close_start().map_err(no_esp)
    }

    /// The next start uses all drivers again, also those that stay out after two bad starts.
    pub fn use_all(&self, peer: &Peer) -> Answer {
        self.admin(peer)?;
        self.new_start()?;
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = self.load();
        let Some(l) = s.left_out.as_mut().filter(|l| l.why != "was") else { return bad("all-in-use") };
        (l.back, l.new) = (true, false);
        let _held = self.world.hold_boot().ok_or(Bad("busy", json!({})))?;
        let changes = self.changing();
        // As in `keep`: the new memory is on the drive before the boot partition is touched, so that an error always means
        // that nothing was changed.
        let next = self.dir.join("store.next");
        write_atomic(&next, &s.to_disk().map_err(internal)?, 0o600).map_err(internal)?;
        if let Err(e) = self.boot().use_all() {
            // the record is one sector, the old or the new one, and can be the new one in spite of the error
            if !self.boot().all_on() {
                let _ = fs::remove_file(&next);
                return Err(no_esp(e));
            }
        }
        // The next start has them all now, whatever fails from here on: it reads that from the boot partition.
        let saved = fs::rename(&next, self.dir.join("store.json")).is_ok();
        // publishing reads the whole collection, and a shutdown doesn't wait for that
        drop(changes);
        if saved {
            let _ = self.publish(&s);
        }
        self.answer(&s)
    }

    /// macOS is up and stays up.
    pub fn good_start(&self) -> Result<(), Bad> {
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = self.load();
        let _held = self.world.hold_boot().ok_or(Bad("busy", json!({})))?;
        let changes = self.changing();
        self.boot().good_start().map_err(no_esp)?;
        s.good = true;
        self.remember(&s)?;
        drop(changes);
        self.publish(&s).map(drop)
    }

    /// Files of drivers nobody lists any more.
    fn sweep(&self, s: &Store) {
        let used = s.folders();
        for e in fs::read_dir(self.dir.join("added")).into_iter().flatten().flatten() {
            if !used.iter().any(|u| e.file_name().to_str() == Some(u)) {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
}

/// Why this start is without some drivers, None when it has all. "was": the last one was without them.
fn why_out(r: &Starts) -> Option<&'static str> {
    match r.safe() {
        Safe::Trial if r.stay_off().is_empty() => Some("was"),
        _ if r.left_out().is_empty() => None,
        Safe::Stay => Some("stay"),
        // the rest is in use, or comes back by itself
        _ if !r.more_than_off() => Some("twice"),
        Safe::Once => Some("once"),
        _ => Some("panics"),
    }
}

fn refused(code: &str, count: usize, names: &[String]) -> Bad {
    Bad("refused", json!({"refused": {"code": code, "count": count, "names": names}}))
}

fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// The name in a Developer ID signature, as the file has it: a text, not a proof.
fn signer_of(files: &Files) -> Option<String> {
    let mark = b"Developer ID Application: ";
    let (_, d) = files.iter().find(|(p, d)| p.starts_with("Contents/MacOS/") && d.windows(mark.len()).any(|w| w == mark))?;
    let at = d.windows(mark.len()).position(|w| w == mark)?;
    let name: Vec<u8> = d[at..].iter().copied().take(160).take_while(|c| !c.is_ascii_control() && *c != 0).collect();
    let name = String::from_utf8_lossy(&name).into_owned();
    // the certificate's next field starts right behind the team
    Some(short(name.find(')').map_or(name.as_str(), |i| &name[..=i])))
}

pub fn private(dir: &Path) -> std::io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

#[cfg(test)]
mod tests {
    use super::{internal, line};

    #[test]
    fn a_full_drive_is_said_plainly() {
        let e = std::io::Error::from_raw_os_error(28);
        let said = crate::words::fault(&line(Err(internal(e))));
        assert_eq!(said, "The macOS drive is full. Free some space and try again. Nothing was changed.");
    }
}
