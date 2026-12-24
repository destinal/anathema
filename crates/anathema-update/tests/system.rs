//! The exchange of system files, with the power cut before every single change and with any part of the exchanges lost:
//! the next start must end on one whole version, the person's login keychain must be one that version can open, and
//! nothing the person saved may be gone.
#![cfg(unix)]
use anathema_update::settings::Setting;
use anathema_update::state::Paths;
use serde_json::json;
use anathema_update::system::{AppSide, BootFiles, Part, Parts, Settled, Stage, System, NO_BOXES};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

const N: usize = 12;
/// settings the update brings: into a file others write in, one of them instead of what the version before had, and into two new files
const PREFS: [&str; 3] = ["Library/Preferences/com.example.plist", "private/var/root/Library/Preferences/com.example.das.plist", "Library/Preferences/FeatureFlags/Domain/Example.plist"];
const KC: &str = "Users/ada/Library/Keychains/login.keychain-db";

const PARTS: &str = "Library/Anathema/Drivers/parts/parts.tgz";

fn sha(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

struct Mac {
    dir: tempfile::TempDir,
    parts: Parts,
}

fn settings() -> Vec<Setting> {
    let s = |i: usize, key: &str, old: serde_json::Value, new, mode| Setting { file: format!("/{}", PREFS[i]), key: key.into(), old: serde_json::from_value(old).unwrap(), new, mode };
    vec![
        s(0, "check", json!([true, "yes"]), Some(json!(false)), 0o644),
        s(0, "more", json!([null]), Some(json!(7)), 0o644),
        s(0, "gone", json!([[1, "a"]]), None, 0o644),
        s(1, "plugged", json!([null]), Some(json!(0.0)), 0o600),
        s(2, "One", json!([null]), Some(json!({"Enabled": false})), 0o644),
        s(2, "Two", json!([null]), Some(json!({"Enabled": false})), 0o644),
    ]
}
fn before_prefs() -> plist::Value {
    let list = plist::Value::Array(vec![1.into(), "a".into()]);
    plist::Value::Dictionary([("check", true.into()), ("gone", list), ("mine", plist::Date::from(std::time::SystemTime::UNIX_EPOCH).into())].into_iter().map(|(k, v): (_, plist::Value)| (k.to_string(), v)).collect())
}

impl Mac {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        // macOS's temp folder is behind a link
        let r = dir.path().canonicalize().unwrap();
        for d in ["private/var/root/Library/Preferences", "Library/Preferences/FeatureFlags/Domain", "usr/bin", "usr/libexec", "Library/Anathema", "Users/ada/Library/Keychains", "Users/Shared"] {
            fs::create_dir_all(r.join(d)).unwrap();
        }
        let v = "0.1.3";
        let laid = Paths::new(&r).whole_system().join(v).join("files");
        fs::create_dir_all(laid.join("usr/bin")).unwrap();
        fs::create_dir_all(laid.join("usr/libexec")).unwrap();
        fs::create_dir_all(laid.join(PARTS).parent().unwrap()).unwrap();
        fs::write(laid.join(PARTS), "parts").unwrap();
        let mut files = Vec::new();
        for i in 0..N {
            let (o, n) = (format!("old {i}"), format!("new {i}"));
            fs::write(r.join(format!("usr/bin/p{i}")), &o).unwrap();
            fs::set_permissions(r.join(format!("usr/bin/p{i}")), fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(laid.join(format!("usr/bin/p{i}")), &n).unwrap();
            files.push(Part { path: format!("/usr/bin/p{i}"), old: vec![sha(b"older"), sha(o.as_bytes())], new: Some(sha(n.as_bytes())), mode: 0, own: false });
        }
        fs::write(laid.join("usr/libexec/added"), "new").unwrap();
        fs::write(r.join("usr/libexec/gone"), "old").unwrap();
        files.push(Part { path: "/usr/libexec/added".into(), old: vec![], new: Some(sha(b"new")), mode: 0o755, own: false });
        files.push(Part { path: format!("/{PARTS}"), old: vec![], new: Some(sha(b"parts")), mode: 0o644, own: false });
        files.push(Part { path: "/usr/libexec/gone".into(), old: vec![sha(b"old")], new: None, mode: 0, own: false });
        fs::write(r.join(KC), "kc old").unwrap();
        before_prefs().to_file_xml(r.join(PREFS[0])).unwrap();
        fs::set_permissions(r.join(PREFS[0]), fs::Permissions::from_mode(0o640)).unwrap();
        Mac { dir, parts: Parts { format: 1, version: v.into(), files, layer: None, boot: Default::default(), settings: settings() } }
    }
    fn pref(&self, i: usize) -> Option<plist::Dictionary> {
        fs::read(self.root().join(PREFS[i])).ok().map(|b| plist::from_bytes(&b).unwrap())
    }
    /// a file of settings as macOS or the person writes it
    fn write_pref(&self, i: usize, keys: &[(&str, plist::Value)]) {
        plist::Value::Dictionary(keys.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()).to_file_binary(self.root().join(PREFS[i])).unwrap();
    }
    fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }
    /// Runs f; `cut`: the power goes before that change. Whether it ran to its end, and how many changes it made.
    fn run<T>(&self, session: &str, cut: Option<usize>, f: impl FnOnce(&System) -> T) -> (Option<T>, usize) {
        let n = Cell::new(0);
        let step = || {
            if Some(n.get()) == cut {
                std::panic::resume_unwind(Box::new("cut"));
            }
            n.set(n.get() + 1);
        };
        let uid = fs::metadata(self.root()).unwrap().uid();
        let s = System { paths: Paths::new(self.root()), session: session.into(), first_uid: uid, before_write: &step, forget_items: &|u, k| {
            assert_eq!(u, uid);
            fs::write(k, fs::read_to_string(k).unwrap().replace("old", "old, less")).unwrap();
        }, login_list: &|| fs::write(self.root().join("login-list"), "").unwrap(), apps: AppSide { boxed: &|| self.version_now() == "new", ..NO_BOXES } };
        (catch_unwind(AssertUnwindSafe(|| f(&s))).ok(), n.get())
    }
    fn ready(&self) {
        self.run("a", None, |s| s.ready(&self.parts)).0.unwrap().unwrap();
    }
    fn stage(&self) -> Stage {
        self.run("x", None, |s| s.stage()).0.unwrap().unwrap().unwrap().1
    }
    /// "old" or "new"; a mix fails
    fn version(&self, at: &str) -> &'static str {
        let mut all: Vec<bool> = (0..N).map(|i| fs::read_to_string(self.root().join(format!("usr/bin/p{i}"))).unwrap().starts_with("new")).collect();
        all.push(self.root().join("usr/libexec/added").exists());
        all.push(!self.root().join("usr/libexec/gone").exists());
        all.push(self.root().join(PARTS).exists());
        let (p, first) = (self.pref(0).unwrap(), before_prefs().into_dictionary().unwrap());
        assert_eq!(p["mine"], first["mine"], "{at}");
        all.push(p["check"] == false.into() && p["more"] == 7.into() && !p.contains_key("gone"));
        all.push(p != first);
        for i in [1, 2] {
            all.push(self.pref(i).is_some());
        }
        assert!(all.iter().all(|x| *x == all[0]), "{at}: mixed {all:?}");
        if all[0] { "new" } else { "old" }
    }
    /// the system this start runs, by its first program
    fn version_now(&self) -> &'static str {
        if fs::read_to_string(self.root().join("usr/bin/p0")).unwrap().starts_with("new") { "new" } else { "old" }
    }
    fn keychain(&self) -> String {
        fs::read_to_string(self.root().join(KC)).unwrap()
    }
    /// under the name the person is told, and nothing of ours left beside it
    fn has_saved(&self, what: &str) -> bool {
        let all: Vec<_> = fs::read_dir(self.root().join("Users/ada/Library/Keychains")).unwrap().map(|e| e.unwrap()).collect();
        assert!(!all.iter().any(|e| e.file_name().to_string_lossy().starts_with('.')), "{all:?}");
        all.iter().any(|e| e.file_name() == "login-from-0.1.3.keychain-db" && fs::read_to_string(e.path()).unwrap() == what)
    }
}

