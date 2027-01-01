//! install-to-disk.sh, the installer on the stick, run against stand-ins for the macOS tools.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::Command;

const SCRIPT: &str = include_str!("../../../tools/m27/r273/usb/agent/install-to-disk.sh");

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("anx-inst-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn sh(script: &Path, args: &[&Path]) -> bool {
    Command::new("/bin/sh").arg(script).args(args).status().unwrap().success()
}

#[test]
fn the_copy_does_not_name_the_sticks_data_volume() {
    let from = SCRIPT.find("drop_data_line() {").unwrap();
    let func = &SCRIPT[from..from + SCRIPT[from..].find("\n}\n").unwrap() + 3];
    let d = scratch("fstab");
    fs::write(d.join("f.sh"), format!("{func}drop_data_line \"$1\"\n")).unwrap();
    let f = d.join("fstab");
    let keep = "# comment\nUUID=AAAA /Users/x/disk apfs rw\n";
    for (before, after) in [
        (format!("UUID=BBBB /System/Volumes/Data apfs rw,nobrowse\n{keep}LABEL=AnxData\t/System/Volumes/Data\tapfs rw\n"), keep),
        (keep.to_string(), keep),
        ("UUID=BBBB /System/Volumes/Data apfs rw,nobrowse\n".to_string(), ""),
    ] {
        fs::write(&f, before).unwrap();
        assert!(sh(&d.join("f.sh"), &[&f]));
        assert_eq!(fs::read_to_string(&f).unwrap(), after);
    }
    fs::remove_file(&f).unwrap();
    assert!(sh(&d.join("f.sh"), &[&f]) && !f.exists(), "no fstab: nothing to do");
    fs::remove_dir_all(&d).unwrap();
    // large attributes only fit through --mac-metadata; in the headers they stop the unpacking tar
    assert!(SCRIPT.contains("-cpf - --no-xattrs --acls --fflags --mac-metadata"));
    // after the copy, on the copy
    let copy = SCRIPT.find("/usr/bin/tar -xpf -").unwrap();
    assert!(SCRIPT[copy..].contains("  drop_data_line \"$DST/private/etc/fstab\" || fail "));
}

/// The script's own copy and check, run on a small tree with the names of the left out folders further down.
/// Needs bsdtar: the fault was in how it reads a pattern, which GNU tar does differently.
#[test]
fn only_the_top_folders_are_left_out_of_the_copy() {
    let Some(tar) = ["/usr/bin/bsdtar", "/bin/bsdtar"].into_iter().chain(cfg!(target_os = "macos").then_some("/usr/bin/tar")).find(|t| Path::new(t).exists()) else {
        eprintln!("SKIPPED: no bsdtar here");
        return;
    };
    let from = SCRIPT.find("LEFT_OUT=").unwrap();
    let to = from + SCRIPT[from..].find("\nlog \"copy size").unwrap();
    let d = scratch("leftout");
    let (root, copy) = (d.join("root"), d.join("copy"));
    let kept = [
        "Users/x/site/dev", "Users/x/Volumes", "Users/x/a/private/tmp", "usr/private/var/run", "System/Volumes/VM",
        "opt/private/var/folders/q", "Users/x/.fseventsd", "Users/x/developer", "dev-tools", "private/var/db",
    ];
    let gone = ["dev", "Volumes/other", "private/tmp/t", "private/var/vm", "private/var/run", "private/var/folders/f", ".fseventsd", ".Spotlight-V100", "Library/Anathema/anathema-bootlog"];
    for f in kept.iter().chain(&gone) {
        fs::create_dir_all(root.join(f)).unwrap();
        fs::write(root.join(f).join("file"), "x").unwrap();
    }
    fs::create_dir_all(&copy).unwrap();
    fs::write(
        d.join("f.sh"),
        format!("log() {{ echo \"$*\"; }}\n{}\nlist_folders \"$1\" >\"$3\"\n(cd \"$1\" && tar_left_out {tar} -cf -) | {tar} -xf - -C \"$2\"\nreport_lost \"$1\" \"$2\" \"$3\"\n", &SCRIPT[from..to]),
    )
    .unwrap();
    let run = |sh: &str| String::from_utf8(Command::new("/bin/sh").arg(d.join(sh)).args([&root, &copy, &d.join("list")]).output().unwrap().stdout).unwrap();
    assert_eq!(run("f.sh"), "", "nothing reported lost");
    for f in kept {
        assert!(copy.join(f).join("file").is_file(), "{f} is missing on the copy");
    }
    for f in gone {
        assert!(!copy.join(f).join("file").exists(), "{f} was copied");
    }
    // a copy that lost a folder says so
    fs::write(d.join("g.sh"), format!("log() {{ echo \"$*\"; }}\n{}\nreport_lost \"$1\" \"$2\" \"$3\"\n", &SCRIPT[from..to])).unwrap();
    fs::remove_dir_all(copy.join("Users/x/site")).unwrap();
    let said = run("g.sh");
    assert!(said.contains("not on the new disk: /Users/x/site/dev\n") && said.contains("WARNING: 2 folders are missing"), "{said}");
    fs::remove_dir_all(&d).unwrap();
}

