//! Keyboard Setup Assistant on systems installed up to 0.1.x. The installer had put the app aside, because loginwindow
//! opened it for nearly every PC keyboard; so Change Keyboard Type in System Settings found nothing. The helper tells
//! loginwindow not to open it (KSA_SWITCH) and then puts it back. The types people have chosen are in another file
//! (com.apple.keyboardtype) that nothing here touches.

use anathema_rootapply::{KSA, KSA_OFF, KSA_SWITCH};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

const LOGINWINDOW: &str = "/Library/Preferences/com.apple.loginwindow";

/// True when the app went back to its place, so once in the life of a system: whoever takes the switch out later keeps it
/// that way. `switch` comes first and has to succeed, or the app would open by itself at the next login.
pub fn bring_back(root: &Path, switch: &dyn Fn() -> io::Result<()>) -> io::Result<bool> {
    let at = |p: &str| root.join(p.trim_start_matches('/'));
    let (off, on) = (at(KSA_OFF), at(KSA));
    if !off.symlink_metadata().is_ok_and(|m| m.is_dir()) || on.symlink_metadata().is_ok() {
        return Ok(false);
    }
    switch()?;
    fs::rename(&off, &on)?;
    Ok(true)
}

/// Through `defaults`, not into the file: loginwindow runs already, and macOS keeps such files in memory. An answer that is
/// there stays, whatever it says.
pub fn switch_off() -> io::Result<()> {
    let defaults = |args: &[&str]| Command::new("/usr/bin/defaults").args(args).output();
    if !defaults(&["read", LOGINWINDOW, KSA_SWITCH])?.status.success() {
        let o = defaults(&["write", LOGINWINDOW, KSA_SWITCH, "-bool", "true"])?;
        if !o.status.success() {
            return Err(io::Error::other(format!("{KSA_SWITCH}: {}", String::from_utf8_lossy(&o.stderr).trim())));
        }
    }
    // as on a Mac; the installer of old versions left 600, and after a login loginwindow may read it as the person
    fs::set_permissions(format!("{LOGINWINDOW}.plist"), fs::Permissions::from_mode(0o644))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn system(places: &[&str]) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        for p in places {
            let d = t.path().join(&p[1..]).join("Contents");
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("Info.plist"), *p).unwrap();
        }
        t
    }

    #[test]
    fn the_app_comes_back_once_and_after_the_switch() {
        let t = system(&[KSA_OFF]);
        let at = |p: &str| t.path().join(&p[1..]);
        let asked = Cell::new(0);
        let switch = || {
            assert!(!at(KSA).exists(), "the app was there before loginwindow was told");
            asked.set(asked.get() + 1);
            Ok(())
        };
        assert!(bring_back(t.path(), &switch).unwrap());
        assert_eq!(fs::read_to_string(at(KSA).join("Contents/Info.plist")).unwrap(), KSA_OFF);
        assert!(!at(KSA_OFF).exists());
        assert!(!bring_back(t.path(), &switch).unwrap());
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn without_the_switch_it_stays_aside() {
        let t = system(&[KSA_OFF]);
        assert!(bring_back(t.path(), &|| Err(io::Error::other("no"))).is_err());
        assert!(t.path().join(&KSA_OFF[1..]).exists() && !t.path().join(&KSA[1..]).exists());
    }

    #[test]
    fn a_system_that_has_it_is_left_alone() {
        for places in [&[KSA][..], &[KSA, KSA_OFF], &[]] {
            let t = system(places);
            assert!(!bring_back(t.path(), &|| panic!("nothing to switch")).unwrap());
            for p in places {
                assert_eq!(fs::read_to_string(t.path().join(&p[1..]).join("Contents/Info.plist")).unwrap(), *p);
            }
        }
    }
}
