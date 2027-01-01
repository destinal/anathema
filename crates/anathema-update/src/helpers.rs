//! Installations up to 0.1.3 have the programs launchd runs as root in /usr/local/sbin, which Homebrew hands to the
//! user: whoever runs as that user could replace one and be root at the next start. They move to /Library/Anathema,
//! which only root can write. What is written there is this helper's own copy, never the file that was lying in
//! /usr/local. Only an app update brings a new helper to an installed system; system updates touch the ESP alone.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const OLD: &str = "/usr/local/sbin/anathema-";
const NEW: &str = "/Library/Anathema/anathema-";

macro_rules! guest {
    ($f:literal) => {
        include_bytes!(concat!("../../../tools/m27/r273/pipeline/guest/", $f))
    };
}
const HELPERS: [(&str, &[u8]); 4] = [
    ("bootfix", guest!("anathema-bootfix.sh")),
    ("datavol", guest!("anathema-datavol.sh")),
    ("btstub", guest!("anathema-btstub")),
    ("sustub", guest!("anathema-sustub")),
];
/// Every file that names one of them by path, and the launchd job that file defines.
const NAMING: [(&str, Option<&str>); 5] = [
    ("usr/libexec/init_featureflags", None),
    ("Library/LaunchDaemons/com.anathema.bootfix.plist", Some("com.anathema.bootfix")),
    ("System/Library/LaunchDaemons/com.anathema.bootfix.plist", Some("com.anathema.bootfix")),
    ("System/Library/LaunchDaemons/com.anathema.btstub.plist", Some("com.anathema.btstub")),
    ("System/Library/LaunchDaemons/com.anathema.sustub.plist", Some("com.anathema.sustub")),
];

/// What 0.2.0's new jobs run: the notice for Apple's command line tools and the silent sound output. Their jobs come with
/// the system update, which reaches no program here; without it nothing starts these. And the program that mounts the
/// stand-in Data volume: up to 0.1.5 it did so in a way that left Finder without a Trash. It takes effect at the next start.
const HAL: &str = "Library/Audio/Plug-Ins/HAL/AnathemaNoSound.driver/Contents";
pub fn put_programs(root: &Path) -> io::Result<()> {
    use anathema_rootapply::{CLTNOTE, NOSOUND, NOSOUNDD, NOSOUND_INFO};
    let info = NOSOUND_INFO.replace("\r\n", "\n");
    for (f, data, mode) in [
        ("Library/Anathema/anathema-datavol".to_string(), HELPERS[1].1, 0o755),
        ("Library/Anathema/anathema-cltnote".to_string(), CLTNOTE, 0o755),
        ("Library/Anathema/anathema-nosoundd".to_string(), NOSOUNDD, 0o755),
        (format!("{HAL}/Info.plist"), info.as_bytes(), 0o644),
        (format!("{HAL}/MacOS/AnathemaNoSound"), NOSOUND, 0o755),
    ] {
        let to = root.join(f);
        if fs::symlink_metadata(&to).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o7777 == mode) && fs::read(&to).is_ok_and(|d| d == data) {
            continue;
        }
        // the folders this makes are root's own, whatever this process was started with
        for d in to.parent().unwrap().ancestors().take_while(|d| !d.exists()).collect::<Vec<_>>().into_iter().rev() {
            fs::create_dir(d)?;
            fs::set_permissions(d, fs::Permissions::from_mode(0o755))?;
        }
        put(&to, data, mode)?;
    }
    Ok(())
}

/// A new file beside `to`, then a rename: a start never finds half a file or none.
fn put(to: &Path, data: &[u8], mode: u32) -> io::Result<()> {
    let tmp = to.with_extension("anathema-new");
    fs::write(&tmp, data)?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
    fs::File::open(&tmp)?.sync_all()?;
    fs::rename(&tmp, to)
}

/// Whether launchd still has a job loaded that runs a program from the old place. `print` is `launchctl print` of one
/// job, empty for a job that isn't loaded; when it can't be asked, the answer is yes.
pub fn old_path_loaded(print: impl Fn(&str) -> io::Result<String>) -> bool {
    NAMING.iter().filter_map(|(_, label)| *label).any(|label| print(label).map_or(true, |t| t.contains(OLD)))
}