/// Runs the whole script up to the erase, which the `diskutil` stand-in only notes down; it then stops there, because
/// the stand-in has no new volume to show. `stores` is what `diskutil apfs list` says, one slice per container, and
/// `later` what it says from the second time on. Returns the calls that change a drive, and what the script printed.
fn erase(name: &str, target: &str, stores: Option<&[&[&str]]>, later: Option<&[&[&str]]>) -> (String, String) {
    erase_on(&table("disk1", &["EFI", "Apple_APFS"]), name, target, stores, later)
}

/// `diskutil list` of a drive whose partitions have these types, slot by slot.
fn table(disk: &str, kinds: &[&str]) -> String {
    let mut t = format!("AllDisksAndPartitions.0.Partitions={}\n", kinds.len());
    for (i, k) in kinds.iter().enumerate() {
        t += &format!("AllDisksAndPartitions.0.Partitions.{i}.DeviceIdentifier={disk}s{}\nAllDisksAndPartitions.0.Partitions.{i}.Content={k}\n", i + 1);
    }
    t
}

/// `erase` with the table of disk1 as given: its target is the partition called `target`, the EFI partition before it 100 GB.
fn erase_on(disk1: &str, name: &str, target: &str, stores: Option<&[&[&str]]>, later: Option<&[&[&str]]>) -> (String, String) {
    erase_from(100_000_000, 512, disk1, name, target, stores, later)
}

/// `erase_on` from a stick whose EFI partition has `esp` bytes (0: unreadable), to a drive with blocks of `block` bytes.
fn erase_from(esp: u64, block: u32, disk1: &str, name: &str, target: &str, stores: Option<&[&[&str]]>, later: Option<&[&[&str]]>) -> (String, String) {
    run_script(None, esp, block, disk1, name, target, stores, later)
}

