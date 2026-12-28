//! The Wi-Fi and Bluetooth firmware that goes behind the copy of macOS (`anathema_mediapack::firmware`), for a PC that
//! has no other connection: linux-firmware's files, unchanged, with their licence texts, the makers' notices and
//! WHENCE. This computer downloads them from linux-firmware, never from a server of ours, and the installer shows each
//! licence before it takes a file. What only comes in a maker's own driver package (NVIDIA's) is not among them.
//!
//! The list is the installer's own (crates/anathema-core/data/firmware.json). The files lie in the cache beside the
//! pack, as they go on the drive. A drive without them is a good one, so nothing here is an error: the person is told.

use crate::event::{Event, Sink};
use crate::{platform, texts};
use anathema_mediapack::firmware::{build, len, Files};
use anathema_mediapack::unhex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::time::Duration;

const LIST: &str = include_str!("../../anathema-core/data/firmware.json");
/// Few: these are many small files, and both servers turn away who asks too fast.
const CONNECTIONS: usize = 2;
/// A server that is busy is asked again after the time it names, or after these. One that wants more than the last is
/// left alone.
const WAITS: [u64; 4] = [5, 10, 20, 40];

struct Item {
    path: String,
    sha256: [u8; 32],
    /// exact: nothing longer is read, and what is shown before the download adds these up
    size: u64,
}

pub struct List {
    /// addresses with `%s` for the path
    sources: Vec<String>,
    items: Vec<Item>,
}

/// The list this program was built with.
pub fn list() -> Option<List> {
    // debug builds only: a test with a manifest of its own must not ask the real servers for these
    #[cfg(debug_assertions)]
    {
        let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
        if let Some(p) = set("ANATHEMA_FLASH_TEST_FIRMWARE") {
            let text = fs::read_to_string(p).expect("ANATHEMA_FLASH_TEST_FIRMWARE cannot be read");
            return Some(List::parse(&text).expect("ANATHEMA_FLASH_TEST_FIRMWARE is not a list"));
        }
        set("ANATHEMA_FLASH_TEST_MANIFEST").is_none().then_some(())?;
    }
    Some(List::parse(LIST).expect("the embedded list is valid (a test checks it)"))
}

impl List {
    pub fn parse(text: &str) -> Result<List, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let rows = |k: &str| v[k].as_array().into_iter().flatten();
        let strings = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect() };
        // a card nobody is asked about yet needs nothing on the drive
        let asked: BTreeSet<String> = rows("cards").filter(|c| c["on"] != false).flat_map(|c| strings(&c["files"])).collect();
        let files = rows("files").filter(|f| f.get("package").is_none() && f["file"].as_str().is_some_and(|n| asked.contains(n)));
        let texts = rows("licences").filter(|l| l.get("embedded").is_none()).flat_map(|l| std::iter::once(l).chain(l["notices"].as_array().into_iter().flatten()));

        let (mut items, mut seen) = (Vec::new(), BTreeSet::new());
        for r in std::iter::once(&v["whence"]).chain(texts).chain(files) {
            let path = r["path"].as_str().ok_or_else(|| format!("no path: {r}"))?.to_string();
            let sha256 = r["sha256"].as_str().and_then(unhex).ok_or_else(|| format!("no hash: {path}"))?;
            // found by hash on the drive: the same bytes under two names are there once
            if seen.insert(sha256) {
                let size = r["size"].as_u64().ok_or_else(|| format!("no size: {path}"))?;
                items.push(Item { path, sha256, size });
            }
        }
        Ok(List { sources: strings(&v["sources"]), items })
    }

    /// Bytes on the drive, and near enough what is downloaded.
    pub fn len(&self) -> u64 {
        len(self.items.iter().map(|i| i.size))
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The files at `path`, in the order of the list, `None` for each that is missing or damaged there.
    fn read(&self, path: &Path) -> Vec<Option<Vec<u8>>> {
        let there = File::open(path).and_then(|f| {
            let room = f.metadata()?.len();
            Files::open(f, 0, room)
        });
        self.items.iter().map(|i| there.as_ref().ok()?.read(&i.sha256).ok()).collect()
    }

    /// What goes behind the pack: every file of the list, each checked now, or `None`.
    pub(crate) fn load(&self, path: &Path) -> Option<Vec<u8>> {
        let files: Option<Vec<_>> = self.read(path).into_iter().collect();
        build(&files?).ok()
    }
}

