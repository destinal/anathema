//! Read-only export from make_stick's 512-byte-sector GPT, including Windows PhysicalDrive handles.
use anathema_bootlog::{latest, Snapshot, PARTITION_SIZE};
use std::io::{self, Cursor, Read, Seek, SeekFrom};

// GPT stores the first three UUID fields little-endian.
const TYPE: &[u8; 16] = b"olvn-gnaathema01";

fn invalid() -> io::Error {
    io::Error::other("expected a valid GPT with one 64 MiB bootlog partition")
}

pub fn recover(disk: &mut (impl Read + Seek)) -> io::Result<Option<Snapshot>> {
    let mut header = [0; 512];
    disk.seek(SeekFrom::Start(512))?;
    disk.read_exact(&mut header)?;
    let u32_at = |b: &[u8], i| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    let u64_at = |b: &[u8], i| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
    let crc = u32_at(&header, 16);
    header[16..20].fill(0);
    let size = u32_at(&header, 12) as usize;
    if &header[..8] != b"EFI PART"
        || !(92..=512).contains(&size)
        || crc32fast::hash(&header[..size]) != crc
        || u64_at(&header, 24) != 1
        || u64_at(&header, 72) != 2
        || u32_at(&header, 84) != 128
    {
        return Err(invalid());
    }
    let count = u32_at(&header, 80) as usize;
    if !(1..=4096).contains(&count) {
        return Err(invalid());
    }
    let mut entries = vec![0; (count * 128).next_multiple_of(512)];
    disk.read_exact(&mut entries)?;
    entries.truncate(count * 128);
    if crc32fast::hash(&entries) != u32_at(&header, 88) {
        return Err(invalid());
    }
    let mut logs = entries
        .as_chunks::<128>()
        .0
        .iter()
        .filter(|p| &p[..16] == TYPE);
    let entry = logs.next().ok_or_else(invalid)?;
    let start = u64_at(entry, 32);
    let end = u64_at(entry, 40);
    if logs.next().is_some()
        || start < u64_at(&header, 40)
        || end > u64_at(&header, 48)
        || end.checked_sub(start) != Some(PARTITION_SIZE / 512 - 1)
    {
        return Err(invalid());
    }
    disk.seek(SeekFrom::Start(start.checked_mul(512).ok_or_else(invalid)?))?;
    let mut partition = vec![0; PARTITION_SIZE as usize];
    disk.read_exact(&mut partition)?;
    latest(&mut Cursor::new(partition))
}
