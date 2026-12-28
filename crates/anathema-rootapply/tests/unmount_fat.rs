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
    // a volume in use is refused, and the ones after it still have to go
    put("umount", format!("#!/bin/sh\necho \"$*\" >> {d}/calls\n[ \"$1\" != /dev/disk4s1 ]\n"));
    put("timeout", "#!/bin/sh\n[ \"$1 $2\" = \"-k 1\" ] || exit 99\nshift 3\nexec \"$@\"\n".into());
    let path = "export PATH=/usr/bin:/bin:/usr/sbin:/sbin\n";
    assert!(SCRIPT.contains(path) && SCRIPT.contains("> /dev/console\n"));
    let script = SCRIPT.replace(path, &format!("export PATH={d}:/usr/bin:/bin\n")).replace("> /dev/console\n", &format!(">> {d}/console\n"));
    let run = Command::new("/bin/sh").args(["-c", &script]).status().unwrap();
    assert!(run.success(), "launchd goes on in any case");
    assert_eq!(fs::read_to_string(dir.join("calls")).unwrap(), "/dev/disk0s1\n/dev/disk3s1\n/dev/disk4s1\n/dev/disk5s1\n");
    let said = fs::read_to_string(dir.join("console")).unwrap();
    assert!(said.contains("/dev/disk0s1 before the shutdown: 0\n") && said.contains("/dev/disk4s1 before the shutdown: 1\n"), "{said}");
    fs::remove_dir_all(&dir).unwrap();
}
