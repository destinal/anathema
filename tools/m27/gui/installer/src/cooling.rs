//! Keeping the PC cool while it works flat out for half an hour.
//!
//! A PC that gets too hot switches itself off: the kernel does it in good order at the firmware's critical
//! temperature, the processor does it the hard way a little above its own limit. In the middle of writing macOS to
//! the drive either one leaves the drive unusable. So the installer reads the temperatures itself and slows its own
//! work down well before those points: first by letting the processor run slower, and close to the limit by pausing
//! the work until it has cooled.

use serde::Serialize;

/// One temperature, with the point at which the hardware or the kernel would act, when that is known.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Reading {
    pub name: String,
    pub celsius: f32,
    pub limit: Option<f32>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Sensors {
    pub temps: Vec<Reading>,
    /// name, revolutions a minute
    pub fans: Vec<(String, u32)>,
    /// the processors' present clock, averaged
    pub mhz: Option<u32>,
    /// how often the processor has slowed itself down for heat since it was switched on
    pub throttle_events: u64,
    pub load: f32,
}

impl Sensors {
    /// The reading closest to its limit, and how many degrees it has left.
    pub fn tightest(&self) -> Option<(f32, &Reading)> {
        self.temps.iter().filter_map(|r| r.limit.map(|l| (l - r.celsius, r))).min_by(|a, b| a.0.total_cmp(&b.0))
    }
    /// One line for the log.
    pub fn line(&self) -> String {
        let mut parts: Vec<String> = vec![];
        match self.tightest() {
            Some((room, r)) => parts.push(format!("{:.0} °C on {} (limit {:.0}, {:.0} to go)", r.celsius, r.name, r.limit.unwrap_or(0.0), room)),
            None => match self.temps.iter().max_by(|a, b| a.celsius.total_cmp(&b.celsius)) {
                Some(r) => parts.push(format!("{:.0} °C on {} (no limit known)", r.celsius, r.name)),
                None => parts.push("no temperature sensor".to_string()),
            },
        }
        if let Some((n, rpm)) = self.fans.iter().max_by_key(|f| f.1) {
            parts.push(format!("{n} {rpm} rpm"));
        }
        if let Some(m) = self.mhz {
            parts.push(format!("{:.1} GHz", m as f32 / 1000.0));
        }
        if self.throttle_events > 0 {
            parts.push(format!("{} thermal throttles by the processor", self.throttle_events));
        }
        parts.push(format!("load {:.1}", self.load));
        parts.join("; ")
    }
}

/// Degrees left at which the work is slowed, speeded up again, paused and resumed.
pub const SLOW_BELOW: f32 = 12.0;
pub const FAST_ABOVE: f32 = 22.0;
pub const PAUSE_BELOW: f32 = 5.0;
pub const RESUME_ABOVE: f32 = 15.0;
/// The processor is never held under this share of its speed: below it, pausing cools better than crawling.
pub const SLOWEST: u8 = 40;

/// What the installer is doing about the heat. Shown to the user in plain words when it is anything.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Cooling {
    /// percent of the processor's full speed it may use
    pub speed: u8,
    pub paused: bool,
    #[serde(skip)]
    changed: f64,
    #[serde(skip)]
    paused_at: f64,
}

impl Default for Cooling {
    fn default() -> Self {
        Cooling { speed: 100, paused: false, changed: f64::MIN, paused_at: 0.0 }
    }
}

/// A pause never lasts for ever: after this long, a PC that is no longer at its limit (but has not cooled all the way
/// either: a hot room, a tired fan) carries on at its slowest.
pub const LONGEST_PAUSE: f64 = 180.0;

