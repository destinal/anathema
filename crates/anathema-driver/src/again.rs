//! Drivers of ours that were left out after failed starts: what the list says about them, and the one more start on
//! trial a person asks for. The record and the way back are those of the first trial (anathema-update).
use super::*;
use anathema_update::updater::arm_retry;

/// Which of the left-out drivers have something to drive on this PC, for the list everybody reads.
const LEFT_OUT: &str = "left-out.json";
const PENDING: &str = "anathema/update-pending";

impl<W: World> Engine<W> {
    /// Unpacks the parts whole, so only when the set of left-out drivers or the parts changed.
    pub(super) fn list_left_out(&self) {
        let Ok(ids) = self.left_out() else { return };
        if ids.is_empty() {
            return;
        }
        let of = format!("{} {}", self.parts_mark().map(|m| String::from_utf8_lossy(&m).into_owned()).unwrap_or_default(), ids.join(","));
        if self.left_out_file()["of"] == of.as_str() {
            return;
        }
        let p = Parts { dir: self.work_dir("left-out"), installed: Vec::new() };
        let _ = fs::remove_dir_all(&p.dir);
        if private(&p.dir).is_err() || parts::unpack(&self.dir.join("parts"), &p.dir).is_err() {
            return;
        }
        // all drivers on trial go out together, with or without their hardware here
        let here: Vec<Value> = Self::ours(&p.dir).iter()
            .filter(|(k, path)| ids.contains(&k.id) && self.world.device(path, &[]).fits != "no")
            .map(|(k, _)| json!({"id": k.id, "name": k.name}))
            .collect();
        let _ = write_atomic(&self.dir.join(LEFT_OUT), json!({"of": of, "drivers": here}).to_string().as_bytes(), 0o600);
    }

    fn left_out_file(&self) -> Value {
        fs::read(self.dir.join(LEFT_OUT)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub(super) fn left_out_here(&self, left_out: &[String]) -> Vec<Value> {
        let all = self.left_out_file()["drivers"].as_array().cloned().unwrap_or_default();
        all.into_iter().filter(|d| left_out.iter().any(|l| d["id"] == l.as_str())).collect()
    }

    /// A start on trial of left-out drivers is set up and waits for the restart.
    pub(super) fn retry_waits(&self) -> bool {
        let Some(text) = self.boot().read(PENDING).ok().flatten() else { return false };
        let text = String::from_utf8_lossy(&text);
        let session = format!("session={}", self.world.session());
        text.lines().any(|l| l == session) && text.lines().any(|l| l.starts_with("new-drivers="))
    }

    /// Also ends that drivers stay out after failed starts (panicloop.rs): one of them may be what is tried, and the start on
    /// trial would leave it out. From then on failed starts are counted from none.
    pub fn retry(&self, peer: &Peer, proof: &Proof, tell: &mut dyn FnMut(&str)) -> Answer {
        self.admin(peer)?;
        self.new_start()?;
        let _work = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = self.load();
        // theirs is a start on trial too, on a collection that would change under it
        if s.drivers.iter().any(|d| [store::WAITING, store::ON_TRIAL].contains(&d.state.as_str())) {
            return bad("trial-running");
        }
        drop(self.quiet()?);
        self.list_left_out();
        let here = self.left_out_here(&self.left_out().or_else(bad)?);
        if here.is_empty() {
            return bad("nothing-left-out");
        }
        let names = here.iter().filter_map(|d| d["name"].as_str()).collect::<Vec<_>>().join(",");
        tell("building");
        let installed = self.installed()?;
        let base = sha256(&installed);
        let xkc = self.whole_collection(&installed)?;
        // twice: the collection that goes in, and the one kept to go back to
        self.boot().room_for((xkc.len() + installed.len()) as u64).map_err(boot_fault)?;
        tell("password");
        self.world.password(peer, proof, &format!("Anathema wants to try {names} again for one start.")).map_err(|c| Bad(c, json!({})))?;
        tell("writing");
        let _changes = self.changing();
        let _held = self.quiet()?;
        if sha256(&self.installed()?) != base {
            return bad("update-waiting");
        }
        let boot = self.boot();
        let before = boot.starts().map_err(no_esp)?;
        boot.use_all().map_err(no_esp)?;
        if let Err(e) = self.change(|b| arm_retry(b.0, &self.world.session(), &names, &xkc)) {
            // nothing is tried, so nothing changes. If this fails too, the drivers are in use again, which was asked for
            if let Some(r) = before {
                let _ = boot.put_starts(&r);
            }
            return Err(Bad("no-boot-partition", json!({"detail": e})));
        }
        if let Some(l) = s.left_out.as_mut().filter(|l| l.why != "was") {
            (l.back, l.new) = (true, false);
        }
        self.save(&s)?;
        self.answer(&s)
    }

    /// The collection as it was before anything was left out, checked against what the parts say they make.
    fn whole_collection(&self, installed: &[u8]) -> Result<Vec<u8>, Bad> {
        let p = Parts { dir: self.work_dir("again"), installed: Vec::new() };
        let _ = fs::remove_dir_all(&p.dir);
        private(&p.dir).map_err(internal)?;
        let other = |e: String| Bad("parts-other", json!({"detail": e}));
        let record = parts::unpack(&self.dir.join("parts"), &p.dir).map_err(|e| other(format!("{e:#}")))?;
        let linked = parts::config(&p.dir).and_then(|c| anathema_kc::link(&c)).map_err(|e| other(format!("{e:#}")))?;
        let xkc = Self::collection(linked, installed)?;
        if parts::bare(&xkc).map_err(internal)? != record.collection {
            return bad("parts-other");
        }
        Ok(xkc)
    }
}
