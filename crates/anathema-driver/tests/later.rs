//! `anathema-driver firmware` against a server of our own: what it says, what it downloads, and what the service takes.
#![cfg(unix)]

use anathema_core::firmware::Installed;
use anathema_driver::firmware::List;
use anathema_driver::later::{ask, drivers, step, Ask};
use anathema_media::hash::sha256;
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// A maker's package: a script, then a tar in one raw zstd frame (blocks of at most 128 KiB).
fn package() -> Vec<u8> {
    let mut tar = Vec::new();
    for (n, b) in [("firmware/g.bin", gpu()), ("LICENSE", b"bytes of g.txt".to_vec())] {
        let mut h = [0u8; 512];
        h[..n.len()].copy_from_slice(n.as_bytes());
        h[124..135].copy_from_slice(format!("{:011o}", b.len()).as_bytes());
        tar.extend_from_slice(&h);
        tar.extend_from_slice(&b);
        tar.resize(tar.len().next_multiple_of(512), 0);
    }
    let mut run = b"#!/bin/sh\n".to_vec();
    run.extend([0x28, 0xb5, 0x2f, 0xfd, 0, 136]);
    let n = tar.chunks(100_000).count();
    for (i, c) in tar.chunks(100_000).enumerate() {
        run.extend(&(((c.len() as u32) << 3) | u32::from(i + 1 == n)).to_le_bytes()[..3]);
        run.extend(c);
    }
    run
}

fn gpu() -> Vec<u8> {
    (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect()
}

struct Net {
    at: String,
    /// path and first byte of every request
    asked: Arc<Mutex<Vec<(String, u64)>>>,
    /// the package breaks off here, once
    cut: Arc<Mutex<Option<usize>>>,
}

fn net() -> Net {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let n = Net { at: format!("http://{}", l.local_addr().unwrap()), asked: Arc::default(), cut: Arc::default() };
    let (asked, cut) = (n.asked.clone(), n.cut.clone());
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let mut r = BufReader::new(c.try_clone().unwrap());
            let (mut head, mut line) = (String::new(), String::new());
            while r.read_line(&mut line).unwrap_or(0) > 2 {
                head.push_str(&line.to_lowercase());
                line.clear();
            }
            let path = head.split(' ').nth(1).unwrap_or("/").trim_start_matches('/').to_string();
            let range = head.split("range: bytes=").nth(1).and_then(|x| x.split(['-', '\r']).next()?.parse::<usize>().ok());
            let body = match path.as_str() {
                "p.run" => package(),
                "bad.bin" => b"other bytes".to_vec(),
                p => format!("bytes of {p}").into_bytes(),
            };
            let from = range.unwrap_or(0);
            asked.lock().unwrap().push((path.clone(), from as u64));
            let end = head.split("range: bytes=").nth(1).and_then(|x| x.split(['-', '\r']).nth(1)?.parse::<usize>().ok()).map_or(body.len(), |e| (e + 1).min(body.len()));
            let part = &body[from..end];
            let (code, range) = if range.is_some() { ("206 Partial Content", format!("Content-Range: bytes {from}-{}/{}\r\n", end - 1, body.len())) } else { ("200 OK", String::new()) };
            let _ = write!(&c, "HTTP/1.1 {code}\r\nETag: \"1\"\r\n{range}Content-Length: {}\r\nConnection: close\r\n\r\n", part.len());
            if head.starts_with("head") {
                continue;
            }
            let stop = if path == "p.run" && part.len() > 1000 { cut.lock().unwrap().take() } else { None };
            let _ = (&c).write_all(&part[..stop.unwrap_or(part.len()).min(part.len())]);
        }
    });
    n
}

fn list(at: &str) -> Value {
    let sha = |p: &str| sha256(format!("bytes of {p}").as_bytes());
    let file = |p: &str, l: &str| json!({"file": p, "path": format!("d/{p}"), "size": 13, "sha256": sha(&format!("d/{p}")), "licence": l});
    let mut bad = file("bad.bin", "B");
    bad["path"] = "bad.bin".into();
    json!({
        "dir": "/fw", "sources": [format!("{at}/%s")],
        "licences": [{"name": "A", "path": "a.txt", "sha256": sha("a.txt"), "notices": [{"path": "d/note", "sha256": sha("d/note")}]},
                     {"name": "B", "path": "b.txt", "sha256": sha("b.txt")}, {"name": "G", "path": "g.txt", "sha256": sha("g.txt"), "dir": "/gpu"}],
        "packages": [{"name": "p", "file": "p.run", "payload": 10, "size": package().len(), "sha256": sha256(&package()), "sources": [format!("{at}/p.run")]}],
        "files": [file("one.bin", "A"), file("two.bin", "A"), bad, {"file": "g.bin", "package": "p", "member": "firmware/g.bin", "size": gpu().len(), "sha256": sha256(&gpu()), "licence": "G"}],
        "cards": [{"kexts": ["AnathemaWiFi"], "pci": ["8086:0001"], "files": ["one.bin", "two.bin"]}, {"kexts": ["AnathemaBTFirmware"], "usb": ["0bda:0000-ffff"], "files": ["bad.bin"]},
                  {"kexts": ["NVClean"], "pci": ["10de:2480-24ff"], "files": ["g.bin"]}],
    })
}

