//! Runs guest/anathema-login-audio.pl against a real process in audiomxd's place, with fakes for what it asks.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::thread::sleep;
use std::time::Duration;

const SCRIPT: &str = include_str!("../../../tools/m27/r273/pipeline/guest/anathema-login-audio.pl");

/// $T/user is the console user's record. The watching scutil says a line whenever that changes, like the real one.
const FAKES: [(&str, &str); 3] = [
    (
        "scutil",
        r#"while read -r a b; do case $a in
show) cat $T/user;;
n.watch) old=$(cat $T/user); while kill -0 $PPID 2>/dev/null; do new=$(cat $T/user); [ "$new" = "$old" ] || echo "  changedKey [0] = State:/Users/ConsoleUser"; old=$new; sleep 0.05; done;;
esac; done"#,
    ),
    // A busy audiomxd has used a second of processor per second, by the clock: a real one gets too little of a full
    // machine for the script to act, and eight of them fill a small one. Linux's ps counts whole seconds only.
    ("ps", r#"if [ $1 = -Axo ]; then echo "    1 root /sbin/launchd"; echo "    1 ada /usr/libexec/audiomxd"; echo "  $(cat $T/pid) _audiomxd /usr/libexec/audiomxd"; elif [ -e $T/busy ]; then perl -MTime::HiRes=time -e 'printf "0:%.2f\n", time'; elif [ -r /proc/$4/stat ]; then awk '{printf "0:%.2f\n", ($14 + $15) / 100}' /proc/$4/stat; else ps "$@"; fi"#),
    ("logger", r#"echo "$*" >> $T/log"#),
];

const NOBODY: &str = "<dictionary> {\n  GID : 0\n  SessionInfo : <array> {\n    0 : <dictionary> {\n      Name : inner\n    }\n  }\n}\n";
const LOGGED_OUT: &str = "<dictionary> {\n  Name : loginwindow\n  UID : 0\n}\n";
const NO_RECORD: &str = "  No such key\n";
const ADA: &str = "<dictionary> {\n  GID : 20\n  Name : ada\n  UID : 501\n}\n";

struct Run {
    dir: PathBuf,
    audiomxd: Child,
    helper: Child,
}

impl Run {
    fn new(script: &str, user: &str, busy: bool) -> Run {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("anx-login-audio-{}-{}", std::process::id(), N.fetch_add(1, Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // perl -T refuses a PATH that others may write to
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        for (name, body) in FAKES {
            let p = dir.join(name);
            fs::write(&p, format!("#!/bin/sh\nPATH=/usr/bin:/bin\n{body}\n")).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let audiomxd = Command::new("sleep").arg("1000").spawn().unwrap();
        if busy {
            fs::write(dir.join("busy"), "").unwrap();
        }
        fs::write(dir.join("pid"), format!("{}\n", audiomxd.id())).unwrap();
        fs::write(dir.join("user"), user).unwrap();
        let path = "$ENV{PATH} = '/usr/bin:/bin:/usr/sbin:/sbin';";
        assert_eq!(script.matches(path).count(), 1);
        // the clock moves on by as many seconds as $T/jump has bytes; a shorter wait after it, to see the end of it
        let mut script = script.replace(path, &format!("$ENV{{PATH}} = '{}';", dir.display()));
        for (from, to) in [("sub now { time }", "sub now { time + (-s \"$ENV{T}/jump\" || 0) }"), ("my $HOLD = 30;", "my $HOLD = 10;")] {
            assert_eq!(script.matches(from).count(), 1);
            script = script.replace(from, to);
        }
        let copy = dir.join("script");
        fs::write(&copy, script).unwrap();
        let helper = Command::new("perl").arg("-T").arg(&copy).env("T", &dir).stdout(Stdio::null()).spawn().unwrap();
        Run { dir, audiomxd, helper }
    }

    fn login(&self, user: &str) {
        // in one step: the helper must not read half a record
        fs::write(self.dir.join("new"), user).unwrap();
        fs::rename(self.dir.join("new"), self.dir.join("user")).unwrap();
    }

    fn stopped(&self) -> bool {
        // Linux without a program for it: on a full machine 60 of those took longer than what they look at lasts
        if let Ok(s) = fs::read_to_string(format!("/proc/{}/stat", self.audiomxd.id())) {
            return s.rsplit(") ").next().unwrap().starts_with('T');
        }
        let o = Command::new("ps").args(["-o", "stat=", "-p", &self.audiomxd.id().to_string()]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim_start().starts_with('T')
    }

    /// how many of 60 looks in about 2 s found it stopped
    fn looks(&self) -> usize {
        (0..60).filter(|_| { sleep(Duration::from_millis(30)); self.stopped() }).count()
    }

    fn wait_stopped(&self) -> bool {
        (0..3000).any(|_| { sleep(Duration::from_millis(10)); self.stopped() })
    }

    fn signal(&self, sig: &str) {
        send(&self.helper, sig);
        give(700);
    }
}

/// Gives the helper `ms` to act, in rounds of what it waits for itself: a shell that sleeps 50 ms and runs a program.
/// That is `ms` on a free machine, and as much more on a full one as the helper needs more there.
fn give(ms: u32) {
    for _ in 0..ms / 50 {
        assert!(Command::new("sh").args(["-c", "sleep 0.05; cat /dev/null"]).status().unwrap().success());
    }
}

fn send(to: &Child, sig: &str) {
    assert!(Command::new("kill").args([sig, &to.id().to_string()]).status().unwrap().success());
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.helper.kill();
        let _ = self.helper.wait();
        let _ = self.audiomxd.kill();
        let _ = self.audiomxd.wait();
        // the guard and the fake scutil end by themselves
        sleep(Duration::from_millis(300));
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Every case; what went wrong in the first one that fails.
fn check(script: &str) -> Result<(), String> {
    for (name, user) in [("no name", NOBODY), ("logged out", LOGGED_OUT), ("no record", NO_RECORD)] {
        let r = Run::new(script, user, true);
        if !r.wait_stopped() || r.looks() < 30 {
            return Err(format!("{name}: a spinning audiomxd is not slowed down"));
        }
        r.login(ADA);
        give(700);
        match r.looks() {
            0 => {}
            n => return Err(format!("{name}: stopped in {n} of 60 looks after the login")),
        }
        r.login(LOGGED_OUT);
        // one stop is not enough: a script that is deaf to the login makes a burst of them on a full machine
        if !r.wait_stopped() || r.looks() < 30 {
            return Err(format!("{name}: not slowed down after the logout"));
        }
    }
    for (name, user, busy) in [("a user is in", ADA, true), ("no answer", "", true), ("audiomxd is quiet", LOGGED_OUT, false)] {
        let r = Run::new(script, user, busy);
        sleep(Duration::from_millis(1500));
        if r.looks() + r.looks() > 0 {
            return Err(format!("{name}: stopped"));
        }
    }
    // the machine slept: let go at once, and slowed down again only later
    let r = Run::new(script, LOGGED_OUT, true);
    if !r.wait_stopped() {
        return Err("wake: never slowed down".into());
    }
    fs::write(r.dir.join("jump"), [0; 100]).unwrap();
    give(500);
    if r.looks() > 0 {
        return Err("wake: not let go".into());
    }
    if !r.wait_stopped() {
        return Err("wake: never slowed down again".into());
    }
    drop(r);
    for sig in ["-TERM", "-KILL"] {
        let r = Run::new(script, LOGGED_OUT, true);
        if !r.wait_stopped() {
            return Err(format!("{sig}: never slowed down"));
        }
        r.signal(sig);
        if r.looks() > 0 {
            return Err(format!("{sig}: audiomxd stays stopped"));
        }
    }
    // left stopped by a helper and a guard that were killed together: the next helper wakes it
    let r = Run::new(script, ADA, true);
    sleep(Duration::from_millis(1000));
    send(&r.helper, "-KILL");
    sleep(Duration::from_millis(500));
    send(&r.audiomxd, "-STOP");
    let mut next = Command::new("perl").arg("-T").arg(r.dir.join("script")).env("T", &r.dir).stdout(Stdio::null()).spawn().unwrap();
    give(1500);
    let n = r.looks();
    let _ = next.kill();
    let _ = next.wait();
    if n > 0 {
        return Err("a stopped audiomxd is not woken by the next helper".into());
    }
    Ok(())
}

#[test]
fn slows_a_spinning_audiomxd_down_only_while_nobody_is_logged_in() {
    check(SCRIPT).unwrap();
}

/// The cases above notice the mistakes that matter.
#[test]
fn a_broken_script_is_noticed() {
    let broken = [
        ("sleeps unnoticed", "$t - $seen > 5", "0", "wake: not let go"),
        ("does nothing", "kill 'STOP', $p or last;", "last;", "no name: a spinning"),
        ("deaf to the login", "return 0 if $n <= 0;", "return 0;", "no name"),
        ("any answer is nobody", "return 0 if $r !~", "return 1 if $r !~", "no answer"),
        ("quiet ones too", "$after - $before < 0.3", "$after - $before < 0", "audiomxd is quiet"),
        ("no guard", "my $p = audiomxd();\n\twhile (sysread", "exit 0; my $p;\n\twhile (sysread", "no name"),
        ("a new helper forgets", "if (my $p = audiomxd()) { kill 'CONT', $p }", "", "next helper"),
        ("the guard forgets", "kill 'CONT', $p if $p;", "", "-KILL"),
    ];
    let runs: Vec<_> = broken
        .into_iter()
        .map(|(name, from, to, want)| {
            assert_eq!(SCRIPT.matches(from).count(), 1, "{name}");
            let script = SCRIPT.replace(from, to);
            std::thread::spawn(move || {
                let e = check(&script).expect_err(name);
                assert!(e.contains(want), "{name}: {e}");
            })
        })
        .collect();
    for r in runs {
        r.join().unwrap();
    }
}
