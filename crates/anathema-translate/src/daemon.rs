//! The translation queue: scan an app, keep the originals, run m27aot, answer status questions.
//!
//! Outputs land in `<state>/staging`. With `installing`, a finished app then takes the place of
//! the original (see `install`); quarantined apps wait for the trust check (design, phase 1).

#[cfg(unix)]
use crate::install;
use crate::manifest::{storable, Entry, Manifest, State};
use crate::scan::{self, Item, Phase};
#[cfg(unix)]
use crate::seal;
use anathema_media::hash;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// We run as root on files users can change: never follow a link swapped in after the scan, in
/// the file's name or in any folder above it.
fn copy_no_follow(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    let mut src = install::open_read(from)?;
    #[cfg(not(unix))]
    let mut src = std::fs::File::open(from)?;
    std::io::copy(&mut src, &mut std::fs::File::create(to)?)?;
    Ok(())
}

/// m27aot's exit code 5: the file has a signature that can't be read in full. Translated anyway it could run without its
/// sandbox, and an app without this one file could run with fewer limits than it came with.
#[derive(Debug)]
struct Unreadable(String);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "not translated: {}", self.0)
    }
}

impl std::error::Error for Unreadable {}

/// The last lines of what a run said.
fn tail(stderr: &[u8]) -> String {
    let err = String::from_utf8_lossy(stderr);
    let tail: Vec<&str> = err.lines().rev().take(5).collect();
    tail.into_iter().rev().collect::<Vec<_>>().join(" / ")
}

pub struct Daemon {
    state: PathBuf,
    translator: PathBuf,
    manifest: Mutex<Manifest>,
    install: bool,
}

/// Whether `what` is a line of this file in a slot. `installed` has the checksum of the main executable we put in place,
/// `exchange` the folder that is the app since then. Both are written before the exchange; when an app of ours is
/// exchanged for another, they have a line for each, for whichever of the two a cut leaves in place.
#[cfg(unix)]
fn noted(slot: &Path, file: &str, what: &str) -> bool {
    std::fs::read_to_string(slot.join(file)).is_ok_and(|s| s.lines().any(|l| l == what))
}

/// Which folder this is, wherever it is moved on its volume. Without the volume's number: macOS gives those out anew at
/// each start, and the note is for the start after a power cut. Only folders of one volume can be exchanged anyway.
#[cfg(unix)]
fn folder_id(p: &Path) -> std::io::Result<String> {
    Ok(std::os::unix::fs::MetadataExt::ino(&std::fs::symlink_metadata(p)?).to_string())
}

/// Writes a line of notes so that a full disk or a power cut leaves the old ones or the new ones, never half of them,
/// and that they are on the disk before what comes next.
#[cfg(unix)]
fn note(slot: &Path, file: &str, text: &str) -> std::io::Result<()> {
    let new = slot.join(format!("{file}.new"));
    let mut f = std::fs::File::create(&new)?;
    std::io::Write::write_all(&mut f, text.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&new, slot.join(file))?;
    std::fs::File::open(slot)?.sync_all()
}

/// Whether `app` is what we made of `original`: then some of the files that only run on arm64 there no longer do here.
/// The checksum of the main executable doesn't show that when Apple's x86 half was in it from the start.
#[cfg(unix)]
fn made_from(app: &Path, original: &Path) -> std::io::Result<bool> {
    Ok(scan::scan(app)?.len() < scan::scan(original)?.len())
}

fn file_sha(p: &Path) -> std::io::Result<String> {
    hash::sha256_reader(std::fs::File::open(p)?, &mut |_| {})
}