/// `erase_from`; with `new_volume` the stand-in also shows the volume the erase made, on disk1s2, and the script runs on
/// until the `diskutil` call that starts with those words, which fails.
#[allow(clippy::too_many_arguments)]
fn run_script(new_volume: Option<&str>, esp: u64, block: u32, disk1: &str, name: &str, target: &str, stores: Option<&[&[&str]]>, later: Option<&[&[&str]]>) -> (String, String) {
    let d = scratch(name);
    let p = d.display().to_string();
    fs::create_dir_all(d.join("private/var/tmp")).unwrap();
    // "key=value" lines in place of a plist: both sides of the pipe are stand-ins
    let list = |c: Option<&[&[&str]]>| -> String {
        let Some(c) = c else { return String::new() };
        let mut t = format!("Containers={}\n", c.len());
        for (i, st) in c.iter().enumerate() {
            t += &format!("Containers.{i}.ContainerReference=disk{}\nContainers.{i}.PhysicalStores={}\n", 20 + i, st.len());
            for (j, s) in st.iter().enumerate() {
                t += &format!("Containers.{i}.PhysicalStores.{j}.DeviceIdentifier={s}\n");
            }
        }
        t
    };
    fs::write(d.join("apfs1"), list(stores)).unwrap();
    fs::write(d.join("apfs2"), list(later)).unwrap();
    let part = |n: &str, content: &str| format!("WholeDisk=false\nVirtualOrPhysical=Physical\nContent={content}\nTotalSize=100000000000\nParentWholeDisk={n}\n");
    for (f, t) in [
        ("info-_", "VolumeName=M27\nAPFSPhysicalStores.0.APFSPhysicalStore=disk9s2\n".to_string()),
        ("info-disk1", "WholeDisk=true\nVirtualOrPhysical=Physical\nTotalSize=200000000000\nMediaName=Drive\nDeviceBlockSize=BLOCK\n".replace("BLOCK", &block.to_string())),
        ("info-disk1s1", part("disk1", "EFI")),
        ("info-disk1s2", part("disk1", "Apple_APFS")),
        ("info-disk9s1", part("disk9", "EFI").replace("TotalSize=100000000000", &if esp == 0 { String::new() } else { format!("TotalSize={esp}") })),
        ("info-disk9s2", part("disk9", "Apple_APFS")),
        ("list-disk1", disk1.to_string()),
        ("list-disk9", table("disk9", &["EFI", "Apple_APFS"])),
    ] {
        fs::write(d.join(f), t).unwrap();
    }
    let mut fails = String::new();
    if let Some(call) = new_volume {
        let add = |f: &str, t: String| fs::write(d.join(f), fs::read_to_string(d.join(f)).unwrap_or_default() + &t).unwrap();
        add("info-disk1s2", "APFSContainerReference=disk30\n".into());
        add("list-disk30", "AllDisksAndPartitions.0.APFSVolumes.0.VolumeName=M27\nAllDisksAndPartitions.0.APFSVolumes.0.DeviceIdentifier=disk30s1\n".into());
        add("info-disk30s1", format!("MountPoint={p}\nParentWholeDisk=disk30\nVolumeUUID=00000000-0000-0000-0000-000000000001\n"));
        fails = format!("case \"$*\" in \"{call}\"*) echo \"$*\" >> {p}/calls; exit 1 ;; esac\n");
    }
    let tools = [
        (
            "/usr/sbin/diskutil",
            format!(
                "{fails}case \"$1 $2\" in\n'info -plist') cat \"{p}/info-$(echo \"${{3#/dev/}}\" | tr / _)\" 2>/dev/null ;;\n\
                 'list -plist') cat \"{p}/list-$3\" 2>/dev/null ;;\n\
                 'apfs list') if [ -e {p}/asked ]; then cat {p}/apfs2; else : > {p}/asked; cat {p}/apfs1; fi ;;\n\
                 unmount*) ;;\n*) echo \"$*\" >> {p}/calls ;;\nesac"
            ),
        ),
        ("/usr/bin/plutil", "while IFS= read -r l; do case $l in \"$2=\"*) echo \"${l#*=}\"; exit 0 ;; esac; done; exit 1".to_string()),
        ("/usr/sbin/sysctl", "case $2 in machdep.cpu.vendor) echo GenuineIntel ;; *) echo 0 ;; esac".to_string()),
        ("/usr/bin/sw_vers", "case $1 in -buildVersion) echo 26C62 ;; *) echo 27.3 ;; esac".to_string()),
        ("/usr/bin/id", "echo 0".to_string()),
        ("/usr/bin/stat", "echo 100000000000".to_string()),
        ("/bin/dd", "for a; do case $a in of=*) echo empty > \"${a#of=}\" ;; esac; done".to_string()),
    ];
    let mut text = SCRIPT.replace("/private/var/tmp", &format!("{p}/private/var/tmp")).replace("/usr/local/m27/installer-mode", &format!("{p}/apfs1"));
    for (path, body) in &tools {
        let f = d.join(path.rsplit('/').next().unwrap());
        fs::write(&f, format!("{body}\n")).unwrap();
        assert!(text.contains(path));
        text = text.replace(path, &format!("/bin/sh {}", f.display()));
    }
    fs::write(d.join("script"), text).unwrap();
    fs::write(d.join("calls"), "").unwrap();
    let out = Command::new("/bin/sh").arg(d.join("script")).arg(target).env("M27_INNER", "1").env("M27_LOG", d.join("log")).output().unwrap();
    let r = (fs::read_to_string(d.join("calls")).unwrap(), String::from_utf8_lossy(&out.stdout).into_owned());
    fs::remove_dir_all(&d).unwrap();
    r
}

#[test]
fn erases_a_container_that_lies_on_the_chosen_target_alone() {
    let c: &[&[&str]] = &[&["disk9s2"], &["disk1s2"], &["disk10s2", "disk11s2"]];
    let (calls, out) = erase("part", "disk1s2", Some(c), Some(c));
    assert_eq!(calls, "apfs deleteContainer disk21 M27TMP\neraseVolume APFS M27 /dev/disk1s2\n", "{out}");
    let (calls, out) = erase("disk", "disk1", Some(c), Some(c));
    assert_eq!(calls, "eraseDisk APFS M27 GPT /dev/disk1\n", "{out}");
}

#[test]
fn refuses_a_container_that_reaches_another_drive() {
    for c in [&[&["disk9s2"][..], &["disk1s2", "disk2s2"]][..], &[&["disk9s2"], &["disk2s2", "disk1s2"]], &[&["disk10s2", "disk1s2"]]] {
        for target in ["disk1s2", "disk1"] {
            let (calls, out) = erase("fusion", target, Some(c), Some(c));
            assert_eq!(calls, "", "{target} {c:?}");
            assert!(out.contains("also lies on disk") && out.contains("nothing was erased") && !out.contains("erasing now"), "{out}");
        }
    }
}

#[test]
fn refuses_when_the_list_is_unreadable_or_changes_before_the_erase() {
    let one: &[&[&str]] = &[&["disk1s2"]];
    for (first, later) in [(None, None), (Some(one), None), (Some(one), Some(&[&["disk1s2", "disk2s2"][..]][..])), (Some(one), Some(&[][..]))] {
        for target in ["disk1s2", "disk1"] {
            let (calls, out) = erase("changed", target, first, later);
            assert_eq!(calls, "", "{target} {first:?} {later:?}");
            assert!(out.contains("nothing was erased"), "{out}");
        }
    }
}