struct Pc {
    d: PathBuf,
    list: Value,
    /// the firmware file the installation kept
    kept: PathBuf,
}

impl Pc {
    fn new(name: &str, at: &str) -> Self {
        let d = std::env::temp_dir().join(format!("anathema-later-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("root/fw")).unwrap();
        let kept = d.join("kept");
        Pc { d, list: list(at), kept }
    }

    /// The licences A and B ask for nothing, as every maker's but NVIDIA's.
    fn unasked(mut self) -> Self {
        for i in [0, 1] {
            self.list["licences"][i]["ask"] = false.into();
        }
        self
    }

    /// The Wi-Fi card's files, licence and notice, in a file on this PC.
    fn keeps_wifi(&self) {
        let files = ["a.txt", "d/note", "d/one.bin", "d/two.bin"].map(|p| format!("bytes of {p}").into_bytes());
        fs::write(&self.kept, anathema_mediapack::firmware::build(&files).unwrap()).unwrap();
    }

    fn has(&self, dir: &str, name: &str, bytes: &[u8]) {
        fs::create_dir_all(self.d.join("root").join(dir)).unwrap();
        fs::write(self.d.join("root").join(dir).join(name), bytes).unwrap();
    }

    fn run(&self, args: &[&str], kexts: &[&str], room: u64) -> (i32, Vec<Value>) {
        let a = ask(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
        let driver = |k: &str| kexts.contains(&k);
        let on = Installed::new(a.pci.clone(), a.usb.clone(), &driver).with(self.list.clone(), &self.d.join("root")).from_file(self.kept.clone());
        let mut said = Vec::new();
        let r = step(&a, &on, &List::of(&self.list), &self.d.join("cache"), Some(room), &mut |v| said.push(v));
        (r, said)
    }

    fn cache(&self) -> Vec<String> {
        let mut n: Vec<String> = fs::read_dir(self.d.join("cache/firmware")).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        n.sort();
        n
    }

    fn accept(&self, licence: usize) -> String {
        self.list["licences"][licence]["sha256"].as_str().unwrap().into()
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.d);
    }
}

const ALL: [&str; 3] = ["AnathemaWiFi", "AnathemaBTFirmware", "NVClean"];
const ROOM: u64 = 1 << 40;

#[test]
fn the_cards_are_arguments() {
    let a = |t: &[&str]| ask(&t.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    let want = Ask { pci: vec![(0x8086, 0xa0f0), (0x10de, 0x2484)], usb: vec![(0x8087, 0x26, true), (0x46d, 0xc52b, false)], accepted: vec!["ab".into()], needed: true, ..Ask::default() };
    assert_eq!(a(&["--pci", "8086:a0f0,10de:2484", "--usb", "8087:0026:bt,046d:c52b", "--accept-licence", "ab", "--needed"]), Some(want));
    assert_eq!(a(&["--offline", "--unasked"]), Some(Ask { offline: true, unasked: true, ..Ask::default() }));
    assert_eq!(a(&[]), Some(Ask::default()));
    for bad in [&["--pci"][..], &["--pci", "8086"], &["--pci", "8086:12345"], &["--usb", "8086:1:x"], &["--other", "1"]] {
        assert_eq!(a(bad), None, "{bad:?}");
    }
}

/// Only a card that lacks something, and only with its driver in this macOS; nothing of this asks a server.
#[test]
fn the_driver_list_outlives_a_boot_partition_that_cant_be_read() {
    let d = std::env::temp_dir().join(format!("anathema-later-list-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    assert_eq!(drivers(&d), [""; 0]);
    fs::write(d.join("builtin.json"), r#"[{"id":"a","name":"AnxWiFi80211","version":"1"}]"#).unwrap();
    assert_eq!(drivers(&d), ["AnxWiFi80211"]);
    fs::write(d.join("state.json"), r#"{"builtin":[],"why_not":"boot-partition-open"}"#).unwrap();
    assert_eq!(drivers(&d), ["AnxWiFi80211"]);
    // what the service says now goes before the list it wrote earlier
    fs::write(d.join("state.json"), r#"{"builtin":[{"id":"b","name":"NVClean"}]}"#).unwrap();
    assert_eq!(drivers(&d), ["NVClean"]);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn says_what_is_missing_without_a_network() {
    let n = net();
    let p = Pc::new("needed", &n.at);
    let needed = |usb: &str, kexts: &[&str]| p.run(&["--needed", "--pci", "8086:0001,10de:2484,8086:9999", "--usb", usb], kexts, ROOM);
    let (r, said) = needed("0bda:b85b:bt", &ALL);
    let maker = |l: usize, part: &str, bytes: usize| json!({"licence": p.accept(l), "parts": [part], "bytes": bytes, "ask": true});
    let mut makers = said[0]["makers"].as_array().unwrap().clone();
    makers.sort_by_key(|m| m["bytes"].as_u64());
    assert_eq!((r, said.len(), makers), (0, 1, vec![maker(1, "Bluetooth adapter", 13), maker(0, "Wi-Fi card", 26), maker(2, "graphics card", package().len())]));
    assert_eq!(needed("0bda:0129", &ALL).1[0]["makers"].as_array().unwrap().len(), 2, "a card reader");
    assert_eq!(needed("", &["AnathemaWiFi"]).1[0]["makers"], json!([maker(0, "Wi-Fi card", 26)]));
    p.has("fw", "one.bin", b"bytes of d/one.bin");
    p.has("fw", "two.bin", b"half of it");
    assert_eq!(needed("", &["AnathemaWiFi"]).1[0], json!({"event": "firmware-needed", "makers": [maker(0, "Wi-Fi card", 13)]}), "a changed file counts as missing");
    p.has("fw", "two.bin", b"bytes of d/two.bin");
    fs::create_dir_all(p.d.join("cache/firmware")).unwrap();
    assert_eq!(needed("", &["AnathemaWiFi"]), (0, vec![json!({"event": "firmware-needed", "makers": []})]));
    assert!(!p.d.join("cache/firmware").exists(), "what was downloaded for it is gone");
    assert_eq!(n.asked.lock().unwrap().len(), 0);
}

#[test]
fn downloads_only_what_is_missing_and_only_after_the_yes() {
    let n = net();
    let p = Pc::new("yes", &n.at);
    p.has("fw", "one.bin", b"bytes of d/one.bin");
    let pci = ["--pci", "8086:0001,10de:2484"];
    let (r, said) = p.run(&pci, &ALL, 0);
    assert_eq!((r, said.len()), (3, 1), "a full disk is no reason not to show the licence: {said:?}");
    assert!(!p.cache().iter().any(|f| f.contains(".bin") || f == "p.run"), "{:?}", p.cache());
    let (r, said) = p.run(&[pci[0], pci[1], "--accept-licence", &p.accept(0)], &ALL, ROOM);
    let names: Vec<&str> = said[1]["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap().rsplit('/').next().unwrap()).collect();
    assert_eq!((r, names), (0, vec!["A", "d-note", "two.bin"]), "the other maker's was declined");
    assert_eq!(said[1]["files"][2]["size"], 18);
    assert!(!n.asked.lock().unwrap().iter().any(|(f, _)| f == "p.run" || f == "d/one.bin"));
    let there: Vec<Vec<u8>> = said[1]["files"].as_array().unwrap().iter().map(|f| fs::read(f["path"].as_str().unwrap()).unwrap()).collect();
    assert_eq!(there, [&b"bytes of a.txt"[..], b"bytes of d/note", b"bytes of d/two.bin"]);
}

/// The connection breaks inside the package: the rest is fetched, not all of it; the package is deleted afterwards.
#[test]
fn a_broken_download_goes_on() {
    let n = net();
    let p = Pc::new("broken", &n.at);
    *n.cut.lock().unwrap() = Some(120_000);
    let (r, said) = p.run(&["--pci", "10de:2484", "--accept-licence", &p.accept(2)], &ALL, ROOM);
    assert_eq!(r, 0, "{said:?}");
    let asked: Vec<u64> = n.asked.lock().unwrap().iter().filter(|(f, _)| f == "p.run").map(|a| a.1).collect();
    assert_eq!(asked.last(), Some(&120_000), "{asked:?}");
    assert_eq!(fs::read(said[1]["files"][1]["path"].as_str().unwrap()).unwrap(), gpu());
    assert!(!p.cache().iter().any(|f| f.starts_with("p.run")), "{:?}", p.cache());
}

#[test]
fn offline_wrong_bytes_and_a_full_disk_have_their_words() {
    let n = net();
    let p = Pc::new("faults", &n.at);
    let (r, said) = p.run(&["--usb", "0bda:b85b:bt", "--accept-licence", &p.accept(1)], &ALL, ROOM);
    assert_eq!((r, &said[1]["code"]), (1, &json!("wrong-file")), "{said:?}");
    assert!(!p.cache().iter().any(|f| f.starts_with("bad.bin")));
    let gpu_only = ["--pci", "10de:2484", "--accept-licence", &p.accept(2)];
    let before = n.asked.lock().unwrap().len();
    let need = (package().len() + 2 * gpu().len() + (100 << 20)) as u64;
    let had: u64 = fs::read_dir(p.d.join("cache/firmware")).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).sum();
    let (r, said) = p.run(&gpu_only, &ALL, need - had - 1);
    assert_eq!((r, &said[1]), (1, &json!({"event": "error", "code": "disk-full", "needed_mb": (need - had) >> 20, "free_mb": (need - had - 1) >> 20})));
    assert_eq!(n.asked.lock().unwrap().len(), before, "said before anything is fetched");
    assert_eq!(p.run(&gpu_only, &ALL, need - had).0, 0);
    // nobody listens at port 1
    let q = Pc::new("offline", "http://127.0.0.1:1");
    let (r, said) = q.run(&["--pci", "8086:0001"], &ALL, ROOM);
    assert_eq!((r, &said[1]["code"]), (1, &json!("offline")), "{said:?}");
}

fn names(said: &Value) -> Vec<&str> {
    said["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap().rsplit('/').next().unwrap()).collect()
}

const WIFI: [&str; 4] = ["A", "d-note", "one.bin", "two.bin"];

/// "Ready" for the Wi-Fi card alone would hide the question about the graphics card.
#[test]
fn the_question_about_one_card_comes_before_the_files_of_another() {
    let n = net();
    let p = Pc::new("both", &n.at).unasked();
    p.keeps_wifi();
    let pci = ["--pci", "8086:0001,10de:2484"];
    let (r, said) = p.run(&pci, &ALL, ROOM);
    let mut makers: Vec<(Value, Value)> = said[0]["makers"].as_array().unwrap().iter().map(|m| (m["ask"].clone(), m["bytes"].clone())).collect();
    makers.sort_by_key(|m| m.1.as_u64());
    assert_eq!(makers, [(json!(false), json!(0)), (json!(true), json!(package().len()))]);
    assert_eq!((r, said.len()), (3, 1), "only the licence, nothing is ready: {said:?}");
    assert_eq!(p.cache(), ["G"], "nothing is fetched before the answer");
    // a no to the licence still adds the other card's files
    let (r, said) = p.run(&[pci[0], pci[1], "--unasked"], &ALL, ROOM);
    assert_eq!((r, names(&said[1])), (0, WIFI.to_vec()));
    assert!(!n.asked.lock().unwrap().iter().any(|(f, _)| f == "p.run"));
    // a yes adds both
    let (r, said) = p.run(&[pci[0], pci[1], "--accept-licence", &p.accept(2)], &ALL, ROOM);
    assert_eq!((r, names(&said[1]).len()), (0, 6), "{said:?}");
}

#[test]
fn a_card_nobody_is_asked_about_is_ready_at_once() {
    let n = net();
    let p = Pc::new("unasked", &n.at).unasked();
    let (r, said) = p.run(&["--pci", "8086:0001"], &ALL, 100 << 20);
    assert_eq!((r, &said[1]["code"]), (1, &json!("disk-full")), "its room counts without a yes, too");
    let (r, said) = p.run(&["--pci", "8086:0001"], &ALL, ROOM);
    assert_eq!((r, names(&said[1])), (0, WIFI.to_vec()));
}

/// Without the internet: what this PC has goes in, only the card whose files are missing waits, and no server is tried.
#[test]
fn offline_adds_what_this_pc_has() {
    let n = net();
    let p = Pc::new("without", &n.at).unasked();
    p.keeps_wifi();
    let (r, said) = p.run(&["--offline", "--pci", "8086:0001,10de:2484"], &ALL, ROOM);
    assert_eq!((r, names(&said[1])), (0, WIFI.to_vec()), "{said:?}");
    let (r, said) = p.run(&["--offline", "--pci", "10de:2484"], &ALL, ROOM);
    assert_eq!((r, &said[1]["code"]), (1, &json!("offline")));
    // damaged on the disk: that is not "the wrong files were downloaded"
    fs::remove_dir_all(p.d.join("cache")).unwrap();
    let whole = fs::read(&p.kept).unwrap();
    let at = whole.windows(18).position(|w| w == b"bytes of d/two.bin").unwrap();
    let mut b = whole;
    b[at] ^= 1;
    fs::write(&p.kept, b).unwrap();
    let (r, said) = p.run(&["--offline", "--pci", "8086:0001"], &ALL, ROOM);
    assert_eq!((r, &said[1]["code"]), (1, &json!("offline")), "{said:?}");
    assert_eq!(n.asked.lock().unwrap().len(), 0, "no server");
    // online the same file is mended by a download
    let (r, said) = p.run(&["--pci", "8086:0001"], &ALL, ROOM);
    assert_eq!((r, names(&said[1])), (0, WIFI.to_vec()));
    assert_eq!(n.asked.lock().unwrap().iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["d/two.bin"]);
}
