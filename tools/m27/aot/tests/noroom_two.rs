//! Entries without room for a jump in two translated images of one process: the handler of the image loaded last gets the
//! trap of either, and must leave it to the other's (swift-frontend ended when a macro plug-in had been loaded). Through the
//! real rt/aot_rt.c (tests/noroom_two). Needs clang and an x86_64 Linux host; elsewhere there is nothing to run.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::path::Path;
use std::process::Command;

#[test]
fn an_entry_without_room_is_found_in_every_image() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cc = std::env::var("M27AOT_CC").unwrap_or_else(|_| "clang".into());
    if Command::new(&cc).arg("--version").output().is_err() {
        eprintln!("no {cc}: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("m27aot-noroom-two-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (lib, bin) = (dir.join("lib.so"), dir.join("main"));
    let run = |c: &mut Command| {
        let o = c.output().unwrap();
        (o.status.success(), format!("{}\n{}{}", o.status, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    let (ok, out) = run(Command::new(&cc)
        .args(["--target=x86_64-linux-gnu", "-D_GNU_SOURCE", "-O1", "-w", "-Wno-error=incompatible-pointer-types", "-Wno-int-conversion"])
        .args(["-shared", "-fPIC", "-Wl,-Bsymbolic,-z,lazy", "-Wl,--unresolved-symbols=ignore-all", "-I"])
        .arg(root.join("tests/linux_rt"))
        .arg("-I")
        .arg(root.join("rt"))
        .arg(root.join("tests/noroom_two/lib.c"))
        .args(["-lm", "-pthread", "-o"])
        .arg(&lib));
    assert!(ok, "{out}");
    let (ok, out) = run(Command::new(&cc)
        .args(["--target=x86_64-linux-gnu", "-O1", "-w", "-rdynamic"])
        .arg(root.join("tests/noroom_two/main.c"))
        .args(["-ldl", "-pthread", "-o"])
        .arg(&bin));
    assert!(ok, "{out}");
    let copy = dir.join("copy.so");
    std::fs::copy(&lib, &copy).unwrap();
    let (ok, out) = run(Command::new(&bin).arg(&lib).arg(&copy));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok && out.matches("ok").count() == 2, "{out}");
}
