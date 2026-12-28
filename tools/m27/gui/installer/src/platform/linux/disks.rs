//! The drives of this PC, read from sysfs and from the drives themselves, read-only: what each is, what is on
//! it, and whether macOS may go on it.

use crate::model::*;
use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

fn rd(p: impl AsRef<Path>) -> String {
    fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn rd_u64(p: impl AsRef<Path>) -> u64 {
    rd(p).parse().unwrap_or(0)
}

/// The partition device of `disk`: sda + 1 = sda1, nvme0n1 + 1 = nvme0n1p1.
pub fn part_name(disk: &str, n: u32) -> String {
    if disk.chars().last().is_some_and(|c| c.is_ascii_digit()) { format!("{disk}p{n}") } else { format!("{disk}{n}") }
}

fn serial_of(name: &str) -> String {
    serial_in(&format!("/sys/block/{name}"))
}

/// `base`: the drive's folder in sysfs.
fn serial_in(base: &str) -> String {
    let serial = scsi_serial(base);
    if on_usb(Path::new(base)) {
        usb_serial(&serial, Path::new(base), Path::new("/sys/block"))
    } else if serial.is_empty() {
        pvscsi_place(Path::new(base)).unwrap_or_default()
    } else {
        serial
    }
}

/// VMware gives its virtual SCSI disks a number only if the machine's file says disk.EnableUUID, which hardly anybody
/// sets. Such a disk can't be swapped for another behind the same place, so the place on the controller tells it apart.
fn pvscsi_place(base: &Path) -> Option<String> {
    let path = fs::canonicalize(base).ok()?;
    let card = path.ancestors().find(|p| rd(p.join("vendor")) == "0x15ad" && rd(p.join("device")) == "0x07c0")?;
    // host:channel:target:unit; the host's number is only the order the drivers came in
    let at = path.ancestors().filter_map(|p| p.file_name()?.to_str()).find(|n| n.split(':').count() == 4 && n.split(':').all(|x| x.parse::<u32>().is_ok()))?;
    let unit: Vec<&str> = at.split(':').skip(2).collect();
    Some(format!("{} disk {}", card.file_name()?.to_str()?, unit.join(".")))
}

fn on_usb(base: &Path) -> bool {
    fs::canonicalize(base).is_ok_and(|p| p.display().to_string().contains("/usb"))
}

/// The serial number of the drive behind a device number, if that is still the drive with this `generation`.
pub fn serial_of_device(major: u32, minor: u32, generation: &str) -> Result<String, String> {
    let base = format!("/sys/dev/block/{major}:{minor}");
    let now = rd(format!("{base}/diskseq"));
    if now.is_empty() || now != generation {
        return Err("the drive is no longer there".into());
    }
    Ok(serial_in(&base))
}

fn scsi_serial(base: &str) -> String {
    for f in ["device/serial", "serial"] {
        let s = rd(format!("{base}/{f}"));
        if !s.is_empty() {
            return s;
        }
    }
    // SCSI and SATA: the unit serial number page, a 4 byte header then the text
    if let Ok(b) = fs::read(format!("{base}/device/vpd_pg80")) {
        let s = String::from_utf8_lossy(b.get(4..).unwrap_or_default()).trim().to_string();
        if !s.is_empty() {
            return s;
        }
    }
    let w = rd(format!("{base}/device/wwid"));
    if w.is_empty() { rd(format!("{base}/wwid")) } else { w }
}

/// The serial number of a drive on USB, empty if it has none that tells it from others. The kernel does not ask plain USB
/// sticks for the SCSI page, so theirs is the one of the USB device.
fn usb_serial(scsi: &str, base: &Path, blocks: &Path) -> String {
    if telling(scsi) {
        return scsi.to_string();
    }
    let Some(device) = usb_device(base) else { return String::new() };
    // a card reader gives all its slots the one number, also for the empty slots: it says nothing about the card
    let slots = fs::read_dir(blocks).map(|d| d.flatten().filter(|e| usb_device(&e.path()).as_ref() == Some(&device)).count()).unwrap_or(0);
    let number = rd(device.join("serial"));
    if slots == 1 && telling(&number) { number } else { String::new() }
}

/// The USB device a drive hangs on: the nearest one above it, never the hub or dock that one is plugged into.
fn usb_device(base: &Path) -> Option<PathBuf> {
    fs::canonicalize(base).ok()?.ancestors().find(|p| p.join("idVendor").is_file()).map(Path::to_path_buf)
}

/// Can be shown and compared, and is not one character over and over, as cheap sticks have it.
fn telling(serial: &str) -> bool {
    let mut chars = serial.chars().filter(|c| c.is_ascii_alphanumeric());
    let first = chars.next();
    serial.chars().all(|c| c.is_ascii_graphic() || c == ' ') && chars.any(|c| Some(c) != first)
}

/// Two attached drives with one number: the number on the screen does not say which of them is meant, so none of those on
/// USB is a target. (Internal drives with the same number keep being told apart by what else is known of them.)
fn refuse_same_serials(drives: &mut [Disk]) {
    let serials: Vec<String> = drives.iter().map(|d| d.serial.clone()).collect();
    for d in drives.iter_mut().filter(|d| d.bus == Bus::Usb && d.refusal.is_none()) {
        if serials.iter().filter(|s| **s == d.serial).count() > 1 {
            d.refusal = Some(Refusal::SameSerial);
        }
    }
}

fn bus_of(name: &str) -> Bus {
    let path = fs::canonicalize(format!("/sys/block/{name}")).map(|p| p.display().to_string()).unwrap_or_default();
    if path.contains("/usb") {
        Bus::Usb
    } else if name.starts_with("nvme") {
        Bus::Nvme
    } else if name.starts_with("mmcblk") {
        Bus::Mmc
    } else if name.starts_with("vd") || path.contains("/virtio") {
        Bus::Virtual
    } else if path.contains("/ata") {
        Bus::Sata
    } else {
        Bus::Other
    }
}

/// Whether the drive the installer came from (`name` under `block`) is still in the PC. What it looks like is kept in
/// `seen` the first time, because a drive that is pulled out and put back gets another name. Only a drive that can be
/// pulled out is followed: a virtual machine's disk cannot, and the page must not ask for it.
pub(super) fn start_drive(block: &Path, name: &str, seen: &std::sync::OnceLock<Option<(String, String)>>) -> StartDrive {
    let look = |base: &Path| {
        let size = rd(base.join("size").display().to_string());
        // a card reader stays when its card is taken out, with a size of 0
        (size != "0" && !size.is_empty()).then(|| (rd(base.join("device/model").display().to_string()), size))
    };
    let seen = seen.get_or_init(|| {
        let base = block.join(name);
        let pluggable = !name.is_empty()
            && (rd(base.join("removable").display().to_string()) == "1"
                || comes_out(&base)
                || fs::canonicalize(&base).is_ok_and(|p| p.components().any(|c| c.as_os_str().to_string_lossy().starts_with("usb"))));
        if pluggable { look(&base) } else { None }
    });
    let Some(seen) = seen else { return StartDrive::Unknown };
    let there = fs::read_dir(block).into_iter().flatten().flatten().any(|e| look(&e.path()).as_ref() == Some(seen));
    if there { StartDrive::In } else { StartDrive::Out }
}

/// Can be taken out although the kernel's own `removable` flag says 0: that flag is never set for a card in the PC's own
/// reader (mmcblk), nor for a drive in a Thunderbolt or USB4 box, which is an NVMe drive like the ones inside.
fn comes_out(base: &Path) -> bool {
    if rd(base.join("device/type")).starts_with("SD") {
        return true;
    }
    // the kernel marks what hangs on a port that leads outside
    fs::canonicalize(base).is_ok_and(|p| p.ancestors().skip(1).any(|a| rd(a.join("removable")) == "removable"))
}

fn guid(b: &[u8]) -> String {
    format!("{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{}", u32::from_le_bytes([b[0], b[1], b[2], b[3]]), u16::from_le_bytes([b[4], b[5]]), u16::from_le_bytes([b[6], b[7]]), b[8], b[9], b[10..16].iter().map(|x| format!("{x:02X}")).collect::<String>())
}

fn gpt_kind(g: &str) -> &'static str {
    match g {
        "C12A7328-F81F-11D2-BA4B-00A0C93EC93B" => "EFI system",
        "E3C9E316-0B5C-4DB8-817D-F92DF00215AE" => "Microsoft reserved",
        "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7" => "Microsoft basic data",
        "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC" => "Windows recovery",
        "0FC63DAF-8483-4772-8E79-3D69D8477DE4" => "Linux filesystem",
        "4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709" => "Linux root",
        "933AC7E1-2EB4-4F13-B844-0E14E2AEF915" => "Linux home",
        "0657FD6D-A4AB-43C4-84E5-0933C84B4F4F" => "Linux swap",
        "E6D6D379-F507-44C2-A23C-238F2A3DF928" => "Linux LVM",
        "CA7D7CCB-63ED-4C53-861C-1742536059CC" => "Encrypted Linux",
        "7C3457EF-0000-11AA-AA11-00306543ECAC" => "APFS",
        "48465300-0000-11AA-AA11-00306543ECAC" => "Mac OS Extended",
        "426F6F74-0000-11AA-AA11-00306543ECAC" => "Apple boot",
        "21686148-6449-6E6F-744E-656564454649" => "BIOS boot",
        _ => "",
    }
}

fn mbr_kind(t: u8) -> &'static str {
    match t {
        0x07 => "Windows (NTFS or exFAT)",
        0x0b | 0x0c | 0x0e | 0x06 => "FAT",
        0x82 => "Linux swap",
        0x83 => "Linux",
        0x8e => "Linux LVM",
        0xaf => "Mac OS Extended",
        0xef => "EFI system",
        0x05 | 0x0f => "Extended",
        0x27 => "Windows recovery",
        _ => "",
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string()
}

