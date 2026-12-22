//! Every drive gets a partition table of its own, and the read back still speaks for every byte. Plain files stand in for
//! the drives.

use anathema_flash::disks::Disk;
use anathema_flash::event::{Collect, Event, Failure};
use anathema_flash::flow::{self, Env, WriteRequest};
use anathema_flash::identity::Identity;
use anathema_flash::platform::{bring_online, DiskAttributes};
use anathema_flash::safety::{self, Picked, Policy};
use anathema_flash::table::{self, BACK, FRONT};
use anathema_flash::write::{self, Dest, Target};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const IMAGE: usize = 9 << 20;
const DRIVE: u64 = 40 << 20;

fn crc(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |c, b| (0..8).fold(c ^ *b as u32, |c, _| (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())))
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

/// What tools/m27/gui/image/mkimage.py makes, with noise for the file system.
fn image() -> Vec<u8> {
    let sectors = (IMAGE / 512) as u64;
    let mut entries = vec![0u8; 128 * 128];
    entries[..16].copy_from_slice(&[0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11, 0xBA, 0x4B, 0, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B]);
    entries[16..32].copy_from_slice(b"an image id seed");
    entries[32..40].copy_from_slice(&2048u64.to_le_bytes());
    entries[40..48].copy_from_slice(&(sectors - 2049).to_le_bytes());
    for (i, c) in "ANATHEMA".encode_utf16().enumerate() {
        entries[56 + 2 * i..58 + 2 * i].copy_from_slice(&c.to_le_bytes());
    }
    let header = |this: u64, other: u64, at: u64| {
        let mut h = vec![0u8; 512];
        h[..8].copy_from_slice(b"EFI PART");
        for (o, v) in [(8, 0x10000u32), (12, 92), (80, 128), (84, 128), (88, crc(&entries))] {
            h[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
        for (o, v) in [(24, this), (32, other), (40, 34), (48, sectors - 34), (72, at)] {
            h[o..o + 8].copy_from_slice(&v.to_le_bytes());
        }
        h[56..72].copy_from_slice(b"seed an image id");
        let c = crc(&h[..92]);
        h[16..20].copy_from_slice(&c.to_le_bytes());
        h
    };
    let mut mbr = vec![0u8; 512];
    mbr[450] = 0xEE;
    mbr[454..458].copy_from_slice(&1u32.to_le_bytes());
    mbr[458..462].copy_from_slice(&(sectors as u32 - 1).to_le_bytes());
    mbr[510..].copy_from_slice(&[0x55, 0xAA]);
    let mut i = [mbr, header(1, sectors - 1, 2), entries.clone()].concat();
    i.extend((i.len()..IMAGE - BACK).map(|n| if n < 1 << 20 { 0 } else { ((n as u32).wrapping_mul(2654435761) >> 13) as u8 }));
    i.extend(entries.clone());
    i.extend(header(sectors - 1, 1, sectors - 33));
    assert_eq!(i.len(), IMAGE);
    i
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn image_in(dir: &Path) -> (PathBuf, Vec<u8>, String) {
    let (p, i) = (dir.join("image.img"), image());
    fs::write(&p, &i).unwrap();
    let s = sha(&i);
    (p, i, s)
}

#[derive(Default)]
struct Log {
    /// what was done, writes as "write OFFSET LENGTH"
    done: Vec<String>,
    /// was there a partition table on the drive after each write but the last?
    tables: Vec<bool>,
}

/// A drive that is a file, of a size and with faults.
#[derive(Clone)]
struct Stick {
    file: PathBuf,
    /// what it says
    size: u64,
    sector: u64,
    /// what it has: writes behind this are lost, or land from the start again
    real: u64,
    wraps: bool,
    /// stores the byte here wrong
    flips: Option<u64>,
    /// how often it can be asked for its state, and is still offline
    offline: u32,
    log: Arc<Mutex<Log>>,
}

impl Stick {
    fn new(file: PathBuf) -> Stick {
        // what an earlier use left on it
        fs::write(&file, vec![0xAB; DRIVE as usize]).unwrap();
        Stick { file, size: DRIVE, sector: 512, real: DRIVE, wraps: false, flips: None, offline: 0, log: Default::default() }
    }
    fn bytes(&self) -> Vec<u8> {
        fs::read(&self.file).unwrap()
    }
    fn untouched(&self) -> bool {
        self.bytes().iter().all(|b| *b == 0xAB)
    }
    fn done(&self) -> Vec<String> {
        self.log.lock().unwrap().done.clone()
    }
}

struct Open(Stick, fs::File, u64);

impl Dest for Stick {
    fn is_device(&self) -> bool {
        true
    }
    fn name(&self) -> String {
        "stick".into()
    }
    fn open(&self, _: u64) -> io::Result<Box<dyn Target>> {
        Ok(Box::new(Open(self.clone(), fs::OpenOptions::new().read(true).write(true).open(&self.file)?, 0)))
    }
}

impl Read for Open {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.1.read(b)?;
        self.2 += n as u64;
        Ok(n)
    }
}

impl Seek for Open {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.2 = self.1.seek(to)?;
        Ok(self.2)
    }
}

impl Write for Open {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let (s, at) = (&self.0, self.2);
        assert_eq!((at % 512, b.len() % 512), (0, 0), "a raw device takes whole sectors");
        let mut b = b.to_vec();
        if let Some(f) = s.flips.filter(|f| (at..at + b.len() as u64).contains(f)) {
            b[(f - at) as usize] ^= 0x40;
        }
        if at < s.real || s.wraps {
            self.1.seek(SeekFrom::Start(at % s.real))?;
            self.1.write_all(&b)?;
        }
        self.2 = at + b.len() as u64;
        let mut head = [0u8; 8];
        self.1.seek(SeekFrom::Start(512))?;
        self.1.read_exact(&mut head)?;
        self.1.seek(SeekFrom::Start(self.2))?;
        let mut l = s.log.lock().unwrap();
        l.done.push(format!("write {at} {}", b.len()));
        l.tables.push(&head == b"EFI PART");
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Target for Open {
    fn identity(&self) -> Result<Identity, String> {
        self.0.log.lock().unwrap().done.push("identity".into());
        Ok(stick_disk("sdb").identity())
    }
    fn geometry(&self) -> io::Result<(u64, u64)> {
        Ok((self.0.size, self.0.sector))
    }
    fn online(&mut self) -> io::Result<Vec<&'static str>> {
        self.0.log.lock().unwrap().done.push("online".into());
        if self.0.offline > 0 {
            self.0.offline -= 1;
            return Err(io::Error::other("it is still offline"));
        }
        Ok(vec![])
    }
    fn clear(&mut self) -> io::Result<()> {
        self.0.log.lock().unwrap().done.push("clear".into());
        Ok(())
    }
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn to_start(&mut self) -> io::Result<()> {
        self.seek(SeekFrom::Start(0)).map(|_| ())
    }
    fn finish(&mut self) {
        self.0.log.lock().unwrap().done.push("finish".into());
    }
}

/// Both tables of a drive: each whole, both for the same drive, and that drive's size. Returns its two ids.
fn ids(d: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let last = (d.len() / 512 - 1) as u64;
    let at = |lba: u64, n: usize| &d[lba as usize * 512..][..n];
    for (this, other, entries) in [(1, last, 2), (last, 1, last - 32)] {
        let h = at(this, 512);
        assert_eq!(&h[..8], b"EFI PART", "sector {this}");
        let mut z = h[..92].to_vec();
        z[16..20].fill(0);
        assert_eq!(crc(&z), u32_at(h, 16), "header checksum in sector {this}");
        assert_eq!(crc(at(entries, 128 * 128)), u32_at(h, 88), "entries checksum in sector {this}");
        assert_eq!((u64_at(h, 24), u64_at(h, 32), u64_at(h, 40), u64_at(h, 48), u64_at(h, 72)), (this, other, 34, last - 33, entries));
        assert_eq!(h[56..72], at(1, 512)[56..72]);
    }
    assert_eq!(at(2, 128 * 128), at(last - 32, 128 * 128));
    assert_eq!(u32_at(d, 458) as u64, last, "the protective partition covers the drive");
    (at(1, 512)[56..72].to_vec(), at(2, 128)[16..32].to_vec())
}

#[test]
fn two_drives_from_one_image_have_ids_of_their_own_and_the_same_contents() {
    let t = tempfile::tempdir().unwrap();
    let (path, img, sum) = image_in(t.path());
    let write = |name: &str| {
        let s = Stick::new(t.path().join(name));
        write::write_verified(&path, &sum, &s, &mut Collect::default()).unwrap();
        s
    };
    let (a, b) = (write("a"), write("b"));
    let (a1, b1) = (a.bytes(), b.bytes());
    let (ia, ib) = (ids(&a1), ids(&b1));
    let all = [&ia.0, &ia.1, &ib.0, &ib.1];
    for (n, i) in all.iter().enumerate() {
        assert_eq!((i[7] >> 4, i[8] >> 6), (4, 2), "a random (version 4) id");
        assert!(all[..n].iter().all(|o| o != i), "an id came twice");
        assert_ne!(i[..], img[512 + 56..512 + 72]);
        assert_ne!(i[..], img[1024 + 16..1024 + 32]);
    }
    for d in [&a1, &b1] {
        assert!(d[FRONT..IMAGE - BACK] == img[FRONT..IMAGE - BACK], "the partition and what is around it is the image's");
        // the partition's type, place and name
        assert_eq!((&d[1024..1040], &d[1056..1152]), (&img[1024..1040], &img[1056..1152]));
        assert!(d[IMAGE - BACK..IMAGE].iter().all(|x| *x == 0), "the image's second table is still there");
        assert!(d[IMAGE..d.len() - BACK].iter().all(|x| *x == 0xAB));
    }
    // written again, the same drive gets other ids
    write::write_verified(&path, &sum, &a, &mut Collect::default()).unwrap();
    assert_ne!(ids(&a.bytes()), ia);
}

/// Until the last write there is no table, so a drive pulled out early is no installer.
#[test]
fn the_table_at_the_start_is_written_last() {
    let t = tempfile::tempdir().unwrap();
    let (path, _, sum) = image_in(t.path());
    let s = Stick::new(t.path().join("a"));
    write::write_verified(&path, &sum, &s, &mut Collect::default()).unwrap();
    let l = s.log.lock().unwrap();
    let writes: Vec<_> = l.done.iter().filter(|d| d.starts_with("write")).collect();
    assert_eq!(*writes[writes.len() - 1], format!("write 0 {FRONT}"));
    assert_eq!(*writes[writes.len() - 2], format!("write {} {BACK}", DRIVE - BACK as u64));
    assert_eq!(l.tables.iter().filter(|t| **t).count(), 1);
    assert_eq!(l.done[..2], ["clear", "write 0 4194304"]);
    assert_eq!(l.done[l.done.len() - 2..], ["finish", "online"]);
}

#[test]
fn a_wrong_byte_anywhere_is_found() {
    let t = tempfile::tempdir().unwrap();
    let (path, _, sum) = image_in(t.path());
    let (i, d) = (IMAGE as u64, DRIVE);
    for at in [0, 520, 575, 1040, FRONT as u64 - 1, FRONT as u64, 600_000, 1 << 20, (4 << 20) - 1, 4 << 20, i - BACK as u64 - 1, i - BACK as u64, i - 1, d - BACK as u64, d - 1] {
        let s = Stick { flips: Some(at), ..Stick::new(t.path().join("a")) };
        let r = write::write_verified(&path, &sum, &s, &mut Collect::default());
        assert_eq!(r.expect_err(&format!("byte {at} is wrong on the drive")).code, "readback", "byte {at}");
    }
}

#[test]
fn a_drive_smaller_than_it_says_is_found() {
    let t = tempfile::tempdir().unwrap();
    let (path, _, sum) = image_in(t.path());
    for wraps in [false, true] {
        let s = Stick { real: 20 << 20, wraps, ..Stick::new(t.path().join("a")) };
        assert_eq!(write::write_verified(&path, &sum, &s, &mut Collect::default()).unwrap_err().code, "readback", "wraps: {wraps}");
    }
}

#[test]
fn a_drive_that_cannot_take_the_table_is_not_touched() {
    let t = tempfile::tempdir().unwrap();
    let (path, img, sum) = image_in(t.path());
    let s = Stick { sector: 4096, ..Stick::new(t.path().join("a")) };
    assert_eq!(write::write_verified(&path, &sum, &s, &mut Collect::default()).unwrap_err().code, "sector");
    let small = Stick { size: IMAGE as u64 + 512, log: s.log.clone(), ..s.clone() };
    let small = Stick { sector: 512, ..small };
    assert_eq!(write::write_verified(&path, &sum, &small, &mut Collect::default()).unwrap_err().code, "image");
    // a table with a wrong checksum
    let mut bad = img;
    bad[1030] ^= 1;
    fs::write(&path, &bad).unwrap();
    let s2 = Stick { sector: 512, ..s.clone() };
    assert_eq!(write::write_verified(&path, &sha(&bad), &s2, &mut Collect::default()).unwrap_err().code, "image");
    assert!(s.untouched() && s.done().is_empty(), "{:?}", s.done());
}

#[test]
fn a_copy_in_a_file_is_the_image() {
    let t = tempfile::tempdir().unwrap();
    let (path, img, sum) = image_in(t.path());
    let to = t.path().join("copy.img");
    flow::write_file(&path, &sum, &to, &mut Collect::default()).unwrap();
    assert!(fs::read(&to).unwrap() == img);
}

/// The image the release is made of, when the tools for it are on this machine.
#[test]
fn the_image_script_makes_a_table_this_program_knows() {
    let has = |c: &str| std::process::Command::new(c).arg("--version").output().is_ok();
    if !has("mformat") || !has("mcopy") || !has("python3") {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let (efi, out) = (t.path().join("a.efi"), t.path().join("stick.img"));
    fs::write(&efi, vec![7; 100_000]).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/m27/gui/image/mkimage.py");
    let ok = std::process::Command::new("python3").arg("-I").arg(script).arg("--efi").arg(&efi).args(["--id", "0123456789abcdef-test", "--out"]).arg(&out).status().unwrap();
    assert!(ok.success());
    let img = fs::read(&out).unwrap();
    let s = Stick { size: 200 << 20, ..Stick::new(t.path().join("a")) };
    fs::File::options().write(true).open(&s.file).unwrap().set_len(s.size).unwrap();
    write::write_verified(&out, &sha(&img), &s, &mut Collect::default()).unwrap();
    let d = s.bytes();
    ids(&d);
    assert!(d[FRONT..img.len() - BACK] == img[FRONT..img.len() - BACK]);
    assert!(table::has_table(&img));
}

fn stick_disk(id: &str) -> Disk {
    Disk { id: id.into(), path: id.into(), model: "Stick".into(), size: 32_000_000_000, bus: "usb".into(), removable: true, serial: "AAA1".into(), attachment: "5".into(), ..Default::default() }
}

fn flow(s: &Stick, picked: &Disk, image: &Path, sum: &str) -> (Result<(), Failure>, Vec<Event>) {
    let list = || Ok(vec![picked.clone()]);
    let dest = |_: &Disk| -> Box<dyn Dest> { Box::new(s.clone()) };
    let env = Env { list: &list, release: &|_| Ok(()), dest: &dest, hold: &flow::hold_nothing };
    let mut sink = Collect::default();
    let confirm = safety::confirm_text(std::slice::from_ref(picked), picked);
    let r = flow::write_disk(&env, &WriteRequest { image, sha256: sum, picked: Picked::of(picked), confirm: &confirm, policy: Policy::default() }, &mut sink);
    let e = sink.0.lock().unwrap().clone();
    (r, e)
}

#[test]
fn only_the_drive_picked_is_brought_online_and_before_it_is_changed() {
    let t = tempfile::tempdir().unwrap();
    let (path, _, sum) = image_in(t.path());
    let s = Stick::new(t.path().join("a"));
    let (r, _) = flow(&s, &stick_disk("sdb"), &path, &sum);
    r.unwrap();
    assert_eq!(s.done()[..3], ["identity", "online", "clear"]);

    // what was opened is another drive than the one picked
    let s = Stick::new(t.path().join("b"));
    let (r, _) = flow(&s, &Disk { serial: "BBB2".into(), ..stick_disk("sdb") }, &path, &sum);
    assert_eq!(r.unwrap_err().code, "disk-changed");
    assert_eq!(s.done(), ["identity"], "another drive's state was changed");
}

#[test]
fn a_drive_that_stays_offline_is_not_written() {
    let t = tempfile::tempdir().unwrap();
    let (path, _, sum) = image_in(t.path());
    let s = Stick { offline: 1, ..Stick::new(t.path().join("a")) };
    let (r, _) = flow(&s, &stick_disk("sdb"), &path, &sum);
    let f = r.unwrap_err();
    assert_eq!(f.code, "offline");
    assert!(f.hint.contains("Nothing was written") && f.hint.contains("Online"));
    assert!(s.untouched());
    assert_eq!(s.done(), ["identity", "online"]);
}

/// The drive is good and starts a PC; Windows not showing it is worth a word, not a failure.
#[test]
fn a_drive_that_goes_offline_after_the_write_is_done_with_a_warning() {
    let t = tempfile::tempdir().unwrap();
    let (path, _, sum) = image_in(t.path());
    let s = Stick { offline: 1, ..Stick::new(t.path().join("a")) };
    let mut sink = Collect::default();
    write::write_verified(&path, &sum, &s, &mut sink).unwrap();
    let e = sink.0.lock().unwrap().clone();
    assert!(e.iter().any(|e| matches!(e, Event::Warn(t) if t.contains("Disk Management") && t.contains("Online"))), "{e:?}");
}

/// Windows, as far as these attributes go.
struct Windows {
    has: Cell<Option<u64>>,
    /// attributes it does not let go of
    sticks: u64,
    asked: Cell<Option<u64>>,
}

impl DiskAttributes for Windows {
    fn get(&self) -> io::Result<u64> {
        self.has.get().ok_or_else(|| io::ErrorKind::Unsupported.into())
    }
    fn unset(&self, mask: u64) -> io::Result<()> {
        self.asked.set(Some(mask));
        self.has.set(self.has.get().map(|h| h & !mask | self.sticks));
        Ok(())
    }
}

#[test]
fn offline_and_read_only_are_undone_and_nothing_else() {
    let w = |has, sticks| Windows { has: Cell::new(has), sticks, asked: Cell::new(None) };
    let cases = [(Some(0), vec![], None), (Some(1), vec!["offline"], Some(1)), (Some(2), vec!["read-only"], Some(2)), (Some(3), vec!["offline", "read-only"], Some(3)), (Some(0xF0), vec![], None), (Some(0xF1), vec!["offline"], Some(1)), (None, vec![], None)];
    for (has, was, asked) in cases {
        let d = w(has, 0);
        assert_eq!(bring_online(&d).unwrap(), was, "{has:?}");
        assert_eq!(d.asked.get(), asked, "{has:?}");
    }
    assert!(bring_online(&w(Some(1), 1)).unwrap_err().to_string().contains("offline"));
    assert!(bring_online(&w(Some(3), 2)).unwrap_err().to_string().ends_with("still read-only"));
}
