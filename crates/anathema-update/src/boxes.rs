//! Up to 0.1.2 no app ran in its container ("box"): what a real Mac keeps in ~/Library/Containers/ID/Data an app wrote into
//! the person's own Library. Since 0.1.3 the same app looks into its box and, on its first start, finds nothing there: the
//! notes in Stickies, a website's sign-in, an app's own files seem to be lost. macOS moves only what an app's own list names
//! (container-migration.plist), and only when it makes the box itself; a real Mac never had the others outside.
//!
//! [`move_in`] gives each box a COPY before the app's first start; what lies outside stays as it was. On APFS the copy is a
//! clone: no room, owner, rights, dates and extended attributes included. Nothing that lies in a box is written over: it
//! stays, or, at the first start after the update, when no app can have used its box yet, it is put aside.
//! [`move_out`] is the way back to a version without boxes: the apps go on with what they saved last, and the state from
//! before the update is put aside. What is put aside lies in ~/Library/Anathema/Kept/VERSION and is never removed here.
//!
//! It runs as root inside a folder the person controls: every step goes from an open folder to the next name without
//! following links. Every change is a rename of something whole, so after a power cut the next start goes on.

use crate::home::{cstr, dir_flags, open_at, walk, way, way_flags};
use crate::macho;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const KEPT: &str = "Library/Anathema/Kept";
/// while the way back puts one thing in its place: being gathered / whole / going to its place
const BACK: [&str; 3] = [".back-part", ".back-whole", ".back-placing"];
/// a database is only whole with these; they go before it, so where the database is, they are
const WITH: [&str; 3] = ["-wal", "-shm", "-journal"];

/// Data of Apple's own programs that a real Mac has in the box only, by the box's id, seen by comparing a used 0.1.2 with
/// macOS 27.3 on a Mac. The names are the same on both sides.
const APPLE: [(&str, &str); 15] = [
    ("com.apple.Stickies", "Library/Stickies"),
    // macOS links the cookies out of a box it makes; Safari's was there on 0.1.2 already, without the link
    ("com.apple.Safari", "Library/Cookies"),
    ("com.apple.Safari", "Library/Safari/SafariTabs.db"),
    ("com.apple.Safari", "Library/Safari/WebExtensions"),
    ("com.apple.Safari", "Library/Safari/MagicExtensions"),
    ("com.apple.Safari", "Library/Safari/AppExtensions"),
    // 0.1.2's Books put its library among the person's documents
    ("com.apple.iBooksX", "Documents/BKLibrary"),
    ("com.apple.iBooksX", "Documents/AEAnnotation"),
    ("com.apple.iBooksX", "Documents/BCCloudData-iBooks"),
    ("com.apple.iBooksX", "Documents/BCCloudKit-iBooks"),
    ("com.apple.iBooksX", "Documents/BCRecentlyOpenedBooksDB"),
    ("com.apple.iBooksX", "Library/Application Support/Books"),
    ("com.apple.BKAgentService", "Documents/iBooks"),
    // the people mail was written to, and Screen Time's record
    ("com.apple.corerecents.recentsd", "Library/Recents"),
    ("com.apple.UsageTrackingAgent", "Library/Application Support/UsageTrackingAgent"),
];

/// An app that lives in a box.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct App {
    pub id: String,
    /// its program, to see whether it runs
    pub exe: PathBuf,
    /// what folders of its own can be called
    pub names: BTreeSet<String>,
    /// its own list: outside (below the home), inside (below Data)
    pub list: Vec<(String, String)>,
}

/// One thing with two places: `from` below the home, `to` below the box's Data.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rule {
    pub id: String,
    pub from: String,
    pub to: String,
}

impl Rule {
    fn new(id: &str, from: &str, to: &str) -> Self {
        Rule { id: id.into(), from: from.into(), to: to.into() }
    }
    fn inside(&self) -> String {
        format!("Library/Containers/{}/Data/{}", self.id, self.to)
    }
}

