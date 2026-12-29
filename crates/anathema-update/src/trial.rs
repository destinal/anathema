//! When a start on new system files counts as good: when somebody got in, at the screen or over ssh. The processes of the
//! login window say little: with a service missing they run for ever and draw nothing, and the screen keeps the text of
//! the start. That nobody came says nothing about the update.

use std::time::Duration;

const LOOK_EVERY: Duration = Duration::from_secs(5);
const DESKTOP_STAYS: u32 = 60 / 5;
const WINDOW_STAYS: u32 = 120 / 5;
/// WindowServer and loginwindow run all that time and there is no window
const STUCK: u32 = 300 / 5;
/// they don't even stay
const GIVE_UP: u32 = 900 / 5;
/// Whoever stands before a dead keyboard has switched the PC off long before that.
const NOBODY_HERE: u32 = 1800 / 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sight {
    /// nobody is logged in and no program shows a window, on a screen that is there
    Nothing,
    /// the same on a PC without a screen (macOS then makes one up and draws the login window there)
    NoScreen,
    LoginWindow,
    Desktop,
    /// what there is could not be found out
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// the processes that show the login window, None while one is missing
    pub session: Option<String>,
    pub sight: Sight,
    /// somebody is logged in over ssh at this moment
    pub ssh: bool,
    /// for how long no key was pressed and no mouse moved
    pub idle: Option<Duration>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Trial {
    Passed,
    /// nobody can log in: worth a restart, which the loader counts
    Stuck,
    /// a request came in between
    Asked,
}

/// Waits as long as it takes for a login while there is a window: whoever can't log in turns the PC off and on again, and
/// the loader goes back after three such starts. `nobody` is called once when the PC has stood ready for half an hour and
/// nobody has touched it: that start is not one of the three.
pub fn watch(look: &dyn Fn() -> Seen, asked: &dyn Fn() -> bool, nobody: &dyn Fn(), nap: &dyn Fn(Duration)) -> Trial {
    let (mut last, mut same, mut without, mut since, mut ready) = ((None, Sight::Nothing), 0, 0, 0, 0);
    // the processes that have shown a window: it may go again when nobody touches the PC
    let mut shown = None;
    let (mut over_ssh, mut idle, mut touched) = (false, None, false);
    loop {
        if asked() {
            return Trial::Asked;
        }
        let seen = look();
        let now = (seen.session, seen.sight);
        same = if now.0.is_some() && now == last { same + 1 } else { 0 };
        if matches!(now.1, Sight::LoginWindow | Sight::Desktop) && now.0 != shown {
            (shown, since) = (now.0.clone(), 0);
        }
        let theirs = now.0.is_some() && now.0 == shown;
        since = if theirs { since + 1 } else { 0 };
        over_ssh |= seen.ssh;
        // it only grows until a key is pressed
        touched |= matches!((idle, seen.idle), (Some(before), Some(now)) if now < before);
        idle = seen.idle.or(idle);
        if now.1 == Sight::Desktop {
            if same >= DESKTOP_STAYS {
                return Trial::Passed;
            }
        } else if since > WINDOW_STAYS || matches!(now.1, Sight::Unknown | Sight::NoScreen) && same >= WINDOW_STAYS {
            // over ssh they got in; that says nothing about a screen that shows no login window
            if over_ssh {
                return Trial::Passed;
            }
            without = 0;
            ready += 1;
            if ready == NOBODY_HERE && !touched && idle.is_some() {
                nobody();
            }
        } else {
            without += 1;
            if now.1 == Sight::Nothing && !theirs && same >= STUCK && !seen.ssh {
                return Trial::Stuck;
            }
        }
        // never under somebody who is logged in
        if without >= GIVE_UP && now.1 != Sight::Desktop && !seen.ssh {
            return Trial::Stuck;
        }
        last = now;
        nap(LOOK_EVERY);
    }
}

/// The process ids of WindowServer and loginwindow, out of `ps -axo pid=,comm=`.
pub fn login_window(ps: &str) -> Option<String> {
    let of = |name: &str| ps.lines().find(|l| l.ends_with(name)).and_then(|l| l.split_whitespace().next());
    Some(format!("{} {}", of("/WindowServer")?, of("/loginwindow")?))
}

/// Is a person logged in over ssh, by `ps -axo uid=,command=`? sshd names the process that serves them after the login, and
/// only then gives it to them: "sshd-session: ada@ttys000", or "ada@notty" for a single command.
pub fn over_ssh(ps: &str) -> bool {
    ps.lines().filter_map(|l| l.trim().split_once(' ')).any(|(uid, command)| {
        let who = command.trim().strip_prefix("sshd-session: ").and_then(|w| w.split_whitespace().next());
        uid.parse::<u32>().is_ok_and(|u| u >= 501) && who.is_some_and(|w| w.contains('@'))
    })
}

/// `console`: the user id that owns the console, `windows`: what `windows` of mac.rs printed, None when it could not tell.
pub fn sight(console: u32, windows: Option<&str>) -> Sight {
    match (console >= 501, windows.map(str::trim)) {
        (true, Some("window") | None) => Sight::Desktop,
        (false, Some("window")) => Sight::LoginWindow,
        // logged in and nothing drawn: no reason to restart under them, and none to call it good
        (true, _) => Sight::Unknown,
        (false, Some("nothing")) => Sight::Nothing,
        (false, Some("no screen")) => Sight::NoScreen,
        (false, _) => Sight::Unknown,
    }
}

/// A window somebody can use: big, on the screen, and not one of WindowServer's own (the empty background, the pointer).
/// (process id, width, height) of each; WindowServer owns some at any time.
pub fn usable(windows: &[(i64, f64, f64)], window_server: i64) -> bool {
    windows.iter().any(|(pid, w, h)| *pid != window_server && *w >= 600.0 && *h >= 400.0)
}

/// Is the desktop picture there, a window below the Finder's icons? While the screen is still black after a login, the Dock
/// and the Finder already have windows as big as the screen, with nothing in them (seen in 27.3, for up to 100 s).
/// Each window as for `usable`, and its layer.
pub fn desktop_picture(windows: &[((i64, f64, f64), i64)], window_server: i64) -> bool {
    const ICONS: i64 = -2147483603;
    windows.iter().any(|(w, layer)| *layer < ICONS && usable(&[*w], window_server))
}

/// The output of a command that may hang when WindowServer does.
pub fn output_within(command: &mut std::process::Command, limit: Duration) -> Option<String> {
    use std::process::Stdio;
    let mut c = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let end = std::time::Instant::now() + limit;
    loop {
        match c.try_wait() {
            // a few words: they fit into the pipe
            Ok(Some(s)) if s.success() => {
                let mut out = String::new();
                std::io::Read::read_to_string(&mut c.stdout.take()?, &mut out).ok()?;
                return Some(out);
            }
            Ok(None) if std::time::Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = c.kill();
                let _ = c.wait();
                return None;
            }
        }
    }
}
