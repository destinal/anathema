//! Small signed programs, kext collections that list them, and a power supply for the volume and the boot partition.
use super::Mem;
use anathema_update::blockdev::{Aligned, Dev};
use anathema_update::esp::EspOpener;
use anathema_update::trustlist;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};

/// room for the list in every collection here
pub const ROOM: usize = 1024;

/// An ad-hoc signed x86_64 Mach-O file, small but whole.
pub fn program(ident: &str, build: u8, requirement: &str) -> Vec<u8> {
    let be = |v: usize| (v as u32).to_be_bytes();
    let mut code = vec![build; 5000];
    code[..4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]);
    code[4..8].copy_from_slice(&0x0100_0007u32.to_le_bytes());
    code[16..20].copy_from_slice(&1u32.to_le_bytes());
    code[20..24].copy_from_slice(&16u32.to_le_bytes());
    code[32..36].copy_from_slice(&0x1du32.to_le_bytes());
    code[36..40].copy_from_slice(&16u32.to_le_bytes());
    code[40..44].copy_from_slice(&5000u32.to_le_bytes());
    let mut reqs = [be(0xfade_0c01), be(20 + 8 + requirement.len()), be(1), be(3), be(20)].concat();
    reqs.extend([be(0xfade_0c00), be(8 + requirement.len())].concat());
    reqs.extend(requirement.as_bytes());
    let (id_at, hash_at) = (44, 44 + ident.len() + 1);
    let cd_len = hash_at + 2 * 32;
    let sig_len = 12 + 16 + cd_len + reqs.len();
    code[44..48].copy_from_slice(&(sig_len as u32).to_le_bytes());
    let mut cd = [be(0xfade_0c02), be(cd_len), be(0x20100), be(2), be(hash_at), be(id_at), be(0), be(2), be(5000)].concat();
    cd.extend([32, 2, 0, 12]);
    cd.extend([0; 4]);
    cd.extend(ident.as_bytes());
    cd.push(0);
    for p in code.chunks(4096) {
        cd.extend(Sha256::digest(p));
    }
    let cd_at = 12 + 16;
    let mut sig = [be(0xfade_0cc0), be(sig_len), be(2), be(0), be(cd_at), be(2), be(cd_at + cd_len)].concat();
    sig.extend(cd);
    sig.extend(reqs);
    code.extend(sig);
    code
}

pub fn cdhash(p: &[u8]) -> [u8; 20] {
    anathema_update::macho::read(&mut io::Cursor::new(p), true).filter(|s| s.verified).unwrap().hashes[0].0
}

/// A collection as the loader reads it: AnathemaAMFI's slot with its size word (trustcache.h), and a list of `hashes`.
pub fn collection(fill: u8, hashes: &[[u8; 20]]) -> Vec<u8> {
    let mut l = Vec::new();
    if !hashes.is_empty() {
        l.extend(b"ANTC\x01\0\0\0");
        l.extend([5; 16]);
        l.extend((hashes.len() as u32).to_le_bytes());
        l.extend([0; 4]);
        for h in hashes.iter().collect::<BTreeSet<_>>() {
            l.extend(h);
            l.extend([2, 1]);
        }
        let sum = Sha256::digest(&l);
        l.extend(sum);
    }
    let mut i = vec![fill; 3000];
    i.extend((24 + ROOM as u32).to_le_bytes());
    i.extend([0; 12]);
    i.extend(b"AnathemaTCSlot1\0");
    i.extend((ROOM as u32).to_le_bytes());
    i.extend((l.len() as u32).to_le_bytes());
    l.resize(ROOM, 0);
    i.extend(l);
    i.extend(vec![fill; 2000]);
    i
}

pub fn listed(kc: &[u8]) -> BTreeSet<[u8; 20]> {
    trustlist::read(kc).unwrap().entries.keys().copied().collect()
}

/// The power: goes after `left` more writes, to whichever disk. What runs afterwards writes nothing.
pub struct Power {
    pub left: AtomicIsize,
    gone: AtomicBool,
}

impl Power {
    pub fn new(left: isize) -> Self {
        Power { left: AtomicIsize::new(left), gone: AtomicBool::new(false) }
    }
    pub fn write(&self) {
        if self.left.fetch_sub(1, SeqCst) <= 0 && !self.gone.swap(true, SeqCst) {
            std::panic::resume_unwind(Box::new("power cut"));
        }
    }
}

pub struct Disk<'p>(pub Mem, pub &'p Power);
struct Raw(Mem, *const Power);

impl Read for Raw {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.0.read(b)
    }
}

impl Seek for Raw {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

impl Write for Raw {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        // SAFETY: the power outlives every device opened in `with`
        let p = unsafe { &*self.1 };
        if !p.gone.load(SeqCst) {
            p.write();
        }
        if p.gone.load(SeqCst) {
            return Err(io::Error::new(io::ErrorKind::Other, "no power"));
        }
        self.0.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl EspOpener for Disk<'_> {
    fn open(&self) -> Result<Box<dyn Dev>, String> {
        let len = self.0.len();
        Ok(Box::new(Aligned::new(Raw(self.0.clone(), self.1), Some(len)).map_err(|e| e.to_string())?))
    }
}
