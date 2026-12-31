//! What the driver manager remembers between starts, and what it finds out about the start it runs in.

use anathema_xboot::added::{Kind, Record, MOST_TRIES};
use serde::{Deserialize, Serialize};

pub const WAITING: &str = "waiting-for-restart";
pub const ON_TRIAL: &str = "on-trial";
pub const TRIAL_OVER: &str = "trial-over";
pub const TRIAL_FAILED: &str = "trial-failed";
pub const KEPT: &str = "kept";
/// Was kept, but this Anathema brings the same driver as new or newer. Its files stay, "keep" brings it back.
pub const SET_ASIDE: &str = "set-aside";
pub const OFF_UPDATE: &str = "off-after-update";
pub const OFF_BAD: &str = "off-bad-starts";
pub const REMOVING: &str = "removing";

/// What a signed release calls a driver, for people. Only listed.rs makes one, out of a manifest it has checked.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Listing {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
// a field of another version is no reason to forget somebody's drivers
#[serde(default)]
pub struct Driver {
    pub id: String,
    pub name: String,
    pub version: String,
    pub file: String,
    pub sha256: String,
    /// in a signed list of ours (listed.rs)
    pub anathema: bool,
    /// what that list calls it; `name` and `version` above are what the file says
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listed: Option<Listing>,
    pub signer: Option<String>,
    pub copyright: Option<String>,
    /// ids of the drivers of the system it takes the place of
    pub replaces: Vec<String>,
    /// Only on the drive: a set aside driver is written as kept with this, so the driver manager of an Anathema that
    /// somebody rolls back to, which doesn't know it, takes the driver into its collection again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub aside: bool,
    /// ids of the drivers for the same device, ours and those kept already: they stay, and get the device if this one doesn't take it
    pub instead_of: Vec<String>,
    pub state: String,
    pub reason: Option<String>,
    pub since: String,
    pub running: bool,
    /// sha256 of the collection that still had it when "remove" began. Is it the one of the boot partition, "remove" got no further.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed_from: Option<String>,
}

impl Driver {
    /// The name people read, everywhere.
    pub fn shown_name(&self) -> &str {
        self.listed.as_ref().map_or(&self.name, |l| &l.name)
    }

    pub fn shown_version(&self) -> &str {
        self.listed.as_ref().map_or(&self.version, |l| &l.version)
    }

    /// Whether `name` means this one: what people read, or what the file says.
    fn called(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name) || self.shown_name().eq_ignore_ascii_case(name)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
// a field of another version is no reason to forget somebody's drivers
#[serde(default)]
pub struct Notice {
    pub n: u64,
    pub code: String,
    pub id: String,
    pub name: String,
    /// names of the others the same happened to at this start
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<String>,
    pub since: String,
}

/// What the loader left out of this start.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LeftOut {
    /// "once": the last start never got to a desktop, the next one uses all again. "stay": it was the second one, so they
    /// are out until somebody turns them on. "panics": it stopped several times while it was starting. "was": this start has
    /// all, the last one was a "once" that ended before the service could tell anybody. "twice": only those in `off` are out.
    pub why: String,
    /// what they are for, in words for people
    pub drivers: Vec<String>,
    /// those that macOS panicked with in two starts in a row: out until somebody turns them on, whatever `why` says
    #[serde(default)]
    pub off: Vec<String>,
    /// names of the added drivers this start is without as well
    pub added: Vec<String>,
    /// nobody was told before
    pub new: bool,
    /// somebody turned them on since: the next start uses them
    pub back: bool,
    /// the start before this one was a good one after all, and this is why the loader could not be told (engine.rs, `untold`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub untold: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
// a field of another version is no reason to forget somebody's drivers
#[serde(default)]
pub struct Store {
    /// kern.bootsessionuuid of the last start this was brought up to date in
    pub session: String,
    pub drivers: Vec<Driver>,
    pub notice: Option<Notice>,
    pub notices: u64,
    /// the start the notice is from
    pub notice_session: String,
    /// sha256 of the collection of the trial and of the one with the kept drivers
    pub trial: Option<String>,
    pub kept: Option<String>,
    /// this start got to macOS, and the boot partition knows
    pub good: bool,
    /// starts in a row, with kept drivers, that ended suddenly
    pub sudden: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_out: Option<LeftOut>,
}

/// Starts with kept drivers that may end suddenly, one after the other. A driver can bring the PC down minutes after the
/// login: the loader counts such a start as a good one.
pub const MOST_SUDDEN: u32 = 3;

/// Why the loader left drivers out, which, and which of them stay out after two panics (LeftOut).
pub type Out = (&'static str, Vec<String>, Vec<String>);

/// What this start shows.
pub struct Start<'a> {
    pub session: &'a str,
    pub now: &'a str,
    /// the start before was ended in order, or lasted long
    pub ended_well: bool,
    pub with: Option<(Kind, &'a str)>,
    /// the two records of the boot partition, None: off, gone or unreadable
    pub trial: Option<Record>,
    pub kept: Option<Record>,
    /// sha256 of xkc.bin
    pub base: &'a str,
    /// why the loader left drivers out (LeftOut), and which
    pub left_out: Option<Out>,
}

/// What has to be done on the boot partition after a new start.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Todo {
    pub trial_off: bool,
    pub kept_off: bool,
    pub join_again: bool,
}

impl Store {
    /// One notice about all of `about`: only the newest one is shown.
    pub fn say(&mut self, code: &str, about: &[Driver], now: &str) {
        let Some((d, more)) = about.split_first() else { return };
        self.notices += 1;
        let more = more.iter().map(|d| d.shown_name().into()).collect();
        self.notice = Some(Notice { n: self.notices, code: code.into(), id: d.id.clone(), name: d.shown_name().into(), more, since: now.into() });
        self.notice_session = self.session.clone();
    }

