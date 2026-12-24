//! Whether a driver from anywhere can go into the collection the parts make, and the collection with it. Nothing here can
//! tell a harmful driver from a good one or a working one from a broken one: it says whether the driver fits.

use crate::bundles::{find_bundles, Bundle};
use crate::link::{link, program, Config, Output, PLIST_FULL};
use crate::macho::{kernel_symbols, x86_64_slice, Macho};
use anathema_media::plist::Value;
use anyhow::{ensure, Context, Result};
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Why a driver can't be added. `names` are at most [`NAMES`] of `count`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub code: &'static str,
    pub count: usize,
    pub names: Vec<String>,
}

pub const NAMES: usize = 20;

impl Refused {
    pub fn new(code: &'static str, names: impl IntoIterator<Item = String>) -> Refused {
        let mut names: Vec<String> = names.into_iter().collect();
        let count = names.len();
        names.truncate(NAMES);
        Refused { code, count, names }
    }
}

/// One kext of an added driver, as its Info.plist describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kext {
    pub id: String,
    pub name: String,
    pub version: String,
}

/// A kext of the collection the new driver takes the place of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    pub kext: Kext,
    /// the new one has a smaller version number
    pub older: bool,
}

#[derive(Debug)]
pub struct Fits {
    /// the driver itself first, then the kexts inside it
    pub kexts: Vec<Kext>,
    pub replaces: Vec<Replaced>,
    /// functions macOS keeps for its own drivers (Apple's tools would refuse them): they can change with every update
    pub private: Vec<String>,
    /// libraries it was made for in a version this system's doesn't stand for, with that version
    pub versions: Vec<String>,
    pub linked: Output,
}

/// Kexts of ours that keep macOS safe. A stand-in would switch the rules off for every program.
const PROTECTED: [&str; 4] = ["net.summyt.anathema.amfi", "net.summyt.anathema.sandbox", "net.summyt.anathema.quarantine", "net.summyt.anathema.trust"];
const LILU: &str = "as.vit9696.Lilu";
/// More than any driver, less than the room a collection has in memory.
const MOST_CODE: u64 = 64 << 20;
const MH_KEXT_BUNDLE: u32 = 11;

fn text<'a>(b: &'a Bundle, key: &str) -> Option<&'a str> {
    b.info.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

pub fn describe(id: &str, b: &Bundle) -> Kext {
    // the file name is what people see in the Finder
    let name = b.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| id.to_string());
    Kext { id: id.into(), name, version: text(b, "CFBundleVersion").or(text(b, "CFBundleShortVersionString")).unwrap_or("?").into() }
}

/// The kexts of the bundle at `kext`: itself first, then the ones inside it.
pub fn kexts_of(kext: &Path) -> Vec<(String, Bundle)> {
    find_bundles(&[kext.to_path_buf()])
}

/// `OSKextParseVersionString`: major.minor.revision, then a stage (d, a, b, f) with a number.
pub fn version(s: &str) -> Option<[u32; 5]> {
    let mut out = [0u32; 5];
    let at = s.find(['d', 'a', 'b', 'f']);
    let (nums, stage) = at.map_or((s, ""), |i| s.split_at(i));
    let parts: Vec<&str> = nums.split('.').collect();
    if parts.len() > 3 {
        return None;
    }
    for (i, p) in parts.iter().enumerate() {
        out[i] = p.parse().ok()?;
    }
    (out[3], out[4]) = match stage.chars().next() {
        // a release is above everything before it
        None => (6, 0),
        Some(c) => {
            let n = stage[1..].strip_prefix('c').map(|n| ('c', n)).unwrap_or((c, &stage[1..]));
            (match n.0 { 'd' => 1, 'a' => 2, 'b' => 3, 'f' => 4, _ => 5 }, n.1.parse().ok()?)
        }
    };
    Some(out)
}