/// Starts until nothing is left to do.
fn starts(m: &Mac, boot: BootFiles) {
    for i in 0..5 {
        if m.run(&format!("s{i}"), None, |s| s.settle(boot)).0.unwrap().unwrap() == Settled::Nothing {
            return;
        }
    }
    panic!("never ends");
}

/// F with a cut before each of its changes.
fn every_cut(prepare: &dyn Fn(&Mac), f: &dyn Fn(&System), check: &dyn Fn(&Mac, &str)) {
    let all = {
        let m = Mac::new();
        prepare(&m);
        m.run("b", None, |s| f(s)).1
    };
    assert!(all > 3, "{all}");
    for n in 0..all {
        let m = Mac::new();
        prepare(&m);
        assert!(m.run("b", Some(n), |s| f(s)).0.is_none());
        check(&m, &format!("cut before change {n} of {all}"));
    }
}

#[test]
fn exchange_confirm_and_undo() {
    let m = Mac::new();
    m.ready();
    m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
    assert_eq!(m.version("after"), "new");
    assert_eq!(fs::metadata(m.root().join("usr/bin/p0")).unwrap().mode() & 0o777, 0o755);
    starts(&m, BootFiles::New);
    m.run("c", None, |s| s.confirm()).0.unwrap().unwrap();
    fs::write(m.root().join(KC), "kc new").unwrap();
    m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
    assert_eq!(m.version("undone"), "old");
    // still logged in to the new system: its keychain is in use
    assert_eq!(m.run("c", None, |s| s.settle(BootFiles::Old)).0.unwrap().unwrap(), Settled::Nothing);
    assert_eq!(m.keychain(), "kc new");
    starts(&m, BootFiles::Old);
    assert_eq!(m.keychain(), "kc old");
    assert!(m.has_saved("kc new"));
}

