//! "prepare": the long part of an update of the whole system, while the person goes on working. Nothing in use changes.
//! The signed kit is unpacked where only root can write, and its program (`anathema-core prepare`) fetches Apple's files
//! from Apple and makes the new ones. It can be stopped at any time and goes on where it was, also after a power cut.
//! Nothing it says is believed: `apply` compares each file with the signed list again (system.rs).

use crate::manifest::{self, FileEntry};
use crate::state::{now_rfc3339, write_status, Status};
use crate::system::{Parts, Stage};
use crate::updater::{boot_files_fit, copy_in, fe, open_fs, private_dir, read_request, Outcome, Updater};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

/// Where the kit's program leaves the kext collection it linked, inside the update's folder.
const BOOT: &str = "keep/boot";
const STOP: &str = "stop-prepare";

/// Only plain files and folders, only below `to`.
fn unpack(tar: &Path, to: &Path) -> Result<(), String> {
    private_dir(to).map_err(fe)?;
    let mut a = tar::Archive::new(File::open(tar).map_err(fe)?);
    for e in a.entries().map_err(fe)? {
        let mut e = e.map_err(fe)?;
        let path = e.path().map_err(fe)?.into_owned();
        if !path.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
            return Err(format!("{} is not a place in the kit", path.display()));
        }
        let at = to.join(&path);
        match e.header().entry_type() {
            tar::EntryType::Directory => private_dir(&at).map_err(fe)?,
            tar::EntryType::Regular => {
                private_dir(at.parent().unwrap_or(to)).map_err(fe)?;
                let x = e.header().mode().map_err(fe)? & 0o100 != 0;
                let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(if x { 0o700 } else { 0o600 }).open(&at).map_err(fe)?;
                io::copy(&mut e, &mut f).map_err(fe)?;
            }
            _ => return Err(format!("{} in the kit is neither a file nor a folder", path.display())),
        }
    }
    Ok(())
}

/// The app counts ten minutes from the last change of status.json, or 90 seconds when it finds a job nobody watched.
const SIGN_OF_LIFE: Duration = Duration::from_secs(30);

/// Under this the preparation stops by itself. macOS can't even start with 100 MB, and the app must still be told. The kit's
/// program begins no step that would leave less than this.
const ROOM_TO_WORK: u64 = 500_000_000;
const NO_ROOM: &str = "There is too little free space on this PC, so getting the update ready stopped. What is done so far is kept, and your PC works as before.";

/// Why a preparation ended without the new files.
enum Not {
    /// The drive is full. What has to be free for the kit's program to go on, as far as it had said so.
    Room(Option<u64>),
    Other(String),
}

impl From<String> for Not {
    fn from(e: String) -> Not {
        // the only thing that is left of an error by then is the system's words
        if e.contains("os error 28)") { Not::Room(None) } else { Not::Other(e) }
    }
}
impl From<&str> for Not {
    fn from(e: &str) -> Not {
        Not::Other(e.into())
    }
}

/// Words and overall progress for one line of the kit's program. `left`: seconds until the programs are made, once known.
fn words(v: &Value, left: Option<f64>) -> Option<(&'static str, f64, String)> {
    let (done, total) = (v["done"].as_f64()?, v["total"].as_f64()?);
    let part = if total > 0.0 { (done / total).clamp(0.0, 1.0) } else { 1.0 };
    let gb = |b: f64| format!("{:.1}", b / 1e9);
    Some(match v["phase"].as_str()? {
        "look" => ("look", 0.02 * part, "Looking at what is already there.".into()),
        "fetch" => ("fetch", 0.02 + 0.33 * part, format!("Downloading from Apple: {} of {} GB.", gb(done), gb(total))),
        "translate" => {
            let how_far = match (v["programs"].as_u64(), v["of"].as_u64()) {
                (Some(n), Some(of)) if n < of => format!(": {n} of {of} programs"),
                _ => String::new(),
            };
            let time = match left.map(|s| (s / 60.0).ceil() as u64) {
                _ if how_far.is_empty() => "",
                None => ". This can take half an hour",
                Some(0 | 1) => ". About a minute left",
                Some(n) => &format!(". About {n} minutes left"),
            };
            ("translate", 0.35 + 0.6 * part, format!("Preparing the new system{how_far}{time}."))
        }
        "link" => ("link", 0.95 + 0.04 * part, "Preparing the drivers.".into()),
        _ => return None,
    })
}

