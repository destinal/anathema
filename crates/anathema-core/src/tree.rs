//! `tree`: translates every arm64 program in a folder in place, as tools/devtools does with Apple's command line tools
//! on the user's PC. The steps are those of an installation (root.rs): m27aot, seals, importcheck.
//!
//! Nothing in the folder changes before all of its programs are translated. A run that was stopped goes on where it was:
//! finished programs wait in --work, and one that is in place is no arm64 program any more.

use crate::ev;
use crate::inputs::Loc;
use crate::root::{self, Slice};
use anyhow::{ensure, Context, Result};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};

/// m27aot's memory for a program: 7.0 GB for LLDB with its 182 MB were the most (2026-12-31).
const MEMORY_PER_BYTE: u64 = 42;
const MEMORY_LEAST: u64 = 400 << 20;
/// From this size on a program is translated with more than one thread.
const BIG: u64 = 8 << 20;

/// Does `head` belong to a program, library or plug-in for macOS that exists for arm64 only?
fn wanted(p: &Path, head: &[u8]) -> Result<bool> {
    if root::slice_of(head) != Slice::ArmOnly {
        return Ok(false);
    }
    let be = |at: usize| head.get(at..at + 4).map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap()));
    let fat = be(0) == 0xCAFE_BABE;
    let thin = if fat { Loc { path: p.to_path_buf(), off: be(16) as u64, len: Some(be(20) as u64) }.head(32 << 10)? } else { Loc::whole(p.to_path_buf()).head(32 << 10)? };
    let le = |at: usize| thin.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    // a program, a library, a plug-in; not an object file or debug symbols
    if ![2, 6, 8].contains(&le(12)) {
        return Ok(false);
    }
    let mut at = 32;
    for _ in 0..le(16) {
        const LC_BUILD_VERSION: u32 = 0x32;
        if le(at) == LC_BUILD_VERSION {
            // macOS and Mac Catalyst: what is made for a phone never runs here
            return Ok(matches!(le(at + 8), 1 | 6));
        }
        at += (le(at + 4) as usize).max(8);
    }
    Ok(true)
}

struct Found {
    /// relative path, size
    programs: Vec<(String, u64)>,
    /// further names (hard links) of a program
    names: BTreeMap<String, Vec<String>>,
}

fn find(dir: &Path, skip: &[&str]) -> Result<Found> {
    let (mut programs, mut names, mut seen) = (Vec::new(), BTreeMap::<String, Vec<String>>::new(), BTreeMap::<(u64, u64), String>::new());
    let mut folders = vec![PathBuf::new()];
    while let Some(at) = folders.pop() {
        let full = dir.join(&at);
        let mut l: Vec<_> = fs::read_dir(&full).with_context(|| full.display().to_string())?.collect::<std::io::Result<_>>()?;
        l.sort_by_key(|e| e.file_name());
        for e in l {
            let rel = at.join(e.file_name());
            let kind = e.file_type()?;
            if kind.is_dir() {
                folders.push(rel);
                continue;
            }
            let Some(rel) = rel.to_str().filter(|r| kind.is_file() && !skip.iter().any(|s| r.contains(s))) else { continue };
            if !wanted(&e.path(), &root::head_of(&e.path())?)? {
                continue;
            }
            let m = e.metadata()?;
            match seen.entry((m.dev(), m.ino())) {
                std::collections::btree_map::Entry::Occupied(first) => names.entry(first.get().clone()).or_insert_with(Vec::new).push(rel.to_string()),
                std::collections::btree_map::Entry::Vacant(v) => {
                    v.insert(rel.to_string());
                    programs.push((rel.to_string(), m.len()));
                }
            }
        }
    }
    // the biggest first: the run ends with small ones side by side instead of a huge one alone
    programs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(Found { programs, names })
}

/// What one program takes: threads and memory.
fn cost(size: u64, jobs: usize) -> (usize, u64) {
    (if size < BIG { 1 } else { jobs.min(4) }, (size * MEMORY_PER_BYTE).max(MEMORY_LEAST))
}

/// The first of `left` (sizes, biggest first) that fits into what is free; one that never fits runs when nothing else does.
fn pick(left: &[(usize, u64)], jobs: usize, threads: usize, memory: u64, idle: bool) -> Option<usize> {
    left.iter().position(|&(_, size)| {
        let (t, m) = cost(size, jobs);
        t <= threads && m <= memory
    }).or_else(|| (idle && !left.is_empty()).then_some(0))
}