#[test]
fn a_partition_beside_others_is_refused_before_anything_is_erased() {
    let none: &[&[&str]] = &[&["disk9s2"]];
    let data = "Microsoft Basic Data";
    for (what, kinds, named) in [
        ("recovery behind", &["EFI", data, "Windows Recovery"][..], "disk1s3 (Windows Recovery)"),
        ("linux and recovery", &["EFI", data, "Linux Filesystem", "Windows Recovery"], "disk1s3 (Linux Filesystem), disk1s4 (Windows Recovery)"),
        ("one more, of whatever kind", &["EFI", data, "Apple_HFS"], "disk1s3 (Apple_HFS)"),
    ] {
        let (calls, out) = erase_on(&table("disk1", kinds), "beside", "disk1s2", Some(none), Some(none));
        assert_eq!(calls, "", "{what}: {out}");
        assert!(out.contains(&format!("other partitions: {named}. ")) && out.contains("Nothing was erased") && !out.contains("erasing now"), "{what}: {out}");
    }
    // a list that can't be read for certain
    for bad in [table("disk1", &["EFI", data]).replace("Partitions=2\n", "Partitions=3\n"), table("disk1", &["EFI", data]).replace("AllDisksAndPartitions.0.Partitions=2\n", "")] {
        let (calls, out) = erase_on(&bad, "beside-bad", "disk1s2", Some(none), Some(none));
        assert!(calls.is_empty() && out.contains("cannot read the list of partitions") && !out.contains("erasing now"), "{out}");
    }
    // the drive holds nothing else: as before
    let old: &[&[&str]] = &[&["disk9s2"], &["disk1s2"]];
    let (calls, out) = erase_on(&table("disk1", &["EFI", data]), "alone", "disk1s2", Some(old), Some(old));
    assert_eq!(calls, "apfs deleteContainer disk21 M27TMP\neraseVolume APFS M27 /dev/disk1s2\n", "{out}");
    // and the whole drive is still the user's to give
    let (calls, out) = erase_on(&table("disk1", &["EFI", data, "Windows Recovery"]), "whole", "disk1", Some(none), Some(none));
    assert_eq!(calls, "eraseDisk APFS M27 GPT /dev/disk1\n", "{out}");
}

#[test]
fn a_whole_drive_is_not_erased_for_a_stick_whose_efi_partition_will_not_fit() {
    let none: &[&[&str]] = &[&["disk9s2"]];
    let (mib, old) = (1 << 20, table("disk1", &["EFI", "Microsoft Basic Data"]));
    // what diskutil makes: 200 MiB, 300 with blocks of 4096 bytes
    for (esp, block, fits) in [(200 * mib, 512, true), (200 * mib + 512, 512, false), (512 * mib, 512, false), (300 * mib, 4096, true), (512 * mib, 4096, false), (0, 512, false)] {
        let (calls, out) = erase_from(esp, block, &old, "esp", "disk1", Some(none), Some(none));
        assert_eq!(calls, if fits { "eraseDisk APFS M27 GPT /dev/disk1\n" } else { "" }, "{esp} {block}: {out}");
        assert!(fits || out.to_lowercase().contains("nothing was erased") && !out.contains("erasing"), "{esp} {block}: {out}");
    }
}

/// Without a Preboot volume init_featureflags aborts at every start of the copy; apfs-mkfs makes one for the same reason.
#[test]
fn the_new_disk_gets_a_preboot_volume() {
    // an earlier install on the target, which is what gets an Apple_APFS partition past the checks
    let old: &[&[&str]] = &[&["disk9s2"], &["disk1s2"]];
    let t = table("disk1", &["EFI", "Microsoft Basic Data"]);
    let preboot = "apfs addVolume disk30 APFS Preboot -role B -nomount\n";
    // the run goes on to the call after the volumes, which fails so that it ends there
    let (calls, out) = run_script(Some("enableOwnership"), 100_000_000, 512, &t, "preboot", "disk1s2", Some(old), Some(old));
    let vm = "apfs addVolume disk30 APFS VM -role V -nomount\n";
    assert!(calls.contains(&format!("eraseVolume APFS M27 /dev/disk1s2\n{vm}{preboot}enableOwnership ")), "{calls}{out}");
    // one that can't be made stops the installation, and says which command it was
    let (calls, out) = run_script(Some("apfs addVolume disk30 APFS Preboot"), 100_000_000, 512, &t, "nopreboot", "disk1s2", Some(old), Some(old));
    assert!(calls.ends_with(preboot) && out.contains("m27inst: FAIL command failed: ") && out.contains("APFS Preboot") && !out.contains("DONE"), "{calls}{out}");
}
