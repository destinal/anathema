//! The line of the stop in aot_enter_c when an async function's size cannot be told, through the real rt/aot_rt.c
//! (tests/async_stop/main.c). Needs clang and an x86_64 Linux host; elsewhere there is nothing to run.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::path::Path;
use std::process::Command;

#[test]
fn async_stop_gives_its_reason_on_the_console_once() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cc = std::env::var("M27AOT_CC").unwrap_or_else(|_| "clang".into());
    if Command::new(&cc).arg("--version").output().is_err() {
        eprintln!("no {cc}: skipped");
        return;
    }
    let bin = std::env::temp_dir().join(format!("m27aot-async-stop-{}", std::process::id()));
    let run = |c: &mut Command| {
        let o = c.output().unwrap();
        (o.status.success(), format!("{}\n{}{}", o.status, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    let (ok, out) = run(Command::new(&cc)
        .args(["--target=x86_64-linux-gnu", "-D_GNU_SOURCE", "-O1", "-w", "-Wno-error=incompatible-pointer-types", "-Wno-int-conversion"])
        .args(["-no-pie", "-Wl,--unresolved-symbols=ignore-all", "-I"])
        .arg(root.join("tests/linux_rt"))
        .arg("-I")
        .arg(root.join("rt"))
        .arg(root.join("tests/async_stop/main.c"))
        .args(["-lm", "-pthread", "-o"])
        .arg(&bin));
    assert!(ok, "{out}");
    let (ok, out) = run(&mut Command::new(&bin));
    let _ = std::fs::remove_file(&bin);
    assert!(ok, "{out}");
}
