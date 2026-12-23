//! anathema-datavol may only touch the APFS container `/` is in, both as a boot task and when anathema-bootfix repeats
//! it. Runs the scripts against stand-ins for the macOS tools, with other drives listed first.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

const BOOTFIX: &str = include_str!("../../../tools/m27/r273/pipeline/guest/anathema-bootfix.sh");
const DATAVOL: &str = include_str!("../../../tools/m27/r273/pipeline/guest/anathema-datavol.sh");
const DATA: &str = "/System/Volumes/Data";
/// A Mac's drive and another Anathema, both listed before the drive `/` is on.
const FOREIGN: &[(&str, &str, &str)] = &[
    ("disk1s1", "AAAA-1", "Macintosh HD"),
    ("disk1s2", "AAAA-2", "Data"),
    ("disk2s1", "BBBB-1", "M27"),
    ("disk2s4", "BBBB-4", "AnxData"),
];

struct Mac {
    dir: PathBuf,
}

struct Ran {
    /// every call that changes a drive
    calls: String,
    log: String,
    fstab: String,
    mounts: String,
}

impl Mac {
    fn new(name: &str, vols: &[(&str, &str, &str)], mounts: &str, fstab: &str, bootuuid: &str) -> Mac {
        let dir = std::env::temp_dir().join(format!("anx-datavol-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::create_dir_all(dir.join("empty.mnt")).unwrap();
        for (f, s) in [("calls", ""), ("log", ""), ("fstab", fstab), ("mounts", mounts), ("bootuuid", bootuuid)] {
            fs::write(dir.join(f), s).unwrap();
        }
        let m = Mac { dir };
        let all: String = vols.iter().map(|(d, u, n)| ioreg(d, u, n)).collect();
        fs::write(m.dir.join("ioreg"), all).unwrap();
        fs::write(m.dir.join("added"), ioreg("disk3s5", "CCCC-5", "AnxData")).unwrap();
        fs::write(m.dir.join("added-index"), ioreg("disk3s6", "CCCC-6", "AnxIndex")).unwrap();
        m.drives(&(drive("disk1s1", "External", "No") + &drive("disk2s1", "External", "No") + &drive("disk3s1", "Internal", "No")));
        let d = m.dir.display();
        for (tool, body) in [
            ("ioreg", format!("case \"$*\" in *IOBlockStorageDevice*) cat {d}/drives;; *) cat {d}/ioreg;; esac")),
            ("mount", format!("cat {d}/mounts")),
            ("sysctl", format!("cat {d}/bootuuid; [ -s {d}/bootuuid ]")),
            (
                "diskutil",
                format!("[ \"$1\" = list ] && exit 0; echo \"diskutil $*\" >> {d}/calls; case $2 in deleteVolume) [ ! -e {d}/no-delete ] || exit 1; cp {d}/ioreg-without {d}/ioreg;; *) cat {d}/added >> {d}/ioreg;; esac"),
            ),
            ("chflags", "exit 0".into()),
            // a disk without any room left
            ("mkdir", format!("[ ! -e {d}/no-room ] || exit 1; exec /bin/mkdir \"$@\"")),
            ("timeout", "shift; exec \"$@\"".into()),
            ("fsck_apfs", format!("echo \"fsck_apfs $*\" >> {d}/calls; rm -f {d}/damaged")),
            ("chown", "exit 0".into()),
            ("mount_apfs", format!("echo \"mount_apfs $*\" >> {d}/calls; [ \"$1\" != -o ] || shift 2; case $2 in */spot) [ ! -e {d}/no-index ] || exit 1;; *.mnt) [ -d $2 ] && [ ! -e {d}/damaged ] || exit 1; mv {d}/vol/Store-V2 $2/;; esac; echo \"$1 on $2 (apfs, local, journaled)\" >> {d}/mounts")),
            ("newfs_apfs", format!("echo \"newfs_apfs $*\" >> {d}/calls; case \"$*\" in *AnxIndex*) f=added-index;; *) f=added;; esac; [ ! -e {d}/full ] || exit 1; cat {d}/$f >> {d}/ioreg; [ ! -e {d}/hang ] || exec /bin/sleep 60")),
            (
                "umount",
                format!("echo \"umount $*\" >> {d}/calls; [ \"$1\" != -f ] || shift; case $1 in *.mnt) [ ! -d $1/Store-V2 ] || mv $1/Store-V2 {d}/vol/;; esac; [ -e {d}/busy ] && exit 1; grep -v -e \"^$1 on \" -e \" on $1 (\" {d}/mounts > {d}/m2; mv {d}/m2 {d}/mounts"),
            ),
            ("defaults", "exit 1".into()),
            ("pmset", "exit 0".into()),
            ("launchctl", "exit 0".into()),
            // "late": the volume shows up while the script waits
            ("sleep", format!("[ ! -e {d}/late ] || {{ rm {d}/late; cat {d}/added >> {d}/ioreg; }}")),
        ] {
            let p = m.dir.join("bin").join(tool);
            fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        m
    }

    fn drives(&self, text: &str) {
        fs::write(self.dir.join("drives"), text).unwrap();
    }

    fn run(&self) -> Ran {
        self.start("bootfix", &[])
    }

    fn command(&self, script: &str, args: &[&str]) -> Command {
        let d = self.dir.display().to_string();
        // the same scripts, only with their absolute paths moved into our folder
        for (name, text) in [("bootfix", BOOTFIX), ("datavol", DATAVOL)] {
            let sh = text
                .replace("PATH=/usr/bin:/bin:/usr/sbin:/sbin", &format!("PATH={d}/bin:/usr/bin:/bin"))
                .replace("> /dev/console", &format!(">> {d}/log"))
                .replace("/etc/fstab", &format!("{d}/fstab"))
                .replace("/var/run/", &format!("{d}/"))
                .replace("/var/db/", &format!("{d}/"))
                .replace("/private/var/empty", &format!("{d}/empty.mnt"))
                .replace("L=/System/", &format!("L={d}/System/"))
                .replace("/usr/local/sbin/anathema-datavol", &format!("/bin/sh {d}/datavol"))
                .replace("/.Spotlight-V100", &format!("{d}/spot"))
                .replace("mkdir -p $M", ":");
            fs::write(self.dir.join(name), sh).unwrap();
        }
        let mut c = Command::new("/bin/sh");
        c.arg(self.dir.join(script)).args(args);
        c
    }

    fn start(&self, script: &str, args: &[&str]) -> Ran {
        let st = self.command(script, args).status().unwrap();
        assert!(script != "bootfix" || st.success());
        let get = |f: &str| fs::read_to_string(self.dir.join(f)).unwrap();
        let r = Ran { calls: get("calls"), log: get("log"), fstab: get("fstab"), mounts: get("mounts") };
        fs::remove_dir_all(&self.dir).unwrap();
        r
    }
}

fn ioreg(dev: &str, uuid: &str, name: &str) -> String {
    format!(
        "+-o {name}@5  <class AppleAPFSVolume, id 0x1000004c1, registered, matched, active, busy 0 (0 ms), retain 12>\n    \
         {{\n      \"FullName\" = \"{name}\"\n      \"BSD Name\" = \"{dev}\"\n      \"Role\" = (\"None\")\n      \"UUID\" = \"{uuid}\"\n    }}\n    \n"
    )
}

/// What `ioreg -r -c IOBlockStorageDevice -l -w 0` says of a drive with an APFS volume, shortened.
fn drive(volume: &str, location: &str, removable: &str) -> String {
    format!(
        "+-o IONVMeBlockStorageDevice@1  <class IONVMeBlockStorageDevice, id 0x10000018c, registered, matched, active, busy 0 (389 ms), retain 11>\n  \
         | {{\n  |   \"Protocol Characteristics\" = {{\"Physical Interconnect\"=\"PCI-Express\",\"Physical Interconnect Location\"=\"{location}\"}}\n  | }}\n  | \n  \
         +-o IOBlockStorageDriver  <class IOBlockStorageDriver, id 0x10000018e, registered, matched, active, busy 0 (388 ms), retain 8>\n    \
         +-o QEMU NVMe Ctrl Media  <class IOMedia, id 0x100000190, registered, matched, active, busy 0 (388 ms), retain 11>\n      \
         | {{\n      |   \"Removable\" = {removable}\n      |   \"BSD Name\" = \"disk9\"\n      |   \"Ejectable\" = No\n      | }}\n                \
         +-o M27@1  <class AppleAPFSVolume, id 0x1000001c5, registered, matched, active, busy 0 (4 ms), retain 11>\n                \
         | | {{\n                | |   \"Removable\" = No\n                | |   \"BSD Name\" = \"{volume}\"\n                | | }}\n                | | \n"
    )
}

fn with_root(extra: &[(&'static str, &'static str, &'static str)]) -> Vec<(&'static str, &'static str, &'static str)> {
    [FOREIGN, &[("disk3s1", "CCCC-1", "M27")], extra].concat()
}

const ROOT: &str = "/dev/disk3s1 on / (apfs, local, journaled)\ndevfs on /dev (devfs, local, nobrowse)\n";

#[test]
fn adds_the_volume_to_the_root_container_only() {
    let r = Mac::new("add", &with_root(&[]), ROOT, "", "cccc-1").run();
    assert_eq!(r.calls, format!("diskutil apfs addVolume disk3 APFS AnxData -nomount\nmount_apfs /dev/disk3s5 {DATA}\n"));
    assert!(r.log.contains("left disk2s4 alone"), "{}", r.log);
    assert_eq!(r.fstab, "");
}

#[test]
fn mounts_its_own_volume_and_drops_a_line_for_another_drive() {
    let fstab = format!("UUID=BBBB-4 {DATA} apfs rw,nobrowse\nUUID=DDDD-1 /Users/x/disk apfs rw\n");
    let r = Mac::new("own", &with_root(&[("disk3s5", "CCCC-5", "AnxData")]), ROOT, &fstab, "CCCC-1").run();
    assert_eq!(r.calls, format!("mount_apfs /dev/disk3s5 {DATA}\n"));
    assert_eq!(r.fstab, "UUID=DDDD-1 /Users/x/disk apfs rw\n");
}

#[test]
fn a_bit_for_bit_copy_of_this_install_is_not_taken_for_it() {
    let copy = [("disk1s1", "CCCC-1", "M27"), ("disk1s5", "CCCC-5", "AnxData"), ("disk3s1", "CCCC-1", "M27"), ("disk3s5", "CCCC-5", "AnxData")];
    let r = Mac::new("copy", &copy, ROOT, "", "CCCC-1").run();
    assert_eq!(r.calls, format!("mount_apfs /dev/disk3s5 {DATA}\n"));
    // disk30 is not disk3
    let near = [("disk30s5", "EEEE-5", "AnxData"), ("disk3s1", "CCCC-1", "M27"), ("disk3s5", "CCCC-5", "AnxData")];
    let r = Mac::new("near", &near, ROOT, "", "CCCC-1").run();
    assert_eq!(r.calls, format!("mount_apfs /dev/disk3s5 {DATA}\n"));
}

#[test]
fn another_drives_volume_is_taken_off_our_mount_point() {
    let mounts = format!("{ROOT}/dev/disk2s4 on {DATA} (apfs, local, journaled, nobrowse)\n");
    let own = with_root(&[("disk3s5", "CCCC-5", "AnxData")]);
    let r = Mac::new("off", &own, &mounts, "", "CCCC-1").run();
    assert_eq!(r.calls, format!("umount {DATA}\nmount_apfs /dev/disk3s5 {DATA}\n"));
    assert!(!r.mounts.contains("disk2s4"));
    let m = Mac::new("busy", &own, &mounts, "", "CCCC-1");
    fs::write(m.dir.join("busy"), "").unwrap();
    assert_eq!(m.run().calls, format!("umount {DATA}\n"));
}

#[test]
fn changes_nothing_when_the_container_is_not_certain() {
    let fstab = format!("UUID=BBBB-4 {DATA} apfs rw,nobrowse\n");
    let own = with_root(&[("disk3s5", "CCCC-5", "AnxData")]);
    let two_roots = format!("{ROOT}/dev/disk1s1 on / (apfs, local)\n");
    for (name, vols, mounts, bootuuid) in [
        ("no-bootuuid", &own[..], ROOT, ""),
        ("other-bootuuid", &own[..], ROOT, "AAAA-1"),
        ("no-root", &own[..], "root_device on / (apfs, local)\n", "CCCC-1"),
        ("two-roots", &own[..], &two_roots[..], "CCCC-1"),
        ("root-not-listed", FOREIGN, ROOT, "CCCC-1"),
        ("nothing-listed", &[], ROOT, "CCCC-1"),
    ] {
        let r = Mac::new(name, vols, mounts, &fstab, bootuuid).run();
        assert_eq!(r.calls, "", "{name}");
        assert_eq!(r.fstab, fstab, "{name}");
        assert_eq!(r.log.matches("changed nothing").count(), 1, "{name}: {}", r.log);
        let r = Mac::new(name, vols, mounts, &fstab, bootuuid).start("datavol", &["early"]);
        assert_eq!((&r.calls[..], &r.fstab[..]), ("", &fstab[..]), "{name} early");
    }
}

#[test]
fn two_of_ours_mount_none() {
    let r = Mac::new("two", &with_root(&[("disk3s5", "CCCC-5", "AnxData"), ("disk3s6", "CCCC-6", "AnxData")]), ROOT, "", "CCCC-1").run();
    assert_eq!(r.calls, "");
}

#[test]
fn early_needs_no_diskutil_and_bootfix_then_has_nothing_to_do() {
    let r = Mac::new("early", &with_root(&[]), ROOT, "", "CCCC-1").start("datavol", &["early"]);
    assert_eq!(r.calls.lines().take(2).collect::<Vec<_>>(), ["newfs_apfs -A -v AnxData /dev/disk3", &format!("mount_apfs /dev/disk3s5 {DATA}")]);
    let own = with_root(&[("disk3s5", "CCCC-5", "AnxData")]);
    assert_eq!(Mac::new("again", &own, &r.mounts, "", "CCCC-1").run().calls, "");
}

#[test]
fn a_volume_that_shows_up_late_is_not_added_again() {
    let m = Mac::new("late", &with_root(&[]), ROOT, "", "CCCC-1");
    fs::write(m.dir.join("late"), "").unwrap();
    assert_eq!(m.start("datavol", &["early"]).calls.lines().next().unwrap(), format!("mount_apfs /dev/disk3s5 {DATA}"));
}

#[test]
fn bootfix_mounts_what_a_stopped_newfs_apfs_left() {
    let m = Mac::new("hang", &with_root(&[]), ROOT, "", "CCCC-1");
    fs::write(m.dir.join("hang"), "").unwrap();
    // the wrapper's timeout signals the process group
    let mut c = m.command("datavol", &["early"]).process_group(0).spawn().unwrap();
    while !fs::read_to_string(m.dir.join("ioreg")).unwrap().contains("CCCC-5") {
        assert!(c.try_wait().unwrap().is_none(), "ended without adding a volume");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(Command::new("/bin/kill").args(["-TERM", "--", &format!("-{}", c.id())]).status().unwrap().success());
    assert!(!c.wait().unwrap().success());
    assert_eq!(m.run().calls, format!("newfs_apfs -A -v AnxData /dev/disk3\nmount_apfs /dev/disk3s5 {DATA}\n"));
}

/// mds keeps the index of `/` only on a volume of its own; the ones it left on `/` go away once.
#[test]
fn spotlights_index_gets_a_volume_of_its_own() {
    let own = [("disk3s5", "CCCC-5", "AnxData")];
    let m = Mac::new("index", &with_root(&own), ROOT, "", "CCCC-1");
    let (dir, d) = (m.dir.clone(), m.dir.display().to_string());
    fs::create_dir_all(dir.join("spot/Store-V2/OLD")).unwrap();
    assert!(m.command("datavol", &["early"]).status().unwrap().success());
    let calls = fs::read_to_string(dir.join("calls")).unwrap();
    assert_eq!(calls, format!("mount_apfs /dev/disk3s5 {DATA}\nnewfs_apfs -A -v AnxIndex /dev/disk3\nmount_apfs -o nobrowse /dev/disk3s6 {d}/spot\n"));
    assert!(dir.join("spot.old/Store-V2/OLD").exists() && !dir.join("spot/Store-V2").exists());
    assert_eq!(fs::read_to_string(dir.join("fstab")).unwrap(), "UUID=CCCC-6 none apfs rw,noauto\n");
    // later in the same start: nothing more to mount, the old indexes go
    assert!(m.command("bootfix", &[]).status().unwrap().success());
    assert!(!dir.join("spot.old").exists());
    assert_eq!(fs::read_to_string(dir.join("calls")).unwrap(), calls);
    fs::remove_dir_all(&dir).unwrap();

    // the next start, and another Anathema's drive beside it
    let vols = [&with_root(&own)[..], &[("disk2s6", "BBBB-6", "AnxIndex"), ("disk3s6", "CCCC-6", "AnxIndex")]].concat();
    let line = "UUID=CCCC-6 none apfs rw,noauto\n";
    let r = Mac::new("index-again", &vols, ROOT, line, "CCCC-1");
    let d = r.dir.display().to_string();
    let r = r.start("datavol", &["early"]);
    assert_eq!(r.fstab, line);
    assert_eq!(r.calls, format!("mount_apfs /dev/disk3s5 {DATA}\nmount_apfs -o nobrowse /dev/disk3s6 {d}/spot\n"));
}

/// Without that volume a start goes on as it did before there was one.
#[test]
fn no_volume_for_the_index_is_no_reason_to_stop() {
    let two = [("disk3s6", "CCCC-6", "AnxIndex"), ("disk3s7", "CCCC-7", "AnxIndex")];
    for (flag, more, said) in [("full", &[][..], "left it on /"), ("no-index", &[], "could not mount"), ("two", &two[..], "left it on /")] {
        let vols = [&with_root(&[("disk3s5", "CCCC-5", "AnxData")])[..], more].concat();
        let m = Mac::new(&format!("index-{flag}"), &vols, ROOT, "", "CCCC-1");
        fs::write(m.dir.join(flag), "").unwrap();
        fs::create_dir_all(m.dir.join("spot/Store-V2/OLD")).unwrap();
        assert!(m.command("datavol", &["early"]).status().unwrap().success(), "{flag}");
        let get = |f: &str| fs::read_to_string(m.dir.join(f)).unwrap();
        assert!(get("mounts").contains(&format!("/dev/disk3s5 on {DATA}")) && !get("mounts").contains("/spot"), "{flag}");
        assert!(m.dir.join("spot/Store-V2/OLD").exists() && !m.dir.join("spot.old").exists(), "{flag}");
        assert!(get("log").contains(said), "{flag}: {}", get("log"));
        fs::remove_dir_all(&m.dir).unwrap();
    }
}

/// Only a start drive that the kernel calls internal keeps the index on a volume: on any other one a plain user at the
/// screen can mount that volume without owners and read it.
#[test]
fn no_index_volume_on_an_external_start_drive() {
    let (ext, int) = (drive("disk3s1", "External", "No"), drive("disk3s1", "Internal", "No"));
    let beside = drive("disk1s1", "Internal", "No");
    for (name, drives) in [
        ("external", format!("{beside}{ext}")),
        ("removable", format!("{beside}{}", drive("disk3s1", "Internal", "Yes"))),
        ("file", drive("disk3s1", "File", "No")),
        ("no-location", ext.replace(",\"Physical Interconnect Location\"=\"External\"", "")),
        ("below-only", ext.replace("No\n                | |   \"BSD", "No\n                | |   \"Protocol Characteristics\" = {\"Physical Interconnect Location\"=\"Internal\"}\n                | |   \"BSD")),
        ("not-listed", beside.clone()),
        ("other-number", drive("disk3s10", "Internal", "No")),
        ("two-answers", format!("{int}{ext}")),
        ("empty", String::new()),
    ] {
        let m = Mac::new(&format!("ext-{name}"), &with_root(&[("disk3s5", "CCCC-5", "AnxData")]), ROOT, "", "CCCC-1");
        m.drives(&drives);
        fs::create_dir_all(m.dir.join("spot/Store-V2/OLD")).unwrap();
        assert!(m.command("datavol", &["early"]).status().unwrap().success(), "{name}");
        assert!(m.dir.join("spot/Store-V2/OLD").exists(), "{name}");
        let r = m.start("datavol", &["early"]);
        assert_eq!(r.calls, format!("mount_apfs /dev/disk3s5 {DATA}\n"), "{name}");
        assert_eq!(r.fstab, "", "{name}");
        assert!(r.log.contains("left Spotlight's index on /"), "{name}: {}", r.log);
    }
}

/// The volume an internal start left is empty before the first daemon of an external one, and goes when diskutil works.
#[test]
fn a_left_index_volume_is_emptied_then_deleted() {
    let line = "UUID=CCCC-6 none apfs rw,noauto\n";
    for flag in ["", "damaged", "no-room", "no-delete", "renamed", "no-bootuuid", "two-data", "early-never-ran"] {
        let name = if flag == "renamed" { "My Disk" } else { "AnxIndex" };
        let mut own = with_root(&[("disk3s5", "CCCC-5", "AnxData")]);
        if flag == "two-data" {
            own.push(("disk3s7", "CCCC-7", "AnxData"));
        }
        let vols = [&own[..], &[("disk2s6", "BBBB-6", "AnxIndex"), ("disk3s6", "CCCC-6", name)]].concat();
        let m = Mac::new(&format!("left-{flag}"), &vols, ROOT, &format!("{line}UUID=DDDD-1 /x apfs rw\n"), if flag == "no-bootuuid" { "" } else { "CCCC-1" });
        m.drives(&drive("disk3s1", "External", "No"));
        let get = |f: &str| fs::read_to_string(m.dir.join(f)).unwrap();
        if ["damaged", "no-room", "no-delete"].contains(&flag) {
            fs::write(m.dir.join(flag), "").unwrap();
        }
        fs::write(m.dir.join("anathema-index"), "CCCC-6\n").unwrap();
        fs::write(m.dir.join("ioreg-without"), own.iter().map(|(d, u, n)| ioreg(d, u, n)).collect::<String>()).unwrap();
        fs::create_dir_all(m.dir.join("vol/Store-V2/OLD")).unwrap();
        fs::write(m.dir.join("vol/Store-V2/OLD/0.indexPostings"), "quokkasecret").unwrap();
        fs::create_dir_all(m.dir.join("spot")).unwrap();
        if flag != "early-never-ran" {
            let _ = m.command("datavol", &["early"]).status().unwrap();
            assert!(!m.dir.join("vol/Store-V2").exists(), "{flag}: still there after the boot task: {}", get("log"));
            assert!(get("log").contains("emptied Spotlight's index volume disk3s6"), "{flag}: {}", get("log"));
            assert!(!m.dir.join("spot").exists() && !get("mounts").contains("mnt"), "{flag}");
            assert!(!get("calls").contains("diskutil") && get("fstab").contains(line), "{flag}");
        }
        assert!(m.command("bootfix", &[]).status().unwrap().success());
        assert!(!m.dir.join("vol/Store-V2").exists(), "{flag}");
        let calls = get("calls");
        assert!(calls.contains("diskutil apfs deleteVolume disk3s6\n"), "{flag}: {calls}");
        assert!(!calls.contains("disk2s6"), "another drive's: {calls}");
        let kept = flag == "no-delete";
        assert_eq!(get("fstab").contains(line), kept, "{flag}");
        assert!(get("fstab").contains("UUID=DDDD-1 /x"));
        assert_eq!(m.dir.join("anathema-index").exists(), kept, "{flag}");
        assert!(get("log").contains(if kept { "could not delete" } else { "deleted Spotlight's index volume" }), "{flag}: {}", get("log"));
        fs::remove_dir_all(&m.dir).unwrap();
    }
}

/// A volume that cannot be emptied is reported, and still deleted.
#[test]
fn a_left_index_volume_that_does_not_mount_is_reported() {
    let vols = with_root(&[("disk3s5", "CCCC-5", "AnxData"), ("disk3s6", "CCCC-6", "AnxIndex")]);
    let m = Mac::new("left-dead", &vols, ROOT, "", "CCCC-1");
    m.drives(&drive("disk3s1", "External", "No"));
    fs::write(m.dir.join("bin/mount_apfs"), "#!/bin/sh\nexit 1\n").unwrap();
    fs::write(m.dir.join("ioreg-without"), "").unwrap();
    let r = m.run();
    assert!(r.log.contains("WARNING") && r.log.contains("could not be emptied"), "{}", r.log);
    assert!(r.calls.contains("fsck_apfs -y /dev/rdisk3s6\n") && r.calls.contains("deleteVolume disk3s6"), "{}", r.calls);
}

/// apply.sh over a system that has an older wrapper: new text, and Apple's program stays what .real is.
#[test]
fn apply_sh_replaces_an_older_wrapper() {
    let apply = include_str!("../../../tools/m27/r273/pipeline/guest/apply.sh").replace("\r\n", "\n");
    let from = apply.find("F=$MP/usr/libexec/init_featureflags\n").unwrap();
    let part = &apply[from..from + apply[from..].find("/usr/sbin/chown").unwrap()];
    let dir = std::env::temp_dir().join(format!("anx-wrapper-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let f = dir.join("usr/libexec/init_featureflags");
    fs::create_dir_all(f.parent().unwrap()).unwrap();
    fs::write(&f, "#!/bin/sh\n/usr/libexec/init_featureflags.real \"$@\"\nexit 0\n").unwrap();
    fs::write(f.with_extension("real"), "apple").unwrap();
    for _ in 0..2 {
        assert!(Command::new("/bin/sh").args(["-ec", part]).env("MP", &dir).status().unwrap().success());
        assert!(fs::read_to_string(&f).unwrap().contains("/usr/local/sbin/anathema-datavol early\n"));
        assert_eq!(fs::read_to_string(f.with_extension("real")).unwrap(), "apple");
    }
    fs::remove_dir_all(&dir).unwrap();
}
