//! Data that apps kept outside their containers (0.1.2) on its way into them and back, with the power cut before every change:
//! nothing the person made may be gone, nothing may be written over, and a second go ends where one without a cut does.
#![cfg(unix)]
use anathema_update::boxes::{read_app, App, Mover};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

const NOTE: &str = "Library/Stickies/A.rtfd/TXT.rtf";
const NOTE_IN: &str = "Library/Containers/com.apple.Stickies/Data/Library/Stickies/A.rtfd/TXT.rtf";
const TABS: &str = "Library/Safari/SafariTabs.db";
const TABS_IN: &str = "Library/Containers/com.apple.Safari/Data/Library/Safari/SafariTabs.db";
const PRESETS: &str = "Library/Application Support/Tool/presets";
const PRESETS_IN: &str = "Library/Containers/org.example.Tool/Data/Library/Application Support/Tool/presets";
const WEB: &str = "Library/WebKit/com.apple.Safari/WebsiteData/one";
const WEB_IN: &str = "Library/Containers/com.apple.Safari/Data/Library/WebKit/WebsiteData/one";
const KEPT: &str = "Library/Anathema/Kept/0.1.3";

struct Home {
    dir: tempfile::TempDir,
    done: RefCell<BTreeSet<String>>,
    said: RefCell<Vec<String>>,
}

fn apps() -> Vec<App> {
    let app = |id: &str, names: &[&str]| App { id: id.into(), exe: format!("/Applications/{id}").into(), names: names.iter().map(|n| n.to_string()).collect(), list: vec![] };
    vec![app("com.apple.Safari", &["Safari"]), app("com.apple.Stickies", &["Stickies"]), app("org.example.Tool", &["Tool", "org.example.Tool"])]
}