/// What file system starts at `off` of `f`, and its label: recognised by its signature, nothing is mounted.
pub fn probe(f: &File, off: u64) -> (String, String) {
    let mut b = vec![0u8; 68 * 1024];
    let n = f.read_at(&mut b, off).unwrap_or(0);
    b.truncate(n);
    let at = |o: usize, s: &[u8]| b.get(o..o + s.len()) == Some(s);
    let le16 = |o: usize| b.get(o..o + 2).map(|x| u16::from_le_bytes([x[0], x[1]])).unwrap_or(0);
    let le32 = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])).unwrap_or(0);
    let label = |o: usize, len: usize| b.get(o..o + len).map(text).unwrap_or_default();
    let fs = |name: &str, l: String| (name.to_string(), l);
    if at(3, b"NTFS    ") {
        return fs("NTFS", String::new());
    }
    if at(3, b"-FVE-FS-") {
        return fs("BitLocker", String::new());
    }
    if at(3, b"ReFS\0\0\0\0") {
        return fs("ReFS", String::new());
    }
    if at(3, b"EXFAT   ") {
        return fs("exFAT", String::new());
    }
    if at(0, b"LUKS\xba\xbe") {
        return fs("encrypted (LUKS)", String::new());
    }
    if at(0, b"XFSB") {
        return fs("XFS", label(108, 12));
    }
    if at(32, b"NXSB") {
        return fs("APFS", String::new());
    }
    if at(1024, b"H+") || at(1024, b"HX") {
        return fs("Mac OS Extended", String::new());
    }
    if le16(1080) == 0xEF53 {
        let (compat, incompat) = (le32(1116), le32(1120));
        let kind = if incompat & 0x40 != 0 { "ext4" } else if compat & 0x4 != 0 { "ext3" } else { "ext2" };
        return fs(kind, label(1144, 16));
    }
    if le32(1024) == 0xF2F5_2010 {
        return fs("F2FS", String::new());
    }
    if at(65600, b"_BHRfS_M") {
        return fs("Btrfs", label(65536 + 299, 64));
    }
    if at(4086, b"SWAPSPACE2") {
        return fs("swap", String::new());
    }
    if at(512, b"LABELONE") {
        return fs("LVM", String::new());
    }
    if b.len() > 512 && b[510] == 0x55 && b[511] == 0xAA {
        let l = |o: usize| {
            let s = label(o, 11);
            if s == "NO NAME" { String::new() } else { s }
        };
        if at(82, b"FAT32") {
            return fs("FAT32", l(71));
        }
        if at(54, b"FAT16") || at(54, b"FAT12") || at(54, b"FAT") {
            return fs("FAT", l(43));
        }
    }
    (String::new(), String::new())
}

/// Added to the boot file names of a partition that could not be read in full.
const UNREADABLE: &str = "?unreadable";

/// The proof that an installation never finished: our folder is on this boot partition, and the loader is there under the
/// name it keeps until the very last step (the folder `loader-pending` here, `BOOTX64.LDR` in the text installer). If
/// `EFI/BOOT/BOOTX64.EFI` exists the install is finished whatever is left over: a rename on FAT adds the new name
/// before it removes the old one, so a cut in that moment leaves both. For the same reason a waiting folder beside any
/// `EFI` folder is no proof: the loader may have been in there and be lost or renamed since.
fn loader_waits(names: &[String]) -> bool {
    let has = |n: &str| names.iter().any(|x| x == n);
    let folder_waits = names.iter().any(|n| n.starts_with("ANATHEMA/LOADER")) && !has("EFI");
    has("ANATHEMA") && (folder_waits || has("EFI/BOOT/BOOTX64.LDR")) && !has("EFI/BOOT/BOOTX64.EFI") && !has("EFI/ANATHEMA/BOOTX64.EFI") && !has(UNREADABLE)
}

/// A boot partition with a finished Anathema on it and no other system's folder. macOS's own EFI/APPLE may be there.
fn holds_only_ours(names: &[String]) -> bool {
    let has = |n: &str| names.iter().any(|x| x == n);
    let others = names.iter().filter_map(|n| n.strip_prefix("EFI/")).any(|n| !n.contains('/') && !["BOOT", "ANATHEMA", "APPLE"].contains(&n));
    has("ANATHEMA/XKERNEL") && (has("EFI/BOOT/BOOTX64.EFI") || has("EFI/ANATHEMA/BOOTX64.EFI")) && !others && !has(UNREADABLE)
}

/// Where a FAT volume keeps what a reader of names needs, in bytes from the start of the drive.
struct FatPlaces {
    bits: u64,
    /// size of a cluster
    cluster: u64,
    table: u64,
    /// cluster 2
    data: u64,
    /// cluster numbers below this are in the table and on the volume
    end: u64,
    /// FAT32: the root folder's first cluster. FAT12 and FAT16: unused, the root has a place of its own.
    root: u64,
    /// FAT12 and FAT16: place and length of the root folder
    fixed_root: Option<(u64, u64)>,
}

/// None: no FAT here. Err: a FAT whose boot sector cannot be right. Nothing it says is trusted.
fn fat_places(f: &File, off: u64) -> Option<Result<FatPlaces, ()>> {
    let mut bs = [0u8; 512];
    if f.read_at(&mut bs, off).unwrap_or(0) != 512 {
        return None;
    }
    let n16 = |i: usize| u64::from(u16::from_le_bytes([bs[i], bs[i + 1]]));
    let n32 = |i: usize| u64::from(u32::from_le_bytes([bs[i], bs[i + 1], bs[i + 2], bs[i + 3]]));
    let fat32 = &bs[82..87] == b"FAT32";
    if !fat32 && (bs[510..] != [0x55, 0xAA] || &bs[54..57] != b"FAT") {
        return None;
    }
    let (bps, spc, reserved, fats) = (n16(11), u64::from(bs[13]), n16(14), u64::from(bs[16]));
    // FAT32 has no 16-bit size of its table (Linux tells it by that too: some are made with fewer clusters than the
    // specification asks); of FAT12 and FAT16 the number of clusters alone says which it is, never the label.
    let wide = n16(22) == 0;
    let fat_size = if wide { n32(36) } else { n16(22) };
    if !matches!(bps, 512 | 1024 | 2048 | 4096) || !spc.is_power_of_two() || fat_size == 0 || (wide && !fat32) {
        return Some(Err(()));
    }
    let table = off + reserved * bps;
    if wide {
        let data = table + fats * fat_size * bps;
        return Some(Ok(FatPlaces { bits: 32, cluster: spc * bps, table, data, end: (fat_size * bps / 4).min(0x0FFF_FFF7), root: n32(44), fixed_root: None }));
    }
    let roots = n16(17);
    let root_at = reserved + fats * fat_size;
    let first_data = root_at + (roots * 32).div_ceil(bps);
    let all = if n16(19) != 0 { n16(19) } else { n32(32) };
    let clusters = all.saturating_sub(first_data) / spc;
    if reserved == 0 || fats == 0 || roots == 0 || clusters == 0 || clusters >= 65525 {
        return Some(Err(()));
    }
    let bits = if clusters < 4085 { 12 } else { 16 };
    let end = (clusters + 2).min(fat_size * bps * 8 / bits);
    Some(Ok(FatPlaces { bits, cluster: spc * bps, table, data: off + first_data * bps, end, root: 0, fixed_root: Some((off + root_at * bps, roots * 32)) }))
}