/// Where the firmware that belongs to the pack at `pack` lies.
pub fn beside(pack: &Path) -> PathBuf {
    pack.with_extension("firmware")
}

/// Gets what is missing beside `pack`. Without it the drive is made all the same, and the person is told so.
pub fn fetch(list: &List, pack: &Path, out: &mut dyn Sink) {
    if let Err(e) = gather(list, &beside(pack), out) {
        out.emit(Event::Warn(texts::NO_FIRMWARE_FETCHED.into()));
        out.emit(Event::Log(e));
    }
}

fn gather(list: &List, path: &Path, out: &mut dyn Sink) -> Result<(), String> {
    let mut files = list.read(path);
    let missing: Vec<usize> = (0..files.len()).filter(|i| files[*i].is_none()).collect();
    if missing.is_empty() {
        return Ok(());
    }
    let total: u64 = list.items.iter().map(|i| i.size).sum();
    let mut done = total - missing.iter().map(|i| list.items[*i].size).sum::<u64>();
    out.emit(Event::Step { id: "firmware", title: "Downloading Wi-Fi files from linux-firmware".into() });
    out.emit(Event::Progress { done, total, unit: "bytes" });
    let result = download(list, &missing, |i, data| {
        files[i] = Some(data);
        done += list.items[i].size;
        out.emit(Event::Progress { done, total, unit: "bytes" });
    });
    // what did arrive is kept for the next try; the writer takes the file only when every one is in it
    let have: Vec<Vec<u8>> = files.into_iter().flatten().collect();
    let saved = build(&have).and_then(|b| save(path, &b).map_err(|e| format!("saving {}: {e}", path.display())));
    result.and(saved)
}

fn save(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let part = path.with_extension("firmware.part");
    fs::write(&part, data)?;
    platform::flush_to_media(&fs::OpenOptions::new().write(true).open(&part)?)?;
    fs::rename(&part, path)
}

fn download(list: &List, missing: &[usize], mut arrived: impl FnMut(usize, Vec<u8>)) -> Result<(), String> {
    let c = crate::macos::client()?;
    let (next, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
    let dead: Vec<AtomicBool> = list.sources.iter().map(|_| AtomicBool::new(false)).collect();
    let (tx, rx) = channel();
    std::thread::scope(|s| {
        for _ in 0..CONNECTIONS.min(missing.len()) {
            let (c, next, stop, dead, tx) = (&c, &next, &stop, &dead, tx.clone());
            s.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let Some(i) = missing.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                    let got = one(c, list, &list.items[*i], dead);
                    if got.is_err() {
                        stop.store(true, Ordering::Relaxed);
                    }
                    let _ = tx.send((*i, got));
                }
            });
        }
        drop(tx);
        let mut result = Ok(());
        for (i, got) in rx {
            match got {
                Ok(data) => arrived(i, data),
                Err(e) => result = result.and(Err(e)),
            }
        }
        result
    })
}

