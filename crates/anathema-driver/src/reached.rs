//! When a start of macOS counts as good for the loader (crates/anathema-xboot, panicloop.rs): somebody could use it. What
//! nobody closed is taken for a bad one, and the next start leaves the added drivers out. A screen that is black while
//! macOS believes it draws can't be seen from here: whoever sits before it switches the PC off, long before `STANDS`.

use anathema_update::trial::{self, Sight};
use std::time::Duration;

/// After a login at the login window: somebody saw it.
const LOGGED_IN: Duration = Duration::from_secs(10);
/// A picture that nobody has answered: the login window, a desktop that came by itself, a PC without a screen.
const STANDS: Duration = Duration::from_secs(5 * 60);
/// The same when what is on the screen could not be found out.
const UNSURE: Duration = Duration::from_secs(15 * 60);
/// Nothing drawn for so long after the service began: a restart asked for now, over ssh say, is because of that.
const TOO_LATE: Duration = Duration::from_secs(120);
/// No key and no mouse for so long: the sleep that comes now was not asked for by anybody.
const IDLE: Duration = Duration::from_secs(60);

/// The updater takes a look without an answer after a login for a desktop, so as not to restart under somebody. Here it
/// must not count as one: WindowServer that hangs as soon as the desktop is drawn answers nobody. Nor do windows without the
/// desktop picture: the screen is black behind them.
pub fn sight(console: u32, windows: Option<&str>) -> Sight {
    match windows.map(str::trim) {
        Some("picture") => trial::sight(console, Some("window")),
        Some("window" | "nothing") if console >= 501 => Sight::Nothing,
        Some(_) => trial::sight(console, windows),
        None => Sight::Unknown,
    }
}

#[derive(Debug, Default)]
pub struct Watch {
    now: Option<(Sight, Duration)>,
    /// WindowServer's process, and how often another one had taken its place.
    server: Option<u32>,
    falls: u32,
    window_seen: bool,
    picture_seen: bool,
}

impl Watch {
    /// What is seen `at` this time since the service began, and the process id of WindowServer. True: the start is good.
    pub fn look(&mut self, sight: Sight, server: Option<u32>, at: Duration) -> bool {
        // a graphics driver that makes WindowServer crash again and again: launchd has the next one up between two looks,
        // and all of them saw a login window
        if server.is_some() && server != self.server {
            if self.server.is_some() {
                self.falls += 1;
                self.now = None;
            }
            self.server = server;
        }
        let since = match self.now {
            Some((s, since)) if s == sight => since,
            _ => at,
        };
        self.now = Some((sight, since));
        self.window_seen |= sight == Sight::LoginWindow;
        self.picture_seen |= matches!(sight, Sight::LoginWindow | Sight::Desktop | Sight::NoScreen);
        let stood = at.saturating_sub(since);
        match sight {
            // without the window before it the desktop came by itself (automatic login)
            // (and not after a fall: a login that is thrown out again says nothing)
            Sight::Desktop if self.window_seen && self.falls == 0 => stood >= LOGGED_IN,
            Sight::Desktop | Sight::LoginWindow | Sight::NoScreen => stood >= STANDS,
            // the looks worked before, so it is WindowServer that doesn't answer any more
            Sight::Unknown => !self.window_seen && stood >= UNSURE,
            Sight::Nothing => false,
        }
    }

    /// The PC goes to sleep, and its battery may run out there. Before a login nobody can tell a sleep out of the menu
    /// from a key pressed at a black screen, so only one that no hand on the keyboard asked for is a good end.
    pub fn sleeps(&self, lid_closed: bool, idle: Option<Duration>) -> bool {
        let black = matches!(self.now, Some((Sight::Nothing, _)));
        self.picture_seen && !black && !self.keeps_falling() && (lid_closed || idle.is_some_and(|i| i >= IDLE))
    }

    /// macOS is shut down in order. The power button can't be the cause: our ACPI driver never hands it to macOS.
    pub fn ends(&self, at: Duration) -> bool {
        (self.picture_seen && !self.keeps_falling()) || at < TOO_LATE
    }