/// 0.1.2 has no folder for the parts drivers are added with. The update makes it, and going back takes it away, but never
/// with something in it that somebody else put there.
#[test]
fn the_folder_of_driver_parts_comes_and_goes() {
    for added in [false, true] {
        let m = Mac::new();
        let drivers = m.root().join("Library/Anathema/Drivers");
        assert!(!drivers.exists());
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        assert_eq!(fs::read_to_string(m.root().join(PARTS)).unwrap(), "parts");
        for d in [drivers.clone(), drivers.join("parts")] {
            assert_eq!(fs::metadata(&d).unwrap().mode() & 0o777, 0o755);
        }
        if added {
            fs::write(drivers.join("state.json"), "{}").unwrap();
        }
        m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
        assert!(!drivers.join("parts").exists());
        assert_eq!(drivers.exists(), added);
    }
}

#[test]
fn a_cut_at_every_change_of_the_exchange() {
    every_cut(&|m| m.ready(), &|s| s.begin(true).and_then(|_| s.exchange()).unwrap(), &|m, at| {
        let began = m.stage() != Stage::Ready;
        starts(m, BootFiles::New);
        assert_eq!(m.version(at), if began { "new" } else { "old" });
        assert_eq!(m.keychain(), if began { "kc old, less" } else { "kc old" }, "{at}");
    });
}

#[test]
fn a_cut_and_then_the_loader_goes_back() {
    every_cut(&|m| m.ready(), &|s| s.begin(true).and_then(|_| s.exchange()).unwrap(), &|m, at| {
        starts(m, BootFiles::Old);
        assert_eq!((m.version(at), m.keychain().as_str()), ("old", "kc old"), "{at}");
    });
}

