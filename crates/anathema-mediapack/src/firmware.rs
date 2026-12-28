//! Firmware files behind a pack, in the same partition: what a Wi-Fi card needs on a PC that has no other connection.
//!
//! The partition is longer than the pack then. A program that doesn't know about this reads only the pack, and one that
//! does finds nothing behind an older drive's. Files are looked up by the SHA-256 the reader already has, never by name,
//! so neither the index nor the files have to be trusted, and the list the drive was made with may be another one.
//!
//! [`INDEX`] bytes: [`MAGIC`], the number of files (u32), 12 zero bytes, the SHA-256 of this area with zeros in its place,
//! then for each file its SHA-256, place and length (u64 each, the place counted from the start of this area). The files
//! follow, each on an [`ALIGN`] boundary.

use crate::{At, ALIGN};
use sha2::{Digest, Sha256};
use std::io;

pub const INDEX: u64 = 64 << 10;
/// Largest file, held in memory while it is checked.
pub const MAX_FILE: u64 = 64 << 20;
const MAGIC: &[u8; 16] = b"ANATHEMA-FIRM-1\n";
const SUM: std::ops::Range<usize> = 32..64;
const FIRST: usize = 64;
const ENTRY: usize = 48;

/// Length for files of these sizes.
pub fn len(sizes: impl Iterator<Item = u64>) -> u64 {
    INDEX + sizes.map(|n| n.next_multiple_of(ALIGN)).sum::<u64>()
}

fn sum(index: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(&index[..SUM.start]);
    h.update([0u8; 32]);
    h.update(&index[SUM.end..]);
    h.finalize().into()
}

pub fn build(files: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    if FIRST + files.len() * ENTRY > INDEX as usize || files.iter().any(|f| f.is_empty() || f.len() as u64 > MAX_FILE) {
        return Err("too many firmware files, or one of a size that can't be".into());
    }
    let mut out = vec![0u8; INDEX as usize];
    out[..16].copy_from_slice(MAGIC);
    out[16..20].copy_from_slice(&(files.len() as u32).to_le_bytes());
    for (n, f) in files.iter().enumerate() {
        let (e, at) = (FIRST + n * ENTRY, out.len() as u64);
        out[e..e + 32].copy_from_slice(&Sha256::digest(f));
        out[e + 32..e + 40].copy_from_slice(&at.to_le_bytes());
        out[e + 40..e + 48].copy_from_slice(&(f.len() as u64).to_le_bytes());
        out.extend_from_slice(f);
        out.resize(out.len().next_multiple_of(ALIGN as usize), 0);
    }
    let s = sum(&out[..INDEX as usize]);
    out[SUM].copy_from_slice(&s);
    Ok(out)
}

/// The firmware at `start` of `from`; every file is checked each time it is read.
pub struct Files<R> {
    from: R,
    start: u64,
    /// SHA-256, place, length
    index: Vec<([u8; 32], u64, u64)>,
}

