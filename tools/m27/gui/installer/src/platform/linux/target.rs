//! Everything that writes to the chosen drive: wiping what was on it, the partition table, the encrypted build
//! area, the finished volume and boot files. Each step checks what it is about to write to.

use super::disks::{self, part_name};
use crate::model::*;
use crate::platform::{Note, Target};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const WORK: &str = "/run/anathema/work";
/// Where the target's boot partition is mounted from the moment the drive is prepared: the log is written there as
/// the installation goes, because the build area is encrypted with a key that only lives in memory.
pub const ESP_MNT: &str = "/run/anathema/esp";
pub const LOG_DIR: &str = "anathema-install-log";
const DM_NAME: &str = "anathema-build";
const SECTOR: u64 = 512;

const ESP_GUID: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
const APFS_GUID: &str = "7C3457EF-0000-11AA-AA11-00306543ECAC";
const LINUX_GUID: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";
const LUKS_GUID: &str = "CA7D7CCB-63ED-4C53-861C-1742536059CC";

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

pub fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// A GUID in the mixed byte order GPT stores.
fn guid_bytes(s: &str) -> [u8; 16] {
    let h: Vec<u8> = s.replace('-', "").as_bytes().chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap_or("0"), 16).unwrap_or(0)).collect();
    let mut b = [0u8; 16];
    b[0..4].copy_from_slice(&[h[3], h[2], h[1], h[0]]);
    b[4..6].copy_from_slice(&[h[5], h[4]]);
    b[6..8].copy_from_slice(&[h[7], h[6]]);
    b[8..16].copy_from_slice(&h[8..16]);
    b
}

#[derive(Clone, Debug, PartialEq)]
pub struct GptPart {
    pub kind: &'static str,
    pub unique: [u8; 16],
    pub first: u64,
    pub last: u64,
    pub name: &'static str,
}

/// The whole table for a disk of `sectors`: (protective MBR + primary header + entries, entries + backup header).
pub fn gpt(sectors: u64, disk_guid: [u8; 16], parts: &[GptPart]) -> (Vec<u8>, Vec<u8>) {
    let mut entries = vec![0u8; 128 * 128];
    for (i, p) in parts.iter().enumerate() {
        let e = &mut entries[i * 128..(i + 1) * 128];
        e[0..16].copy_from_slice(&guid_bytes(p.kind));
        e[16..32].copy_from_slice(&p.unique);
        e[32..40].copy_from_slice(&p.first.to_le_bytes());
        e[40..48].copy_from_slice(&p.last.to_le_bytes());
        for (k, u) in p.name.encode_utf16().take(36).enumerate() {
            e[56 + k * 2..58 + k * 2].copy_from_slice(&u.to_le_bytes());
        }
    }
    let header = |this: u64, other: u64, entries_lba: u64| {
        let mut h = vec![0u8; 512];
        h[0..8].copy_from_slice(b"EFI PART");
        h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        h[12..16].copy_from_slice(&92u32.to_le_bytes());
        h[24..32].copy_from_slice(&this.to_le_bytes());
        h[32..40].copy_from_slice(&other.to_le_bytes());
        h[40..48].copy_from_slice(&34u64.to_le_bytes());
        h[48..56].copy_from_slice(&(sectors - 34).to_le_bytes());
        h[56..72].copy_from_slice(&disk_guid);
        h[72..80].copy_from_slice(&entries_lba.to_le_bytes());
        h[80..84].copy_from_slice(&128u32.to_le_bytes());
        h[84..88].copy_from_slice(&128u32.to_le_bytes());
        h[88..92].copy_from_slice(&crc32(&entries).to_le_bytes());
        let c = crc32(&h[..92]);
        h[16..20].copy_from_slice(&c.to_le_bytes());
        h
    };
    let mut front = vec![0u8; 512];
    // the protective MBR: one partition of type EE over the whole disk
    front[446 + 1..446 + 4].copy_from_slice(&[0x00, 0x02, 0x00]);
    front[446 + 4] = 0xEE;
    front[446 + 5..446 + 8].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
    front[446 + 8..446 + 12].copy_from_slice(&1u32.to_le_bytes());
    front[446 + 12..446 + 16].copy_from_slice(&((sectors - 1).min(0xFFFF_FFFF) as u32).to_le_bytes());
    front[510] = 0x55;
    front[511] = 0xAA;
    front.extend(header(1, sectors - 1, 2));
    front.extend(&entries);
    let mut back = entries.clone();
    back.extend(header(sectors - 1, 1, sectors - 33));
    (front, back)
}