#[test]
fn a_cut_at_every_change_of_the_way_back() {
    let prepare = |m: &Mac| {
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        fs::write(m.root().join(KC), "kc new").unwrap();
    };
    every_cut(&prepare, &|s| drop(s.settle(BootFiles::Old).unwrap()), &|m, at| {
        starts(m, BootFiles::Old);
        assert_eq!((m.version(at), m.keychain().as_str()), ("old", "kc old"), "{at}");
        assert!(m.has_saved("kc new"), "{at}: what was saved after the update is gone");
    });
}

#[test]
fn any_part_of_the_exchanges_may_be_lost() {
    for mask in (0u32..1 << N).step_by(37) {
        for boot in [BootFiles::New, BootFiles::Old] {
            let m = Mac::new();
            m.ready();
            let mut left = 0;
            // cut before the journal says that all are in place
            m.run("a", Some(2 + N + 2 + settings().len()), |s| s.begin(true).and_then(|_| s.exchange()));
            assert_eq!(m.stage(), Stage::Exchanging);
            assert_eq!(m.version("before"), "new");
            let laid = Paths::new(m.root()).whole_system().join("0.1.3/files/usr/bin");
            for i in (0..N).filter(|i| mask >> i & 1 == 1) {
                let (a, b, t) = (m.root().join(format!("usr/bin/p{i}")), laid.join(format!("p{i}")), laid.join("t"));
                fs::rename(&a, &t).unwrap();
                fs::rename(&b, &a).unwrap();
                fs::rename(&t, &b).unwrap();
                left += 1;
            }
            starts(&m, boot);
            assert_eq!(m.version(&format!("{left} lost")), if boot == BootFiles::New { "new" } else { "old" });
        }
    }
}

#[test]
fn a_wrong_file_stops_it_before_anything_changes() {
    let refuse = |change: &dyn Fn(&mut Mac), word: &str| {
        let mut m = Mac::new();
        change(&mut m);
        let e = m.run("a", None, |s| s.ready(&m.parts)).0.unwrap().unwrap_err();
        assert!(e.contains(word), "{e}");
        assert!(m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().is_err());
        assert_eq!(fs::read_to_string(m.root().join("usr/bin/p0")).unwrap().get(..3), Some("old"));
    };
    let laid = |m: &Mac| Paths::new(m.root()).whole_system().join("0.1.3/files/usr/bin/p3");
    refuse(&|m| fs::write(laid(m), "other").unwrap(), "/usr/bin/p3: could not be prepared correctly");
    refuse(&|m| fs::remove_file(laid(m)).unwrap(), "not prepared");
    refuse(&|m| fs::write(m.root().join("usr/bin/p5"), "old by hand").unwrap(), "/usr/bin/p5: not the file of a released version");
    refuse(&|m| fs::write(m.root().join("usr/libexec/added"), "x").unwrap(), "there already");
    refuse(&|m| {
        fs::rename(m.root().join("usr/bin"), m.root().join("usr/real")).unwrap();
        symlink("real", m.root().join("usr/bin")).unwrap();
        fs::write(m.root().join("usr/bin/p0"), "old 0").unwrap();
    }, "folder");
    refuse(&|m| {
        symlink("/etc/hosts", laid(m).with_file_name("l")).unwrap();
        fs::rename(laid(m).with_file_name("l"), laid(m)).unwrap();
    }, "not a plain file");
}

