//! `firmware`: the files a Wi-Fi card, a Bluetooth controller or an NVIDIA card needs from its maker. data/firmware.json has
//! names, sizes, hashes and cards; the kexts are built with the same list (tools/m27/kext/shared) and take nothing else.
//!
//! Every installer drive carries them in one file, unchanged and with the makers' licences (tools/m27/gui/image/firmware-file.py):
//! Wi-Fi firmware can't be fetched over the Wi-Fi it is for. `--from` takes them from there, and asks a server only for what the
//! file can't give (`--offline`: asks none): linux-firmware's, or for NVIDIA's the maker's driver package. `build` then puts what
//! lies in CACHE/firmware onto the volume, and the whole file too ([`KEPT`]), for a card that is put in later.

use crate::{default_cache, ev, kexts, package, Args};
use anathema_media::{download, hash, http};
use anyhow::{anyhow, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::io::{BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const LIST: &str = include_str!("../data/firmware.json");
/// Where an installation keeps the drive's firmware file, and the file's name there and on the drive.
pub const KEPT: &str = "/Library/Anathema/Firmware";
pub const FILE: &str = "macos.firmware";
/// Beside [`FILE`]: the licences and notices of everything in it, as one text for a person to read.
pub const TEXTS: &str = "macos.firmware.txt";

fn open_file(path: &Path) -> std::io::Result<anathema_mediapack::firmware::Files<fs::File>> {
    let f = fs::File::open(path)?;
    let room = f.metadata()?.len();
    anathema_mediapack::firmware::Files::open(f, 0, room)
}

/// Goes with the files; the one in the package has to be the same, byte for byte.
const NVIDIA_LICENCE: &str = include_str!("../data/NVIDIA-Driver-License.txt");

struct List(Value);

impl List {
    fn ours() -> Self {
        List(serde_json::from_str(LIST).expect("data/firmware.json, checked by the tests"))
    }
    fn rows(&self, k: &str) -> impl Iterator<Item = &Value> {
        self.0[k].as_array().into_iter().flatten()
    }
    fn file(&self, name: &str) -> &Value {
        self.rows("files").find(|f| f["file"] == name).expect("checked by the tests")
    }
    /// where a licence's files go on the volume
    fn dir<'a>(&'a self, licence: &'a Value) -> &'a str {
        licence["dir"].as_str().unwrap_or(s(&self.0, "dir"))
    }
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

/// One maker's licence and the files under it that are wanted.
struct Want<'a> {
    licence: &'a Value,
    files: Vec<&'a Value>,
    cards: Vec<String>,
}

pub use anathema_firmware::takes;
use anathema_firmware::notices;

/// What the PC has: (vendor, device) of its PCI cards; (vendor, product, a Bluetooth controller) of its USB devices.
#[derive(Default)]
struct Pc {
    pci: Vec<(u16, u16)>,
    usb: Vec<(u16, u16, bool)>,
}

impl Pc {
    /// The ids of the PC a row of the list means. A range of USB ids is a maker's whole number space, card readers and all.
    fn have(&self, row: &Value) -> Vec<String> {
        let any = |k: &str, v: u16, d: u16, ranges: bool| rules(row, k).any(|r| (ranges || !r.contains('-')) && takes(r, v, d));
        let pci = self.pci.iter().filter(|(v, d)| any("pci", *v, *d, true)).map(|(v, d)| (v, d));
        let usb = self.usb.iter().filter(|(v, d, bluetooth)| any("usb", *v, *d, *bluetooth)).map(|(v, d, _)| (v, d));
        pci.chain(usb).map(|(v, d)| format!("{v:04x}:{d:04x}")).collect()
    }
}

fn rules<'a>(row: &'a Value, k: &str) -> impl Iterator<Item = &'a str> {
    row[k].as_array().into_iter().flatten().filter_map(Value::as_str)
}

/// What the cards need, by licence. None: a PC that can't be asked, or a stick for another one: every card.
fn wanted<'a>(l: &'a List, pc: Option<&Pc>, driver: &dyn Fn(&str) -> bool) -> Vec<Want<'a>> {
    let mut names = BTreeSet::new();
    let mut cards = Vec::new();
    for c in l.rows("cards").filter(|c| c["on"] != false && c["kexts"].as_array().into_iter().flatten().filter_map(Value::as_str).any(driver)) {
        let here: Vec<String> = match pc {
            Some(p) => p.have(c),
            None => rules(c, "pci").chain(rules(c, "usb")).map(str::to_string).collect(),
        };
        if !here.is_empty() {
            let files: Vec<&str> = c["files"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            names.extend(files.iter().copied());
            cards.push((here, files));
        }
    }
    l.rows("licences")
        .filter_map(|licence| {
            let files: Vec<&Value> = names.iter().map(|n| l.file(n)).filter(|f| f["licence"] == licence["name"]).collect();
            let mine = cards.iter().filter(|(_, fs)| fs.iter().any(|n| files.iter().any(|f| f["file"] == **n)));
            let cards = mine.flat_map(|(ids, _)| ids.clone()).collect();
            (!files.is_empty()).then_some(Want { licence, files, cards })
        })
        .collect()
}

/// The driver whose files an installation takes for every PC: an adapter is often bought later, and all of them are 23 MB.
const BLUETOOTH: &str = "AnathemaBTFirmware";

/// All Bluetooth files that `want` doesn't have yet, after it, into `d`. No card here asks for them: nothing of it fails
/// the run or counts as missing on the drive, and whatever can't be had is said once.
fn spares(l: &List, d: &Path, want: &[Want], driver: &dyn Fn(&str) -> bool, stick: Option<Stick>) {
    let mut all = wanted(l, None, &|k| k == BLUETOOTH && driver(k));
    for w in &mut all {
        w.files.retain(|f| !want.iter().any(|x| x.files.iter().any(|g| g["file"] == f["file"])));
    }
    let mut failed = None;
    for w in all.iter().filter(|w| !w.files.is_empty()) {
        if let Err(e) = take(l, d, std::slice::from_ref(w), stick) {
            failed.get_or_insert(e);
        }
    }
    if let Some(e) = failed {
        ev::warn(format!("not all Bluetooth firmware for an adapter plugged in later is here, the app offers it then: {e:#}"));
    }
}