    /// Once may be a mishap in a start that is fine. The clock starts anew with each, so a server that stands closes the
    /// start and nobody asks here any more.
    fn keeps_falling(&self) -> bool {
        self.falls >= 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Sight::*;

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// Looks every 5 s at what `sights` (until when, what) shows. The time at which the start is good.
    fn good_at(sights: &[(u64, Sight)]) -> Option<u64> {
        let mut w = Watch::default();
        let mut t = 0;
        for (until, sight) in sights {
            while t < *until {
                if w.look(*sight, Some(150), s(t)) {
                    return Some(t);
                }
                t += 5;
            }
        }
        None
    }

    #[test]
    fn a_login_closes_it_and_a_black_screen_never_does() {
        assert_eq!(good_at(&[(20, Nothing), (60, LoginWindow), (600, Desktop)]), Some(70));
        assert_eq!(good_at(&[(3600, Nothing)]), None);
        assert_eq!(good_at(&[(20, Nothing), (3600, LoginWindow)]), Some(320));
        // automatic login: nobody has shown yet that they see it
        assert_eq!(good_at(&[(20, Nothing), (3600, Desktop)]), Some(320));
        assert_eq!(good_at(&[(20, Nothing), (3600, NoScreen)]), Some(320));
        assert_eq!(good_at(&[(3600, Unknown)]), Some(900));
        // WindowServer that falls over and over
        let falls: Vec<(u64, Sight)> = (1..60).map(|n| (n * 60, if n % 2 == 0 { Nothing } else { LoginWindow })).collect();
        assert_eq!(good_at(&falls), None);
    }

    #[test]
    fn a_window_server_that_hangs_after_the_login_is_no_desktop() {
        assert_eq!((sight(501, Some("picture\n")), sight(0, Some("window\n")), sight(0, Some("picture"))), (Desktop, LoginWindow, LoginWindow));
        assert_eq!((sight(501, None), sight(0, None)), (Unknown, Unknown));
        assert_eq!(good_at(&[(20, Nothing), (60, LoginWindow), (7200, sight(501, None))]), None);
        // a slow look between good ones only delays it
        assert_eq!(good_at(&[(60, LoginWindow), (65, sight(501, None)), (600, Desktop)]), Some(75));
    }

    /// What WindowServer listed in a VM (s565-wins2) at 65 s, black, and at 105 s, drawn.
    #[test]
    fn windows_on_a_black_screen_are_no_desktop() {
        let full = |pid, layer| ((pid, 1280.0, 800.0), layer);
        let black = [full(1312, 20), full(1316, -2147483603), full(189, -2147483626)];
        let drawn = [black[0], black[1], full(1309, -2147483624), black[2]];
        assert!(!trial::desktop_picture(&black, 189) && trial::desktop_picture(&drawn, 189));
        let dark = sight(501, Some("window\n"));
        assert_eq!((dark, sight(501, Some("nothing"))), (Nothing, Nothing));
        assert_eq!(good_at(&[(20, Nothing), (60, LoginWindow), (7200, dark)]), None);
        assert_eq!(good_at(&[(60, LoginWindow), (165, dark), (600, Desktop)]), Some(175));
        // the lid closed on it, or macOS shut down in order while the desktop was still on its way
        let mut w = Watch::default();
        w.look(LoginWindow, Some(189), s(20));
        w.look(dark, Some(189), s(60));
        assert!(!w.sleeps(true, None) && w.ends(s(200)));
    }

    #[test]
    fn a_window_server_that_crashes_between_two_looks_never_makes_a_good_start() {
        // a new one every 10 s, and every look finds a picture
        for sight in [LoginWindow, Desktop, NoScreen, Unknown] {
            let mut w = Watch::default();
            assert!(!(0..1440).any(|n| w.look(sight, Some(200 + n / 2), s(n as u64 * 5))), "{sight:?}");
            assert!(!w.ends(s(7200)) && !w.sleeps(true, None));
        }
        // somebody logs in in between, the first session falls at once and the later ones stand for 20 s
        let mut w = Watch::default();
        assert!(!(0..1440u32).any(|n| w.look(if n % 8 < 4 { LoginWindow } else { Desktop }, Some(200 + (n + 2) / 8), s(n as u64 * 5))));
    }

    #[test]
    fn one_fall_only_costs_time() {
        let mut w = Watch::default();
        assert!(!w.look(LoginWindow, Some(150), s(20)) && !w.look(Nothing, None, s(25)) && !w.look(LoginWindow, Some(300), s(30)));
        assert!(w.ends(s(200)) && w.sleeps(true, None));
        assert!(!w.look(Desktop, Some(300), s(60)) && !w.look(Desktop, Some(300), s(359)) && w.look(Desktop, Some(300), s(360)));
    }

    #[test]
    fn sleep_and_shutdown_before_a_login() {
        let mut w = Watch::default();
        w.look(Nothing, None, s(0));
        w.look(Unknown, Some(150), s(20));
        // nothing drawn yet: a restart of the first minute belongs to an update or an installation
        assert!(w.ends(s(30)) && !w.ends(s(130)));
        assert!(!w.sleeps(true, Some(s(900))));
        w.look(LoginWindow, Some(150), s(140));
        assert!(w.ends(s(150)) && w.sleeps(true, Some(s(1))) && w.sleeps(false, Some(s(90))));
        // a key at a black screen
        assert!(!w.sleeps(false, Some(s(2))) && !w.sleeps(false, Some(s(59))) && !w.sleeps(false, None));
    }
}
