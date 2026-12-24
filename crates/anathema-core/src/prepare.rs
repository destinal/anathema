//! `prepare`: the new files of an update of the whole system, made on the PC itself while macOS runs. Apple's programs
//! come from Apple and are translated here, so an update of ours holds nothing of Apple's: `--kit` is our part of it (the
//! translator, the drivers, `recipe.json` with how each file is made), `--parts` the signed list of what has to come out.
//!
//! * Every file goes to `--out` under its last name only once it has the hash the list names. So a run that is stopped or
//!   loses power is started again and does what is missing, and nobody has to believe a record about it.
//! * A file that comes out wrong ends the run by name. There is no second way to make it.
//! * Room is looked at before the first byte is fetched, and before each batch of programs.

use crate::ev;
use anathema_media::sysindex::{Files, Index};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const GB: u64 = 1 << 30;
/// macOS and the person go on using the disk meanwhile
const RESERVE: u64 = 2 * GB;
/// what the Kernel Debug Kit's part and the work on the collection take
const LINKING: u64 = 3 * GB / 2;
/// The biggest programs come first and take minutes, the small ones seconds: a stop costs one batch.
const BATCH: usize = 64;

struct Recipe {
    source: String,
    /// path on the volume (without the first /) and size of the finished program
    translate: BTreeMap<String, u64>,
    /// a file of this Mac with other bytes in some places
    patch: BTreeMap<String, Vec<(u64, Vec<u8>)>>,
    /// a file of this Mac under another name
    copy: BTreeMap<String, String>,
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.is_ascii() && s.len() % 2 == 0).then(|| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect())?
}

impl Recipe {
    fn parse(b: &[u8]) -> Result<Recipe> {
        let v: Value = serde_json::from_slice(b)?;
        ensure!(v["format"] == 1, "recipe.json has an unknown format");
        let map = |k: &str| v[k].as_object().with_context(|| format!("recipe.json has no {k}"));
        let mut patch = BTreeMap::new();
        for (p, l) in map("patch")? {
            let one = |x: &Value| Some((x["at"].as_u64()?, unhex(x["new"].as_str()?)?));
            patch.insert(p.clone(), l.as_array().and_then(|l| l.iter().map(one).collect::<Option<Vec<_>>>()).with_context(|| format!("the patches of {p}"))?);
        }
        Ok(Recipe {
            source: v["source"].as_str().context("recipe.json has no source")?.to_string(),
            translate: map("translate")?.iter().map(|(k, n)| Some((k.clone(), n.as_u64()?))).collect::<Option<_>>().context("translate in recipe.json")?,
            patch,
            copy: map("copy")?.iter().map(|(k, n)| Some((k.clone(), n.as_str()?.to_string()))).collect::<Option<_>>().context("copy in recipe.json")?,
        })
    }
}

/// path (with the first /) and hash of every file that has to be there at the end
fn wanted(b: &[u8]) -> Result<BTreeMap<String, String>> {
    let v: Value = serde_json::from_slice(b)?;
    let mut out = BTreeMap::new();
    for f in v["files"].as_array().context("the list has no files")? {
        let path = f["path"].as_str().context("a file without a path")?;
        ensure!(path.starts_with('/') && !path.split('/').any(|c| c == ".." || c == "."), "{path} is not the place of a system file");
        if let Some(h) = f["new"].as_str() {
            out.insert(path.to_string(), h.to_string());
        }
    }
    Ok(out)
}

fn hash_of(p: &Path) -> Result<Option<String>> {
    let mut f = match File::open(p) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| p.display().to_string()),
    };
    let (mut h, mut b) = (Sha256::new(), vec![0u8; 1 << 20]);
    loop {
        match f.read(&mut b).with_context(|| p.display().to_string())? {
            0 => return Ok(Some(format!("{:x}", h.finalize()))),
            n => h.update(&b[..n]),
        }
    }
}

/// `phase` of the whole and how far it is, 0 to 1.
fn say(phase: &str, done: u64, total: u64) {
    ev::emit(json!({"event": "prepare", "phase": phase, "done": done, "total": total}));
}

fn enough_room(dir: &Path, need: u64) -> Result<()> {
    let free = crate::fetch::free_space(dir).context("the free space of the disk")?;
    ev::emit(json!({"event": "room", "need": need, "free": free}));
    if free < need {
        let gb = |n: u64| n.div_ceil(1_000_000_000);
        return crate::fail("no-space", format!("This update needs {} GB of free space, and there are {} GB", gb(need), free / 1_000_000_000), "free some space and start the update again");
    }
    Ok(())
}