fn archs(d: &[u8]) -> Vec<String> {
    let name = |c: u32| match c {
        0x0100_0007 => "x86_64".to_string(),
        0x0100_000c => "arm64".into(),
        7 => "i386".into(),
        c => format!("{c:#x}"),
    };
    let be = |o: usize| d.get(o..o + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap()));
    match be(0) {
        Some(0xcafe_babe) => (0..be(4).unwrap_or(0).min(8) as usize).filter_map(|i| be(8 + 20 * i)).map(name).collect(),
        Some(0xcffa_edfe) => be(4).map(|c| name(c.swap_bytes())).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// The linker trusts what it reads: a file from anywhere is looked over before it gets there.
fn sound(d: &[u8]) -> Result<Macho> {
    let m = Macho::parse(d.to_vec())?;
    let cmds = u32::from_le_bytes(d.get(20..24).context("cut short")?.try_into().unwrap()) as u64;
    ensure!(m.ncmds <= 256 && 32 + cmds <= d.len() as u64, "the load commands are damaged");
    let mut off = 32u64;
    for _ in 0..m.ncmds {
        let size = u32::from_le_bytes(d.get(off as usize + 4..off as usize + 8).context("cut short")?.try_into().unwrap()) as u64;
        ensure!(size >= 8 && off + size <= 32 + cmds, "the load commands are damaged");
        off += size;
    }
    let len = d.len() as u64;
    let inside = |at: u64, n: u64, most: u64| at.checked_add(n).is_some_and(|e| e <= most);
    let mut spans = Vec::new();
    for s in &m.segs {
        ensure!(inside(s.fo, s.fs, len) && inside(s.vm, s.vs, MOST_CODE), "the segment {} is damaged", s.name);
        ensure!(s.fs <= s.vs || s.name == "__LINKEDIT", "the segment {} is damaged", s.name);
        if s.name != "__LINKEDIT" {
            spans.push((s.vm, s.vm + s.vs));
        }
    }
    spans.sort();
    ensure!(!spans.is_empty() && spans.windows(2).all(|w| w[0].1 <= w[1].0), "its segments overlap");
    // the header with the load commands is changed in the linked image, so the first segment has to hold it
    let first = m.segs.iter().filter(|s| s.name != "__LINKEDIT").min_by_key(|s| s.vm).unwrap();
    ensure!(first.vm == 0 && first.fo == 0 && first.fs >= 32 + cmds, "the header is not part of its image");
    let [symoff, nsyms, stroff, strsize] = m.symtab.context("it has no symbols")?;
    ensure!(inside(symoff as u64, nsyms as u64 * 16, len) && inside(stroff as u64, strsize as u64, len), "the symbols are damaged");
    let dy = m.dysymtab.context("it has no dynamic symbols")?;
    ensure!(inside(dy[2] as u64, dy[3] as u64, nsyms as u64) && inside(dy[4] as u64, dy[5] as u64, nsyms as u64), "the symbols are damaged");
    ensure!(m.defined_symbols()?.iter().all(|(_, at)| *at <= MOST_CODE), "a symbol is outside its image");
    for (at, n) in [(dy[14], dy[15]), (dy[16], dy[17])] {
        ensure!(inside(at as u64, n as u64 * 8, len), "the relocations are damaged");
    }
    Ok(m)
}

/// `Foo` for the symbol of its class record, `Foo::gMetaClass`.
fn class_of(symbol: &str) -> Option<&str> {
    let s = symbol.strip_prefix("__ZN")?.strip_suffix("10gMetaClassE")?;
    let d = s.bytes().take_while(u8::is_ascii_digit).count();
    (s[..d].parse::<usize>().ok()? == s.len() - d).then(|| &s[d..])
}

fn classes(m: &Macho) -> Result<BTreeSet<String>> {
    Ok(m.defined_symbols()?.iter().filter_map(|(n, _)| class_of(n)).map(str::to_string).collect())
}

fn libraries(b: &Bundle) -> Vec<(String, String)> {
    let libs = b.info.get("OSBundleLibraries_x86_64").or_else(|| b.info.get("OSBundleLibraries"));
    let libs = libs.and_then(Value::as_dict).into_iter().flatten();
    libs.map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect()
}

fn thin(b: &Bundle) -> Option<Vec<u8>> {
    program(b).and_then(|p| fs::read(p).ok()).and_then(|d| x86_64_slice(&d))
}

/// Everything about one kext that needs nobody else.
fn alone(id: &str, b: &Bundle) -> Result<Option<Macho>, Refused> {
    let refuse = |code, names: Vec<String>| Err(Refused::new(code, names));
    if id.starts_with("com.apple.") {
        return refuse("apple", vec![id.into()]);
    }
    if PROTECTED.contains(&id) {
        return refuse("protected", vec![id.into()]);
    }
    if id.eq_ignore_ascii_case(LILU) || libraries(b).iter().any(|(l, _)| l.eq_ignore_ascii_case(LILU)) {
        return refuse("patcher", vec![id.into()]);
    }
    if text(b, "CFBundleExecutable").is_none() {
        // descriptions only: they point a driver of the system at another device
        let any = b.info.get("IOKitPersonalities").and_then(Value::as_dict).is_some_and(|d| !d.is_empty());
        return if any { Ok(None) } else { refuse("not-a-driver", vec![id.into()]) };
    }
    let raw = program(b).and_then(|p| fs::read(p).ok());
    let Some(raw) = raw else { return refuse("damaged", vec![format!("{id} has no program")]) };
    if anathema_media::trustcache::apple_ident(&raw).is_some() {
        return refuse("apple", vec![id.into()]);
    }
    let Some(slice) = x86_64_slice(&raw) else {
        let a = archs(&raw);
        return if a.is_empty() { refuse("damaged", vec![format!("{id}: its program is no program")]) } else { refuse("arm64-only", a) };
    };
    if slice.get(12..16) != Some(&MH_KEXT_BUNDLE.to_le_bytes()) {
        return refuse("not-a-driver", vec![id.into()]);
    }
    let m = sound(&slice).map_err(|e| Refused::new("damaged", [format!("{id}: {e:#}")]))?;
    match m.find_sym("_kmod_info") {
        // the linker writes the kext's place into this record
        Ok(Some(at)) if at < MOST_CODE && m.segs.iter().any(|s| s.name != "__LINKEDIT" && s.vm <= at && at + 196 <= s.vm + s.vs) => Ok(Some(m)),
        Ok(None) => refuse("not-a-driver", vec![id.into()]),
        _ => refuse("damaged", vec![format!("{id}: its record is damaged")]),
    }
}

/// Whether the driver at `kext` fits into the collection of the parts unpacked in `parts`, together with the drivers that
/// are `kept` already. The outer error is one of this program or of the parts, never of the driver.
pub fn check(parts: &Path, kept: &[PathBuf], kext: &Path) -> Result<Result<Fits, Refused>> {
    let mut cfg = crate::parts::config(parts)?;
    // the collection as it is without the new driver
    let mut have: Vec<(String, Bundle)> = Vec::new();
    for (id, path) in &cfg.overrides {
        have.extend(kexts_of(path).into_iter().filter(|(k, _)| k == id).take(1));
    }
    for (id, b) in find_bundles(&cfg.ext) {
        if !have.iter().any(|(k, _)| *k == id) {
            have.push((id, b));
        }
    }
    let builtin: HashSet<String> = have.iter().map(|(k, _)| k.clone()).collect();
    let mine = kexts_of(kext);
    let Some(main) = mine.first().filter(|(_, b)| b.path == kext) else { return Ok(Err(Refused::new("not-a-driver", []))) };
    for path in kept {
        for (id, b) in kexts_of(path) {
            // the same driver again: the new one takes its place, with everything that was in it
            if kexts_of(path)[0].0 != main.0 && !mine.iter().any(|(k, _)| *k == id) {
                put(&mut cfg, &mut have, id, b);
            }
        }
    }
    let mut programs = Vec::new();
    for (id, b) in &mine {
        match alone(id, b) {
            Ok(m) => programs.push(m),
            Err(r) => return Ok(Err(r)),
        }
    }
    let mut replaces = Vec::new();
    let mut same = 0;
    for (id, b) in &mine {
        if let Some((_, old)) = have.iter().find(|(k, _)| k == id) {
            let (new_v, old_v) = (describe(id, b).version, describe(id, old).version);
            replaces.push(Replaced { kext: describe(id, old), older: matches!((version(&new_v), version(&old_v)), (Some(n), Some(o)) if n < o) });
            same += usize::from(format!("{:?}", b.info) == format!("{:?}", old.info) && thin(b) == thin(old));
        }
    }
    if same == mine.len() {
        return Ok(Err(Refused::new("already-added", [main.0.clone()])));
    }

    // what it needs. A library says which versions of itself it still stands for. 27.3 starts a driver all the same when
    // that doesn't fit (AnathemaAccel asks for IOAcceleratorFamily2 1.0.0, which stands for 2.0.0 and up, and runs in
    // every installation), so it is only something to say.
    let (mut lacks, mut versions) = (Vec::new(), Vec::new());
    for (id, b) in &mine {
        for (lib, wants) in libraries(b) {
            if lib == "com.apple.kernel" || lib.starts_with("com.apple.kernel.") || cfg.drop_lib.contains(&lib) {
                continue;
            }
            match mine.iter().chain(&have).find(|(k, _)| *k == lib) {
                None => lacks.push(lib),
                Some((_, l)) if *id != lib => {
                    let now = text(l, "CFBundleVersion").unwrap_or("");
                    let since = text(l, "OSBundleCompatibleVersion").unwrap_or("");
                    let ok = matches!((version(&wants), version(since), version(now)), (Some(w), Some(s), Some(n)) if s <= w && w <= n);
                    if !ok {
                        versions.push(format!("{lib} {wants}"));
                    }
                }
                Some(_) => {}
            }
        }
    }
    if !lacks.is_empty() {
        lacks.sort();
        lacks.dedup();
        return Ok(Err(Refused::new("needs-other", lacks)));
    }

    // two classes of one name: the kernel refuses the second kext
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let kernel = x86_64_slice(&fs::read(&cfg.kernel)?).context("the parts have no kernel")?;
    taken.extend(kernel_symbols(&Macho::parse(kernel)?)?.keys().filter_map(|n| class_of(n)).map(str::to_string));
    for (id, b) in &have {
        if !mine.iter().any(|(k, _)| k == id) && !cfg.codeless.contains(id) {
            if let Some(m) = thin(b).and_then(|d| Macho::parse(d).ok()) {
                taken.extend(classes(&m)?);
            }
        }
    }
    let mut twice = BTreeSet::new();
    for m in programs.iter().flatten() {
        let Ok(own) = classes(m) else { return Ok(Err(Refused::new("damaged", ["its symbols".to_string()]))) };
        for c in own {
            if !taken.insert(c.clone()) {
                twice.insert(c);
            }
        }
    }
    if !twice.is_empty() {
        return Ok(Err(Refused::new("class-clash", twice)));
    }

    // functions, by the link itself. A driver that takes another's place may take away what a third one needs
    // (27.3's own drivers lack three functions anyway)
    let before: Option<BTreeSet<String>> = if replaces.is_empty() { None } else { Some(link(&cfg)?.missing.into_keys().collect()) };
    for (id, b) in &mine {
        put(&mut cfg, &mut have, id.clone(), b.clone());
    }
    // Nothing the system starts with may go: a new version that names fewer libraries would take them along. Without
    // Quarantine or the sandbox, for two, launchd restarts the PC for ever.
    let stays: Vec<String> = have.iter().map(|(k, _)| k.clone()).filter(|k| !cfg.roots.contains(k)).collect();
    cfg.roots.extend(stays);
    let linked = match link(&cfg) {
        Ok(l) => l,
        Err(e) => {
            let e = format!("{e:#}");
            return Ok(Err(if e.contains(PLIST_FULL) { Refused::new("descriptions-full", []) } else { Refused::new("cannot-join", [e]) }));
        }
    };
    let gone: Vec<String> = linked.missing.iter().filter(|(s, who)| who.iter().any(|w| mine.iter().any(|(k, _)| k == w)) || before.as_ref().is_some_and(|b| !b.contains(*s))).map(|(s, _)| s.clone()).collect();
    if !gone.is_empty() {
        return Ok(Err(Refused::new("missing-functions", gone)));
    }
    if let Some((id, _)) = have.iter().find(|(id, _)| !linked.chosen.iter().any(|c| c.id == *id)) {
        return Ok(Err(Refused::new("cannot-join", [format!("{id} was left out")])));
    }
    let private = linked.private.iter().filter(|v| mine.iter().any(|(k, _)| *k == v.kext)).map(|v| v.symbol.clone()).collect();
    replaces.retain(|r| builtin.contains(&r.kext.id));
    Ok(Ok(Fits { kexts: mine.iter().map(|(id, b)| describe(id, b)).collect(), replaces, private, versions, linked }))
}

fn put(cfg: &mut Config, have: &mut Vec<(String, Bundle)>, id: String, b: Bundle) {
    cfg.overrides.retain(|(k, _)| *k != id);
    cfg.overrides.push((id.clone(), b.path.clone()));
    if !cfg.roots.contains(&id) {
        cfg.roots.push(id.clone());
    }
    have.retain(|(k, _)| *k != id);
    have.push((id, b));
}

/// The collection with all of `added`, or the first of them that no longer fits, with its place in the list.
pub fn join(parts: &Path, added: &[PathBuf]) -> Result<Result<Output, (usize, Refused)>> {
    if added.is_empty() {
        return Ok(Ok(link(&crate::parts::config(parts)?)?));
    }
    let mut last = None;
    for i in 0..added.len() {
        match check(parts, &added[..i], &added[i])? {
            Ok(f) => last = Some(f.linked),
            Err(r) => return Ok(Err((i, r))),
        }
    }
    Ok(Ok(last.context("nothing was joined")?))
}

/// The personalities of a driver, for the question whether a device of this PC matches.
pub fn personalities(kext: &Path) -> Vec<crate::drvcov::catalog::Personality> {
    let mut out = Vec::new();
    for (id, b) in kexts_of(kext) {
        for key in ["IOKitPersonalities_x86_64", "IOKitPersonalities"] {
            if let Some(d) = b.info.get(key).and_then(Value::as_dict) {
                out.extend(d.iter().filter_map(|(n, v)| crate::drvcov::catalog::Personality::new(&id, n, v)));
                break;
            }
        }
    }
    out
}
