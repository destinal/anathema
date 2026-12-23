//! Everything that writes to the chosen drive: wiping what was on it, the partition table, the build
//! area, the finished volume and boot files. Each step checks what it is about to write to.

use super::disks::{self, part_name};
use crate::efi;
use crate::gpt::{self, *};
use crate::login::Login;
use crate::model::*;
use crate::platform::{DriveError, Note, Target};
use crate::record::{self, Record};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const WORK: &str = "/run/anathema/work";
/// Where the target's boot partition is mounted from the moment the drive is prepared: the log is written there as
/// the installation goes.
pub const ESP_MNT: &str = "/run/anathema/esp";
pub const LOG_DIR: &str = "anathema-install-log";
const DM_VOLUME: &str = "anathema-volume";
/// Where the loader's folder waits on the boot partition until the drive is complete (inside `anathema`). The firmware
/// only ever looks for `\EFI\BOOT\BOOTX64.EFI`, so under this name nothing on the drive can be started.
const LOADER_PENDING: &str = "loader-pending";
const SECTOR: u64 = 512;

fn err<E: std::fmt::Display>(what: &str) -> impl Fn(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

fn run(cmd: &str, args: &[&str]) -> Result<(), String> {
    let o = Command::new(cmd).args(args).output().map_err(|e| format!("{cmd}: {e}"))?;
    if o.status.success() {
        Ok(())
    } else {
        Err(format!("{cmd} {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim()))
    }
}

fn random(n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0u8; n];
    File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(err("/dev/urandom"))?;
    Ok(b)
}

// ---- GPT -------------------------------------------------------------------------------------------------

/// Where the three partitions go: boot, macOS, and the build area, which takes the last part of macOS's space until the
/// installation is finished. All on 1 MiB boundaries, inside `first..=end` (sectors).
pub fn layout_in(first: u64, end: u64, layout: &Layout, unique: [[u8; 16]; 3], final_types: bool) -> Vec<GptPart> {
    let mib = MIB / SECTOR;
    let esp_first = first.div_ceil(mib) * mib;
    let esp_last = esp_first + layout.esp / SECTOR - 1;
    let mac_first = (esp_last + 1).div_ceil(mib) * mib;
    let work_last = mac_first + layout.macos / SECTOR - 1;
    let work_first = work_last + 1 - layout.scratch / SECTOR;
    let mac_last = if final_types { work_last } else { work_first - 1 };
    debug_assert!(work_last <= end);
    // until the installation is verified nothing on the disk claims to be bootable
    let mut v = vec![
        GptPart { kind: if final_types { ESP_GUID } else { LINUX_GUID }, unique: unique[0], first: esp_first, last: esp_last, name: NAME_ESP },
        GptPart { kind: if final_types { APFS_GUID } else { LINUX_GUID }, unique: unique[1], first: mac_first, last: mac_last, name: NAME_MACOS },
    ];
    if !final_types {
        v.push(GptPart { kind: LINUX_GUID, unique: unique[2], first: work_first, last: work_last, name: NAME_BUILD });
    }
    v
}

/// The same for a whole drive of `sectors`: from the first megabyte to the last one before the backup table.
pub fn layout_parts(sectors: u64, layout: &Layout, unique: [[u8; 16]; 3], final_types: bool) -> Vec<GptPart> {
    layout_in(MIB / SECTOR, sectors - 34, layout, unique, final_types)
}

fn reread(f: &File) {
    const BLKRRPART: libc::c_ulong = 0x125F;
    // the kernel may need a moment to let go of the old partitions (an image in a test has none)
    for _ in 0..if cfg!(test) { 1 } else { 20 } {
        if unsafe { libc::ioctl(f.as_raw_fd(), BLKRRPART as libc::Ioctl) } == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

fn wait_for(path: &Path) -> Result<(), String> {
    for _ in 0..if cfg!(test) { 1 } else { 100 } {
        if path.exists() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err(format!("{} did not appear", path.display()))
}

fn write_gpt(dev: &File, sectors: u64, parts: &[GptPart], disk_guid: [u8; 16]) -> Result<(), String> {
    let (front, back) = gpt(sectors, disk_guid, parts);
    // a whole drive that was just erased: sector 0 is ours to write, and the protective MBR in it is what makes the
    // kernel read the table at all (a table without it shows no partitions). A drive that keeps other systems never
    // comes through here: `write_table` leaves its sector 0 alone.
    dev.write_all_at(&front, 0).map_err(err("writing the partition table"))?;
    dev.write_all_at(&back, (sectors - 33) * SECTOR).map_err(err("writing the backup partition table"))?;
    dev.sync_all().map_err(err("flushing"))?;
    reread(dev);
    Ok(())
}

// ---- the volume's device: the device mapper's own ioctls -------------------------------------------------------

#[repr(C)]
struct DmIoctl {
    version: [u32; 3],
    data_size: u32,
    data_start: u32,
    target_count: u32,
    open_count: i32,
    flags: u32,
    event_nr: u32,
    padding: u32,
    dev: u64,
    name: [u8; 128],
    uuid: [u8; 129],
    data: [u8; 7],
}

const DM_DEV_CREATE: libc::c_ulong = 0xC138_FD03;
const DM_DEV_REMOVE: libc::c_ulong = 0xC138_FD04;
const DM_DEV_SUSPEND: libc::c_ulong = 0xC138_FD06;
const DM_TABLE_LOAD: libc::c_ulong = 0xC138_FD09;

/// `table`: one line per target, each (sectors, target, parameters), one behind the other.
fn dm(cmd: libc::c_ulong, name: &str, table: &[(u64, &str, &str)]) -> Result<u64, String> {
    assert_eq!(std::mem::size_of::<DmIoctl>(), 312);
    let ctl = OpenOptions::new().read(true).write(true).open("/dev/mapper/control").map_err(err("/dev/mapper/control"))?;
    let mut buf = vec![0u8; 312 + 4096];
    let (head, rest) = buf.split_at_mut(312);
    let io = unsafe { &mut *(head.as_mut_ptr() as *mut DmIoctl) };
    io.version = [4, 0, 0];
    io.data_size = (312 + 4096) as u32;
    io.data_start = 312;
    io.name[..name.len()].copy_from_slice(name.as_bytes());
    io.target_count = table.len() as u32;
    let (mut start, mut at) = (0u64, 0usize);
    for (sectors, target, params) in table {
        let rest = &mut rest[at..];
        // dm_target_spec: start, length, status, next, type[16], then the parameters
        rest[0..8].copy_from_slice(&start.to_le_bytes());
        rest[8..16].copy_from_slice(&sectors.to_le_bytes());
        rest[24..24 + target.len()].copy_from_slice(target.as_bytes());
        rest[40..40 + params.len()].copy_from_slice(params.as_bytes());
        let next = (40 + params.len() + 1).div_ceil(8) * 8;
        rest[20..24].copy_from_slice(&(next as u32).to_le_bytes());
        start += sectors;
        at += next;
    }
    let r = unsafe { libc::ioctl(ctl.as_raw_fd(), cmd as libc::Ioctl, buf.as_mut_ptr()) };
    let dev = unsafe { &*(buf.as_ptr() as *const DmIoctl) }.dev;
    if r != 0 {
        return Err(format!("device mapper: {}", std::io::Error::last_os_error()));
    }
    Ok(dev)
}

/// The volume as large as it will be at the end: the macOS partition as it is now, and behind it, where the build area is
/// until then, a stretch that fails every read and write. The core sizes the volume from this and leaves its end alone.
fn volume_open(part: &File, tail: u64) -> Result<PathBuf, String> {
    let front = format!("{} 0", dev_number(part)?);
    dm_open(DM_VOLUME, &[(blk_size(part)? / SECTOR, "linear", &front), (tail / SECTOR, "error", "")])
}

/// A mapping is made from the open partition's device number, not from a name that another drive could have by now.
fn dev_number(part: &File) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;
    let rdev = part.metadata().map_err(err("the partition"))?.rdev();
    Ok(format!("{}:{}", libc::major(rdev), libc::minor(rdev)))
}

fn dm_open(name: &str, table: &[(u64, &str, &str)]) -> Result<PathBuf, String> {
    let _ = dm(DM_DEV_REMOVE, name, &[]);
    dm(DM_DEV_CREATE, name, &[])?;
    let r = dm(DM_TABLE_LOAD, name, table).and_then(|_| dm(DM_DEV_SUSPEND, name, &[]));
    match r {
        Ok(dev) => {
            // the device number as the kernel encodes it for user space: minor in the low 8 bits and from bit 20
            let minor = (dev & 0xff) | ((dev >> 12) & 0xfff00);
            let p = PathBuf::from(format!("/dev/dm-{minor}"));
            wait_for(&p)?;
            Ok(p)
        }
        Err(e) => {
            let _ = dm(DM_DEV_REMOVE, name, &[]);
            Err(e)
        }
    }
}

fn blk_size(f: &File) -> Result<u64, String> {
    const BLKGETSIZE64: libc::c_ulong = 0x8008_1272;
    let mut n = 0u64;
    if unsafe { libc::ioctl(f.as_raw_fd(), BLKGETSIZE64 as libc::Ioctl, &mut n) } != 0 {
        return Err(format!("reading a device's size: {}", std::io::Error::last_os_error()));
    }
    Ok(n)
}

fn zero(dev: &File, off: u64, len: u64) -> Result<(), String> {
    let block = vec![0u8; MIB as usize];
    let mut done = 0;
    while done < len {
        let n = (len - done).min(MIB) as usize;
        dev.write_all_at(&block[..n], off + done).map_err(err("erasing"))?;
        done += n as u64;
    }
    Ok(())
}

// ---- is it still the drive that was chosen ------------------------------------------------------------------

/// How the steps below reach a drive. A name such as `sda` can belong to another drive a moment after it was looked at,
/// so what counts is what the kernel says about the drive that is OPEN. A trait, so a test can swap drives in between.
trait Drives {
    fn list(&self) -> Vec<Disk>;
    fn open(&self, path: &Path, how: &OpenOptions) -> std::io::Result<File>;
    /// The kernel's number for this drive since it was plugged in (`diskseq`); never used twice. For an open partition,
    /// that of its drive.
    fn generation(&self, dev: &File) -> Result<String, String>;
    fn size(&self, dev: &File) -> Result<u64, String>;
    fn serial(&self, dev: &File, generation: &str) -> Result<String, String>;
}

struct ThisPc;
impl Drives for ThisPc {
    fn list(&self) -> Vec<Disk> {
        disks::list()
    }
    fn open(&self, path: &Path, how: &OpenOptions) -> std::io::Result<File> {
        how.open(path)
    }
    fn generation(&self, dev: &File) -> Result<String, String> {
        const BLKGETDISKSEQ: libc::c_ulong = 0x8008_1280;
        let mut n = 0u64;
        if unsafe { libc::ioctl(dev.as_raw_fd(), BLKGETDISKSEQ as libc::Ioctl, &mut n) } != 0 {
            return Err(format!("asking which drive this is: {}", std::io::Error::last_os_error()));
        }
        Ok(n.to_string())
    }
    fn size(&self, dev: &File) -> Result<u64, String> {
        blk_size(dev)
    }
    fn serial(&self, dev: &File, generation: &str) -> Result<String, String> {
        use std::os::unix::fs::MetadataExt;
        let n = dev.metadata().map_err(err("the drive"))?.rdev();
        disks::serial_of_device(libc::major(n), libc::minor(n), generation)
    }
}

/// Opens the drive for writing and makes sure that what is open is the drive that was chosen. Nothing may be written
/// through a handle that did not come from here.
fn open_drive(drives: &dyn Drives, disk: &Disk, how: &OpenOptions) -> Result<File, String> {
    let path = format!("/dev/{}", disk.id);
    let dev = drives.open(Path::new(&path), how).map_err(err(&path))?;
    let generation = drives.generation(&dev)?;
    let (size, serial) = (drives.size(&dev)?, drives.serial(&dev, &generation)?);
    if generation != disk.generation || size != disk.size || serial != disk.serial {
        return Err(format!("{path} is not the drive that was chosen any more. Nothing was written to the drive that has this name now"));
    }
    Ok(dev)
}

/// Opens a partition and makes sure that it is on the chosen drive. For a tool that needs a path: call this directly
/// before and keep the file open meanwhile, because the kernel does not give an open drive's name to another one.
fn open_partition(drives: &dyn Drives, path: &Path, disk: &Disk, how: &OpenOptions) -> Result<File, String> {
    let part = drives.open(path, how).map_err(|e| format!("{}: {e}", path.display()))?;
    if drives.generation(&part)? != disk.generation {
        return Err(format!("{} is not on the drive that was chosen any more. Nothing was written to the drive it is on now", path.display()));
    }
    Ok(part)
}

/// Where the core may write the macOS volume: a device as large as the finished partition.
pub fn volume_target(target: &Target) -> Result<PathBuf, String> {
    let part = open_partition(&ThisPc, &target.macos_dev, &target.disk, OpenOptions::new().read(true))?;
    volume_open(&part, target.layout.scratch)
}

// ---- the steps ---------------------------------------------------------------------------------------------

fn write_table(dev: &File, t: &Table) -> Result<(), String> {
    let (front, back) = t.write_bytes();
    // sector 0 is never written: it holds another system's boot code on a drive that has one
    // the front copy first and flushed before the back one: a cut between them leaves two valid copies that differ
    // only in our own entries, which `read_table_repairing` mends
    dev.write_all_at(&front[512..], 512).map_err(err("writing the partition table"))?;
    dev.sync_all().map_err(err("flushing"))?;
    dev.write_all_at(&back, (t.sectors - 33) * SECTOR).map_err(err("writing the backup partition table"))?;
    dev.sync_all().map_err(err("flushing"))?;
    reread(dev);
    Ok(())
}

fn read_table(dev: &File, sectors: u64) -> Result<Table, String> {
    let mut front = vec![0u8; 34 * 512];
    let mut back = vec![0u8; 33 * 512];
    dev.read_exact_at(&mut front, 0).map_err(err("reading the partition table"))?;
    dev.read_exact_at(&mut back, (sectors - 33) * SECTOR).map_err(err("reading the backup partition table"))?;
    Table::parse(&front, &back, sectors).map_err(|e| format!("the partition table cannot be used: {e}"))
}

/// `read_table`, and when a cut between the two writes of a change of ours left the copies different (only in our own
/// entries), the back copy is made to match the front one first. Used where a drive may hold an unfinished install.
/// Also says whether it did that, which is a write.
fn read_table_repairing(dev: &File, sectors: u64) -> Result<(Table, bool), DriveError> {
    match read_table(dev, sectors) {
        Ok(t) => Ok((t, false)),
        Err(first) => {
            let mut front = vec![0u8; 34 * 512];
            let mut back = vec![0u8; 33 * 512];
            dev.read_exact_at(&mut front, 0).map_err(err("reading the partition table")).map_err(DriveError::nothing_written)?;
            dev.read_exact_at(&mut back, (sectors - 33) * SECTOR).map_err(err("reading the backup partition table")).map_err(DriveError::nothing_written)?;
            match Table::parse_repairable(&front, &back, sectors) {
                Ok(t) => {
                    write_table(dev, &t)?;
                    Ok((read_table(dev, sectors)?, true))
                }
                Err(_) => Err(DriveError::nothing_written(first)),
            }
        }
    }
}

/// True when the first and the last megabyte of the range read as zeros.
fn zeros_at_both_ends(dev: &File, start: u64, size: u64) -> Result<bool, String> {
    let mut b = vec![0u8; MIB as usize];
    for off in [start, start + size - MIB] {
        dev.read_exact_at(&mut b, off).map_err(err("reading a partition"))?;
        if b.iter().any(|&x| x != 0) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn dev_of(disk: &str, n: u32) -> PathBuf {
    PathBuf::from(format!("/dev/{}", part_name(disk, n)))
}

/// Checks the drive is still the one that was chosen, lays out the three partitions (wiping the drive, or only adding
/// them beside what is there) and mounts the build area.
pub fn prepare(disk: &Disk, layout: Layout, place: &Place, note: Note) -> Result<Target, DriveError> {
    prepare_on(&ThisPc, disk, layout, place, note)
}

/// The last look before the first write, and the drive opened for writing. Nothing is written here.
fn open_chosen(drives: &dyn Drives, disk: &Disk, place: &Place) -> Result<(Disk, File), String> {
    let now = drives.list();
    let cur = now.into_iter().find(|d| d.id == disk.id).ok_or("the drive is no longer there")?;
    if !cur.same_as(disk) {
        return Err("the drive is not the one that was chosen (serial, size or model changed)".into());
    }
    let refusal = match place {
        Place::Whole => cur.refusal.clone(),
        Place::Beside(region) => cur.beside_refusal().or_else(|| (!cur.regions().contains(region)).then_some(Refusal::InUse)),
    };
    if let Some(r) = refusal {
        return Err(format!("the drive may not be used for this: {r:?}"));
    }
    let dev = open_drive(drives, disk, OpenOptions::new().read(true).write(true).custom_flags_excl())?;
    Ok((cur, dev))
}

fn prepare_on(drives: &dyn Drives, disk: &Disk, layout: Layout, place: &Place, note: Note) -> Result<Target, DriveError> {
    let size = disk.size;
    // the last look before anything is written: a place that is too small must not cost anybody the drive's contents
    let (room, need) = match place {
        Place::Whole => (size, space_needed(true)),
        Place::Beside(region) => (region.size, space_needed(false)),
    };
    let laid_out = layout.esp + layout.macos + if *place == Place::Whole { 4 * MIB } else { 0 };
    if room < need || room < laid_out || layout.macos < MACOS_MIN || layout.scratch < SCRATCH_MIN {
        return Err(DriveError::nothing_written(format!("there is not enough room: macOS needs {}, and there are {}. Nothing was changed", room_text(*place == Place::Whole), human_size(room))));
    }
    let (cur, dev) = open_chosen(drives, disk, place).map_err(DriveError::nothing_written)?;
    let r = random(64).map_err(DriveError::nothing_written)?;
    let unique: [[u8; 16]; 3] = [r[0..16].try_into().unwrap(), r[16..32].try_into().unwrap(), r[32..48].try_into().unwrap()];
    let numbers = match place {
        Place::Whole => {
            // a drive with data is allowed after the confirmation: what identifies its old contents goes first, so no
            // stale file system or table is ever found again in the new layout
            note(&format!("erasing the partition table and signatures of {} partitions", cur.parts.len()));
            // an installation of ours that goes with the drive's old contents takes its firmware entry with it
            let old = partitions_in(&dev, size / SECTOR);
            for p in &cur.parts {
                zero(&dev, p.start, p.size.min(4 * MIB))?;
                if p.size > 68 * MIB {
                    zero(&dev, p.start + 64 * MIB, MIB)?; // Btrfs keeps a second superblock here
                }
                if p.size > 8 * MIB {
                    zero(&dev, p.start + p.size - MIB, MIB)?;
                }
            }
            zero(&dev, 0, 4 * MIB)?;
            zero(&dev, size - 4 * MIB, 4 * MIB)?;
            dev.sync_all().map_err(err("flushing"))?;
            forget_entries(&old, note);
            note("creating the partitions");
            let parts = layout_parts(size / SECTOR, &layout, unique, false);
            write_gpt(&dev, size / SECTOR, &parts, r[48..64].try_into().unwrap())?;
            [1, 2, 3]
        }
        Place::Beside(region) => {
            note(&format!("adding three partitions in {} of free room; the {} existing ones are not touched", human_size(region.size), cur.parts.len() - region.partition.map_or(0, |_| 1)));
            let (before, mended) = read_table_repairing(&dev, size / SECTOR)?;
            // up to the new table nothing is written but that repair
            let refused = |text: String| DriveError { text, written: mended };
            let mut t = before.clone();
            let mut replaced = vec![];
            if let Some(n) = region.partition {
                // an empty partition the person chose to use: it must still be exactly that, and empty
                let e = before.used().into_iter().find(|e| e.number == n).ok_or_else(|| refused("the empty partition is gone".into()))?;
                if e.first * SECTOR != region.start || (e.last + 1 - e.first) * SECTOR != region.size || KEEP_TYPES.contains(&e.kind.as_str()) || !zeros_at_both_ends(&dev, region.start, region.size).map_err(refused)? {
                    return Err(refused("the partition that was to be replaced is not empty any more".into()));
                }
                t.remove(n);
                replaced.push(n);
            }
            let first = region.start / SECTOR;
            let parts = layout_in(first, first + region.size / SECTOR - 1, &layout, unique, false);
            let mut nums = [0u32; 3];
            for (i, p) in parts.iter().enumerate() {
                nums[i] = t.add(p).map_err(refused)?;
            }
            // nothing is written unless every old entry is still there, byte for byte
            if !gpt::others_unchanged(&before, &t, &replaced, &nums) {
                return Err(refused("the new table would change an existing partition, so it was not written".into()));
            }
            write_table(&dev, &t)?;
            // read back what the drive holds: the old entries must be untouched
            let after = read_table(&dev, size / SECTOR)?;
            if !gpt::others_unchanged(&before, &after, &replaced, &nums) {
                return Err("an existing partition changed while the new ones were added. Stopping".into());
            }
            nums
        }
    };
    let parts = match place {
        Place::Whole => layout_parts(size / SECTOR, &layout, unique, false),
        Place::Beside(region) => layout_in(region.start / SECTOR, region.start / SECTOR + region.size / SECTOR - 1, &layout, unique, false),
    };
    for (n, p) in numbers.iter().zip(&parts) {
        let node = dev_of(&disk.id, *n);
        wait_for(&node)?;
        let f = open_partition(drives, &node, disk, OpenOptions::new().read(true))?;
        let want = (p.last - p.first + 1) * SECTOR;
        if blk_size(&f)? != want {
            return Err(format!("{} is not the size it was made", node.display()).into());
        }
    }

    // What is left on the build area of whatever was there before goes: an old record would be taken for this one's.
    // The record's place is behind the file system, which is made that much smaller.
    let build = (parts[2].first * SECTOR, (parts[2].last + 1 - parts[2].first) * SECTOR);
    give_back(&dev, build, note);
    zero(&dev, build.0, 4 * MIB)?;
    zero(&dev, build.0 + build.1 - record::AREA, record::AREA)?;
    dev.sync_all().map_err(err("flushing"))?;
    let table = read_table(&dev, size / SECTOR)?;
    let mut target = Target { disk: disk.clone(), layout, work: WORK.into(), esp_dev: dev_of(&disk.id, numbers[0]), macos_dev: dev_of(&disk.id, numbers[1]), place: place.clone(), numbers, unique, build, tables: Default::default() };
    target.tables = [record::table_sum(&table), record::table_sum(&final_table(&target, &table)?)];
    // the drive is let go of here: a partition cannot be mounted while the whole drive is held exclusively
    drop(dev);
    note("making the build area");
    let node = dev_of(&disk.id, numbers[2]);
    let held = open_partition(drives, &node, disk, OpenOptions::new().read(true))?;
    let kib = (build.1 - record::AREA) / 1024;
    run("mke2fs", &["-q", "-t", "ext4", "-m", "0", "-E", "nodiscard,lazy_itable_init=1,lazy_journal_init=1", "-F", &node.display().to_string(), &format!("{kib}k")])?;
    mount_work(&node)?;
    drop(held);
    // The boot partition is made now, not at the end: the installer's log goes there while it works. Written through at
    // once (flush), so a PC that goes off without warning leaves the log up to its last seconds.
    note("making the boot partition (the log of this installation is kept on it)");
    let held = open_partition(drives, &target.esp_dev, disk, OpenOptions::new().read(true))?;
    run("mkfs.vfat", &["-n", "EFI", &target.esp_dev.display().to_string()])?;
    mount_esp(&target.esp_dev)?;
    drop(held);
    fs::create_dir_all(Path::new(ESP_MNT).join(LOG_DIR)).map_err(err("the log folder"))?;
    Ok(target)
}

/// The build area is readable by whoever has the drive: nothing personal belongs in it (the account is in RAM).
fn mount_work(node: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(WORK).map_err(err(WORK))?;
    // with discard: what the build deletes is given back to the drive (and, in a test VM, to the host)
    run("mount", &["-t", "ext4", "-o", "noatime,nodev,nosuid,discard", &node.display().to_string(), WORK])?;
    fs::set_permissions(WORK, fs::Permissions::from_mode(0o700)).map_err(err("the build area"))?;
    for d in ["cache", "out", "tmp"] {
        fs::create_dir_all(Path::new(WORK).join(d)).map_err(err("the build area"))?;
    }
    Ok(())
}

fn mount_esp(node: &Path) -> Result<(), String> {
    fs::create_dir_all(ESP_MNT).map_err(err(ESP_MNT))?;
    run("mount", &["-t", "vfat", "-o", "nodev,nosuid,noexec,flush", &node.display().to_string(), ESP_MNT])
}

// ---- carrying an unfinished installation on ---------------------------------------------------------------

/// Writes the record beside the one before it, through the drive (its partition is mounted), and flushes it.
pub fn write_record(target: &Target, r: &Record, counter: u64) -> Result<(), String> {
    write_record_on(&ThisPc, target, r, counter)
}
fn write_record_on(drives: &dyn Drives, target: &Target, r: &Record, counter: u64) -> Result<(), String> {
    let (at, bytes) = r.slot(counter)?;
    let dev = open_drive(drives, &target.disk, OpenOptions::new().read(true).write(true))?;
    dev.write_all_at(&bytes, target.build.0 + target.build.1 - record::AREA + at).map_err(err("the notes about this installation"))?;
    dev.sync_data().map_err(err("flushing"))
}

/// What an unfinished installation on `disk` wrote down about itself, whether or not it may be carried on. Reads only.
pub fn read_record(disk: &Disk) -> Option<(Record, u64, Table)> {
    let dev = open_drive(&ThisPc, disk, OpenOptions::new().read(true)).ok()?;
    record_on(&dev, disk)
}
fn record_on(dev: &File, disk: &Disk) -> Option<(Record, u64, Table)> {
    // the build area while it is in the table; after that the same bytes are the end of the macOS partition
    let last = &disk.parts[*disk.unfinished_parts()?.last()?];
    let mut area = vec![0u8; 2 * record::SLOT];
    dev.read_exact_at(&mut area, (last.start + last.size).checked_sub(record::AREA)?).ok()?;
    let (r, counter) = Record::read(&area)?;
    let sectors = disk.size / SECTOR;
    // the two copies may differ, when the cut came between writing them
    let t = read_table(dev, sectors).ok().or_else(|| {
        let (mut front, mut back) = (vec![0u8; 34 * 512], vec![0u8; 33 * 512]);
        dev.read_exact_at(&mut front, 0).ok()?;
        dev.read_exact_at(&mut back, (sectors - 33) * SECTOR).ok()?;
        Table::parse_repairable(&front, &back, sectors).ok()
    })?;
    Some((r, counter, t))
}

/// Takes the drive of an unfinished installation up again: the same partitions, nothing erased. Everything the record is
/// checked against is read again through the drive that is then opened for writing.
pub fn reopen(disk: &Disk, expected: &Record, installer: &str, note: Note) -> Result<Target, String> {
    // what a crashed installer left running or mounted
    end_leftover_engine(note);
    release_build_area();
    let (cur, dev) = open_unfinished(&ThisPc, disk)?;
    let (r, _, _) = record_on(&dev, &cur).ok_or("the notes about how far it got cannot be read any more")?;
    let (table, mended) = read_table_repairing(&dev, disk.size / SECTOR).map_err(|e| e.text)?;
    if mended {
        note("the two copies of the partition table differed after the cut: the second one was made to match");
    }
    if r != *expected {
        return Err("the drive changed since it was looked at".into());
    }
    r.check(&cur, &table, installer, BUILD).map_err(|w| w.text().to_string())?;
    let target = target_of(disk, &r, &table)?;
    drop(dev);
    if table.used().iter().any(|e| e.unique == target.unique[2]) {
        let node = dev_of(&disk.id, target.numbers[2]);
        let held = open_partition(&ThisPc, &node, disk, OpenOptions::new().read(true))?;
        mount_work(&node).map_err(|e| format!("the build area cannot be opened: {e}"))?;
        drop(held);
    } else if !r.finishing {
        return Err("the build area is gone".into());
    }
    let held = open_partition(&ThisPc, &target.esp_dev, disk, OpenOptions::new().read(true))?;
    mount_esp(&target.esp_dev).map_err(|e| format!("the boot partition cannot be opened: {e}"))?;
    drop(held);
    Ok(target)
}

/// The target as it was when the record was made, and the table still says the same.
fn target_of(disk: &Disk, r: &Record, table: &Table) -> Result<Target, String> {
    let used = table.used();
    let find = |i: usize| used.iter().find(|e| e.unique == r.unique[i] && e.number == r.numbers[i]);
    let (Some(_), Some(mac)) = (find(0), find(1)) else { return Err("the boot or macOS partition is not in the table any more".into()) };
    let build = (mac.first * SECTOR + r.layout.macos - r.layout.scratch, r.layout.scratch);
    if find(2).is_some_and(|b| (b.first * SECTOR, (b.last + 1 - b.first) * SECTOR) != build) {
        return Err("the build area is not where it was".into());
    }
    let mut target = Target { disk: disk.clone(), layout: r.layout, work: WORK.into(), esp_dev: dev_of(&disk.id, r.numbers[0]), macos_dev: dev_of(&disk.id, r.numbers[1]), place: r.place.clone(), numbers: r.numbers, unique: r.unique, build, tables: Default::default() };
    let now = record::table_sum(table);
    let last = if find(2).is_some() { record::table_sum(&final_table(&target, table)?) } else { now.clone() };
    target.tables = [now, last];
    Ok(target)
}

/// An engine whose installer crashed would go on writing beside the new one.
fn end_leftover_engine(note: Note) {
    let running = || -> Vec<i32> {
        let dir = fs::read_dir("/proc").into_iter().flatten().flatten();
        dir.filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, fs::read_link(e.path().join("exe")).ok()?))).filter(|(_, exe)| matches!(exe.file_name().and_then(|n| n.to_str()), Some("anathema-core" | "m27aot"))).map(|(pid, _)| pid).collect()
    };
    for attempt in 0..50 {
        let pids = running();
        if pids.is_empty() {
            return;
        }
        if attempt == 0 {
            note(&format!("ending {} programs a crashed installer left running", pids.len()));
        }
        for p in pids {
            unsafe { libc::kill(p, libc::SIGKILL) };
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Gives up the build area of an installation that was stopped: its mounts. Safe to call when there is
/// nothing to release.
pub fn release_build_area() {
    let _ = dm(DM_DEV_REMOVE, DM_VOLUME, &[]);
    if mount_of(ESP_MNT).is_some() {
        let _ = run("umount", &[ESP_MNT]).or_else(|_| run("umount", &["-l", ESP_MNT]));
    }
    if mount_of(WORK).is_some() {
        let _ = run("umount", &[WORK]).or_else(|_| run("umount", &["-l", WORK]));
    }
}

fn mount_of(place: &str) -> Option<String> {
    fs::read_to_string("/proc/mounts").unwrap_or_default().lines().map(|l| l.split(' ').collect::<Vec<_>>()).filter(|l| l.get(1) == Some(&place)).last().map(|l| l[0].to_string())
}

/// True when the build area that is open right now lives on a partition of this drive.
fn build_area_is_on(disk: &str) -> bool {
    mount_of(WORK).is_some_and(|d| slave_is_on(d.trim_start_matches("/dev/"), disk))
}

/// `nvme0n1p3` and `sda3` are on `nvme0n1` and `sda`, but `sdaa3` is not on `sda`.
fn slave_is_on(slave: &str, disk: &str) -> bool {
    slave.strip_prefix(disk).is_some_and(|r| {
        let r = r.strip_prefix('p').unwrap_or(r);
        !r.is_empty() && r.chars().all(|c| c.is_ascii_digit())
    })
}

/// Menu 9 of the text installer: erase a drive that holds nothing but an unfinished installation of ours. It is looked at
/// again right before anything is written, and anything that is not exactly that is refused.
pub fn erase_unfinished(disk: &Disk, note: Note) -> Result<(), DriveError> {
    end_leftover_engine(note);
    erase_unfinished_on(&ThisPc, disk, note)
}

/// Looks at a drive with an unfinished installation again and opens it for writing. Nothing is written here.
fn open_unfinished(drives: &dyn Drives, disk: &Disk) -> Result<(Disk, File), String> {
    // Looked at first with the build area as it is: only a drive that really is an unfinished installation of ours has
    // it let go of, so a refusal here leaves a failed installation able to retry.
    {
        let first = drives.list();
        let cur = first.iter().find(|d| d.id == disk.id).ok_or("the drive is no longer there")?;
        if !cur.same_as(disk) || !matches!(cur.refusal, None | Some(crate::model::Refusal::InUse)) || !(cur.is_unfinished() || cur.unfinished_parts().is_some()) {
            return Err("the drive no longer holds an unfinished installation. Nothing was changed".into());
        }
    }
    // only the build area of THIS drive is let go of: a failed installation on another drive keeps its own
    if build_area_is_on(&disk.id) {
        release_build_area();
    }
    let now = drives.list();
    let cur = now.into_iter().find(|d| d.id == disk.id).ok_or("the drive is no longer there")?;
    if !cur.same_as(disk) {
        return Err("the drive is not the one that was chosen (serial, size or model changed)".into());
    }
    if let Some(r) = &cur.refusal {
        return Err(format!("the drive may not be used: {r:?}"));
    }
    if !cur.is_unfinished() && cur.unfinished_parts().is_none() {
        return Err("the drive no longer holds an unfinished installation".into());
    }
    let dev = open_drive(drives, disk, OpenOptions::new().read(true).write(true).custom_flags_excl())?;
    Ok((cur, dev))
}

fn erase_unfinished_on(drives: &dyn Drives, disk: &Disk, note: Note) -> Result<(), DriveError> {
    let (cur, dev) = open_unfinished(drives, disk).map_err(DriveError::nothing_written)?;
    let size = disk.size;
    if !cur.is_unfinished() {
        // stopped beside other things: only our own three entries go, the rest of the table is written back as it was
        let triple = cur.unfinished_parts().ok_or_else(|| DriveError::nothing_written("the drive no longer holds an unfinished installation"))?;
        let (before, mended) = read_table_repairing(&dev, size / SECTOR)?;
        // up to the erasing nothing is written but that repair
        let refused = |text: &str| DriveError { text: text.into(), written: mended };
        let mut t = before.clone();
        let (mut gone, mut gone_ids) = (vec![], vec![]);
        for &i in &triple {
            let p = &cur.parts[i];
            let e = before.used().into_iter().find(|e| e.number == p.number).ok_or_else(|| refused("one of our partitions is not in the table any more"))?;
            if e.first * SECTOR != p.start || (e.last + 1 - e.first) * SECTOR != p.size || !(e.name == p.name) {
                return Err(refused("a partition is not what it was a moment ago, so nothing was erased"));
            }
            gone.push((e.number, p.start, p.size));
            gone_ids.push(e.unique);
        }
        // the new table is made and judged before anything is erased
        let numbers: Vec<u32> = gone.iter().map(|g| g.0).collect();
        for n in &numbers {
            t.remove(*n);
        }
        if !gpt::others_unchanged(&before, &t, &numbers, &[]) {
            return Err(refused("removing them would change another partition, so nothing was erased"));
        }
        note(&format!("removing the unfinished installation on {} ({} partitions); the other {} are not touched", disk.model, triple.len(), cur.parts.len() - triple.len()));
        for (_, start, len) in &gone {
            give_back(&dev, (*start, *len), note);
            zero(&dev, *start, (*len).min(4 * MIB))?;
            if *len > 8 * MIB {
                zero(&dev, start + len - MIB, MIB)?;
            }
        }
        dev.sync_all().map_err(err("flushing"))?;
        write_table(&dev, &t)?;
        let after = read_table(&dev, size / SECTOR)?;
        if !gpt::others_unchanged(&before, &after, &numbers, &[]) || after.used().len() + numbers.len() != before.used().len() {
            return Err("another partition changed while ours were removed. Stopping".into());
        }
        reread(&dev);
        unsafe { libc::sync() };
        forget_entries(&gone_ids, note);
        note("the unfinished installation is gone; the room is free again");
        return Ok(());
    }
    note(&format!("erasing the unfinished installation on {} ({} partitions)", disk.model, cur.parts.len()));
    let old = partitions_in(&dev, size / SECTOR);
    for p in &cur.parts {
        give_back(&dev, (p.start, p.size), note);
        zero(&dev, p.start, p.size.min(4 * MIB))?;
        if p.size > 8 * MIB {
            zero(&dev, p.start + p.size - MIB, MIB)?;
        }
    }
    zero(&dev, 0, 4 * MIB)?;
    zero(&dev, size - 4 * MIB, 4 * MIB)?;
    // what is left of the build area would look like someone's data the next time the drive is listed
    for at in disks::places_between(size) {
        zero(&dev, at, MIB)?;
    }
    dev.sync_all().map_err(err("flushing"))?;
    reread(&dev);
    unsafe { libc::sync() };
    forget_entries(&old, note);
    note("the drive is blank again");
    Ok(())
}

trait Excl {
    fn custom_flags_excl(&mut self) -> &mut Self;
}
impl Excl for OpenOptions {
    /// O_EXCL on a block device: refused while anything has it mounted or open exclusively.
    fn custom_flags_excl(&mut self) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.custom_flags(libc::O_EXCL)
    }
}

pub fn esp_mounted() -> bool {
    mount_of(ESP_MNT).is_some()
}

/// The end of the log an interrupted installation left on the boot partition of one of this PC's drives. Looked for
/// only when asked (the debug port): partitions are mounted read-only, one at a time, and let go again.
pub fn previous_log() -> Option<String> {
    let mnt = "/run/anathema/previous";
    let _ = fs::create_dir_all(mnt);
    let mut found = None;
    for d in disks::list() {
        if d.refusal == Some(crate::model::Refusal::BootMedium) {
            continue;
        }
        let part = format!("/dev/{}", disks::part_name(&d.id, 1));
        if !Path::new(&part).exists() || run("mount", &["-t", "vfat", "-o", "ro,nodev,nosuid,noexec", &part, mnt]).is_err() {
            continue;
        }
        let dir = Path::new(mnt).join(LOG_DIR);
        let mut text = String::new();
        // the installer's own log last: it is what a reader wants the end of
        for name in ["kernel.log", "installer.log"] {
            if let Ok(bytes) = fs::read(dir.join(name)) {
                let tail = &bytes[bytes.len().saturating_sub(96 * 1024)..];
                text.push_str(&format!("==== {name} on {} ({} bytes, the end of it) ====\n{}\n", d.model, bytes.len(), String::from_utf8_lossy(tail)));
            }
        }
        let _ = run("umount", &[mnt]);
        if !text.is_empty() {
            found = Some(text);
            break;
        }
    }
    found
}

/// Where the installer's USB drive is mounted for a moment while a log is copied onto it.
const STICK_MNT: &str = "/run/anathema/stick";

/// The partition of the installer's own USB drive that carries the label ANATHEMA, if the PC was started from one.
fn stick_partition() -> Option<PathBuf> {
    let boot = fs::read_to_string("/run/anathema/boot-disk").ok()?.trim().to_string();
    if boot.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = fs::read_dir(format!("/sys/block/{boot}")).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(&boot)).collect();
    parts.sort();
    parts.into_iter().map(|n| PathBuf::from(format!("/dev/{n}"))).find(|p| File::open(p).map(|f| disks::probe(&f, 0)).is_ok_and(|(fs, label)| fs == "FAT32" && label == "ANATHEMA"))
}

/// Copies the log to `logs/` on the installer's USB drive, one file per call, named by time and reason. The text is
/// already free of passwords. The stick is mounted only for this and let go of again.
pub fn save_log(reason: &str, text: &str) -> Result<String, String> {
    let part = stick_partition().ok_or("this PC was not started from the installer's USB drive")?;
    fs::create_dir_all(STICK_MNT).map_err(err(STICK_MNT))?;
    run("mount", &["-t", "vfat", "-o", "rw,nodev,nosuid,noexec,flush", &part.display().to_string(), STICK_MNT]).map_err(|e| format!("the USB drive cannot be written to ({e})"))?;
    let result = (|| -> Result<String, String> {
        let dir = Path::new(STICK_MNT).join("logs");
        fs::create_dir_all(&dir).map_err(err("the logs folder"))?;
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let name = log_file_name(secs, reason);
        let file = File::create(dir.join(&name)).map_err(err("the log file"))?;
        std::io::Write::write_all(&mut &file, text.as_bytes()).map_err(err("the log file"))?;
        file.sync_all().map_err(err("the log file"))?;
        Ok(name)
    })();
    unsafe { libc::sync() };
    let _ = run("umount", &[STICK_MNT]);
    result
}

pub fn scratch_used() -> u64 {
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    let p = std::ffi::CString::new(WORK).unwrap();
    if unsafe { libc::statvfs(p.as_ptr(), &mut s) } != 0 {
        return 0;
    }
    (s.f_blocks - s.f_bfree) as u64 * s.f_frsize as u64
}

fn copy_tree(from: &Path, to: &Path) -> Result<u64, String> {
    let mut n = 0;
    fs::create_dir_all(to).map_err(err("the boot partition"))?;
    for e in fs::read_dir(from).map_err(err("the boot files"))?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            n += copy_tree(&src, &dst)?;
        } else {
            n += fs::copy(&src, &dst).map_err(|e| format!("copying {}: {e}", src.display()))?;
        }
    }
    Ok(n)
}

/// Puts the core's finished `out` onto the drive: the macOS volume, then the boot partition.
pub fn write_system(target: &Target, out: &Path, progress: &(dyn Fn(u64, u64) + Sync), note: Note) -> Result<(), String> {
    // what the core built must hang together before any of it goes on the drive
    let uuid = fs::read_to_string(out.join("volume-uuid")).map_err(err("the volume's id"))?.trim().to_string();
    let tree = out.join("esp");
    let args = fs::read_to_string(tree.join("anathema/xargs.txt")).map_err(err("the boot arguments"))?;
    if uuid.len() != 36 || !args.split_whitespace().any(|a| a == format!("boot-uuid={uuid}")) {
        return Err("the boot files do not name the volume that was built".into());
    }
    for f in ["EFI/BOOT/BOOTX64.EFI", "anathema/xkernel", "anathema/xkc.bin"] {
        if fs::metadata(tree.join(f)).map(|m| m.len()).unwrap_or(0) == 0 {
            return Err(format!("the boot files are incomplete: {f} is missing"));
        }
    }
    if out.join("apfs.img").exists() {
        // a core that built an image: it is moved onto the partition here
        let used: u64 = fs::read_to_string(out.join("apfs.used")).map_err(err("the volume's size"))?.trim().parse().map_err(err("the volume's size"))?;
        // opened for writing too: each piece is cut out of the image once it is safely on the drive
        let image = OpenOptions::new().read(true).write(true).open(out.join("apfs.img")).map_err(err("the volume"))?;
        let dst = open_partition(&ThisPc, &target.macos_dev, &target.disk, OpenOptions::new().read(true).write(true))?;
        let room = blk_size(&dst)?;
        if used == 0 || used > room || image.metadata().map(|m| m.len()).unwrap_or(0) < used {
            return Err(format!("the volume ({used} bytes) does not fit its partition ({room} bytes)"));
        }
        note(&format!("copying {} to {}", human_size(used), target.macos_dev.display()));
        // No second pass over 27 GB, and no second copy of it on the drive: the image is moved, not doubled. Each
        // chunk is written; every sixteenth (and the first and last) is flushed, read back from the drive itself and
        // compared; then the chunk is punched out of the image, which gives its room in the build area back.
        let chunk = 16 * MIB as usize;
        let (mut buf, mut check) = (vec![0u8; chunk], vec![0u8; chunk]);
        let blocks = used.div_ceil(chunk as u64);
        let mut checked = 0u64;
        for b in 0..blocks {
            let off = b * chunk as u64;
            let n = (used - off).min(chunk as u64) as usize;
            image.read_exact_at(&mut buf[..n], off).map_err(err("reading the volume"))?;
            dst.write_all_at(&buf[..n], off).map_err(err("writing the volume"))?;
            if b % 16 == 0 || b + 1 == blocks {
                dst.sync_data().map_err(err("flushing the volume"))?;
                // forget the cached copy, so the read really comes from the drive
                unsafe { libc::posix_fadvise(dst.as_raw_fd(), off as libc::off_t, n as libc::off_t, libc::POSIX_FADV_DONTNEED) };
                dst.read_exact_at(&mut check[..n], off).map_err(err("reading the drive back"))?;
                if buf[..n] != check[..n] {
                    return Err(format!("the drive did not keep what was written to it (at byte {off})"));
                }
                checked += 1;
                // everything before this point is on the drive: the image may let go of it
                unsafe { libc::fallocate(image.as_raw_fd(), libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE, 0, (off + n as u64) as libc::off_t) };
            }
            progress(off + n as u64, used);
        }
        dst.sync_all().map_err(err("flushing the volume"))?;
        note(&format!("the volume is on the drive; {checked} of its {blocks} pieces were read back and match"));
    } else {
        // the core wrote the volume onto the partition itself (build --target) and read samples of it back; here it
        // is only checked that an APFS container really starts there, through the device it was written to: the
        // partition's own page cache may still hold what was there before
        let dst = File::open(volume_target(target)?).map_err(err("the macOS volume"))?;
        let mut head = [0u8; 4096];
        dst.read_exact_at(&mut head, 0).map_err(err("reading the macOS partition"))?;
        if &head[32..36] != b"NXSB" {
            return Err("the macOS volume is not on its partition".into());
        }
        note(&format!("the volume is on {} (written there by the core)", target.macos_dev.display()));
        progress(1, 1);
    }

    note("writing the boot partition");
    if !esp_mounted() {
        // an installation that is carried on after the installer was started again: the partition is there already
        fs::create_dir_all(ESP_MNT).map_err(err(ESP_MNT))?;
        let _held = open_partition(&ThisPc, &target.esp_dev, &target.disk, OpenOptions::new().read(true))?;
        run("mount", &["-t", "vfat", "-o", "nodev,nosuid,noexec,flush", &target.esp_dev.display().to_string(), ESP_MNT])?;
    }
    let mnt = ESP_MNT;
    // The loader does not get its name here. A firmware starts `\EFI\BOOT\BOOTX64.EFI` from any FAT partition it can
    // read, whatever the partition table calls it: with the loader in place and the table not yet final, a PC that
    // lost power in those seconds started the macOS kernel, which then waited for a root device for ever (seen in
    // QEMU, 2026-12-19). So the loader's folder waits under another name, and `finish` gives it its real one as the
    // very last step, after the final partition table is on the drive.
    let efi = Path::new(mnt).join("EFI");
    if efi.exists() {
        fs::remove_dir_all(&efi).map_err(err("an earlier loader on the boot partition"))?;
    }
    let data = copy_tree(&tree.join("anathema"), &Path::new(mnt).join("anathema"))?;
    unsafe { libc::sync() };
    let bytes = data + copy_tree(&tree.join("EFI"), &Path::new(mnt).join("anathema").join(LOADER_PENDING))?;
    unsafe { libc::sync() };
    // with another system in this PC the loader goes to its own path: a firmware makes an entry of its own for a drive
    // that has a file at the removable path, and many put that entry first
    let other = scan(&target.disk, &target.place);
    // the boot entries, minutes from now, have to fit the files written here
    *BESIDE.lock().unwrap() = Some((target.unique[0], other.clone()));
    if !matches!(other, Scan::None) {
        // the loader moves beside the menu; the menu takes the removable path and has the person's choice
        let pending = Path::new(mnt).join("anathema").join(LOADER_PENDING);
        let menu = menu_program()?;
        fs::create_dir_all(pending.join("Anathema")).map_err(err("the loader's folder"))?;
        fs::rename(pending.join("BOOT/BOOTX64.EFI"), pending.join("Anathema/BOOTX64.EFI")).map_err(err("placing the loader"))?;
        fs::write(pending.join("Anathema/menu.efi"), &menu).map_err(err("placing the start menu"))?;
        fs::write(pending.join("BOOT/BOOTX64.EFI"), &menu).map_err(err("placing the start menu"))?;
        for folder in ["BOOT", "Anathema"] {
            fs::write(pending.join(folder).join(crate::bootmove::HIDE_FROM_OPENCORE), "Disabled").map_err(err("placing the start menu"))?;
        }
        let settings = match &other {
            Scan::Named(o) => crate::bootmove::settings(&o.loader, &o.name, *CHOSEN.lock().unwrap() == Start::MacOs),
            Scan::Unclear(on, old) => crate::bootmove::unread_settings(on, *old, *CHOSEN.lock().unwrap() == Start::MacOs),
            Scan::None => unreachable!(),
        };
        fs::write(Path::new(mnt).join("anathema/start.cfg"), settings).map_err(err("the start menu's settings"))?;
        unsafe { libc::sync() };
        note("another system is in this PC: the start menu is in place of the loader, and starts what was chosen");
    }
    note(&format!("boot files written: {} (the loader is not named yet)", human_size(bytes)));
    Ok(())
}

/// The last step of an installation: the loader's folder gets the name a firmware looks for. Before this the drive
/// starts nothing; after it everything it needs is there. True: the start menu is in the loader's place.
fn name_loader(drives: &dyn Drives, target: &Target, note: Note) -> Result<bool, String> {
    wait_for(&target.esp_dev)?;
    fs::create_dir_all(ESP_MNT).map_err(err(ESP_MNT))?;
    let held = open_partition(drives, &target.esp_dev, &target.disk, OpenOptions::new().read(true))?;
    run("mount", &["-t", "vfat", "-o", "nodev,nosuid,noexec,flush", &target.esp_dev.display().to_string(), ESP_MNT])?;
    drop(held);
    let r = place_loader(Path::new(ESP_MNT));
    let u = run("umount", &[ESP_MNT]).or_else(|_| run("umount", &["-l", ESP_MNT]));
    unsafe { libc::sync() };
    let menu = r?;
    u?;
    note("the loader is in place: the drive can start macOS now");
    Ok(menu)
}

/// Copied and flushed, and only then is the waiting copy taken away. Linux's FAT writes a renamed folder's new entry
/// without its place first and takes the old name away before it fills that in: a cut between the two (0.2 s, seen in
/// QEMU) left the loader under no name at all. Now a cut anywhere leaves the waiting copy whole, and this starts over.
fn place_loader(esp: &Path) -> Result<bool, String> {
    let (pending, efi) = (esp.join("anathema").join(LOADER_PENDING), esp.join("EFI"));
    if pending.exists() {
        if efi.exists() {
            fs::remove_dir_all(&efi).map_err(err("a half-written loader"))?;
        }
        copy_tree(&pending, &efi).map_err(|e| format!("naming the loader: {e}"))?;
        unsafe { libc::sync() };
    }
    if !["BOOT/BOOTX64.EFI", "Anathema/BOOTX64.EFI"].iter().any(|f| fs::metadata(efi.join(f)).is_ok_and(|m| m.len() > 0)) {
        return Err("the loader is not on the boot partition".to_string());
    }
    // out of the way in one go: half a waiting copy would be taken for a whole one. What is left under this name is not
    // needed by anything, so failing to delete it is no failure
    let placed = esp.join("anathema/loader-placed");
    let _ = fs::remove_dir_all(&placed);
    if pending.exists() {
        fs::rename(&pending, &placed).map_err(err("the loader's waiting copy"))?;
        unsafe { libc::sync() };
        let _ = fs::remove_dir_all(&placed);
        unsafe { libc::sync() };
    }
    Ok(efi.join("Anathema/menu.efi").exists())
}

/// Unmounts and destroys the build area. With `login` (everything is on the drive), also gives the partitions their real
/// types, which is what makes the drive bootable: until here nothing on it claimed to be.
pub fn finish(target: &Target, login: Option<&Login>, note: Note) -> Result<(), String> {
    *BOOT_ENTRY.lock().unwrap() = None;
    *OUTCOME.lock().unwrap() = None;
    unsafe { libc::sync() };
    let mut first_error = None;
    let mut keep = |r: Result<(), String>| {
        if let Err(e) = r {
            first_error.get_or_insert(e);
        }
    };
    if esp_mounted() {
        // the log stays on the boot partition, finished or not: it is what a bug report needs
        keep(run("umount", &[ESP_MNT]).or_else(|_| run("umount", &["-l", ESP_MNT])));
    }
    if mount_of(WORK).is_some() {
        note("closing the build area");
        keep(run("umount", &[WORK]).or_else(|_| run("umount", &["-l", WORK])));
    }
    let _ = dm(DM_DEV_REMOVE, DM_VOLUME, &[]);
    let finished = finish_on(&ThisPc, target, login, note);
    match first_error {
        Some(e) => Err(e),
        None => finished,
    }
}

/// These bytes are handed back to the drive (TRIM), a gigabyte at a time: an SSD gets its spare room back, and what was
/// there is gone for good. A drive that cannot do this says so and nothing is lost by it.
fn give_back(dev: &File, (start, len): (u64, u64), note: Note) {
    const BLKDISCARD: libc::c_ulong = 0x1277;
    let mut done = 0;
    while done < len {
        let range = [start + done, GIB.min(len - done)];
        if unsafe { libc::ioctl(dev.as_raw_fd(), BLKDISCARD as libc::Ioctl, &range) } != 0 {
            return;
        }
        done += range[1];
    }
    note(&format!("{} were given back to the drive", human_size(len)));
}

/// The table as it is once the installation is finished: the same partitions with the same ids, now as what they are, and
/// macOS with the build area as its free space (the volume was made for the space of both).
fn final_table(target: &Target, now: &Table) -> Result<Table, String> {
    let ours = |i: usize| now.used().into_iter().find(|e| e.unique == target.unique[i]);
    let (Some(esp), Some(mac), Some(build)) = (ours(0), ours(1), ours(2)) else {
        return Err("the boot, macOS or build partition is not in the table any more".into());
    };
    let mut t = now.clone();
    t.retype(target.unique[0], ESP_GUID);
    t.retype(target.unique[1], APFS_GUID);
    if !t.absorb(target.unique[1], target.unique[2]) {
        return Err("the build area does not follow the macOS partition any more".into());
    }
    // only our three entries may differ from what was there: on a drive that keeps other systems, those are what matters
    if !gpt::others_unchanged(now, &t, &[esp.number, mac.number, build.number], &[]) {
        return Err("finishing would change a partition that is not ours, so the table was not written".into());
    }
    Ok(t)
}

/// The part of `finish` that writes to the drive. Since `prepare` the drive was let go of and hours have passed: it is
/// opened by name once more, so it is made sure once more that this is the same one.
fn finish_on(drives: &dyn Drives, target: &Target, login: Option<&Login>, note: Note) -> Result<(), String> {
    let mut first_error = None;
    let mut keep = |r: Result<(), String>| {
        if let Err(e) = r {
            first_error.get_or_insert(e);
        }
    };
    let dev = open_drive(drives, &target.disk, OpenOptions::new().read(true).write(true)).map_err(|e| format!("the drive changed while it was being installed to: {e}"))?;
    let sectors = target.disk.size / SECTOR;
    let (before, _) = read_table_repairing(&dev, sectors).map_err(|e| e.text)?;
    let ours = |i: usize| before.used().into_iter().find(|e| e.unique == target.unique[i]);
    let (start, len) = target.build;
    let record = (start + len - record::AREA, record::AREA);
    let Some(login) = login else {
        if ours(2).is_none() {
            return Err("the build area's partition is not in the table any more".into());
        }
        give_back(&dev, target.build, note);
        // nothing there looks like a file system or an installation that could be carried on
        keep(zero(&dev, start, 4 * MIB).and_then(|_| zero(&dev, record.0, record.1)).and_then(|_| dev.sync_all().map_err(err("flushing"))));
        let _ = dev.sync_all();
        unsafe { libc::sync() };
        return first_error.map_or(Ok(()), Err);
    };
    {
        note("marking the drive bootable");
        let (Some(esp), Some(mac)) = (ours(0), ours(1)) else {
            return Err("the boot or macOS partition is not in the table any more".into());
        };
        let written = if ours(2).is_none() && esp.kind == ESP_GUID && mac.kind == APFS_GUID && (mac.last + 1) * SECTOR == start + len {
            // carried on after a cut that came later than this
            Ok(())
        } else {
            let table = final_table(target, &before)?;
            write_table(&dev, &table).and_then(|_| {
                let after = read_table(&dev, sectors)?;
                if gpt::others_unchanged(&before, &after, &target.numbers, &[]) { Ok(()) } else { Err("another partition changed while finishing".to_string()) }
            })
        };
        let _ = dev.sync_all();
        unsafe { libc::sync() };
        // The build area is emptied only now that nothing needs it any more. Before this was the other way round: a cut (or
        // a table that could not be written) between the two left neither the build area nor a drive that starts.
        if written.is_ok() {
            // (all but the record at its end: while it is there, a cut from here on can still be mended)
            give_back(&dev, (start, len - record::AREA), note);
            // a few megabytes at the front, so nothing there looks like a file system
            keep(zero(&dev, start, 4 * MIB).and_then(|_| dev.sync_all().map_err(err("flushing"))));
        }
        // Only a drive whose final table is written and flushed gets a loader a firmware can find. The password goes in
        // right before that and no earlier: from then on this is a finished installation, which has it like any other.
        let macos = mac.first * SECTOR;
        let named = if written.is_ok() {
            let r = login.put(&dev, macos).and_then(|_| name_loader(drives, target, note));
            if r.is_err() {
                let _ = login.take_back(&dev, macos);
            }
            r
        } else {
            Ok(false)
        };
        let loader_in_place = written.is_ok() && named.is_ok();
        let menu = *named.as_ref().unwrap_or(&false);
        if loader_in_place {
            keep(zero(&dev, record.0, record.1).and_then(|_| dev.sync_all().map_err(err("flushing"))));
        }
        keep(written);
        keep(named.map(|_| ()));
        // the boot entry comes last, and only for a drive that can start: it is the one thing outside this drive
        if loader_in_place && target.disk.bus != Bus::Usb {
            boot_next(target, &esp, menu, note);
        }
    }
    let _ = dev.sync_all();
    unsafe { libc::sync() };
    match first_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

const EFIVARS: &str = "/sys/firmware/efi/efivars";

/// What the last finished installation told the firmware (for the Done screen, which has to say what is true).
static BOOT_ENTRY: std::sync::Mutex<Option<BootEntry>> = std::sync::Mutex::new(None);

pub fn last_boot_entry() -> Option<BootEntry> {
    BOOT_ENTRY.lock().unwrap().clone()
}

/// The unique ids of the partitions in a drive's table, as far as it can be read (a drive without one has none).
fn partitions_in(dev: &File, sectors: u64) -> Vec<[u8; 16]> {
    gpt::entries_to_look_at(dev, sectors).iter().map(|e| e.unique).collect()
}

/// The variables are mounted read-only while the installer runs; they are opened only around a change of ours.
fn with_efivars<T>(f: impl FnOnce(&Path) -> T) -> Option<T> {
    let vars = Path::new(EFIVARS);
    if !vars.is_dir() {
        return None;
    }
    let _ = run("mount", &["-o", "remount,rw", EFIVARS]);
    let r = f(vars);
    let _ = run("mount", &["-o", "remount,ro", EFIVARS]);
    Some(r)
}

/// Takes the firmware entries of ours for partitions that are gone out of the boot order and out of the firmware.
/// Entries of other systems are never touched: only one with our label for one of exactly these partitions goes.
fn forget_entries(partitions: &[[u8; 16]], note: Note) {
    if partitions.is_empty() {
        return;
    }
    for n in with_efivars(|vars| efi::remove_ours(vars, partitions)).unwrap_or_default() {
        note(&format!("UEFI boot entry Boot{n:04X} of the removed installation taken out of the boot order and removed"));
    }
}

/// Tells the firmware about the new system. Alone in the PC: the entry is the next start, and the drive also starts by
/// itself through the removable path. With another system: the order the person chose, and nothing for one start.
fn boot_next(target: &Target, esp: &gpt::Entry, menu: bool, note: Note) {
    let ours = crate::bootmove::Esp { number: esp.number, first_lba: esp.first, sectors: esp.last + 1 - esp.first, unique: target.unique[0] };
    // what the files on the boot partition were written for. Looking again could give another answer (a drive plugged in
    // or gone since), and an entry for a start menu that is not there starts nothing
    let other = BESIDE.lock().unwrap().clone().filter(|(id, _)| *id == target.unique[0]).map(|(_, s)| s).unwrap_or_else(|| scan(&target.disk, &target.place));
    let result = with_efivars(|vars| {
        // what was there before, for anyone who has to put it back by hand: the log is copied to the USB drive
        for line in efi::snapshot(vars) {
            note(&format!("before the boot entry: {line}"));
        }
        match &other {
            // an entry for a partition that has just been erased names nothing any more
            // (the last step was carried on after a restart, and a system showed up since the files were written)
            Scan::Named(_) | Scan::Unclear(..) if !menu => Some(efi::add_listed(vars, &ours.option(efi::LOADER_PATH), target.unique[0])),
            Scan::None => Some(efi::add_entry_among(vars, &ours.option(efi::LOADER_PATH), target.unique[0], Some(&present_partitions()))),
            Scan::Named(o) => {
                let asked = *CHOSEN.lock().unwrap();
                match efi::arrange(vars, &ours.option(efi::OWN_PATH), target.unique[0], &o.loader, asked == Start::MacOs) {
                    Ok(done) => {
                        note(&format!("boot entries: macOS Boot{:04X}, {} Boot{:04X}; {}", done.ours, o.loader.label, done.other, if done.kept { "the order is as chosen" } else { "the PC did not keep the chosen order, the old one is back" }));
                        *OUTCOME.lock().unwrap() = Some(Outcome { other: o.name.clone(), asked, kept: done.kept, unread: false, old: false });
                        Some(BootEntry::Listed { number: done.ours })
                    }
                    Err(why) => {
                        note(&format!("the boot order could not be set: {why}"));
                        *OUTCOME.lock().unwrap() = Some(Outcome { other: o.name.clone(), asked, kept: false, unread: false, old: false });
                        Some(BootEntry::None { why })
                    }
                }
            }
            // a drive that could not be read may hold a system: ours is listed last, its start menu waits, and nothing of
            // theirs is moved
            Scan::Unclear(on, old) => {
                let asked = *CHOSEN.lock().unwrap();
                *OUTCOME.lock().unwrap() = Some(Outcome { other: on.clone(), asked, kept: false, unread: true, old: *old });
                Some(efi::add_listed(vars, &ours.option(efi::OWN_PATH), target.unique[0]))
            }
        }
    })
    .flatten()
    .unwrap_or(BootEntry::None { why: "this PC did not start in UEFI mode".into() });
    note(&match &result {
        BootEntry::Listed { number } => format!("UEFI boot entry Boot{number:04X} is in the boot order"),
        BootEntry::OnceOnly { number, why } => format!("UEFI boot entry Boot{number:04X} made, the boot order was not changed ({why})"),
        BootEntry::None { why } => format!("no UEFI boot entry was added ({why}); choose the new drive in the PC's boot menu"),
    });
    *BOOT_ENTRY.lock().unwrap() = Some(result);
}

// ---- the other system -------------------------------------------------------------------------------------------

/// What the person chose, and what the PC kept of it.
static CHOSEN: std::sync::Mutex<Start> = std::sync::Mutex::new(Start::Other);
static OUTCOME: std::sync::Mutex<Option<Outcome>> = std::sync::Mutex::new(None);

pub fn choose_start(start: Start) {
    *CHOSEN.lock().unwrap() = start;
}

pub fn last_outcome() -> Option<Outcome> {
    OUTCOME.lock().unwrap().clone()
}

/// What `write_system` found, for the boot partition with this id.
static BESIDE: std::sync::Mutex<Option<([u8; 16], Scan)>> = std::sync::Mutex::new(None);

#[derive(Clone)]
struct Found {
    /// "Windows on Samsung SSD 870"
    name: String,
    on: String,
    loader: efi::Loader,
}

#[derive(Clone)]
enum Scan {
    None,
    Named(Box<Found>),
    /// a drive with nothing the menu can start; true: it was read and holds an old system
    Unclear(String, bool),
}

/// Whether a drive without a GPT may start a system: a partition marked active (Windows in BIOS mode, older Linux), or
/// an EFI system partition in an MBR table.
fn mbr_may_start(sector: &[u8]) -> bool {
    sector.len() >= 512 && sector[510..512] == [0x55, 0xaa] && sector[446..510].chunks_exact(16).any(|p| (p[0] == 0x80 && p[4] != 0) || p[4] == 0xef)
}

/// Loader files that say which system they are, most telling first.
const KNOWN: &[(&str, &str, &str)] = &[
    // first: where OpenCore is, it is usually what the PC starts, and it starts the others
    ("EFI/OC/OpenCore.efi", "OpenCore", "OpenCore"),
    ("EFI/Microsoft/Boot/bootmgfw.efi", "Windows", "Windows Boot Manager"),
    ("EFI/ubuntu/shimx64.efi", "Ubuntu", "Ubuntu"),
    ("EFI/fedora/shimx64.efi", "Fedora", "Fedora"),
    ("EFI/debian/shimx64.efi", "Debian", "Debian"),
    ("EFI/opensuse/shimx64.efi", "openSUSE", "openSUSE"),
    ("EFI/arch/grubx64.efi", "Arch Linux", "Arch Linux"),
    ("EFI/Pop/shimx64.efi", "Pop!_OS", "Pop!_OS"),
    ("EFI/systemd/systemd-bootx64.efi", "Linux", "Linux Boot Manager"),
];

/// Looks, read only, for another system's loader on every boot partition that will still be there: not the installer's
/// drive, not ours, and not anything on a drive that is being erased whole.
fn scan(target: &Disk, place: &Place) -> Scan {
    let mut unclear: Option<(String, bool)> = None;
    // every loader there is, with its place in KNOWN
    let mut found: Vec<(usize, Found)> = vec![];
    for d in disks::list().iter().filter(|d| d.refusal != Some(crate::model::Refusal::BootMedium) && !(d.id == target.id && matches!(place, Place::Whole))) {
        let Ok(dev) = File::open(dev_of_disk(&d.id)) else { continue };
        let entries = gpt::entries_to_look_at(&dev, d.size / SECTOR);
        // a drive that was changed from GPT to MBR often still has the old GPT: what its MBR says counts
        let mut first = [0u8; 512];
        let entries = if dev.read_exact_at(&mut first, 0).is_ok() && mbr_has_replaced_the_gpt(&first) { vec![] } else { entries };
        // 4096-byte sectors: not read in this version, and never called empty
        let large_sectors = gpt::has_4k_table(&dev);
        if starts_in_bios_mode(&entries) && d.bus != Bus::Usb {
            unclear.get_or_insert_with(|| (d.friendly(), true));
        }
        let nothing_there = entries.is_empty();
        let mut esps: Vec<Esp> = entries
            .into_iter()
            .filter(|e| e.kind == ESP_GUID && e.name != NAME_ESP)
            .map(|e| Esp { number: e.number, first: e.first, sectors: e.last + 1 - e.first, unique: e.unique, mbr: false })
            .collect();
        if nothing_there {
            let mut first = [0u8; 512];
            let read = dev.read_exact_at(&mut first, 0).map(|_| first);
            let something = !d.parts.is_empty() || d.unrecognised || large_sectors;
            // (not a USB drive: it is taken out again, and nothing on it is what this PC starts)
            match without_gpt(read.ok(), something && d.bus != Bus::Usb, !d.systems.is_empty() && d.bus != Bus::Usb) {
                Looks::Nothing => {}
                Looks::Unread => {
                    unclear.get_or_insert_with(|| (d.friendly(), false));
                }
                Looks::Old => {
                    unclear.get_or_insert_with(|| (d.friendly(), true));
                }
                Looks::Search(found) => esps = found,
            }
        }
        for e in esps {
            let at = Path::new("/run/anathema/other-esp");
            if fs::create_dir_all(at).is_err() || run("mount", &["-t", "vfat", "-o", "nodev,nosuid,noexec,ro", &dev_of(&d.id, e.number).display().to_string(), &at.display().to_string()]).is_err() {
                unclear.get_or_insert_with(|| (d.friendly(), false));
                continue;
            }
            let there = |p: &str| fs::metadata(at.join(p)).is_ok_and(|m| m.len() > 0);
            let before = found.len();
            let mut add = |rank: usize, system: &str, label: &str, path: String| {
                let loader = efi::Loader { label: label.to_string(), partition: e.number, first_lba: e.first, sectors: e.sectors, unique: e.unique, path, mbr: e.mbr };
                found.push((rank, Found { name: format!("{system} on {}", d.friendly()), on: d.friendly(), loader }));
            };
            // several systems can share one boot partition
            for (i, (path, system, label)) in KNOWN.iter().enumerate().filter(|(_, k)| there(k.0)) {
                add(i, system, label, format!("\\{}", path.replace('/', "\\")));
            }
            for (label, path) in with_efivars(|vars| efi::named_files(vars, e.unique)).unwrap_or_default() {
                let file = path.trim_start_matches('\\').replace('\\', "/");
                if there(&file) && !KNOWN.iter().any(|k| k.0.eq_ignore_ascii_case(&file)) {
                    add(KNOWN.len(), &label, &label, path);
                }
            }
            if found.len() == before && fs::read(at.join("EFI/BOOT/BOOTX64.EFI")).is_ok_and(|b| !crate::bootmove::is_our_loader(&b)) {
                unclear.get_or_insert_with(|| (d.friendly(), false));
            }
            let _ = run("umount", &[&at.display().to_string()]);
        }
    }
    found.sort_by_key(|(rank, _)| *rank);
    // the one this PC starts now stays the one it starts. Only when the boot order leads to none of them does it matter
    // which one we know best
    let loaders: Vec<efi::Loader> = found.iter().map(|(_, f)| f.loader.clone()).collect();
    let first = with_efivars(|vars| efi::started_first(vars, &loaders)).flatten().unwrap_or(0);
    match (found.into_iter().nth(first), unclear) {
        (Some((_, f)), _) => Scan::Named(Box::new(f)),
        (None, Some((on, old))) => Scan::Unclear(on, old),
        (None, None) => Scan::None,
    }
}

pub fn other_system(disk: &Disk, place: &Place) -> OtherSystem {
    match scan(disk, place) {
        Scan::None => OtherSystem::None,
        Scan::Named(f) => OtherSystem::Named { name: f.name, on: f.on },
        Scan::Unclear(on, old) => OtherSystem::Unclear { on, old },
    }
}

/// The start menu, as the installer image carries it.
fn menu_program() -> Result<Vec<u8>, String> {
    let at = "/usr/share/anathema/start-menu.efi";
    fs::read(at).map_err(err(at)).and_then(|b| if b.is_empty() { Err(format!("{at} is empty")) } else { Ok(b) })
}

/// A boot partition to look into.
#[derive(Debug, PartialEq)]
struct Esp {
    number: u32,
    first: u64,
    sectors: u64,
    unique: [u8; 16],
    mbr: bool,
}

/// What a drive without readable GPT entries is.
#[derive(Debug, PartialEq)]
enum Looks {
    /// no system: blank, or a drive that only holds files
    Nothing,
    /// an old (MBR) drive with EFI partitions, to be searched like the others
    Search(Vec<Esp>),
    /// read, and it holds an old kind of system
    Old,
    /// it could not be read, and may hold one
    Unread,
}

fn mbr_has_replaced_the_gpt(first: &[u8; 512]) -> bool {
    let kinds: Vec<u8> = (0..4).map(|i| first[446 + 16 * i + 4]).filter(|k| *k != 0).collect();
    // a boot sector of a file system has no such table: its flags are neither 0 nor 0x80
    let table = (0..4).all(|i| matches!(first[446 + 16 * i], 0 | 0x80));
    first[510..512] == [0x55, 0xaa] && table && !kinds.is_empty() && !kinds.contains(&0xee)
}

/// Whether the system on a GPT drive starts in BIOS mode: a partition for the BIOS start (Linux with GRUB) and no EFI
/// partition of somebody else's. Nothing on it can be started from here, but it is a system, and it must not be missed.
fn starts_in_bios_mode(entries: &[gpt::Entry]) -> bool {
    const BIOS_BOOT: &str = "21686148-6449-6E6F-744E-656564454649";
    entries.iter().any(|e| e.kind == BIOS_BOOT) && !entries.iter().any(|e| e.kind == ESP_GUID && e.name != NAME_ESP)
}

/// `first`: the drive's first sector, None when it could not be read. `something`: the drive list sees partitions or
/// something that is not zeros. `system`: the drive list names a system on it.
fn without_gpt(first: Option<[u8; 512]>, something: bool, system: bool) -> Looks {
    let Some(s) = first else { return if something { Looks::Unread } else { Looks::Nothing } };
    if s[510..512] != [0x55, 0xaa] {
        return if something { Looks::Unread } else { Looks::Nothing };
    }
    let parts: Vec<(u32, &[u8])> = (0..4).map(|i| (i as u32 + 1, &s[446 + 16 * i..462 + 16 * i])).filter(|(_, p)| p[4] != 0).collect();
    // the mark of a GPT drive whose entries we could not read (an empty GPT shows nothing at all)
    if parts.iter().any(|(_, p)| p[4] == 0xee) {
        return if something { Looks::Unread } else { Looks::Nothing };
    }
    let mut signature = [0u8; 16];
    signature[..4].copy_from_slice(&s[440..444]);
    let le = |b: &[u8]| u64::from(u32::from_le_bytes(b.try_into().unwrap_or_default()));
    let esps: Vec<Esp> = parts.iter().filter(|(_, p)| p[4] == 0xef).map(|(n, p)| Esp { number: *n, first: le(&p[8..12]), sectors: le(&p[12..16]), unique: signature, mbr: true }).collect();
    if !esps.is_empty() {
        Looks::Search(esps)
    } else if system || mbr_may_start(&s) {
        Looks::Old
    } else {
        Looks::Nothing
    }
}

fn dev_of_disk(id: &str) -> PathBuf {
    Path::new("/dev").join(id)
}

/// The unique ids of every partition of every drive as it is now.
fn present_partitions() -> Vec<[u8; 16]> {
    disks::list().iter().filter_map(|d| File::open(dev_of_disk(&d.id)).ok().map(|f| partitions_in(&f, d.size / SECTOR))).flatten().collect()
}

const BY_HAND: &str = "Nothing was changed. By hand: open the BIOS boot settings and put your other system’s drive, or “Windows Boot Manager”, first. In Windows, an administrator terminal can also do it: bcdedit /set \"{fwbootmgr}\" displayorder \"{bootmgr}\" /addfirst";

/// Our boot partition on this drive: its place, as a load option names it, and its node.
fn our_esp(drives: &dyn Drives, disk: &Disk) -> Result<(crate::bootmove::Esp, PathBuf), String> {
    let dev = open_drive(drives, disk, OpenOptions::new().read(true))?;
    let used = gpt::entries_to_look_at(&dev, disk.size / SECTOR);
    let esp = used.iter().find(|e| e.name == NAME_ESP).filter(|_| used.iter().any(|e| e.name == NAME_MACOS)).ok_or("this drive has no Anathema boot partition")?;
    Ok((crate::bootmove::Esp { number: esp.number, first_lba: esp.first, sectors: esp.last + 1 - esp.first, unique: esp.unique }, dev_of(&disk.id, esp.number)))
}

/// Runs `f` with our boot partition mounted.
fn with_esp<T>(disk: &Disk, writable: bool, f: impl FnOnce(&Path, crate::bootmove::Esp) -> Result<T, String>) -> Result<T, String> {
    if esp_mounted() {
        return Err("an installation is using the boot partition".into());
    }
    let (esp, node) = our_esp(&ThisPc, disk)?;
    wait_for(&node)?;
    let held = open_partition(&ThisPc, &node, disk, OpenOptions::new().read(true))?;
    fs::create_dir_all(ESP_MNT).map_err(err(ESP_MNT))?;
    let how = if writable { "nodev,nosuid,noexec,flush" } else { "nodev,nosuid,noexec,ro" };
    run("mount", &["-t", "vfat", "-o", how, &node.display().to_string(), ESP_MNT])?;
    drop(held);
    let r = f(Path::new(ESP_MNT), esp);
    unsafe { libc::sync() };
    let u = run("umount", &[ESP_MNT]).or_else(|_| run("umount", &["-l", ESP_MNT]));
    r.and_then(|v| u.map(|_| v))
}

/// What "Change which system starts first" found, before anything is touched.
pub fn boot_move_plan(disk: &Disk) -> Result<BootMovePlan, String> {
    if !Path::new(EFIVARS).is_dir() {
        return Err("This PC started in BIOS (“legacy”) mode, so its boot settings can’t be reached. Start the installer in UEFI mode.".into());
    }
    let (at_fallback, at_own) = with_esp(disk, false, |root, _| Ok(crate::bootmove::places(root)))?;
    if !at_fallback && !at_own {
        return Err(format!("This installer can’t be sure the start-up file on {} is Anathema’s. {BY_HAND}", disk.friendly()));
    }
    let mine = format!("Anathema on {}.", disk.friendly());
    let list = with_efivars(efi::boot_list).unwrap_or_default();
    // beside: our drive is not being erased, and our own partition is left out by its name
    let any = Region { start: 0, size: 0, partition: None };
    match scan(disk, &Place::Beside(any)) {
        Scan::Named(f) => Ok(BootMovePlan { list, can_go_back: !at_fallback, other: Some(f.name.clone()), unclear: None, found: vec![mine, format!("Also found: {}.", f.name)] }),
        Scan::Unclear(on, old) => Ok(BootMovePlan { list, can_go_back: !at_fallback, other: None, unclear: Some((on.clone(), old)), found: vec![mine, crate::model::unread_line(&on, old)] }),
        Scan::None if !at_fallback => Ok(BootMovePlan { list, can_go_back: true, other: None, unclear: None, found: vec![mine, "No other system was found on this PC.".into()] }),
        Scan::None => Err("No other system was found on this PC, so there is nothing to put first. Nothing was changed.".into()),
    }
}

/// One start of macOS, asked for on the screen. Our entry is used as it is; one is made, outside the boot order, when
/// there is none.
pub fn start_macos_once(disk: &Disk, note: Note) -> Result<(), String> {
    let (at_fallback, _) = with_esp(disk, false, |root, _| Ok(crate::bootmove::places(root)))?;
    let (esp, _) = our_esp(&ThisPc, disk)?;
    with_efivars(|vars| {
        let number = match efi::ours_numbers(vars, esp.unique).first().copied() {
            Some(n) => n,
            None => {
                // never one the boot order still lists: ours would get its place, perhaps the first
                let n = efi::new_entry_number(vars).ok_or("no free entry number")?;
                efi::write_var(vars, &efi::entry_file(n), &efi::variable(&esp.option(if at_fallback { efi::LOADER_PATH } else { efi::OWN_PATH }))).map_err(err("writing the boot entry"))?;
                n
            }
        };
        efi::start_once(vars, number).map_err(err("asking for one start of macOS"))?;
        if !at_fallback {
            efi::ask_menu_for_macos(vars).map_err(err("asking the start menu for one start of macOS"))?;
        }
        note(&format!("BootNext set to Boot{number:04X}, as asked: macOS starts once"));
        Ok(())
    })
    .ok_or("this PC did not start in UEFI mode")?
}

/// `start`: which system to put first; None is the way back to a drive that starts by itself. Returns what to say.
pub fn boot_move(disk: &Disk, start: Option<Start>, note: Note) -> Result<String, String> {
    let any = Region { start: 0, size: 0, partition: None };
    let other = match start {
        Some(_) => match scan(disk, &Place::Beside(any)) {
            Scan::None => return Err(format!("The other system’s start-up file was not found. {BY_HAND}")),
            found => found,
        },
        None => Scan::None,
    };
    let menu = if start.is_some() { menu_program()? } else { vec![] };
    let (outcome, said) = with_esp(disk, true, |root, esp| {
        with_efivars(|vars| match (&other, start) {
            (Scan::Named(o), Some(asked)) => crate::bootmove::choose(root, vars, esp, &menu, &o.loader, &o.name, asked == Start::MacOs)
                .map(|(a, said)| (Some(Outcome { other: o.name.clone(), asked, kept: a.kept, unread: false, old: false }), said)),
            (Scan::Unclear(on, old), Some(asked)) => crate::bootmove::choose_unread(root, vars, esp, &menu, on, *old, asked == Start::MacOs)
                .map(|said| (Some(Outcome { other: on.clone(), asked, kept: true, unread: true, old: *old }), said)),
            _ => crate::bootmove::move_back(root, vars, esp).map(|said| (None, said)),
        })
        .ok_or("this PC did not start in UEFI mode".to_string())?
    })?;
    said.iter().for_each(|l| note(l));
    Ok(match outcome {
        Some(o) => crate::model::start_text(&o, &vendor_name()),
        None => "Done. This drive can start macOS by itself again, and your PC may start macOS first.".into(),
    })
}

fn vendor_name() -> String {
    ["sys_vendor", "board_vendor"].iter().filter_map(|f| fs::read_to_string(format!("/sys/class/dmi/id/{f}")).ok()).map(|v| v.trim().to_string()).find(|v| crate::model::boot_menu_key(v).is_some()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::login;

    /// `place_loader` on a boot partition that is mounted already. For test-loader-cuts.py, which repeats it from what a cut
    /// after every single write leaves on the drive.
    #[test]
    #[ignore = "needs a mounted boot partition: test-loader-cuts.py"]
    fn place_loader_here() {
        place_loader(Path::new(&std::env::var("ANATHEMA_TEST_ESP").unwrap())).unwrap();
    }

    /// A cut while the loader gets its name leaves the waiting copy, and a part of the new one: both files are whole in
    /// the end, also when the cut came after it.
    #[test]
    fn a_loader_that_was_half_placed_is_placed_again() {
        let d = std::env::temp_dir().join(format!("anathema-place-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let put = |f: &str, text: &str| {
            fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            fs::write(d.join(f), text).unwrap();
        };
        fs::create_dir_all(&d).unwrap();
        assert!(place_loader(&d).is_err(), "no loader at all");
        for f in ["BOOT/BOOTX64.EFI", "Anathema/menu.efi", "Anathema/BOOTX64.EFI"] {
            put(&format!("anathema/{LOADER_PENDING}/{f}"), f);
        }
        put("EFI/BOOT/BOOTX64.EFI", "BO");
        for _ in 0..2 {
            assert!(place_loader(&d).unwrap(), "the menu is there");
            for f in ["BOOT/BOOTX64.EFI", "Anathema/menu.efi", "Anathema/BOOTX64.EFI"] {
                assert_eq!(fs::read_to_string(d.join("EFI").join(f)).unwrap(), f);
            }
            assert_eq!(fs::read_dir(d.join("anathema")).unwrap().count(), 0);
        }
        fs::remove_dir_all(d.join("EFI/Anathema")).unwrap();
        assert!(!place_loader(&d).unwrap(), "a loader without a menu");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_linux_that_starts_in_bios_mode_from_a_gpt_drive_is_not_missed() {
        let e = |kind: &str, name: &str| gpt::Entry { number: 1, kind: kind.into(), unique: [1; 16], first: 2048, last: 4095, name: name.into() };
        let (bios, linux) = (e("21686148-6449-6E6F-744E-656564454649", ""), e("0FC63DAF-8483-4772-8E79-3D69D8477DE4", ""));
        assert!(starts_in_bios_mode(&[bios.clone(), linux.clone()]));
        assert!(starts_in_bios_mode(&[bios.clone(), linux.clone(), e(ESP_GUID, NAME_ESP)]), "ours beside it changes nothing");
        assert!(!starts_in_bios_mode(&[bios, linux.clone(), e(ESP_GUID, "EFI")]), "it has an EFI partition: that one is searched");
        assert!(!starts_in_bios_mode(&[linux]) && !starts_in_bios_mode(&[]), "a data drive");
    }

    #[test]
    fn a_drive_with_4096_byte_sectors_could_not_be_read_and_is_never_no_system() {
        // a GPT with an EFI partition, everything counted in 4096 bytes
        let mut d = vec![0u8; 64 * 4096];
        (d[450], d[510], d[511]) = (0xee, 0x55, 0xaa);
        d[4096..4104].copy_from_slice(b"EFI PART");
        d[4096 + 72..4096 + 80].copy_from_slice(&2u64.to_le_bytes());
        d[4096 + 80..4096 + 84].copy_from_slice(&128u32.to_le_bytes());
        d[4096 + 84..4096 + 88].copy_from_slice(&128u32.to_le_bytes());
        d[8192..8208].copy_from_slice(&[0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b]);
        let path = std::env::temp_dir().join(format!("anathema-4k-{}", std::process::id()));
        fs::write(&path, &d).unwrap();
        let f = File::open(&path).unwrap();
        assert!(gpt::entries_to_look_at(&f, d.len() as u64 / SECTOR).is_empty());
        assert!(gpt::has_4k_table(&f));
        let _ = fs::remove_file(&path);
        // that alone is enough, whatever the drive list says about it
        assert_eq!(without_gpt(d[..512].try_into().ok(), true, false), Looks::Unread);
        // the same bytes on a drive with 512-byte sectors are the middle of its table
        d[4096..4104].fill(0);
        fs::write(&path, &d).unwrap();
        assert!(!gpt::has_4k_table(&File::open(&path).unwrap()));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn an_mbr_wins_over_the_gpt_it_replaced() {
        let mbr = |kinds: &[u8]| {
            let mut s = [0u8; 512];
            kinds.iter().enumerate().for_each(|(i, k)| s[446 + 16 * i + 4] = *k);
            (s[510], s[511]) = (0x55, 0xaa);
            s
        };
        assert!(mbr_has_replaced_the_gpt(&mbr(&[7, 7])));
        assert!(!mbr_has_replaced_the_gpt(&mbr(&[0xee])), "a GPT drive");
        assert!(!mbr_has_replaced_the_gpt(&mbr(&[0xee, 7])), "a hybrid MBR: the GPT is in use");
        assert!(!mbr_has_replaced_the_gpt(&mbr(&[])) && !mbr_has_replaced_the_gpt(&[0; 512]), "a GPT with no protective MBR");
    }

    #[test]
    fn what_a_drive_without_gpt_entries_counts_as() {
        let mbr = |parts: &[(u8, u8)]| {
            let mut s = [0u8; 512];
            s[440..444].copy_from_slice(&[9, 8, 7, 6]);
            s[510..512].copy_from_slice(&[0x55, 0xaa]);
            for (i, (flag, kind)) in parts.iter().enumerate() {
                let at = 446 + 16 * i;
                (s[at], s[at + 4]) = (*flag, *kind);
                s[at + 8..at + 12].copy_from_slice(&2048u32.to_le_bytes());
                s[at + 12..at + 16].copy_from_slice(&4096u32.to_le_bytes());
            }
            Some(s)
        };
        assert_eq!(without_gpt(mbr(&[(0, 0x07), (0, 0x07)]), true, false), Looks::Nothing, "a data drive");
        assert_eq!(without_gpt(mbr(&[(0x80, 0x07)]), true, false), Looks::Old, "an active partition");
        assert_eq!(without_gpt(mbr(&[(0, 0x07)]), true, true), Looks::Old, "the drive list names a system");
        let Looks::Search(found) = without_gpt(mbr(&[(0x80, 0x07), (0, 0xef)]), true, true) else { panic!("an EFI partition is searched") };
        assert_eq!((found[0].number, found[0].first, found[0].mbr, &found[0].unique[..4]), (2, 2048, true, &[9u8, 8, 7, 6][..]));
        assert_eq!(without_gpt(None, true, false), Looks::Unread, "read errors");
        assert_eq!(without_gpt(Some([0; 512]), false, false), Looks::Nothing, "a blank drive");
        assert_eq!(without_gpt(Some([0; 512]), true, false), Looks::Unread, "not zeros, and no table we know");
        assert_eq!(without_gpt(mbr(&[(0, 0xee)]), true, false), Looks::Unread, "a GPT we could not read");
        assert_eq!(without_gpt(mbr(&[(0, 0xee)]), false, false), Looks::Nothing, "an empty GPT");
    }

    #[test]
    fn a_system_that_starts_in_bios_mode_is_not_overlooked() {
        let mbr = |status: u8, kind: u8| {
            let mut s = vec![0u8; 512];
            (s[446], s[450], s[510], s[511]) = (status, kind, 0x55, 0xaa);
            s
        };
        assert!(mbr_may_start(&mbr(0x80, 7)), "Windows in BIOS mode");
        assert!(mbr_may_start(&mbr(0, 0xef)), "an EFI system partition in an MBR table");
        assert!(!mbr_may_start(&mbr(0, 7)), "a data drive");
        assert!(!mbr_may_start(&vec![0; 512]) && !mbr_may_start(&[]));
    }

    #[test]
    fn a_partition_belongs_to_exactly_one_drive() {
        assert!(slave_is_on("sda3", "sda") && slave_is_on("nvme0n1p3", "nvme0n1") && slave_is_on("vdb12", "vdb"));
        assert!(!slave_is_on("sdaa3", "sda") && !slave_is_on("sda", "sda") && !slave_is_on("nvme0n1p3", "nvme0n2") && !slave_is_on("sdb1", "sda"));
    }

    #[test]
    fn crc32_is_the_standard_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn guids_are_stored_in_gpt_byte_order() {
        assert_eq!(guid_bytes(ESP_GUID), [0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11, 0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B]);
    }

    #[test]
    fn the_layout_is_aligned_and_inside_the_disk() {
        let size = 256u64 * 1000 * 1000 * 1000;
        let sectors = size / 512;
        let l = layout_for(size).unwrap();
        let p = layout_parts(sectors, &l, [[1; 16], [2; 16], [3; 16]], false);
        assert_eq!(p.len(), 3);
        for w in p.windows(2) {
            assert!(w[0].last < w[1].first, "partitions overlap");
        }
        for x in &p {
            assert_eq!(x.first % 2048, 0, "{} is not on a megabyte", x.name);
            assert!(x.last <= sectors - 34);
        }
        assert_eq!((p[0].last - p[0].first + 1) * 512, ESP_SIZE);
        assert_eq!((p[2].last - p[1].first + 1) * 512, l.macos, "the build area is the end of macOS's space");
        assert_eq!((p[2].last - p[2].first + 1) * 512, l.scratch, "the build area is as large as promised");
        // finished: two partitions, the same places and ids, their real types
        let f = layout_parts(sectors, &l, [[1; 16], [2; 16], [3; 16]], true);
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].first, f[0].last, f[0].unique), (p[0].first, p[0].last, p[0].unique));
        assert_eq!((f[1].first, f[1].last, f[1].unique), (p[1].first, p[2].last, p[1].unique), "macOS gets the build area back");
        assert_eq!((f[0].kind, f[1].kind), (ESP_GUID, APFS_GUID));
        assert_ne!(p[0].kind, ESP_GUID, "nothing claims to be bootable before the end");
    }

    #[test]
    fn a_written_table_reads_back_as_valid_gpt() {
        let sectors = 2_000_000u64;
        let l = Layout { esp: 200 * MIB, macos: 400 * MIB, scratch: 100 * MIB };
        let parts = layout_parts(sectors, &l, [[1; 16], [2; 16], [3; 16]], false);
        let (front, back) = gpt(sectors, [9; 16], &parts);
        assert_eq!(front.len(), 34 * 512);
        assert_eq!(back.len(), 33 * 512);
        assert_eq!((front[510], front[511], front[450]), (0x55, 0xAA, 0xEE));
        for (h, entries) in [(&front[512..1024], &front[1024..]), (&back[32 * 512..], &back[..32 * 512])] {
            assert_eq!(&h[..8], b"EFI PART");
            let mut copy = h[..92].to_vec();
            let stored = u32::from_le_bytes(copy[16..20].try_into().unwrap());
            copy[16..20].fill(0);
            assert_eq!(crc32(&copy), stored, "header checksum");
            assert_eq!(crc32(entries), u32::from_le_bytes(h[88..92].try_into().unwrap()), "entries checksum");
        }
        // the primary and the backup point at each other
        assert_eq!(u64::from_le_bytes(front[512 + 32..512 + 40].try_into().unwrap()), sectors - 1);
        assert_eq!(u64::from_le_bytes(back[32 * 512 + 32..32 * 512 + 40].try_into().unwrap()), 1);
    }

    // ---- another drive gets the name at the worst moment. Image files stand in for the drives

    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::os::unix::fs::MetadataExt;

    const SIZE: u64 = 200 * GIB;

    struct Bench {
        dir: PathBuf,
        /// what the kernel says about the drive that is open: by the image, not by its name
        who: RefCell<HashMap<u64, (String, u64, String)>>,
        listed: Vec<Disk>,
        /// the other drive takes the name between the look at the list and the opening
        swap_at_open: bool,
        /// every write to the drive fails
        read_only: bool,
    }
    impl Drop for Bench {
        fn drop(&mut self) {
            for f in ["sdx", "other", "gone"] {
                let _ = fs::remove_file(self.dir.join(f));
            }
            let _ = fs::remove_dir(&self.dir);
        }
    }
    impl Bench {
        /// `sdx` is the chosen drive, `other` the one that differs from it as given.
        fn new(name: &str, disk: &Disk, other: (&str, u64, &str)) -> Bench {
            let dir = std::env::temp_dir().join(format!("anathema-swap-{name}-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            let b = Bench { dir, who: RefCell::default(), listed: vec![disk.clone()], swap_at_open: false, read_only: false };
            b.image("sdx", (&disk.generation, disk.size, &disk.serial));
            b.image("other", other);
            b
        }
        fn image(&self, name: &str, (generation, size, serial): (&str, u64, &str)) {
            let f = File::create(self.dir.join(name)).unwrap();
            f.set_len(size).unwrap();
            let l = small();
            let sectors = size / SECTOR;
            let (front, back) = gpt(sectors, [9; 16], &layout_parts(sectors, &l, UNIQUE, false));
            f.write_all_at(&front, 0).unwrap();
            f.write_all_at(&back, (sectors - 33) * SECTOR).unwrap();
            f.write_all_at(b"somebody's files", 900 * MIB).unwrap();
            self.who.borrow_mut().insert(f.metadata().unwrap().ino(), (generation.into(), size, serial.into()));
        }
        fn swap(&self) {
            fs::rename(self.dir.join("sdx"), self.dir.join("gone")).unwrap();
            fs::rename(self.dir.join("other"), self.dir.join("sdx")).unwrap();
        }
        /// Everything that was put on the image, and whether anything was added to it.
        fn state(&self, name: &str) -> (Vec<u8>, Vec<u8>, u64) {
            let f = File::open(self.dir.join(name)).unwrap();
            let m = f.metadata().unwrap();
            let (mut front, mut back) = (vec![0; MIB as usize], vec![0; MIB as usize]);
            f.read_exact_at(&mut front, 0).unwrap();
            f.read_exact_at(&mut back, m.len() - MIB).unwrap();
            (front, back, m.blocks())
        }
    }
    impl Drives for Bench {
        fn list(&self) -> Vec<Disk> {
            self.listed.clone()
        }
        fn open(&self, path: &Path, how: &OpenOptions) -> std::io::Result<File> {
            assert_eq!(path, Path::new("/dev/sdx"));
            if self.swap_at_open {
                self.swap();
            }
            if self.read_only { File::open(self.dir.join("sdx")) } else { how.open(self.dir.join("sdx")) }
        }
        fn generation(&self, dev: &File) -> Result<String, String> {
            Ok(self.who.borrow()[&dev.metadata().unwrap().ino()].0.clone())
        }
        fn size(&self, dev: &File) -> Result<u64, String> {
            Ok(self.who.borrow()[&dev.metadata().unwrap().ino()].1)
        }
        fn serial(&self, dev: &File, _generation: &str) -> Result<String, String> {
            Ok(self.who.borrow()[&dev.metadata().unwrap().ino()].2.clone())
        }
    }

    const UNIQUE: [[u8; 16]; 3] = [[1; 16], [2; 16], [3; 16]];
    fn build_of(l: &Layout) -> (u64, u64) {
        let p = &layout_parts(SIZE / SECTOR, l, UNIQUE, false)[2];
        (p.first * SECTOR, (p.last + 1 - p.first) * SECTOR)
    }

    fn small() -> Layout {
        layout_with(SIZE, Some(MACOS_MIN)).unwrap()
    }
    fn chosen() -> Disk {
        Disk { id: "sdx".into(), model: "T".into(), serial: "S1".into(), size: SIZE, bus: Bus::Sata, rotational: false, table: "GPT".into(), parts: vec![], systems: vec![], refusal: None, generation: "5".into(), loader: false, unrecognised: false, guid: String::new() }
    }
    /// The same drive plugged in again, one that only has the same serial number, and one that only has another size.
    const OTHERS: [(&str, (&str, u64, &str)); 3] = [("again", ("6", SIZE, "S1")), ("serial", ("5", SIZE, "S2")), ("size", ("5", SIZE + GIB, "S1"))];

    #[test]
    fn a_drive_swapped_between_the_check_and_the_opening_is_not_written_to() {
        for (name, other) in OTHERS {
            let disk = chosen();
            let mut b = Bench::new(&format!("open-{name}"), &disk, other);
            b.swap_at_open = true;
            let (mine, theirs) = (b.state("sdx"), b.state("other"));
            let e = prepare_on(&b, &disk, small(), &Place::Whole, &|_| {}).err().expect(name);
            assert!(e.text.contains("not the drive that was chosen") && !e.written, "{name}: {e:?}");
            assert!(b.state("gone") == mine && b.state("sdx") == theirs, "{name}: something was written");
        }
    }

    /// The table of a drive that holds one partition of somebody's and, as asked, our three behind it: in the first copy
    /// and in the second.
    fn table_beside(b: &Bench, disk: &Disk, region: &Region, ours: (bool, bool)) {
        let sectors = SIZE / SECTOR;
        let copy = |with_ours: bool| {
            let p = &disk.parts[0];
            let mut parts = vec![GptPart { kind: LINUX_GUID, unique: [7; 16], first: p.start / SECTOR, last: (p.start + p.size) / SECTOR - 1, name: "somebody's" }];
            if with_ours {
                parts.extend(layout_in(region.start / SECTOR, (region.start + region.size) / SECTOR - 1, &small(), UNIQUE, false));
            }
            gpt(sectors, [9; 16], &parts)
        };
        let f = OpenOptions::new().write(true).open(b.dir.join("sdx")).unwrap();
        f.write_all_at(&copy(ours.0).0, 0).unwrap();
        f.write_all_at(&copy(ours.1).1, (sectors - 33) * SECTOR).unwrap();
    }

    /// A place that is too small is refused before the first write, whatever the screens let through.
    #[test]
    fn a_place_that_is_too_small_is_refused_with_nothing_written() {
        let disk = chosen();
        let b = Bench::new("small", &disk, ("6", SIZE, "S1"));
        let before = b.state("sdx");
        let need = space_needed(false);
        let mut thin = small();
        thin.scratch = SCRATCH_MIN - GIB;
        for (layout, place) in [
            (small(), Place::Beside(Region { start: 2 * GIB, size: need - MIB, partition: None })),
            (Layout { macos: MACOS_MIN + GIB, ..small() }, Place::Beside(Region { start: 2 * GIB, size: need, partition: None })),
            (thin, Place::Whole),
            (Layout { macos: SIZE, ..small() }, Place::Whole),
        ] {
            let e = prepare_on(&b, &disk, layout, &place, &|_| {}).err().expect("refused");
            assert!(!e.written && e.text.contains("not enough room"), "{}", e.text);
            assert!(b.state("sdx") == before, "the drive was written to");
        }
    }

    #[test]
    fn a_failed_start_says_whether_the_drive_may_have_been_written_to() {
        let mut disk = chosen();
        disk.parts = vec![Part { number: 1, start: MIB, size: GIB, kind: "Linux filesystem".into(), name: "somebody's".into(), fs: String::new(), label: String::new(), reserved: false, blank: false, pending: false }];
        let region = disk.regions().remove(0);
        let beside = Place::Beside(region.clone());
        let other = ("6", SIZE, "S1");
        // what is asked for, how the drive is, whether it may have been written to, and whether it really was
        type Arrange<'a> = &'a dyn Fn(&mut Bench);
        let cases: [(&str, &Place, Arrange, bool, bool); 6] = [
            ("gone", &Place::Whole, &|b| b.listed.clear(), false, false),
            ("busy", &Place::Whole, &|b| b.listed[0].refusal = Some(Refusal::InUse), false, false),
            ("first write fails", &Place::Whole, &|b| b.read_only = true, true, false),
            ("room taken", &beside, &|b| table_beside(b, &disk, &region, (true, true)), false, false),
            ("room taken, backup table mended", &beside, &|b| table_beside(b, &disk, &region, (true, false)), true, true),
            ("partitions added, then no device", &beside, &|b| table_beside(b, &disk, &region, (false, false)), true, true),
        ];
        for (name, place, arrange, may, did) in cases {
            let mut b = Bench::new(&format!("may-{}", name.replace(' ', "-")), &disk, other);
            arrange(&mut b);
            let before = b.state("sdx");
            let e = prepare_on(&b, &disk, small(), place, &|_| {}).err().expect(name);
            assert_eq!((e.written, b.state("sdx") != before), (may, did), "{name}: {e:?}");
        }
    }

    #[test]
    fn an_error_that_says_nothing_about_it_counts_as_written() {
        assert!(DriveError::from("x").written && DriveError::from("x".to_string()).written);
        assert!(!DriveError::nothing_written("x").written);
    }

    #[test]
    fn start_over_does_not_write_to_a_drive_that_took_the_name() {
        for (name, other) in OTHERS {
            let part = |number: u32, name: &str, kind: &str| Part { number, start: number as u64 * GIB, size: GIB, kind: kind.into(), name: name.into(), fs: String::new(), label: String::new(), reserved: false, blank: false, pending: false };
            let mut disk = chosen();
            disk.parts = vec![part(1, NAME_ESP, "Linux filesystem"), part(2, NAME_MACOS, "Linux filesystem"), part(3, NAME_BUILD, "Encrypted Linux")];
            assert!(disk.is_unfinished());
            let mut b = Bench::new(&format!("over-{name}"), &disk, other);
            b.swap_at_open = true;
            let (mine, theirs) = (b.state("sdx"), b.state("other"));
            let e = erase_unfinished_on(&b, &disk, &|_| {}).expect_err(name);
            assert!(e.text.contains("not the drive that was chosen") && !e.written, "{name}: {e:?}");
            assert!(b.state("gone") == mine && b.state("sdx") == theirs, "{name}: something was written");
        }
    }

    #[test]
    fn a_start_over_that_fails_at_its_first_write_counts_as_written() {
        let part = |number: u32, name: &str, kind: &str| Part { number, start: number as u64 * GIB, size: GIB, kind: kind.into(), name: name.into(), fs: String::new(), label: String::new(), reserved: false, blank: false, pending: false };
        let mut disk = chosen();
        disk.parts = vec![part(1, NAME_ESP, "Linux filesystem"), part(2, NAME_MACOS, "Linux filesystem"), part(3, NAME_BUILD, "Encrypted Linux")];
        let mut b = Bench::new("over-read-only", &disk, ("6", SIZE, "S1"));
        b.read_only = true;
        let e = erase_unfinished_on(&b, &disk, &|_| {}).unwrap_err();
        assert!(e.written && e.text.starts_with("erasing"), "{e:?}");
    }

    #[test]
    fn a_drive_swapped_between_building_and_finishing_is_not_written_to() {
        // the other drive has a table with the same ids, as a copy of the drive would: only the kernel's answer differs
        let target = |disk: &Disk| Target { disk: disk.clone(), layout: small(), work: "/nonexistent".into(), esp_dev: "/nonexistent/1".into(), macos_dev: "/nonexistent/2".into(), place: Place::Whole, numbers: [1, 2, 3], unique: UNIQUE, build: build_of(&small()), tables: Default::default() };
        for (name, other) in OTHERS {
            for ok in [true, false] {
                let disk = chosen();
                let b = Bench::new(&format!("finish-{name}-{ok}"), &disk, other);
                let login = login::tests::record(&File::options().write(true).open(b.dir.join("sdx")).unwrap(), MIB, MIB);
                let (mine, theirs) = (b.state("sdx"), b.state("other"));
                b.swap();
                let e = finish_on(&b, &target(&disk), ok.then_some(&login), &|_| {}).expect_err(name);
                assert!(e.contains("the drive changed while it was being installed to"), "{name}: {e}");
                assert!(b.state("gone") == mine && b.state("sdx") == theirs, "{name}: something was written");
            }
        }
        // and the drive that stayed is accepted
        let disk = chosen();
        let b = Bench::new("finish-same", &disk, ("6", SIZE, "S1"));
        assert_eq!(finish_on(&b, &target(&disk), None, &|_| {}), Ok(()));
    }

    /// The build area holds the whole installation until the final table is on the drive: a table that cannot be made (or a
    /// cut before it) must leave it as it is, so that the installation can still be finished.
    #[test]
    fn the_build_area_is_emptied_only_after_the_final_table_is_written() {
        let target = |disk: &Disk| Target { disk: disk.clone(), layout: small(), work: "/nonexistent".into(), esp_dev: "/nonexistent/1".into(), macos_dev: "/nonexistent/2".into(), place: Place::Whole, numbers: [1, 2, 3], unique: UNIQUE, build: build_of(&small()), tables: Default::default() };
        let sectors = SIZE / SECTOR;
        let l = small();
        let good = layout_parts(sectors, &l, UNIQUE, false);
        for final_table_works in [false, true] {
            let disk = chosen();
            let b = Bench::new(&format!("order-{final_table_works}"), &disk, ("6", SIZE, "S1"));
            let mut parts = layout_parts(sectors, &l, UNIQUE, false);
            if !final_table_works {
                // the build area does not follow macOS: it cannot be joined to it
                parts[1].last -= MIB / SECTOR;
            }
            let f = OpenOptions::new().read(true).write(true).open(b.dir.join("sdx")).unwrap();
            let (front, back) = gpt(sectors, [9; 16], &parts);
            f.write_all_at(&front, 0).unwrap();
            f.write_all_at(&back, (sectors - 33) * SECTOR).unwrap();
            let at = good[2].first * SECTOR + MIB;
            f.write_all_at(b"the installation", at).unwrap();
            let macos = good[1].first * SECTOR;
            let login = login::tests::record(&f, macos, MIB);
            let mut target = target(&disk);
            if final_table_works {
                let now = read_table(&f, sectors).unwrap();
                target.tables = [record::table_sum(&now), record::table_sum(&final_table(&target, &now).unwrap())];
            }
            let rec = Record { format: record::FORMAT, installer: "i".into(), macos_build: BUILD.into(), serial: disk.serial.clone(), model: disk.model.clone(), size: SIZE, tables: target.tables.to_vec(), unique: UNIQUE, numbers: [1, 2, 3], layout: l, place: Place::Whole, license: String::new(), start: Start::MacOs, keyboard: String::new(), user: String::new(), full_name: String::new(), account: false, done: vec![], at: "write".into(), tries: 1, finishing: true, login: None };
            write_record_on(&b, &target, &rec, 1).unwrap();
            // (there is no boot partition to mount here, so it always ends with an error)
            let e = finish_on(&b, &target, Some(&login), &|_| {}).unwrap_err();
            assert!(!login::tests::read(&f, macos, &login).1.contains(&login::tests::ENTROPY[0]), "a drive without a loader keeps nothing of the password");
            let mut got = [0u8; 16];
            f.read_exact_at(&mut got, at).unwrap();
            assert_eq!(read_table(&f, sectors).unwrap().used().len(), if final_table_works { 2 } else { 3 });
            assert_eq!(&got == b"the installation", !final_table_works);
            // The loader has no name yet: the record is still there, passes with the table as it is now, and the same step
            // can be done again, although the build area's partition is gone.
            let part = |number: u32, p: &GptPart, kind: &str, pending: bool| Part { number, start: p.first * SECTOR, size: (p.last + 1 - p.first) * SECTOR, kind: kind.into(), name: p.name.into(), fs: String::new(), label: String::new(), reserved: false, blank: false, pending };
            let mut listed = disk.clone();
            listed.table = "GPT".into();
            listed.parts = if final_table_works {
                let p = layout_parts(sectors, &l, UNIQUE, true);
                let mut v = vec![part(1, &p[0], "EFI system", true), part(2, &p[1], "APFS", false)];
                v[0].fs = "FAT32".into();
                v
            } else {
                parts.iter().zip(1..).map(|(p, n)| part(n, p, "Linux filesystem", false)).collect()
            };
            let (found, counter, table) = record_on(&f, &listed).unwrap();
            assert_eq!((&found, counter), (&rec, 1));
            if final_table_works {
                assert_eq!(found.check(&disk, &table, "i", BUILD), Ok(()));
                let again = target_of(&disk, &found, &table).unwrap();
                assert_eq!((again.build, &again.tables[1]), (target.build, &target.tables[1]));
                assert_eq!([finish_on(&b, &again, Some(&login), &|_| {}).unwrap_err(), e].map(|e| e.ends_with("1 did not appear")), [true; 2], "only the loader is missing");
            }
        }
    }

    #[test]
    fn a_partition_of_another_drive_is_not_handed_to_a_tool() {
        let disk = chosen();
        let b = Bench::new("part", &disk, ("6", SIZE, "S1"));
        let read = || { let mut o = OpenOptions::new(); o.read(true); o };
        assert!(open_partition(&b, Path::new("/dev/sdx"), &disk, &read()).is_ok());
        b.swap();
        assert!(open_partition(&b, Path::new("/dev/sdx"), &disk, &read()).is_err());
    }
}