/// The long names of the folders in a folder's bytes, upper case. A name counts only if all its parts stand in order
/// before the entry it belongs to and carry that entry's checksum: what an older system leaves of a long name does not.
fn long_folder_names(b: &[u8]) -> Vec<String> {
    let mut found = vec![];
    let mut name: Vec<u16> = vec![];
    // the number of the part that has to come next (0: the name is whole) and the checksum every part carries
    let mut open: Option<(u8, u8)> = None;
    for e in b.chunks_exact(32).take_while(|e| e[0] != 0) {
        if e[0] != 0xE5 && e[11] & 0x3F == 0x0F {
            // the last part comes first, marked with 0x40; 20 parts are the 255 characters a name may have
            if e[0] & 0xC0 == 0x40 && (1..=20).contains(&(e[0] & 0x3F)) {
                name.clear();
                open = Some((e[0] & 0x3F, e[13]));
            }
            open = match open {
                Some((n, sum)) if n > 0 && e[0] & 0x3F == n && e[13] == sum => {
                    let part = [&e[1..11], &e[14..26], &e[28..32]].concat();
                    name.splice(0..0, part.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
                    Some((n - 1, sum))
                }
                _ => None,
            };
            continue;
        }
        let sum = e[..11].iter().fold(0u8, |s, c| s.rotate_right(1).wrapping_add(*c));
        if e[0] != 0xE5 && e[11] & 0x18 == 0x10 && open == Some((0, sum)) {
            let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            found.push(String::from_utf16_lossy(&name[..end]).to_uppercase());
        }
        open = None;
    }
    found
}

/// The names in the root of a FAT volume (12, 16 or 32) and in its EFI folder, upper case: enough to tell whose boot
/// files are on an EFI system partition, without mounting it.
fn fat_boot_names(f: &File, off: u64) -> Vec<String> {
    let v = match fat_places(f, off) {
        None => return vec![],
        Some(Err(())) => return vec![UNREADABLE.to_string()],
        Some(Ok(v)) => v,
    };
    let failed = std::cell::Cell::new(false);
    let cluster = |c: u64| -> Vec<u8> {
        let mut b = vec![0u8; v.cluster as usize];
        if !f.read_at(&mut b, v.data + (c.saturating_sub(2)) * v.cluster).is_ok_and(|n| n == b.len()) {
            failed.set(true);
        }
        b
    };
    // the cluster after `c` in the first allocation table, None at the end of the chain
    let next = |c: u64| -> Option<u64> {
        let mut b = [0u8; 4];
        // a FAT12 entry is a byte and a half: two of them share three bytes
        let (at, len) = match v.bits {
            12 => (c + c / 2, 2),
            16 => (c * 2, 2),
            _ => (c * 4, 4),
        };
        let read = f.read_exact_at(&mut b[..len], v.table + at);
        let n = u32::from_le_bytes(b);
        let n = u64::from(match v.bits {
            12 if c % 2 == 1 => n >> 4,
            12 => n & 0xFFF,
            _ => n & 0x0FFF_FFFF,
        });
        let last = match v.bits {
            12 => 0xFF8,
            16 => 0xFFF8,
            _ => 0x0FFF_FFF8,
        };
        match n {
            n if read.is_ok() && n >= last => None,
            n if read.is_ok() && (2..v.end).contains(&n) => Some(n),
            _ => {
                failed.set(true);
                None
            }
        }
    };
    // A whole folder: a 200 MiB volume has clusters of 512 bytes, so sixteen entries fill one. An entry that starts with
    // zero ends the folder. A folder of more than 65536 entries does not exist on FAT: that chain runs in a circle.
    let folder = |first: u64| -> Vec<u8> {
        let (mut all, mut at) = (vec![], Some(first));
        while let Some(c) = at {
            if c < 2 || all.len() >= 65536 * 32 {
                failed.set(true);
                break;
            }
            let b = cluster(c);
            let ends = b.chunks_exact(32).any(|e| e[0] == 0);
            all.extend(b);
            at = if ends { None } else { next(c) };
        }
        all
    };
    let parse = |b: &[u8]| -> Vec<(String, u64, bool)> {
        b.chunks_exact(32).take_while(|e| e[0] != 0).filter(|e| e[0] != 0xE5 && e[11] & 0x0F != 0x0F && e[11] & 0x08 == 0).map(|e| {
            let name = text(&e[0..8]);
            let ext = text(&e[8..11]);
            let first = (u16::from_le_bytes([e[20], e[21]]) as u64) << 16 | u16::from_le_bytes([e[26], e[27]]) as u64;
            (if ext.is_empty() { name } else { format!("{name}.{ext}") }, first, e[11] & 0x10 != 0)
        }).collect()
    };
    let entries = |c: u64| parse(&folder(c));
    let root = match v.fixed_root {
        None => entries(v.root),
        // at most 65535 entries: the boot sector's number has 16 bits
        Some((at, len)) => {
            let mut b = vec![0u8; len as usize];
            if f.read_exact_at(&mut b, at).is_err() {
                failed.set(true);
                b.fill(0);
            }
            parse(&b)
        }
    };
    let mut names = vec![];
    for (name, first, dir) in root {
        names.push(name.clone());
        if name == "ANATHEMA" && dir {
            // the loader's folder waits here (as LOADER~1) until the very last step of an installation
            names.extend(entries(first).iter().filter(|(n, ..)| !n.starts_with('.')).map(|(n, ..)| format!("ANATHEMA/{n}")));
        }
        if name == "EFI" && dir {
            let bytes = folder(first);
            let efi = parse(&bytes);
            names.extend(efi.iter().filter(|(n, ..)| !n.starts_with('.')).map(|(n, ..)| format!("EFI/{n}")));
            // beside the short names, never instead: LINUXM~1 alone says nothing about whose folder it is
            names.extend(long_folder_names(&bytes).iter().map(|n| format!("EFI/{n}")));
            // the loader is a file in EFI/BOOT: whether it is there says whether an installation was finished
            for folder in ["BOOT", "ANATHEMA", "MICROSOFT"] {
                if let Some((_, at, true)) = efi.iter().find(|(n, _, d)| n == folder && *d) {
                    names.extend(entries(*at).into_iter().filter(|(n, ..)| !n.starts_with('.')).map(|(n, ..)| format!("EFI/{folder}/{n}")));
                }
            }
        }
    }
    if failed.get() {
        // a read that failed says nothing about what is there: callers treat the boot files as unknown, not as missing
        names.push(UNREADABLE.to_string());
    }
    names
}

/// The first and the last megabyte of a range are zeros: no file system, volume or RAID signature of any kind.
fn zero_ends(f: &File, start: u64, size: u64) -> bool {
    let mut b = vec![0u8; MIB as usize];
    [start, start + size - MIB].iter().all(|&off| f.read_at(&mut b, off).is_ok_and(|n| n == b.len()) && b.iter().all(|&x| x == 0))
}

/// A drive that is really empty: every byte read from the first and the last megabyte and from sixteen places between
/// is zero, and every read worked. A drive that cannot be read, or holds anything at all (a table of any kind, a
/// VeraCrypt or dm-crypt volume, a RAID member, ZFS, a backup of something) is not blank, and is not offered.
fn blank_everywhere(name: &str, size: u64) -> bool {
    File::open(format!("/dev/{name}")).is_ok_and(|f| blank_file(&f, size))
}

fn blank_file(f: &File, size: u64) -> bool {
    size >= 4 * MIB && zeros_at(f, &[0, size - MIB]) && blank_between(f, size)
}

/// The same for the places between the first and the last MiB, which hold the two copies of a partition table: is a drive
/// with an empty table really empty?
fn blank_between(f: &File, size: u64) -> bool {
    size >= 4 * MIB && zeros_at(f, &places_between(size))
}

/// Sixteen places spread over a drive, a MiB each.
pub fn places_between(size: u64) -> Vec<u64> {
    (1..=16).map(|i| (size / 17 * i) & !(MIB - 1)).collect()
}

fn zeros_at(f: &File, at: &[u64]) -> bool {
    let mut b = vec![0u8; MIB as usize];
    at.iter().all(|&off| f.read_exact_at(&mut b, off).is_ok() && b.iter().all(|&x| x == 0))
}

/// A drive without partitions that is not empty either. One that cannot be read counts too: nobody knows what is on it.
fn unrecognised(f: std::io::Result<File>, size: u64, table: &str, parts: &[Part]) -> bool {
    let no_table = table.is_empty() || table == "none";
    parts.is_empty() && !f.is_ok_and(|f| if no_table { blank_file(&f, size) } else { blank_between(&f, size) })
}

/// The id a drive's table gives it: the GPT's, or the MBR's signature. Empty when there is none, or it is all zeros.
fn table_guid(f: &File, table: &str) -> String {
    let mut b = [0u8; 1024];
    if f.read_exact_at(&mut b, 0).is_err() {
        return String::new();
    }
    match table {
        "GPT" if b[568..584] != [0; 16] => guid(&b[568..584]),
        "MBR" if b[440..444] != [0; 4] => format!("mbr-{:08X}", u32::from_le_bytes([b[440], b[441], b[442], b[443]])),
        _ => String::new(),
    }
}

fn partitions(name: &str, size: u64) -> (String, Vec<Part>, Vec<String>) {
    let Ok(f) = File::open(format!("/dev/{name}")) else { return (String::new(), vec![], vec![]) };
    let mut head = vec![0u8; 34 * 512];
    if f.read_at(&mut head, 0).unwrap_or(0) < 1024 {
        return (String::new(), vec![], vec![]);
    }
    let mut parts = vec![];
    let mut boot_names = vec![];
    let table;
    if &head[512..520] == b"EFI PART" {
        table = "GPT".to_string();
        let n = u32::from_le_bytes([head[592], head[593], head[594], head[595]]).min(128) as usize;
        let esize = u32::from_le_bytes([head[596], head[597], head[598], head[599]]).max(128) as usize;
        let lba = u64::from_le_bytes(head[584..592].try_into().unwrap());
        let mut ents = vec![0u8; n * esize];
        let _ = f.read_at(&mut ents, lba * 512);
        for (i, e) in ents.chunks_exact(esize).enumerate() {
            if e[..16].iter().all(|&b| b == 0) {
                continue;
            }
            let first = u64::from_le_bytes(e[32..40].try_into().unwrap());
            let last = u64::from_le_bytes(e[40..48].try_into().unwrap());
            if last < first || first * 512 >= size {
                continue;
            }
            let pname: String = char::decode_utf16(e[56..128].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0)).map(|c| c.unwrap_or('?')).collect();
            let (fs, label) = probe(&f, first * 512);
            let raw_kind = guid(&e[..16]);
            let kind = gpt_kind(&raw_kind).to_string();
            let mut pending = false;
            let mut our_boot = false;
            if fs == "FAT32" || fs == "FAT" {
                let names = fat_boot_names(&f, first * 512);
                // our own boot partition is always FAT32: only there can an installation of ours be waiting
                pending = fs == "FAT32" && loader_waits(&names);
                our_boot = fs == "FAT32" && holds_only_ours(&names);
                boot_names.extend(names);
            }
            let reserved = crate::gpt::KEEP_TYPES.contains(&raw_kind.as_str());
            let size = (last - first + 1) * 512;
            // only worth reading for a partition big enough to hold an installation, and never a reserved one
            let blank = !reserved && size >= REGION_MIN && fs.is_empty() && zero_ends(&f, first * 512, size) && zeros_at(&f, &places_between(size).iter().map(|at| first * 512 + at).collect::<Vec<_>>());
            parts.push(Part { number: i as u32 + 1, start: first * 512, size, kind, name: pname, fs, label, reserved, blank, pending, unique: e[16..32].try_into().unwrap(), our_boot });
        }
    } else if head[510] == 0x55 && head[511] == 0xAA && head[446..510].chunks_exact(16).any(|e| e[4] != 0) && probe(&f, 0).0.is_empty() {
        table = "MBR".to_string();
        for (i, e) in head[446..510].chunks_exact(16).enumerate() {
            let t = e[4];
            let first = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as u64;
            let count = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as u64;
            if t == 0 || count == 0 {
                continue;
            }
            let (fs, label) = probe(&f, first * 512);
            if fs == "FAT32" || fs == "FAT" {
                boot_names.extend(fat_boot_names(&f, first * 512));
            }
            parts.push(Part { number: i as u32 + 1, start: first * 512, size: count * 512, kind: mbr_kind(t).to_string(), name: String::new(), fs, label, reserved: false, blank: false, pending: false, unique: [0; 16], our_boot: false });
        }
    } else {
        // no table: perhaps one file system on the whole drive
        let (fs, label) = probe(&f, 0);
        if fs.is_empty() {
            return (String::new(), vec![], vec![]);
        }
        table = "none".to_string();
        parts.push(Part { number: 0, start: 0, size, kind: String::new(), name: String::new(), fs, label, reserved: false, blank: false, pending: false, unique: [0; 16], our_boot: false });
    }
    (table, parts, boot_names)
}

