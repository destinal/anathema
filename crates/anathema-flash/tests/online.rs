//! Drives that Windows keeps offline or read-only: only the one picked is brought back, and a write says so when it stays
//! that way. A file stands in for the drive.

use anathema_flash::disks::Disk;
use anathema_flash::event::{Collect, Event, Failure};
use anathema_flash::flow::{self, Env, WriteRequest};
use anathema_flash::identity::Identity;
use anathema_flash::platform::{self, bring_online, DiskAttributes};
use anathema_flash::safety::{self, Picked, Policy};
use anathema_flash::write::{Dest, Target};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const SIZE: usize = 8 << 20;

#[derive(Clone)]
struct Stick {
    file: PathBuf,
    /// what `online` says, in order; an empty list means that it is online
    says: Arc<Mutex<Vec<io::Result<Vec<&'static str>>>>>,
    done: Arc<Mutex<Vec<&'static str>>>,
}

impl Stick {
    fn new(dir: &std::path::Path, says: Vec<io::Result<Vec<&'static str>>>) -> Stick {
        let file = dir.join("stick");
        std::fs::write(&file, vec![0xAB; SIZE]).unwrap();
        Stick { file, says: Arc::new(Mutex::new(says)), done: Arc::default() }
    }
    fn did(&self, what: &'static str) {
        let mut d = self.done.lock().unwrap();
        if d.last() != Some(&what) {
            d.push(what);
        }
    }
    fn untouched(&self) -> bool {
        std::fs::read(&self.file).unwrap().iter().all(|b| *b == 0xAB)
    }
}

struct Open(Stick, std::fs::File);

impl Dest for Stick {
    fn is_device(&self) -> bool {
        true
    }
    fn name(&self) -> String {
        "Stick".into()
    }
    fn open(&self, _: u64) -> io::Result<Box<dyn Target>> {
        Ok(Box::new(Open(self.clone(), std::fs::OpenOptions::new().read(true).write(true).open(&self.file)?)))
    }
}

impl Read for Open {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.1.read(b)
    }
}

impl Seek for Open {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.1.seek(to)
    }
}

impl Write for Open {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.did("write");
        self.1.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Target for Open {
    fn identity(&self) -> Result<Identity, String> {
        self.0.did("identity");
        Ok(disk().identity())
    }
    fn geometry(&self) -> io::Result<(u64, u64)> {
        platform::geometry(&self.1)
    }
    fn online(&mut self) -> io::Result<Vec<&'static str>> {
        self.0.did("online");
        let mut s = self.0.says.lock().unwrap();
        if s.is_empty() { Ok(vec![]) } else { s.remove(0) }
    }
    fn clear(&mut self) -> io::Result<()> {
        self.0.did("clear");
        Ok(())
    }
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn to_start(&mut self) -> io::Result<()> {
        self.1.rewind()
    }
    fn finish(&mut self) {
        self.0.did("finish");
    }
}

fn disk() -> Disk {
    Disk { id: "sdb".into(), path: "sdb".into(), model: "Stick".into(), size: 32_000_000_000, bus: "usb".into(), removable: true, sector: 512, serial: "AAA1".into(), attachment: "5".into(), ..Default::default() }
}

/// Writes an image to `s`, which the listing calls `picked`.
fn run(s: &Stick, picked: &Disk) -> (Result<(), Failure>, Vec<Event>) {
    let image = s.file.with_extension("img");
    let data = vec![0x11; 300_000];
    std::fs::write(&image, &data).unwrap();
    let sum: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    let list = || Ok(vec![picked.clone()]);
    let dest = |_: &Disk| -> Box<dyn Dest> { Box::new(s.clone()) };
    let env = Env { list: &list, release: &|_| Ok(()), dest: &dest, hold: &flow::hold_nothing };
    let mut sink = Collect::default();
    let confirm = safety::confirm_text(std::slice::from_ref(picked), picked);
    let r = flow::write_disk(&env, &WriteRequest { image: &image, sha256: &sum, picked: Picked::of(picked), confirm: &confirm, policy: Policy::default() }, &mut sink);
    let e = sink.0.lock().unwrap().clone();
    (r, e)
}

#[test]
fn only_the_drive_picked_is_brought_online_and_before_it_is_changed() {
    let t = tempfile::tempdir().unwrap();
    let s = Stick::new(t.path(), vec![Ok(vec!["offline"])]);
    let (r, e) = run(&s, &disk());
    r.unwrap();
    assert_eq!(*s.done.lock().unwrap(), ["identity", "online", "clear", "write", "finish", "online"]);
    assert!(e.iter().any(|e| matches!(e, Event::Log(t) if t == "Windows had the drive offline; it is online now")), "{e:?}");

    // what was opened is not the drive that was picked
    let s = Stick::new(t.path(), vec![Ok(vec!["offline"])]);
    let (r, _) = run(&s, &Disk { serial: "BBB2".into(), ..disk() });
    assert_eq!(r.unwrap_err().code, "disk-changed");
    assert_eq!(*s.done.lock().unwrap(), ["identity"], "another drive's state was changed");
}

#[test]
fn a_drive_that_stays_offline_is_not_written() {
    let t = tempfile::tempdir().unwrap();
    let s = Stick::new(t.path(), vec![Err(io::Error::other("it is still offline"))]);
    let f = run(&s, &disk()).0.unwrap_err();
    assert_eq!(f.code, "offline");
    assert!(f.hint.contains("Nothing was written") && f.hint.contains("Online"));
    assert!(s.untouched());
    assert_eq!(*s.done.lock().unwrap(), ["identity", "online"]);
}

/// The drive is good and starts a PC; that this Windows does not show it is worth a word, not a failure.
#[test]
fn a_drive_that_goes_offline_after_the_write_is_done_with_a_warning() {
    let t = tempfile::tempdir().unwrap();
    let s = Stick::new(t.path(), vec![Ok(vec![]), Err(io::Error::other("it is still offline"))]);
    let (r, e) = run(&s, &disk());
    r.unwrap();
    assert!(e.iter().any(|e| matches!(e, Event::Warn(t) if t.contains("Disk Management") && t.contains("Online"))), "{e:?}");
    assert_eq!(e.last(), Some(&Event::Done));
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
