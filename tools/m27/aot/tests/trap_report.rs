//! An instruction m27aot cannot translate becomes a trap; the log and `--report` must say so with either backend. Needs a clang
//! that links arm64 Mach-O (a Mac, or lld); elsewhere there is nothing to translate.
use std::process::Command;

#[test]
fn unsupported_instructions_are_reported() {
    let dir = std::env::temp_dir().join(format!("m27aot-trap-report-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (src, bin) = (dir.join("t.c"), dir.join("t"));
    // cntb x0 (SVE), which no program for Apple's processors may use
    std::fs::write(&src, "int main(int c, char **v) { __asm__ volatile(\".inst 0x0420e3e0\" ::: \"x0\"); return c; }\n").unwrap();
    let cc = std::env::var("M27AOT_CC").unwrap_or_else(|_| "clang".into());
    let mut cmd = Command::new(&cc);
    cmd.args(["-target", "arm64-apple-macos14", "-O1", "-o"]).arg(&bin).arg(&src);
    if !cfg!(target_os = "macos") {
        cmd.args(["-nostdlib", "-fuse-ld=lld"]);
    }
    if !cmd.output().is_ok_and(|o| o.status.success()) {
        eprintln!("no {cc} that links arm64 Mach-O: skipped");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let backends: &[&str] = if cfg!(feature = "cranelift") { &["c", "cranelift"] } else { &["c"] };
    for b in backends {
        let report = dir.join(format!("{b}.json"));
        // it may stop later, without runtime objects to link: the report is written either way
        let o = Command::new(env!("CARGO_BIN_EXE_m27aot"))
            .arg(&bin)
            .arg("-o")
            .arg(dir.join("out"))
            .arg("--work")
            .arg(dir.join(b))
            .args(["--portable", "--backend", b, "--report"])
            .arg(&report)
            .output()
            .unwrap();
        let (r, log) = (std::fs::read_to_string(&report).unwrap(), String::from_utf8_lossy(&o.stderr).into_owned());
        assert!(!r.contains("\"unsupported_as_traps\": {}"), "{b}: {r}\n{log}");
        assert!(log.contains("lifted as traps"), "{b}: {log}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