/// Not finished until it has its last name, and on the disk by then.
fn part_of(to: &Path) -> Result<PathBuf> {
    fs::create_dir_all(to.parent().context("no folder")?)?;
    let mut n = to.as_os_str().to_owned();
    n.push(".part");
    let p = PathBuf::from(n);
    let _ = fs::remove_file(&p);
    Ok(p)
}

fn finish(part: &Path, to: &Path, want: &str, what: &str) -> Result<()> {
    let is = hash_of(part)?.unwrap_or_default();
    if is != want {
        ev::log(format!("{}: {is} instead of {want}", to.display()));
        let _ = fs::remove_file(part);
        return crate::fail("wrong-file", format!("{what} could not be prepared correctly"), "nothing on this Mac was changed");
    }
    File::open(part)?.sync_all()?;
    fs::rename(part, to).with_context(|| to.display().to_string())
}

/// A copy that takes no room on APFS.
fn clone(from: &Path, to: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
        // SAFETY: NUL terminated paths
        if unsafe { libc::clonefile(c(from)?.as_ptr(), c(to)?.as_ptr(), 0) } == 0 {
            return Ok(());
        }
    }
    fs::copy(from, to).map(|_| ()).with_context(|| from.display().to_string())
}

/// Apple's files that are missing or damaged in `dir`. The server or the line may fail for a while: what came is kept.
fn originals(source: &str, index: &Index, paths: &[&str], dir: &Path) -> Result<()> {
    let total: u64 = paths.iter().map(|p| index.files.get(*p).map_or(0, |f| f.size)).sum();
    let mut left: Vec<&str> = Vec::new();
    for &p in paths {
        let want = index.files.get(p).with_context(|| format!("{p} is not in the index"))?;
        if hash_of(&dir.join(p))?.as_deref() != Some(&want.sha256) {
            left.push(p);
        }
    }
    let size = |l: &[&str]| l.iter().map(|p| index.files[*p].size).sum::<u64>();
    let mut failed = 0;
    while !left.is_empty() {
        let mut got = HashSet::new();
        let mut have = total - size(&left);
        say("fetch", have, total);
        let r = anathema_media::m27::open_any(source).and_then(|src| {
            Files::open(src, index)?.read(left.iter().copied(), &mut |p, data| {
                let to = dir.join(p);
                let part = part_of(&to)?;
                fs::write(&part, &data).with_context(|| to.display().to_string())?;
                fs::rename(&part, &to)?;
                have += data.len() as u64;
                got.insert(p.to_string());
                say("fetch", have, total);
                Ok(())
            })
        });
        left.retain(|p| !got.contains(*p));
        let Err(e) = r else { break };
        // a full disk doesn't get better by waiting
        enough_room(dir, size(&left) + GB / 4)?;
        failed = if got.is_empty() { failed + 1 } else { 1 };
        if failed > 5 {
            return crate::fail("network", format!("Apple's files could not be downloaded ({e:#})"), "check the internet connection and start the update again: it goes on where it stopped");
        }
        ev::warn(format!("fetching Apple's files: {e:#}; trying again"));
        std::thread::sleep(Duration::from_secs(5 << failed));
    }
    Ok(())
}

