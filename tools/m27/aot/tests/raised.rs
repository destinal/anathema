//! A set-id program takes nothing from the environment of whoever started it: the real rt/aot_rt.c (tests/raised), compiled as an
//! ordinary program and as a set-id one. Needs clang and an x86_64 Linux host; elsewhere there is nothing to run.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::path::Path;
use std::process::Command;

/// What the program prints with these variables, None without clang.
fn run(name: &str, defs: &[&str], env: &[(&str, &str)]) -> Option<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cc = std::env::var("M27AOT_CC").unwrap_or_else(|_| "clang".into());
    if Command::new(&cc).arg("--version").output().is_err() {
        eprintln!("no {cc}: skipped");
        return None;
    }
    let bin = std::env::temp_dir().join(format!("m27aot-raised-{name}-{}", std::process::id()));
    let o = Command::new(&cc)
        .args(["--target=x86_64-linux-gnu", "-D_GNU_SOURCE", "-O2", "-w", "-Wno-error=incompatible-pointer-types", "-Wno-int-conversion"])
        .args(defs)
        .args(["-no-pie", "-Wl,--unresolved-symbols=ignore-all", "-I"])
        .arg(root.join("tests/linux_rt"))
        .arg("-I")
        .arg(root.join("rt"))
        .args([root.join("tests/raised/main.c"), root.join("rt/aot_x86.s")])
        .args(["-lm", "-pthread", "-o"])
        .arg(&bin)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = Command::new(&bin).envs(env.iter().copied()).output().unwrap();
    let _ = std::fs::remove_file(&bin);
    assert!(o.status.success(), "{}\n{}{}", o.status, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    Some(String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
}

const ALL: [(&str, &str); 4] = [("M27AOT_ANY", "1"), ("M27AOT_TRACE", "0 7fffffff"), ("M27AOT_TRACE_STDERR", "1"), ("M27AOT_NARROW_LOG", "1")];
const NOTHING: &str = "env 0 detail 0 log 0 trace 0 narrow 0 go GODEBUG=asyncpreemptoff=0,asyncpreemptoff=1\n";

#[test]
fn an_ordinary_program_obeys() {
    let Some(o) = run("plain", &[], &ALL) else { return };
    assert!(o.contains("env 1 detail 0 log 0 trace 1 narrow 1 go GODEBUG=asyncpreemptoff=0\n") && o.contains("m27aot-trace-start"), "{o}");
    let o = run("plain-load", &[], &[("M27AOT_LOADONLY", "1")]).unwrap();
    assert_eq!(o, "m27aot-loadonly[raised] ok\n");
}

#[test]
fn a_set_id_program_does_not() {
    let set = ["-DISSETUGID=1"];
    let Some(o) = run("set", &set, &ALL) else { return };
    assert_eq!(o, NOTHING);
    assert_eq!(run("set-load", &set, &[("M27AOT_LOADONLY", "1")]).unwrap(), NOTHING);
    assert_eq!(run("set-detail", &set, &[("M27AOT_CRASH_DETAIL", "1")]).unwrap(), NOTHING);
    // details go to the starter's stderr and to a file in /tmp: not for a set-id program, also when the boot arguments ask
    assert_eq!(run("set-boot", &["-DISSETUGID=1", "-DBOOTARG"], &[]).unwrap(), NOTHING);
}

/// A new switch goes through aot_env too.
#[test]
fn the_environment_has_one_door() {
    let rt = Path::new(env!("CARGO_MANIFEST_DIR")).join("rt");
    let mut seen = Vec::new();
    for f in std::fs::read_dir(rt).unwrap() {
        let f = f.unwrap().path();
        if !f.is_file() {
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(&f).unwrap()).into_owned();
        for l in text.lines().filter(|l| ["getenv(", "environ;", "_NSGetEnviron()"].iter().any(|w| l.contains(w))) {
            seen.push(format!("{}: {}", f.file_name().unwrap().to_string_lossy(), l.trim()));
        }
    }
    assert_eq!(seen, ["aot_rt.c: const char *aot_env(const char *name) { return aot_raised() ? NULL : getenv(name); }"]);
}
