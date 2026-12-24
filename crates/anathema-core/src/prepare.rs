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
/// The biggest programs come first and take minutes, the small ones seconds: a stop costs one batch.
const BATCH: usize = 64;

struct Recipe {
    source: String,
    /// path on the volume (without the first /) and size of the finished program
    translate: BTreeMap<String, u64>,
    /// a translated program the installer keeps under another name (both without the first /)
    place: BTreeMap<String, String>,
    /// bytes free beside Apple's files and the finished ones: work on the collection, and what macOS and the person write
    /// meanwhile. The release script counts the same number into what the app says before it starts.
    spare: u64,
    /// what really comes over the line: Apple's package can be read only in pieces, and those hold more than our files
    download: u64,
    /// a file of this Mac with other bytes in some places
    patch: BTreeMap<String, Vec<(u64, Vec<u8>)>>,
    /// a text of this Mac with more in some places, by where they are in the old one (a switch in one of Apple's plists)
    insert: BTreeMap<String, Vec<(u64, Vec<u8>)>>,
    /// libraries Apple has for arm64 only. The installer's import check looks at Apple's volume and leaves programs a
    /// weak import of them; here their translations are in place, and the programs would come out another way.
    absent: HashSet<String>,
    /// Apple's table of strings for the Software Update page, which gets the texts the installer gives it
    strings: HashSet<String>,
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
        let bytes = |m: &serde_json::Map<String, Value>| -> Result<BTreeMap<_, _>> {
            let one = |x: &Value| Some((x["at"].as_u64()?, unhex(x["new"].as_str()?)?));
            m.iter().map(|(p, l)| Ok((p.clone(), l.as_array().and_then(|l| l.iter().map(one).collect::<Option<Vec<_>>>()).with_context(|| format!("the patches of {p}"))?))).collect()
        };
        let names = |v: &Value| v.as_object().and_then(|m| m.iter().map(|(k, n)| Some((k.clone(), n.as_str()?.to_string()))).collect::<Option<BTreeMap<_, _>>>());
        let place = if v["place"].is_null() { BTreeMap::new() } else { names(&v["place"]).context("place in recipe.json")? };
        let set = |k: &str| match &v[k] {
            Value::Null => Ok(HashSet::new()),
            l => l.as_array().and_then(|l| l.iter().map(|x| x.as_str().map(String::from)).collect()).with_context(|| format!("{k} in recipe.json")),
        };
        Ok(Recipe {
            absent: set("absent")?,
            strings: set("strings")?,
            place,
            spare: v["spare"].as_u64().context("recipe.json has no spare")?,
            download: v["download"].as_u64().context("recipe.json has no download")?,
            source: v["source"].as_str().context("recipe.json has no source")?.to_string(),
            translate: map("translate")?.iter().map(|(k, n)| Some((k.clone(), n.as_u64()?))).collect::<Option<_>>().context("translate in recipe.json")?,
            patch: bytes(map("patch")?)?,
            insert: v["insert"].as_object().map_or_else(|| Ok(BTreeMap::new()), bytes)?,
            copy: names(&v["copy"]).context("copy in recipe.json")?,
        })
    }

    /// Where the translation of Apple's program `p` belongs.
    fn place_of<'a>(&'a self, p: &'a str) -> &'a str {
        self.place.get(p).map_or(p, |q| q)
    }

    /// The programs, by Apple's name for them, whose translation is among `todo` (paths with the first /).
    fn programs(&self, todo: &[&str]) -> Vec<&str> {
        let todo: HashSet<&str> = todo.iter().map(|p| p.trim_start_matches('/')).collect();
        self.translate.keys().map(String::as_str).filter(|p| todo.contains(self.place_of(p))).collect()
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

fn part_name(to: &Path) -> PathBuf {
    let mut n = to.as_os_str().to_owned();
    n.push(".part");
    n.into()
}

fn inserted(old: &[u8], more: &[(u64, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut from = 0;
    for (at, new) in more {
        out.extend_from_slice(old.get(from..*at as usize).context("an insertion outside the file")?);
        out.extend_from_slice(new);
        from = *at as usize;
    }
    out.extend_from_slice(&old[from..]);
    Ok(out)
}

/// Not finished until it has its last name, and on the disk by then.
fn part_of(to: &Path) -> Result<PathBuf> {
    fs::create_dir_all(to.parent().context("no folder")?)?;
    let p = part_name(to);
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

/// Safari's part of the system is a disk image of its own in Apple's package, not in the archive the index is about.
const APP: &str = "System/Cryptexes/App/";

/// Files of that image: it is small (some 40 MB) and comes whole. `work` is gone afterwards.
fn from_app_image(source: &str, paths: &[&str], work: &Path, put: &mut dyn FnMut(&str, &Path) -> Result<()>) -> Result<()> {
    let _ = fs::remove_dir_all(work);
    let inside = |p: &str| p[APP.len()..].to_string();
    let opts = anathema_media::m27::ExtractOpts { parts: vec!["cryptex-app".into()], filter: paths.iter().map(|p| inside(p)).collect(), work: Some(work.join("image")), ..Default::default() };
    anathema_media::m27::extract(source, work, &opts)?;
    for p in paths {
        put(p, &work.join("cryptex-app").join(inside(p)))?;
    }
    let _ = fs::remove_dir_all(work);
    Ok(())
}

/// `kit-index --source PACKAGE --build B --recipe recipe-part.json --out files.txt`, for whoever makes the update: where every
/// program of the recipe is in Apple's package. One that is not found stops the release, not each Mac.
pub fn kit_index(a: &crate::Args) -> Result<()> {
    let source = a.need("source")?;
    let recipe: Value = serde_json::from_slice(&fs::read(a.need("recipe")?)?)?;
    let want: Vec<&str> = recipe["translate"].as_object().context("the recipe has no programs")?.keys().map(String::as_str).collect();
    let mut ix = anathema_media::sysindex::make(anathema_media::m27::open_any(source)?, a.need("build")?, &|p| want.contains(&p))?;
    let app: Vec<&str> = want.iter().copied().filter(|p| p.starts_with(APP)).collect();
    let out = PathBuf::from(a.need("out")?);
    if !app.is_empty() {
        from_app_image(source, &app, &out.with_extension("app"), &mut |p, from| {
            let sha256 = hash_of(from)?.with_context(|| format!("{p} is not in the App image"))?;
            ix.files.insert(p.to_string(), anathema_media::sysindex::Place { at: 0, size: fs::metadata(from)?.len(), sha256 });
            Ok(())
        })?;
    }
    let lost: Vec<&&str> = want.iter().filter(|p| !ix.files.contains_key(**p)).collect();
    ensure!(lost.is_empty(), "not in Apple's package: {lost:?}");
    fs::write(&out, ix.format())?;
    // for make-kit.py --download, which adds the App image
    let bytes = Files::open(anathema_media::m27::open_any(source)?, &ix)?.cost(&(0..ix.chunks.len()).collect())?;
    println!("{} programs, {} chunks, {bytes} bytes to download, of the App image more", ix.files.len(), ix.chunks.len());
    Ok(())
}

/// Apple's files that are missing or damaged in `dir`. The server or the line may fail for a while: what came is kept.
fn originals(source: &str, index: &Index, paths: &[&str], dir: &Path, download: u64) -> Result<()> {
    let total: u64 = paths.iter().map(|p| index.files.get(*p).map_or(0, |f| f.size)).sum();
    let mut left: Vec<&str> = Vec::new();
    for &p in paths {
        let want = index.files.get(p).with_context(|| format!("{p} is not in the index"))?;
        if hash_of(&dir.join(p))?.as_deref() != Some(&want.sha256) {
            left.push(p);
        }
    }
    let size = |l: &[&str]| l.iter().map(|p| index.files[*p].size).sum::<u64>();
    // of the bytes the person was told about before it started
    let say = |have: u64| say("fetch", (have as f64 / total.max(1) as f64 * download as f64) as u64, download);
    let mut failed = 0;
    while !left.is_empty() {
        let mut got = HashSet::new();
        let mut have = total - size(&left);
        say(have);
        let (app, volume): (Vec<&str>, Vec<&str>) = left.iter().partition(|p| p.starts_with(APP));
        let r = if app.is_empty() { Ok(()) } else {
            from_app_image(source, &app, &dir.with_extension("app"), &mut |p, from| {
                let want = &index.files[p];
                ensure!(hash_of(from)?.as_deref() == Some(&want.sha256), "{p} is not the one in the index");
                let to = dir.join(p);
                fs::rename(from, part_of(&to)?)?;
                fs::rename(part_name(&to), &to)?;
                have += want.size;
                got.insert(p.to_string());
                say(have);
                Ok(())
            })
        };
        let r = r.and_then(|_| anathema_media::m27::open_any(source)).and_then(|src| {
            Files::open(src, index)?.read(volume.iter().copied(), &mut |p, data| {
                let to = dir.join(p);
                let part = part_of(&to)?;
                fs::write(&part, &data).with_context(|| to.display().to_string())?;
                fs::rename(&part, &to)?;
                have += data.len() as u64;
                got.insert(p.to_string());
                say(have);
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
    let programs = recipe.programs(&todo);
    let fetch: u64 = programs.iter().filter(|p| !keep.join("originals").join(p).is_file()).map(|p| index.files.get(*p).map_or(0, |f| f.size)).sum();
    let made: u64 = programs.iter().map(|p| recipe.translate[*p]).sum();
    let boot = keep.join("boot/xkc.bin");
    let link = hash_of(&boot)?.as_deref() != Some(collection);
    enough_room(&out, fetch + made + recipe.spare)?;

    originals(&source, &index, &programs, &keep.join("originals"), recipe.download)?;

    let tools = crate::root::Tools { m27aot: kit.join("bin/m27aot"), rt: kit.join("rt"), system: system.clone(), libraries: a.path("libraries").unwrap_or_else(|| system.clone()), absent: recipe.absent.clone() };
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
            let at = format!("/{}", recipe.place_of(p));
            let to = under(&out, &at);
            let tmp = part_of(&to)?;
            fs::rename(work.join(crate::root::finished(p)), &tmp)?;
            finish(&tmp, &to, &list[&at], &at)?;
        }
        done += bytes;
    }
    let _ = fs::remove_dir_all(&work);
    say("translate", total, total);

    let translated: HashSet<&str> = programs.iter().map(|p| recipe.place_of(p)).collect();
    for p in todo.iter().filter(|p| !translated.contains(p.trim_start_matches('/'))) {
        let to = under(&out, p);
        let part = part_of(&to)?;
        if let Some(l) = recipe.patch.get(*p) {
            clone(&under(&system, p), &part)?;
            let f = fs::OpenOptions::new().write(true).open(&part)?;
            l.iter().try_for_each(|(at, b)| f.write_all_at(b, *at))?;
            f.sync_all()?;
        } else if let Some(l) = recipe.insert.get(*p) {
            let old = under(&system, p);
            fs::write(&part, inserted(&fs::read(&old).with_context(|| old.display().to_string())?, l)?)?;
        } else if recipe.strings.contains(*p) {
            let old = under(&system, p);
            let new = anathema_rootapply::software_update_strings(&fs::read(&old).with_context(|| old.display().to_string())?)?;
            fs::write(&part, new.with_context(|| format!("{p} has nothing to change"))?)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    const RECIPE: &str = r#"{"format":1,"source":"https://x.apple.com/a.pkg","spare":7,"download":9,"translate":{"usr/libexec/ff":5,"usr/bin/x":6},
        "place":{"usr/libexec/ff":"usr/libexec/ff.real"},"patch":{},"copy":{}}"#;

    /// The installer keeps two of Apple's programs under names of its own: they are made here too, not handed out by us.
    #[test]
    fn a_renamed_program_is_made_under_apples_name() {
        let r = Recipe::parse(RECIPE.as_bytes()).unwrap();
        assert_eq!(r.programs(&["/usr/bin/x", "/usr/libexec/ff.real"]), ["usr/bin/x", "usr/libexec/ff"]);
        assert_eq!((r.place_of("usr/libexec/ff"), r.place_of("usr/bin/x")), ("usr/libexec/ff.real", "usr/bin/x"));
        // our own script has Apple's name
        assert!(r.programs(&["/usr/libexec/ff"]).is_empty());
    }

    #[test]
    fn a_switch_goes_into_a_text() {
        let r = Recipe::parse(RECIPE.replace(r#""copy":{}"#, r#""copy":{},"insert":{"/a.plist":[{"at":1,"new":"58"},{"at":3,"new":"595a"}]}"#).as_bytes()).unwrap();
        assert_eq!(inserted(b"abc", &r.insert["/a.plist"]).unwrap(), b"aXbcYZ");
        assert!(inserted(b"ab", &r.insert["/a.plist"]).is_err() && inserted(b"abc", &[(2, vec![]), (1, vec![])]).is_err());
        let plain = Recipe::parse(RECIPE.as_bytes()).unwrap();
        assert!(plain.insert.is_empty() && plain.absent.is_empty() && plain.strings.is_empty());
    }

    #[test]
    fn a_recipe_says_how_much_room_it_takes() {
        assert_eq!(Recipe::parse(RECIPE.as_bytes()).unwrap().spare, 7);
        assert!(Recipe::parse(RECIPE.replace(r#""spare":7,"#, "").as_bytes()).is_err());
        assert!(Recipe::parse(RECIPE.replace(r#""usr/libexec/ff.real""#, "1").as_bytes()).is_err());
    }
}