impl Home {
    /// a home as 0.1.2 leaves it: a service of its own has made a second, empty list of tabs in Safari's box
    fn new() -> Self {
        let h = Home { dir: tempfile::tempdir().unwrap(), done: Default::default(), said: Default::default() };
        for (p, t) in [(NOTE, "my note"), (TABS, "tabs"), (&*format!("{TABS}-wal"), "newest tabs"), (PRESETS, "presets"), (WEB, "signed in"), (TABS_IN, "empty")] {
            h.write(p, t);
        }
        fs::set_permissions(h.at(NOTE), fs::Permissions::from_mode(0o640)).unwrap();
        File::open(h.at(NOTE)).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)).unwrap();
        h
    }
    fn at(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
    fn write(&self, p: &str, t: &str) {
        fs::create_dir_all(self.at(p).parent().unwrap()).unwrap();
        fs::write(self.at(p), t).unwrap();
    }
    fn read(&self, p: &str) -> String {
        fs::read_to_string(self.at(p)).unwrap_or_else(|_| "-".into())
    }
    fn run<T>(&self, cut: Option<usize>, running: &str, f: impl FnOnce(&Mover) -> T) -> (Option<T>, usize) {
        let n = Cell::new(0);
        let step = || {
            if Some(n.get()) == cut {
                std::panic::resume_unwind(Box::new("cut"));
            }
            n.set(n.get() + 1);
        };
        let runs = |p: &Path| !running.is_empty() && p.ends_with(running);
        let m = Mover { home: File::open(self.dir.path()).unwrap(), version: "0.1.3".into(), before_write: &step, running: &runs, say: &|w| self.said.borrow_mut().push(w) };
        (catch_unwind(AssertUnwindSafe(|| f(&m))).ok(), n.get())
    }
    fn into_boxes(&self, cut: Option<usize>, first: bool, running: &str) -> (Option<bool>, usize) {
        let mut done = self.done.borrow().clone();
        self.run(cut, running, |m| {
            m.move_in(&apps(), first, &mut done, &|d| {
                *self.done.borrow_mut() = d.clone();
                Ok(())
            })
            .unwrap()
        })
    }
    fn back(&self, cut: Option<usize>) -> (Option<bool>, usize) {
        self.run(cut, "", |m| m.move_out(&apps()).unwrap())
    }
    fn outside(&self) -> [String; 5] {
        [NOTE, TABS, &format!("{TABS}-wal"), PRESETS, WEB].map(|p| self.read(p))
    }
    fn inside(&self) -> [String; 5] {
        [NOTE_IN, TABS_IN, &format!("{TABS_IN}-wal"), PRESETS_IN, WEB_IN].map(|p| self.read(p))
    }
    /// every file, for "nothing of ours is left lying about" and "it is still somewhere"
    fn all(&self) -> Vec<(String, String)> {
        fn go(d: &Path, r: &Path, out: &mut Vec<(String, String)>) {
            for e in fs::read_dir(d).unwrap().flatten() {
                let t = e.file_type().unwrap();
                if t.is_dir() {
                    go(&e.path(), r, out);
                } else if t.is_file() {
                    out.push((e.path().strip_prefix(r).unwrap().to_str().unwrap().into(), fs::read_to_string(e.path()).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        go(self.dir.path(), self.dir.path(), &mut out);
        out
    }
    fn has(&self, what: &str) -> bool {
        self.all().iter().any(|x| x.1 == what)
    }
    fn tidy(&self, at: &str) {
        assert!(!self.all().iter().any(|(p, _)| p.contains("anathema-part") || p.contains("back-")), "{at}: {:?}", self.all());
    }
}

const FIVE: [&str; 5] = ["my note", "tabs", "newest tabs", "presets", "signed in"];

#[test]
fn every_app_finds_its_data_and_the_original_stays() {
    let h = Home::new();
    assert_eq!(h.into_boxes(None, true, "").0, Some(true));
    assert_eq!(h.inside(), FIVE);
    assert_eq!(h.outside(), FIVE);
    let (a, b) = (fs::metadata(h.at(NOTE)).unwrap(), fs::metadata(h.at(NOTE_IN)).unwrap());
    assert_eq!((a.mode(), a.mtime(), a.uid(), a.gid()), (b.mode(), b.mtime(), b.uid(), b.gid()));
    assert_eq!(fs::metadata(h.at("Library/Containers/com.apple.Stickies")).unwrap().mode() & 0o777, 0o700);
    // what 0.1.2's own service had put there is not lost either
    assert_eq!(h.read(&format!("{KEPT}/{TABS_IN}")), "empty");
    h.tidy("in");
}

#[test]
fn a_cut_at_every_change_of_the_copy() {
    let all = Home::new().into_boxes(None, true, "").1;
    assert!(all > 12, "{all}");
    for n in 0..all {
        let h = Home::new();
        assert!(h.into_boxes(Some(n), true, "").0.is_none());
        assert_eq!(h.outside(), FIVE, "cut {n}");
        assert_eq!(h.into_boxes(None, true, "").0, Some(true));
        assert_eq!((h.inside(), h.outside()), (FIVE.map(String::from), FIVE.map(String::from)), "cut {n}");
        assert!(h.has("empty"), "cut {n}");
        h.tidy(&format!("cut {n}"));
    }
}

/// A home restored to a Mac that has containers, where the app was used already: its data stays, and the log says where the older is.
#[test]
fn data_an_app_has_in_its_box_is_never_touched() {
    let h = Home::new();
    h.write(NOTE_IN, "newer note");
    assert_eq!(h.into_boxes(None, false, "").0, Some(true));
    assert_eq!(h.read(NOTE_IN), "newer note");
    assert_eq!(h.read(TABS_IN), "empty");
    assert_eq!(h.read(&format!("{TABS_IN}-wal")), "-", "a database never gets another one's helper");
    assert_eq!(h.read(PRESETS_IN), "presets", "what has no data yet gets it");
    assert!(h.said.borrow().iter().any(|s| s.contains("com.apple.Stickies has data of its own already") && s.contains("~/Library/Stickies")));
    // said once
    h.said.borrow_mut().clear();
    h.into_boxes(None, false, "");
    assert!(h.said.borrow().is_empty());
}

#[test]
fn what_the_person_deletes_later_does_not_come_back() {
    let h = Home::new();
    h.into_boxes(None, true, "");
    fs::remove_dir_all(h.at("Library/Containers/com.apple.Stickies/Data/Library/Stickies")).unwrap();
    h.into_boxes(None, false, "");
    assert_eq!(h.read(NOTE_IN), "-");
}

#[test]
fn an_open_app_waits_for_the_next_start() {
    let h = Home::new();
    assert_eq!(h.into_boxes(None, true, "org.example.Tool").0, Some(false));
    assert_eq!((h.read(PRESETS_IN), h.read(NOTE_IN)), ("-".into(), "my note".into()));
    assert_eq!(h.into_boxes(None, false, "").0, Some(true));
    assert_eq!(h.read(PRESETS_IN), "presets");
}

/// `h` was used with containers after the copy.
fn used() -> Home {
    let h = Home::new();
    h.into_boxes(None, true, "");
    h.write(NOTE_IN, "my note, longer");
    h.write(TABS_IN, "new tabs");
    fs::remove_file(h.at(&format!("{TABS_IN}-wal"))).unwrap();
    h.write("Library/Containers/org.example.Tool/Data/Library/Application Support/Other/since", "since the update");
    h
}

fn check_back(h: &Home, at: &str) {
    assert_eq!(h.outside(), ["my note, longer", "new tabs", "-", "presets", "signed in"], "{at}");
    assert_eq!(h.read("Library/Application Support/Other/since"), "since the update", "{at}");
    // the state from before the update, and nothing in the boxes that would stand in the way of the next update
    for (p, t) in [(NOTE, "my note"), (TABS, "tabs"), (&*format!("{TABS}-wal"), "newest tabs")] {
        assert_eq!(h.read(&format!("{KEPT}/{p}")), t, "{at}");
    }
    assert_eq!(h.inside(), ["-"; 5], "{at}");
    h.tidy(at);
}

#[test]
fn the_way_back_brings_what_was_saved_since() {
    let h = used();
    assert_eq!(h.back(None).0, Some(true));
    check_back(&h, "back");
    // and the next update takes it along again
    h.done.borrow_mut().clear();
    assert_eq!(h.into_boxes(None, true, "").0, Some(true));
    assert_eq!(h.inside(), ["my note, longer", "new tabs", "-", "presets", "signed in"]);
}

#[test]
fn a_cut_at_every_change_of_the_way_back() {
    let all = used().back(None).1;
    assert!(all > 12, "{all}");
    for n in 0..all {
        let h = used();
        assert!(h.back(Some(n)).0.is_none());
        for t in ["my note", "my note, longer", "tabs", "newest tabs", "new tabs", "presets", "signed in", "since the update"] {
            assert!(h.has(t), "cut {n}: {t:?} is gone");
        }
        assert_eq!(h.back(None).0, Some(true));
        check_back(&h, &format!("cut {n}"));
    }
}

#[test]
fn an_unused_copy_leaves_nothing_behind() {
    let h = Home::new();
    h.into_boxes(None, true, "");
    h.back(None);
    assert_eq!((h.outside(), h.inside()), (FIVE.map(String::from), ["-"; 5].map(String::from)));
    assert!(!h.at(&format!("{KEPT}/Library/Stickies")).exists());
}

/// The person owns the folders the helper works in: a link must not lead it elsewhere.
#[test]
fn links_are_not_followed() {
    let h = Home::new();
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("secret"), "theirs").unwrap();
    fs::remove_dir_all(h.at("Library/Stickies")).unwrap();
    symlink(other.path(), h.at("Library/Stickies")).unwrap();
    fs::create_dir_all(h.at("Library/Containers/org.example.Tool")).unwrap();
    symlink(other.path(), h.at("Library/Containers/org.example.Tool/Data")).unwrap();
    h.into_boxes(None, true, "");
    h.back(None);
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 1);
    assert_eq!(h.read(PRESETS), "presets");
    assert!(!h.at("Library/Containers/com.apple.Stickies").exists());
}

/// A program for x86_64 with nothing but a signature: an identifier and these entitlements, `der`: in today's form too.
fn program(rights: &str, der: bool) -> Vec<u8> {
    let be = |n: usize| (n as u32).to_be_bytes().to_vec();
    let le = |n: usize| (n as u32).to_le_bytes().to_vec();
    let id = b"org.example.Tool\0";
    let cd = [be(0xfade_0c02), be(44 + id.len()), be(0x20001), be(0), be(44 + id.len()), be(44), be(0), be(0), be(0), vec![32, 2, 0, 12], be(0), id.to_vec()].concat();
    let ent = [be(0xfade_7171), be(8 + rights.len()), rights.as_bytes().to_vec()].concat();
    let (old, new) = (36, [be(0xfade_7172), be(12), be(0)].concat());
    let slot = if der { 7 } else { 9 };
    let sig = [be(0xfade_0cc0), be(old + cd.len() + ent.len() + new.len()), be(3), be(0), be(old), be(5), be(old + cd.len()), be(slot), be(old + cd.len() + ent.len()), cd, ent, new].concat();
    [le(0xfeed_facf), le(0x0100_0007), le(3), le(2), le(1), le(16), le(0), le(0), le(0x1d), le(16), le(48), le(sig.len()), sig].concat()
}

#[test]
fn an_app_is_read_with_its_own_list() {
    let d = tempfile::tempdir().unwrap();
    let make = |name: &str, id: &str, rights: &str, list: &str| {
        let a = d.path().join(name);
        fs::create_dir_all(a.join("Contents/MacOS")).unwrap();
        fs::create_dir_all(a.join("Contents/Resources")).unwrap();
        let info = [("CFBundleIdentifier", id), ("CFBundleExecutable", "tool"), ("CFBundleName", "Tool")];
        plist::Value::Dictionary(info.into_iter().map(|(k, v)| (k.to_string(), plist::Value::from(v))).collect()).to_file_xml(a.join("Contents/Info.plist")).unwrap();
        fs::write(a.join("Contents/MacOS/tool"), program(rights, name != "Old.app")).unwrap();
        fs::write(a.join("Contents/Resources/container-migration.plist"), list).unwrap();
        a
    };
    let dict = |s: &str| format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>{s}</dict></plist>");
    let boxed = dict("<key>com.apple.security.app-sandbox</key><true/>");
    let list = dict("<key>Move</key><array><string>${ApplicationSupport}/Tool</string><array><string>${Library}/A</string><string>${Library}/B</string></array><string>${Library}/../../x</string><string>${Other}/y</string></array>");
    let a = read_app(&make("T.app", "org.example.Tool", &boxed, &list)).unwrap();
    assert_eq!(a.id, "org.example.Tool");
    assert_eq!(a.names, ["Tool", "org.example.Tool", "tool"].map(String::from).into());
    let two = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(a.list, [two("Library/Application Support/Tool", "Library/Application Support/Tool"), two("Library/A", "Library/B")]);
    assert_eq!(read_app(&make("U.app", "org.example.Tool", &dict(""), &list)), None);
    // signed long ago, with its rights in the old form alone: macOS gives it no box
    assert_eq!(read_app(&make("Old.app", "org.example.Tool", &boxed, &list)), None);
    // an id is used as the name of a folder
    assert_eq!(read_app(&make("V.app", "../../x", &boxed, &list)), None);
}

/// A person's settings: copied in where the box has none, and on the way back the newer ones count, because some of Apple's
/// apps go on writing them outside.
#[test]
fn settings_come_along_and_the_newer_ones_come_back() {
    let (out, inside) = ("Library/Preferences/com.apple.Stickies.plist", "Library/Containers/com.apple.Stickies/Data/Library/Preferences/com.apple.Stickies.plist");
    let at = |h: &Home, p: &str, s: u64| File::options().write(true).open(h.at(p)).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(s)).unwrap();
    for (writes, back) in [(inside, "changed"), (out, "changed"), ("", "mine")] {
        let h = Home::new();
        h.write(out, "mine");
        at(&h, out, 1_700_000_000);
        h.into_boxes(None, true, "");
        assert_eq!((h.read(out), h.read(inside)), ("mine".into(), "mine".into()));
        if !writes.is_empty() {
            h.write(writes, "changed");
        }
        assert_eq!(h.back(None).0, Some(true));
        assert_eq!((h.read(out).as_str(), h.read(inside).as_str()), (back, "-"), "{writes}");
        h.tidy(writes);
    }
    let h = Home::new();
    h.write(out, "older");
    h.write(inside, "its own");
    h.into_boxes(None, false, "");
    assert_eq!(h.read(inside), "its own");
}

/// Where macOS asks before a program reads Documents, the helper can't be asked about and is refused: on every start it found
/// nothing out about the books there, and tried again. Going through the folder is allowed, as it is here.
#[test]
fn documents_are_gone_through_not_read() {
    // SAFETY: no arguments, no failure
    if unsafe { libc::geteuid() } == 0 {
        return; // root may read everything here
    }
    const BOOKS: &str = "Documents/BKLibrary/list.sqlite";
    const BOOKS_IN: &str = "Library/Containers/com.apple.iBooksX/Data/Documents/BKLibrary/list.sqlite";
    for books in [false, true] {
        let h = Home::new();
        h.write("Documents/letter.txt", "dear");
        if books {
            h.write(BOOKS, "my books");
        }
        fs::set_permissions(h.at("Documents"), fs::Permissions::from_mode(0o300)).unwrap();
        assert!(File::open(h.at("Documents")).is_err());
        let whole = h.into_boxes(None, true, "").0;
        fs::set_permissions(h.at("Documents"), fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(whole, Some(true), "{:?}", h.said.borrow());
        assert_eq!(h.read(BOOKS_IN), if books { "my books" } else { "-" });
    }
}