/// A path in an app's list, below the home. None: one we don't know, or that leads elsewhere.
fn listed(p: &str) -> Option<String> {
    let mut p = p.to_string();
    for (k, v) in [("${ApplicationSupport}", "Library/Application Support"), ("${Library}", "Library"), ("${Caches}", "Library/Caches"), ("${Home}/", ""), ("~/", "")] {
        p = p.replacen(k, v, 1);
    }
    plain_path(&p).then_some(p)
}

fn plain_path(p: &str) -> bool {
    !p.is_empty() && !p.contains(['$', '\0']) && p.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

/// The app in the bundle at `at`, if it lives in a box.
pub fn read_app(at: &Path) -> Option<App> {
    let info = plist::Value::from_file(at.join("Contents/Info.plist")).ok()?.into_dictionary()?;
    let text = |k: &str| info.get(k).and_then(|v| v.as_string()).filter(|s| plain_path(s) && !s.contains('/') && !s.starts_with('.')).map(String::from);
    let (id, exe) = (text("CFBundleIdentifier")?, text("CFBundleExecutable")?);
    let program = at.join("Contents/MacOS").join(&exe);
    let signed = macho::read(&mut File::open(&program).ok()?, false)?;
    // an old signature without this form gives an app no box: it goes on where it was, and so must its data
    if !signed.der {
        return None;
    }
    let rights = plist::Value::from_reader(std::io::Cursor::new(signed.entitlements?)).ok()?.into_dictionary()?;
    if rights.get("com.apple.security.app-sandbox").and_then(|v| v.as_boolean()) != Some(true) {
        return None;
    }
    let mut names: BTreeSet<String> = [Some(id.clone()), Some(exe), text("CFBundleName")].into_iter().flatten().collect();
    names.extend(id.rsplit('.').next().map(String::from));
    let mut list = Vec::new();
    let own = plist::Value::from_file(at.join("Contents/Resources/container-migration.plist")).ok().and_then(|v| v.into_dictionary());
    for e in own.as_ref().and_then(|o| o.get("Move")).and_then(|v| v.as_array()).into_iter().flatten() {
        let (from, to) = match e {
            plist::Value::String(s) => (Some(s.as_str()), Some(s.as_str())),
            plist::Value::Array(a) if a.len() == 2 => (a[0].as_string(), a[1].as_string()),
            _ => continue,
        };
        if let (Some(f), Some(t)) = (from.and_then(listed), to.and_then(listed)) {
            list.push((f, t));
        }
    }
    Some(App { id, exe: program, names, list })
}

/// The boxed apps in `folders`, one level of folders below included.
pub fn apps(folders: &[PathBuf]) -> Vec<App> {
    let list = |d: &Path| -> Vec<PathBuf> { std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect() };
    let is_app = |p: &Path| p.extension().is_some_and(|e| e == "app");
    let mut found = BTreeMap::new();
    for p in folders.iter().flat_map(|d| list(d)) {
        let below = if is_app(&p) { vec![p] } else { list(&p).into_iter().filter(|p| is_app(p)).collect() };
        for a in below.iter().filter_map(|p| read_app(p)) {
            found.entry(a.id.clone()).or_insert(a);
        }
    }
    found.into_values().collect()
}

/// Whether this start puts apps into containers: our sandbox kext answers. A version without it has only stand-ins.
pub fn in_use() -> bool {
    #[cfg(target_os = "macos")]
    // SAFETY: a NUL terminated name and nowhere to write
    return unsafe { libc::sysctlbyname(c"security.mac.sandbox.sentinel".as_ptr(), std::ptr::null_mut(), &mut 0usize, std::ptr::null_mut(), 0) } == 0;
    #[cfg(not(target_os = "macos"))]
    false
}

pub fn folders(home: &Path) -> Vec<PathBuf> {
    let mut f: Vec<PathBuf> = ["/Applications", "/System/Applications", "/System/Cryptexes/App/System/Applications"].map(PathBuf::from).into();
    f.push(home.join("Applications"));
    f
}

/// When it can't be told, it runs.
pub fn running(program: &Path) -> bool {
    match std::process::Command::new("/bin/ps").args(["-axo", "comm="]).output() {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).lines().any(|l| Path::new(l) == program),
        _ => true,
    }
}

