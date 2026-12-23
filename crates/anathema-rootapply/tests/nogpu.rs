//! anathema-nogpu slows drawing down (CA_DISABLE_ASYNC) only where Metal says there is no device: not on a machine with
//! one, not when the check itself fails. Metal is asked once per boot; every login goes by that answer.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

const BOOTFIX: &str = include_str!("../../../tools/m27/r273/pipeline/guest/anathema-bootfix.sh");
const NOGPU: &str = include_str!("../../../tools/m27/r273/pipeline/guest/anathema-nogpu.sh");
/// for launchd's own jobs and apps, and for the XPC services apps start
const SET: &str = "setenv CA_DISABLE_ASYNC 1\nsetenv __XPC_CA_DISABLE_ASYNC 1\n";

struct Mac(PathBuf);

impl Mac {
    /// A machine where the Metal check ends with `check`.
    fn new(name: &str, check: &str) -> Mac {
        let dir = std::env::temp_dir().join(format!("anx-nogpu-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let d = dir.display().to_string();
        let moved = |sh: &str| {
            let sh = sh
                .replace("PATH=/usr/bin:/bin:/usr/sbin:/sbin", &format!("PATH={d}:/usr/bin:/bin"))
                .replace("> /dev/console", &format!(">> {d}/log"))
                .replace("/var/run/", &format!("{d}/"))
                .replace("L=/System/", &format!("L={d}/System/"));
            ["anathema-datavol", "anathema-metalcheck", "anathema-nogpu"]
                .iter()
                .fold(sh, |s, t| s.replace(&format!("/usr/local/sbin/{t}"), &format!("{d}/{t}")))
        };
        for (tool, body) in [
            ("anathema-metalcheck", format!("#!/bin/sh\necho asked >> {d}/asked\n{check}\n")),
            ("launchctl", format!("#!/bin/sh\n[ \"$1\" != setenv ] || echo \"$*\" >> {d}/calls\n")),
            ("id", format!("#!/bin/sh\ncat {d}/uid\n")),
            ("defaults", "#!/bin/sh\nexit 1\n".into()),
            ("pmset", "#!/bin/sh\n".into()),
            ("diskutil", "#!/bin/sh\n".into()),
            ("anathema-datavol", "#!/bin/sh\n".into()),
            ("anathema-nogpu", moved(NOGPU)),
            ("bootfix", moved(BOOTFIX)),
        ] {
            fs::write(dir.join(tool), body).unwrap();
            fs::set_permissions(dir.join(tool), fs::Permissions::from_mode(0o755)).unwrap();
        }
        Mac(dir)
    }

    /// Runs one of the scripts as `uid`; what launchctl set, and whether Metal was asked.
    fn run(&self, script: &str, uid: u32) -> (String, bool) {
        fs::write(self.0.join("uid"), uid.to_string()).unwrap();
        fs::write(self.0.join("calls"), "").unwrap();
        fs::write(self.0.join("asked"), "").unwrap();
        assert!(Command::new("/bin/sh").arg(self.0.join(script)).status().unwrap().success());
        let get = |f: &str| fs::read_to_string(self.0.join(f)).unwrap();
        (get("calls"), !get("asked").is_empty())
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn without_a_metal_device_boot_and_every_login_set_it() {
    let m = Mac::new("none", "exit 1");
    assert_eq!(m.run("bootfix", 0), (SET.into(), true));
    // loginwindow's preferences changed: bootfix runs again
    assert_eq!(m.run("bootfix", 0), ("".into(), false));
    assert_eq!(m.run("anathema-nogpu", 501), (SET.into(), false));
    assert_eq!(m.run("anathema-nogpu", 502), (SET.into(), false));
}

#[test]
fn a_machine_with_metal_is_left_alone() {
    let m = Mac::new("metal", "exit 0");
    assert_eq!(m.run("bootfix", 0), ("".into(), true));
    assert_eq!(m.run("anathema-nogpu", 501), ("".into(), false));
}

#[test]
fn a_check_that_fails_changes_nothing() {
    // could not ask; not there; not allowed to run; a crash
    for (name, check) in [("unasked", "exit 2"), ("missing", "exit 127"), ("refused", "exit 126"), ("crash", "kill -SEGV $$")] {
        let m = Mac::new(name, check);
        assert_eq!(m.run("bootfix", 0).0, "", "{name}");
        assert_eq!(m.run("anathema-nogpu", 501), ("".into(), true), "{name}");
    }
}

#[test]
fn after_a_check_that_failed_at_boot_the_login_asks_again() {
    // seen with Venus on the host's lavapipe: too slow during the boot, no device at the login
    let m = Mac::new("slow", "[ \"$(id -u)\" = 0 ] && exit 2; exit 1");
    assert_eq!(m.run("bootfix", 0), ("".into(), true));
    assert_eq!(m.run("anathema-nogpu", 501), (SET.into(), true));
}

#[test]
fn a_login_before_the_boot_step_asks_itself() {
    let m = Mac::new("early", "exit 1");
    assert_eq!(m.run("anathema-nogpu", 501), (SET.into(), true));
    // only root's answer is kept: the status file in /var/run is root's
    assert_eq!(m.run("bootfix", 0), (SET.into(), true));
}