/// launchd reads the changed jobs at the next start, and until then starts them from the old place again (bootfix every
/// five minutes, the stubs when they are next asked for). So the old files stay while `old_loaded` and go at a later run.
/// Nothing is removed unless everything before it worked, so a failure leaves the system as it was able to start.
pub fn move_root_helpers(root: &Path, old_loaded: bool) -> io::Result<()> {
    // the installer stick's job, left on installed systems: it runs a script from /usr/local/m27 at every start
    if root.join("usr/local/m27/installer-mode").symlink_metadata().is_err() {
        let job = root.join("Library/LaunchDaemons/m27.installer.plist");
        if job.symlink_metadata().is_ok() {
            fs::remove_file(job)?;
            for f in ["m27-installer-agent.sh", "install-to-disk.sh"] {
                let _ = fs::remove_file(root.join("usr/local/m27").join(f));
            }
            let _ = fs::remove_dir(root.join("usr/local/m27"));
        }
    }

    let old = |n: &str| root.join(format!("{}{n}", &OLD[1..]));
    if !HELPERS.iter().any(|(n, _)| old(n).symlink_metadata().is_ok()) {
        return Ok(());
    }
    let dir = root.join("Library/Anathema");
    fs::create_dir_all(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))?;
    for (n, data) in HELPERS {
        put(&root.join(format!("{}{n}", &NEW[1..])), data, 0o755)?;
    }
    for (f, _) in NAMING {
        let p = root.join(f);
        let text = match fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !text.contains(OLD) {
            continue;
        }
        let mode = fs::metadata(&p)?.permissions().mode() & 0o7777;
        put(&p, text.replace(OLD, NEW).as_bytes(), mode)?;
    }
    if old_loaded {
        return Ok(());
    }
    for (n, _) in HELPERS {
        match fs::remove_file(old(n)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_in(root: &Path, rel: &str, data: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }

    #[test]
    fn the_new_jobs_programs_are_there_before_their_jobs() {
        let t = tempfile::tempdir().unwrap();
        for _ in 0..2 {
            put_programs(t.path()).unwrap();
            for job in [anathema_rootapply::CLTNOTE_PLIST, include_str!("../../../tools/m27/r273/pipeline/guest/com.anathema.nosound.plist")] {
                let program = job.split("<string>").find_map(|s| s.strip_prefix('/')).unwrap().split('<').next().unwrap();
                assert_eq!(fs::metadata(t.path().join(program)).unwrap().permissions().mode() & 0o7777, 0o755, "{program}");
            }
            let hal = t.path().join(HAL);
            assert_eq!(fs::metadata(&hal).unwrap().permissions().mode() & 0o7777, 0o755);
            assert_eq!(fs::read(hal.join("MacOS/AnathemaNoSound")).unwrap(), anathema_rootapply::NOSOUND);
            // the program of 0.1.5 is replaced
            let datavol = t.path().join("Library/Anathema/anathema-datavol");
            assert_eq!(fs::read(&datavol).unwrap(), guest!("anathema-datavol.sh"));
            fs::write(&datavol, "0.1.5").unwrap();
            // a damaged one is written again
            fs::write(hal.join("Info.plist"), "x").unwrap();
        }
    }

    #[test]
    fn moves_an_installation_out_of_usr_local() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        for (n, _) in HELPERS {
            put_in(r, &format!("usr/local/sbin/anathema-{n}"), "somebody else's");
        }
        for (f, _) in NAMING {
            put_in(r, f, "<string>/usr/local/sbin/anathema-datavol</string>");
        }
        put_in(r, "Library/LaunchDaemons/m27.installer.plist", "job");
        put_in(r, "usr/local/m27/m27-installer-agent.sh", "agent");
        // the start that moves them: launchd loaded the old paths before this helper ran
        let loaded = |l: &str| Ok(format!("program = /usr/local/sbin/anathema-{l}"));
        assert!(old_path_loaded(loaded));
        move_root_helpers(r, old_path_loaded(loaded)).unwrap();
        for (n, _) in HELPERS {
            assert!(r.join(format!("usr/local/sbin/anathema-{n}")).exists(), "{n}: a loaded job can still start it");
        }
        // the next start: jobs from the new place, one not loaded
        let next = |l: &str| Ok(if l.ends_with("sustub") { String::new() } else { "program = /Library/Anathema/x".into() });
        assert!(!old_path_loaded(next));
        assert!(old_path_loaded(|_| Err(io::Error::other("no launchctl"))));
        move_root_helpers(r, old_path_loaded(next)).unwrap();
        for (n, data) in HELPERS {
            assert_eq!(fs::read(r.join(format!("Library/Anathema/anathema-{n}"))).unwrap(), data);
            assert!(!r.join(format!("usr/local/sbin/anathema-{n}")).exists());
        }
        for (f, _) in NAMING {
            assert_eq!(fs::read_to_string(r.join(f)).unwrap(), "<string>/Library/Anathema/anathema-datavol</string>");
        }
        assert!(!r.join("usr/local/m27").exists() && !r.join("Library/LaunchDaemons/m27.installer.plist").exists());
        move_root_helpers(r, false).unwrap();
    }
}