pub fn run(a: &crate::Args) -> Result<()> {
    let (kit, out, keep) = (PathBuf::from(a.need("kit")?), PathBuf::from(a.need("out")?), PathBuf::from(a.need("work")?));
    let system = a.path("system").unwrap_or_else(|| "/".into());
    let list = wanted(&fs::read(a.need("parts")?)?)?;
    let recipe = Recipe::parse(&fs::read(kit.join("recipe.json"))?).context("recipe.json")?;
    let index = Index::parse(&fs::read_to_string(kit.join("files.txt"))?)?;
    let source = a.opt("source").unwrap_or(&recipe.source).to_string();
    let collection = a.need("collection-sha256")?;
    for d in [&out, &keep] {
        fs::create_dir_all(d)?;
    }
    let under = |root: &Path, p: &str| root.join(p.trim_start_matches('/'));

    // what an earlier run left; how much of both has been read is all there is to say meanwhile
    let mut todo = Vec::new();
    for (i, (p, want)) in list.iter().enumerate() {
        say("look", i as u64, list.len() as u64);
        if hash_of(&under(&out, p))?.as_ref() != Some(want) {
            todo.push(p.as_str());
        }
    }
    let programs: Vec<&str> = todo.iter().map(|p| p.trim_start_matches('/')).filter(|p| recipe.translate.contains_key(*p)).collect();
    let fetch: u64 = programs.iter().filter(|p| !keep.join("originals").join(p).is_file()).map(|p| index.files.get(*p).map_or(0, |f| f.size)).sum();
    let made: u64 = programs.iter().map(|p| recipe.translate[*p]).sum();
    let boot = keep.join("boot/xkc.bin");
    let link = hash_of(&boot)?.as_deref() != Some(collection);
    enough_room(&out, fetch + made + if link { LINKING } else { 0 } + RESERVE)?;

    originals(&source, &index, &programs, &keep.join("originals"))?;

    let tools = crate::root::Tools { m27aot: kit.join("bin/m27aot"), rt: kit.join("rt"), system: system.clone(), libraries: a.path("libraries").unwrap_or_else(|| system.clone()) };
    // which imports count as there depends on all programs of the update, also those an earlier run made
    let all: HashSet<String> = recipe.translate.keys().cloned().collect();
    let jobs = match a.opt("jobs") {
        Some(j) => j.parse().context("--jobs")?,
        None => std::thread::available_parallelism().map_or(4, |n| n.get()),
    };
    let mut queue: Vec<(u64, &str)> = programs.iter().map(|p| (index.files[*p].size, *p)).collect();
    queue.sort_by_key(|q| (std::cmp::Reverse(q.0), q.1));
    let total: u64 = recipe.translate.keys().filter_map(|p| index.files.get(p)).map(|f| f.size).sum();
    let mut done = total - queue.iter().map(|q| q.0).sum::<u64>();
    let work = keep.join("work");
    while !queue.is_empty() {
        say("translate", done, total);
        let mut n = 0;
        let mut bytes = 0;
        while n < queue.len() && n < BATCH && (n < jobs * 2 || bytes < total / 40) {
            bytes += queue[n].0;
            n += 1;
        }
        let batch: Vec<(u64, &str)> = queue.drain(..n).collect();
        enough_room(&out, batch.iter().map(|b| recipe.translate[b.1]).sum::<u64>() * 2 + GB / 2)?;
        let _ = fs::remove_dir_all(&work);
        let part: Vec<_> = batch.iter().map(|b| (b.1.to_string(), crate::inputs::Loc::whole(keep.join("originals").join(b.1)))).collect();
        let failed = crate::root::translate_part(&tools, &part, &all, jobs, &work)?;
        for (_, p) in &batch {
            if failed.contains(*p) {
                return crate::fail("wrong-file", format!("/{p} could not be prepared correctly"), "nothing on this Mac was changed");
            }
            let to = out.join(p);
            let tmp = part_of(&to)?;
            fs::rename(work.join(crate::root::finished(p)), &tmp)?;
            finish(&tmp, &to, &list[&format!("/{p}")], &format!("/{p}"))?;
        }
        done += bytes;
    }
    let _ = fs::remove_dir_all(&work);
    say("translate", total, total);

    for p in todo.iter().filter(|p| !recipe.translate.contains_key(p.trim_start_matches('/'))) {
        let to = under(&out, p);
        let part = part_of(&to)?;
        if let Some(l) = recipe.patch.get(*p) {
            clone(&under(&system, p), &part)?;
            let f = fs::OpenOptions::new().write(true).open(&part)?;
            l.iter().try_for_each(|(at, b)| f.write_all_at(b, *at))?;
            f.sync_all()?;
        } else {
            let from = match recipe.copy.get(*p) {
                Some(q) => under(&system, q),
                None => under(&kit.join("files"), p),
            };
            clone(&from, &part)?;
        }
        finish(&part, &to, &list[*p], p)?;
    }

    if link {
        say("link", 0, 1);
        let to = keep.join("link");
        let _ = fs::remove_dir_all(&to);
        fs::create_dir_all(&to)?;
        fs::copy(kit.join(crate::build::TRUST_CACHE), to.join(crate::build::TRUST_CACHE))?;
        crate::kc::link_from(&keep.join("kdk-cache"), &kit.join("assets"), &to, &to.join("made"))?;
        let part = part_of(&boot)?;
        fs::rename(to.join("made/xkc.bin"), &part)?;
        finish(&part, &boot, collection, "The driver collection")?;
        fs::remove_dir_all(&to)?;
        // it is part of what the next update starts from only as Apple's download, and that is small
        let _ = fs::remove_dir_all(keep.join("kdk-cache"));
    }
    File::open(&out)?.sync_all()?;
    say("link", 1, 1);
    std::io::stdout().flush()?;
    Ok(())
}
