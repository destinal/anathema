//! The exchange of system files, with the power cut before every single change and with any part of the exchanges lost:
//! the next start must end on one whole version, the person's login keychain must be one that version can open, and
//! nothing the person saved may be gone.
#![cfg(unix)]
use anathema_update::state::Paths;
use anathema_update::system::{BootFiles, Part, Parts, Settled, Stage, System};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

const N: usize = 12;
const KC: &str = "Users/ada/Library/Keychains/login.keychain-db";

fn sha(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

struct Mac {
    dir: tempfile::TempDir,
    parts: Parts,
}

impl Mac {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        // macOS's temp folder is behind a link
        let r = dir.path().canonicalize().unwrap();
        for d in ["usr/bin", "usr/libexec", "Users/ada/Library/Keychains", "Users/Shared"] {
            fs::create_dir_all(r.join(d)).unwrap();
        }
        let v = "0.1.3";
        let laid = Paths::new(&r).whole_system().join(v).join("files");
        fs::create_dir_all(laid.join("usr/bin")).unwrap();
        fs::create_dir_all(laid.join("usr/libexec")).unwrap();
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
        files.push(Part { path: "/usr/libexec/gone".into(), old: vec![sha(b"old")], new: None, mode: 0, own: false });
        fs::write(r.join(KC), "kc old").unwrap();
        Mac { dir, parts: Parts { format: 1, version: v.into(), files, layer: None, boot: Default::default() } }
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
        }, login_list: &|| fs::write(self.root().join("login-list"), "").unwrap() };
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
        assert!(all.iter().all(|x| *x == all[0]), "{at}: mixed {all:?}");
        if all[0] { "new" } else { "old" }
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
            m.run("a", Some(2 + N + 2), |s| s.begin(true).and_then(|_| s.exchange()));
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
        let p = Parts { format: 1, version: "0.1.3".into(), files: vec![Part { path: path.into(), old: vec![sha(b"a")], new: None, mode: 0, own: false }], layer: None, boot: Default::default() };
        Parts::parse(&serde_json::to_vec(&p).unwrap(), version)
    };
    parse("/usr/bin/a", "0.1.3").unwrap();
    for p in ["/Library/LaunchDaemons/com.anathema.bootfix.plist", "/Library/Preferences/FeatureFlags/Domain/FuseBoard.plist"] {
        parse(p, "0.1.3").unwrap();
    }
    for p in ["/Library/LaunchDaemons/../../Users/ada/x", "/Library/LaunchDaemons", "/Library/Preferences/com.apple.loginwindow.plist", "/Users/ada/x", "/usr/../Users/ada/x", "/private/var/db/dslocal/nodes/Default/users/ada.plist", "/System/Volumes/Data/Users/x", "usr/bin/a"] {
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
