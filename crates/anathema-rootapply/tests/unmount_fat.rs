//! The program launchd runs before it stops anything: FAT and exFAT volumes are unmounted, nothing else, never by force.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::time::Duration;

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
    // after a log-out Disk Arbitration waits for programs that get no turn to answer: whoever only asks it is too late
    put("diskutil", format!("#!/bin/sh\necho \"diskutil $*\" >> {d}/calls\nexit 1\n"));
    // refused as long as somebody has the volume open; one hangs for a while: the others still have to go, and not after it
    put("umount", format!("#!/bin/sh\n[ $1 = /dev/disk0s1 ] && sleep 1\necho \"umount $*\" >> {d}/calls\n[ ! -e {d}/open-${{1##*/}} ]\n"));
    // Spotlight's indexer has two volumes open, on one of them a program that doesn't heed TERM; somebody's copy has a third
    let holder = |disk: &str, run: &str| {
        let mut child = Command::new("/bin/sh").args(["-c", &format!("{run}; : > {d}/up-{disk}; for i in $(seq 100); do sleep 0.1; done")]).spawn().unwrap();
        while !dir.join(format!("up-{disk}")).exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        let (open, id) = (dir.join(format!("open-{disk}")), child.id());
        fs::write(&open, id.to_string()).unwrap();
        (id, std::thread::spawn(move || (child.wait().unwrap().signal(), fs::remove_file(open).unwrap()).0))
    };
    let (_, index) = holder("disk3s1", ":");
    let (_, deaf) = holder("disk5s1", "trap '' TERM");
    let (copy_id, copy) = holder("disk4s1", ":");
    // lsof is asked for the indexer's programs only, by the volume's whole name
    put("lsof", format!("#!/bin/sh\n[ \"$1 $2 $3 $4 $5 $6 $7\" = \"-t -a -c mds -c mdworker --\" ] || exit 1\ncase $8 in '/Volumes/MY STICK (2)') cat {d}/open-disk3s1 ;; /Volumes/EX) cat {d}/open-disk5s1 ;; *) exit 1 ;; esac\n"));
    // Disk Arbitration waits 10 s for a suspended widget that listens for unmounts, more than the limit here: pkill notes
    // which of these programs the script's pattern would end
    let widget = "/System/Applications/Photos.app/Contents/PlugIns/PhotosReliveWidget.appex/Contents/MacOS/PhotosReliveWidget -BSServiceDomains {}";
    let keep = "/System/Library/ExtensionKit/Extensions/msdos.appex/Contents/MacOS/com.apple.fskit.msdos\n/Applications/X.app/Contents/PlugIns/w.appex/Contents/MacOS/w\n/System/Applications/Photos.app/Contents/MacOS/Photos";
    fs::write(dir.join("running"), format!("{widget}\n{keep}\n")).unwrap();
    put("pkill", format!("#!/bin/sh\necho pkill >> {d}/calls\n[ \"$1 $2\" = \"-9 -f\" ] && grep -E \"$3\" {d}/running >> {d}/ended\n"));
    put("timeout", "#!/bin/sh\n[ \"$1 $2 $3\" = \"-k 1 4\" ] || exit 99\nshift 3\nexec \"$@\"\n".into());
    let path = "export PATH=/usr/bin:/bin:/usr/sbin:/sbin\n";
    assert!(SCRIPT.contains(path) && SCRIPT.contains("> /dev/console\n"));
    let script = SCRIPT.replace(path, &format!("export PATH={d}:/usr/bin:/bin\n")).replace("> /dev/console\n", &format!(">> {d}/console\n"));
    let run = Command::new("/bin/sh").args(["-c", &script]).status().unwrap();
    assert!(run.success(), "launchd goes on in any case");
    let calls = fs::read_to_string(dir.join("calls")).unwrap();
    let mut calls: Vec<&str> = calls.lines().collect();
    assert_eq!(calls.first(), Some(&"pkill"), "widgets go before the first unmount: {calls:?}");
    calls.remove(0);
    assert_eq!(fs::read_to_string(dir.join("ended")).unwrap(), format!("{widget}\n"), "only the system's widgets and app extensions");
    assert!(calls.iter().all(|c| ["umount /dev/disk0s1", "umount /dev/disk3s1", "umount /dev/disk4s1", "umount /dev/disk5s1", "diskutil unmount /dev/disk4s1"].contains(c)), "FAT only, never by force: {calls:?}");
    let first = calls.iter().position(|c| *c == "umount /dev/disk0s1");
    assert!(first > calls.iter().position(|c| *c == "umount /dev/disk5s1"), "the slow one is waited for, and holds up nobody: {calls:?}");
    let said = fs::read_to_string(dir.join("console")).unwrap();
    for (disk, rc) in [("disk0s1", 0), ("disk3s1", 0), ("disk5s1", 0), ("disk4s1", 1)] {
        assert!(said.contains(&format!("/dev/{disk} before the shutdown: {rc}\n")), "{disk}: {said}");
    }
    assert_eq!((index.join().unwrap(), deaf.join().unwrap()), (Some(15), Some(9)), "the indexer is asked first, then ended");
    assert!(!copy.is_finished(), "nobody else is ended");
    assert!(Command::new("kill").arg(copy_id.to_string()).status().unwrap().success());
    copy.join().unwrap();
    // nothing to unmount: nothing is ended
    fs::write(dir.join("mounts"), "/dev/disk1s1 on / (apfs, sealed, local, read-only, journaled)\n").unwrap();
    fs::remove_file(dir.join("calls")).unwrap();
    assert!(Command::new("/bin/sh").args(["-c", &script]).status().unwrap().success());
    assert!(!dir.join("calls").exists());
    fs::remove_dir_all(&dir).unwrap();
}
