//! anathema-nogpu slows drawing down (CA_DISABLE_ASYNC) only where Metal says there is no device: not on a machine with
//! one, also when the last boot had none, and not when the check itself fails.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

const BOOTFIX: &str = include_str!("../../../tools/m27/r273/pipeline/guest/anathema-bootfix.sh");
const NOGPU: &str = include_str!("../../../tools/m27/r273/pipeline/guest/anathema-nogpu.sh");

struct Mac(PathBuf);

impl Mac {
    fn new(name: &str) -> Mac {
        let dir = std::env::temp_dir().join(format!("anx-nogpu-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("System/Library/LaunchAgents")).unwrap();
        let d = dir.display().to_string();
        let moved = |sh: &str| {
            let sh = sh
                .replace("PATH=/usr/bin:/bin:/usr/sbin:/sbin", &format!("PATH={d}:/usr/bin:/bin"))
                .replace("> /dev/console", &format!(">> {d}/log"))
                .replace("/var/run/anathema", &format!("{d}/anathema"))
                .replace("=/System/", &format!("={d}/System/"));
            ["anathema-datavol", "anathema-metalcheck", "anathema-nogpu"]
                .iter()
                .fold(sh, |s, t| s.replace(&format!("/usr/local/sbin/{t}"), &format!("{d}/{t}")))
        };
        let m = Mac(dir);
        for (tool, body) in [
            ("launchctl", "#!/bin/sh\n".into()),
            ("defaults", "#!/bin/sh\nexit 1\n".into()),
            ("pmset", "#!/bin/sh\n".into()),
            ("diskutil", "#!/bin/sh\n".into()),
            ("anathema-datavol", "#!/bin/sh\n".into()),
            ("anathema-nogpu", moved(NOGPU)),
            ("bootfix", moved(BOOTFIX)),
        ] {
            m.tool(tool, body);
        }
        m
    }

    fn tool(&self, name: &str, body: String) {
        fs::write(self.0.join(name), body).unwrap();
        fs::set_permissions(self.0.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// One boot where the Metal check ends with `check`: is Metal asked, and with which names is launchd left?
    fn boot(&self, check: &str) -> (bool, Vec<String>) {
        let _ = fs::remove_file(self.0.join("anathema-bootfix.done")); // /var/run is empty after a boot
        self.bootfix(check)
    }

    fn bootfix(&self, check: &str) -> (bool, Vec<String>) {
        let asked = self.0.join("asked");
        let _ = fs::remove_file(&asked);
        self.tool("anathema-metalcheck", format!("#!/bin/sh\necho > {}\n{check}\n", asked.display()));
        assert!(Command::new("/bin/sh").arg(self.0.join("bootfix")).status().unwrap().success());
        (asked.exists(), self.names())
    }

    /// The names launchd would join with "=" and a socket's path.
    fn names(&self) -> Vec<String> {
        let agents = self.0.join("System/Library/LaunchAgents");
        let found: Vec<_> = fs::read_dir(&agents).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        if found.is_empty() {
            return vec![];
        }
        assert_eq!(found, ["com.anathema.nogpu.plist"]);
        let file = agents.join(&found[0]);
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o644);
        let job = plist::Value::from_file(&file).unwrap();
        let job = job.as_dictionary().unwrap();
        // it must never start by itself
        assert!(["RunAtLoad", "KeepAlive", "StartInterval", "WatchPaths"].iter().all(|k| !job.contains_key(k)));
        let mut names: Vec<_> = job["Sockets"].as_dictionary().unwrap().values()
            .map(|s| s.as_dictionary().unwrap()["SecureSocketWithKey"].as_string().unwrap().to_string())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What a program sees of `var` once launchd has joined the names with their paths, read as QuartzCore does (atoi).
fn number(names: &[String], var: &str) -> i32 {
    names.iter().map(|n| format!("{n}=/var/run/com.apple.launchd.x/s"))
        .find_map(|e| e.split_once('=').filter(|(k, _)| *k == var).map(|(_, v)| v.to_string()))
        .map_or(0, |v| v.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0))
}

#[test]
fn without_a_metal_device_every_login_gets_it() {
    let m = Mac::new("none");
    let (asked, names) = m.boot("exit 1");
    assert!(asked);
    // for apps, and for the XPC services apps start
    assert_eq!((number(&names, "CA_DISABLE_ASYNC"), number(&names, "__XPC_CA_DISABLE_ASYNC"), names.len()), (1, 1, 2));
    // loginwindow's preferences changed: bootfix runs again, Metal is not asked again
    assert_eq!(m.bootfix("exit 0"), (false, names));
}

#[test]
fn a_machine_with_metal_is_left_alone() {
    assert_eq!(Mac::new("metal").boot("exit 0"), (true, vec![]));
}

#[test]
fn a_graphics_card_added_later_ends_it() {
    let m = Mac::new("added");
    assert_eq!(m.boot("exit 1").1.len(), 2);
    assert_eq!(m.boot("exit 0"), (true, vec![]));
    // and it is gone while Metal is still being asked: a login may be faster
    assert_eq!(m.boot("exit 1").1.len(), 2);
    let seen = m.0.join("seen");
    m.boot(&format!("ls {}/System/Library/LaunchAgents > {}; exit 0", m.0.display(), seen.display()));
    assert_eq!(fs::read_to_string(seen).unwrap(), "");
}

#[test]
fn a_check_that_fails_changes_nothing() {
    // could not ask; not there; not allowed to run; a crash
    let m = Mac::new("fails");
    for check in ["exit 2", "exit 127", "exit 126", "kill -SEGV $$"] {
        assert_eq!(m.boot("exit 1").1.len(), 2);
        assert_eq!(m.boot(check), (true, vec![]), "{check}");
    }
}