impl<R: At> Files<R> {
    /// `room`: the bytes there are from `start` on. Fails when there is no index, or a damaged one.
    pub fn open(from: R, start: u64, room: u64) -> io::Result<Files<R>> {
        let bad = |kind, why: &str| io::Error::new(kind, why);
        if room < INDEX {
            return Err(bad(io::ErrorKind::NotFound, "there are no firmware files here"));
        }
        let mut x = vec![0u8; INDEX as usize];
        from.read_at(start, &mut x)?;
        if x[..16] != MAGIC[..] {
            return Err(bad(io::ErrorKind::NotFound, "there are no firmware files here"));
        }
        let count = u32::from_le_bytes(x[16..20].try_into().unwrap()) as usize;
        if sum(&x)[..] != x[SUM] || count > (INDEX as usize - FIRST) / ENTRY {
            return Err(bad(io::ErrorKind::InvalidData, "the list of the firmware files here is damaged"));
        }
        let number = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap());
        // one past the end is left out, and the others still count
        let index = x[FIRST..FIRST + count * ENTRY]
            .chunks(ENTRY)
            .map(|e| (e[..32].try_into().unwrap(), number(&e[32..40]), number(&e[40..48])))
            .filter(|(_, at, len)| *at >= INDEX && *len <= MAX_FILE && at.checked_add(*len).is_some_and(|end| end <= room))
            .collect();
        Ok(Files { from, start, index })
    }

    /// The SHA-256 of every file.
    pub fn list(&self) -> impl Iterator<Item = &[u8; 32]> {
        self.index.iter().map(|e| &e.0)
    }

    pub fn read(&self, sha256: &[u8; 32]) -> io::Result<Vec<u8>> {
        let (_, at, len) = self.index.iter().find(|e| e.0 == *sha256).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "the file is not here"))?;
        let mut data = vec![0u8; *len as usize];
        self.from.read_at(self.start + at, &mut data)?;
        if Sha256::digest(&data)[..] != sha256[..] {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the file here is damaged"));
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(b: &[u8]) -> [u8; 32] {
        Sha256::digest(b).into()
    }

    /// three made-up files behind 8192 bytes of something else
    fn sample() -> (Vec<Vec<u8>>, Vec<u8>) {
        let files = vec![b"a licence".to_vec(), vec![7u8; 5000], vec![8u8; 4096]];
        let mut d = vec![0xEE; 8192];
        d.extend(build(&files).unwrap());
        (files, d)
    }

    fn open(d: &[u8]) -> io::Result<Files<Vec<u8>>> {
        Files::open(d.to_vec(), 8192, d.len() as u64 - 8192)
    }

    #[test]
    fn files_come_back_by_their_hash() {
        let (files, d) = sample();
        assert_eq!(d.len() as u64 - 8192, len(files.iter().map(|f| f.len() as u64)));
        let t = open(&d).unwrap();
        assert_eq!(t.list().count(), 3);
        for f in &files {
            assert_eq!(&t.read(&sha(f)).unwrap(), f);
        }
        assert_eq!(t.read(&sha(b"another")).unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn an_altered_or_cut_file_is_refused_and_the_others_still_read() {
        let (files, d) = sample();
        let mut altered = d.clone();
        altered[8192 + INDEX as usize + 4096 + 77] ^= 1;
        let t = open(&altered).unwrap();
        assert_eq!(t.read(&sha(&files[1])).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(t.read(&sha(&files[0])).is_ok() && t.read(&sha(&files[2])).is_ok());
        let t = open(&d[..d.len() - 1]).unwrap();
        assert!(t.read(&sha(&files[2])).is_err() && t.read(&sha(&files[1])).is_ok());
        // the partition ends inside the last file, the drive goes on
        let t = Files::open(d.clone(), 8192, d.len() as u64 - 8192 - 1).unwrap();
        assert!(t.read(&sha(&files[2])).is_err() && t.read(&sha(&files[1])).is_ok());
    }

    #[test]
    fn a_damaged_index_opens_nothing_and_never_panics() {
        let (_, d) = sample();
        for at in [0, 16, 19, 33, 64, 64 + 33, 64 + 47, INDEX as usize - 1] {
            let mut x = d.clone();
            x[8192 + at] ^= 0x80;
            assert!(open(&x).is_err(), "byte {at}");
        }
        assert!(open(&d[..8192]).is_err() && open(&d[..9000]).is_err() && open(&vec![0; 200_000]).is_err());
        // a right checksum over places that can't be
        let mut x = d[8192..].to_vec();
        x[64 + 32..64 + 40].copy_from_slice(&u64::MAX.to_le_bytes());
        x[112 + 40..112 + 48].copy_from_slice(&u64::MAX.to_le_bytes());
        let s = sum(&x[..INDEX as usize]);
        x[SUM].copy_from_slice(&s);
        assert_eq!(Files::open(x.clone(), 0, x.len() as u64).unwrap().list().count(), 1);
    }

    /// An installer from before this reads the pack of a longer partition as ever.
    #[test]
    fn a_pack_with_firmware_behind_it_still_opens() {
        let (m, mut d) = crate::tests::sample();
        let files = [b"x".to_vec()];
        d.extend(build(&files).unwrap());
        let (at, room) = (m.pack_len, d.len() as u64 - m.pack_len);
        assert_eq!(Files::open(d.clone(), at, room).unwrap().read(&sha(b"x")).unwrap(), b"x");
        let p = crate::Pack::open(d, m.clone()).unwrap();
        assert!(m.blocks.iter().all(|b| p.read(b).is_ok()));
    }
}