/// How long the programs still take, from what this run has made so far: nothing before a minute and a twentieth of them.
#[derive(Default)]
struct Left(Option<(std::time::Instant, f64)>);

impl Left {
    fn seconds(&mut self, v: &Value, now: std::time::Instant) -> Option<f64> {
        if v["phase"] != "translate" {
            return None;
        }
        let (done, total) = (v["done"].as_f64()?, v["total"].as_f64()?);
        let (began, at) = *self.0.get_or_insert((now, done));
        let (took, made) = (now.duration_since(began).as_secs_f64(), done - at);
        (took >= 60.0 && made >= total / 20.0).then(|| took / made * (total - done))
    }
}

/// Bytes of the files in a folder and below.
fn size_below(dir: &Path) -> u64 {
    let of = |e: fs::DirEntry| match e.metadata() {
        Ok(m) if m.is_dir() => size_below(&e.path()),
        Ok(m) => m.len(),
        Err(_) => 0,
    };
    fs::read_dir(dir).into_iter().flatten().flatten().map(of).sum()
}

fn end(child: &mut Child) {
    // the translators it started too
    // SAFETY: a signal to the process group this child leads
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    let _ = child.wait();
}

impl Updater<'_> {
    pub(crate) fn whole_folder(&self, version: &str) -> PathBuf {
        self.paths.whole_system().join(version)
    }

    /// Where a file of the update comes from: the collection is linked on this Mac when the update brings the kit for it.
    pub(crate) fn source_of(&self, m: &manifest::Manifest, f: &FileEntry, staged: &Path) -> PathBuf {
        if m.has(manifest::KIT_TARGET) && f.target.eq_ignore_ascii_case("esp:anathema/xkc.bin") {
            return self.whole_folder(&m.version).join(BOOT);
        }
        staged.into()
    }

    pub fn prepare(&self, staged: &str) -> Outcome {
        let mut version = String::new();
        self.log(&format!("prepare requested, staged at {staged}"));
        self.set("working", "prepare", "", "verify", 0.0, "Checking the update.");
        match self.prepare_inner(Path::new(staged), &mut version) {
            Ok(true) => {
                self.log(&format!("system update {version}: ready"));
                self.set("done", "prepare", &version, "check", 1.0, "The update is ready. Your Mac restarts twice to finish it.");
                Outcome::Done
            }
            Ok(false) => {
                self.log(&format!("system update {version}: preparing stopped"));
                self.set("done", "prepare", &version, "stopped", 0.0, "Stopped. You can continue later.");
                Outcome::Nothing
            }
            Err(Not::Room(needs)) => {
                self.out_of_room(&version, needs);
                Outcome::Failed
            }
            Err(Not::Other(e)) => {
                // a kit that is refused leaves nothing of its size behind
                let _ = fs::remove_dir_all(self.paths.work().join("incoming"));
                self.log(&format!("prepare failed: {e}"));
                self.set("failed", "prepare", &version, "verify", 0.0, &format!("{} Your system is unchanged.", e.trim_end()));
                Outcome::Failed
            }
        }
    }

    /// Makes room for saying so, and says how much is missing.
    fn out_of_room(&self, version: &str, needs: Option<u64>) {
        let incoming = self.paths.work().join("incoming");
        // the update's own files come again with the next try: the helper's copy, the unpacked one and some for what else is written
        let ours = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum::<u64>();
        let mut kit = ours(&incoming);
        if !version.is_empty() {
            let dir = self.whole_folder(version);
            kit = kit.max(size_below(&dir.join("kit")));
            // all of it is made anew by the next try anyway
            for d in ["kit", "keep/work", "keep/tmp"] {
                let _ = fs::remove_dir_all(dir.join(d));
            }
        }
        let _ = fs::remove_dir_all(&incoming);
        let room = needs.unwrap_or(0).max(ROOM_TO_WORK + kit) + kit + 100_000_000;
        self.log(&format!("prepare failed: the drive is full, {room} bytes have to be free"));
        let s = Status { state: "failed", action: "prepare", version: version.into(), message: NO_ROOM.into(), step: "verify", progress: 0.0, at: now_rfc3339(), room: Some(room) };
        // what was deleted is free only after a moment, and somebody else may still be filling the drive
        for _ in 0..30 {
            if write_status(&self.paths, &s) {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    /// False: the person stopped it.
    fn prepare_inner(&self, staged: &Path, version: &mut String) -> Result<bool, Not> {
        let (m, incoming, _) = self.system_manifest(staged, version)?;
        let one = |target: &str| m.files.iter().find(|f| f.target == target).ok_or("This update has nothing to prepare.");
        let (parts, kit) = (one(manifest::PARTS_TARGET)?, one(manifest::KIT_TARGET)?);
        let collection = m.files.iter().find(|f| f.target.eq_ignore_ascii_case("esp:anathema/xkc.bin")).ok_or("The update has no kext collection.")?;
        match self.system().stage()? {
            // the update's folder holds what this Mac needs to go back, or files that are changing places
            Some((_, Stage::Exchanging | Stage::New | Stage::GoingBack)) => return Err("Restart your Mac before installing another update.".into()),
            Some((v, Stage::Confirmed)) if v == m.version => return Err("This update is installed already.".into()),
            _ => {}
        }
        self.drop_old_folders(Some(&m.version));

        let dir = self.whole_folder(&m.version);
        private_dir(&dir).map_err(fe)?;
        for f in [parts, kit] {
            let (sha, size) = copy_in(staged, &f.name, &incoming.join(&f.name), f.size)?;
            if size != f.size || sha != f.sha256 {
                return Err(format!("{} does not match the signed manifest.", f.name).into());
            }
        }
        // an update made for other boot files is refused at the end anyway: say it before an hour of work
        let named = Parts::parse(&fs::read(incoming.join(&parts.name)).map_err(fe)?, &m.version)?;
        boot_files_fit(&open_fs(self.esp)?.root_dir(), &named, &m).map_err(|e| {
            self.log(&format!("boot files: {e}"));
            format!("This update does not fit this Mac's system ({e}). Nothing was prepared.")
        })?;
        self.system().old_files_fit(&named).map_err(|e| {
            self.log(&format!("system files: {e}"));
            format!("This update does not fit this Mac's system ({e}). Nothing was prepared.")
        })?;
        let list = dir.join(manifest::PARTS);
        fs::rename(incoming.join(&parts.name), &list).map_err(fe)?;
        // always anew: a power cut may have left half of it
        let _ = fs::remove_dir_all(dir.join("kit"));
        unpack(&incoming.join(&kit.name), &dir.join("kit"))?;
        let _ = fs::remove_dir_all(&incoming);
        let tmp = dir.join("keep/tmp");
        let _ = fs::remove_dir_all(&tmp);
        private_dir(&tmp).map_err(fe)?;

        let mut c = Command::new(dir.join("kit/bin/anathema-core"));
        c.arg("prepare").arg("--kit").arg(dir.join("kit")).arg("--parts").arg(&list).arg("--out").arg(self.system().prepared(&m.version)).arg("--work").arg(dir.join("keep"));
        c.arg("--system").arg(self.paths.system("/")).args(["--collection-sha256", &collection.sha256]);
        c.env("TMPDIR", &tmp).current_dir(&tmp).stdin(Stdio::null()).stdout(Stdio::piped());
        c.stderr(File::create(dir.join("prepare.log")).map_err(fe)?).process_group(0);
        // SAFETY: only these two calls run between fork and exec: the person's own programs go first, on the processor and
        // on the drive, where 20 GB are read and written. The programs it starts inherit both
        unsafe {
            c.pre_exec(|| {
                libc::setpriority(libc::PRIO_PROCESS, 0, 15);
                #[cfg(target_os = "macos")]
                {
                    extern "C" {
                        fn setiopolicy_np(kind: libc::c_int, scope: libc::c_int, policy: libc::c_int) -> libc::c_int;
                    }
                    setiopolicy_np(0, 0, 4); // disk, this process, "utility": sys/resource.h
                }
                Ok(())
            })
        };
        let mut child = c.spawn().map_err(|e| format!("The update could not be prepared: {e}."))?;
        // a Mac that falls asleep would not get anywhere; without it the next start or the person goes on
        let awake = Command::new("/usr/bin/caffeinate").args(["-i", "-w", &child.id().to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        let r = self.follow(&mut child, &m.version);
        end(&mut child);
        if let Ok(mut a) = awake {
            let _ = a.kill();
            let _ = a.wait();
        }
        let _ = fs::remove_dir_all(&tmp);
        r
    }

    fn follow(&self, child: &mut Child, version: &str) -> Result<bool, Not> {
        let out = child.stdout.take().ok_or("no output")?;
        let (tx, rx) = channel();
        std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).all(|l| tx.send(l).is_ok()));
        let (mut now, mut error) = (("look", 0.0, "Checking the update.".to_string()), None);
        let mut said = std::time::Instant::now();
        let mut left = Left::default();
        let (mut needs, mut looked) = (None, std::time::Instant::now());
        loop {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(line) => {
                    let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                    needs = v["needs"].as_u64().or(needs);
                    match v["event"].as_str() {
                        Some("error") if matches!(v["code"].as_str(), Some("no-space" | "space")) => {
                            self.log(&format!("prepare: {}", v["text"].as_str().unwrap_or("")));
                            return Err(Not::Room(needs));
                        }
                        Some("error") => error = v["text"].as_str().map(String::from),
                        Some("warning" | "warn") => self.log(&format!("prepare: {}", v["text"].as_str().unwrap_or(""))),
                        Some("room") => self.log(&format!("prepare: needs {} bytes, {} free", v["need"], v["free"])),
                        _ => {}
                    }
                    let new = words(&v, left.seconds(&v, std::time::Instant::now()));
                    // any line is a sign of life, but the disk need not see each of them
                    if new.as_ref().is_some_and(|n| n.0 != now.0) || said.elapsed() > Duration::from_secs(1) {
                        self.set("working", "prepare", version, now.0, now.1, &now.2);
                        said = std::time::Instant::now();
                    }
                    now = new.unwrap_or(now);
                }
                // one big file can take minutes: the app gives up on a helper that says nothing at all
                Err(RecvTimeoutError::Timeout) if said.elapsed() > SIGN_OF_LIFE => {
                    self.set("working", "prepare", version, now.0, now.1, &now.2);
                    said = std::time::Instant::now();
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if self.told_to_stop() {
                return Ok(false);
            }
            // whoever fills the drive: the kit's program looks only now and then
            if looked.elapsed() >= Duration::from_secs(1) {
                looked = std::time::Instant::now();
                if (self.free)(self.paths.root()).is_some_and(|n| n < ROOM_TO_WORK) {
                    return Err(Not::Room(needs));
                }
            }
        }
        if child.wait().map_err(fe)?.success() {
            return Ok(true);
        }
        Err(Not::Other(error.map_or("The update could not be prepared.".into(), |e| format!("{}.", e.trim_end_matches('.')))))
    }

    /// Without a request, a preparation that is still "working" died with the Mac: the app would show its last bar until it
    /// gave up waiting. What was made is kept, so it counts as stopped.
    pub(crate) fn prepare_was_cut(&self) {
        let Some(s) = fs::read(self.paths.status()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return };
        if s["action"] == "prepare" && s["state"] == "working" {
            let version = s["version"].as_str().unwrap_or("");
            self.log(&format!("system update {version}: preparing was cut short, it can go on"));
            self.set("done", "prepare", version, "stopped", 0.0, "Stopped. You can continue later.");
        }
    }

    /// launchd starts no second helper while this one runs, so it looks for that request itself.
    fn told_to_stop(&self) -> bool {
        let Ok(rd) = fs::read_dir(self.paths.requests()) else { return false };
        for p in rd.flatten().map(|e| e.path()).filter(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))) {
            let Some(body) = read_request(&p, self.owner_ok) else { continue };
            if serde_json::from_slice::<Value>(&body).is_ok_and(|v| v["action"] == STOP) {
                let _ = fs::remove_file(&p);
                return true;
            }
        }
        false
    }

    /// The folders of all updates but `next` and the last one, which holds what "Undo" needs.
    pub(crate) fn drop_old_folders(&self, next: Option<&str>) {
        let Ok(stage) = self.system().stage() else { return };
        let last = stage.map(|s| s.0);
        for e in fs::read_dir(self.paths.whole_system()).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let folder = e.file_type().is_ok_and(|t| t.is_dir());
            if folder && manifest::parse_version(&name).is_some() && Some(name.as_str()) != next && Some(&name) != last.as_ref() {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_long_part_says_how_far_it_is_and_how_long() {
        let t0 = std::time::Instant::now();
        let mut left = Left::default();
        let mut at = |secs: u64, done: u64, n: u64| {
            let v = serde_json::json!({"event": "prepare", "phase": "translate", "done": done, "total": 1000, "programs": n, "of": 400});
            let l = left.seconds(&v, t0 + Duration::from_secs(secs));
            words(&v, l).unwrap()
        };
        // a run that goes on: what an earlier one made says nothing about the speed
        assert_eq!(at(0, 200, 7).2, "Preparing the new system: 7 of 400 programs. This can take half an hour.");
        assert_eq!(at(30, 260, 8).2, "Preparing the new system: 8 of 400 programs. This can take half an hour.");
        let (_, bar, text) = at(100, 300, 9);
        assert_eq!(text, "Preparing the new system: 9 of 400 programs. About 12 minutes left.");
        assert!((bar - 0.53).abs() < 1e-9);
        assert_eq!(at(790, 990, 399).2, "Preparing the new system: 399 of 400 programs. About a minute left.");
        assert_eq!(at(800, 1000, 400).2, "Preparing the new system.");
    }

    #[test]
    fn a_full_drive_is_told_from_other_troubles() {
        assert!(matches!(Not::from(fe(io::Error::from_raw_os_error(libc::ENOSPC))), Not::Room(None)));
        assert!(matches!(Not::from(fe(io::Error::from_raw_os_error(libc::EIO))), Not::Other(_)));
    }

    #[test]
    fn a_kit_cannot_leave_its_folder() {
        let t = tempfile::tempdir().unwrap();
        let tar = |name: &str, kind: tar::EntryType| {
            let mut h = tar::Header::new_old();
            h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            h.set_entry_type(kind);
            h.set_mode(0o755);
            h.set_size(0);
            h.set_cksum();
            let mut b = tar::Builder::new(Vec::new());
            b.append(&h, io::empty()).unwrap();
            let p = t.path().join("k.tar");
            fs::write(&p, b.into_inner().unwrap()).unwrap();
            p
        };
        for (i, (name, kind, ok)) in [("bin/x", tar::EntryType::Regular, true), ("../x", tar::EntryType::Regular, false), ("/x", tar::EntryType::Regular, false), ("x", tar::EntryType::Symlink, false), ("x", tar::EntryType::Link, false)].into_iter().enumerate() {
            let to = t.path().join(i.to_string());
            assert_eq!(unpack(&tar(name, kind), &to).is_ok(), ok, "{name} {kind:?}");
        }
        assert_eq!(fs::metadata(t.path().join("0/bin/x")).unwrap().permissions().mode() & 0o777, 0o700);
    }
}
