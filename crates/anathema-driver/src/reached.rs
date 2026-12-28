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
/// must not count as one: WindowServer that hangs as soon as the desktop is drawn answers nobody.
pub fn sight(console: u32, windows: Option<&str>) -> Sight {
    match windows {
        Some(_) => trial::sight(console, windows),
        None => Sight::Unknown,
    }
}

#[derive(Debug, Default)]
pub struct Watch {
    now: Option<(Sight, Duration)>,
    window_seen: bool,
    picture_seen: bool,
}

impl Watch {
    /// What is seen `at` this time since the service began. True: the start is good.
    pub fn look(&mut self, sight: Sight, at: Duration) -> bool {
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
            Sight::Desktop if self.window_seen => stood >= LOGGED_IN,
            Sight::Desktop | Sight::LoginWindow | Sight::NoScreen => stood >= STANDS,
            Sight::Unknown => stood >= UNSURE,
            Sight::Nothing => false,
        }
    }

    /// The PC goes to sleep, and its battery may run out there. Before a login nobody can tell a sleep out of the menu
    /// from a key pressed at a black screen, so only one that no hand on the keyboard asked for is a good end.
    pub fn sleeps(&self, lid_closed: bool, idle: Option<Duration>) -> bool {
        self.picture_seen && (lid_closed || idle.is_some_and(|i| i >= IDLE))
    }

    /// macOS is shut down in order. The power button can't be the cause: our ACPI driver never hands it to macOS.
    pub fn ends(&self, at: Duration) -> bool {
        self.picture_seen || at < TOO_LATE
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
                if w.look(*sight, s(t)) {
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
        assert_eq!((sight(501, Some("window")), sight(0, Some("window")), sight(501, Some("nothing"))), (Desktop, LoginWindow, Unknown));
        assert_eq!((sight(501, None), sight(0, None)), (Unknown, Unknown));
        assert_eq!(good_at(&[(20, Nothing), (60, LoginWindow), (600, sight(501, None))]), None);
        // a slow look between good ones only delays it
        assert_eq!(good_at(&[(60, LoginWindow), (65, sight(501, None)), (600, Desktop)]), Some(75));
    }

    #[test]
    fn sleep_and_shutdown_before_a_login() {
        let mut w = Watch::default();
        w.look(Nothing, s(0));
        w.look(Unknown, s(20));
        // nothing drawn yet: a restart of the first minute belongs to an update or an installation
        assert!(w.ends(s(30)) && !w.ends(s(130)));
        assert!(!w.sleeps(true, Some(s(900))));
        w.look(LoginWindow, s(140));
        assert!(w.ends(s(150)) && w.sleeps(true, Some(s(1))) && w.sleeps(false, Some(s(90))));
        // a key at a black screen
        assert!(!w.sleeps(false, Some(s(2))) && !w.sleeps(false, Some(s(59))) && !w.sleeps(false, None));
    }
}
