//! The real rt/aot_x86.s and rt/aot_pop.h under native swifttailcc callers made by LLVM (tests/async_pop): an async
//! function entered through aot_enter has to pop exactly the stack argument area its caller reserved, for 1 to 14
//! argument words, with and without the size from the signature, and a contradiction has to be noticed. Needs clang and
//! an x86_64 Linux host; elsewhere there is nothing to run.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::path::Path;
use std::process::Command;

#[test]
fn async_entries_pop_what_the_caller_reserved() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cc = std::env::var("M27AOT_CC").unwrap_or_else(|_| "clang".into());
    if Command::new(&cc).arg("--version").output().is_err() {
        eprintln!("no {cc}: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("m27aot-async-pop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |c: &mut Command| {
        let o = c.output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    // Darwin symbol names (a leading underscore) and ELF both: the asm is only assembled for the ELF target
    let rt = dir.join("rt.o");
    let (ok, out) = run(Command::new(&cc).args(["-c", "--target=x86_64-linux-gnu", "-o"]).arg(&rt).arg(root.join("rt/aot_x86.s")));
    assert!(ok, "{out}");
    let t = root.join("tests/async_pop");
    let bin = dir.join("t");
    let (ok, out) = run(Command::new(&cc)
        .args(["--target=x86_64-linux-gnu", "-O1", "-no-pie", "-Wno-override-module", "-I"])
        .arg(root.join("rt"))
        .args([t.join("main.c"), t.join("callee.s"), t.join("callers.ll"), rt])
        .arg("-o")
        .arg(&bin));
    assert!(ok, "{out}");
    let (ok, out) = run(&mut Command::new(&bin));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "{out}");
}