impl Daemon {
    pub fn new(state: PathBuf, translator: PathBuf) -> Result<Daemon> {
        std::fs::create_dir_all(state.join("originals"))?;
        // copies of other people's files, some of which only their owner may read
        #[cfg(unix)]
        std::fs::set_permissions(state.join("originals"), std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        std::fs::create_dir_all(state.join("staging"))?;
        std::fs::create_dir_all(state.join("logs"))?;
        let manifest = Manifest::load(&state.join("manifest.tsv"))?;
        Ok(Daemon { state, translator, manifest: Mutex::new(manifest), install: false })
    }

    /// Put translated apps in place of the originals.
    pub fn installing(mut self, on: bool) -> Daemon {
        self.install = on;
        self
    }

    /// Where one app's original (and the clone being worked on) live.
    fn slot(&self, app: &Path) -> Result<PathBuf> {
        let key = hash::sha256_reader(app.as_os_str().as_encoded_bytes(), &mut |_| {})?;
        Ok(self.state.join("apps").join(&key[..16]))
    }

    fn record(&self, file: &Path, entry: Entry) -> Result<()> {
        let mut m = self.manifest.lock().unwrap();
        m.entries.insert(file.to_path_buf(), entry);
        m.save(&self.state.join("manifest.tsv"))?;
        Ok(())
    }

    /// Copies the file into the cache and names it after what was actually copied, so the
    /// hash and the translator's input can't drift apart if the app changes underneath us.
    fn keep_original(&self, file: &Path) -> Result<(String, PathBuf)> {
        let tmp = self.state.join("originals/incoming");
        copy_no_follow(file, &tmp).with_context(|| format!("copy {}", file.display()))?;
        let sha = file_sha(&tmp)?;
        let dst = self.state.join("originals").join(&sha);
        std::fs::rename(&tmp, &dst)?;
        Ok((sha, dst))
    }

    /// One m27aot run (the interface in docs/design/arm64-app-translation.md). `name` is the file's name
    /// in the app: the input here is named by hash, which would make a poor signing identifier.
    fn translate(&self, input: &Path, output: &Path, name: &str) -> Result<()> {
        let tmp = output.with_extension("part");
        let work = output.with_extension("work");
        let report = self.state.join("logs").join(format!("{}.json", output.file_name().unwrap_or_default().to_string_lossy()));
        let run = || format!("run {}", self.translator.display());
        let ident = Command::new(&self.translator).arg("--dump-ident").arg(input).output().with_context(run)?;
        if ident.status.code() == Some(5) {
            return Err(Unreadable(tail(&ident.stderr)).into());
        }
        let mut cmd = Command::new(&self.translator);
        cmd.arg(input).arg("-o").arg(&tmp).arg("--work").arg(&work).arg("--report").arg(&report);
        // --name: the input is a blob named by hash, so logs and crash lines need the real name (m27aot #217)
        cmd.args(["--backend", "cranelift", "--name", name]);
        // Apple's requirement and the second application identifier are for the system's own programs (root.rs), never for
        // a user's app, whatever the environment this daemon was started in says
        cmd.env_remove("M27AOT_KEEP_REQS");
        // only an unsigned input needs a name; otherwise m27aot keeps its identifier and entitlements
        if ident.stdout.trim_ascii().is_empty() {
            cmd.arg("--ident").arg(name);
        }
        let out = cmd.output().with_context(run);
        let _ = std::fs::remove_dir_all(&work);
        let out = out?;
        if !out.status.success() {
            let _ = std::fs::remove_file(&tmp);
            if out.status.code() == Some(5) {
                return Err(Unreadable(tail(&out.stderr)).into());
            }
            let why = match out.status.code() {
                Some(2) => "input not supported",
                Some(3) => "translation failed",
                Some(4) => "out of memory or disk",
                _ => "translator error",
            };
            anyhow::bail!("{why} ({}): {}", out.status, tail(&out.stderr));
        }
        std::fs::rename(&tmp, output)?;
        Ok(())
    }

    /// Translates whatever in `app` isn't translated yet, and installs the result if asked to.
    /// One failed file doesn't stop the rest, except one with a signature that can't be read: then the app stays as it is.
    pub fn process(&self, app: &Path) -> Result<()> {
        let app = app.canonicalize()?;
        #[cfg(unix)]
        self.rescue(&app)?;
        if scan::scan(&app)?.is_empty() {
            return Ok(());
        }
        let Some(slot) = self.may_install(&app)? else {
            self.translate_items(&app, &app)?;
            return Ok(());
        };
        let name = app.file_name().context("app without a name")?;
        let work = slot.join("work");
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work)?;
        #[cfg(unix)]
        std::fs::set_permissions(&work, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        let result = self.install_app(&app, &slot, &work.join(name));
        // `work` holds the original if the very last step failed. If it still can't be moved, it stays where it is.
        #[cfg(unix)]
        self.rescue(&app)?;
        let _ = std::fs::remove_dir_all(&work);
        result
    }

    /// Between the exchange and the move after it, the only copy of the original lies in `work`, which is emptied before
    /// and after every run. Should that be cut short, the move is made up for here: if the app is the folder in
    /// `exchange`, the exchange took place.
    #[cfg(unix)]
    fn rescue(&self, app: &Path) -> Result<()> {
        let slot = self.slot(app)?;
        let name = app.file_name().context("app without a name")?;
        let (left, kept) = (slot.join("work").join(name), slot.join("original").join(name));
        if left.is_dir() && !kept.exists() && noted(&slot, "exchange", &folder_id(app)?) {
            std::fs::rename(&left, &kept).with_context(|| format!("keep the original of {}", app.display()))?;
        }
        Ok(())
    }

    #[cfg(unix)]
    fn may_install(&self, app: &Path) -> Result<Option<PathBuf>> {
        if !self.install {
            return Ok(None);
        }
        let slot = self.slot(app)?;
        if install::quarantined(app)? {
            eprintln!("{}: downloaded from the internet and not checked yet, left as it is", app.display());
            return Ok(None);
        }
        // the user undid this very version: leave it until an update replaces it
        if let (Ok(undone), Some(main)) = (std::fs::read_to_string(slot.join("undone")), scan::main_executable(app)) {
            if undone == file_sha(&main)? {
                return Ok(None);
            }
        }
        Ok(Some(slot))
    }

    #[cfg(not(unix))]
    fn may_install(&self, _app: &Path) -> Result<Option<PathBuf>> {
        Ok(None)
    }

    #[cfg(not(unix))]
    fn install_app(&self, _app: &Path, _slot: &Path, _clone: &Path) -> Result<()> {
        Ok(())
    }

    #[cfg(unix)]
    fn install_app(&self, app: &Path, slot: &Path, clone: &Path) -> Result<()> {
        let before = install::fingerprint(app)?;
        install::clone_tree(app, clone).with_context(|| format!("clone {}", app.display()))?;
        let items = self.translate_items(app, clone)?;
        if let Some((_, live, _)) = items.iter().find(|(_, _, e)| e.state == State::Refused) {
            eprintln!("{}: not installed, the signature of {} can't be read in full", app.display(), live.display());
            return Ok(());
        }
        let mut ready = vec![];
        for (item, live, entry) in items {
            if entry.state == State::Ready {
                install::replace(&item.path, &entry.output).with_context(|| format!("replace {}", live.display()))?;
                ready.push(item);
            } else if item.phase == Phase::Launch {
                eprintln!("{}: not installed, it needs {} to start", app.display(), live.display());
                return Ok(());
            }
        }
        if ready.is_empty() {
            return Ok(());
        }
        // sealed in the clone, so the app is never in place without its seal
        let clone = &clone.canonicalize()?;
        let changed: Vec<PathBuf> = ready.iter().map(|i| i.path.clone()).collect();
        if let Err(e) = seal::reseal(clone, &changed) {
            // the app still starts, only what checks the seal (login items) does not work
            eprintln!("{}: bundle not resealed: {e}", app.display());
        }
        let main = scan::main_executable(clone).context("no main executable")?;
        let new = (file_sha(&main)?, folder_id(clone)?);
        // Whatever can fail comes before the exchange: after it this folder has the only copy of the original.
        let original = slot.join("original");
        let kept = original.join(app.file_name().context("app without a name")?);
        let old = (file_sha(&scan::main_executable(app).context("no main executable")?)?, folder_id(app)?);
        // files that failed before are translated now: the app is ours already, and its original is the one that is kept
        let ours = kept.is_dir() && noted(slot, "installed", &old.0) && made_from(app, &kept)?;
        if ours {
            note(slot, "installed", &format!("{}\n{}", new.0, old.0))?;
            note(slot, "exchange", &format!("{}\n{}", new.1, old.1))?;
        } else {
            // one that is kept from before belongs to a version that is no longer there
            match std::fs::remove_dir_all(&original) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(e).with_context(|| format!("make room for the original of {}", app.display()));
                }
                _ => {}
            }
            std::fs::create_dir_all(&original)?;
            // the app as it was, with whatever only its owner could read in it
            std::fs::set_permissions(&original, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
            note(slot, "installed", &new.0)?;
            note(slot, "exchange", &new.1)?;
        }
        // the last look before the exchange: an update or a copy still running wins
        anyhow::ensure!(install::fingerprint(app)? == before, "{} changed while it was being translated", app.display());
        install::swap(clone, app).with_context(|| format!("install {}", app.display()))?;
        if !ours {
            // the exchange left the original where the clone was
            std::fs::rename(clone, &kept)?;
        }
        let _ = std::fs::remove_file(slot.join("undone"));
        eprintln!("installed {} ({} files)", app.display(), ready.len());
        Ok(())
    }