/// Where the three partitions go: boot, macOS, and the build area in what is left. All on 1 MiB boundaries.
pub fn layout_parts(sectors: u64, layout: &Layout, unique: [[u8; 16]; 3], final_types: bool) -> Vec<GptPart> {
    let mib = MIB / SECTOR;
    let esp_first = mib;
    let esp_last = esp_first + layout.esp / SECTOR - 1;
    let mac_first = (esp_last + 1).div_ceil(mib) * mib;
    let mac_last = mac_first + layout.macos / SECTOR - 1;
    let work_first = (mac_last + 1).div_ceil(mib) * mib;
    let work_last = (sectors - 34) / mib * mib - 1;
    // until the installation is verified nothing on the disk claims to be bootable
    let mut v = vec![
        GptPart { kind: if final_types { ESP_GUID } else { LINUX_GUID }, unique: unique[0], first: esp_first, last: esp_last, name: "EFI System Partition" },
        GptPart { kind: if final_types { APFS_GUID } else { LINUX_GUID }, unique: unique[1], first: mac_first, last: mac_last, name: "macOS" },
    ];
    if !final_types {
        v.push(GptPart { kind: LUKS_GUID, unique: unique[2], first: work_first, last: work_last, name: "anathema-build" });
    }
    v
}

fn reread(f: &File) {
    const BLKRRPART: libc::c_ulong = 0x125F;
    // the kernel may need a moment to let go of the old partitions
    for _ in 0..20 {
        if unsafe { libc::ioctl(f.as_raw_fd(), BLKRRPART as libc::Ioctl) } == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

fn wait_for(path: &Path) -> Result<(), String> {
    for _ in 0..100 {
        if path.exists() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err(format!("{} did not appear", path.display()))
}

fn write_gpt(dev: &File, sectors: u64, parts: &[GptPart], disk_guid: [u8; 16]) -> Result<(), String> {
    let (front, back) = gpt(sectors, disk_guid, parts);
    dev.write_all_at(&front, 0).map_err(err("writing the partition table"))?;
    dev.write_all_at(&back, (sectors - 33) * SECTOR).map_err(err("writing the backup partition table"))?;
    dev.sync_all().map_err(err("flushing"))?;
    reread(dev);
    Ok(())
}

// ---- the encrypted build area: dm-crypt through the device mapper's own ioctls --------------------------------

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

fn dm(cmd: libc::c_ulong, name: &str, table: Option<(u64, &str, &str)>) -> Result<u64, String> {
    assert_eq!(std::mem::size_of::<DmIoctl>(), 312);
    let ctl = OpenOptions::new().read(true).write(true).open("/dev/mapper/control").map_err(err("/dev/mapper/control"))?;
    let mut buf = vec![0u8; 312 + 4096];
    let (head, rest) = buf.split_at_mut(312);
    let io = unsafe { &mut *(head.as_mut_ptr() as *mut DmIoctl) };
    io.version = [4, 0, 0];
    io.data_size = (312 + 4096) as u32;
    io.data_start = 312;
    io.name[..name.len()].copy_from_slice(name.as_bytes());
    if let Some((sectors, target, params)) = table {
        io.target_count = 1;
        // dm_target_spec: start, length, status, next, type[16], then the parameters
        rest[0..8].copy_from_slice(&0u64.to_le_bytes());
        rest[8..16].copy_from_slice(&sectors.to_le_bytes());
        rest[24..24 + target.len()].copy_from_slice(target.as_bytes());
        rest[40..40 + params.len()].copy_from_slice(params.as_bytes());
        let next = (40 + params.len() + 1).div_ceil(8) * 8;
        rest[20..24].copy_from_slice(&(next as u32).to_le_bytes());
    }
    let r = unsafe { libc::ioctl(ctl.as_raw_fd(), cmd as libc::Ioctl, buf.as_mut_ptr()) };
    // the key was in that buffer
    let dev = unsafe { &*(buf.as_ptr() as *const DmIoctl) }.dev;
    buf.iter_mut().for_each(|b| *b = 0);
    if r != 0 {
        return Err(format!("device mapper: {}", std::io::Error::last_os_error()));
    }
    Ok(dev)
}

/// Opens `part` as an encrypted device with a key that exists nowhere else, and returns the device to use.
fn crypt_open(part: &Path, key: &[u8]) -> Result<PathBuf, String> {
    let st = fs::metadata(part).map_err(err("the build partition"))?;
    use std::os::unix::fs::MetadataExt;
    let (major, minor) = (libc::major(st.rdev()), libc::minor(st.rdev()));
    let sectors = {
        let f = File::open(part).map_err(err("the build partition"))?;
        blk_size(&f)? / SECTOR
    };
    let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
    let params = format!("aes-xts-plain64 {hex} 0 {major}:{minor} 0 1 allow_discards");
    let _ = dm(DM_DEV_REMOVE, DM_NAME, None);
    dm(DM_DEV_CREATE, DM_NAME, None)?;
    let r = dm(DM_TABLE_LOAD, DM_NAME, Some((sectors, "crypt", &params))).and_then(|_| dm(DM_DEV_SUSPEND, DM_NAME, None));
    match r {
        Ok(dev) => {
            // the device number as the kernel encodes it for user space: minor in the low 8 bits and from bit 20
            let minor = (dev & 0xff) | ((dev >> 12) & 0xfff00);
            let p = PathBuf::from(format!("/dev/dm-{minor}"));
            wait_for(&p)?;
            Ok(p)
        }
        Err(e) => {
            let _ = dm(DM_DEV_REMOVE, DM_NAME, None);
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

// ---- the steps ---------------------------------------------------------------------------------------------

/// Checks the drive is still the one that was chosen, wipes what marks its old contents, lays out the three
/// partitions and mounts the encrypted build area.
pub fn prepare(disk: &Disk, layout: Layout, note: Note) -> Result<Target, String> {
    // the last look before the first write
    let now = disks::list();
    let cur = now.iter().find(|d| d.id == disk.id).ok_or("the drive is no longer there")?;
    if !cur.same_as(disk) {
        return Err("the drive is not the one that was chosen (serial, size or model changed)".into());
    }
    if let Some(r) = &cur.refusal {
        return Err(format!("the drive may not be used: {r:?}"));
    }
    let path = format!("/dev/{}", disk.id);
    let dev = OpenOptions::new().read(true).write(true).custom_flags_excl().open(&path).map_err(err(&path))?;
    let size = blk_size(&dev)?;
    if size != disk.size {
        return Err(format!("the drive's size is {size}, not {}", disk.size));
    }
    // a drive with data is allowed after the confirmation: what identifies its old contents goes first, so no
    // stale file system or table is ever found again in the new layout
    note(&format!("erasing the partition table and signatures of {} partitions", cur.parts.len()));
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

    note("creating the partitions");
    let r = random(64)?;
    let unique = [r[0..16].try_into().unwrap(), r[16..32].try_into().unwrap(), r[32..48].try_into().unwrap()];
    let parts = layout_parts(size / SECTOR, &layout, unique, false);
    write_gpt(&dev, size / SECTOR, &parts, r[48..64].try_into().unwrap())?;
    let dev_of = |n: u32| PathBuf::from(format!("/dev/{}", part_name(&disk.id, n)));
    for (n, p) in parts.iter().enumerate() {
        let node = dev_of(n as u32 + 1);
        wait_for(&node)?;
        let f = File::open(&node).map_err(err("a new partition"))?;
        let want = (p.last - p.first + 1) * SECTOR;
        if blk_size(&f)? != want {
            return Err(format!("{} is not the size it was made", node.display()));
        }
    }

    // the drive is let go of here: the kernel cannot claim a partition for the encrypted mapping while the whole
    // drive is held exclusively
    drop(dev);
    note("opening the encrypted build area");
    let key = random(64)?;
    let mapped = crypt_open(&dev_of(3), &key)?;
    run("mke2fs", &["-q", "-t", "ext4", "-m", "0", "-E", "nodiscard,lazy_itable_init=1,lazy_journal_init=1", "-F", &mapped.display().to_string()])?;
    fs::create_dir_all(WORK).map_err(err(WORK))?;
    // with discard: what the build deletes is given back to the drive (and, in a test VM, to the host)
    run("mount", &["-t", "ext4", "-o", "noatime,nodev,nosuid,discard", &mapped.display().to_string(), WORK])?;
    for d in ["cache", "out", "tmp"] {
        fs::create_dir_all(Path::new(WORK).join(d)).map_err(err("the build area"))?;
    }
    // The boot partition is made now, not at the end: it is the one place on this drive that can be read without a
    // key, and the installer's log goes there while it works. Written through at once (flush), so a PC that goes
    // off without warning leaves the log up to its last seconds.
    note("making the boot partition (the log of this installation is kept on it)");
    let esp = dev_of(1).display().to_string();
    run("mkfs.vfat", &["-n", "EFI", &esp])?;
    fs::create_dir_all(ESP_MNT).map_err(err(ESP_MNT))?;
    run("mount", &["-t", "vfat", "-o", "nodev,nosuid,noexec,flush", &esp, ESP_MNT])?;
    fs::create_dir_all(Path::new(ESP_MNT).join(LOG_DIR)).map_err(err("the log folder"))?;
    Ok(Target { disk: disk.clone(), layout, work: WORK.into(), esp_dev: dev_of(1), macos_dev: dev_of(2) })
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
    fs::read_to_string("/proc/mounts").unwrap_or_default().lines().any(|l| l.split(' ').nth(1) == Some(ESP_MNT))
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
        let dst = OpenOptions::new().read(true).write(true).open(&target.macos_dev).map_err(err("the macOS partition"))?;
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
        // is only checked that an APFS container really starts there
        let dst = File::open(&target.macos_dev).map_err(err("the macOS partition"))?;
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
        run("mount", &["-t", "vfat", "-o", "nodev,nosuid,noexec,flush", &target.esp_dev.display().to_string(), ESP_MNT])?;
    }
    let mnt = ESP_MNT;
    // The loader goes on last. Until it is there the partition holds nothing a PC can start, so a drive that lost
    // power in the middle is never started as a half-made macOS; it is offered for erasing instead.
    let data = copy_tree(&tree.join("anathema"), &Path::new(mnt).join("anathema"))?;
    unsafe { libc::sync() };
    let bytes = data + copy_tree(&tree.join("EFI"), &Path::new(mnt).join("EFI"))?;
    unsafe { libc::sync() };
    note(&format!("boot files written: {}", human_size(bytes)));
    Ok(())
}

/// Unmounts and destroys the build area. With `ok`, also gives the partitions their real types, which is what
/// makes the drive bootable: until here nothing on it claimed to be.
pub fn finish(target: &Target, ok: bool, note: Note) -> Result<(), String> {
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
    if Path::new(WORK).exists() && fs::read_to_string("/proc/mounts").unwrap_or_default().lines().any(|l| l.split(' ').nth(1) == Some(WORK)) {
        note("closing the build area");
        keep(run("umount", &[WORK]).or_else(|_| run("umount", &["-l", WORK])));
    }
    // with the mapping gone its key is gone: what the build left behind cannot be read by anyone
    let _ = dm(DM_DEV_REMOVE, DM_NAME, None);
    let path = format!("/dev/{}", target.disk.id);
    let dev = OpenOptions::new().read(true).write(true).open(&path).map_err(err(&path))?;
    let size = blk_size(&dev)?;
    if size != target.disk.size || disks::list().iter().find(|d| d.id == target.disk.id).is_none_or(|d| d.serial != target.disk.serial) {
        return Err("the drive changed while it was being installed to".into());
    }
    // The build area's blocks are handed back to the drive (TRIM): an SSD gets its spare room back, and what was
    // there is gone for good. A drive that cannot do this says so and nothing is lost by it.
    {
        const BLKDISCARD: libc::c_ulong = 0x1277;
        let area = layout_parts(size / SECTOR, &target.layout, [[0; 16]; 3], false);
        let range = [area[2].first * SECTOR, (area[2].last + 1 - area[2].first) * SECTOR];
        if unsafe { libc::ioctl(dev.as_raw_fd(), BLKDISCARD as libc::Ioctl, &range) } == 0 {
            note("the build area was given back to the drive");
        }
    }
    if ok {
        note("marking the drive bootable");
        // the same partitions with the same ids, now as what they are; the build area is not among them
        let mut head = vec![0u8; 34 * 512];
        dev.read_exact_at(&mut head, 0).map_err(err("reading the partition table"))?;
        let unique = |n: usize| -> [u8; 16] { head[1024 + n * 128 + 16..1024 + n * 128 + 32].try_into().unwrap() };
        let disk_guid: [u8; 16] = head[512 + 56..512 + 72].try_into().unwrap();
        let parts = layout_parts(size / SECTOR, &target.layout, [unique(0), unique(1), unique(2)], true);
        // a few megabytes at the front of the old build area, so nothing there looks like a file system
        let old = layout_parts(size / SECTOR, &target.layout, [unique(0), unique(1), unique(2)], false);
        keep(zero(&dev, old[2].first * SECTOR, 4 * MIB));
        keep(write_gpt(&dev, size / SECTOR, &parts, disk_guid));
    }
    let _ = dev.sync_all();
    unsafe { libc::sync() };
    match first_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!((p[1].last - p[1].first + 1) * 512, l.macos);
        assert!((p[2].last - p[2].first + 1) * 512 >= SCRATCH_SIZE - 4 * MIB, "the build area is as large as promised");
        // finished: two partitions, the same places and ids, their real types
        let f = layout_parts(sectors, &l, [[1; 16], [2; 16], [3; 16]], true);
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].first, f[0].last, f[0].unique), (p[0].first, p[0].last, p[0].unique));
        assert_eq!((f[1].first, f[1].last, f[1].unique), (p[1].first, p[1].last, p[1].unique));
        assert_eq!((f[0].kind, f[1].kind), (ESP_GUID, APFS_GUID));
        assert_ne!(p[0].kind, ESP_GUID, "nothing claims to be bootable before the end");
    }

    #[test]
    fn a_written_table_reads_back_as_valid_gpt() {
        let sectors = 2_000_000u64;
        let l = Layout { esp: 200 * MIB, macos: 400 * MIB, scratch: 0 };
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
}