fn settings_of(id: &str) -> String {
    format!("Library/Preferences/{id}.plist")
}

/// What `app` can have written outside.
fn rules_of(a: &App) -> Vec<Rule> {
    let mut r: Vec<Rule> = a.list.iter().filter(|(f, _)| !f.starts_with("Library/Caches") && !f.starts_with("Library/WebKit")).map(|(f, t)| Rule::new(&a.id, f, t)).collect();
    // macOS brings settings along only while it makes the box, and not every app's (TextEdit's not, on a real Mac either)
    r.push(Rule::new(&a.id, &settings_of(&a.id), &settings_of(&a.id)));
    if !a.id.starts_with("com.apple.") {
        let own = a.names.iter().map(|n| format!("Library/Application Support/{n}"));
        r.extend(own.chain([format!("Library/HTTPStorages/{}", a.id)]).map(|p| Rule::new(&a.id, &p, &p)));
    }
    r
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Dir,
    File,
    Other,
}

fn check(rc: i32) -> Result<()> {
    if rc == 0 { Ok(()) } else { Err(Error::last_os_error()) }
}

fn stat(d: &File, n: &CStr) -> Result<Option<libc::stat>> {
    // SAFETY: an open folder, a NUL terminated name, room for the answer
    let mut s: libc::stat = unsafe { std::mem::zeroed() };
    match check(unsafe { libc::fstatat(d.as_raw_fd(), n.as_ptr(), &mut s, libc::AT_SYMLINK_NOFOLLOW) }) {
        Ok(()) => Ok(Some(s)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn kind(d: &File, n: &CStr) -> Result<Option<Kind>> {
    Ok(stat(d, n)?.map(|s| match s.st_mode as u32 & libc::S_IFMT as u32 {
        x if x == libc::S_IFDIR as u32 => Kind::Dir,
        x if x == libc::S_IFREG as u32 => Kind::File,
        _ => Kind::Other,
    }))
}

fn names(d: &File) -> Result<Vec<CString>> {
    // SAFETY: a second descriptor for the folder, which closedir closes; names are copied before the next call
    unsafe {
        let fd = libc::openat(d.as_raw_fd(), c".".as_ptr(), dir_flags());
        if fd < 0 {
            return Err(Error::last_os_error());
        }
        let h = libc::fdopendir(fd);
        if h.is_null() {
            let e = Error::last_os_error();
            libc::close(fd);
            return Err(e);
        }
        let mut out = Vec::new();
        loop {
            let e = libc::readdir(h);
            if e.is_null() {
                break;
            }
            let n = CStr::from_ptr((*e).d_name.as_ptr()).to_owned();
            if n.as_bytes() != b"." && n.as_bytes() != b".." {
                out.push(n);
            }
        }
        libc::closedir(h);
        Ok(out)
    }
}

pub(crate) fn rename_new(a: &File, an: &CStr, b: &File, bn: &CStr) -> Result<()> {
    // SAFETY: open folders and NUL terminated names
    #[cfg(target_os = "macos")]
    let r = unsafe { libc::renameatx_np(a.as_raw_fd(), an.as_ptr(), b.as_raw_fd(), bn.as_ptr(), libc::RENAME_EXCL) } as i64;
    #[cfg(target_os = "linux")]
    let r = unsafe { libc::syscall(libc::SYS_renameat2, a.as_raw_fd(), an.as_ptr(), b.as_raw_fd(), bn.as_ptr(), libc::RENAME_NOREPLACE) } as i64;
    if r == 0 { Ok(()) } else { Err(Error::last_os_error()) }
}

/// A whole copy that shares its room with the original until one of them changes.
#[cfg(target_os = "macos")]
fn copy(a: &File, an: &CStr, b: &File, bn: &CStr) -> Result<()> {
    extern "C" {
        fn clonefileat(from: i32, name: *const libc::c_char, to: i32, as_name: *const libc::c_char, flags: u32) -> i32;
    }
    const NOFOLLOW: u32 = 1;
    const ACL: u32 = 4;
    // SAFETY: open folders and NUL terminated names
    check(unsafe { clonefileat(a.as_raw_fd(), an.as_ptr(), b.as_raw_fd(), bn.as_ptr(), NOFOLLOW | ACL) })
}

/// for the tests
#[cfg(not(target_os = "macos"))]
fn copy(a: &File, an: &CStr, b: &File, bn: &CStr) -> Result<()> {
    let p = |d: &File, n: &CStr| PathBuf::from(format!("/proc/{}/fd/{}/{}", std::process::id(), d.as_raw_fd(), n.to_str().unwrap()));
    let r = std::process::Command::new("cp").args(["-a", "--no-target-directory"]).arg(p(a, an)).arg(p(b, bn)).status()?;
    if r.success() { Ok(()) } else { Err(Error::other("cp")) }
}

fn remove(d: &File, n: &CStr) -> Result<()> {
    match kind(d, n)? {
        None => Ok(()),
        Some(Kind::Dir) => {
            let i = open_at(d, n, dir_flags(), 0)?;
            for x in names(&i)? {
                remove(&i, &x)?;
            }
            // SAFETY: an open folder and a NUL terminated name
            check(unsafe { libc::unlinkat(d.as_raw_fd(), n.as_ptr(), libc::AT_REMOVEDIR) })
        }
        // SAFETY: the same
        Some(_) => check(unsafe { libc::unlinkat(d.as_raw_fd(), n.as_ptr(), 0) }),
    }
}

/// The same files with the same size and time: nobody wrote into the copy.
fn same(a: &File, an: &CStr, b: &File, bn: &CStr) -> Result<bool> {
    let (Some(x), Some(y)) = (stat(a, an)?, stat(b, bn)?) else { return Ok(false) };
    if x.st_mode != y.st_mode {
        return Ok(false);
    }
    if kind(a, an)? != Some(Kind::Dir) {
        return Ok((x.st_size, x.st_mtime, x.st_mtime_nsec) == (y.st_size, y.st_mtime, y.st_mtime_nsec));
    }
    let (a, b) = (open_at(a, an, dir_flags(), 0)?, open_at(b, bn, dir_flags(), 0)?);
    let (mut n, mut m) = (names(&a)?, names(&b)?);
    n.sort();
    m.sort();
    if n != m {
        return Ok(false);
    }
    for x in n {
        if !same(&a, &x, &b, &x)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The folder `path` below the home, its missing parts made as macOS makes them: the person's own, closed to others.
fn make(home: &File, path: &str) -> Result<File> {
    let (m, mut at) = (home.metadata()?, home.try_clone()?);
    for n in path.split('/') {
        let c = cstr(n)?;
        // SAFETY: an open folder and a NUL terminated name
        if unsafe { libc::mkdirat(at.as_raw_fd(), c.as_ptr(), 0o700) } == 0 {
            let d = open_at(&at, &c, dir_flags(), 0)?;
            // SAFETY: an open folder
            check(unsafe { libc::fchown(d.as_raw_fd(), m.uid(), m.gid()) })?;
            at = d;
        } else {
            at = open_at(&at, &c, dir_flags(), 0)?;
        }
    }
    Ok(at)
}

/// The folder a path lies in, and its name there. None: no such folder, or a link is on the way, and then both sides are
/// one place anyway (macOS links most of Library out of a box).
fn parent(home: &File, path: &str) -> Result<Option<(File, String)>> {
    let (d, n) = path.rsplit_once('/').unwrap_or(("", path));
    let d = if d.is_empty() { home.try_clone() } else { way(home, d) };
    match d {
        Ok(d) => Ok(Some((d, n.into()))),
        Err(e) if e.kind() == ErrorKind::NotFound || matches!(e.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// One person's home, open.
pub struct Mover<'a> {
    pub home: File,
    /// names the folder for what is put aside
    pub version: String,
    pub before_write: &'a dyn Fn(),
    pub running: &'a dyn Fn(&Path) -> bool,
    pub say: &'a dyn Fn(String),
}

impl Mover<'_> {
    /// The parts of what is called `n` in `d`, a database's helpers first.
    fn parts(d: &File, n: &str) -> Result<Vec<String>> {
        let Some(k) = kind(d, &cstr(n)?)? else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        if k == Kind::File {
            for w in WITH {
                let x = format!("{n}{w}");
                if kind(d, &cstr(&x)?)? == Some(Kind::File) {
                    out.push(x);
                }
            }
        }
        if k != Kind::Other {
            out.push(n.into());
        }
        Ok(out)
    }

    fn aside(&self, d: &File, part: &str, path: &str) -> Result<()> {
        let folder = path.rsplit_once('/').map_or("", |x| x.0);
        (self.before_write)();
        let to = make(&self.home, &format!("{KEPT}/{}/{folder}", self.version))?;
        for i in 1..1000 {
            let n = if i == 1 { part.to_string() } else { format!("{part} {i}") };
            match rename_new(d, &cstr(part)?, &to, &cstr(&n)?) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                r => return r,
            }
        }
        Err(Error::other("too many copies"))
    }

    fn rules(&self, apps: &[App], out: bool) -> Result<Vec<Rule>> {
        let mut all: BTreeSet<Rule> = APPLE.iter().map(|(i, p)| Rule::new(i, p, p)).collect();
        for a in apps {
            all.extend(rules_of(a));
            // a program without a box keeps its websites' data under its own name, one in a box doesn't
            let (web, boxed) = (format!("Library/WebKit/{}", a.id), format!("Library/Containers/{}/Data/Library/WebKit", a.id));
            for side in [&web, &boxed] {
                let Ok(d) = walk(&self.home, side) else { continue };
                for n in names(&d)?.iter().filter_map(|n| n.to_str().ok()) {
                    all.insert(Rule::new(&a.id, &format!("{web}/{n}"), &format!("Library/WebKit/{n}")));
                }
            }
            // the way back brings everything a stranger's app keeps, under whatever name
            if out && !a.id.starts_with("com.apple.") {
                let p = "Library/Application Support";
                if let Ok(d) = walk(&self.home, &format!("Library/Containers/{}/Data/{p}", a.id)) {
                    all.extend(names(&d)?.iter().filter_map(|n| n.to_str().ok()).filter(|n| *n != "CrashReporter").map(|n| Rule::new(&a.id, &format!("{p}/{n}"), &format!("{p}/{n}"))));
                }
            }
        }
        // one that was cut short on its way back is in no box any more
        if let (true, Ok(d)) = (out, walk(&self.home, &format!("{KEPT}/{}", self.version))) {
            for n in names(&d)?.iter().filter_map(|n| n.to_str().ok()) {
                let Some((id, from)) = BACK.iter().find_map(|b| n.strip_prefix(b)?.strip_prefix(' ')?.split_once(' ')) else { continue };
                let from = from.replace(':', "/");
                if !all.iter().any(|r| r.id == id && r.from == from) {
                    all.insert(Rule::new(id, &from, &from.replacen(&format!("Library/WebKit/{id}/"), "Library/WebKit/", 1)));
                }
            }
        }
        // ":" stands for "/" there
        Ok(all.into_iter().filter(|r| plain_path(&r.from) && plain_path(&r.id) && !r.from.contains(':')).collect())
    }

    fn runs(&self, apps: &[App], id: &str) -> bool {
        apps.iter().any(|a| a.id == id && (self.running)(&a.exe))
    }

    /// A copy of everything outside into the boxes. `done`: what an earlier run did, and never does again; `first`: no
    /// version with boxes ever ran, what lies in one is only what a service of the version before put there by name.
    /// True: all done; false: something is left for the next start.
    pub fn move_in(&self, apps: &[App], first: bool, done: &mut BTreeSet<String>, save: &dyn Fn(&BTreeSet<String>) -> Result<()>) -> Result<bool> {
        let mut whole = true;
        for r in self.rules(apps, false)? {
            let key = format!("{} {}", r.id, r.from);
            if done.contains(&key) {
                continue;
            }
            match self.one_in(&r, first, self.runs(apps, &r.id)) {
                Ok(None) => {}
                Ok(Some(said)) => {
                    (self.say)(said);
                    done.insert(key);
                    (self.before_write)();
                    save(done)?;
                }
                // one app must not keep the others from theirs
                Err(e) => {
                    whole = false;
                    (self.say)(format!("~/{} could not be copied to {}: {e}", r.from, r.id));
                }
            }
        }
        Ok(whole)
    }

    fn one_in(&self, r: &Rule, first: bool, runs: bool) -> Result<Option<String>> {
        let Some((d, n)) = parent(&self.home, &r.from)? else { return Ok(None) };
        let parts = Self::parts(&d, &n)?;
        if parts.is_empty() {
            return Ok(None);
        }
        let inside = r.inside();
        if parent(&self.home, &inside)?.is_none() && self.leads_out(&inside)? {
            return Ok(None);
        }
        if runs {
            return Err(Error::other("the app is open"));
        }
        (self.before_write)();
        let to = make(&self.home, inside.rsplit_once('/').unwrap().0)?;
        let there = kind(&to, &cstr(&n_of(&inside))?)?;
        if there.is_some() && !first {
            return Ok(Some(format!("{} has data of its own already; the older data stays in ~/{}", r.id, r.from)));
        }
        let main = n_of(&inside);
        // helpers without their database are left from a copy that was cut short, or belong to the one that goes
        for old in WITH.iter().map(|w| format!("{main}{w}")).chain([main.clone()]) {
            if kind(&to, &cstr(&old)?)?.is_some() {
                self.aside(&to, &old, &inside)?;
            }
        }
        for p in &parts {
            let name = p.replacen(&n, &main, 1);
            let part = cstr(&format!(".anathema-part-{name}"))?;
            (self.before_write)();
            remove(&to, &part)?;
            copy(&d, &cstr(p)?, &to, &part)?;
            (self.before_write)();
            rename_new(&to, &part, &to, &cstr(&name)?)?;
        }
        to.sync_all()?;
        Ok(Some(format!("~/{} copied to {}", r.from, r.id)))
    }

    /// Whether a link is on the way to `path`.
    fn leads_out(&self, path: &str) -> Result<bool> {
        let mut at = self.home.try_clone()?;
        for n in path.split('/') {
            let c = cstr(n)?;
            match kind(&at, &c)? {
                None => return Ok(false),
                Some(Kind::Dir) => at = open_at(&at, &c, way_flags(), 0)?,
                Some(_) => return Ok(true),
            }
        }
        Ok(false)
    }

    /// Back to a version without boxes: what lies in them goes to where that version's apps look. True: all done.
    pub fn move_out(&self, apps: &[App]) -> Result<bool> {
        let mut whole = true;
        for r in self.rules(apps, true)? {
            match self.one_out(&r, self.runs(apps, &r.id)) {
                Ok(None) => {}
                Ok(Some(said)) => (self.say)(said),
                Err(e) => {
                    whole = false;
                    (self.say)(format!("what {} saved could not be brought back to ~/{}: {e}", r.id, r.from));
                }
            }
        }
        Ok(whole)
    }

    fn one_out(&self, r: &Rule, runs: bool) -> Result<Option<String>> {
        // a folder of its own for each thing on its way, so that a cut shows how far it came
        let way = BACK.map(|b| format!("{KEPT}/{}/{b} {} {}", self.version, r.id, r.from.replace('/', ":")));
        let main = n_of(&r.from);
        let on_the_way = |i: usize| -> Result<Option<File>> {
            match walk(&self.home, &way[i]) {
                Ok(d) => Ok(Some(d)),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            }
        };
        let step = |i: usize| -> Result<()> {
            let (d, a) = parent(&self.home, &way[i])?.ok_or(ErrorKind::NotFound)?;
            (self.before_write)();
            rename_new(&d, &cstr(&a)?, &d, &cstr(&n_of(&way[i + 1]))?)
        };
        if on_the_way(1)?.is_none() && on_the_way(2)?.is_none() {
            let inside = parent(&self.home, &r.inside())?;
            let parts = match &inside {
                Some((d, n)) => Self::parts(d, n)?,
                None => Vec::new(),
            };
            let begun = on_the_way(0)?;
            if parts.is_empty() && begun.is_none() {
                return Ok(None);
            }
            if runs {
                return Err(Error::other("the app is open"));
            }
            if let (Some((d, bn)), None) = (&inside, &begun) {
                if let Some((o, on)) = parent(&self.home, &r.from)? {
                    // some of Apple's apps (Calendar, Contacts) keep their settings outside also in a box: the newer ones count
                    if r.from == settings_of(&r.id) {
                        if let (Some(i), Some(x)) = (stat(d, &cstr(bn)?)?, stat(&o, &cstr(&on)?)?) {
                            if (x.st_mtime, x.st_mtime_nsec) > (i.st_mtime, i.st_mtime_nsec) {
                                self.aside(d, bn, &r.inside())?;
                                return Ok(None);
                            }
                        }
                    }
                    let outside = Self::parts(&o, &on)?;
                    let mut equal = outside.len() == parts.len();
                    for (a, b) in parts.iter().zip(&outside) {
                        equal = equal && same(d, &cstr(a)?, &o, &cstr(b)?)?;
                    }
                    if equal {
                        // only our copy; without it the next update makes a new one. The database first: without it the rest is nothing
                        for p in parts.iter().rev() {
                            (self.before_write)();
                            remove(d, &cstr(p)?)?;
                        }
                        return Ok(None);
                    }
                }
            }
            (self.before_write)();
            let hold = make(&self.home, &way[0])?;
            if let Some((d, n)) = &inside {
                for p in &parts {
                    (self.before_write)();
                    rename_new(d, &cstr(p)?, &hold, &cstr(&p.replacen(n.as_str(), &main, 1))?)?;
                }
            }
            step(0)?;
        }
        if on_the_way(1)?.is_some() {
            if let Some((d, n)) = parent(&self.home, &r.from)? {
                for old in WITH.iter().map(|w| format!("{n}{w}")).chain([n.clone()]) {
                    if kind(&d, &cstr(&old)?)?.is_some() {
                        self.aside(&d, &old, &r.from)?;
                    }
                }
            }
            step(1)?;
        }
        let hold = on_the_way(2)?.ok_or(ErrorKind::NotFound)?;
        (self.before_write)();
        let to = match r.from.rsplit_once('/') {
            Some((d, _)) => make(&self.home, d)?,
            None => self.home.try_clone()?,
        };
        let mut left = names(&hold)?;
        left.sort_by_key(|n| n.to_str() == Ok(&main));
        for p in left {
            (self.before_write)();
            rename_new(&hold, &p, &to, &p)?;
        }
        to.sync_all()?;
        let (d, n) = parent(&self.home, &way[2])?.ok_or(ErrorKind::NotFound)?;
        (self.before_write)();
        remove(&d, &cstr(&n)?)?;
        Ok(Some(format!("what {} saved is in ~/{} again", r.id, r.from)))
    }
}

fn n_of(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).into()
}