/// The PC's Wi-Fi cards, for the log. The native driver goes into every collection, also without a card: one that is put in
/// later has a driver then, and the app offers its firmware (it asks only for drivers macOS came with).
pub fn wifi_cards(pci: Option<&[(u16, u16)]>) -> String {
    let Some(pci) = pci.filter(|p| !p.is_empty()) else {
        return "Wi-Fi: driver included, the cards of the PC this is for are not known here".into();
    };
    // by the cards, not by the files to fetch: Atheros's need none
    let l = List::ours();
    let ids: Vec<&str> = l
        .rows("cards")
        .filter(|c| c["on"] != false && c["kexts"].as_array().into_iter().flatten().any(|k| k == "AnxWiFi80211"))
        .flat_map(|c| c["pci"].as_array().into_iter().flatten().filter_map(Value::as_str))
        .collect();
    let cards: Vec<String> = pci.iter().filter(|(v, d)| ids.iter().any(|i| takes(i, *v, *d))).map(|(v, d)| format!("{v:04x}:{d:04x}")).collect();
    if cards.is_empty() {
        return "Wi-Fi: driver included, no supported card in this PC now".into();
    }
    format!("Wi-Fi: driver included, for card {}", cards.join(", "))
}

/// The makers' packages some of these files are in.
fn packages_of<'a>(l: &'a List, files: &[&Value]) -> Vec<&'a Value> {
    l.rows("packages").filter(|p| files.iter().any(|f| f["package"] == p["name"])).collect()
}

pub fn dir(cache: &Path) -> PathBuf {
    cache.join("firmware")
}

/// Bytes by their SHA-256, from the firmware file.
#[derive(Clone, Copy)]
struct Stick<'a> {
    read: &'a dyn Fn(&str) -> Result<Vec<u8>>,
    /// no server is asked for what the file can't give
    offline: bool,
}

/// The first file of `w` this drive can't give. None of them is of use without its licence.
fn not_on_stick(w: &Want, stick: Stick) -> Option<anyhow::Error> {
    let texts = Some(w.licence).filter(|l| l["embedded"] != true).into_iter().chain(notices(w.licence, &w.files));
    texts.chain(w.files.iter().copied()).find_map(|f| (stick.read)(s(f, "sha256")).with_context(|| place(f).to_string()).err())
}

/// The path at linux-firmware, or the name of a file out of a package.
fn place(f: &Value) -> &str {
    f["path"].as_str().unwrap_or(s(f, "file"))
}

fn save(target: &Path, b: &[u8]) -> Result<()> {
    let part = target.with_extension("part");
    fs::write(&part, b).and_then(|()| fs::rename(&part, target)).with_context(|| target.display().to_string())
}

