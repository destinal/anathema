//! The parts of the kernel collection. The installer packs what it links the collection from (the patched kernel, the
//! kexts after our patches, x86_64 only, and the linker's options) and links the collection from exactly that, so the
//! installed system can make the same collection again with one more driver in it, in seconds and without Apple's
//! Kernel Debug Kit. The parts are mostly Apple's files: they stay on the PC they were made on.
//!
//! `parts.tgz` is a tar of `kernel`, `link.json`, `ext<N>/...` and `ov/...`; `parts.json` beside it says what it belongs to.

use crate::bundles::find_bundles;
use crate::link::{link, Config, Output};
use crate::macho::x86_64_slice;
use anathema_media::{hash, trustcache};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value as J};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

pub const ARCHIVE: &str = "parts.tgz";
pub const RECORD: &str = "parts.json";
const FORMAT: u64 = 1;
const KERNEL: &str = "kernel";
const OPTIONS: &str = "link.json";
/// More than the parts can be, so that a damaged archive can't fill the drive.
const MOST_BYTES: u64 = 512 << 20;

/// What a set of parts belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// of the archive
    pub sha256: String,
    /// of the collection they make, with no list of system programs in it (see [`bare`])
    pub collection: String,
    pub kernel: String,
    pub kexts: u64,
    /// the second collection of an installation whose PC has a card of a driver no real PC has run yet
    pub without_new: Option<WithoutNew>,
}

/// The collection that takes over when the new drivers stop the start: which one it is and the ids it does without.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithoutNew {
    pub collection: String,
    pub drivers: Vec<String>,
}

impl Record {
    /// Whether the parts belong to the collection `xkc`: the drivers of the parts that it does without, None when it is
    /// another collection.
    pub fn made(&self, xkc: &[u8]) -> Option<&[String]> {
        let bare = bare(xkc).ok()?;
        if bare == self.collection {
            return Some(&[]);
        }
        self.without_new.as_ref().filter(|w| w.collection == bare).map(|w| &w.drivers[..])
    }
    pub fn to_json(&self) -> String {
        let mut j = json!({"v": FORMAT, "sha256": self.sha256, "collection": self.collection, "kernel": self.kernel, "kexts": self.kexts});
        if let Some(w) = &self.without_new {
            j["without_new"] = json!({"collection": w.collection, "drivers": w.drivers});
        }
        serde_json::to_string_pretty(&j).expect("plain values") + "\n"
    }
    pub fn from_json(text: &str) -> Result<Record> {
        let j: J = serde_json::from_str(text).context("the record of the parts")?;
        ensure!(j["v"] == FORMAT, "the parts have a format this program doesn't know");
        let s = |k: &str| j[k].as_str().map(str::to_string).with_context(|| format!("the record of the parts has no {k}"));
        let without_new = match &j["without_new"] {
            J::Null => None,
            w => Some(WithoutNew {
                collection: w["collection"].as_str().context("the record of the parts is damaged")?.to_string(),
                drivers: w["drivers"].as_array().into_iter().flatten().filter_map(J::as_str).map(str::to_string).collect(),
            }),
        };
        Ok(Record { sha256: s("sha256")?, collection: s("collection")?, kernel: s("kernel")?, kexts: j["kexts"].as_u64().unwrap_or(0), without_new })
    }
}

/// The checksum of a collection apart from its list of system programs, which is every installation's own.
pub fn bare(xkc: &[u8]) -> Result<String> {
    let mut x = xkc.to_vec();
    trustcache::clear(&mut x)?;
    Ok(hash::sha256(&x))
}

fn options(cfg: &Config) -> J {
    let two = |v: &[(String, String)]| v.iter().map(|(a, b)| json!([a, b])).collect::<Vec<J>>();
    json!({
        "ext": cfg.ext.len(), "base": cfg.base, "roots": cfg.roots, "no_start": cfg.no_start, "strip": two(&cfg.strip),
        "overrides": cfg.overrides.iter().map(|(b, p)| json!([b, p.file_name().unwrap_or_default().to_string_lossy()])).collect::<Vec<J>>(),
        "drop_personality": two(&cfg.drop_personality), "set_true": two(&cfg.set_true), "rename": two(&cfg.rename),
        "personality_string": cfg.personality_string.iter().map(|(a, b, c, d)| json!([a, b, c, d])).collect::<Vec<J>>(),
        "add_lib": cfg.add_lib.iter().map(|(a, b, c)| json!([a, b, c])).collect::<Vec<J>>(),
        "drop_lib": cfg.drop_lib, "codeless": cfg.codeless, "prefer_last": cfg.prefer_last, "undefer": cfg.undefer,
    })
}

