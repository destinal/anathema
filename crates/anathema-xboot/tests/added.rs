//! Which collection a start uses when somebody added drivers. The boot partition is a map in memory.
use anathema_xboot::added::*;
use anathema_xboot::trustlist::sha256;
use anathema_xboot::update::Esp;
use std::collections::BTreeMap;

#[derive(Default, Clone)]
struct Part {
    files: BTreeMap<String, Vec<u8>>,
    read_only: bool,
}

impl Esp for Part {
    fn read(&mut self, p: &str) -> Option<Vec<u8>> {
        self.files.get(p).cloned()
    }
    fn exists(&mut self, p: &str) -> Option<bool> {
        Some(self.files.contains_key(p))
    }
    fn write(&mut self, p: &str, d: &[u8]) -> bool {
        // firmware that says it wrote and didn't
        if !self.read_only {
            self.files.insert(p.into(), d.into());
        }
        true
    }
    fn remove(&mut self, p: &str) -> bool {
        self.files.remove(p).is_some()
    }
    fn rename(&mut self, _: &str, _: &str) -> bool {
        false
    }
}

const XKC: &[u8] = b"the installed collection";

fn put(p: &mut Part, at: &str, place: usize, data: &[u8]) -> Record {
    let r = Record { base: hex(&sha256(XKC)), file: PLACES[place].into(), sha256: hex(&sha256(data)), names: "AnathemaRE".into(), tries: 0 };
    p.files.insert(PLACES[place].into(), data.into());
    p.files.insert(at.into(), r.text().into());
    r
}

fn start(p: &mut Part, xkc: &[u8]) -> (Option<(Kind, Vec<u8>)>, String) {
    let mut log = String::new();
    p.files.insert("anathema/xkc.bin".into(), xkc.into());
    let a = choose(p, |d| !d.starts_with(b"no list"), &mut log);
    (a.map(|a| (a.kind, a.data)), log)
}

#[test]
fn nothing_added_is_the_usual_start() {
    assert_eq!(start(&mut Part::default(), XKC), (None, String::new()));
}

#[test]
fn a_trial_is_one_start_and_the_kept_ones_come_back() {
    let mut p = Part::default();
    put(&mut p, KEPT, 0, b"kept");
    put(&mut p, TRIAL, 1, b"trial");
    let (a, log) = start(&mut p, XKC);
    assert_eq!(a, Some((Kind::Trial, b"trial".to_vec())));
    assert!(log.contains("TRIAL START with AnathemaRE"));
    // whatever happened in it: a hang and a power cut write nothing
    assert_eq!(start(&mut p, XKC).0, Some((Kind::Kept, b"kept".to_vec())));
    assert_eq!(Record::parse(&p.files[TRIAL]).unwrap().tries, 1, "the driver manager can see that it was tried");
}

#[test]
fn two_starts_that_fail_leave_kept_drivers_out() {
    let mut p = Part::default();
    let r = put(&mut p, KEPT, 0, b"kept");
    assert!(start(&mut p, XKC).0.is_some());
    assert!(start(&mut p, XKC).0.is_some());
    for _ in 0..3 {
        let (a, log) = start(&mut p, XKC);
        assert_eq!(a, None);
        assert!(log.contains("left out"), "{log}");
    }
    // macOS got up after the first bad one: the count starts again
    p.files.insert(KEPT.into(), r.text().into());
    for _ in 0..5 {
        assert!(start(&mut p, XKC).0.is_some());
        p.files.insert(KEPT.into(), r.text().into());
    }
}

#[test]
fn an_update_or_damage_means_the_usual_start_and_costs_no_try() {
    let mut p = Part::default();
    let r = put(&mut p, KEPT, 0, b"kept");
    assert!(start(&mut p, b"the update's collection").1.contains("another version"));
    let whole = p.clone();
    p.files.insert(PLACES[0].into(), b"kepT".to_vec());
    assert!(start(&mut p, XKC).1.contains("missing or damaged"));
    p.files.remove(PLACES[0]);
    assert_eq!(start(&mut p, XKC).0, None);
    assert_eq!(p.files[KEPT], r.text().as_bytes());
    // a collection without its list of system programs would stop at the login window
    let mut p = whole.clone();
    put(&mut p, KEPT, 0, b"no list");
    assert_eq!(start(&mut p, XKC).0, None);
    // a record that isn't whole, or names another file
    for bad in [r.text().replace("end\n", ""), r.text().replace("xkc-a.bin", "xkc.bin.prev"), r.text().replace("tries=0", "tries=x"), String::new(), "x".repeat(600)] {
        let mut p = whole.clone();
        p.files.insert(KEPT.into(), bad.clone().into());
        assert_eq!(start(&mut p, XKC).0, None, "{bad:?}");
    }
}

#[test]
fn a_start_that_cant_be_counted_is_the_usual_one() {
    let mut p = Part { read_only: true, ..Default::default() };
    put(&mut p, KEPT, 0, b"kept");
    put(&mut p, TRIAL, 1, b"trial");
    let (a, log) = start(&mut p, XKC);
    assert_eq!(a, None);
    assert_eq!(log.matches("can't be counted").count(), 2, "{log}");
}

#[test]
fn a_record_is_one_sector() {
    assert_eq!(off().len(), RECORD_LEN);
    let mut p = Part::default();
    put(&mut p, KEPT, 0, b"kept");
    p.files.insert(KEPT.into(), off().into());
    assert_eq!(start(&mut p, XKC), (None, String::new()), "switched off: nothing is used and nothing is said");
    let r = Record { base: "a".repeat(64), file: PLACES[1].into(), sha256: "b".repeat(64), names: "Ünï\n=".repeat(100), tries: 0 };
    let t = r.text();
    assert_eq!(t.len(), RECORD_LEN);
    assert_eq!(Record::parse(t.as_bytes()).unwrap().names, "n=".repeat(80));
}

#[test]
fn the_boot_argument_says_which_collection_runs() {
    let mut p = Part::default();
    let r = put(&mut p, TRIAL, 1, b"trial");
    p.files.insert("anathema/xkc.bin".into(), XKC.into());
    let a = choose(&mut p, |_| true, &mut String::new()).unwrap();
    let args = with_arg("-v anxadded=kept:0000 serial=3", Some(&a));
    assert_eq!(args, format!("-v serial=3 anxadded=trial:{}", &r.sha256[..16]));
    assert_eq!(started_with(&args), Some((Kind::Trial, &r.sha256[..16])));
    assert_eq!(started_with(&with_arg(&args, None)), None);
    let full = "x".repeat(1010);
    assert_eq!(with_arg(&full, Some(&a)), full);
}