/// Runs `work(index)` for every size of `sizes`, as many side by side as threads and memory allow.
fn schedule(sizes: &[u64], jobs: usize, memory: u64, work: impl Fn(usize) + Sync) {
    struct State {
        left: Vec<(usize, u64)>,
        threads: usize,
        memory: u64,
        running: usize,
    }
    let state = Mutex::new(State { left: sizes.iter().copied().enumerate().collect(), threads: jobs, memory, running: 0 });
    let changed = Condvar::new();
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| loop {
                let mut st = state.lock().unwrap();
                let (i, t, m) = loop {
                    if st.left.is_empty() {
                        return;
                    }
                    if let Some(n) = pick(&st.left, jobs, st.threads, st.memory, st.running == 0) {
                        let (i, size) = st.left.remove(n);
                        let (t, m) = cost(size, jobs);
                        // one that is bigger than all there is takes all there is
                        let (t, m) = (t.min(st.threads), m.min(st.memory));
                        st.threads -= t;
                        st.memory -= m;
                        st.running += 1;
                        break (i, t, m);
                    }
                    st = changed.wait(st).unwrap();
                };
                drop(st);
                work(i);
                let mut st = state.lock().unwrap();
                st.threads += t;
                st.memory += m;
                st.running -= 1;
                drop(st);
                changed.notify_all();
            });
        }
    });
}

pub fn run(a: &crate::Args) -> Result<()> {
    run_with(a, &|work, inputs| crate::importcheck::run(work, inputs).map(|_| ()))
}

type Check<'a> = &'a dyn Fn(&Path, &crate::importcheck::Inputs) -> Result<()>;

/// `check` gets the finished programs before the first one goes into the folder.
fn run_with(a: &crate::Args, check: Check) -> Result<()> {
    let (dir, work) = (PathBuf::from(a.need("dir")?), PathBuf::from(a.need("work")?));
    let (tool, rt) = (PathBuf::from(a.need("m27aot")?), PathBuf::from(a.need("rt")?));
    let system = a.path("system").unwrap_or_else(|| "/".into());
    let skip: Vec<&str> = a.opt("skip").unwrap_or("").split(',').filter(|s| !s.is_empty()).collect();
    let number = |k: &str| a.opt(k).map(|v| v.parse::<u64>().with_context(|| format!("--{k}"))).transpose();
    let jobs = match number("jobs")? {
        Some(j) => j as usize,
        None => std::thread::available_parallelism().map_or(4, |n| n.get()),
    };
    ensure!(jobs > 0, "--jobs is at least 1");
    let extra: Vec<String> = match number("thread-stack")? {
        Some(mb) => vec!["--thread-stack".into(), mb.to_string()],
        None => vec![],
    };
    let memory = match number("memory-mb")? {
        Some(mb) => mb << 20,
        None => root::mem_available().unwrap_or(4 << 30),
    };
    let caches = root::installed_caches(&system);
    ensure!(caches[0].iter().any(|c| c.0 == "dyld_shared_cache_x86_64"), "{} has no shared cache for Intel programs", system.display());

    fs::create_dir_all(&work)?;
    ensure!(fs::metadata(&work)?.dev() == fs::metadata(&dir)?.dev(), "--work has to be on the volume of --dir");
    let found = find(&dir, &skip)?;
    let key = format!("{} {}", root::aot_key(&tool, &rt, root::BACKENDS[0], "cranelift"), extra.join(" "));
    keep_only(&work, &key)?;
    let total: u64 = found.programs.iter().map(|p| p.1).sum();
    ev::log(format!("{} programs, {} MB, {jobs} threads, {} MB of memory", found.programs.len(), total >> 20, memory >> 20));
    let how = root::How { backend: root::BACKENDS[0], glue: "cranelift", clang: None, key: &key, extra: &extra };
    let done = Mutex::new((0u64, 0usize, Vec::<String>::new()));
    let sizes: Vec<u64> = found.programs.iter().map(|p| p.1).collect();
    let make = |i: usize, t: usize| {
        let rel = &found.programs[i].0;
        root::one(&tool, &rt, how, rel, &Loc::whole(dir.join(rel)), &work, t)
    };
    schedule(&sizes, jobs, memory, |i| {
        let r = make(i, cost(sizes[i], jobs).0);
        let mut d = done.lock().unwrap();
        d.0 += sizes[i];
        d.1 += 1;
        ev::emit(serde_json::json!({"event": "tree", "percent": d.0 * 100 / total.max(1), "programs": d.1, "of": sizes.len()}));
        if let Err(e) = r {
            ev::warn(format!("{}: {e:#}", found.programs[i].0));
            d.2.push(found.programs[i].0.clone());
        }
    });
    // one that failed beside others may only have been short of memory: once more, alone
    let failed = root::try_alone(done.into_inner().unwrap().2, |rel| make(found.programs.iter().position(|p| p.0 == rel).context("not in the list")?, jobs));
    if !failed.is_empty() {
        let mut l: Vec<_> = failed.into_iter().collect();
        l.sort();
        return crate::fail("translate", format!("{} programs could not be translated: {}", l.len(), l.join(", ")), "the folder was not changed");
    }

    fs::write(work.join("list.tsv"), found.programs.iter().map(|p| format!("{}\t{}\n", p.0, root::finished(&p.0))).collect::<String>())?;
    crate::seals::check(&work, |at| root::there(&dir.join(at)), |p, f| crate::seals::unseal_with(&tool, p, f))?;
    // a library Apple has for arm64 only counts as missing: on an installed system the file at its path is the translated one
    let layers = vec![crate::importcheck::Layer::Dir(system)];
    check(&work, &crate::importcheck::Inputs { caches, layers, aot_paths: HashSet::new(), absent: HashSet::new(), m27aot: tool })?;

    for (rel, _) in &found.programs {
        let (to, from) = (dir.join(rel), work.join(root::finished(rel)));
        let mode = fs::metadata(&to)?.permissions().mode();
        fs::set_permissions(&from, fs::Permissions::from_mode(mode))?;
        for other in found.names.get(rel).into_iter().flatten() {
            // under a name of its own first: a stop between the two never leaves the folder without the file
            let new = work.join("link");
            let _ = fs::remove_file(&new);
            fs::hard_link(&from, &new)?;
            fs::rename(&new, dir.join(other))?;
        }
        fs::rename(&from, &to).with_context(|| to.display().to_string())?;
    }
    ev::log(format!("{} programs in place", found.programs.len()));
    Ok(())
}

