//! `firmware`: the files a Wi-Fi or NVIDIA card needs and we don't hand out: this PC fetches them from linux-firmware or
//! out of the maker's own driver package, after the person has read and accepted the licence of each maker. data/firmware.json has
//! names, sizes, hashes and cards; the kexts are built with the same list (tools/m27/kext/shared) and take nothing else.
//!
//! Wi-Fi firmware cannot be fetched over the Wi-Fi it is for, so a front end calls this while it has another network:
//! when the stick is made, or in the installer before the volume is written. `build` then puts what lies in
//! CACHE/firmware onto the volume.

use crate::{default_cache, ev, kexts, package, Args};
use anathema_media::{download, hash, http};
use anyhow::{anyhow, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::io::{BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const LIST: &str = include_str!("../data/firmware.json");
/// Shown before the package it is in is fetched; the package's own has to be the same, byte for byte.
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

/// "8086:2723", or "10de:2480-24ff" for a range of devices.
fn takes(rule: &str, vendor: u16, device: u16) -> bool {
    let hex = |t: &str| u16::from_str_radix(t, 16).ok();
    let Some((v, d)) = rule.split_once(':') else { return false };
    let (a, b) = d.split_once('-').unwrap_or((d, d));
    hex(v) == Some(vendor) && hex(a).zip(hex(b)).is_some_and(|(a, b)| (a..=b).contains(&device))
}

/// What the cards need, by licence. None: a PC that can't be asked, or a stick for another one: every card.
fn wanted<'a>(l: &'a List, pci: Option<&[(u16, u16)]>, driver: &dyn Fn(&str) -> bool) -> Vec<Want<'a>> {
    let mut names = BTreeSet::new();
    let mut cards = Vec::new();
    for c in l.rows("cards").filter(|c| c["on"] != false && c["kexts"].as_array().into_iter().flatten().filter_map(Value::as_str).any(driver)) {
        let ids: Vec<&str> = c["pci"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let here: Vec<String> = match pci {
            Some(p) => p.iter().filter(|(v, d)| ids.iter().any(|i| takes(i, *v, *d))).map(|(v, d)| format!("{v:04x}:{d:04x}")).collect(),
            None => ids.iter().map(|i| i.to_string()).collect(),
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

pub fn dir(cache: &Path) -> PathBuf {
    cache.join("firmware")
}

/// linux-firmware's file `path`, from the first place that has it with the right hash. The largest is 7.5 MB: whole or not
/// at all, no part files.
fn get(l: &List, path: &str, target: &Path, sha256: &str) -> Result<()> {
    if target.is_file() && hash::sha256(&fs::read(target)?) == sha256 {
        return Ok(());
    }
    let client = http::client()?;
    let mut last = anyhow!("no source in the list");
    for base in l.rows("sources").filter_map(Value::as_str) {
        let url = base.replace("%s", path);
        match http::get_bytes(&client, &url) {
            Ok(b) if hash::sha256(&b) == sha256 => {
                let part = target.with_extension("part");
                fs::write(&part, b).and_then(|()| fs::rename(&part, target)).with_context(|| target.display().to_string())?;
                return Ok(());
            }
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
    // nothing gets its name before the licence inside the package was found to be the accepted one
    let mut parts = Vec::new();
    let mut same = false;
    let r = package::members(BufReader::with_capacity(1 << 20, f), &want, |member, b| {
        if member == "LICENSE" {
            same = hash::sha256(&b) == s(licence, "sha256");
            ensure!(same, "the licence in the package is not the one that was shown");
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

fn accepted_mark(d: &Path, licence: &Value) -> PathBuf {
    d.join(format!("accepted-{}.txt", s(licence, "name")))
}

pub fn run(a: &Args) -> Result<i32> {
    let d = dir(&a.path("cache").unwrap_or_else(default_cache));
    let pci = if a.flag("all") { None } else { Some(crate::check::pci().context("this system can't list its PCI cards: --all takes the firmware of every card")?) };
    let accepted: Vec<&str> = a.opt("accept-licence").map(|v| v.split(',').collect()).unwrap_or_default();
    let assets = crate::build::assets_dir(a)?;
    let there = |k: &str| kexts::linkable().any(|x| x.name == k) && kexts::has(&assets, k);
    fetch(&List::ours(), &d, pci.as_deref(), &there, &accepted)
}

fn fetch(l: &List, d: &Path, pci: Option<&[(u16, u16)]>, driver: &dyn Fn(&str) -> bool, accepted: &[&str]) -> Result<i32> {
    let want = wanted(l, pci, driver);
    if want.is_empty() {
        ev::log("no card of this PC needs a firmware file");
        return Ok(0);
    }
    fs::create_dir_all(d)?;
    let mut left = 0;
    for w in &want {
        let (name, sha) = (s(w.licence, "name"), s(w.licence, "sha256"));
        let file = d.join(name);
        if w.licence["embedded"] == true {
            fs::write(&file, NVIDIA_LICENCE)?;
            ensure!(hash::sha256(NVIDIA_LICENCE.as_bytes()) == sha, "{name} in this program is not the pinned text");
        } else {
            get(l, s(w.licence, "path"), &file, sha).with_context(|| format!("the licence {name}"))?;
        }
        // what comes over the network: a package counts whole
        let packages: Vec<&Value> = l.rows("packages").filter(|p| w.files.iter().any(|f| f["package"] == p["name"])).collect();
        let sizes = |v: &[&Value]| v.iter().filter_map(|f| f["size"].as_u64()).sum::<u64>();
        let bytes: u64 = sizes(&packages) + w.files.iter().filter(|f| f["package"].is_null()).filter_map(|f| f["size"].as_u64()).sum::<u64>();
        let names: Vec<&str> = w.files.iter().map(|f| s(f, "file")).collect();
        ev::emit(json!({"event": "firmware-licence", "name": name, "sha256": sha, "text": fs::read_to_string(&file)?, "files": names, "bytes": bytes, "cards": w.cards}));
        if !accepted.contains(&sha) {
            left += 1;
            continue;
        }
        fs::write(accepted_mark(d, w.licence), format!("sha256 {sha}\n"))?;
        for n in w.licence["notices"].as_array().into_iter().flatten() {
            // the notice of a chip lies beside its files
            let folder = |p: &str| p.rsplit_once('/').map(|x| x.0.to_string());
            if w.files.iter().any(|f| folder(s(f, "path")) == folder(s(n, "path"))) {
                let t = d.join(s(n, "path").replace('/', "-"));
                get(l, s(n, "path"), &t, s(n, "sha256"))?;
            }
        }
        for p in packages {
            let files: Vec<&Value> = w.files.iter().copied().filter(|f| f["package"] == p["name"]).collect();
            unpack(p, w.licence, &files, d)?;
        }
        let (mut prog, mut done) = (ev::Progress::new("bytes"), 0);
        for f in w.files.iter().filter(|f| f["package"].is_null()) {
            get(l, s(f, "path"), &d.join(s(f, "file")), s(f, "sha256")).with_context(|| format!("the firmware {}", s(f, "file")))?;
            done += f["size"].as_u64().unwrap_or(0);
            prog.at(done, bytes);
        }
        ev::log(format!("{} firmware files of {name} are here", w.files.len()));
    }
    if left > 0 {
        ev::error("licence", &format!("{left} of {} firmware licences not accepted: those cards stay without their firmware", want.len()), "show each text, then run again with --accept-licence and the sha256 of the accepted ones, with commas between them");
        // as `fetch`: 3 is "here are the texts", not a failure
        return Ok(3);
    }
    Ok(0)
}

/// The files in CACHE/firmware that go onto the volume, with their folder there: right by hash, and under a licence that
/// was accepted. The licence and notices go along.
fn ready(l: &List, d: &Path) -> Vec<(String, Vec<PathBuf>)> {
    let mut out: Vec<(String, Vec<PathBuf>)> = Vec::new();
    for licence in l.rows("licences").filter(|x| accepted_mark(d, x).is_file()) {
        let mut files: Vec<PathBuf> = l.rows("files").filter(|f| f["licence"] == licence["name"] && whole(d, f)).map(|f| d.join(s(f, "file"))).collect();
        if files.is_empty() {
            continue;
        }
        let good = |p: PathBuf, sha: &str| fs::read(&p).is_ok_and(|b| hash::sha256(&b) == sha).then_some(p);
        files.extend(good(d.join(s(licence, "name")), s(licence, "sha256")));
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
    ready(&List::ours(), &dir(cache)).iter().flat_map(|(_, f)| f).filter_map(|p| p.file_name()).map(|n| format!(" {}", n.to_string_lossy())).collect()
}

/// For root-apply: PAY/firmware/N/files, and the folder they go to in PAY/firmware/N/dir.
pub fn payload(pay: &Path, cache: &Path) -> Result<()> {
    put(pay, &ready(&List::ours(), &dir(cache)))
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

    #[test]
    fn a_pc_gets_the_files_of_its_own_cards() {
        let l = List::ours();
        assert!(wanted(&l, Some(&[(0x8086, 0x15bc), (0x10ec, 0x8168)]), &|_| true).is_empty());
        let w = wanted(&l, Some(&[(0x8086, 0x15bc), (0x8086, 0x2723)]), &|_| true);
        assert_eq!(names(&w), ["iwlwifi-cc-a0-77.ucode"]);
        assert_eq!((s(w[0].licence, "name"), w[0].cards.as_slice()), ("LICENCE.iwlwifi_firmware", &["8086:2723".to_string()][..]));
        assert!(wanted(&l, Some(&[(0x8086, 0x2723)]), &|k| k == "NVClean").is_empty(), "no Wi-Fi driver, no question");
        let two = wanted(&l, Some(&[(0x14c3, 0x0616), (0x8086, 0x2723)]), &|_| true);
        assert_eq!(two.len(), 2, "two makers, two licences");
        assert_eq!(names(&wanted(&l, Some(&[(0x17cb, 0x1103)]), &|_| true)).len(), 4, "Qualcomm's: image, board data, rules");
        // Realtek's RTL8852CE, and its sisters, which no driver of ours takes: nobody is asked about a licence for nothing
        let rtl = wanted(&l, Some(&[(0x10ec, 0xc852)]), &|_| true);
        assert_eq!((names(&rtl), s(rtl[0].licence, "name")), (vec!["rtw8852c_fw-2.bin".to_string()], "LICENCE.rtlwifi_firmware.txt"));
        assert!(wanted(&l, Some(&[(0x10ec, 0x8852), (0x10ec, 0xb852), (0x10ec, 0xb851), (0x10ec, 0x8922)]), &|_| true).is_empty());
        // an unknown PC gets the files of every generation that is on
        let off = |f: &Value| !l.rows("cards").any(|c| c["on"] != false && c["files"].as_array().unwrap().contains(&f["file"]));
        assert_eq!(names(&wanted(&l, None, &|_| true)).len(), l.rows("files").filter(|f| !off(f)).count());
        // an RTX 3070 and its sound function; an RTX 3060 and an RTX 4070, which the driver leaves alone, a GTX 1060; a GTX
        // 1650 and an RTX 2070, whose generations are off in the list
        assert_eq!(names(&wanted(&l, Some(&[(0x10de, 0x2484), (0x10de, 0x228b)]), &|_| true)), ["gsp_ga10x.bin", "ucodes_ga10x.bin"]);
        assert!(wanted(&l, Some(&[(0x10de, 0x2503), (0x10de, 0x2786), (0x10de, 0x1c03), (0x10de, 0x1f82), (0x10de, 0x1f02)]), &|_| true).is_empty());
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

    /// One word in the list switches a generation on, and only that one.
    #[test]
    fn a_generation_is_switched_on_by_its_row() {
        let cards = [(0x2188, "GTX 16"), (0x1f82, "GTX 16"), (0x1f02, "RTX 20"), (0x1e84, "RTX 20"), (0x2484, "RTX 30")];
        for on in ["GTX 16", "RTX 20"] {
            let mut l = List::ours();
            for c in l.0["cards"].as_array_mut().unwrap().iter_mut().filter(|c| c["pci"][0].as_str().unwrap().starts_with("10de")) {
                c["on"] = json!(c["cards"].as_str().unwrap().starts_with(on));
            }
            for (id, name) in cards {
                let got = names(&wanted(&l, Some(&[(0x10de, id)]), &|_| true));
                assert_eq!(got, if name == on { vec!["gsp_tu10x.bin", "ucodes_tu10x.bin"] } else { vec![] }, "{id:04x} with only {on} on");
            }
        }
    }

    /// Nothing gets onto the volume without the accepted licence, and nothing with a wrong byte.
    #[test]
    fn only_accepted_and_whole_files_reach_the_volume() {
        let cache = std::env::temp_dir().join(format!("anathema-fw-{}", std::process::id()));
        let d = dir(&cache);
        fs::create_dir_all(&d).unwrap();
        let l = List::ours();
        let licence = l.rows("licences").next().unwrap();
        fs::write(d.join("iwlwifi-cc-a0-77.ucode"), b"not Intel's file").unwrap();
        assert!(ready(&l, &d).is_empty(), "no licence accepted");
        fs::write(accepted_mark(&d, licence), "").unwrap();
        assert!(ready(&l, &d).is_empty(), "the file is not the pinned one");
        payload(&cache.join("pay"), &cache).unwrap();
        assert!(!cache.join("pay/firmware").exists());
        fs::remove_dir_all(&cache).unwrap();
    }

    /// Two makers' files from a server of our own: only the accepted licence's come, and a changed file is not taken.
    #[test]
    fn fetches_only_under_an_accepted_licence_and_only_the_pinned_bytes() {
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
        let pc = [(0x8086, 1), (0x17cb, 2)];
        let bins = || asked.lock().unwrap().iter().filter(|p| p.ends_with(".bin")).cloned().collect::<Vec<_>>();
        // the texts only
        assert_eq!(fetch(&l, &d, Some(&pc), &|_| true, &[]).unwrap(), 3);
        assert!(bins().is_empty() && ready(&l, &d).is_empty(), "{:?}", bins());
        assert_eq!(fetch(&l, &d, Some(&pc), &|_| true, &[&sha("a.txt")]).unwrap(), 3, "one of two");
        assert_eq!(bins(), ["one.bin"]);
        assert_eq!(ready(&l, &d), [("/private/var/x".to_string(), vec![d.join("one.bin"), d.join("A")])]);
        assert_eq!(fetch(&l, &d, Some(&pc), &|_| true, &[&sha("a.txt"), &sha("b.txt")]).unwrap(), 0);
        assert_eq!(bins(), ["one.bin", "two.bin"], "what is there already is not fetched again");
        assert_eq!(ready(&l, &d)[0].1.len(), 4);
        assert!(fetch(&l, &d, Some(&[(0x17cb, 3)]), &|_| true, &[&sha("b.txt")]).is_err(), "the wrong bytes");
        assert!(!d.join("bad.bin").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    /// A package with another licence in it than the one that was shown gives nothing.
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
        let out = |shown: &[u8]| {
            fs::write(d.join("L"), shown).unwrap();
            take_out(&d.join("p.run"), &p, &json!({"name": "L", "sha256": hash::sha256(shown)}), &[&f], &d)
        };
        assert!(out(b"shown words").unwrap_err().to_string().contains("not the one that was shown"));
        assert!(!d.join("x.bin").exists() && !d.join("x.bin.part").exists());
        out(b"other words").unwrap();
        assert_eq!(fs::read(d.join("x.bin")).unwrap(), b"image");
        fs::remove_dir_all(&d).unwrap();
    }
}