    /// Puts the original app back. Refuses if the app has changed since we installed it.
    #[cfg(unix)]
    pub fn undo(&self, app: &Path) -> Result<()> {
        let app = app.canonicalize()?;
        self.rescue(&app)?;
        let slot = self.slot(&app)?;
        let original = slot.join("original").join(app.file_name().context("app without a name")?);
        anyhow::ensure!(original.is_dir(), "no original is kept for {}", app.display());
        let now = file_sha(&scan::main_executable(&app).context("no main executable")?)?;
        let ours = made_from(&app, &original)?;
        // an undo that was cut short after the exchange: what is kept here is the translated app
        if !ours && noted(&slot, "undone", &now) {
            return self.forget(&slot);
        }
        anyhow::ensure!(ours && noted(&slot, "installed", &now), "{} was changed since it was translated, leaving it alone", app.display());
        let main = scan::main_executable(&original).context("no main executable in the original")?;
        // written first: the exchange wakes the watcher
        note(&slot, "undone", &file_sha(&main)?)?;
        install::swap(&original, &app).with_context(|| format!("restore {}", app.display()))?;
        self.forget(&slot)
    }

    /// The end of an undo: the app is the original again.
    #[cfg(unix)]
    fn forget(&self, slot: &Path) -> Result<()> {
        std::fs::remove_dir_all(slot.join("original"))?;
        match std::fs::remove_file(slot.join("installed")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Translates the arm64-only files of `src`, a copy of `app` or `app` itself. The manifest
    /// is keyed by the path in `app`; each result is (file in `src`, file in `app`, outcome).
    fn translate_items(&self, app: &Path, src: &Path) -> Result<Vec<(Item, PathBuf, Entry)>> {
        let items = scan::scan(src)?;
        let src = src.canonicalize()?;
        let translator = file_sha(&self.translator).with_context(|| format!("translator {}", self.translator.display()))?;
        let mut done = vec![];
        let mut queue = vec![];
        for item in items {
            let live = app.join(item.path.strip_prefix(&src)?);
            if !storable(&live) {
                eprintln!("skipped, unusable file name: {live:?}");
                continue;
            }
            #[cfg(unix)]
            let sha = hash::sha256_reader(install::open_read(&item.path)?, &mut |_| {})?;
            #[cfg(not(unix))]
            let sha = file_sha(&item.path)?;
            let old = self.manifest.lock().unwrap().entries.get(&live).cloned();
            // a failure is retried only once the file or the translator changes
            if let Some(e) = old {
                let settled = matches!(e.state, State::Failed | State::Refused) || (e.state == State::Ready && e.output.is_file());
                if e.input == sha && e.translator == translator && settled {
                    done.push((item, live, e));
                    continue;
                }
            }
            let entry = Entry {
                app: app.to_path_buf(),
                input: sha,
                translator: translator.clone(),
                state: State::Queued,
                output: PathBuf::new(),
            };
            self.record(&live, entry.clone())?;
            queue.push((item, live, entry));
        }
        for (item, live, mut entry) in queue {
            let result = self.keep_original(&item.path).and_then(|(sha, original)| {
                entry.input = sha;
                entry.output = self.state.join("staging").join(format!("{}-{}", entry.input, &translator[..12]));
                let name = live.file_name().unwrap_or_default().to_string_lossy();
                self.translate(&original, &entry.output, &name)
            });
            entry.state = match result {
                Ok(()) => State::Ready,
                Err(e) => {
                    eprintln!("{}: {e:#}", live.display());
                    if e.is::<Unreadable>() { State::Refused } else { State::Failed }
                }
            };
            eprintln!("{} {:?} {}", if entry.state == State::Ready { "translated" } else { "failed" }, item.phase, live.display());
            self.record(&live, entry.clone())?;
            done.push((item, live, entry));
        }
        Ok(done)
    }

    /// The answer to `status <main executable>`: `ready <output>`, `working <done> <total>`,
    /// `failed` or `unknown`. Ready means every launch-time file is, not just the executable.
    pub fn status(&self, exe: &Path) -> String {
        let m = self.manifest.lock().unwrap();
        let Some(main) = m.entries.get(exe) else { return "unknown".into() };
        let items = scan::scan(&main.app).unwrap_or_default();
        // one of these, wherever it is in the app, and nothing is installed
        if items.iter().any(|i| m.entries.get(&i.path).is_some_and(|e| e.state == State::Refused)) {
            return "failed".into();
        }
        let launch: std::collections::HashSet<PathBuf> = items.into_iter().filter(|i| i.phase == Phase::Launch).map(|i| i.path).collect();
        let set: Vec<&Entry> =
            m.entries.iter().filter(|(p, e)| e.app == main.app && (*p == exe || launch.contains(*p))).map(|(_, e)| e).collect();
        if set.iter().any(|e| e.state == State::Failed) {
            "failed".into()
        } else if set.iter().all(|e| e.state == State::Ready) {
            format!("ready {}", main.output.display())
        } else {
            format!("working {} {}", set.iter().filter(|e| e.state == State::Ready).count(), set.len())
        }
    }
}