    /// `gone` left the list, or is being tried again: the notice no longer names it.
    pub fn unsay(&mut self, gone: &Driver) {
        let name = gone.shown_name();
        let Some(n) = &mut self.notice else { return };
        n.more.retain(|m| m != name);
        if n.id != gone.id {
            return;
        }
        if n.more.is_empty() {
            self.notice = None;
            return;
        }
        n.name = n.more.remove(0);
        n.id = self.drivers.iter().find(|d| d.shown_name() == n.name).map_or_else(String::new, |d| d.id.clone());
    }

    pub fn find(&self, name: &str, states: &[&str]) -> Option<usize> {
        let is = |d: &Driver| d.id.eq_ignore_ascii_case(name) || d.called(name.strip_suffix(".kext").unwrap_or(name));
        states.iter().find_map(|s| self.drivers.iter().position(|d| d.state == *s && is(d)))
    }

    /// The ids `name` could mean. An id means only itself.
    pub fn named(&self, name: &str) -> Vec<String> {
        if self.drivers.iter().any(|d| d.id.eq_ignore_ascii_case(name)) {
            return vec![name.into()];
        }
        let name = name.strip_suffix(".kext").unwrap_or(name);
        let mut ids: Vec<String> = self.drivers.iter().filter(|d| d.called(name)).map(|d| d.id.clone()).collect();
        ids.sort();
        ids.dedup();
        ids
    }

    pub fn folders(&self) -> Vec<String> {
        self.drivers.iter().map(|d| d.sha256.clone()).collect()
    }

