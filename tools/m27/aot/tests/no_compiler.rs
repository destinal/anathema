//! The Cranelift backend starts no compiler. On a Mac without developer tools `clang` is Apple's placeholder: starting it
//! opens a window that says the tools are missing, once per translated program. Needs clang and ld64.lld to make the input.
#![cfg(all(feature = "cranelift", unix))]
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

#[test]
fn no_compiler_is_started_when_nothing_is_left_to_compile() {
    let tool = |n: &str| Command::new(n).arg("--version").output().is_ok();
    if !tool("clang") || !tool("ld64.lld") {
        eprintln!("no clang or ld64.lld: skipped");
        return;
    }
    let d = std::env::temp_dir().join(format!("m27aot-no-cc-{}", std::process::id()));
    std::fs::create_dir_all(d.join("bin")).unwrap();
    std::fs::create_dir_all(d.join("rt")).unwrap();
    let run = |c: &mut Command| {
        let o = c.current_dir(&d).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    std::fs::write(d.join("a.c"), "int main(void) { return 0; }\n").unwrap();
    std::fs::write(d.join("e.c"), "\n").unwrap();
    std::fs::write(d.join("System.tbd"), "--- !tapi-tbd\ntbd-version: 4\ntargets: [ arm64-macos ]\ninstall-name: '/usr/lib/libSystem.B.dylib'\nexports:\n  - targets: [ arm64-macos ]\n    symbols: [ dyld_stub_binder ]\n...\n").unwrap();
    run(Command::new("clang").args(["-target", "arm64-apple-macos14", "-O1", "-c", "a.c", "-o", "a.o"]));
    run(Command::new("ld64.lld").args(["-arch", "arm64", "-platform_version", "macos", "14.0", "14.0", "a.o", "System.tbd", "-o", "a"]));
    // empty runtime objects do: the search for a compiler comes before they are linked
    for f in ["aot_rt.c", "aot_abi.c", "aot_eh.c", "aot_x86.s", "aot_cxx.cpp", "aot_swlayout.c", "aot_swhook.c", "aot_addm.c", "aot_spatial.s"] {
        run(Command::new("clang").args(["-target", "x86_64-apple-macos14", "-c", "e.c", "-o", &format!("rt/{f}.o")]));
    }
    for n in ["clang", "clang-21", "clang-20", "clang-19", "clang-18", "clang-17"] {
        let p = d.join("bin").join(n);
        std::fs::write(&p, format!("#!/bin/sh\necho \"$0 $*\" >> {}\nexit 1\n", d.join("started").display())).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_m27aot"))
        .current_dir(&d)
        .env("PATH", d.join("bin"))
        .env_remove("M27AOT_CC")
        .args(["a", "-o", "b", "--work", "w", "--backend", "cranelift", "--rt-objs", "rt", "--no-sign"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    let started = std::fs::read_to_string(d.join("started")).unwrap_or_default();
    std::fs::remove_dir_all(&d).unwrap();
    assert!(err.contains("compiling 0 files"), "{err}");
    assert_eq!(started, "", "a compiler was started");
}
