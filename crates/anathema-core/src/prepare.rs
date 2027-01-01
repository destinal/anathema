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
use anathema_rootapply::progress;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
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
    /// what the collection was linked from, for the driver manager: this Mac links it, so it has them (kc::parts)
    link: HashSet<String>,
    /// a file of this Mac under another name
    copy: BTreeMap<String, String>,
    /// files of Apple's as they are in its package, where the version before has none (without the first /, as the
    /// programs): the small pictures of the wallpapers
    apple: HashSet<String>,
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
            link: set("link")?,
            apple: set("apple")?,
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

    /// Those among `todo` that Apple's package has just as they have to be.
    fn taken<'a>(&self, todo: &[&'a str]) -> Vec<&'a str> {
        todo.iter().map(|p| p.trim_start_matches('/')).filter(|p| self.apple.contains(*p)).collect()
    }
}

/// A file of the kit's own. One that is worth it (the cards' firmware) comes compressed, as `NAME.zst`.
fn ours(from: &Path, to: &Path) -> Result<()> {
    let packed = PathBuf::from(format!("{}.zst", from.display()));
    if !packed.exists() {
        return clone(from, to);
    }
    let what = || packed.display().to_string();
    let mut d = ruzstd::StreamingDecoder::new(std::io::BufReader::new(File::open(&packed).with_context(what)?)).map_err(|e| anyhow::anyhow!("{}: {e}", what()))?;
    let mut f = File::create(to).with_context(|| to.display().to_string())?;
    std::io::copy(&mut d, &mut f).with_context(what)?;
    Ok(f.sync_all()?)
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

/// The hashes the switched off job of Installer Progress may have ([`progress`]).
fn progress_off(b: &[u8]) -> Result<Vec<String>> {
    let v: Value = serde_json::from_slice(b)?;
    let f = v["files"].as_array().and_then(|l| l.iter().find(|f| f["path"] == progress::OFF)).with_context(|| format!("the list has no {}", progress::OFF))?;
    f["old"].as_array().and_then(|l| l.iter().map(|h| h.as_str().map(String::from)).collect()).with_context(|| progress::OFF.to_string())
}

/// What to make Installer Progress's job from, when the update has it. Without the right file its three stay as they are and
/// the rest of the update goes on; the update helper decides the same once more (anathema-update's system.rs) and logs it.
fn progress_found(parts: &[u8], list: &mut BTreeMap<String, String>, system: &Path) -> Result<Option<progress::Found>> {
    let Some(new) = list.get(progress::JOB) else { return Ok(None) };
    match progress::find(system, &progress_off(parts)?, new) {
        Ok(f) => Ok(Some(f)),
        Err(why) => {
            ev::warn(format!("Migration Assistant's part is left out: {why}"));
            progress::TOGETHER.iter().for_each(|p| drop(list.remove(*p)));
            Ok(None)
        }
    }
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

/// `need` for the next step, `needs` for all that is left: what another start would ask for.
fn enough_room(dir: &Path, need: u64, needs: u64) -> Result<()> {
    let free = crate::fetch::free_space(dir).context("the free space of the disk")?;
    ev::emit(json!({"event": "room", "need": need, "needs": needs, "free": free}));
    if free < need {
        return crate::fail("no-space", too_little(needs.max(need) - free), "free some space and start the update again");
    }
    Ok(())
}

/// One number, rounded up: "needs 10 GB, and there are 8 GB" was said of 9.1 and 8.8.
fn too_little(missing: u64) -> String {
    let tenths = missing.div_ceil(100_000_000);
    let gb = if tenths % 10 == 0 { (tenths / 10).to_string() } else { format!("{}.{}", tenths / 10, tenths % 10) };
    format!("There is not enough free space for this update: free up {gb} GB more")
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

/// The installer puts our library into the agent that draws icons (iconqueue.rs), after m27aot made it. An update that
/// brings the agent does the same, when that is the one it asks for.
fn queue_icons(part: &Path, at: &str, want: &str) -> Result<()> {
    use anathema_rootapply::iconqueue::{patch, AGENT};
    if at != AGENT || hash_of(part)?.as_deref() == Some(want) {
        return Ok(());
    }
    match patch(&fs::read(part)?) {
        Ok(b) => fs::write(part, b)?,
        Err(e) => ev::log(format!("{at} stays without the icon library: {e:#}")),
    }
    Ok(())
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

/// Those of `paths` that lie in a disk image of Apple's package beside the archive, by image: Safari, and the programs
/// Apple has only in the arm64 system cryptex (root.rs). The installer takes both from there too.
fn by_image<'a>(paths: &[&'a str]) -> Vec<(&'static str, Vec<&'a str>)> {
    let of = |part, is: &dyn Fn(&str) -> bool| (part, paths.iter().copied().filter(|p| is(p)).collect::<Vec<_>>());
    let all = [of("cryptex-app", &|p| p.starts_with(APP)), of("cryptex-os", &|p| crate::root::CRYPTEX_OS_PROGRAMS.contains(&p))];
    all.into_iter().filter(|(_, l)| !l.is_empty()).collect()
}

/// Files of these images. The App image is small (some 40 MB) and comes whole; of the system's (1.6 GB) only the chunks its
/// pinned index names for these programs are read, each checked against it. `work` is gone afterwards.
fn from_images(source: &str, paths: &[&str], work: &Path, put: &mut dyn FnMut(&str, &Path) -> Result<()>) -> Result<()> {
    for (part, paths) in by_image(paths) {
        let _ = fs::remove_dir_all(work);
        let inside = |p: &str| p.strip_prefix(APP).unwrap_or(p).to_string();
        let mut opts = anathema_media::m27::ExtractOpts { parts: vec![part.into()], work: Some(work.join("image")), ..Default::default() };
        if part == "cryptex-os" {
            opts.only = paths.iter().map(|p| (part.to_string(), inside(p))).collect();
        }
        anathema_media::m27::extract(source, work, &opts)?;
        for p in paths {
            put(p, &work.join(part).join(inside(p)))?;
        }
        let _ = fs::remove_dir_all(work);
    }
    Ok(())
}

/// What a recipe needs of Apple's package: what is translated, and what is taken as it is.
fn from_apple(recipe: &Value) -> Result<Vec<&str>> {
    let mut l: Vec<&str> = recipe["translate"].as_object().context("the recipe has no programs")?.keys().map(String::as_str).collect();
    if !recipe["apple"].is_null() {
        l.extend(recipe["apple"].as_array().and_then(|a| a.iter().map(Value::as_str).collect::<Option<Vec<_>>>()).context("apple in the recipe")?);
    }
    Ok(l)
}

/// The name in Apple's archive of a file the installer puts at `path`: what is not on the system volume (/Library) lies in
/// the data volume's template there, and root.rs takes it from nowhere else.
fn in_archive(path: &str) -> String {
    let system = matches!(path.split('/').next(), Some("System" | "usr" | "bin" | "sbin"));
    if system { path.into() } else { format!("{}{path}", crate::root::TEMPLATE) }
}

/// `kit-index --source PACKAGE --build B --recipe recipe-part.json --out files.txt`, for whoever makes the update: where every
/// program and file of the recipe is in Apple's package. One that is not found stops the release, not each Mac.
pub fn kit_index(a: &crate::Args) -> Result<()> {
    let source = a.need("source")?;
    let recipe: Value = serde_json::from_slice(&fs::read(a.need("recipe")?)?)?;
    let want = from_apple(&recipe)?;
    let names: std::collections::HashMap<String, &str> = want.iter().map(|p| (in_archive(p), *p)).collect();
    let mut ix = anathema_media::sysindex::make(anathema_media::m27::open_any(source)?, a.need("build")?, &|p| names.contains_key(p))?;
    // a Mac asks by the place in the system
    ix.files = std::mem::take(&mut ix.files).into_iter().map(|(p, at)| (names[&p].to_string(), at)).collect();
    let out = PathBuf::from(a.need("out")?);
    from_images(source, &want, &out.with_extension("app"), &mut |p, from| {
        let sha256 = hash_of(from)?.with_context(|| format!("{p} is not in its image"))?;
        ix.files.insert(p.to_string(), anathema_media::sysindex::Place { at: 0, size: fs::metadata(from)?.len(), sha256 });
        Ok(())
    })?;
    let lost: Vec<&&str> = want.iter().filter(|p| !ix.files.contains_key(**p)).collect();
    ensure!(lost.is_empty(), "not in Apple's package: {lost:?}");
    fs::write(&out, ix.format())?;
    // for make-kit.py --download, which adds the two images
    let bytes = Files::open(anathema_media::m27::open_any(source)?, &ix)?.cost(&(0..ix.chunks.len()).collect())?;
    println!("{} files, {} chunks, {bytes} bytes to download, of the images more", ix.files.len(), ix.chunks.len());
    Ok(())
}

/// Apple's files that are missing or damaged in `dir`. The server or the line may fail for a while: what came is kept.
/// `after`: the room that everything after them takes.
fn originals(source: &str, index: &Index, paths: &[&str], dir: &Path, download: u64, after: u64) -> Result<()> {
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
    let say = |have: u64| {
        let done = (have as f64 / total.max(1) as f64 * download as f64) as u64;
        ev::emit(json!({"event": "prepare", "phase": "fetch", "done": done, "total": download, "needs": total.saturating_sub(have) + after}));
    };
    let mut failed = 0;
    while !left.is_empty() {
        let mut got = HashSet::new();
        let mut have = total - size(&left);
        say(have);
        let beside: HashSet<&str> = by_image(&left).into_iter().flat_map(|(_, l)| l).collect();
        let volume: Vec<&str> = left.iter().copied().filter(|p| !beside.contains(p)).collect();
        let r = from_images(source, &left, &dir.with_extension("app"), &mut |p, from| {
            let want = &index.files[p];
            ensure!(hash_of(from)?.as_deref() == Some(&want.sha256), "{p} is not the one in the index");
            let to = dir.join(p);
            fs::rename(from, part_of(&to)?)?;
            fs::rename(part_name(&to), &to)?;
            have += want.size;
            got.insert(p.to_string());
            say(have);
            Ok(())
        });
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
        enough_room(dir, size(&left) + GB / 4, size(&left) + after)?;
        failed = if got.is_empty() { failed + 1 } else { 1 };
        if failed > 5 {
            return crate::fail("network", format!("Apple's files could not be downloaded ({e:#})"), "check the internet connection and start the update again: it goes on where it stopped");
        }
        ev::warn(format!("fetching Apple's files: {e:#}; trying again"));
        std::thread::sleep(Duration::from_secs(5 << failed));
    }
    Ok(())
}

/// Every program would fail with an m27aot built without the Cranelift feature, after a gigabyte from Apple.
fn translator(tool: &Path) -> Result<()> {
    crate::root::check_backend(tool, crate::root::BACKENDS[0]).or_else(|e| {
        ev::warn(format!("{e:#}"));
        crate::fail("wrong-kit", "This update was put together wrongly and can't be installed", "nothing on this Mac was changed")
    })
}

pub fn run(a: &crate::Args) -> Result<()> {
    let (kit, out, keep) = (PathBuf::from(a.need("kit")?), PathBuf::from(a.need("out")?), PathBuf::from(a.need("work")?));
    let system = a.path("system").unwrap_or_else(|| "/".into());
    let parts = fs::read(a.need("parts")?)?;
    let mut list = wanted(&parts)?;
    let mut progress_job = progress_found(&parts, &mut list, &system)?;
    let recipe = Recipe::parse(&fs::read(kit.join("recipe.json"))?).context("recipe.json")?;
    let index = Index::parse(&fs::read_to_string(kit.join("files.txt"))?)?;
    let source = a.opt("source").unwrap_or(&recipe.source).to_string();
    let collection = a.need("collection-sha256")?;
    for d in [&out, &keep] {
        fs::create_dir_all(d)?;
    }
    let under = |root: &Path, p: &str| root.join(p.trim_start_matches('/'));
    // for whoever makes the update: every file that comes out wrong in one run. It fails all the same, at the end.
    let every = a.flag("list-wrong");
    let mut wrong: Vec<String> = Vec::new();
    let mut check = |r: Result<()>, p: &str| match r {
        Err(e) if every => {
            ev::log(format!("WRONG {p}: {e:#}"));
            wrong.push(p.to_string());
            Ok(())
        }
        r => r,
    };

    // what an earlier run left; how much of both has been read is all there is to say meanwhile
    let mut todo = Vec::new();
    for (i, (p, want)) in list.iter().enumerate() {
        say("look", i as u64, list.len() as u64);
        if hash_of(&under(&out, p))?.as_ref() != Some(want) {
            todo.push(p.as_str());
        }
    }
    let programs = recipe.programs(&todo);
    let taken = recipe.taken(&todo);
    let theirs: Vec<&str> = programs.iter().chain(&taken).copied().collect();
    let size = |p: &str| index.files.get(p).map_or(0, |f| f.size);
    let fetch: u64 = theirs.iter().filter(|p| !keep.join("originals").join(p).is_file()).map(|p| size(p)).sum();
    let made: u64 = programs.iter().map(|p| recipe.translate[*p]).sum::<u64>() + taken.iter().map(|p| size(p)).sum::<u64>();
    let boot = keep.join("boot/xkc.bin");
    let link = hash_of(&boot)?.as_deref() != Some(collection) || todo.iter().any(|p| recipe.link.contains(*p));
    if !programs.is_empty() {
        translator(&kit.join("bin/m27aot"))?;
    }
    // half-made files of a run that was stopped (over 1 GB): never used again, and in the way of the room asked for
    let work = keep.join("work");
    let _ = fs::remove_dir_all(&work);
    // all made and linked already: nothing more is written here, and the exchange has the helper's own limit. Asking for the
    // spare then refused a Continue with 2.7 GB free, right after "free up at least 2 GB"
    let spare = if todo.is_empty() && !link { 0 } else { recipe.spare };
    enough_room(&out, fetch + made + spare, fetch + made + spare)?;

    originals(&source, &index, &theirs, &keep.join("originals"), recipe.download, made + recipe.spare)?;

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
    // the biggest come first, a round of them takes minutes: each finished program counts, not each round
    let done = Mutex::new((recipe.translate.len() - queue.len(), total - queue.iter().map(|q| q.0).sum::<u64>()));
    let count = |n: usize, bytes: u64| {
        let mut d = done.lock().unwrap();
        *d = (d.0 + n, d.1 + bytes);
        ev::emit(json!({"event": "prepare", "phase": "translate", "done": d.1, "total": total, "programs": d.0, "of": recipe.translate.len()}));
    };
    count(0, 0);
    // as the finished system has it: the update's own file, else the one that stays
    let volume = |at: &str| {
        let p = format!("/{at}");
        let from = match recipe.copy.get(&p) {
            Some(q) => under(&system, q),
            None if list.contains_key(&p) => under(&kit.join("files"), &p),
            None => under(&system, &p),
        };
        crate::root::there(&from)
    };
    while !queue.is_empty() {
        let mut n = 0;
        let mut bytes = 0;
        while n < queue.len() && n < BATCH && (n < jobs * 2 || bytes < total / 40) {
            bytes += queue[n].0;
            n += 1;
        }
        let batch: Vec<(u64, &str)> = queue.drain(..n).collect();
        let size_of = |l: &[(u64, &str)]| l.iter().map(|b| recipe.translate[b.1]).sum::<u64>();
        let needs = size_of(&batch) + size_of(&queue) + taken.iter().map(|p| size(p)).sum::<u64>() + recipe.spare;
        let _ = fs::remove_dir_all(&work);
        enough_room(&out, size_of(&batch) * 2 + GB / 2, needs)?;
        let part: Vec<_> = batch.iter().map(|b| (b.1.to_string(), crate::inputs::Loc::whole(keep.join("originals").join(b.1)))).collect();
        let failed = crate::root::translate_part(&tools, &part, &all, jobs, &work, &|bytes| count(1, bytes), &volume)?;
        for (_, p) in &batch {
            if failed.contains(*p) {
                check(crate::fail("wrong-file", format!("/{p} could not be prepared correctly"), "nothing on this Mac was changed"), p)?;
                continue;
            }
            let at = format!("/{}", recipe.place_of(p));
            let to = under(&out, &at);
            let tmp = part_of(&to)?;
            fs::rename(work.join(crate::root::finished(p)), &tmp)?;
            queue_icons(&tmp, &at, &list[&at])?;
            check(finish(&tmp, &to, &list[&at], &at), &at)?;
        }
    }
    let _ = fs::remove_dir_all(&work);
    say("translate", total, total);

    let translated: HashSet<&str> = programs.iter().map(|p| recipe.place_of(p)).collect();
    for p in todo.iter().filter(|p| !translated.contains(p.trim_start_matches('/')) && !recipe.link.contains(**p)) {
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
        } else if *p == progress::JOB {
            fs::write(&part, progress_job.take().context(progress::JOB)?.finished()?)?;
        } else if recipe.strings.contains(*p) {
            let old = under(&system, p);
            let new = anathema_rootapply::software_update_strings(&fs::read(&old).with_context(|| old.display().to_string())?)?;
            fs::write(&part, new.with_context(|| format!("{p} has nothing to change"))?)?;
        } else if recipe.apple.contains(p.trim_start_matches('/')) {
            clone(&under(&keep.join("originals"), p), &part)?;
        } else {
            match recipe.copy.get(*p) {
                Some(q) => clone(&under(&system, q), &part)?,
                None => ours(&under(&kit.join("files"), p), &part)?,
            }
        }
        check(finish(&part, &to, &list[*p], p), p)?;
    }
    if !wrong.is_empty() {
        return crate::fail("wrong-file", format!("{} files could not be prepared correctly", wrong.len()), "nothing on this Mac was changed");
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
        for p in todo.iter().filter(|p| recipe.link.contains(**p)) {
            let (_, name) = p.rsplit_once('/').context("a file without a folder")?;
            let new = under(&out, p);
            let part = part_of(&new)?;
            fs::rename(to.join("parts").join(name), &part)?;
            finish(&part, &new, &list[*p], p)?;
        }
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

    /// Not in the archive of the system: without this the release stops at "not in Apple's package".
    #[test]
    fn programs_only_in_apples_images_are_read_there() {
        let safari = "System/Cryptexes/App/System/Applications/Safari.app/Contents/MacOS/Safari";
        let mut all = vec!["usr/bin/x", safari];
        assert_eq!(by_image(&all), [("cryptex-app", vec![safari])]);
        all.extend(crate::root::CRYPTEX_OS_PROGRAMS);
        assert_eq!(by_image(&all), [("cryptex-app", vec![safari]), ("cryptex-os", crate::root::CRYPTEX_OS_PROGRAMS.to_vec())]);
        assert!(by_image(&["usr/bin/x"]).is_empty());
        // a Mac reads 1.6 GB instead of 22 MB when the pinned index doesn't name them
        let ix = anathema_media::chunkindex::pinned().iter().find(|i| i.member.ends_with("cryptex-system-arm64e")).unwrap();
        assert!(crate::root::CRYPTEX_OS_PROGRAMS.iter().all(|p| ix.only.iter().any(|o| o == p)));
    }

    /// The first kit that was to bring Apple's programs in /Library stopped at "not in Apple's package" for all seven.
    #[test]
    fn programs_in_library_lie_in_the_template_of_the_data_volume() {
        let p = "Library/Image Capture/Support/LegacyDeviceDiscoveryHelpers/AirScanLegacyDiscovery.app/Contents/MacOS/AirScanLegacyDiscovery";
        assert_eq!(in_archive(p), format!("System/Library/Templates/Data/{p}"));
        for p in ["System/Library/CoreServices/Finder.app/Contents/MacOS/Finder", "usr/bin/x", "bin/ls", "sbin/mount"] {
            assert_eq!(in_archive(p), p);
        }
    }

    /// Files of Apple's that no program is made of (the wallpapers' small pictures) come out of the same download.
    #[test]
    fn files_taken_from_apple_as_they_are() {
        let q = "System/Library/Desktop Pictures/.thumbnails/Big Sur Road.heic";
        let r = Recipe::parse(RECIPE.replace(r#""copy":{}"#, &format!(r#""copy":{{}},"apple":["{q}"]"#)).as_bytes()).unwrap();
        let p = format!("/{q}");
        assert_eq!(r.taken(&["/usr/bin/x", &p]), [q]);
        assert!(r.taken(&["/usr/bin/x"]).is_empty() && r.programs(&[&p]).is_empty());
        // the index is made with them, or a Mac would not know where to read
        let want = |s: &str| from_apple(&serde_json::from_str(s).unwrap()).unwrap().into_iter().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(want(&format!(r#"{{"translate":{{"usr/bin/x":1}},"apple":["{q}"]}}"#)), ["usr/bin/x", q]);
        assert_eq!(want(r#"{"translate":{"usr/bin/x":1}}"#), ["usr/bin/x"]);
        assert!(from_apple(&serde_json::from_str(r#"{"translate":{},"apple":[1]}"#).unwrap()).is_err());
    }

    /// A whole run with just such files, Apple's being there already as after a run that was stopped.
    #[test]
    fn apples_files_are_laid_out_with_the_hash_of_the_list() {
        let t = std::env::temp_dir().join(format!("anathema-taken-{}", std::process::id()));
        let d = |n: &str| t.join(n);
        let q = "System/Library/Desktop Pictures/.thumbnails/Big Sur Road.heic";
        let hex = |b: &[u8]| format!("{:x}", Sha256::digest(b));
        for (p, b) in [(format!("keep/originals/{q}"), "picture"), ("keep/boot/xkc.bin".into(), "kc")] {
            fs::create_dir_all(d(&p).parent().unwrap()).unwrap();
            fs::write(d(&p), b).unwrap();
        }
        fs::create_dir_all(d("kit")).unwrap();
        fs::write(d("kit/recipe.json"), format!(r#"{{"format":1,"source":"{}","spare":0,"download":9,"translate":{{}},"patch":{{}},"copy":{{}},"apple":["{q}"]}}"#, d("none.pkg").display())).unwrap();
        fs::write(d("kit/files.txt"), format!("anathema file index 1\nbuild 26C62\nchunks 0\nfiles 1\n0\t7\t{}\t{q}\n", hex(b"picture"))).unwrap();
        let go = |want: &[u8]| {
            fs::write(d("parts.json"), format!(r#"{{"files":[{{"path":"/{q}","new":"{}","mode":420}}]}}"#, hex(want))).unwrap();
            let s = |n: &str| d(n).display().to_string();
            let a = ["--kit", &s("kit"), "--parts", &s("parts.json"), "--out", &s("out"), "--work", &s("keep"), "--system", &s(""), "--collection-sha256", &hex(b"kc")].map(String::from);
            run(&crate::Args::parse(&a, &[]).unwrap())
        };
        go(b"picture").unwrap();
        assert_eq!(fs::read(d("out").join(q)).unwrap(), b"picture");
        // what the installation has under the name is another one: nothing is laid out
        fs::remove_file(d("out").join(q)).unwrap();
        assert!(go(b"other").unwrap_err().to_string().contains("could not be prepared correctly"));
        assert!(!d("out").join(q).exists() && !part_name(&d("out").join(q)).exists());
        fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn a_file_of_the_kit_may_come_compressed() {
        let t = std::env::temp_dir().join(format!("anathema-packed-{}", std::process::id()));
        fs::create_dir_all(&t).unwrap();
        fs::write(t.join("plain"), "x").unwrap();
        fs::write(t.join("fw.zst"), b"\x28\xb5\x2f\xfd\x04\x68\x41\x00\x00\x66\x69\x72\x6d\x77\x61\x72\x65\xe1\x90\x93\x0a").unwrap();
        fs::write(t.join("bad.zst"), "no zstd").unwrap();
        let get = |p: &str| ours(&t.join(p), &t.join("to")).map(|()| fs::read(t.join("to")).unwrap());
        assert_eq!(get("plain").unwrap(), b"x");
        assert_eq!(get("fw").unwrap(), b"firmware");
        assert!(get("bad").unwrap_err().to_string().contains("bad.zst"));
        assert!(get("none").is_err());
        fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn a_switch_goes_into_a_text() {
        let r = Recipe::parse(RECIPE.replace(r#""copy":{}"#, r#""copy":{},"insert":{"/a.plist":[{"at":1,"new":"58"},{"at":3,"new":"595a"}]}"#).as_bytes()).unwrap();
        assert_eq!(inserted(b"abc", &r.insert["/a.plist"]).unwrap(), b"aXbcYZ");
        assert!(inserted(b"ab", &r.insert["/a.plist"]).is_err() && inserted(b"abc", &[(2, vec![]), (1, vec![])]).is_err());
        let plain = Recipe::parse(RECIPE.as_bytes()).unwrap();
        assert!(plain.insert.is_empty() && plain.absent.is_empty() && plain.strings.is_empty());
    }

    /// m27aot's agent, one page of code and an ad hoc signature: as much of it as iconqueue.rs looks at.
    fn agent() -> Vec<u8> {
        let mut b = vec![0u8; 0x2000];
        b[..8].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1]);
        for (at, v) in [(16, 2u32), (32, 0xc), (36, 56), (40, 24), (88, 0x1d), (92, 16), (96, 0x1000), (100, 0x1000)] {
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        let lib = b"/usr/lib/libSystem.B.dylib";
        b[56..56 + lib.len()].copy_from_slice(lib);
        let cd = 0x1014;
        for (at, v) in [(0x1000, 0xfade_0cc0u32), (0x1008, 1), (0x1010, 20), (cd, 0xfade_0c02), (cd + 16, 64), (cd + 28, 1), (cd + 32, 0x1000), (cd + 36, 0x2002_000c)] {
            b[at..at + 4].copy_from_slice(&v.to_be_bytes());
        }
        let h = Sha256::digest(&b[..0x1000]);
        b[cd + 64..cd + 96].copy_from_slice(&h);
        b
    }

    /// The kit asks for the installed agent, which is never the one m27aot makes.
    #[test]
    fn the_icon_agent_gets_our_library_like_in_an_installation() {
        use anathema_rootapply::iconqueue::{patch, AGENT};
        let d = std::env::temp_dir().join(format!("prepare-agent-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let (plain, queued, f) = (agent(), patch(&agent()).unwrap(), d.join("agent"));
        let hex = |b: &[u8]| Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect::<String>();
        let made = |at: &str, want: &[u8]| {
            fs::write(&f, &plain).unwrap();
            queue_icons(&f, at, &hex(want)).unwrap();
            fs::read(&f).unwrap()
        };
        assert_ne!(plain, queued);
        assert!(made(AGENT, &queued) == queued);
        // a version without the library, and every other program, stay as m27aot made them
        assert!(made(AGENT, &plain) == plain);
        assert!(made("/usr/bin/x", &queued) == plain);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn installer_progress_comes_with_its_script_or_not_at_all() {
        let d = std::env::temp_dir().join(format!("prepare-progress-{}", std::process::id()));
        let off = d.join(&progress::OFF[1..]);
        fs::create_dir_all(off.parent().unwrap()).unwrap();
        let apples = "<plist version=\"1.0\"><dict><key>Label</key><string>ip</string><key>RunAtLoad</key><true/></dict></plist>";
        let made = progress::on_demand(apples.as_bytes()).unwrap().unwrap();
        let hex = |b: &[u8]| Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect::<String>();
        let parts = json!({"files": [{"path": progress::JOB, "new": hex(&made)}, {"path": progress::OFF, "old": [hex(apples.as_bytes())]},
            {"path": progress::SCRIPT, "old": ["aa"], "new": "bb"}, {"path": "/usr/bin/x", "new": "cc"}]}).to_string().into_bytes();
        let found = || {
            let mut list = wanted(&parts).unwrap();
            let f = progress_found(&parts, &mut list, &d).unwrap();
            (f.map(|f| f.finished().unwrap()), list.into_keys().collect::<Vec<_>>())
        };
        fs::write(&off, apples).unwrap();
        assert_eq!(found(), (Some(made), vec![progress::JOB.to_string(), "/usr/bin/x".into(), progress::SCRIPT.into()]));
        fs::write(&off, "altered").unwrap();
        assert_eq!(found(), (None, vec!["/usr/bin/x".to_string()]));
        fs::remove_file(&off).unwrap();
        assert_eq!(found(), (None, vec!["/usr/bin/x".to_string()]));
        // an update without it, and one whose list is not whole
        let without = json!({"files": [{"path": progress::SCRIPT, "new": "bb"}]}).to_string().into_bytes();
        let mut list = wanted(&without).unwrap();
        assert!(progress_found(&without, &mut list, &d).unwrap().is_none() && list.len() == 1);
        let half = json!({"files": [{"path": progress::JOB, "new": "bb"}]}).to_string().into_bytes();
        assert!(progress_found(&half, &mut wanted(&half).unwrap(), &d).is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    /// A test kit of 0.2.0 had an m27aot without Cranelift: eight programs failed one after the other, after the
    /// download. It is asked before anything else, here before the room (the recipe wants more than any disk has).
    #[cfg(unix)]
    #[test]
    fn a_kit_that_cannot_translate_stops_before_the_download() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("prepare-translator-{}", std::process::id()));
        fs::create_dir_all(d.join("kit/bin")).unwrap();
        let tool = d.join("kit/bin/m27aot");
        fs::write(d.join("kit/recipe.json"), RECIPE.replace(r#""spare":7"#, r#""spare":1000000000000000000"#)).unwrap();
        fs::write(d.join("kit/files.txt"), format!("anathema file index 1\nbuild 26C62\nchunks 0\nfiles 1\n0\t7\t{}\tusr/bin/x\n", "00".repeat(32))).unwrap();
        fs::write(d.join("parts.json"), json!({"files": [{"path": "/usr/bin/x", "new": "bb"}]}).to_string()).unwrap();
        let at = |n: &str| d.join(n).display().to_string();
        let args = [["--kit", &at("kit")], ["--out", &at("out")], ["--work", &at("work")], ["--parts", &at("parts.json")], ["--system", &at("")], ["--source", &at("none.pkg")], ["--collection-sha256", "cc"]];
        let args = crate::Args::parse(&args.concat().iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[]).unwrap();
        fs::create_dir_all(d.join("work/work/usr")).unwrap();
        for (has, code) in [("c", "wrong-kit"), ("c\\ncranelift", "no-space")] {
            fs::write(&tool, format!("#!/bin/sh\n[ \"$1\" = --backends ] && printf '{has}\\n'\n")).unwrap();
            fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
            let e = run(&args).unwrap_err();
            assert_eq!(e.downcast_ref::<crate::Fail>().map(|f| f.code), Some(code), "{e:#}");
        }
        // seen: Continue after Stop was refused for the room that the stopped run's own leftovers took
        assert!(!d.join("work/work").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    /// Seen with 0.2.0: everything prepared and 2.7 GB free, "Continue" asked for 4 GB, right after "free up at least 2 GB".
    #[test]
    fn an_update_that_is_all_made_asks_for_no_spare_room() {
        let d = std::env::temp_dir().join(format!("prepare-made-{}", std::process::id()));
        for f in ["kit", "out/usr/bin", "work/boot"] {
            fs::create_dir_all(d.join(f)).unwrap();
        }
        fs::write(d.join("out/usr/bin/x"), "made").unwrap();
        fs::write(d.join("work/boot/xkc.bin"), "linked").unwrap();
        let sha = |p: &str| hash_of(&d.join(p)).unwrap().unwrap();
        fs::write(d.join("kit/recipe.json"), RECIPE.replace(r#""spare":7"#, r#""spare":1000000000000000000"#)).unwrap();
        fs::write(d.join("kit/files.txt"), format!("anathema file index 1\nbuild 26C62\nchunks 0\nfiles 1\n0\t7\t{}\tusr/bin/x\n", "00".repeat(32))).unwrap();
        fs::write(d.join("parts.json"), json!({"files": [{"path": "/usr/bin/x", "new": sha("out/usr/bin/x")}]}).to_string()).unwrap();
        let at = |n: &str| d.join(n).display().to_string();
        let run_with = |collection: &str| {
            let args = [["--kit", &at("kit")], ["--out", &at("out")], ["--work", &at("work")], ["--parts", &at("parts.json")], ["--system", &at("")], ["--source", &at("none.pkg")], ["--collection-sha256", collection]];
            run(&crate::Args::parse(&args.concat().iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[]).unwrap())
        };
        run_with(&sha("work/boot/xkc.bin")).unwrap();
        // another collection still has to be linked, and that writes: the spare is asked for
        let e = run_with("cc").unwrap_err();
        assert_eq!(e.downcast_ref::<crate::Fail>().map(|f| f.code), Some("no-space"), "{e:#}");
        fs::remove_dir_all(&d).unwrap();
    }

    /// Seen with 0.2.0: 9.1 GB needed and 8.8 there read "needs 10 GB, and there are 8 GB", right after the app had seen enough.
    #[test]
    fn missing_room_is_one_number_that_is_enough() {
        for (missing, said) in [(1, "0.1 GB"), (360_000_000, "0.4 GB"), (1_900_000_001, "2 GB"), (4_110_000_000, "4.2 GB")] {
            assert_eq!(too_little(missing), format!("There is not enough free space for this update: free up {said} more"));
        }
        // what another start asks for, not only the next step
        let e = enough_room(&std::env::temp_dir(), 1 << 60, 1 << 61).unwrap_err();
        assert!(e.to_string().contains("free up 23058"), "{e}");
    }

    #[test]
    fn a_recipe_says_how_much_room_it_takes() {
        assert_eq!(Recipe::parse(RECIPE.as_bytes()).unwrap().spare, 7);
        assert!(Recipe::parse(RECIPE.replace(r#""spare":7,"#, "").as_bytes()).is_err());
        assert!(Recipe::parse(RECIPE.replace(r#""usr/libexec/ff.real""#, "1").as_bytes()).is_err());
    }
}