/// linux-firmware's file `path`, from the first place that has it with the right hash. The largest is 7.5 MB: whole or not
/// at all, no part files.
fn get(l: &List, path: &str, target: &Path, sha256: &str, stick: Option<Stick>) -> Result<()> {
    if target.is_file() && hash::sha256(&fs::read(target)?) == sha256 {
        return Ok(());
    }
    if let Some(stick) = stick {
        match (stick.read)(sha256) {
            Ok(b) => return save(target, &b),
            Err(e) if stick.offline => return Err(e),
            Err(e) => ev::warn(format!("{path} is not taken from the firmware file ({e:#}): downloading it")),
        }
    }
    let client = http::client()?;
    let mut last = anyhow!("no source in the list");
    for base in l.rows("sources").filter_map(Value::as_str) {
        let url = base.replace("%s", path);
        match http::get_bytes(&client, &url) {
            Ok(b) if hash::sha256(&b) == sha256 => return save(target, &b),
            Ok(_) => last = anyhow!("{url} is not the file this version was made with"),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn whole(d: &Path, f: &Value) -> bool {
    fs::read(d.join(s(f, "file"))).is_ok_and(|b| hash::sha256(&b) == s(f, "sha256"))
}

/// The wanted files out of a maker's package, which is fetched whole, checked and deleted again.
fn unpack(p: &Value, licence: &Value, files: &[&Value], d: &Path) -> Result<()> {
    if files.iter().all(|f| whole(d, f)) {
        return Ok(());
    }
    let run = d.join(s(p, "file"));
    let mut last = anyhow!("no source in the list");
    let mut there = false;
    for url in p["sources"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let mut prog = ev::Progress::new("bytes");
        match download::download_verified(url, &run, p["size"].as_u64().unwrap_or(0), s(p, "sha256"), &mut |x, y| prog.at(x, y)) {
            Ok(()) => {
                there = true;
                break;
            }
            Err(e) => last = e,
        }
    }
    if !there {
        return Err(last.context(format!("the package {}", s(p, "file"))));
    }
    take_out(&run, p, licence, files, d)?;
    fs::remove_file(&run)?;
    Ok(())
}

fn take_out(run: &Path, p: &Value, licence: &Value, files: &[&Value], d: &Path) -> Result<()> {
    ev::log(format!("unpacking {} files of {}", files.len(), s(p, "file")));
    let mut f = fs::File::open(run)?;
    f.seek(SeekFrom::Start(p["payload"].as_u64().context("no payload offset")?))?;
    let text = fs::metadata(d.join(s(licence, "name")))?.len();
    let mut want: Vec<(&str, u64)> = files.iter().map(|f| (s(f, "member"), f["size"].as_u64().unwrap_or(0))).collect();
    want.push(("LICENSE", text));
    // nothing gets its name before the licence inside the package was found to be the pinned one
    let mut parts = Vec::new();
    let mut same = false;
    let r = package::members(BufReader::with_capacity(1 << 20, f), &want, |member, b| {
        if member == "LICENSE" {
            same = hash::sha256(&b) == s(licence, "sha256");
            ensure!(same, "the licence in the package is not the pinned one");
            return Ok(());
        }
        let f = files.iter().find(|f| f["member"] == member).context("not asked for")?;
        ensure!(hash::sha256(&b) == s(f, "sha256"), "{member} in the package is not the pinned file");
        let part = d.join(format!("{}.part", s(f, "file")));
        fs::write(&part, b)?;
        parts.push((part, d.join(s(f, "file"))));
        Ok(())
    });
    if r.is_err() || !same {
        for (part, _) in &parts {
            let _ = fs::remove_file(part);
        }
        return r.and_then(|()| Err(anyhow!("the package has no licence in it")));
    }
    for (part, name) in parts {
        fs::rename(part, name)?;
    }
    Ok(())
}

pub fn run(a: &Args) -> Result<i32> {
    let d = dir(&a.path("cache").unwrap_or_else(default_cache));
    let pc = if a.flag("all") {
        None
    } else {
        let pci = crate::check::pci().context("this system can't list its PCI cards: --all takes the firmware of every card")?;
        Some(Pc { pci, usb: crate::check::usb() })
    };
    let assets = crate::build::assets_dir(a)?;
    let there = |k: &str| kexts::linkable().any(|x| x.name == k) && kexts::has(&assets, k);
    let Some(from) = a.path("from") else {
        return fetch(&List::ours(), &d, pc.as_ref(), &there, None);
    };
    let files = open_file(&from);
    keep(&d, &from, files.is_ok());
    let read = |sha: &str| -> Result<Vec<u8>> {
        let f = files.as_ref().map_err(|e| anyhow!("{e}"))?;
        Ok(f.read(&anathema_mediapack::unhex(sha).context("a bad SHA-256 in the list")?)?)
    };
    fetch(&List::ours(), &d, pc.as_ref(), &there, Some(Stick { read: &read, offline: a.flag("offline") }))
}

/// The whole file goes along to the volume, whatever this PC's cards are. It never fails the run.
fn keep(d: &Path, from: &Path, good: bool) {
    let to = d.join(FILE);
    let r = fs::create_dir_all(d).and_then(|()| match good {
        true => fs::copy(from, to.with_extension("part")).and_then(|_| fs::rename(to.with_extension("part"), &to)),
        false => Ok(()),
    });
    let texts = from.with_file_name(TEXTS);
    if good && texts.is_file() {
        if let Err(e) = fs::copy(&texts, d.join(TEXTS)) {
            ev::warn(format!("the licences of the firmware file are not kept: {e}"));
        }
    }
    match r {
        Ok(()) if good => ev::log(format!("the firmware file is kept for the installed system, in {KEPT}")),
        Ok(()) => ev::warn(format!("{}: no firmware files can be read here", from.display())),
        Err(e) => ev::warn(format!("the firmware file is not kept for the installed system: {e}")),
    }
}

/// `stick`: the firmware file. Offline, what it can't give is said in a `firmware-missing` event and is no failure.
fn fetch(l: &List, d: &Path, pc: Option<&Pc>, driver: &dyn Fn(&str) -> bool, stick: Option<Stick>) -> Result<i32> {
    let mut want = wanted(l, pc, driver);
    if let Some(stick) = stick.filter(|s| s.offline) {
        want.retain(|w| {
            let why = not_on_stick(w, stick);
            if let Some(e) = &why {
                let package = w.files.iter().any(|f| !f["package"].is_null());
                ev::log(format!("the firmware for {} is not in the firmware file: {e:#}", w.cards.join(", ")));
                ev::emit(json!({"event": "firmware-missing", "name": s(w.licence, "name"), "cards": w.cards, "package": package}));
            }
            why.is_none()
        });
    }
    if want.is_empty() {
        ev::log("no card of this PC needs a firmware file");
    } else {
        take(l, d, &want, stick)?;
    }
    if pc.is_some() {
        spares(l, d, &want, driver, stick);
    }
    Ok(0)
}

/// Puts the files of `want` into `d`, each maker's licence first.
fn take(l: &List, d: &Path, want: &[Want], stick: Option<Stick>) -> Result<()> {
    fs::create_dir_all(d)?;
    for w in want {
        let (name, sha) = (s(w.licence, "name"), s(w.licence, "sha256"));
        let file = d.join(name);
        if w.licence["embedded"] == true {
            ensure!(hash::sha256(NVIDIA_LICENCE.as_bytes()) == sha, "{name} in this program is not the pinned text");
            fs::write(&file, NVIDIA_LICENCE)?;
        } else {
            get(l, s(w.licence, "path"), &file, sha, stick).with_context(|| format!("the licence {name}"))?;
        }
        for n in notices(w.licence, &w.files) {
            get(l, s(n, "path"), &d.join(s(n, "path").replace('/', "-")), s(n, "sha256"), stick)?;
        }
        // a maker's package is large: only for what the firmware file doesn't have
        let mut left = Vec::new();
        for f in w.files.iter().copied().filter(|f| !f["package"].is_null() && !whole(d, f)) {
            match stick.and_then(|k| (k.read)(s(f, "sha256")).ok()) {
                Some(b) => save(&d.join(s(f, "file")), &b)?,
                None => left.push(f),
            }
        }
        ensure!(left.is_empty() || !stick.is_some_and(|k| k.offline), "{} is not in the firmware file", left.first().map_or("", |f| place(f)));
        for p in packages_of(l, &left) {
            let files: Vec<&Value> = left.iter().copied().filter(|f| f["package"] == p["name"]).collect();
            unpack(p, w.licence, &files, d)?;
        }
        let single = || w.files.iter().filter(|f| f["package"].is_null());
        let bytes: u64 = single().filter_map(|f| f["size"].as_u64()).sum();
        let (mut prog, mut done) = (ev::Progress::new("bytes"), 0);
        for f in single() {
            get(l, s(f, "path"), &d.join(s(f, "file")), s(f, "sha256"), stick).with_context(|| format!("the firmware {}", s(f, "file")))?;
            done += f["size"].as_u64().unwrap_or(0);
            prog.at(done, bytes);
        }
        ev::log(format!("{} firmware files of {name} are here", w.files.len()));
    }
    Ok(())
}

/// A macOS that runs already, and the cards of its PC. Installed without a connection, it can lack their firmware.
pub struct Installed<'a> {
    list: List,
    pc: Pc,
    /// Whether this macOS has the kext of that name: firmware for a driver that isn't there helps nobody.
    driver: &'a dyn Fn(&str) -> bool,
    root: PathBuf,
    /// the firmware file the installation kept
    from: Option<PathBuf>,
}

/// What the cards of one licence lack.
pub struct Lack {
    /// SHA-256 of the licence and of each missing file
    pub licence: String,
    pub files: Vec<String>,
    /// what is downloaded, and the room it needs: the package, its files taken out, and the same files in their folder
    pub bytes: u64,
    pub room: u64,
}

impl<'a> Installed<'a> {
    /// `usb`: with whether it is a Bluetooth controller.
    pub fn new(pci: Vec<(u16, u16)>, usb: Vec<(u16, u16, bool)>, driver: &'a dyn Fn(&str) -> bool) -> Self {
        Installed { list: List::ours(), pc: Pc { pci, usb }, driver, root: "/".into(), from: None }
    }

    /// For tests: another list, another volume.
    pub fn with(mut self, list: Value, root: &Path) -> Self {
        (self.list, self.root) = (List(list), root.into());
        self
    }

    /// Take what is in this file from there; only the rest is downloaded.
    pub fn from_file(mut self, path: PathBuf) -> Self {
        self.from = path.is_file().then_some(path);
        self
    }

    /// The wanted files that are not in their folder as the list has them. One nobody here may read counts as there.
    fn want(&self) -> Vec<Want<'_>> {
        let mut want = wanted(&self.list, Some(&self.pc), self.driver);
        for w in &mut want {
            let dir = self.root.join(self.list.dir(w.licence).trim_start_matches('/'));
            w.files.retain(|f| match fs::read(dir.join(s(f, "file"))) {
                Ok(b) => hash::sha256(&b) != s(f, "sha256"),
                Err(e) => e.kind() != std::io::ErrorKind::PermissionDenied,
            });
        }
        want.retain(|w| !w.files.is_empty());
        want
    }

    pub fn lacks(&self) -> Vec<Lack> {
        let file = self.from.as_deref().and_then(|p| open_file(p).ok());
        let here: BTreeSet<[u8; 32]> = file.iter().flat_map(|f| f.list().copied()).collect();
        let of = |w: Want| {
            let size = |f: &Value| f["size"].as_u64().unwrap_or(0);
            let files: u64 = w.files.iter().map(|f| size(f)).sum();
            let not_here: Vec<&Value> = w.files.iter().copied().filter(|f| !anathema_mediapack::unhex(s(f, "sha256")).is_some_and(|h| here.contains(&h))).collect();
            let packages: u64 = packages_of(&self.list, &not_here).into_iter().map(size).sum();
            let single: u64 = not_here.iter().filter(|f| f["package"].is_null()).map(|f| size(f)).sum();
            let files_of = w.files.iter().map(|f| s(f, "sha256").to_string()).collect();
            Lack { licence: s(w.licence, "sha256").into(), files: files_of, bytes: packages + single, room: packages + 2 * files }
        };
        self.want().into_iter().map(of).collect()
    }

    /// Gets what is missing under the licences `of` (their SHA-256): the files to add, with the licence and notices of each
    /// maker. `offline`: no server is asked.
    pub fn fetch(&self, cache: &Path, of: &[&str], offline: bool) -> Result<Vec<PathBuf>> {
        let (d, mut want) = (dir(cache), self.want());
        want.retain(|w| of.contains(&s(w.licence, "sha256")));
        if want.is_empty() {
            return Ok(Vec::new());
        }
        let file = self.from.as_deref().map(open_file);
        let read = |sha: &str| -> Result<Vec<u8>> {
            let f = file.as_ref().context("no file")?.as_ref().map_err(|e| anyhow!("{e}"))?;
            Ok(f.read(&anathema_mediapack::unhex(sha).context("a bad SHA-256 in the list")?)?)
        };
        let stick = file.is_some().then_some(Stick { read: &read, offline });
        ensure!(stick.is_some() || !offline, "no firmware file to take them from");
        take(&self.list, &d, &want, stick)?;
        let mut out = Vec::new();
        for w in &want {
            out.push(d.join(s(w.licence, "name")));
            out.extend(notices(w.licence, &w.files).map(|n| d.join(s(n, "path").replace('/', "-"))));
            out.extend(w.files.iter().map(|f| d.join(s(f, "file"))));
        }
        Ok(out)
    }
}

/// The files in CACHE/firmware that go onto the volume, with their folder there: right by hash, and only with their
/// licence. The notices go along.
fn ready(l: &List, d: &Path) -> Vec<(String, Vec<PathBuf>)> {
    let mut out: Vec<(String, Vec<PathBuf>)> = Vec::new();
    for licence in l.rows("licences").filter(|x| fs::read(d.join(s(x, "name"))).is_ok_and(|b| hash::sha256(&b) == s(x, "sha256"))) {
        let mut files: Vec<PathBuf> = l.rows("files").filter(|f| f["licence"] == licence["name"] && whole(d, f)).map(|f| d.join(s(f, "file"))).collect();
        if files.is_empty() {
            continue;
        }
        let good = |p: PathBuf, sha: &str| fs::read(&p).is_ok_and(|b| hash::sha256(&b) == sha).then_some(p);
        files.push(d.join(s(licence, "name")));
        for n in licence["notices"].as_array().into_iter().flatten() {
            files.extend(good(d.join(s(n, "path").replace('/', "-")), s(n, "sha256")));
        }
        match out.iter_mut().find(|(dir, _)| dir == l.dir(licence)) {
            Some((_, all)) => all.extend(files),
            None => out.push((l.dir(licence).to_string(), files)),
        }
    }
    out
}

/// For the stamp of the step that makes the volume's files.
pub fn stamp(cache: &Path) -> String {
    all(cache).iter().flat_map(|(_, f)| f).filter_map(|p| p.file_name()).map(|n| format!(" {}", n.to_string_lossy())).collect()
}

/// For root-apply: PAY/firmware/N/files, and the folder they go to in PAY/firmware/N/dir.
pub fn payload(pay: &Path, cache: &Path) -> Result<()> {
    put(pay, &all(cache))
}

/// [`ready`], and the kept firmware file.
fn all(cache: &Path) -> Vec<(String, Vec<PathBuf>)> {
    let d = dir(cache);
    let mut out = ready(&List::ours(), &d);
    let kept: Vec<PathBuf> = [FILE, TEXTS].iter().map(|n| d.join(n)).filter(|f| f.is_file()).collect();
    out.extend(Some(kept).filter(|f| !f.is_empty()).map(|f| (KEPT.to_string(), f)));
    out
}

fn put(pay: &Path, ready: &[(String, Vec<PathBuf>)]) -> Result<()> {
    let _ = fs::remove_dir_all(pay.join("firmware"));
    for (n, (to, files)) in ready.iter().enumerate() {
        let f = pay.join("firmware").join(n.to_string());
        fs::create_dir_all(f.join("files"))?;
        fs::write(f.join("dir"), to)?;
        for p in files {
            fs::copy(p, f.join("files").join(p.file_name().context("no name")?)).with_context(|| p.display().to_string())?;
        }
        ev::log(format!("{} firmware files and licences go to {to}", files.len()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(w: &[Want]) -> Vec<String> {
        w.iter().flat_map(|w| w.files.iter().map(|f| s(f, "file").to_string())).collect()
    }

    fn pci(cards: &[(u16, u16)]) -> Pc {
        Pc { pci: cards.to_vec(), ..Pc::default() }
    }

    /// Bluetooth: Intel's by its id, Realtek's by its class or by the id another maker gave it, and no other USB device.
    /// A list of its own, so that a drive with these very bytes can be made.
    #[test]
    fn an_installation_takes_all_bluetooth_files_whatever_is_plugged_in() {
        let sha = |t: &str| hash::sha256(t.as_bytes());
        let file = |n: &str, licence: &str| json!({"file": n, "path": n, "sha256": sha(n), "size": n.len(), "licence": licence});
        let l = List(json!({
            "licences": [{"name": "LA", "path": "LA", "sha256": sha("LA")}, {"name": "LB", "path": "LB", "sha256": sha("LB")}, {"name": "LW", "path": "LW", "sha256": sha("LW")}],
            "files": [file("a", "LA"), file("b", "LB"), file("w", "LW")],
            "cards": [{"kexts": [BLUETOOTH], "usb": ["1111:0001"], "files": ["a"]}, {"kexts": [BLUETOOTH], "usb": ["1111:0002"], "files": ["b"]},
                      {"kexts": ["AnxWiFi80211"], "pci": ["2222:0001"], "files": ["w"]}],
        }));
        let t = std::env::temp_dir().join(format!("anx-fw-spares-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let run = |name: &str, pc: Option<&Pc>, gone: &str, kext: bool| {
            let d = t.join(name);
            let read = |h: &str| ["LA", "LB", "LW", "a", "b", "w"].into_iter().find(|n| sha(n) == h && *n != gone).map(|n| n.as_bytes().to_vec()).context("not on the drive");
            assert_eq!(fetch(&l, &d, pc, &|k| kext || k != BLUETOOTH, Some(Stick { read: &read, offline: true })).unwrap(), 0);
            ["LA", "LB", "LW", "a", "b", "w"].into_iter().filter(|n| d.join(n).is_file()).collect::<Vec<_>>()
        };
        let none = Pc::default();
        assert_eq!(run("none", Some(&none), "", true), ["LA", "LB", "a", "b"]);
        let both = Pc { pci: vec![(0x2222, 1)], usb: vec![(0x1111, 1, true)] };
        assert_eq!(run("cards", Some(&both), "", true), ["LA", "LB", "LW", "a", "b", "w"]);
        // one the drive lacks: the installation goes on, the others are there
        let without_b = run("lacks", Some(&none), "b", true);
        assert!(without_b.contains(&"a") && !without_b.contains(&"b"), "{without_b:?}");
        assert!(run("no kext", Some(&none), "", false).is_empty(), "no driver for them in this installation");
        fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn a_pc_gets_the_files_of_its_bluetooth_controller() {
        let l = List::ours();
        let usb = |u: &[(u16, u16, bool)]| names(&wanted(&l, Some(&Pc { usb: u.to_vec(), ..Pc::default() }), &|_| true));
        assert!(usb(&[(0x0bda, 0x0129, false), (0x0a12, 0x0001, true), (0x046d, 0xc52b, false)]).is_empty(), "a card reader, CSR, a mouse");
        let mediatek = usb(&[(0x0e8d, 0x0616, true)]);
        assert!(mediatek.contains(&"BT_RAM_CODE_MT7922_1_1_hdr.bin".to_string()) && mediatek.iter().all(|f| f.starts_with("BT_RAM_CODE_MT79")), "{mediatek:?}");
        assert_eq!(usb(&[(0x0489, 0xe0d8, false)]), mediatek, "a card maker's own number");
        assert!(usb(&[(0x0e8d, 0x7961, false)]).is_empty(), "MediaTek without Bluetooth");
        let ax200 = usb(&[(0x8087, 0x0029, true)]);
        assert!(ax200.contains(&"ibt-20-1-3.sfi".to_string()) && ax200.iter().all(|f| f.starts_with("ibt-1") || f.starts_with("ibt-2")), "{ax200:?}");
        let ax210 = usb(&[(0x8087, 0x0032, false)]);
        assert!(ax210.contains(&"ibt-0041-0041.sfi".to_string()) && !ax210.iter().any(|f| ax200.contains(f)), "{ax210:?}");
        let realtek = usb(&[(0x0bda, 0xb85b, true)]);
        assert!(realtek.contains(&"rtl8852bu_fw.bin".to_string()) && realtek.iter().all(|f| f.starts_with("rtl")), "{realtek:?}");
        assert_eq!(usb(&[(0x2357, 0x0604, true)]), realtek);
        // the same numbers on the PCI bus are something else
        assert!(wanted(&l, Some(&pci(&[(0x8087, 0x0029), (0x0bda, 0xb85b)])), &|_| true).is_empty());
        // these need a loader or a key the driver does not have
        assert!(!l.rows("files").any(|f| s(f, "file").contains("-iml") || s(f, "file") == "ibt-0190-0291.sfi"));
    }

    #[test]
    fn a_pc_gets_the_files_of_its_own_cards() {
        let l = List::ours();
        assert!(wanted(&l, Some(&pci(&[(0x8086, 0x15bc), (0x10ec, 0x8168)])), &|_| true).is_empty());
        let w = wanted(&l, Some(&pci(&[(0x8086, 0x15bc), (0x8086, 0x2723)])), &|_| true);
        assert_eq!(names(&w), ["iwlwifi-cc-a0-77.ucode"]);
        assert_eq!((s(w[0].licence, "name"), w[0].cards.as_slice()), ("LICENCE.iwlwifi_firmware", &["8086:2723".to_string()][..]));
        assert!(wanted(&l, Some(&pci(&[(0x8086, 0x2723)])), &|k| k == "NVClean").is_empty(), "no Wi-Fi driver, no files");
        let two = wanted(&l, Some(&pci(&[(0x14c3, 0x0616), (0x8086, 0x2723)])), &|_| true);
        assert_eq!(two.len(), 2, "two makers, two licences");
        assert_eq!(names(&wanted(&l, Some(&pci(&[(0x17cb, 0x1103)])), &|_| true)).len(), 4, "Qualcomm's: image, board data, rules");
        // Realtek's RTL8852CE and RTL8852AE, and their sisters, which no driver of ours takes: nothing is fetched for nothing
        let rtl = wanted(&l, Some(&pci(&[(0x10ec, 0xc852)])), &|_| true);
        assert_eq!((names(&rtl), s(rtl[0].licence, "name")), (vec!["rtw8852c_fw-2.bin".to_string()], "LICENCE.rtlwifi_firmware.txt"));
        for id in [0x8852, 0xa85a] {
            assert_eq!(names(&wanted(&l, Some(&pci(&[(0x10ec, id)])), &|_| true)), vec!["rtw8852a_fw-1.bin".to_string()], "{id:x}");
        }
        assert!(wanted(&l, Some(&pci(&[(0x10ec, 0xb852), (0x10ec, 0xb851), (0x10ec, 0x8922)])), &|_| true).is_empty());
        // the older ones have a file each and the same licence; Atheros's cards need none
        for (id, file) in [(0xb821, "rtw8821c_fw.bin"), (0xc821, "rtw8821c_fw.bin"), (0xb822, "rtw8822b_fw.bin"), (0xc822, "rtw8822c_fw.bin"), (0xc82f, "rtw8822c_fw.bin"), (0xd723, "rtw8723d_fw.bin"), (0xb723, "rtl8723befw_36.bin")] {
            let rtl = wanted(&l, Some(&pci(&[(0x10ec, id)])), &|_| true);
            assert_eq!((names(&rtl), s(rtl[0].licence, "name")), (vec![file.to_string()], "LICENCE.rtlwifi_firmware.txt"), "{id:x}");
        }
        assert!(wanted(&l, Some(&pci(&[(0x168c, 0x0032)])), &|_| true).is_empty());
        // an unknown PC gets the files of every generation that is on
        let off = |f: &Value| !l.rows("cards").any(|c| c["on"] != false && c["files"].as_array().unwrap().contains(&f["file"]));
        assert_eq!(names(&wanted(&l, None, &|_| true)).len(), l.rows("files").filter(|f| !off(f)).count());
        // an RTX 3070 and its sound function; an RTX 3060 and an RTX 4070, which the driver leaves alone, a GTX 1060; a GTX
        // 1650 and an RTX 2070, whose generations are off in the list
        assert_eq!(names(&wanted(&l, Some(&pci(&[(0x10de, 0x2484), (0x10de, 0x228b)])), &|_| true)), ["gsp_ga10x.bin", "ucodes_ga10x.bin"]);
        assert!(wanted(&l, Some(&pci(&[(0x10de, 0x2503), (0x10de, 0x2786), (0x10de, 0x1c03), (0x10de, 0x1f82), (0x10de, 0x1f02)])), &|_| true).is_empty());
    }

    #[test]
    fn the_7000_family_gets_its_files() {
        let l = List::ours();
        for (id, file) in [(0x08b1, "7260"), (0x08b2, "7260"), (0x08b3, "3160"), (0x08b4, "3160")] {
            let w = wanted(&l, Some(&pci(&[(0x8086, id)])), &|_| true);
            assert_eq!(names(&w), [format!("iwlwifi-{file}-17.ucode")], "8086:{id:04x}");
        }
        // the 7265D has the 7265's ids and only the driver can tell them apart: both files, on every way they get to a PC
        for id in [0x095a, 0x095b] {
            let w = wanted(&l, Some(&pci(&[(0x8086, id)])), &|_| true);
            assert_eq!(names(&w), ["iwlwifi-7265-17.ucode", "iwlwifi-7265D-29.ucode"], "8086:{id:04x}");
        }
    }

    #[test]
    fn the_8000_family_and_wifi_7_get_their_files() {
        let l = List::ours();
        for (id, files) in [
            (0x24fd, &["8265-36.ucode"][..]),
            (0x24f3, &["8000C-36.ucode"]),
            (0x24f4, &["8000C-36.ucode"]),
            (0x24f5, &["8000C-36.ucode"]),
            (0x24f6, &["8000C-36.ucode"]),
            (0x272b, &["gl-c0-fm-c0-92.ucode", "gl-c0-fm-c0.pnvm"]),
            (0xa840, &["bz-b0-fm-c0-93.ucode", "bz-b0-fm-c0.pnvm"]),
        ] {
            let w = wanted(&l, Some(&pci(&[(0x8086, id)])), &|_| true);
            assert_eq!(names(&w), files.iter().map(|f| format!("iwlwifi-{f}")).collect::<Vec<_>>(), "8086:{id:04x}");
        }
    }

    #[test]
    fn the_log_names_the_wifi_cards() {
        for id in [(0x8086, 0x2723), (0x14c3, 0x0616), (0x17cb, 0x1103), (0x10ec, 0xc852), (0x10ec, 0xc821), (0x168c, 0x0032)] {
            assert_eq!(wifi_cards(Some(&[(0x8086, 0x15bc), id])), format!("Wi-Fi: driver included, for card {:04x}:{:04x}", id.0, id.1));
        }
        // Ethernet of the same makers, and a Realtek Wi-Fi card that no driver of ours takes
        assert!(wifi_cards(Some(&[(0x8086, 0x15bc), (0x10ec, 0x8168), (0x10ec, 0xb852)])).ends_with("no supported card in this PC now"));
        assert!(wifi_cards(None).ends_with("not known here") && wifi_cards(Some(&[])).ends_with("not known here"));
    }

    #[test]
    fn the_list_is_whole() {
        let l = List::ours();
        for c in l.rows("cards") {
            for f in c["files"].as_array().unwrap() {
                l.file(f.as_str().unwrap());
            }
        }
        for f in l.rows("files") {
            assert!(l.rows("licences").any(|x| x["name"] == f["licence"]), "{f}");
            assert!(f["size"].as_u64().is_some_and(|n| n > 0) && s(f, "sha256").len() == 64 && !s(f, "file").contains('/'), "{f}");
        }
        for x in l.rows("licences") {
            assert!(l.dir(x).starts_with("/private/var/db/"), "on the Data volume, root's");
            assert!(x["embedded"] != true || hash::sha256(NVIDIA_LICENCE.as_bytes()) == s(x, "sha256"));
        }
    }

    /// A stick built from step 70 fetches the same Realtek files with a script of its own.
    #[test]
    fn the_stick_fetches_the_same_realtek_files() {
        let l = List::ours();
        for (card, script) in [
            ("rtw88/", include_str!("../../../tools/m27/drivers/wifi/fetch_firmware_rtw88.py")),
            ("rtw89/", include_str!("../../../tools/m27/drivers/wifi/fetch_firmware_rtw89.py")),
        ] {
            let mut n = 0;
            for name in script.lines().filter_map(|x| x.trim().strip_prefix('"')?.strip_prefix(card)?.split_once('"')).map(|x| x.0) {
                assert!(script.contains(&format!("\"{name}\": \"{}\"", s(l.file(name), "sha256"))), "{name}");
                n += 1;
            }
            assert!(n > 0, "no file of {card} found in the script");
        }
    }

    /// One word in the list switches a generation on, and only that one.
    #[test]
    fn a_generation_is_switched_on_by_its_row() {
        let cards = [(0x2188, "GTX 16"), (0x1f82, "GTX 16"), (0x1f02, "RTX 20"), (0x1e84, "RTX 20"), (0x2484, "RTX 30")];
        for on in ["GTX 16", "RTX 20"] {
            let mut l = List::ours();
            for c in l.0["cards"].as_array_mut().unwrap().iter_mut().filter(|c| c["pci"][0].as_str().is_some_and(|i| i.starts_with("10de"))) {
                c["on"] = json!(c["cards"].as_str().unwrap().starts_with(on));
            }
            for (id, name) in cards {
                let got = names(&wanted(&l, Some(&pci(&[(0x10de, id)])), &|_| true));
                assert_eq!(got, if name == on { vec!["gsp_tu10x.bin", "ucodes_tu10x.bin"] } else { vec![] }, "{id:04x} with only {on} on");
            }
        }
    }

    /// The chips NVClean takes only with nvc_untested=1. The ids: supported-GPU list of NVIDIA's open-gpu-kernel-modules
    /// 620.70.06 (README.md, src/nvidia/generated/g_nv_name_released.h).
    #[test]
    fn untried_nvidia_cards_have_rows_that_are_off() {
        let untried = [
            ("RTX 30 (GA102", vec![0x2203, 0x2204, 0x2206, 0x2238, 0x2414, 0x2460, 0x2503, 0x2504, 0x2560, 0x2571]),
            ("RTX 40", vec![0x2684, 0x26ba, 0x2704, 0x2770, 0x2782, 0x27fb, 0x2803, 0x2860, 0x2882, 0x28f8]),
        ];
        // the sound function of an RTX 40, a data centre card of each neighbouring generation, a GA100
        let never = [0x22bb, 0x2330, 0x2348, 0x20b0, 0x2901, 0x2941];
        let of = |l: &List, id| names(&wanted(l, Some(&pci(&[(0x10de, id)])), &|_| true));
        let ours = List::ours();
        for id in untried.iter().flat_map(|(_, ids)| ids).chain(&never) {
            assert!(of(&ours, *id).is_empty(), "{id:04x} as shipped");
        }
        for (row, ids) in &untried {
            let mut l = List::ours();
            let rows = l.0["cards"].as_array_mut().unwrap();
            rows.retain(|c| c["cards"].as_str().is_some_and(|n| n.starts_with(row)));
            assert_eq!((rows.len(), &rows[0]["on"]), (1, &json!(false)), "{row}");
            rows[0]["on"] = json!(true);
            for id in ids {
                assert_eq!(of(&l, *id), ["gsp_ga10x.bin", "ucodes_ga10x.bin"], "{id:04x}");
            }
            // not the chips that have run either: their row is another one, and it is on
            for id in never.iter().chain(&[0x2484, 0x24ff, 0x2582, 0x25a0, 0x2c02, 0x2d04]) {
                assert!(of(&l, *id).is_empty(), "{id:04x} with {row}");
            }
        }
        // no id has two rows
        let ranges: Vec<(u16, u16)> = ours.rows("cards").flat_map(|c| rules(c, "pci")).filter_map(|r| r.strip_prefix("10de:")).map(|r| r.split_once('-').unwrap_or((r, r))).map(|(a, b)| (u16::from_str_radix(a, 16).unwrap(), u16::from_str_radix(b, 16).unwrap())).collect();
        for (i, a) in ranges.iter().enumerate() {
            assert!(ranges[i + 1..].iter().all(|b| a.1 < b.0 || b.1 < a.0), "{:04x}-{:04x} overlaps", a.0, a.1);
        }
    }

    /// Nothing gets onto the volume without its licence, and nothing with a wrong byte.
    #[test]
    fn only_whole_files_reach_the_volume_and_only_with_their_licence() {
        let cache = std::env::temp_dir().join(format!("anathema-fw-{}", std::process::id()));
        let d = dir(&cache);
        fs::create_dir_all(&d).unwrap();
        let sha = |b: &[u8]| hash::sha256(b);
        let l = List(json!({
            "dir": "/private/var/x",
            "licences": [{"name": "A", "sha256": sha(b"words")}],
            "files": [{"file": "one.bin", "sha256": sha(b"bytes"), "licence": "A"}]
        }));
        fs::write(d.join("one.bin"), b"bytes").unwrap();
        assert!(ready(&l, &d).is_empty(), "no licence beside it");
        fs::write(d.join("A"), b"other words").unwrap();
        assert!(ready(&l, &d).is_empty(), "another licence");
        fs::write(d.join("A"), b"words").unwrap();
        assert_eq!(ready(&l, &d), [("/private/var/x".to_string(), vec![d.join("one.bin"), d.join("A")])]);
        fs::write(d.join("one.bin"), b"not the maker's file").unwrap();
        assert!(ready(&l, &d).is_empty(), "the file is not the pinned one");
        payload(&cache.join("pay"), &cache).unwrap();
        assert!(!cache.join("pay/firmware").exists());
        fs::remove_dir_all(&cache).unwrap();
    }

    /// Two makers' files from a server of our own: each with its licence, and a changed file is not taken.
    #[test]
    fn fetches_the_pinned_bytes_and_each_licence() {
        use std::io::{BufRead, BufReader, Write};
        use std::sync::{Arc, Mutex};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for c in server.incoming().flatten() {
                let mut r = BufReader::new(c.try_clone().unwrap());
                let (mut first, mut line) = (String::new(), String::new());
                r.read_line(&mut first).unwrap();
                while r.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                let path = first.split(' ').nth(1).unwrap_or("/").trim_start_matches('/').to_string();
                // "bad.bin" comes with other bytes than its name's hash says
                let body = if path == "bad.bin" { "tampered".to_string() } else { format!("bytes of {path}") };
                log.lock().unwrap().push(path);
                let _ = write!(&c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let sha = |p: &str| hash::sha256(format!("bytes of {p}").as_bytes());
        let file = |p: &str, l: &str| json!({"file": p, "path": p, "size": format!("bytes of {p}").len(), "sha256": sha(p), "licence": l});
        let l = List(json!({
            "dir": "/private/var/x", "sources": [format!("http://{at}/%s")],
            "licences": [{"name": "A", "path": "a.txt", "sha256": sha("a.txt")}, {"name": "B", "path": "b.txt", "sha256": sha("b.txt")}],
            "files": [file("one.bin", "A"), file("two.bin", "B"), file("bad.bin", "B")],
            "cards": [{"kexts": ["K"], "pci": ["8086:0001"], "files": ["one.bin"]}, {"kexts": ["K"], "pci": ["17cb:0002"], "files": ["two.bin"]}, {"kexts": ["K"], "pci": ["17cb:0003"], "files": ["bad.bin"]}],
        }));
        let d = std::env::temp_dir().join(format!("anathema-fwget-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let pc = pci(&[(0x8086, 1), (0x17cb, 2)]);
        let bins = || asked.lock().unwrap().iter().filter(|p| p.ends_with(".bin")).cloned().collect::<Vec<_>>();
        assert_eq!(fetch(&l, &d, Some(&pci(&[(0x8086, 1)])), &|_| true, None).unwrap(), 0);
        assert_eq!(ready(&l, &d), [("/private/var/x".to_string(), vec![d.join("one.bin"), d.join("A")])]);
        assert_eq!(fetch(&l, &d, Some(&pc), &|_| true, None).unwrap(), 0);
        assert_eq!(bins(), ["one.bin", "two.bin"], "what is there already is not fetched again");
        assert_eq!(ready(&l, &d)[0].1.len(), 4);
        assert!(fetch(&l, &d, Some(&pci(&[(0x17cb, 3)])), &|_| true, None).is_err(), "the wrong bytes");
        assert!(!d.join("bad.bin").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    /// A package with another licence in it than the pinned one gives nothing.
    #[test]
    fn a_package_with_another_licence_gives_nothing() {
        let d = std::env::temp_dir().join(format!("anathema-fwpkg-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let mut tar = Vec::new();
        for (n, b) in [("firmware/x.bin", b"image".as_slice()), ("LICENSE", b"other words")] {
            let mut h = [0u8; 512];
            h[..n.len()].copy_from_slice(n.as_bytes());
            h[124..135].copy_from_slice(format!("{:011o}", b.len()).as_bytes());
            tar.extend_from_slice(&h);
            tar.extend_from_slice(b);
            tar.resize(tar.len().next_multiple_of(512), 0);
        }
        let mut run = b"#!/bin/sh\n".to_vec();
        run.extend([0x28, 0xb5, 0x2f, 0xfd, 0, 136]);
        run.extend(&(((tar.len() as u32) << 3) | 1).to_le_bytes()[..3]);
        run.extend(&tar);
        fs::write(d.join("p.run"), run).unwrap();
        let p = json!({"name": "p", "file": "p.run", "payload": 10});
        let f = json!({"file": "x.bin", "member": "firmware/x.bin", "size": 5, "sha256": hash::sha256(b"image")});
        let out = |pinned: &[u8]| {
            fs::write(d.join("L"), pinned).unwrap();
            take_out(&d.join("p.run"), &p, &json!({"name": "L", "sha256": hash::sha256(pinned)}), &[&f], &d)
        };
        assert!(out(b"our words..").unwrap_err().to_string().contains("not the pinned one"));
        assert!(!d.join("x.bin").exists() && !d.join("x.bin.part").exists());
        out(b"other words").unwrap();
        assert_eq!(fs::read(d.join("x.bin")).unwrap(), b"image");
        fs::remove_dir_all(&d).unwrap();
    }

    /// No network and the drive's files, a maker's package among them: whatever is missing or wrong costs that maker's cards
    /// their firmware and nothing else. Every server of the list would be an error here.
    #[test]
    fn from_the_stick_without_a_network() {
        use std::cell::RefCell;
        let b = |p: &str| if p == "nvidia" { NVIDIA_LICENCE.as_bytes().to_vec() } else { format!("bytes of {p}").into_bytes() };
        let sha = |p: &str| hash::sha256(&b(p));
        let file = |p: &str, l: &str| json!({"file": p, "path": format!("x/{p}"), "size": b(p).len(), "sha256": sha(p), "licence": l});
        let packed = |p: &str| json!({"file": p, "package": "p", "member": p, "size": b(p).len(), "sha256": sha(p), "licence": "N"});
        let l = List(json!({
            "dir": "/private/var/x", "sources": ["http://127.0.0.1:1/%s"],
            "licences": [{"name": "A", "path": "a.txt", "sha256": sha("a.txt"), "notices": [{"path": "x/note.txt", "sha256": sha("note")}]}, {"name": "B", "path": "b.txt", "sha256": sha("b.txt")}, {"name": "N", "embedded": true, "sha256": sha("nvidia"), "dir": "/private/var/n"}],
            "packages": [{"name": "p", "file": "p.run", "size": 5, "sources": []}],
            "files": [file("one.bin", "A"), file("two.bin", "B"), packed("gsp.bin"), packed("ucodes.bin")],
            "cards": [{"kexts": ["K"], "pci": ["8086:0001"], "files": ["one.bin"]}, {"kexts": ["K"], "pci": ["17cb:0002"], "files": ["two.bin"]}, {"kexts": ["K"], "pci": ["10de:0003"], "files": ["gsp.bin", "ucodes.bin"]}],
        }));
        let all = ["a.txt", "note", "one.bin", "b.txt", "two.bin", "gsp.bin", "ucodes.bin"];
        let there = RefCell::new(all.to_vec());
        let stick = |want: &str| there.borrow().iter().find(|p| sha(p) == want).map(|p| b(p)).ok_or_else(|| anyhow!("not here"));
        let d = std::env::temp_dir().join(format!("anathema-fwstick-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let pc = pci(&[(0x8086, 1), (0x17cb, 2), (0x10de, 3)]);
        let run = |offline: bool| fetch(&l, &d, Some(&pc), &|_| true, Some(Stick { read: &stick, offline }));
        let of = |folder: &str, names: &[&str]| (folder.to_string(), names.iter().map(|n| d.join(n)).collect::<Vec<_>>());
        let n = || of("/private/var/n", &["gsp.bin", "ucodes.bin", "N"]);
        for offline in [true, false] {
            assert_eq!(run(offline).unwrap(), 0, "with a network nothing is asked for either");
            assert_eq!(ready(&l, &d), [of("/private/var/x", &["one.bin", "A", "x-note.txt", "two.bin", "B"]), n()]);
            fs::remove_dir_all(&d).unwrap();
        }
        // NVIDIA's cards need both files; the rest is there all the same
        for gone in ["gsp.bin", "ucodes.bin"] {
            *there.borrow_mut() = all.into_iter().filter(|p| *p != gone).collect();
            assert_eq!(run(true).unwrap(), 0);
            assert_eq!(ready(&l, &d), [of("/private/var/x", &["one.bin", "A", "x-note.txt", "two.bin", "B"])], "without {gone}");
            assert!(!d.join("N").exists());
            fs::remove_dir_all(&d).unwrap();
        }
        for gone in ["a.txt", "note", "one.bin"] {
            *there.borrow_mut() = ["a.txt", "note", "one.bin"].into_iter().filter(|p| *p != gone).collect();
            assert_eq!(run(true).unwrap(), 0, "without {gone}");
            assert!(ready(&l, &d).is_empty(), "without {gone}");
        }
        // listed in the file but not readable from it: no download is tried
        for (id, gone) in [((0x8086, 1), "one.bin"), ((0x10de, 3), "gsp.bin")] {
            *there.borrow_mut() = all.into_iter().filter(|p| *p != gone).collect();
            let e = take(&l, &d, &wanted(&l, Some(&pci(&[id])), &|_| true), Some(Stick { read: &stick, offline: true })).unwrap_err();
            assert!(["not here", "gsp.bin is not in the firmware file"].iter().any(|t| format!("{e:#}").ends_with(t)), "{e:#}");
        }
        let _ = fs::remove_dir_all(&d);
    }
}
