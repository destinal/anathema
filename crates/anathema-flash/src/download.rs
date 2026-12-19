//! Gets the signed sums and the image of a release. The image is resumable (`<name>.part` plus a Range request), hashed
//! while it arrives, and kept only when its SHA-256 is the one in the signed sums.
//!
//! A source is an https base URL, or a folder (a path or `file://`), which the tests and an offline copy use. Both
//! give the same bytes and go through the same checks.

use crate::event::{Event, Sink};
use crate::sums::{self, Sums};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the releases of the installer are listed, newest first.
pub const RELEASES_API: &str = "https://api.github.com/repos/summythq/anathema/releases?per_page=30";
pub const TAG_PREFIX: &str = "installer-v";

/// The raw GPT/ESP image, zstd compressed; `write` unpacks it on the fly.
pub fn image_name(version: &str) -> String {
    format!("anathema-online-installer-{version}-x86_64.img.zst")
}

pub fn release_base(version: &str) -> String {
    format!("https://github.com/summythq/anathema/releases/download/{TAG_PREFIX}{version}/")
}

#[derive(Debug, Clone)]
pub struct Source {
    /// `https://…/` or a folder
    pub base: String,
    pub version: String,
    pub image: String,
}

impl Source {
    pub fn release(version: &str) -> Source {
        Source { base: release_base(version), version: version.to_string(), image: image_name(version) }
    }
}

fn is_http(base: &str) -> bool {
    base.starts_with("https://") || base.starts_with("http://")
}

fn local_dir(base: &str) -> PathBuf {
    PathBuf::from(base.strip_prefix("file://").unwrap_or(base))
}

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent("anathema-flash")
        .connect_timeout(Duration::from_secs(20))
        .timeout(None)
        .build()
        .map_err(|e| format!("starting the download: {e}"))
}

/// The newest published installer release, without the `installer-v` prefix.
pub fn latest_version() -> Result<String, String> {
    let v: serde_json::Value = client()?
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("asking GitHub for the newest installer: {e}"))?
        .json()
        .map_err(|e| format!("reading the list of releases: {e}"))?;
    pick_version(&v).ok_or_else(|| "no published installer release was found".to_string())
}

pub fn pick_version(releases: &serde_json::Value) -> Option<String> {
    releases.as_array()?.iter().find_map(|r| {
        if r["draft"].as_bool().unwrap_or(false) {
            return None;
        }
        let v = r["tag_name"].as_str()?.strip_prefix(TAG_PREFIX)?;
        let ok = v.split('.').count() == 3 && v.split('.').all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()));
        ok.then(|| v.to_string())
    })
}