/// The folder a distribution keeps its loader in starts like this (below EFI), and what it is called.
pub const DISTRO_FOLDERS: &[(&str, &str)] = &[("UBUNTU", "Ubuntu"), ("FEDORA", "Fedora"), ("DEBIAN", "Debian"), ("ARCH", "Arch Linux"), ("OPENSUSE", "openSUSE"), ("MANJARO", "Manjaro"), ("POP", "Pop!_OS"), ("LINUXMINT", "Linux Mint"), ("CENTOS", "CentOS"), ("REDHAT", "Red Hat"), ("NIXOS", "NixOS"), ("CACHYOS", "CachyOS"), ("ENDEAVOUROS", "EndeavourOS"), ("GENTOO", "Gentoo"), ("NEON", "KDE neon"), ("ZORIN", "Zorin OS"), ("ELEMENTARY", "elementary OS")];

/// The systems a person would say are "on" the drive, from its partitions and boot files.
fn systems(parts: &[Part], boot: &[String]) -> Vec<String> {
    let has = |n: &str| boot.iter().any(|b| b == n);
    // An installation of ours that was started and never finished is one more thing on the drive, and never the only
    // thing it is called when something else is there too: whatever else was found is listed with it.
    let triple = crate::model::unfinished_triple(parts, "GPT");
    let rest: Vec<&Part> = parts.iter().enumerate().filter(|(i, _)| triple.as_ref().is_none_or(|t| !t.contains(i))).map(|(_, p)| p).collect();
    let names_ours = |p: &Part| [crate::gpt::NAME_ESP, crate::gpt::NAME_MACOS, crate::gpt::NAME_BUILD].contains(&p.name.as_str()) || crate::gpt::OLD_NAMES.contains(&p.name.as_str());
    let mut v = vec![];
    let windows = has("EFI/MICROSOFT") || rest.iter().any(|p| p.kind == "Microsoft reserved" || p.kind == "Windows recovery" || (p.fs == "NTFS" && p.size > 20 * GIB) || p.fs == "BitLocker");
    if windows {
        v.push("Windows".to_string());
    }
    let ours = has("ANATHEMA") && rest.iter().any(|p| p.fs == "APFS");
    // Our boot files and a macOS volume, the table already final, but the loader still under its waiting name: the PC
    // lost power in the last second of an installation, between the final table and the loader getting its name
    // (target.rs, `name_loader`). Only the waiting loader is proof. A loader that is not there at all says nothing: a
    // finished installation with a damaged boot partition looks the same, and it is somebody's macOS.
    if ours && !windows && triple.is_none() && rest.len() == 2 && rest.iter().all(|p| names_ours(p)) && rest.iter().any(|p| p.pending) {
        return vec![crate::model::UNFINISHED.to_string()];
    }
    if ours {
        v.push("macOS (Anathema)".to_string());
    } else if rest.iter().any(|p| p.fs == "APFS" || p.fs == "Mac OS Extended") {
        v.push("macOS".to_string());
    }
    let distro = DISTRO_FOLDERS.iter().find(|(d, _)| boot.iter().any(|b| b.strip_prefix("EFI/").is_some_and(|n| n.starts_with(d)))).map(|(_, n)| n.to_string());
    let linux = rest.iter().any(|p| matches!(p.fs.as_str(), "ext4" | "ext3" | "Btrfs" | "XFS" | "F2FS" | "LVM" | "encrypted (LUKS)") && p.size > 4 * GIB);
    match (distro, linux) {
        (Some(d), _) => v.push(d),
        (None, true) => v.push("Linux".to_string()),
        _ => {}
    }
    if triple.is_some() {
        // listed after whatever else is on the drive
        v.push(crate::model::UNFINISHED.to_string());
    }
    v
}

pub fn in_use(name: &str) -> bool {
    let mounts = rd("/proc/mounts");
    let holders = |dev: &str| fs::read_dir(format!("/sys/class/block/{dev}/holders")).map(|d| d.count() > 0).unwrap_or(false);
    let mut devs = vec![name.to_string()];
    if let Ok(d) = fs::read_dir(format!("/sys/block/{name}")) {
        devs.extend(d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(name)));
    }
    devs.iter().any(|d| holders(d) || mounts.lines().any(|l| l.split(' ').next() == Some(&format!("/dev/{d}"))))
}

/// The two reasons that come before all others, whatever the drive's serial number: the stick the installer was started
/// from is never offered, and should it not be recognised as that (or be plugged in again under another name), it is still
/// a USB drive with something on it.
fn refusal_first(boot: bool, bus: Bus, holds_something: bool) -> Option<Refusal> {
    if boot {
        Some(Refusal::BootMedium)
    } else if bus == Bus::Usb && holds_something {
        // a USB drive is a target only when it is completely empty, like menu 6 of the text installer
        Some(Refusal::UsbNotEmpty)
    } else {
        None
    }
}

/// The table on a member of a group is for something larger than the drive: the first half of a striped RAID, whose own mark
/// may not be known. Then every other drive inside the PC that holds something nobody recognises may be the other half.
fn refuse_other_halves(drives: &mut [Disk]) {
    for d in drives.iter_mut().filter(|d| d.bus != Bus::Usb && d.unrecognised && matches!(d.refusal, None | Some(Refusal::TooSmall { .. }))) {
        d.refusal = Some(Refusal::Group);
    }
}

/// Every drive, usable or not, each with the reason when it is not.
/// The drive with ready files of a TEST image (crates/anathema-core/src/ready.rs). It is not one of the PC's drives:
/// shown as one, its contents count as another system nobody could read, and the installation puts the start menu in.
fn ready_files(marker: &Path, drive: &Path) -> bool {
    let mut b = [0u8; 28];
    marker.exists() && File::open(drive).and_then(|f| f.read_exact_at(&mut b, 0)).is_ok() && &b == b"ANATHEMA-TEST ready files 1\n"
}

const TEST_MARKER: &str = "/etc/anathema/ready-files";

/// A drive that is nothing but a copy of macOS (crates/anathema-mediapack): the test harness attaches one.
fn bare_pack(marker: &Path, drive: &Path) -> bool {
    marker.exists() && anathema_mediapack::Manifest::embedded().is_some_and(|m| {
        let mut b = vec![0u8; anathema_mediapack::HEAD];
        File::open(drive).and_then(|f| f.read_exact_at(&mut b, 0)).is_ok() && b == m.head()
    })
}

/// Where a TEST image finds the copy of macOS; never anything in a real image.
pub fn test_pack() -> Option<PathBuf> {
    let mut drives: Vec<PathBuf> = fs::read_dir("/sys/block").ok()?.flatten().map(|e| Path::new("/dev").join(e.file_name())).collect();
    drives.sort();
    drives.into_iter().find(|d| bare_pack(Path::new(TEST_MARKER), d))
}

