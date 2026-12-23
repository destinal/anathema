//! The last step of an installation: the loader gets the name a firmware looks for, by one sector written to the FAT32 boot
//! partition itself. Linux's own rename does it in several writes (a new entry without its place, the old one away, the
//! place): the PC losing its power between them left the loader under no name (seen in QEMU). One sector is there or not.

use std::fs::File;
use std::os::unix::fs::FileExt;

type Name = [u8; 11];
const WAITS: &Name = b"BOOTX64 LDR";
const LOADER: &Name = b"BOOTX64 EFI";
const DIR: u8 = 0x10;
const LONG: u8 = 0x0F;

struct Fat<'a> {
    f: &'a File,
    cluster: u64,
    table: u64,
    data: u64,
    root: u64,
}

struct Entry {
    /// where it is on the partition
    at: u64,
    name: Name,
    first: u64,
    size: u32,
    dir: bool,
    /// a long name stands before it, which goes with the short one
    long: bool,
}

impl Fat<'_> {
    fn open(f: &File) -> Result<Fat<'_>, String> {
        let mut b = [0u8; 512];
        f.read_exact_at(&mut b, 0).map_err(|e| format!("reading the boot partition: {e}"))?;
        let n16 = |i: usize| u64::from(u16::from_le_bytes([b[i], b[i + 1]]));
        let n32 = |i: usize| u64::from(u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]));
        let (sector, per_cluster) = (n16(11), u64::from(b[13]));
        if &b[82..87] != b"FAT32" || sector != 512 || !per_cluster.is_power_of_two() {
            return Err("the boot partition is not the FAT32 this installer made".into());
        }
        Ok(Fat { f, cluster: per_cluster * sector, table: n16(14) * sector, data: (n16(14) + u64::from(b[16]) * n32(36)) * sector, root: n32(44) })
    }

    fn entries(&self, folder: u64) -> Result<Vec<Entry>, String> {
        let bad = |e: std::io::Error| format!("reading a folder of the boot partition: {e}");
        let (mut all, mut c, mut long) = (vec![], folder, false);
        // no folder of ours is longer than a few clusters: a longer chain runs in a circle
        for _ in 0..1024 {
            if c < 2 {
                break;
            }
            let start = self.data + (c - 2) * self.cluster;
            let mut b = vec![0u8; self.cluster as usize];
            self.f.read_exact_at(&mut b, start).map_err(bad)?;
            for (i, e) in b.chunks_exact(32).enumerate() {
                match (e[0], e[11]) {
                    (0, _) => return Ok(all),
                    (0xE5, _) => long = false,
                    (_, a) if a & 0x3F == LONG => long = true,
                    (_, a) => {
                        let first = u64::from(u16::from_le_bytes([e[20], e[21]])) << 16 | u64::from(u16::from_le_bytes([e[26], e[27]]));
                        all.push(Entry { at: start + 32 * i as u64, name: e[..11].try_into().unwrap(), first, size: u32::from_le_bytes([e[28], e[29], e[30], e[31]]), dir: a & DIR != 0, long });
                        long = false;
                    }
                }
            }
            let mut n = [0u8; 4];
            self.f.read_exact_at(&mut n, self.table + 4 * c).map_err(bad)?;
            c = u64::from(u32::from_le_bytes(n) & 0x0FFF_FFFF);
            if c >= 0x0FFF_FFF8 {
                return Ok(all);
            }
        }
        Err("a folder of the boot partition is damaged".into())
    }

    fn folder(&self, parent: u64, name: &Name) -> Result<Option<u64>, String> {
        Ok(self.entries(parent)?.into_iter().find(|e| e.dir && e.name == *name).map(|e| e.first))
    }
}

/// Gives the loader (and the start menu, which stands in its place beside another system) its name on `f`, the boot
/// partition, which is not mounted. Done already: nothing is written. True: the start menu is there.
pub fn name_loader(f: &File) -> Result<bool, String> {
    let fat = Fat::open(f)?;
    let missing = || "the loader is not on the boot partition".to_string();
    let efi = fat.folder(fat.root, b"EFI        ")?.ok_or_else(missing)?;
    let ours = fat.folder(efi, b"ANATHEMA   ")?;
    let boot = fat.folder(efi, b"BOOT       ")?.ok_or_else(missing)?;
    // what a firmware starts by itself comes last
    for folder in ours.into_iter().chain([boot]) {
        let all = fat.entries(folder)?;
        let find = |n: &Name| all.iter().find(|e| !e.dir && e.name == *n);
        match (find(WAITS), find(LOADER)) {
            (None, Some(e)) if e.size > 0 => {}
            (Some(e), None) if e.size > 0 && !e.long => {
                let mut sector = [0u8; 512];
                let (start, i) = (e.at / 512 * 512, (e.at % 512) as usize);
                f.read_exact_at(&mut sector, start).and_then(|_| {
                    sector[i..i + 11].copy_from_slice(LOADER);
                    f.write_all_at(&sector, start)
                }).and_then(|_| f.sync_all()).map_err(|e| format!("naming the loader: {e}"))?;
            }
            _ => return Err(missing()),
        }
    }
    Ok(match ours {
        Some(o) => fat.entries(o)?.iter().any(|e| &e.name == b"MENU    EFI" && e.size > 0),
        None => false,
    })
}

#[cfg(test)]
mod tests {
    /// For test-loader-cuts.py, which repeats it from what a cut after every single write leaves on the drive.
    #[test]
    #[ignore = "needs a boot partition: test-loader-cuts.py"]
    fn name_loader_here() {
        let f = std::fs::File::options().read(true).write(true).open(std::env::var("ANATHEMA_TEST_ESP").unwrap()).unwrap();
        println!("menu: {}", super::name_loader(&f).unwrap());
    }
}