impl Cooling {
    pub fn active(&self) -> bool {
        self.paused || self.speed < 100
    }
    /// A new look at the degrees left (`None`: no sensor says). Returns whether anything changed.
    pub fn step(&mut self, room: Option<f32>, now: f64) -> bool {
        let before = (self.speed, self.paused);
        match room {
            None => {
                // nothing to go by: full speed, as a PC without sensors always ran
                self.speed = 100;
                self.paused = false;
            }
            Some(room) => {
                if room < PAUSE_BELOW {
                    if !self.paused {
                        self.paused_at = now;
                    }
                    self.paused = true;
                } else if self.paused && (room >= RESUME_ABOVE || now - self.paused_at >= LONGEST_PAUSE) {
                    self.paused = false;
                }
                // one step every four seconds: heat follows the clock with a delay, and a hasty hand overshoots
                if now - self.changed >= 4.0 {
                    // a PC that had to be paused starts again slower, whatever it reads while it rests
                    if (room < SLOW_BELOW || self.paused) && self.speed > SLOWEST {
                        self.speed = self.speed.saturating_sub(10).max(SLOWEST);
                        self.changed = now;
                    } else if room > FAST_ABOVE && self.speed < 100 && !self.paused {
                        self.speed = (self.speed + 5).min(100);
                        self.changed = now;
                    }
                }
            }
        }
        before != (self.speed, self.paused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(c: f32) -> Sensors {
        Sensors { temps: vec![Reading { name: "Package".into(), celsius: c, limit: Some(100.0) }, Reading { name: "board".into(), celsius: 30.0, limit: None }], ..Default::default() }
    }

    #[test]
    fn a_cool_pc_runs_at_full_speed() {
        let mut c = Cooling::default();
        for t in 0..100 {
            assert!(!c.step(at(70.0).tightest().map(|x| x.0), t as f64 * 2.0));
        }
        assert_eq!((c.speed, c.paused), (100, false));
        // and so does one that has no sensor at all
        assert!(!c.step(Sensors::default().tightest().map(|x| x.0), 300.0));
        assert!(!c.active());
    }

    #[test]
    fn a_hot_pc_is_slowed_step_by_step_and_let_go_again() {
        let mut c = Cooling::default();
        let mut now = 0.0;
        // 92 degrees of 100: eight to go
        for _ in 0..10 {
            c.step(at(92.0).tightest().map(|x| x.0), now);
            now += 2.0;
        }
        assert!(c.speed <= 60 && c.speed >= SLOWEST && !c.paused, "{c:?}");
        // it never goes under the floor
        for _ in 0..40 {
            c.step(at(92.0).tightest().map(|x| x.0), now);
            now += 2.0;
        }
        assert_eq!(c.speed, SLOWEST);
        // in between it holds
        let held = c.speed;
        for _ in 0..10 {
            c.step(at(83.0).tightest().map(|x| x.0), now);
            now += 2.0;
        }
        assert_eq!(c.speed, held);
        // cooled down: back up, slower than it came down
        for _ in 0..60 {
            c.step(at(70.0).tightest().map(|x| x.0), now);
            now += 2.0;
        }
        assert_eq!((c.speed, c.paused), (100, false));
    }

    #[test]
    fn close_to_the_limit_the_work_pauses_until_it_has_cooled() {
        let mut c = Cooling::default();
        assert!(c.step(at(97.0).tightest().map(|x| x.0), 0.0));
        assert!(c.paused);
        // a few degrees cooler is not enough to start again
        c.step(at(90.0).tightest().map(|x| x.0), 2.0);
        assert!(c.paused);
        c.step(at(84.0).tightest().map(|x| x.0), 4.0);
        assert!(!c.paused);
        assert!(c.speed < 100, "it starts again slower than it stopped: {c:?}");
    }

    #[test]
    fn a_pause_ends_even_if_the_pc_never_cools_all_the_way() {
        let mut c = Cooling::default();
        c.step(Some(3.0), 0.0);
        assert!(c.paused);
        // stuck between the two marks: out of danger, not cool
        let mut now = 2.0;
        while now < LONGEST_PAUSE {
            c.step(Some(9.0), now);
            assert!(c.paused, "at {now}");
            now += 2.0;
        }
        c.step(Some(9.0), LONGEST_PAUSE + 2.0);
        assert!(!c.paused);
        assert_eq!(c.speed, SLOWEST, "it carries on at its slowest");
        // but never while it is still at the limit
        let mut d = Cooling::default();
        d.step(Some(3.0), 0.0);
        d.step(Some(3.0), LONGEST_PAUSE + 10.0);
        assert!(d.paused);
    }

    #[test]
    fn the_reading_nearest_its_own_limit_counts() {
        let s = Sensors { temps: vec![Reading { name: "cpu".into(), celsius: 80.0, limit: Some(100.0) }, Reading { name: "zone".into(), celsius: 70.0, limit: Some(75.0) }, Reading { name: "hot but unlimited".into(), celsius: 99.0, limit: None }], ..Default::default() };
        let (room, r) = s.tightest().unwrap();
        assert_eq!((room, r.name.as_str()), (5.0, "zone"));
        assert!(s.line().contains("70 °C on zone"));
    }
}
