#![cfg(unix)]
use anathema_update::state::Paths;
use anathema_update::wrongcache::{clear_all, NAME};
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::{Path, PathBuf};

fn put(root: &Path, p: &str) -> PathBuf {
    let p = root.join(p);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, b"x").unwrap();
    p
}

struct Mac {
    dir: tempfile::TempDir,
    uid: u32,
}

impl Mac {
    fn new() -> Mac {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("Users/ada")).unwrap();
        fs::create_dir_all(dir.path().join("Library/Anathema")).unwrap();
        let uid = fs::metadata(dir.path()).unwrap().uid();
        Mac { dir, uid }
    }
    fn root(&self) -> &Path {
        self.dir.path()
    }
    fn run(&self, f16c: Option<u32>) {
        clear_all(&Paths::new(self.root()), f16c, self.uid, &|_| Some("/Users/ada".into()));
    }
    fn log(&self) -> String {
        fs::read_to_string(Paths::new(self.root()).log()).unwrap_or_default()
    }
}

#[test]
fn only_the_cache_folders_go_and_only_once() {
    let m = Mac::new();
    let caches: Vec<String> = [
        "Users/ada/Library/Caches/com.apple.campo",
        "Users/ada/Library/Caches",
        "Users/ada/Library/Containers/com.apple.mediaanalysisd/Data/Library/Caches/com.apple.mediaanalysisd",
        "Users/ada/Library/Daemon Containers/1234/Data/Library/Caches/x",
        "private/var/root/Library/Caches/lcb",
        "Library/Caches/y",
        "private/var/folders/ab/cdef/C/com.apple.z",
    ]
    .iter()
    .map(|d| {
        put(m.root(), &format!("{d}/{NAME}/26C62/a/b/model"));
        format!("{d}/{NAME}")
    })
    .collect();
    let kept = [
        put(m.root(), "Users/ada/Library/Caches/com.apple.campo/other"),
        put(m.root(), &format!("Users/ada/Library/Caches/a/{NAME}.old/f")),
        put(m.root(), &format!("Users/ada/Library/Caches/b/{}/f", NAME.to_uppercase())),
        put(m.root(), &format!("Users/ada/Documents/{NAME}/f")),
        put(m.root(), &format!("Users/ada/Library/Caches/c/deeper/{NAME}/f")),
        // a file of that name is not a cache folder
        put(m.root(), &format!("Users/ada/Library/Caches/d/{NAME}")),
    ];
    for old in [None, Some(1)] {
        m.run(old);
        assert!(caches.iter().all(|c| m.root().join(c).is_dir()));
        assert_eq!(m.log(), "");
    }
    m.run(Some(0));
    assert!(caches.iter().all(|c| !m.root().join(c).exists()), "{}", m.log());
    assert!(kept.iter().all(|k| k.exists()), "{}", m.log());
    assert_eq!(m.log().matches("removed").count(), caches.len());
    // made by the right kernel: stays
    let new = put(m.root(), &format!("{}/f", caches[0]));
    let log = m.log();
    m.run(Some(0));
    assert!(new.exists());
    assert_eq!(m.log(), log);
}

#[test]
fn links_lead_nowhere() {
    let m = Mac::new();
    let outside = tempfile::tempdir().unwrap();
    let kept = [
        put(outside.path(), &format!("cache/{NAME}/f")),
        put(outside.path(), "plain/f"),
        put(m.root(), &format!("Users/bob/Library/Caches/x/{NAME}/f")),
    ];
    let home = m.root().join("Users/ada");
    let caches = home.join("Library/Caches");
    fs::create_dir_all(caches.join("inside").join(NAME)).unwrap();
    fs::create_dir_all(caches.join("named")).unwrap();
    fs::create_dir_all(home.join("Library/Containers/c")).unwrap();
    // the cache itself, a folder on the way, a container's Data, and links within a cache
    symlink(outside.path().join("plain"), caches.join("named").join(NAME)).unwrap();
    symlink(outside.path().join("cache"), caches.join("way")).unwrap();
    symlink(m.root().join("Users/bob"), home.join("Library/Containers/c/Data")).unwrap();
    symlink(outside.path().join("plain"), caches.join("inside").join(NAME).join("dir")).unwrap();
    symlink(&kept[1], caches.join("inside").join(NAME).join("file")).unwrap();
    m.run(Some(0));
    assert!(kept.iter().all(|k| k.exists()), "{}", m.log());
    assert!(!caches.join("inside").join(NAME).exists(), "{}", m.log());
    assert!(caches.join("named").join(NAME).symlink_metadata().unwrap().is_symlink());
}

#[test]
fn missing_folders_are_no_failure() {
    let m = Mac::new();
    m.run(Some(0));
    assert_eq!(m.log(), "");
    assert!(Paths::new(m.root()).cache_cleared("system").exists());
    assert!(Paths::new(m.root()).cache_cleared(&m.uid.to_string()).exists());
}

#[test]
fn a_failure_is_logged_and_tried_again() {
    use std::os::unix::fs::PermissionsExt;
    let m = Mac::new();
    if m.uid == 0 {
        return;
    }
    let f = put(m.root(), &format!("Users/ada/Library/Caches/x/{NAME}/f"));
    let cache = f.parent().unwrap();
    fs::set_permissions(cache, fs::Permissions::from_mode(0o500)).unwrap();
    m.run(Some(0));
    assert!(f.exists());
    assert!(m.log().contains("not done"), "{}", m.log());
    assert!(!Paths::new(m.root()).cache_cleared(&m.uid.to_string()).exists());
    fs::set_permissions(cache, fs::Permissions::from_mode(0o700)).unwrap();
    m.run(Some(0));
    assert!(!cache.exists(), "{}", m.log());
}