/// The linker's options for parts unpacked in `dir`.
pub fn config(dir: &Path) -> Result<Config> {
    let j: J = serde_json::from_slice(&fs::read(dir.join(OPTIONS)).context("the parts have no options")?)?;
    let strs = |v: &J| -> Vec<String> { v.as_array().into_iter().flatten().map(|s| s.as_str().unwrap_or("").to_string()).collect() };
    let rows = |k: &str, n: usize| -> Result<Vec<Vec<String>>> {
        let r: Vec<Vec<String>> = j[k].as_array().into_iter().flatten().map(strs).collect();
        ensure!(r.iter().all(|r| r.len() == n), "the parts' option {k} is damaged");
        Ok(r)
    };
    let two = |k: &str| -> Result<Vec<(String, String)>> { Ok(rows(k, 2)?.into_iter().map(|r| (r[0].clone(), r[1].clone())).collect()) };
    let exts = j["ext"].as_u64().filter(|n| *n < 16).context("the parts' option ext is damaged")?;
    Ok(Config {
        kernel: dir.join(KERNEL),
        ext: (0..exts).map(|i| dir.join(format!("ext{i}"))).collect(),
        overrides: two("overrides")?.into_iter().map(|(b, p)| (b, dir.join("ov").join(p))).collect(),
        base: j["base"].as_u64().context("the parts' option base is damaged")?,
        roots: strs(&j["roots"]),
        no_start: strs(&j["no_start"]),
        strip: two("strip")?,
        drop_personality: two("drop_personality")?,
        set_true: two("set_true")?,
        personality_string: rows("personality_string", 4)?.into_iter().map(|r| (r[0].clone(), r[1].clone(), r[2].clone(), r[3].clone())).collect(),
        rename: two("rename")?,
        drop_lib: strs(&j["drop_lib"]),
        add_lib: rows("add_lib", 3)?.into_iter().map(|r| (r[0].clone(), r[1].clone(), r[2].clone())).collect(),
        codeless: strs(&j["codeless"]),
        prefer_last: strs(&j["prefer_last"]),
        undefer: strs(&j["undefer"]),
        score: Vec::new(),
        kpi_error: false,
    })
}

/// The files of the parts: everything the link of `cfg` read, by its place in the archive.
fn gather(cfg: &Config, linked: &Output) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    let slash = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    files.insert(KERNEL.to_string(), fs::read(&cfg.kernel).with_context(|| cfg.kernel.display().to_string())?);
    files.insert(OPTIONS.to_string(), serde_json::to_vec_pretty(&options(cfg))?);
    let ov: Vec<&PathBuf> = cfg.overrides.iter().map(|(_, p)| p).collect();
    for c in &linked.chosen {
        let b = &c.bundle;
        let at = if ov.contains(&&b.path) {
            format!("ov/{}", b.path.file_name().context("a kext without a name")?.to_string_lossy())
        } else {
            let i = cfg.ext.iter().position(|e| *e == b.root).with_context(|| format!("{}: from no folder of the link", c.id))?;
            format!("ext{i}/{}", slash(b.path.strip_prefix(&b.root)?))
        };
        let mut put = |p: &Path, data: Vec<u8>| -> Result<()> {
            ensure!(files.insert(format!("{at}/{}", slash(p.strip_prefix(&b.path)?)), data).is_none(), "{} is there twice", p.display());
            Ok(())
        };
        put(&b.plist, fs::read(&b.plist)?)?;
        if let Some(x) = &c.exe {
            let raw = fs::read(x).with_context(|| x.display().to_string())?;
            put(x, x86_64_slice(&raw).unwrap_or(raw))?;
        }
    }
    Ok(files)
}

/// Packs what `cfg` links into `dir` as [`ARCHIVE`] and [`RECORD`]. The kexts must not hold a list of system programs yet.
pub fn pack(cfg: &Config, dir: &Path) -> Result<(Record, Output)> {
    pack_with_new(cfg, &[], dir)
}

/// The same for a collection in which the drivers `new` may stop the start: the record knows the one without them too.
pub fn pack_with_new(cfg: &Config, new: &[String], dir: &Path) -> Result<(Record, Output)> {
    let linked = link(cfg)?;
    ensure!(matches!(trustcache::embedded(&linked.xkc), Ok(None) | Err(_)), "the parts would carry an installation's own list of system programs");
    // what the link left out on purpose (rebind) isn't in the parts, so it's no root of theirs: their link would call it unknown
    let mut packed = cfg.clone();
    packed.roots.retain(|r| linked.chosen.iter().any(|c| c.id == *r));
    let files = gather(&packed, &linked)?;
    fs::create_dir_all(dir)?;
    let path = dir.join(ARCHIVE);
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(fs::File::create(&path)?, flate2::Compression::new(6)));
    for (name, data) in &files {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_mtime(0);
        tar.append_data(&mut h, name, &data[..])?;
    }
    tar.into_inner()?.finish()?.flush()?;
    let mut record = Record {
        sha256: hash::sha256(&fs::read(&path)?),
        collection: bare(&finish(linked.xkc.clone())?)?,
        kernel: hash::sha256(&files[KERNEL]),
        kexts: linked.chosen.len() as u64,
        without_new: None,
    };
    fs::write(dir.join(RECORD), record.to_json())?;
    if new.is_empty() {
        return Ok((record, linked));
    }
    // Made the way everybody makes it later: from the parts, with the drivers' folders gone. Without its root alone a driver
    // came back when an Apple kext is bound to it (rebind), and the installation stopped at a collection the record didn't know.
    let less = dir.join("without-new");
    let _ = fs::remove_dir_all(&less);
    unpack(dir, &less)?;
    leave_out(&less, new)?;
    let xkc = link(&config(&less)?).context("linking the kexts without the new drivers")?.xkc;
    fs::remove_dir_all(&less)?;
    record.without_new = Some(WithoutNew { collection: bare(&finish(xkc)?)?, drivers: new.to_vec() });
    fs::write(dir.join(RECORD), record.to_json())?;
    Ok((record, linked))
}