fn small_file(src: &Source, name: &str, max: usize) -> Result<Vec<u8>, String> {
    if !is_http(&src.base) {
        let p = local_dir(&src.base).join(name);
        let mut buf = Vec::new();
        File::open(&p).map_err(|e| format!("opening {}: {e}", p.display()))?.take(max as u64 + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        if buf.len() > max {
            return Err(format!("{name} is too big"));
        }
        return Ok(buf);
    }
    let url = format!("{}{}", src.base, name);
    let r = client()?.get(&url).send().and_then(|r| r.error_for_status()).map_err(|e| format!("downloading {name}: {e}"))?;
    let mut buf = Vec::new();
    r.take(max as u64 + 1).read_to_end(&mut buf).map_err(|e| format!("downloading {name}: {e}"))?;
    if buf.len() > max {
        return Err(format!("{name} is too big"));
    }
    Ok(buf)
}

/// Downloads SHA256SUMS and its signature and checks the signature with the project key.
pub fn signed_sums(src: &Source) -> Result<Sums, String> {
    signed_sums_with(src, &sums::embedded_key())
}

/// The same with another key: only for tests, which cannot sign with the project's.
pub fn signed_sums_with(src: &Source, key: &ed25519_dalek::VerifyingKey) -> Result<Sums, String> {
    let text = small_file(src, "SHA256SUMS", sums::MAX_SUMS_BYTES)?;
    let sig = small_file(src, "SHA256SUMS.sig", 4096)?;
    sums::verify_signature(&text, &sig, key)?;
    let s = sums::parse(&text)?;
    if let Some(v) = &s.version {
        if *v != src.version {
            return Err(format!("the release says it is version {v}, not {}", src.version));
        }
    }
    Ok(s)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn sha256_file(p: &Path, mut on_bytes: impl FnMut(u64)) -> Result<String, String> {
    let mut f = File::open(p).map_err(|e| format!("opening {}: {e}", p.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 4 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("reading {}: {e}", p.display()))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        on_bytes(n as u64);
    }
    Ok(hex(&h.finalize()))
}

pub struct Fetched {
    pub path: PathBuf,
    pub sha256: String,
    pub version: String,
}

/// Signed sums, then the image into `cache` (reused when its hash already matches), then the check against the sums.
pub fn fetch(src: &Source, cache: &Path, out: &mut dyn Sink) -> Result<Fetched, String> {
    fetch_with_key(src, cache, out, &sums::embedded_key())
}

pub fn fetch_with_key(src: &Source, cache: &Path, out: &mut dyn Sink, key: &ed25519_dalek::VerifyingKey) -> Result<Fetched, String> {
    fs::create_dir_all(cache).map_err(|e| format!("creating {}: {e}", cache.display()))?;
    out.emit(Event::Step { id: "sums", title: "Checking the release signature".into() });
    let sums = signed_sums_with(src, key)?;
    let want = sums.digest_of(&src.image).ok_or_else(|| format!("the signed release does not list {}", src.image))?.to_string();
    out.emit(Event::Log(format!("release {} is signed by the Anathema key", src.version)));

    let target = cache.join(&src.image);
    if target.is_file() {
        out.emit(Event::Step { id: "verify-image", title: "Checking the image you already have".into() });
        let total = target.metadata().map(|m| m.len()).unwrap_or(0);
        let mut done = 0;
        let have = sha256_file(&target, |n| {
            done += n;
            out.emit(Event::Progress { done, total, unit: "bytes" });
        })?;
        if have == want {
            return Ok(Fetched { path: target, sha256: want, version: src.version.clone() });
        }
        out.emit(Event::Warn("the image on disk is not the signed one, downloading it again".into()));
        let _ = fs::remove_file(&target);
    }

    out.emit(Event::Step { id: "download", title: format!("Downloading {}", src.image) });
    let part = cache.join(format!("{}.part", src.image));
    download_part(src, &part, out)?;

    out.emit(Event::Step { id: "verify-image", title: "Checking the download".into() });
    let total = part.metadata().map(|m| m.len()).unwrap_or(0);
    let mut done = 0;
    let have = sha256_file(&part, |n| {
        done += n;
        out.emit(Event::Progress { done, total, unit: "bytes" });
    })?;
    if have != want {
        let _ = fs::remove_file(&part);
        return Err("the download does not match the signed checksum, so it was thrown away. Try again".into());
    }
    fs::rename(&part, &target).map_err(|e| format!("saving the image: {e}"))?;
    Ok(Fetched { path: target, sha256: want, version: src.version.clone() })
}

fn download_part(src: &Source, part: &Path, out: &mut dyn Sink) -> Result<(), String> {
    let have = part.metadata().map(|m| m.len()).unwrap_or(0);
    if !is_http(&src.base) {
        let from = local_dir(&src.base).join(&src.image);
        let mut f = File::open(&from).map_err(|e| format!("opening {}: {e}", from.display()))?;
        let total = f.metadata().map_err(|e| e.to_string())?.len();
        let start = if have <= total { have } else { 0 };
        f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
        let w = open_part(part, start)?;
        return copy_with_progress(&mut f, w, start, total, out);
    }
    let url = format!("{}{}", src.base, src.image);
    let c = client()?;
    let mut req = c.get(&url);
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let mut r = req.send().map_err(|e| format!("downloading the image: {e}"))?;
    let (start, total) = match r.status().as_u16() {
        206 => {
            let range = r.headers().get("content-range").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
            let total = range.rsplit('/').next().and_then(|t| t.parse::<u64>().ok()).unwrap_or(have + r.content_length().unwrap_or(0));
            (have, total)
        }
        200 => (0, r.content_length().unwrap_or(0)),
        // everything already there: ask nothing more and let the checksum decide
        416 => return Ok(()),
        s => return Err(format!("downloading the image: the server answered {s}")),
    };
    let w = open_part(part, start)?;
    copy_with_progress(&mut r, w, start, total, out)
}

fn open_part(part: &Path, start: u64) -> Result<File, String> {
    let mut f = OpenOptions::new().create(true).write(true).truncate(false).open(part).map_err(|e| format!("creating {}: {e}", part.display()))?;
    f.set_len(start).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    Ok(f)
}

fn copy_with_progress(from: &mut dyn Read, mut to: File, start: u64, total: u64, out: &mut dyn Sink) -> Result<(), String> {
    let mut buf = vec![0u8; 1 << 20];
    let mut done = start;
    let mut last = std::time::Instant::now();
    out.emit(Event::Progress { done, total, unit: "bytes" });
    loop {
        let n = from.read(&mut buf).map_err(|e| format!("downloading the image: {e}"))?;
        if n == 0 {
            break;
        }
        to.write_all(&buf[..n]).map_err(|e| format!("saving the image: {e}"))?;
        done += n as u64;
        if last.elapsed() >= Duration::from_millis(200) {
            out.emit(Event::Progress { done, total, unit: "bytes" });
            last = std::time::Instant::now();
        }
    }
    to.sync_all().map_err(|e| format!("saving the image: {e}"))?;
    out.emit(Event::Progress { done, total: total.max(done), unit: "bytes" });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Collect;

    #[test]
    fn newest_published_installer_release_wins() {
        let v = serde_json::json!([
            {"tag_name": "core-beta1", "draft": false},
            {"tag_name": "installer-v0.3.0", "draft": true},
            {"tag_name": "installer-v0.2.1", "draft": false},
            {"tag_name": "installer-v0.2.0", "draft": false},
        ]);
        assert_eq!(pick_version(&v).as_deref(), Some("0.2.1"));
        assert_eq!(pick_version(&serde_json::json!([{"tag_name": "installer-vx.y", "draft": false}])), None);
    }

    #[test]
    fn asset_names() {
        assert_eq!(image_name("0.1.0"), "anathema-online-installer-0.1.0-x86_64.img.zst");
        assert!(release_base("0.1.0").ends_with("/installer-v0.1.0/"));
    }

    #[test]
    fn resume_continues_a_part_file() {
        let dir = tempfile::tempdir().unwrap();
        let src_dir = dir.path().join("src");
        fs::create_dir(&src_dir).unwrap();
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(src_dir.join("a.img"), &data).unwrap();
        let part = dir.path().join("a.img.part");
        fs::write(&part, &data[..1_234_567]).unwrap();
        let src = Source { base: src_dir.display().to_string(), version: "0.1.0".into(), image: "a.img".into() };
        let mut sink = Collect::default();
        download_part(&src, &part, &mut sink).unwrap();
        assert_eq!(fs::read(&part).unwrap(), data);
    }
}
