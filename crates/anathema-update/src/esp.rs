//! Finding the boot ESP: read the GPT of every whole disk, open each EFI System partition as FAT
//! and pick the one whose `anathema/xargs.txt` has the `boot-uuid` the running system booted with.
//! Device access sits behind `DiskSource` so this is tested on images.

use crate::blockdev::{Dev, SECTOR};
use crate::mounted::Mounted;
use std::io::{Read, SeekFrom};

/// Hands out the ESP device for the updater. Called again when the first handle must be reopened.
pub trait EspOpener {
    fn open(&self) -> Result<Box<dyn Dev>, String>;
    /// What was written is on the disk when this returns, not only on its way there.
    fn settle(&self) -> Result<(), String> {
        Ok(())
    }
    /// The partition through the mount macOS has it in, when that is why [`Self::open`] says [`MOUNTED`]. None: it is not
    /// mounted, or nobody can say where.
    fn mounted(&self) -> Result<Option<Box<dyn Mounted>>, String> {
        Ok(None)
    }
}

pub trait DiskSource {
    fn settle(&self, _path: &str) -> std::io::Result<()> {
        Ok(())
    }
    /// Whole-disk device paths worth looking at.
    fn whole_disks(&self) -> Vec<String>;
    /// Path of the device node of partition `number` (1-based) of a whole disk.
    fn partition_path(&self, disk: &str, number: usize) -> String;
    /// `len` is the size in bytes when known (partitions), None for whole disks.
    fn open(&self, path: &str, write: bool, len: Option<u64>) -> std::io::Result<Box<dyn Dev>>;
    /// Where the partition with this device path is mounted. By the device, never by a name: any stick can be called EFI.
    fn mounted(&self, _path: &str) -> std::io::Result<Option<Box<dyn Mounted>>> {
        Ok(None)
    }
}

