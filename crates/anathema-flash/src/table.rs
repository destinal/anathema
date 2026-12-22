//! The partition table each drive gets for itself.
//!
//! `mkimage.py` derives the ids in the image's table from the image id, so that a build can be repeated. Written as they
//! are, two drives made from one release carry the same disk id, and Windows keeps the second of two disks with one id
//! offline. The image's table also only covers the image: its second copy lies right behind the partition and not at the
//! end of the drive, where every system looks for it. So a drive gets the image's table with random ids and the drive's
//! own size. `write` checks everything else against the signed image, and these two tables byte for byte.

pub const SECTOR: u64 = 512;
/// Protective MBR, header and entries at the start of the drive.
pub const FRONT: usize = 34 * 512;
/// Entries and header at the end of the drive.
pub const BACK: usize = 33 * 512;
/// "EFI PART", the start of the header in the second sector.
const MAGIC: &[u8] = b"EFI PART";

/// Random ids for one drive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ids {
    pub disk: [u8; 16],
    pub partition: [u8; 16],
}

impl Ids {
    pub fn random() -> std::io::Result<Ids> {
        Ok(Ids { disk: crate::platform::random_guid()?, partition: crate::platform::random_guid()? })
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for b in data {
        c ^= *b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
        }
    }
    !c
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

/// Does an image that begins with `front` have a GPT at all?
pub fn has_table(front: &[u8]) -> bool {
    front.len() >= FRONT && &front[512..520] == MAGIC
}

/// The tables (start, end) of a drive of `drive` bytes for an image of `image` bytes that begins with `front`: the same
/// partition, with the ids and the size of this drive. Only the table `mkimage.py` writes is known here.
pub fn for_drive(front: &[u8], image: u64, drive: u64, ids: Ids) -> Result<(Vec<u8>, Vec<u8>), String> {
    if !has_table(front) {
        return Err("it has no partition table".into());
    }
    let mut mbr = front[..512].to_vec();
    let mut head = front[512..1024].to_vec();
    let mut entries = front[1024..FRONT].to_vec();
    if u32_at(&head, 12) != 92 || u64_at(&head, 24) != 1 || u64_at(&head, 72) != 2 || (u32_at(&head, 80), u32_at(&head, 84)) != (128, 128) {
        return Err("its partition table is not one this program knows".into());
    }
    if crc32(&sealed(&head)[..92]) != crc32(&head[..92]) || crc32(&entries) != u32_at(&head, 88) {
        return Err("its partition table is damaged".into());
    }
    if (u64_at(&head, 32) + 1).checked_mul(SECTOR) != Some(image) {
        return Err("its partition table is for another size".into());
    }
    let used: Vec<usize> = (0..128).filter(|i| entries[i * 128..i * 128 + 16] != [0; 16]).collect();
    if used != [0] {
        return Err("it does not have exactly one partition".into());
    }
    let last = drive / SECTOR - 1;
    // the image's own second table is cleared on the drive, so the drive's must not lie on it
    if drive % SECTOR != 0 || drive < image + BACK as u64 {
        return Err("the drive has no room for its partition table".into());
    }

    entries[16..32].copy_from_slice(&ids.partition);
    head[32..40].copy_from_slice(&last.to_le_bytes());
    head[48..56].copy_from_slice(&(last - 33).to_le_bytes());
    head[56..72].copy_from_slice(&ids.disk);
    let sum = crc32(&entries);
    head[88..92].copy_from_slice(&sum.to_le_bytes());
    let mut other = head.clone();
    other[24..32].copy_from_slice(&last.to_le_bytes());
    other[32..40].copy_from_slice(&1u64.to_le_bytes());
    other[72..80].copy_from_slice(&(last - 32).to_le_bytes());
    mbr[446 + 12..446 + 16].copy_from_slice(&last.min(u32::MAX as u64).to_le_bytes()[..4]);
    Ok(([mbr, sealed(&head), entries.clone()].concat(), [entries, sealed(&other)].concat()))
}

/// The header with its checksum put right.
fn sealed(head: &[u8]) -> Vec<u8> {
    let mut h = head.to_vec();
    h[16..20].fill(0);
    let c = crc32(&h[..92]);
    h[16..20].copy_from_slice(&c.to_le_bytes());
    h
}