/// One file from the first source that has it as the list wants it, each asked twice. A server that can't be reached, or
/// that wants to be left alone, is not asked again: every try would wait for it.
fn one(c: &reqwest::blocking::Client, list: &List, item: &Item, dead: &[AtomicBool]) -> Result<Vec<u8>, String> {
    let mut why = Vec::new();
    for (source, dead) in list.sources.iter().zip(dead) {
        let url = source.replace("%s", &item.path);
        let (mut tries, mut waits) = (0..2, WAITS.iter());
        while tries.next().is_some() {
            if dead.load(Ordering::Relaxed) {
                why.push(format!("{url}: not asked, the server gave no answer or wants no more requests now"));
                break;
            }
            let r = c.get(&url).send();
            if let Some(r) = r.as_ref().ok().filter(|r| matches!(r.status().as_u16(), 429 | 503)) {
                let asked = r.headers().get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse::<u64>().ok());
                match waits.next().map(|w| asked.unwrap_or(*w)).filter(|w| *w <= WAITS[WAITS.len() - 1]) {
                    Some(w) => {
                        std::thread::sleep(Duration::from_secs(w));
                        tries = 0..2;
                        continue;
                    }
                    None => dead.store(true, Ordering::Relaxed),
                }
            }
            let r = r.and_then(|r| r.error_for_status());
            let r = match r {
                Ok(r) => r,
                Err(e) => {
                    dead.fetch_or(e.is_connect() || e.is_timeout(), Ordering::Relaxed);
                    why.push(e.to_string());
                    continue;
                }
            };
            let mut data = Vec::new();
            match r.take(item.size + 1).read_to_end(&mut data) {
                Err(e) => why.push(format!("{url}: {e}")),
                Ok(_) if Sha256::digest(&data)[..] == item.sha256 => return Ok(data),
                Ok(_) => why.push(format!("{url}: what arrived is not the file this version was made with")),
            }
        }
    }
    Err(format!("downloading {}:\n{}", item.path, why.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_list_has_the_texts_and_no_package() {
        let l = List::parse(LIST).unwrap();
        let v: Value = serde_json::from_str(LIST).unwrap();
        let has = |r: &Value| l.items.iter().any(|i| Some(i.sha256) == r["sha256"].as_str().and_then(unhex));
        assert!(has(&v["whence"]));
        for t in v["licences"].as_array().unwrap() {
            assert_eq!(has(t), t.get("embedded").is_none(), "{t}");
            assert!(t["notices"].as_array().into_iter().flatten().all(has));
        }
        let files = v["files"].as_array().unwrap();
        assert!(files.iter().all(|f| f.get("package").is_none() || !has(f)), "a file of a maker's package");
        for c in v["cards"].as_array().unwrap().iter().filter(|c| c["on"] != false) {
            for n in c["files"].as_array().unwrap() {
                let f = files.iter().find(|f| f["file"] == *n).unwrap();
                assert!(has(f) || f.get("package").is_some(), "{n}");
            }
        }
        assert!(l.sources.iter().all(|s| s.starts_with("https://") && s.contains("%s")), "{:?}", l.sources);
        assert!(build(&vec![vec![1]; l.items.len()]).is_ok(), "more files than there is room to list");
    }

    #[test]
    fn a_card_that_is_off_takes_nothing_and_the_same_bytes_are_there_once() {
        let sha = |c: char| c.to_string().repeat(64);
        let file = |name: &str, c: char| serde_json::json!({"file": name, "path": name, "size": 5000, "sha256": sha(c), "licence": "L"});
        let l = List::parse(
            &serde_json::json!({
                "sources": ["https://x/%s"], "whence": {"path": "WHENCE", "sha256": sha('0'), "size": 10},
                "licences": [{"name": "L", "path": "L", "sha256": sha('1'), "size": 200}],
                "files": [file("a", 'a'), file("again", 'a'), file("off", 'b'), file("nobody's", 'c')],
                "cards": [{"files": ["a", "again"]}, {"files": ["off"], "on": false}],
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(l.items.iter().map(|i| i.path.as_str()).collect::<Vec<_>>(), ["WHENCE", "L", "a"]);
        // the index, WHENCE, the text, two units
        assert_eq!(l.len(), (64 << 10) + 4096 + 4096 + 8192);
    }
}