/// The record beside the archive in `dir`; None when there are no parts.
pub fn record(dir: &Path) -> Result<Option<Record>> {
    match fs::read_to_string(dir.join(RECORD)) {
        Ok(t) => Record::from_json(&t).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Checks the parts in `dir` against their record and unpacks them into the empty or new folder `to`.
pub fn unpack(dir: &Path, to: &Path) -> Result<Record> {
    let record = record(dir)?.context("there are no parts")?;
    let packed = fs::read(dir.join(ARCHIVE)).context("the parts are gone")?;
    ensure!(hash::sha256(&packed) == record.sha256, "the parts are damaged");
    let mut room = MOST_BYTES;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(&packed[..]));
    for e in tar.entries()? {
        let mut e = e?;
        let rel = e.path()?.into_owned();
        ensure!(e.header().entry_type().is_file() && !rel.as_os_str().is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_))), "the parts hold something else than files: {}", rel.display());
        room = room.checked_sub(e.size()).context("the parts are too big")?;
        let path = to.join(&rel);
        fs::create_dir_all(path.parent().context("a file without a folder")?)?;
        let mut data = Vec::with_capacity(e.size() as usize);
        e.read_to_end(&mut data)?;
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        f.write_all(&data)?;
    }
    drop_unknown_roots(to)?;
    Ok(record)
}

/// The installers of 0.1.3 and 0.1.4 put the words of their list's comments and a mistyped id among the roots, and their link
/// skipped what it didn't know. Today's stops there, and nobody could add a driver on those PCs any more. The archive was just
/// checked: a root without a kext in it never was in this collection either.
fn drop_unknown_roots(dir: &Path) -> Result<()> {
    let cfg = config(dir)?;
    let mut known: Vec<String> = find_bundles(&cfg.ext).into_iter().map(|(id, _)| id).collect();
    known.extend(cfg.overrides.into_iter().map(|(id, _)| id));
    if cfg.roots.iter().all(|r| known.contains(r)) {
        return Ok(());
    }
    let at = dir.join(OPTIONS);
    let mut j: J = serde_json::from_slice(&fs::read(&at)?)?;
    j["roots"] = cfg.roots.iter().filter(|r| known.contains(r)).cloned().collect();
    fs::write(&at, serde_json::to_vec_pretty(&j)?)?;
    Ok(())
}

/// Takes the drivers `gone` out of the parts unpacked in `dir`. Their folders go too: whoever adds a driver keeps
/// everything that is there (`add::check`).
pub fn leave_out(dir: &Path, gone: &[String]) -> Result<()> {
    if gone.is_empty() {
        return Ok(());
    }
    for (id, b) in find_bundles(&config(dir)?.ext) {
        if gone.contains(&id) && b.path.exists() {
            fs::remove_dir_all(&b.path).with_context(|| b.path.display().to_string())?;
        }
    }
    let at = dir.join(OPTIONS);
    let mut j: J = serde_json::from_slice(&fs::read(&at)?)?;
    if let Some(r) = j["roots"].as_array_mut() {
        r.retain(|r| !gone.iter().any(|g| r == g.as_str()));
    }
    fs::write(&at, serde_json::to_vec_pretty(&j)?)?;
    Ok(())
}

/// IONDRV waits on a timestamp that never comes, in two places.
pub const IONDRV_WAITS: [u8; 10] = [0x48, 0xb8, 0x6c, 0x63, 0x65, 0x64, 0xaa, 0xaa, 0xaa, 0xaa];

/// What every collection of ours gets after the link.
pub fn finish(mut xkc: Vec<u8>) -> Result<Vec<u8>> {
    let sites: Vec<usize> = xkc.windows(IONDRV_WAITS.len()).enumerate().filter(|(_, w)| *w == IONDRV_WAITS).map(|(i, _)| i).collect();
    // only the tests' collections have no IONDRV
    if !sites.is_empty() && sites.len() != 2 {
        bail!("expected 2 IONDRV timing sites, found {}", sites.len());
    }
    for i in sites {
        xkc[i + 6..i + 10].fill(0);
    }
    Ok(xkc)
}

/// The collection of `linked`, ready to start, with an installation's `list` of system programs.
pub fn complete(linked: Output, list: &[u8]) -> Result<Vec<u8>> {
    let mut xkc = finish(linked.xkc)?;
    trustcache::embed(&mut xkc, list)?;
    Ok(xkc)
}
