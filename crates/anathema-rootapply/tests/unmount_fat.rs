//! The program launchd runs before it stops anything: FAT and exFAT volumes are unmounted, nothing else, never by force.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

const SCRIPT: &str = include_str!("../../../tools/m27/r273/pipeline/guest/anathema-unmount-fat.sh");
const MOUNTS: &str = "\
/dev/disk1s1 on / (apfs, sealed, local, read-only, journaled)
devfs on /dev (devfs, local, nobrowse)
/dev/disk1s5 on /System/Volumes/Data (apfs, local, journaled)
/dev/disk0s1 on /Volumes/EFI (msdos, asynchronous, local, noowners, noatime, fskit)
/dev/disk3s1 on /Volumes/MY STICK (2) (msdos, asynchronous, local, fskit)
/dev/disk4s1 on /Volumes/BUSY (exfat, asynchronous, local, fskit)
/dev/disk5s1 on /Volumes/EX (exfat, asynchronous, local, fskit)
/dev/disk6s1 on /Volumes/a (msdos, b (apfs, local, journaled)
";

#[test]
fn only_fat_volumes_and_never_by_force() {
    let dir = std::env::temp_dir().join(format!("anx-unmount-fat-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let d = dir.display().to_string();
    let put = |name: &str, text: String| {
        fs::write(dir.join(name), text).unwrap();
        fs::set_permissions(dir.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    };
    fs::write(dir.join("mounts"), MOUNTS).unwrap();
    put("mount", format!("#!/bin/sh\ncat {d}/mounts\n"));
    // a volume in use is refused and one hangs for a while: the others still have to go, and not after it
    put("diskutil", format!("#!/bin/sh\n[ \"$2\" = /dev/disk0s1 ] && sleep 1\necho \"$*\" >> {d}/calls\n[ \"$2\" != /dev/disk4s1 ]\n"));
    // what umount does is refused by a volume Spotlight has open
    put("umount", format!("#!/bin/sh\necho \"umount $*\" >> {d}/calls\n"));
    put("timeout", "#!/bin/sh\n[ \"$1 $2 $3\" = \"-k 1 4\" ] || exit 99\nshift 3\nexec \"$@\"\n".into());
    let path = "export PATH=/usr/bin:/bin:/usr/sbin:/sbin\n";
    assert!(SCRIPT.contains(path) && SCRIPT.contains("> /dev/console\n"));
    let script = SCRIPT.replace(path, &format!("export PATH={d}:/usr/bin:/bin\n")).replace("> /dev/console\n", &format!(">> {d}/console\n"));
    let run = Command::new("/bin/sh").args(["-c", &script]).status().unwrap();
    assert!(run.success(), "launchd goes on in any case");
    let calls = fs::read_to_string(dir.join("calls")).unwrap();
    let mut calls: Vec<&str> = calls.lines().collect();
    assert_eq!(calls.last(), Some(&"unmount /dev/disk0s1"), "the slow one is waited for, and holds up nobody: {calls:?}");
    calls.sort();
    assert_eq!(calls, ["unmount /dev/disk0s1", "unmount /dev/disk3s1", "unmount /dev/disk4s1", "unmount /dev/disk5s1"]);
    let said = fs::read_to_string(dir.join("console")).unwrap();
    assert!(said.contains("/dev/disk0s1 before the shutdown: 0\n") && said.contains("/dev/disk4s1 before the shutdown: 1\n"), "{said}");
    fs::remove_dir_all(&dir).unwrap();
}