#[test]
fn the_list_only_names_system_files() {
    let parse = |path: &str, version: &str| {
        let p = Parts { format: 1, version: "0.1.3".into(), files: vec![Part { path: path.into(), old: vec![sha(b"a")], new: None, mode: 0, own: false }], layer: None, boot: Default::default(), settings: vec![] };
        Parts::parse(&serde_json::to_vec(&p).unwrap(), version)
    };
    parse("/usr/bin/a", "0.1.3").unwrap();
    for p in ["/Library/Anathema/Drivers/parts/parts.json", "/Library/Anathema/anathema-driver", "/Library/LaunchDaemons/com.anathema.bootfix.plist", "/Library/Preferences/FeatureFlags/Domain/FuseBoard.plist"] {
        parse(p, "0.1.3").unwrap();
    }
    for p in ["/Library/Anathema/Drivers/state.json", "/Library/Anathema/Drivers/added/x", "/Library/Anathema/install.json", "/Library/LaunchDaemons/../../Users/ada/x", "/Library/LaunchDaemons", "/Library/Preferences/com.apple.loginwindow.plist", "/Users/ada/x", "/usr/../Users/ada/x", "/private/var/db/dslocal/nodes/Default/users/ada.plist", "/System/Volumes/Data/Users/x", "usr/bin/a"] {
        assert!(parse(p, "0.1.3").is_err(), "{p}");
    }
    assert!(parse("/usr/bin/a", "0.1.4").is_err());
    // a file that was not there says its mode: nobody could read one without it
    let new = |mode| Parts::parse(format!(r#"{{"format":1,"version":"0.1.3","files":[{{"path":"/usr/bin/a","new":"{}"{mode}}}]}}"#, sha(b"a")).as_bytes(), "0.1.3");
    assert_eq!(new(r#","mode":493"#).unwrap().files[0].mode, 0o755);
    assert!(new("").is_err() && new(r#","mode":73"#).is_err() && new(r#","mode":511"#).is_err());
}

#[test]
fn a_keychain_that_is_a_link_or_has_a_second_name_is_not_copied() {
    for second in [false, true] {
        let m = Mac::new();
        m.ready();
        let (kc, secret) = (m.root().join(KC), m.root().join("secret"));
        fs::write(&secret, "somebody else's").unwrap();
        fs::remove_file(&kc).unwrap();
        if second { fs::hard_link(&secret, &kc).unwrap() } else { symlink(&secret, &kc).unwrap() }
        assert!(m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().is_err());
        assert_eq!(m.version("refused"), "old");
    }
}

/// What 0.1.2's programs kept for themselves in the login keychain, which the new ones would have to ask for: it goes in
/// the first start of the new system, once, and comes back with the old system.
#[test]
fn the_old_programs_own_items_go_before_the_first_login() {
    let m = Mac::new();
    m.ready();
    m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
    m.run("a", None, |s| s.settle(BootFiles::New)).0.unwrap().unwrap();
    assert_eq!(m.keychain(), "kc old", "the old system is still running");
    starts(&m, BootFiles::New);
    assert_eq!(m.keychain(), "kc old, less");
    fs::write(m.root().join(KC), "kc old and new").unwrap();
    starts(&m, BootFiles::New);
    assert_eq!(m.keychain(), "kc old and new", "again");
    m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
    starts(&m, BootFiles::Old);
    assert_eq!(m.keychain(), "kc old");

    // an update of a version whose programs have a lasting name
    let m = Mac::new();
    m.ready();
    m.run("a", None, |s| s.begin(false).and_then(|_| s.exchange())).0.unwrap().unwrap();
    starts(&m, BootFiles::New);
    assert_eq!(m.keychain(), "kc old");
}

#[test]
fn the_tool_is_asked_for_exactly_these_items() {
    use anathema_update::system::{forget_old_items, OLD_ITEMS};
    let d = tempfile::tempdir().unwrap();
    let (tool, said) = (d.path().join("tool"), d.path().join("said"));
    fs::write(&tool, format!("#!/bin/sh\necho \"$HOME $*\" >> {}\n[ $3 != {} ]\n", said.display(), OLD_ITEMS[0][1])).unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    let uid = fs::metadata(d.path()).unwrap().uid();
    forget_old_items(tool.to_str().unwrap(), uid, std::path::Path::new("/Users/ada/Library/Keychains/login.keychain-db"));
    let k = "/Users/ada/Library/Keychains/login.keychain-db";
    assert_eq!(fs::read_to_string(said).unwrap(), format!("/Users/ada delete-generic-password -s com.apple.accessibility.guestpass -a deviceUUID {k}\n/Users/ada delete-generic-password -s com.apple.continuity.encryption -a handoff-own-encryption-key {k}\n/Users/ada delete-generic-password -s com.apple.scopedbookmarksagent.xpc.encrypted -l com.apple.scopedbookmarksagent.xpc.encrypted {k}\n"));
}

/// Back on a version whose login window can't ask for name and password: a person who switched that on would be locked out.
#[test]
fn the_way_back_leaves_a_login_window_that_comes() {
    const AGENT: &str = "System/Library/PrivateFrameworks/PlatformSSO.framework/Support/PlatformSSOUIAgent.app/Contents/MacOS/PlatformSSOUIAgent";
    for new in [true, false] {
        let mut m = Mac::new();
        let laid = Paths::new(m.root()).whole_system().join("0.1.3/files").join(AGENT);
        for f in [&laid, &m.root().join(AGENT)] {
            fs::create_dir_all(f.parent().unwrap()).unwrap();
        }
        fs::write(&laid, "agent").unwrap();
        if !new {
            fs::write(m.root().join(AGENT), "agent before").unwrap();
        }
        m.parts.files.push(Part { path: format!("/{AGENT}"), old: if new { vec![] } else { vec![sha(b"agent before")] }, new: Some(sha(b"agent")), mode: 0o755, own: false });
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        starts(&m, BootFiles::New);
        assert!(!m.root().join("login-list").exists());
        m.run("b", None, |s| s.undo()).0.unwrap().unwrap();
        assert_eq!(m.root().join("login-list").exists(), new);
    }
}

/// Only what a released version left there is changed. The person's own value stays, in the update and on the way back.
#[test]
fn a_setting_of_the_persons_own_stays() {
    let m = Mac::new();
    m.write_pref(0, &[("check", "no".into()), ("mine", 1.into())]);
    m.write_pref(1, &[("plugged", 3600.into())]);
    fs::write(m.root().join(PREFS[2]), "damaged").unwrap();
    m.ready();
    m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
    starts(&m, BootFiles::New);
    let p = m.pref(0).unwrap();
    assert_eq!((&p["check"], &p["mine"], &p["more"], p.len()), (&"no".into(), &1.into(), &7.into(), 3));
    assert_eq!(m.pref(1).unwrap()["plugged"], 3600.into());
    assert_eq!(fs::read_to_string(m.root().join(PREFS[2])).unwrap(), "damaged");
    // what the update wrote, the person has changed since
    m.write_pref(0, &[("check", "no".into()), ("mine", 1.into()), ("more", 8.into())]);
    m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
    starts(&m, BootFiles::Old);
    assert_eq!(m.pref(0).unwrap()["more"], 8.into());
    assert_eq!(m.pref(1).unwrap()["plugged"], 3600.into());
}

/// The version that was running keeps such a file in memory and may write it once more before the restart.
#[test]
fn a_setting_written_over_before_the_restart_is_made_again() {
    let m = Mac::new();
    m.ready();
    m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
    let mode = |i: usize| fs::metadata(m.root().join(PREFS[i])).unwrap().mode() & 0o777;
    assert_eq!([mode(0), mode(1), mode(2)], [0o640, 0o600, 0o644]);
    assert!(fs::read(m.root().join(PREFS[0])).unwrap().starts_with(b"<?xml"));
    m.write_pref(1, &[("uuid", 1.into())]);
    starts(&m, BootFiles::New);
    let p = m.pref(1).unwrap();
    assert_eq!((&p["plugged"], &p["uuid"]), (&0.0.into(), &1.into()));
    // once: from here on it's the person's
    m.write_pref(1, &[("uuid", 1.into())]);
    starts(&m, BootFiles::New);
    assert_eq!(m.pref(1).unwrap().len(), 1);
    m.write_pref(1, &[("plugged", 0.0.into()), ("uuid", 1.into())]);
    m.run("b", None, |s| s.undo()).0.unwrap().unwrap();
    m.write_pref(1, &[("plugged", 0.0.into()), ("uuid", 2.into())]);
    starts(&m, BootFiles::Old);
    let p = m.pref(1).unwrap();
    assert_eq!((p.len(), &p["uuid"]), (1, &2.into()), "macOS has written into it: the file stays, the setting goes");
    assert!(m.pref(2).is_none(), "empty and ours");
}

#[test]
fn the_list_only_names_settings_in_preference_files() {
    let good = settings()[1].clone();
    let parse = |s: Vec<Setting>| {
        let p = Parts { format: 1, version: "0.1.3".into(), files: vec![Part { path: "/usr/bin/a".into(), old: vec![sha(b"a")], new: None, mode: 0, own: false }], layer: None, boot: Default::default(), settings: s };
        Parts::parse(&serde_json::to_vec(&p).unwrap(), "0.1.3")
    };
    parse(settings()).unwrap();
    parse(vec![Setting { file: "/private/var/db/com.apple.xpc.launchd/disabled.plist".into(), ..good.clone() }]).unwrap();
    for f in ["/Library/Preferences/../x.plist", "/Library/Preferences/x", "/Users/ada/Library/Preferences/x.plist", "/private/var/db/dslocal/nodes/Default/users/ada.plist", "/Library/LaunchDaemons/x.plist", "/usr/bin/a"] {
        assert!(parse(vec![Setting { file: f.into(), ..good.clone() }]).is_err(), "{f}");
    }
    let bad = |f: &dyn Fn(&mut Setting)| {
        let mut s = good.clone();
        f(&mut s);
        assert!(parse(vec![s.clone()]).is_err(), "{s:?}");
    };
    bad(&|s| s.key.clear());
    bad(&|s| s.old.clear());
    bad(&|s| s.old = vec![s.new.clone()]);
    bad(&|s| s.new = Some(json!([null])));
    bad(&|s| s.mode = 0o666);
    assert!(parse(vec![good.clone(), good]).is_err());
}

/// The note in Stickies: copied before the first login to the new version, brought along on the way back, wherever the power goes.
#[test]
fn the_persons_notes_come_along_both_ways() {
    let (out, inside) = ("Users/ada/Library/Stickies/note", "Users/ada/Library/Containers/com.apple.Stickies/Data/Library/Stickies/note");
    let read = |m: &Mac, p: &str| fs::read_to_string(m.root().join(p)).unwrap_or_default();
    let updated = |m: &Mac| {
        fs::create_dir_all(m.root().join(out).parent().unwrap()).unwrap();
        fs::write(m.root().join(out), "mine").unwrap();
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        // not while the old version still runs
        m.run("a", None, |s| s.settle(BootFiles::New).and_then(|_| s.boxes_again())).0.unwrap().unwrap();
        assert_eq!(read(m, inside), "");
    };
    let into = |s: &System| s.settle(BootFiles::New).and_then(|_| s.boxes_again()).unwrap();
    every_cut(&updated, &into, &|m, at| {
        m.run("c", None, |s| into(s)).0.unwrap();
        assert_eq!((read(m, inside).as_str(), read(m, out).as_str()), ("mine", "mine"), "{at}");
    });
    let undone = |m: &Mac| {
        updated(m);
        m.run("b", None, |s| into(s)).0.unwrap();
        fs::write(m.root().join(inside), "mine and more").unwrap();
        m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
        // still logged in to the new system
        assert_eq!(read(m, inside), "mine and more");
    };
    every_cut(&undone, &|s| drop(s.settle(BootFiles::Old).unwrap()), &|m, at| {
        starts(m, BootFiles::Old);
        assert_eq!((read(m, out).as_str(), read(m, inside).as_str()), ("mine and more", ""), "{at}");
        assert_eq!(read(m, "Users/ada/Library/Anathema/Kept/0.1.3/Library/Stickies/note"), "mine", "{at}");
    });
}