/// Finished programs of another translator or other options go.
fn keep_only(work: &Path, key: &str) -> Result<()> {
    let file = work.join(".key");
    if fs::read_to_string(&file).ok().as_deref() == Some(key) {
        return Ok(());
    }
    for e in fs::read_dir(work)? {
        let p = e?.path();
        if p.extension().is_some_and(|x| x == "x86") {
            fs::remove_file(p)?;
        }
    }
    fs::write(file, key)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arm(kind: u32, platform: u32) -> Vec<u8> {
        let mut b = vec![];
        for w in [0xFEED_FACFu32, 0x0100_000C, 0, kind, 1, 24, 0, 0, 0x32, 24, platform, 0, 0, 0] {
            b.extend(w.to_le_bytes());
        }
        b
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("anathema-tree-{name}-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn finds_programs_for_macos_only_and_each_file_once() {
        let d = folder("find");
        fs::create_dir_all(d.join("usr/bin")).unwrap();
        let put = |n: &str, b: &[u8]| fs::write(d.join(n), b).unwrap();
        put("usr/bin/clang", &arm(2, 1));
        put("usr/lib.dylib", &arm(6, 1));
        put("usr/phone.dylib", &arm(6, 2));
        put("usr/object.o", &arm(1, 1));
        put("usr/x_asan_y.dylib", &arm(6, 1));
        put("usr/text", b"#!/bin/sh\n");
        let mut intel = arm(2, 1);
        intel[4..8].copy_from_slice(&0x0100_0007u32.to_le_bytes());
        put("usr/bin/intel", &intel);
        fs::hard_link(d.join("usr/bin/clang"), d.join("usr/bin/clang++")).unwrap();
        std::os::unix::fs::symlink("clang", d.join("usr/bin/cc")).unwrap();
        let f = find(&d, &["_asan"]).unwrap();
        let mut l: Vec<_> = f.programs.iter().map(|p| p.0.as_str()).collect();
        l.sort();
        assert_eq!(l, ["usr/bin/clang", "usr/lib.dylib"]);
        assert_eq!(f.names["usr/bin/clang"], ["usr/bin/clang++"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_program_too_big_for_the_memory_runs_alone_and_nothing_goes_over_it() {
        let big = 200 << 20;
        let sizes = [big, big, 20 << 20, 1 << 20, 1 << 20, 1 << 20];
        let limit = 5u64 << 30;
        let now = Mutex::new((0u64, 0u64, vec![]));
        schedule(&sizes, 8, limit, |i| {
            let m = cost(sizes[i], 8).1.min(limit);
            {
                let mut n = now.lock().unwrap();
                n.0 += m;
                n.1 = n.1.max(n.0);
                n.2.push(i);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            now.lock().unwrap().0 -= m;
        });
        let mut n = now.into_inner().unwrap();
        assert!(n.1 <= limit, "{}", n.1);
        n.2.sort();
        assert_eq!(n.2, [0, 1, 2, 3, 4, 5]);
    }

    /// The whole way with a translator that only turns the processor's number: a failure leaves the folder as it was,
    /// the next run makes only what is missing, and both names of a program end up as one translated file.
    #[test]
    fn a_failed_run_changes_nothing_and_the_next_one_goes_on() {
        let d = folder("run");
        let (dir, work, sys) = (d.join("tools"), d.join("work"), d.join("system"));
        for p in [&dir, &work, &sys.join("System/Library/dyld")] {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(sys.join("System/Library/dyld/dyld_shared_cache_x86_64"), b"").unwrap();
        for n in ["a", "b"] {
            fs::write(dir.join(n), arm(2, 1)).unwrap();
            fs::set_permissions(dir.join(n), fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::hard_link(dir.join("a"), dir.join("a2")).unwrap();
        let tool = d.join("m27aot");
        let log = d.join("log");
        // m27aot IN -o OUT ...: byte 4 of a Mach-O header is the processor's
        fs::write(&tool, format!("#!/bin/sh\ncase $1 in --*) exit 0;; esac\necho \"$*\" >> '{0}'\n[ -e '{1}' ] && case $1 in */b) exit 1;; esac\nhead -c 4 \"$1\" > \"$3\"; printf '\\007' >> \"$3\"; tail -c +6 \"$1\" >> \"$3\"\n", log.display(), d.join("no-b").display())).unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(d.join("no-b"), "").unwrap();
        let mut args = crate::Args::empty();
        for (k, v) in [("dir", &dir), ("work", &work), ("system", &sys), ("m27aot", &tool), ("rt", &d)] {
            args.set(k, v.display().to_string());
        }
        args.set("thread-stack", "8".into());
        let checked = std::cell::Cell::new(0);
        let run = |a: &crate::Args| run_with(a, &|work, _| {
            assert!(work.join("list.tsv").is_file());
            assert_eq!(fs::read(dir.join("a")).unwrap(), arm(2, 1), "nothing is in place before the check");
            checked.set(checked.get() + 1);
            Ok(())
        });
        let e = run(&args).unwrap_err();
        assert!(format!("{e:#}").contains(": b"), "{e:#}");
        assert_eq!(fs::read(dir.join("a")).unwrap(), arm(2, 1));
        fs::remove_file(d.join("no-b")).unwrap();
        fs::write(&log, "").unwrap();
        run(&args).unwrap_or_else(|e| panic!("{e:#}"));
        let l = fs::read_to_string(&log).unwrap();
        assert_eq!(l.lines().count(), 1, "{l}");
        assert!(l.contains("/b ") && l.contains("--thread-stack 8"), "{l}");
        for n in ["a", "a2", "b"] {
            assert_eq!(fs::read(dir.join(n)).unwrap()[4], 7, "{n}");
        }
        assert_eq!(fs::metadata(dir.join("a")).unwrap().ino(), fs::metadata(dir.join("a2")).unwrap().ino());
        assert_eq!(fs::metadata(dir.join("b")).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(checked.get(), 1);
        // everything is in place: nothing is left to do
        run_with(&args, &|_, _| Ok(())).unwrap();
        fs::remove_dir_all(&d).unwrap();
    }
}