    /// Brings the memory up to date with a start it hasn't seen yet. Whatever was cut short is decided by the boot
    /// partition: its records are what the PC goes by.
    pub fn new_start(&mut self, s: &Start) -> Todo {
        let mut todo = Todo::default();
        let had_kept = self.drivers.iter().any(|d| d.state == KEPT && d.running);
        self.sudden = if s.ended_well || !had_kept { 0 } else { self.sudden + 1 };
        self.session = s.session.into();
        let with = |kind: Kind, sum: &Option<String>| matches!((&s.with, sum), (Some((k, short)), Some(sum)) if *k == kind && sum.starts_with(short) && short.len() == 16);
        let (trial_runs, mut kept_runs) = (with(Kind::Trial, &self.trial), with(Kind::Kept, &self.kept));
        let mut news: Vec<(&str, Driver)> = Vec::new();

        // "keep" had written its record but not its answer
        if self.trial.is_some() && s.kept.as_ref().map(|r| &r.sha256) == self.trial.as_ref() {
            self.keep(s.now);
            kept_runs = with(Kind::Kept, &self.kept);
        }
        // the same for "remove": the record still names the collection with it
        let now_has = s.kept.as_ref().map(|r| &r.sha256);
        self.drivers.retain_mut(|d| {
            d.running = false;
            let from = d.removed_from.take();
            if d.state == REMOVING && kept_runs && from.is_some() && from.as_ref() == now_has {
                d.state = KEPT.into();
            }
            d.state != REMOVING
        });
        let ours = s.trial.as_ref().filter(|r| Some(&r.sha256) == self.trial.as_ref());
        self.drivers.retain_mut(|d| {
            let to = match d.state.as_str() {
                WAITING => match ours {
                    // "try" never got as far as its record
                    None => return false,
                    Some(_) if trial_runs => ON_TRIAL,
                    Some(r) if r.tries > 0 => TRIAL_FAILED,
                    Some(r) if r.base != s.base => {
                        d.reason = Some("parts-other".into());
                        OFF_UPDATE
                    }
                    // started by something that knows no trials: it still waits
                    Some(_) => return true,
                },
                ON_TRIAL if trial_runs => return true,
                ON_TRIAL if !s.ended_well => TRIAL_FAILED,
                ON_TRIAL => TRIAL_OVER,
                _ => return true,
            };
            d.state = to.into();
            d.since = s.now.into();
            if to != ON_TRIAL {
                news.push((to, d.clone()));
            }
            true
        });
        let waits = self.drivers.iter().any(|d| d.state == WAITING);
        todo.trial_off = s.trial.is_some() && !waits && !trial_runs;
        if !waits && !trial_runs {
            self.trial = None;
        }
        self.good = false;

        if self.sudden >= MOST_SUDDEN {
            news.extend(self.kept_become(OFF_BAD, Some("ended-suddenly"), s.now));
            self.sudden = 0;
        }
        let has_kept = self.drivers.iter().any(|d| d.state == KEPT);
        if has_kept && !kept_runs && !trial_runs {
            match &s.kept {
                Some(r) if r.base == s.base && r.tries >= MOST_TRIES => {
                    news.extend(self.kept_become(OFF_BAD, None, s.now));
                    todo.kept_off = true;
                }
                // still right, only not used by this start
                Some(r) if r.base == s.base && (r.tries == 0 || matches!(s.left_out, Some(("once", ..)))) => {}
                _ => todo.join_again = true,
            }
        } else if !has_kept && s.kept.is_some() {
            todo.kept_off = true;
        }
        // a new version of a kept driver takes its place while it is on trial
        let tried = self.drivers.iter().find(|d| d.state == ON_TRIAL).map(|d| d.id.clone());
        for d in self.drivers.iter_mut() {
            // the loader took them for this start before anybody could say no
            let just_off = d.state == OFF_BAD && d.reason.as_deref() == Some("ended-suddenly") && d.since == s.now;
            d.running = d.state == ON_TRIAL || ((d.state == KEPT || just_off) && (kept_runs || trial_runs) && Some(&d.id) != tried.as_ref());
        }
        if todo.kept_off {
            self.kept = None;
        }
        let last = self.left_out.take();
        // said before, and nothing has changed since
        let known = |why: &str, off: &[String]| last.as_ref().is_some_and(|l| !l.back && match why {
            "stay" => l.why == why,
            "twice" => l.off == off,
            _ => false,
        });
        let told = last.as_ref().is_some_and(|l| l.why == "once");
        self.left_out = s.left_out.clone().filter(|(why, ..)| *why != "was" || !told).map(|(why, drivers, off)| LeftOut {
            why: why.into(),
            new: !known(why, &off),
            drivers,
            off,
            added: self.drivers.iter().filter(|d| why == "once" && d.state == KEPT && !d.running).map(|d| d.shown_name().into()).collect(),
            back: false,
            untold: None,
        });
        for same in news.chunk_by(|a, b| a.0 == b.0) {
            let about: Vec<Driver> = same.iter().map(|(_, d)| d.clone()).collect();
            self.say(same[0].0, &about, s.now);
        }
        todo
    }

    pub fn from_disk(bytes: &[u8]) -> Option<Store> {
        let mut s: Store = serde_json::from_slice(bytes).ok()?;
        for d in s.drivers.iter_mut() {
            if std::mem::take(&mut d.aside) && d.state == KEPT {
                d.state = SET_ASIDE.into();
            }
        }
        Some(s)
    }

    pub fn to_disk(&self) -> serde_json::Result<Vec<u8>> {
        let mut s = self.clone();
        for d in s.drivers.iter_mut().filter(|d| d.state == SET_ASIDE) {
            d.state = KEPT.into();
            d.aside = true;
        }
        serde_json::to_vec_pretty(&s)
    }

    /// All kept drivers are out.
    pub fn kept_become(&mut self, state: &'static str, reason: Option<&str>, now: &str) -> Vec<(&'static str, Driver)> {
        let kept = self.drivers.iter_mut().filter(|d| d.state == KEPT);
        kept.map(|d| {
            d.state = state.into();
            d.reason = reason.map(Into::into);
            d.since = now.into();
            d.running = false;
            (state, d.clone())
        })
        .collect()
    }

    /// The driver on trial (or waiting for it) is a kept one, instead of an older one of the same name.
    pub fn keep(&mut self, now: &str) {
        let Some(i) = self.drivers.iter().position(|d| d.state == ON_TRIAL || d.state == WAITING) else { return };
        let mut d = self.drivers.remove(i);
        self.drivers.retain(|o| o.id != d.id);
        d.state = KEPT.into();
        d.reason = None;
        d.since = now.into();
        d.running = true;
        self.drivers.push(d);
        self.kept = self.trial.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_another_version_keeps_the_drivers() {
        let s: Store = serde_json::from_str(r#"{"list_number":7,"drivers":[{"id":"a","state":"kept","reason":"withdrawn","new":1}]}"#).unwrap();
        assert_eq!((s.drivers[0].id.as_str(), s.drivers[0].reason.as_deref(), s.drivers[0].anathema), ("a", Some("withdrawn"), false));
    }
}