pub fn list() -> Vec<Disk> {
    let boot = rd("/run/anathema/boot-disk");
    let mut names: Vec<String> = fs::read_dir("/sys/block").map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    names.retain(|n| !["loop", "ram", "zram", "dm-", "sr", "fd", "md", "nbd"].iter().any(|p| n.starts_with(p)) && !n.contains("boot") && !n.contains("rpmb"));
    names.sort();
    let (mut out, mut halves) = (vec![], false);
    for name in names {
        let dev = PathBuf::from(format!("/dev/{name}"));
        if ready_files(Path::new(TEST_MARKER), &dev) || bare_pack(Path::new(TEST_MARKER), &dev) {
            continue;
        }
        let base = format!("/sys/block/{name}");
        let size = rd_u64(format!("{base}/size")) * 512;
        if size == 0 {
            continue; // a card reader with no card in it
        }
        let bus = bus_of(&name);
        let vendor = rd(format!("{base}/device/vendor"));
        let model = rd(format!("{base}/device/model"));
        let model = match (vendor.as_str(), model.as_str()) {
            (_, "") if bus == Bus::Virtual => "Virtual drive".to_string(),
            (_, "") => format!("Drive {name}"),
            ("" | "ATA" | "NVMe", m) => m.to_string(),
            (v, m) if m.to_lowercase().starts_with(&v.to_lowercase()) => m.to_string(),
            (v, m) => format!("{v} {m}"),
        };
        let serial = serial_of(&name);
        let sector = rd_u64(format!("{base}/queue/logical_block_size")) as u32;
        let (table, parts, boot_names) = partitions(&name, size);
        let systems = if boot_names.iter().any(|b| b == "ANATHEMA") && parts.len() == 1 && bus == Bus::Usb { vec!["Anathema installer".to_string()] } else { systems(&parts, &boot_names) };
        let places: Vec<(u64, u64)> = parts.iter().map(|p| (p.start, p.size)).collect();
        let (group, larger) = File::open(format!("/dev/{name}")).map_or((false, false), |f| (crate::group::member(&f, size, &places), crate::group::table_of_something_larger(&f, size, &places)));
        halves |= larger && bus != Bus::Usb;
        let refusal = if let Some(r) = refusal_first(name == boot, bus, !parts.is_empty() || !(table.is_empty() || table == "none") || !blank_everywhere(&name, size)) {
            Some(r)
        } else if bus != Bus::Usb && (rd(format!("{base}/removable")) == "1" || comes_out(Path::new(&base))) {
            Some(Refusal::External)
        } else if group {
            Some(Refusal::Group)
        } else if rd(format!("{base}/ro")) == "1" {
            Some(Refusal::ReadOnly)
        } else if sector != 512 {
            Some(Refusal::Sector(sector))
        } else if size < DISK_MIN {
            Some(Refusal::TooSmall { need: DISK_MIN })
        } else if serial.is_empty() {
            Some(Refusal::NoSerial)
        } else if in_use(&name) {
            Some(Refusal::InUse)
        } else {
            None
        };
        let guid = File::open(format!("/dev/{name}")).map(|f| table_guid(&f, &table)).unwrap_or_default();
        let unrecognised = unrecognised(File::open(format!("/dev/{name}")), size, &table, &parts);
        out.push(Disk { id: name.clone(), model, serial, size, bus, rotational: rd(format!("{base}/queue/rotational")) == "1", table: if table == "none" { String::new() } else { table }, parts, systems, refusal, generation: rd(format!("{base}/diskseq")), loader: boot_names.iter().any(|b| b == "EFI/BOOT/BOOTX64.EFI" || b == "EFI/ANATHEMA/BOOTX64.EFI"), unrecognised, guid });
    }
    if halves {
        refuse_other_halves(&mut out);
    }
    refuse_same_serials(&mut out);
    // what can be used first, then the rest; biggest first within each
    out.sort_by(|a, b| (a.refusal.is_some(), std::cmp::Reverse(a.size)).cmp(&(b.refusal.is_some(), std::cmp::Reverse(b.size))));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn image(fill: impl FnOnce(&mut Vec<u8>)) -> (File, std::path::PathBuf) {
        let mut b = vec![0u8; 70 * 1024];
        fill(&mut b);
        let p = std::env::temp_dir().join(format!("anathema-probe-{}-{}", std::process::id(), b.iter().map(|&x| x as u64).sum::<u64>()));
        File::create(&p).unwrap().write_all(&b).unwrap();
        (File::open(&p).unwrap(), p)
    }

    /// A piece of sysfs: `devices` with their serial number (USB devices have an idVendor), `blocks` with their place.
    fn sysfs(name: &str, devices: &[(&str, Option<&str>)], blocks: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("anathema-sysfs-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (path, serial) in devices {
            let dir = root.join("devices").join(path);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("idVendor"), "0951\n").unwrap();
            if let Some(s) = serial {
                fs::write(dir.join("serial"), format!("{s}\n")).unwrap();
            }
        }
        fs::create_dir_all(root.join("block")).unwrap();
        for (block, path) in blocks {
            let dir = root.join("devices").join(path).join("block").join(block);
            fs::create_dir_all(&dir).unwrap();
            std::os::unix::fs::symlink(&dir, root.join("block").join(block)).unwrap();
        }
        root
    }

    #[test]
    fn the_installers_drive_is_followed_out_and_back_in() {
        let dir = std::env::temp_dir().join(format!("anx-startdrive-{}", std::process::id()));
        let put = |name: &str, removable: &str, size: &str| {
            let d = dir.join(name);
            fs::create_dir_all(d.join("device")).unwrap();
            fs::write(d.join("removable"), removable).unwrap();
            fs::write(d.join("size"), size).unwrap();
            fs::write(d.join("device/model"), "Stick").unwrap();
        };
        let _ = fs::remove_dir_all(&dir);
        put("sda", "0", "1000000");
        put("sdb", "1", "4000");
        let seen = Default::default();
        assert_eq!(start_drive(&dir, "sdb", &seen), StartDrive::In);
        fs::remove_dir_all(dir.join("sdb")).unwrap();
        assert_eq!(start_drive(&dir, "sdb", &seen), StartDrive::Out);
        // put back, under another name
        put("sdc", "1", "4000");
        assert_eq!(start_drive(&dir, "sdb", &seen), StartDrive::In);
        // a disk that cannot be pulled out (a virtual machine's) and a start whose drive was not found are not followed
        assert_eq!(start_drive(&dir, "sda", &Default::default()), StartDrive::Unknown);
        assert_eq!(start_drive(&dir, "", &Default::default()), StartDrive::Unknown);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_usb_stick_has_the_number_of_its_own_usb_device() {
        let root = sysfs("own", &[("usb2", Some("0000:00:14.0")), ("usb2/2-1", Some("HUB12345")), ("usb2/2-1/2-1.1", Some("0019E06B4A2C")), ("usb2/2-1/2-1.2", None)], &[("sda", "usb2/2-1/2-1.1/2-1.1:1.0/host6/target6:0:0/6:0:0:0"), ("sdb", "usb2/2-1/2-1.2/2-1.2:1.0/host7/target7:0:0/7:0:0:0")]);
        let blocks = root.join("block");
        assert!(on_usb(&blocks.join("sda")));
        assert_eq!(usb_serial("", &blocks.join("sda"), &blocks), "0019E06B4A2C");
        assert_eq!(usb_serial("", &blocks.join("sdb"), &blocks), "", "the hub's number is not the stick's");
        assert_eq!(usb_serial("SCSI0001", &blocks.join("sda"), &blocks), "SCSI0001", "the drive's own page comes first");
        assert_eq!(usb_serial("0000000000", &blocks.join("sda"), &blocks), "0019E06B4A2C");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_slots_of_a_card_reader_have_no_number_of_their_own() {
        let slot = |n: u32| format!("usb1/1-3/1-3:1.0/host8/target8:0:0/8:0:0:{n}");
        let root = sysfs("slots", &[("usb1/1-3", Some("058F63666485"))], &[("sdb", &slot(0)), ("sdc", &slot(1))]);
        let blocks = root.join("block");
        for b in ["sdb", "sdc"] {
            assert_eq!(usb_serial("", &blocks.join(b), &blocks), "");
        }
        assert_eq!(usb_serial("CARD0001", &blocks.join("sdb"), &blocks), "CARD0001");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_vmware_disk_without_a_number_is_known_by_its_place() {
        let at = |card: &str, target: u32| format!("pci0000:00/{card}/host{}/target{0}:0:{target}/{0}:0:{target}:0", 2 + target);
        let root = sysfs("pvscsi", &[], &[("sda", &at("0000:03:00.0", 0)), ("sdb", &at("0000:03:00.0", 1)), ("sdc", &at("0000:04:00.0", 0))]);
        for (card, device) in [("0000:03:00.0", "0x07c0"), ("0000:04:00.0", "0x0030")] {
            fs::write(root.join("devices/pci0000:00").join(card).join("vendor"), "0x15ad\n").unwrap();
            fs::write(root.join("devices/pci0000:00").join(card).join("device"), format!("{device}\n")).unwrap();
        }
        let serial = |b: &str| serial_in(&root.join("block").join(b).display().to_string());
        assert_eq!(serial("sda"), "0000:03:00.0 disk 0.0");
        assert_eq!(serial("sdb"), "0000:03:00.0 disk 1.0");
        assert_eq!(serial("sdc"), "", "another controller's disk stays without");
        // a number of its own comes first
        let own = root.join("devices").join(at("0000:03:00.0", 0)).join("block/sda/device");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("wwid"), "naa.6000c29\n").unwrap();
        assert_eq!(serial("sda"), "naa.6000c29");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_number_that_tells_nothing_is_none() {
        for s in ["", " ", "0", "0000000000000000", "00:00:00", "FFFFFFFF", "--------", "12\u{1}34", "12\u{fffd}34", "\u{4e2d}\u{6587}12"] {
            assert!(!telling(s), "{s:?}");
        }
        for s in ["0019E06B4A2C", "00000000000001", "WD-WXK2A80P1T6R", "AA 01"] {
            assert!(telling(s), "{s:?}");
        }
    }

    #[test]
    fn usb_drives_with_the_same_number_are_all_refused() {
        let disk = |id: &str, bus: Bus, serial: &str, refusal: Option<Refusal>| Disk { id: id.into(), model: "T".into(), serial: serial.into(), size: 200 * GIB, bus, rotational: false, table: String::new(), parts: vec![], systems: vec![], refusal, generation: "1".into(), loader: false, unrecognised: false, guid: String::new() };
        let mut d = vec![
            disk("sda", Bus::Usb, "0123456789AB", None),
            disk("sdb", Bus::Usb, "0123456789AB", None),
            disk("sdc", Bus::Usb, "OTHER1", None),
            disk("sdd", Bus::Usb, "STICK1", Some(Refusal::BootMedium)),
            disk("sde", Bus::Usb, "STICK1", None), // the same model as the installer's stick
            disk("nvme0n1", Bus::Nvme, "INTERNAL1", None),
            disk("sdf", Bus::Usb, "INTERNAL1", None),
        ];
        refuse_same_serials(&mut d);
        let got: Vec<_> = d.iter().map(|d| (d.id.as_str(), d.refusal.clone())).collect();
        let same = Some(Refusal::SameSerial);
        assert_eq!(got, [("sda", same.clone()), ("sdb", same.clone()), ("sdc", None), ("sdd", Some(Refusal::BootMedium)), ("sde", same.clone()), ("nvme0n1", None), ("sdf", same)]);
    }

    #[test]
    fn the_installers_stick_is_kept_out_by_its_own_rule() {
        // no serial number is asked for here: the stick stayed out before its number could be read and stays out now
        for holds_something in [true, false] {
            assert_eq!(refusal_first(true, Bus::Usb, holds_something), Some(Refusal::BootMedium));
        }
        assert_eq!(refusal_first(false, Bus::Usb, true), Some(Refusal::UsbNotEmpty), "not recognised, it still holds the installer");
        assert_eq!(refusal_first(false, Bus::Usb, false), None);
        assert_eq!(refusal_first(false, Bus::Sata, true), None);
    }

    #[test]
    fn file_systems_are_told_apart_by_their_signatures() {
        let cases: Vec<(&str, Box<dyn FnOnce(&mut Vec<u8>)>)> = vec![
            ("NTFS", Box::new(|b| b[3..11].copy_from_slice(b"NTFS    "))),
            ("BitLocker", Box::new(|b| b[3..11].copy_from_slice(b"-FVE-FS-"))),
            ("ReFS", Box::new(|b| b[3..11].copy_from_slice(b"ReFS\0\0\0\0"))),
            ("APFS", Box::new(|b| b[32..36].copy_from_slice(b"NXSB"))),
            ("ext4", Box::new(|b| {
                b[1080..1082].copy_from_slice(&0xEF53u16.to_le_bytes());
                b[1120..1124].copy_from_slice(&0x40u32.to_le_bytes());
                b[1144..1148].copy_from_slice(b"root");
            })),
            ("Btrfs", Box::new(|b| b[65600..65608].copy_from_slice(b"_BHRfS_M"))),
            ("FAT32", Box::new(|b| {
                b[510] = 0x55;
                b[511] = 0xAA;
                b[82..87].copy_from_slice(b"FAT32");
                b[71..82].copy_from_slice(b"ANATHEMA   ");
            })),
            ("", Box::new(|_| {})),
        ];
        for (want, fill) in cases {
            let (f, p) = image(fill);
            let (fs, label) = probe(&f, 0);
            let _ = std::fs::remove_file(p);
            assert_eq!(fs, want);
            if want == "ext4" {
                assert_eq!(label, "root");
            }
            if want == "FAT32" {
                assert_eq!(label, "ANATHEMA");
            }
        }
    }

    #[test]
    fn systems_are_named_the_way_people_name_them() {
        let p = |kind: &str, fs: &str, gib: u64| Part { number: 1, start: 0, size: gib * GIB, kind: kind.into(), name: String::new(), fs: fs.into(), label: String::new(), reserved: false, blank: false, pending: false, unique: [0; 16], our_boot: false };
        assert_eq!(systems(&[p("EFI system", "FAT32", 1), p("Microsoft reserved", "", 1), p("Microsoft basic data", "NTFS", 400)], &["EFI".into(), "EFI/MICROSOFT".into(), "EFI/BOOT".into()]), vec!["Windows"]);
        assert_eq!(systems(&[p("EFI system", "FAT32", 1), p("Linux filesystem", "ext4", 200)], &["EFI".into(), "EFI/UBUNTU".into()]), vec!["Ubuntu"]);
        assert_eq!(systems(&[p("Linux filesystem", "Btrfs", 200)], &[]), vec!["Linux"]);
        assert_eq!(systems(&[p("EFI system", "FAT32", 1), p("APFS", "APFS", 200)], &["EFI".into(), "EFI/BOOT".into(), "ANATHEMA".into()]), vec!["macOS (Anathema)"]);
        // the final table, our files, the loader not named yet: cut in the last second, and not a system
        let named = |mut x: Part, n: &str| {
            x.name = n.into();
            x
        };
        let final_two = || vec![named(p("EFI system", "FAT32", 1), crate::gpt::NAME_ESP), named(p("APFS", "APFS", 200), crate::gpt::NAME_MACOS)];
        let mut waiting = final_two();
        waiting[0].pending = true;
        assert_eq!(systems(&waiting, &["ANATHEMA".into()]), vec![crate::model::UNFINISHED]);
        // no loader to be seen, and none waiting: perhaps a finished one with a damaged boot partition
        assert_eq!(systems(&final_two(), &["ANATHEMA".into()]), vec!["macOS (Anathema)"]);
        assert_eq!(systems(&final_two(), &["EFI".into(), "ANATHEMA".into()]), vec!["macOS (Anathema)"]);
        assert_eq!(systems(&final_two(), &[]), vec!["macOS"]);
        assert_eq!(systems(&[p("Microsoft basic data", "NTFS", 100), p("Linux filesystem", "ext4", 100)], &["EFI/MICROSOFT".into(), "EFI/FEDORA".into()]), vec!["Windows", "Fedora"]);
        assert!(systems(&[p("Linux", "ext4", 1)], &[]).is_empty(), "a small data partition is not a system");
        // the installer's own half-made layout, whatever is in its partitions by now
        let half = || vec![named(p("Linux filesystem", "FAT32", 1), crate::gpt::NAME_ESP), named(p("Linux filesystem", "APFS", 200), crate::gpt::NAME_MACOS), named(p("Encrypted Linux", "", 300), crate::gpt::NAME_BUILD)];
        assert_eq!(systems(&half(), &["ANATHEMA".into()]), vec![crate::model::UNFINISHED]);
        // ... beside a Linux whose boot partition has no EFI/BOOT: the Linux is still listed, and the drive is not "only" ours
        let mut beside = vec![p("EFI system", "FAT32", 1), p("Linux filesystem", "ext4", 200)];
        beside.extend(half());
        assert_eq!(systems(&beside, &["EFI".into(), "EFI/UBUNTU".into(), "ANATHEMA".into()]), vec!["Ubuntu", crate::model::UNFINISHED]);
        // ... beside a finished Anathema (all five partitions carry our names)
        let mut five = final_two();
        five.extend(half());
        assert_eq!(systems(&five, &["EFI".into(), "EFI/BOOT".into(), "ANATHEMA".into()]), vec!["macOS (Anathema)", crate::model::UNFINISHED]);
        // a boot partition that could not be read says nothing about the loader
        assert_eq!(systems(&final_two(), &["EFI".into(), "ANATHEMA".into(), UNREADABLE.into()]), vec!["macOS (Anathema)"]);
        // our two final partitions beside a Linux that has no EFI/BOOT: not "unfinished", whatever the loader check says
        let mut mixed = final_two();
        mixed.push(p("Linux filesystem", "ext4", 200));
        assert_eq!(systems(&mixed, &["EFI".into(), "EFI/UBUNTU".into(), "ANATHEMA".into()]), vec!["macOS (Anathema)", "Ubuntu"]);
    }

    #[test]
    fn a_blank_drive_is_zero_everywhere_and_readable() {
        let dir = std::env::temp_dir().join(format!("anathema-blank-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("usb.img");
        let size = 64 * MIB;
        let make = || {
            let f = File::create(&path).unwrap();
            f.set_len(size).unwrap();
            f
        };
        make();
        assert!(blank_file(&File::open(&path).unwrap(), size));
        // something in the first megabyte (a table or a header), the last (a backup table), or only in the middle
        // (a VeraCrypt or dm-crypt volume, a RAID member): not blank
        for at in [100, size - 100, size / 17 * 5 + 4096] {
            let f = make();
            f.write_all_at(&[1], at).unwrap();
            assert!(!blank_file(&File::open(&path).unwrap(), size), "a byte at {at}");
        }
        // a drive that cannot be read in full counts as not blank
        let f = make();
        f.set_len(size / 2).unwrap();
        assert!(!blank_file(&File::open(&path).unwrap(), size));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// "No loader" only means "unfinished" when our two partitions are all the drive holds (destinal's test from #370).
    #[test]
    fn no_loader_is_unfinished_only_on_a_drive_that_is_all_ours() {
        let p = |kind: &str, fs: &str, gib: u64| Part { number: 1, start: 0, size: gib * GIB, kind: kind.into(), name: String::new(), fs: fs.into(), label: String::new(), reserved: false, blank: false, pending: false, unique: [0; 16], our_boot: false };
        let named = |kind: &str, fs: &str, gib: u64, name: &str| {
            let mut x = p(kind, fs, gib);
            x.name = name.into();
            x
        };
        // our two final partitions alone, the loader seen waiting for its name
        let mut ours = [named("EFI system", "FAT32", 1, "EFI System Partition"), named("APFS", "APFS", 200, "macOS")];
        ours[0].pending = true;
        assert_eq!(systems(&ours, &["ANATHEMA".into()]), vec![crate::model::UNFINISHED]);
        // a Linux whose boot partition has only EFI/<distro>, next to our two partitions: both are listed
        let shared = [p("EFI system", "FAT32", 1), p("Linux filesystem", "ext4", 100), ours[0].clone(), ours[1].clone()];
        let found = systems(&shared, &["EFI".into(), "EFI/DEBIAN".into(), "ANATHEMA".into()]);
        assert_eq!(found, vec!["macOS (Anathema)", "Debian"]);
        // the same two kinds of partition under other names are not taken for ours
        assert_eq!(systems(&[p("EFI system", "FAT32", 1), p("APFS", "APFS", 200)], &["ANATHEMA".into()]), vec!["macOS (Anathema)"]);
    }

    #[test]
    fn a_working_install_is_never_waiting_for_its_loader() {
        let n = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(loader_waits(&n(&["ANATHEMA", "ANATHEMA/LOADER~1"])));
        assert!(loader_waits(&n(&["EFI", "EFI/BOOT", "EFI/BOOT/BOOTX64.LDR", "ANATHEMA"])), "the text installer's name for it");
        assert!(!loader_waits(&n(&["EFI", "EFI/BOOT", "EFI/BOOT/BOOTX64.LDR", "EFI/BOOT/BOOTX64.EFI", "ANATHEMA"])));
        // a leftover waiting folder once there is an EFI folder: the loader may have been in it
        assert!(!loader_waits(&n(&["EFI", "EFI/BOOT", "EFI/BOOT/BOOTX64.OLD", "ANATHEMA", "ANATHEMA/LOADER~1"])));
        // the real loader is there too (a cut in the middle of the rename): finished, whatever is left over
        assert!(!loader_waits(&n(&["EFI", "EFI/BOOT", "EFI/BOOT/BOOTX64.EFI", "ANATHEMA", "ANATHEMA/LOADER~1"])));
        // nothing waiting, or a read that failed: not waiting
        assert!(!loader_waits(&n(&["EFI", "EFI/BOOT", "EFI/BOOT/BOOTX64.EFI", "ANATHEMA"])));
        assert!(!loader_waits(&n(&["ANATHEMA", "ANATHEMA/LOADER~1", UNREADABLE])));
    }

    #[test]
    fn partition_device_names() {
        assert_eq!(part_name("sda", 2), "sda2");
        assert_eq!(part_name("nvme0n1", 2), "nvme0n1p2");
        assert_eq!(part_name("mmcblk0", 1), "mmcblk0p1");
        assert_eq!(part_name("vdb", 3), "vdb3");
    }

    #[test]
    fn the_other_half_of_a_raid_is_refused_even_when_nothing_says_what_it_is() {
        let disk = |id: &str, bus: Bus, unrecognised: bool, refusal: Option<Refusal>| Disk { id: id.into(), model: "T".into(), serial: id.into(), size: 200 * GIB, bus, rotational: false, table: String::new(), parts: vec![], systems: vec![], refusal, generation: "1".into(), loader: false, unrecognised, guid: String::new() };
        let mut d = vec![disk("nvme0n1", Bus::Nvme, false, Some(Refusal::Group)), disk("nvme1n1", Bus::Nvme, true, None), disk("sda", Bus::Sata, false, None), disk("sdb", Bus::Usb, true, None)];
        refuse_other_halves(&mut d);
        assert_eq!(d.iter().map(|d| d.refusal == Some(Refusal::Group)).collect::<Vec<_>>(), [true, true, false, false]);
    }

    #[test]
    fn a_copy_has_the_id_of_its_original_and_no_id_is_none() {
        let (f, p) = image(|b| b[568..584].copy_from_slice(&[7; 16]));
        assert!(!table_guid(&f, "GPT").is_empty() && table_guid(&f, "MBR").is_empty() && table_guid(&f, "").is_empty());
        fs::remove_file(p).unwrap();
        let (f, p) = image(|b| b[440..444].copy_from_slice(&[1, 2, 3, 4]));
        assert_eq!((table_guid(&f, "GPT"), table_guid(&f, "MBR")), (String::new(), "mbr-04030201".into()));
        fs::remove_file(p).unwrap();
    }

    #[test]
    fn the_drive_of_a_test_image_is_no_drive_of_the_pc() {
        let dir = std::env::temp_dir().join(format!("anathema-ready-drive-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (marker, drive, other) = (dir.join("marker"), dir.join("drive"), dir.join("other"));
        fs::write(&drive, b"ANATHEMA-TEST ready files 1\n and more").unwrap();
        fs::write(&other, [0u8; 512]).unwrap();
        assert!(!ready_files(&marker, &drive), "a real image shows every drive");
        fs::write(&marker, b"").unwrap();
        assert!(ready_files(&marker, &drive) && !ready_files(&marker, &other));
        let pack = dir.join("pack");
        fs::write(&pack, anathema_mediapack::Manifest::embedded().unwrap().head()).unwrap();
        assert!(bare_pack(&marker, &pack) && !bare_pack(&marker, &drive) && !bare_pack(&dir.join("no marker"), &pack));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_drive_full_of_unrecognised_data_is_not_called_empty() {
        let path = std::env::temp_dir().join(format!("anathema-unrecognised-{}", std::process::id()));
        let size = 170 * MIB;
        let open = || File::open(&path);
        let f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        f.set_len(size).unwrap();
        assert!(!unrecognised(open(), size, "", &[]) && !unrecognised(open(), size, "GPT", &[]), "a really empty drive");
        // an empty table, both copies: still nothing on the drive
        f.write_all_at(b"EFI PART", 512).unwrap();
        f.write_all_at(b"EFI PART", size - 512).unwrap();
        assert!(!unrecognised(open(), size, "GPT", &[]));
        // the same bytes without a table being there are data
        assert!(unrecognised(open(), size, "", &[]));
        f.set_len(0).unwrap();
        f.set_len(size).unwrap();
        f.write_all_at(&[0x5A; 4096], 50 * MIB).unwrap();
        assert!(unrecognised(open(), size, "", &[]) && unrecognised(open(), size, "GPT", &[]));
        // with partitions the drive is described by them
        let linux = Part { number: 1, start: MIB, size: 100 * MIB, kind: "Linux filesystem".into(), name: String::new(), fs: String::new(), label: String::new(), reserved: false, blank: false, pending: false, unique: [0; 16], our_boot: false };
        assert!(!unrecognised(open(), size, "GPT", &[linux]));
        std::fs::remove_file(&path).unwrap();
        assert!(unrecognised(open(), size, "", &[]), "cannot be read");
    }

    // ---- boot partitions as image files, made with mkfs.fat and mtools, and what the drive list makes of them

    struct Esp(String);
    impl Drop for Esp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    impl Esp {
        /// A boot partition in the last moment of an installation: our folder, and the loader's folder waiting in it.
        fn waiting(name: &str) -> Option<Esp> {
            let e = Esp(std::env::temp_dir().join(format!("anathema-esp-{name}-{}", std::process::id())).to_string_lossy().into_owned());
            File::create(&e.0).unwrap().set_len(200 * MIB).unwrap();
            if !std::process::Command::new("mkfs.fat").args(["-F", "32", "-n", "ANATHEMA", &e.0]).stdout(std::process::Stdio::null()).status().is_ok_and(|s| s.success()) || std::process::Command::new("mdir").arg("-V").output().is_err() {
                eprintln!("skipped: mkfs.fat and mtools are needed");
                return None;
            }
            e.mtools("mmd", &["::anathema", "::anathema/loader-pending", "::anathema/loader-pending/BOOT"]);
            e.put("::anathema/loader-pending/BOOT/BOOTX64.EFI");
            Some(e)
        }
        /// The same partition when the installation is finished; `others` files stand before the loader in its folder.
        fn finished(name: &str, others: usize) -> Option<Esp> {
            let e = Esp::waiting(name)?;
            e.mtools("mdeltree", &["::anathema/loader-pending"]);
            e.mtools("mmd", &["::EFI", "::EFI/BOOT"]);
            for n in 0..others {
                e.put(&format!("::EFI/BOOT/F{n}.BIN"));
            }
            e.put("::EFI/BOOT/BOOTX64.EFI");
            Some(e)
        }
        /// A boot partition as another system leaves it, made as FAT12 or FAT16: a distribution's loader in EFI/debian,
        /// after `others` files, so that the folder has more than one cluster.
        fn foreign(name: &str, bits: &str, kib: &str, others: usize) -> Option<Esp> {
            let e = Esp(format!("{}/anathema-esp-{name}-{}", std::env::temp_dir().display(), std::process::id()));
            let _ = std::fs::remove_file(&e.0);
            if !std::process::Command::new("mkfs.fat").args(["-C", "-F", bits, "-s", "1", &e.0, kib]).output().is_ok_and(|o| o.status.success()) {
                eprintln!("skipped: mkfs.fat and mtools are needed");
                return None;
            }
            e.mtools("mmd", &["::EFI", "::EFI/BOOT"]);
            for n in 0..others {
                e.put(&format!("::EFI/F{n}.BIN"));
            }
            e.mtools("mmd", &["::EFI/debian"]);
            e.put("::EFI/debian/grubx64.efi");
            e.put("::EFI/BOOT/BOOTX64.EFI");
            Some(e)
        }
        fn names(&self) -> Vec<String> {
            fat_boot_names(&File::open(&self.0).unwrap(), 0)
        }
        fn poke(&self, at: u64, bytes: &[u8]) {
            std::fs::OpenOptions::new().write(true).open(&self.0).unwrap().write_all_at(bytes, at).unwrap();
        }
        fn sector(&self) -> [u8; 512] {
            let mut b = [0u8; 512];
            File::open(&self.0).unwrap().read_exact_at(&mut b, 0).unwrap();
            b
        }
        fn mtools(&self, tool: &str, args: &[&str]) {
            assert!(std::process::Command::new(tool).args(["-i", &self.0]).args(args).status().unwrap().success(), "{tool} {args:?}");
        }
        fn put(&self, to: &str) {
            let file = format!("{}.file", self.0);
            std::fs::write(&file, [0x4d; 900]).unwrap();
            self.mtools("mcopy", &[&file, to]);
            std::fs::remove_file(&file).unwrap();
        }
        fn zero(&self, at: u64) {
            std::fs::OpenOptions::new().write(true).open(&self.0).unwrap().write_all_at(&[0; 512], at).unwrap();
        }
        /// (start of the first allocation table, start of the root folder)
        fn places(&self) -> (u64, u64) {
            let mut b = [0u8; 64];
            File::open(&self.0).unwrap().read_exact_at(&mut b, 0).unwrap();
            let reserved = u16::from_le_bytes([b[14], b[15]]) as u64;
            (reserved * 512, (reserved + b[16] as u64 * u32::from_le_bytes([b[36], b[37], b[38], b[39]]) as u64) * 512)
        }
        /// The drive with this boot partition, our macOS partition and nothing else.
        fn drive(&self) -> Disk {
            let f = File::open(&self.0).unwrap();
            let (names, (fs, _)) = (fat_boot_names(&f, 0), probe(&f, 0));
            let part = |number: u32, name: &str, kind: &str, fs: &str, pending: bool| Part { number, start: 0, size: GIB, kind: kind.into(), name: name.into(), fs: fs.into(), label: String::new(), reserved: false, blank: false, pending, unique: [0; 16], our_boot: false };
            let parts = vec![part(1, crate::gpt::NAME_ESP, "EFI system", &fs, loader_waits(&names)), part(2, crate::gpt::NAME_MACOS, "APFS", "APFS", false)];
            let loader = names.iter().any(|n| n == "EFI/BOOT/BOOTX64.EFI");
            Disk { id: "x".into(), model: "T".into(), serial: "S".into(), size: 200 * GIB, bus: Bus::Nvme, rotational: false, table: "GPT".into(), systems: systems(&parts, &names), parts, refusal: None, generation: "1".into(), loader, unrecognised: false, guid: String::new() }
        }
        fn assert_kept(&self, damaged: bool) {
            let d = self.drive();
            assert!(!d.is_unfinished() && d.unfinished_parts().is_none() && !d.systems.contains(&crate::model::UNFINISHED.to_string()), "offered for Start over: {:?}", d.systems);
            assert_eq!(d.looks_damaged(), damaged);
        }
    }

    #[test]
    fn a_distribution_whose_folder_has_a_long_name_is_named() {
        for (bits, kib) in [("12", "1024"), ("16", "16384"), ("32", "65536")] {
            for (folder, called) in [("linuxmint", "Linux Mint"), ("endeavouros", "EndeavourOS")] {
                let e = Esp(format!("{}/anathema-esp-long{bits}-{folder}-{}", std::env::temp_dir().display(), std::process::id()));
                let _ = std::fs::remove_file(&e.0);
                if !std::process::Command::new("mkfs.fat").args(["-C", "-F", bits, "-s", "1", &e.0, kib]).output().is_ok_and(|o| o.status.success()) {
                    eprintln!("skipped: mkfs.fat and mtools are needed");
                    return;
                }
                e.mtools("mmd", &["::EFI", &format!("::EFI/{folder}")]);
                assert_eq!(e.drive().systems, vec!["macOS", called], "FAT{bits} {:?}", e.names());
                // a long name whose checksum is not that of the entry after it is a leftover, and names nothing
                let mut image = std::fs::read(&e.0).unwrap();
                let first: Vec<u8> = folder.encode_utf16().take(5).flat_map(u16::to_le_bytes).collect();
                let at = (0..image.len()).step_by(32).find(|&i| image[i + 11] == 0x0F && image[i + 1..i + 11] == first[..]).unwrap();
                image[at + 13] ^= 1;
                e.poke(at as u64 + 13, &image[at + 13..at + 14]);
                assert_eq!(e.drive().systems, vec!["macOS"], "FAT{bits} {:?}", e.names());
            }
        }
    }

    #[test]
    fn a_cut_before_the_loader_got_its_name_is_unfinished() {
        let Some(e) = Esp::waiting("waiting") else { return };
        let d = e.drive();
        assert!(d.is_unfinished() && !d.looks_damaged());
        assert_eq!(d.systems, vec![crate::model::UNFINISHED]);
        // the text installer's way of waiting
        e.mtools("mdeltree", &["::anathema/loader-pending"]);
        e.mtools("mmd", &["::EFI", "::EFI/BOOT"]);
        e.put("::EFI/BOOT/BOOTX64.LDR");
        assert!(e.drive().is_unfinished());
    }

    #[test]
    fn a_finished_installation_is_never_unfinished_whatever_happened_to_its_boot_partition() {
        let Some(e) = Esp::finished("healthy", 0) else { return };
        e.assert_kept(false);
        e.mtools("mren", &["::EFI/BOOT/BOOTX64.EFI", "::EFI/BOOT/BOOTX64.OLD"]);
        e.assert_kept(true);
        let (fat, root) = Esp::finished("root", 0).map(|e| {
            e.zero(e.places().1);
            e.assert_kept(true);
            e.places()
        }).unwrap();
        assert!(fat < root);
        let e = Esp::finished("sector", 0).unwrap();
        e.zero(0);
        e.assert_kept(true);
    }

    #[test]
    fn a_folder_is_read_to_its_end() {
        // the loader is the 21st file of its folder, and a cluster holds sixteen entries
        let Some(e) = Esp::finished("long", 20) else { return };
        e.assert_kept(false);
        // the allocation table is gone: where the folder goes on is not known, so neither is whether the loader is there
        e.zero(e.places().0);
        assert!(fat_boot_names(&File::open(&e.0).unwrap(), 0).contains(&UNREADABLE.to_string()));
        e.assert_kept(true);
    }

    #[test]
    fn a_fat12_or_fat16_boot_partition_names_its_system() {
        for (bits, kib) in [("12", "2048"), ("16", "16384")] {
            // 20 files: EFI/debian stands in the second cluster of EFI, found by following the table
            let Some(e) = Esp::foreign(&format!("fat{bits}"), bits, kib, 20) else { return };
            let f = File::open(&e.0).unwrap();
            assert_eq!(probe(&f, 0).0, "FAT");
            let v = fat_places(&f, 0).unwrap().ok().unwrap();
            assert_eq!(v.bits.to_string(), bits);
            let names = e.names();
            for n in ["EFI/DEBIAN", "EFI/BOOT/BOOTX64.EFI"] {
                assert!(names.iter().any(|x| x == n), "FAT{bits}: {n} not in {names:?}");
            }
            assert!(!names.contains(&UNREADABLE.to_string()), "{names:?}");
            let esp = Part { number: 1, start: 0, size: GIB, kind: "EFI system".into(), name: String::new(), fs: "FAT".into(), label: String::new(), reserved: false, blank: false, pending: false, unique: [0; 16], our_boot: false };
            let root = Part { kind: "Linux filesystem".into(), fs: "ext4".into(), size: 100 * GIB, ..esp.clone() };
            assert_eq!(systems(&[esp, root], &names), vec!["Debian"]);
        }
    }

    #[test]
    fn the_number_of_clusters_says_which_fat_it_is_not_the_label() {
        let Some(e) = Esp::foreign("mislabelled", "16", "16384", 20) else { return };
        e.poke(54, b"FAT12   ");
        assert_eq!(fat_places(&File::open(&e.0).unwrap(), 0).unwrap().ok().unwrap().bits, 16);
        assert!(e.names().contains(&"EFI/DEBIAN".to_string()));
    }

    #[test]
    fn a_fat16_that_lies_or_is_cut_off_is_unreadable() {
        let Some(e) = Esp::foreign("lying", "16", "16384", 20) else { return };
        let good = e.sector();
        let n16 = |i: usize| u64::from(u16::from_le_bytes([good[i], good[i + 1]]));
        let bad: [(&str, usize, &[u8]); 8] = [
            ("sector size", 11, &[0, 3]),
            ("cluster size", 13, &[3]),
            ("no reserved sector", 14, &[0, 0]),
            ("no table", 16, &[0]),
            ("no root folder", 17, &[0, 0]),
            ("smaller than its tables", 19, &[4, 0]),
            ("no size of a table", 22, &[0, 0]),
            ("table far too long", 22, &[0xff, 0xff]),
        ];
        for (what, at, bytes) in bad {
            e.poke(0, &good);
            e.poke(at as u64, bytes);
            assert_eq!(e.names(), vec![UNREADABLE], "{what}");
        }
        // too many clusters for a FAT16
        e.poke(0, &good);
        e.poke(19, &[0, 0]);
        e.poke(32, &u32::MAX.to_le_bytes());
        assert_eq!(e.names(), vec![UNREADABLE]);
        // every cluster is followed by itself: the folder ends instead of running for ever
        e.poke(0, &good);
        let table: Vec<u8> = (0..4096u16).flat_map(u16::to_le_bytes).collect();
        e.poke(n16(14) * 512, &table);
        assert!(e.names().contains(&UNREADABLE.to_string()));
        // cut off in the root folder, and after it
        let root = (n16(14) + u64::from(good[16]) * n16(22)) * 512;
        for len in [root + 100, root + n16(17) * 32 + 100] {
            std::fs::OpenOptions::new().write(true).open(&e.0).unwrap().set_len(len).unwrap();
            assert!(e.names().contains(&UNREADABLE.to_string()), "cut at {len}");
        }
        // and nothing of a boot sector at all
        std::fs::OpenOptions::new().write(true).open(&e.0).unwrap().set_len(100).unwrap();
        assert!(e.names().is_empty());
    }

    #[test]
    fn a_folder_that_runs_in_a_circle_ends_as_unreadable() {
        let Some(e) = Esp::finished("circle", 20) else { return };
        let f = std::fs::OpenOptions::new().read(true).write(true).open(&e.0).unwrap();
        // every cluster is followed by itself
        let table: Vec<u8> = (0..128u32).flat_map(|n| n.to_le_bytes()).collect();
        f.write_all_at(&table, e.places().0).unwrap();
        assert!(fat_boot_names(&f, 0).contains(&UNREADABLE.to_string()));
        e.assert_kept(true);
    }

    #[test]
    fn only_a_boot_partition_that_is_ours_alone_counts_as_ours() {
        let v = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let ours = ["ANATHEMA", "ANATHEMA/XKERNEL", "EFI", "EFI/BOOT", "EFI/ANATHEMA", "EFI/APPLE", "EFI/BOOT/BOOTX64.EFI", "EFI/ANATHEMA/BOOTX64.EFI"];
        assert!(super::holds_only_ours(&v(&ours)));
        for other in ["EFI/MICROSOFT", "EFI/UBUNTU", "EFI/OC", super::UNREADABLE] {
            assert!(!super::holds_only_ours(&v(&[&ours[..], &[other]].concat())), "{other}");
        }
        assert!(!super::holds_only_ours(&v(&ours[2..])), "no kernel of ours");
        assert!(!super::holds_only_ours(&v(&ours[..5])), "no loader");
    }
}