const ESP_GUID: [u8; 16] = [0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11, 0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EspPart {
    /// 1-based, as in /dev/disk<N>s<index>
    pub number: usize,
    pub len: u64,
}

/// EFI System partitions of a GPT disk with 512-byte sectors. A disk without GPT gives none.
pub fn gpt_esps(dev: &mut dyn Dev) -> Result<Vec<EspPart>, String> {
    let mut hdr = [0u8; SECTOR];
    let io = |e: std::io::Error| e.to_string();
    dev.seek(SeekFrom::Start(SECTOR as u64)).map_err(io)?;
    if dev.read_exact(&mut hdr).is_err() || &hdr[..8] != b"EFI PART" {
        return Ok(vec![]);
    }
    let u32at = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let u64at = |b: &[u8], o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let (lba, count, size) = (u64at(&hdr, 72), u32at(&hdr, 80) as usize, u32at(&hdr, 84) as usize);
    if count == 0 || count > 1024 || !(128..=512).contains(&size) {
        return Err("the partition table looks damaged".into());
    }
    let mut table = vec![0u8; count * size];
    let start = lba.checked_mul(SECTOR as u64).ok_or("the partition table looks damaged")?;
    dev.seek(SeekFrom::Start(start)).map_err(io)?;
    dev.read_exact(&mut table).map_err(io)?;
    let mut out = Vec::new();
    for i in 0..count {
        let e = &table[i * size..(i + 1) * size];
        if e[..16] == ESP_GUID {
            let (first, last) = (u64at(e, 32), u64at(e, 40));
            // an entry past what a disk can hold is a damaged one, not a partition with a wrapped length
            if let Some(len) = last.checked_sub(first).and_then(|n| n.checked_add(1)).and_then(|n| n.checked_mul(SECTOR as u64)) {
                out.push(EspPart { number: i + 1, len });
            }
        }
    }
    Ok(out)
}

/// A FAT32 boot sector at LBA 0 of a whole disk.
fn bare_fat32(dev: &mut dyn Dev) -> bool {
    let mut bs = [0u8; SECTOR];
    dev.seek(SeekFrom::Start(0)).is_ok() && dev.read_exact(&mut bs).is_ok() && bs[510..] == [0x55, 0xAA] && &bs[82..90] == b"FAT32   "
}

/// `boot-uuid=` value from a boot-args file, lowercased.
pub fn boot_uuid_of(xargs: &str) -> Option<String> {
    xargs
        .split_whitespace()
        .find_map(|t| t.strip_prefix("boot-uuid="))
        .map(|v| v.trim_matches('"').to_ascii_lowercase())
}

fn read_xargs(dev: Box<dyn Dev>) -> Option<String> {
    let fs = fatfs::FileSystem::new(dev, fatfs::FsOptions::new()).ok()?;
    let mut f = fs.root_dir().open_file("anathema/xargs.txt").ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}

struct Found {
    path: String,
    len: u64,
    /// macOS has it mounted: the device can't be opened
    mount: Option<Box<dyn Mounted>>,
}

/// Path and size of the one ESP whose xargs.txt carries `boot_uuid`.
pub fn discover(src: &dyn DiskSource, boot_uuid: &str) -> Result<(String, u64), String> {
    match look(src, boot_uuid)? {
        Found { mount: Some(_), .. } => Err(MOUNTED.into()),
        f => Ok((f.path, f.len)),
    }
}

fn look(src: &dyn DiskSource, boot_uuid: &str) -> Result<Found, String> {
    let want = boot_uuid.trim().trim_matches('"').to_ascii_lowercase();
    let mut found: Vec<Found> = Vec::new();
    // a partition macOS has mounted can't be opened: then "not found" would send people looking for the wrong fault
    let mut busy = None;
    for disk in src.whole_disks() {
        let Ok(mut d) = src.open(&disk, false, None) else { continue };
        let Ok(parts) = gpt_esps(&mut *d) else { continue };
        // a stick written as one bare FAT32 volume (no partition table, as QEMU test sticks are)
        let bare = parts.is_empty() && bare_fat32(&mut *d);
        drop(d);
        let mut cands: Vec<(String, Option<u64>)> =
            parts.iter().map(|p| (src.partition_path(&disk, p.number), Some(p.len))).collect();
        if bare {
            cands.push((disk.clone(), None));
        }
        for (path, len) in cands {
            // read-only: these are the EFI partitions of every drive, other systems' included
            let (xargs, mount) = match src.open(&path, false, len) {
                Ok(d) => (read_xargs(d), None),
                Err(e) if e.kind() == std::io::ErrorKind::ResourceBusy => match src.mounted(&path) {
                    Ok(Some(m)) => match m.read("anathema/xargs.txt", 1 << 16) {
                        Ok(x) => (x.and_then(|x| String::from_utf8(x).ok()), Some(m)),
                        Err(_) => {
                            busy = Some(e);
                            continue;
                        }
                    },
                    _ => {
                        busy = Some(e);
                        continue;
                    }
                },
                Err(_) => continue,
            };
            if xargs.is_some_and(|x| boot_uuid_of(&x).as_deref() == Some(want.as_str())) {
                found.push(Found { path, len: len.unwrap_or(0), mount });
            }
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(match busy {
            Some(e) => not_opened(&e),
            None => "Could not find the boot partition of this Anathema install.".into(),
        }),
        _ => Err("More than one boot partition claims to belong to this install.".into()),
    }
}

/// macOS lets nobody write to a partition that is mounted, and whoever mounted it may be using it: they take it away.
fn not_opened(e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::ResourceBusy {
        return MOUNTED.into();
    }
    format!("Could not open the boot partition: {e}")
}

pub const MOUNTED: &str = "Anathema's boot partition is open. Eject the drive called EFI in Finder and try again.";

/// Mounted where nothing can be written: not even the few notes for the loader.
pub const READ_ONLY: &str = "Anathema's boot partition is open and can't be written to. Eject the drive called EFI in Finder and try again.";

/// Writes `new` over what `path` has at `at`, on the partition macOS has mounted.
pub fn write_over(m: &dyn Mounted, path: &str, at: u64, new: &[u8]) -> Result<(), String> {
    m.write_over(path, at, new).map_err(|e| match e.kind() {
        std::io::ErrorKind::ReadOnlyFilesystem => READ_ONLY.into(),
        _ => format!("{MOUNTED} {path} was not written: {e}"),
    })
}

/// Opener that discovers once and then reuses the partition it found.
pub struct Discovering<S: DiskSource> {
    pub source: S,
    pub boot_uuid: String,
    found: std::sync::Mutex<Option<(String, u64)>>,
}

impl<S: DiskSource> Discovering<S> {
    pub fn new(source: S, boot_uuid: String) -> Self {
        Discovering { source, boot_uuid, found: std::sync::Mutex::new(None) }
    }
}

impl<S: DiskSource> EspOpener for Discovering<S> {
    fn settle(&self) -> Result<(), String> {
        match &*self.found.lock().unwrap() {
            Some((path, _)) => self.source.settle(path).map_err(|e| format!("The boot partition did not take the changes: {e}")),
            None => Ok(()),
        }
    }
    fn open(&self) -> Result<Box<dyn Dev>, String> {
        let mut slot = self.found.lock().unwrap();
        if slot.is_none() {
            *slot = Some(discover(&self.source, &self.boot_uuid)?);
        }
        let (path, len) = slot.clone().unwrap();
        self.source.open(&path, true, (len > 0).then_some(len)).map_err(|e| not_opened(&e))
    }
    /// Looked for anew each time: it may have been taken away, and another one mounted, since.
    fn mounted(&self) -> Result<Option<Box<dyn Mounted>>, String> {
        Ok(look(&self.source, &self.boot_uuid)?.mount)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(table_lba: u64, first: u64, last: u64) -> std::io::Cursor<Vec<u8>> {
        let mut d = vec![0u8; 4 * SECTOR];
        d[SECTOR..SECTOR + 8].copy_from_slice(b"EFI PART");
        d[SECTOR + 72..SECTOR + 80].copy_from_slice(&table_lba.to_le_bytes());
        d[SECTOR + 80..SECTOR + 84].copy_from_slice(&4u32.to_le_bytes());
        d[SECTOR + 84..SECTOR + 88].copy_from_slice(&128u32.to_le_bytes());
        let e = &mut d[2 * SECTOR..];
        e[..16].copy_from_slice(&ESP_GUID);
        e[32..40].copy_from_slice(&first.to_le_bytes());
        e[40..48].copy_from_slice(&last.to_le_bytes());
        std::io::Cursor::new(d)
    }

    /// One disk with one EFI partition that is mounted.
    struct Mounted;
    impl DiskSource for Mounted {
        fn whole_disks(&self) -> Vec<String> {
            vec!["disk1".into()]
        }
        fn partition_path(&self, disk: &str, number: usize) -> String {
            format!("{disk}s{number}")
        }
        fn open(&self, path: &str, _: bool, _: Option<u64>) -> std::io::Result<Box<dyn Dev>> {
            if path == "disk1" {
                return Ok(Box::new(disk(2, 40, 2087)));
            }
            Err(std::io::Error::from_raw_os_error(16))
        }
    }

    #[test]
    fn a_mounted_boot_partition_is_not_said_to_be_missing() {
        let e = discover(&Mounted, "x").unwrap_err();
        assert_eq!(e, MOUNTED);
        // mounted after it was found
        let late = Discovering { source: Mounted, boot_uuid: "x".into(), found: Some(("disk1s1".into(), 0)).into() };
        assert_eq!(late.open().err().unwrap(), MOUNTED);
    }

    /// Several disks with one EFI partition each; Some: mounted, with the boot-uuid of its xargs.txt and what was written.
    type Written = std::rc::Rc<std::cell::RefCell<Vec<(&'static str, String)>>>;
    struct Several(Vec<(&'static str, Option<&'static str>, bool)>, Written);
    struct At(&'static str, &'static str, bool, Written);
    impl crate::mounted::Mounted for At {
        fn read(&self, path: &str, _: u64) -> std::io::Result<Option<Vec<u8>>> {
            Ok((path == "anathema/xargs.txt").then(|| format!("-v boot-uuid={}", self.1).into_bytes()))
        }
        fn write_over(&self, path: &str, _: u64, _: &[u8]) -> std::io::Result<()> {
            if self.2 {
                return Err(std::io::Error::from_raw_os_error(30));
            }
            self.3.borrow_mut().push((self.0, path.into()));
            Ok(())
        }
    }
    impl DiskSource for Several {
        fn whole_disks(&self) -> Vec<String> {
            self.0.iter().map(|d| d.0.into()).collect()
        }
        fn partition_path(&self, disk: &str, number: usize) -> String {
            format!("{disk}s{number}")
        }
        fn open(&self, path: &str, _: bool, _: Option<u64>) -> std::io::Result<Box<dyn Dev>> {
            match self.0.iter().any(|d| d.0 == path) {
                true => Ok(Box::new(disk(2, 40, 2087))),
                false => Err(std::io::Error::from_raw_os_error(16)),
            }
        }
        fn mounted(&self, path: &str) -> std::io::Result<Option<Box<dyn crate::mounted::Mounted>>> {
            let d = self.0.iter().find(|d| format!("{}s1", d.0) == path);
            Ok(d.and_then(|d| d.1.map(|uuid| Box::new(At(d.0, uuid, d.2, self.1.clone())) as Box<dyn crate::mounted::Mounted>)))
        }
    }

    #[test]
    fn only_the_mounted_partition_of_this_install_is_written() {
        const OURS: &str = "aaaa-1";
        let one = |disks: &[(&'static str, Option<&'static str>, bool)]| {
            let w = Written::default();
            let esp = Discovering { source: Several(disks.to_vec(), w.clone()), boot_uuid: "AAAA-1".into(), found: None.into() };
            assert!(esp.open().is_err());
            let r = esp.mounted().and_then(|m| m.ok_or("none".to_string())).and_then(|m| write_over(&*m, "note", 0, b"x"));
            let w = w.borrow().clone();
            (r, w)
        };
        // Windows' own or a stick's EFI partition is mounted too, before or after ours
        for disks in [[("disk0", Some("bbbb-2"), false), ("disk1", Some(OURS), false)], [("disk1", Some(OURS), false), ("disk2", Some("bbbb-2"), false)]] {
            assert_eq!(one(&disks), (Ok(()), vec![("disk1", "note".to_string())]));
        }
        assert_eq!(one(&[("disk1", Some(OURS), true)]), (Err(READ_ONLY.into()), vec![]));
        // somebody else's only, a copy of ours beside it, or busy and nobody can say where
        assert!(one(&[("disk0", Some("bbbb-2"), false)]).0.unwrap_err().starts_with("Could not find the boot partition"));
        assert!(one(&[("disk1", Some(OURS), false), ("disk2", Some(OURS), false)]).0.unwrap_err().starts_with("More than one"));
        assert_eq!(one(&[("disk1", None, false)]), (Err(MOUNTED.into()), vec![]));
        assert_eq!(discover(&Several(vec![("disk1", Some(OURS), false)], Default::default()), OURS).unwrap_err(), MOUNTED);
    }

    #[test]
    fn damaged_partition_tables_give_no_wrapped_numbers() {
        assert_eq!(gpt_esps(&mut disk(2, 40, 2087)).unwrap(), [EspPart { number: 1, len: 2048 * SECTOR as u64 }]);
        assert_eq!(gpt_esps(&mut disk(2, 0, u64::MAX)).unwrap(), []);
        assert_eq!(gpt_esps(&mut disk(2, 0, 1 << 60)).unwrap(), []);
        assert!(gpt_esps(&mut disk(1 << 60, 0, 0)).is_err());
        assert!(gpt_esps(&mut disk(u64::MAX, 0, 0)).is_err());
    }
}
