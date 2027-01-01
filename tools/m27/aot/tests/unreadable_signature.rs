//! A program with a signature that can't be read in full is refused: translated without the part that wasn't read, it could
//! run without its entitlements and so without its sandbox. Asked of the real program, because the exit code (5) is what
//! anathema-translate and the build go by. Needs clang and ld64.lld to make the input.
#![cfg(all(feature = "cranelift", unix))]
use std::path::PathBuf;
use std::process::{Command, Output};

const SANDBOX: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>com.apple.security.app-sandbox</key><true/></dict></plist>\n";

fn le(f: &[u8], at: usize) -> usize {
    u32::from_le_bytes(f[at..at + 4].try_into().unwrap()) as usize
}

fn be(f: &[u8], at: usize) -> usize {
    u32::from_be_bytes(f[at..at + 4].try_into().unwrap()) as usize
}

fn set(f: &mut [u8], at: usize, v: u32) {
    f[at..at + 4].copy_from_slice(&v.to_be_bytes());
}

fn set_le(f: &mut [u8], at: usize, v: u32) {
    f[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// Where the load command `want` is.
fn command(f: &[u8], want: usize) -> usize {
    let mut at = 32;
    while le(f, at) != want {
        at += le(f, at + 4);
    }
    at
}

fn signature(f: &[u8]) -> usize {
    le(f, command(f, 0x1d) + 8)
}

/// The place in the index of the blob in `slot`.
fn entry(f: &[u8], slot: usize) -> usize {
    let s = signature(f);
    (0..be(f, s + 8)).map(|i| s + 12 + 8 * i).find(|e| be(f, *e) == slot).unwrap()
}

fn blob(f: &[u8], slot: usize) -> usize {
    signature(f) + be(f, entry(f, slot) + 4)
}

/// Takes the blob of `slot` out of the index; the CodeDirectory keeps its hash.
fn drop_slot(f: &mut [u8], slot: usize) {
    let (s, e) = (signature(f), entry(f, slot));
    let n = be(f, s + 8);
    f.copy_within(e + 8..s + 12 + 8 * n, e);
    set(f, s + 8, n as u32 - 1);
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn run(&self, program: &str, args: &[&str]) -> Output {
        Command::new(program).args(args).current_dir(&self.0).output().unwrap()
    }
    fn must(&self, program: &str, args: &[&str]) -> Output {
        let o = self.run(program, args);
        assert!(o.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        o
    }
    fn aot(&self, args: &[&str]) -> Output {
        self.run(env!("CARGO_BIN_EXE_m27aot"), args)
    }
    fn translate(&self, file: &str) -> Output {
        let _ = std::fs::remove_file(self.0.join("out"));
        self.aot(&[file, "-o", "out", "--work", "w", "--backend", "cranelift", "--rt-objs", "rt"])
    }
    fn ents(&self, file: &str) -> String {
        String::from_utf8(self.must(env!("CARGO_BIN_EXE_m27aot"), &["--dump-ents", file]).stdout).unwrap()
    }
}

/// `plain`, an arm64 program without a signature, and `signed`, the same in the sandbox.
fn inputs() -> Option<Dir> {
    let tool = |n: &str| Command::new(n).arg("--version").output().is_ok();
    if !tool("clang") || !tool("ld64.lld") {
        assert!(std::env::var_os("CI").is_none(), "no clang or ld64.lld: in CI this test has to run");
        // written to the stream itself: what eprintln! says in a passing test is not shown
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), "SKIPPED, not passed: a test of unreadable_signature.rs, no clang or ld64.lld");
        return None;
    }
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = Dir(std::env::temp_dir().join(format!("m27aot-unreadable-{}-{n}", std::process::id())));
    std::fs::create_dir_all(d.0.join("rt")).unwrap();
    let put = |n: &str, s: &str| std::fs::write(d.0.join(n), s).unwrap();
    put("a.c", "int main(void) { return 0; }\n");
    put("e.c", "\n");
    put("sandbox.plist", SANDBOX);
    put("System.tbd", "--- !tapi-tbd\ntbd-version: 4\ntargets: [ arm64-macos ]\ninstall-name: '/usr/lib/libSystem.B.dylib'\nexports:\n  - targets: [ arm64-macos ]\n    symbols: [ dyld_stub_binder ]\n...\n");
    d.must("clang", &["-target", "arm64-apple-macos14", "-O1", "-c", "a.c", "-o", "a.o"]);
    d.must("ld64.lld", &["-arch", "arm64", "-platform_version", "macos", "14.0", "14.0", "-no_adhoc_codesign", "a.o", "System.tbd", "-o", "plain"]);
    for f in ["aot_rt.c", "aot_abi.c", "aot_eh.c", "aot_x86.s", "aot_cxx.cpp", "aot_swlayout.c", "aot_swhook.c", "aot_addm.c", "aot_spatial.s"] {
        d.must("clang", &["-target", "x86_64-apple-macos14", "-c", "e.c", "-o", &format!("rt/{f}.o")]);
    }
    std::fs::copy(d.0.join("plain"), d.0.join("signed")).unwrap();
    d.must(env!("CARGO_BIN_EXE_m27aot"), &["--sign", "signed", "--ident", "test.signed", "--entitlements", "sandbox.plist"]);
    Some(d)
}

type Change = (&'static str, fn(&mut Vec<u8>));

/// Every way a signature can't be read. Each of them left the sandbox out of the translation, which then succeeded, or
/// left out something else the signature says.
const BROKEN: &[Change] = &[
    ("65 blobs", |f| { let s = signature(f); set(f, s + 8, 65) }),
    ("two blobs in one slot", |f| { let (e, r) = (entry(f, 5), entry(f, 2)); f.copy_within(e..e + 8, r) }),
    ("an index cut short", |f| { let s = signature(f); set(f, s + 4, 16) }),
    ("a blob that begins outside", |f| { let e = entry(f, 5); set(f, e + 4, 0x7fff_0000) }),
    ("a blob that ends outside", |f| { let b = blob(f, 5); set(f, b + 4, 0x7fff_0000) }),
    ("an empty blob", |f| { let b = blob(f, 5); set(f, b + 4, 0) }),
    ("entitlements of another kind", |f| { let b = blob(f, 5); set(f, b, 0xfade_7173) }),
    ("DER entitlements of another kind", |f| { let (e, r) = (entry(f, 5), entry(f, 2)); f.copy_within(e + 4..e + 8, r + 4); set(f, r, 7) }),
    ("empty XML entitlements beside DER ones", |f| { let b = blob(f, 5); set(f, b + 4, 8) }),
    ("entitlements taken out of the index", |f| { drop_slot(f, 5); drop_slot(f, 7) }),
    ("DER entitlements taken out of the index", |f| drop_slot(f, 7)),
    ("DER entitlements only", |f| { let (e, b) = (entry(f, 5), blob(f, 5)); set(f, e, 7); set(f, b, 0xfade_7172) }),
    ("another kind of signature", |f| { let s = signature(f); set(f, s, 0xfade_0cc1) }),
    ("a signature longer than its place", |f| { let s = signature(f); set(f, s + 4, 0x7fff_0000) }),
    ("a signature outside the file", |f| { let c = command(f, 0x1d); set_le(f, c + 8, 0x7fff_0000) }),
    ("two signatures", |f| { let (c, u) = (command(f, 0x1d), command(f, 0x1b)); f.copy_within(c + 8..c + 16, u + 8); set_le(f, u, 0x1d) }),
    ("a CodeDirectory of another kind", |f| { let b = blob(f, 0); set(f, b, 0xfade_0c03) }),
    ("a CodeDirectory that is too short", |f| { let b = blob(f, 0); set(f, b + 4, 20) }),
    ("an identifier outside", |f| { let b = blob(f, 0); set(f, b + 20, 0x7fff_0000) }),
    ("hashes outside", |f| { let b = blob(f, 0); set(f, b + 16, 8) }),
];

fn refused(o: &Output) -> Result<(), String> {
    let err = String::from_utf8_lossy(&o.stderr);
    match o.status.code() {
        Some(5) if err.contains("its signature can't be read in full") && o.stdout.is_empty() => Ok(()),
        c => Err(format!("exit {c:?}, {}", err.lines().last().unwrap_or("no message"))),
    }
}

#[test]
fn a_signature_that_cannot_be_read_ends_the_translation() {
    let Some(d) = inputs() else { return };
    let good = std::fs::read(d.0.join("signed")).unwrap();
    let mut wrong = vec![];
    for (what, change) in BROKEN {
        let mut f = good.clone();
        change(&mut f);
        std::fs::write(d.0.join("bad"), &f).unwrap();
        if let Err(e) = refused(&d.translate("bad")) {
            let now = if !d.0.join("out").exists() { "no output" } else if d.ents("out") == SANDBOX { "translated" } else { "translated WITHOUT its sandbox" };
            wrong.push(format!("{what}: {now} ({e})"));
        } else if d.0.join("out").exists() {
            wrong.push(format!("{what}: refused, but there is an output"));
        }
        for ask in ["--dump-ident", "--dump-ents"] {
            if let Err(e) = refused(&d.aot(&[ask, "bad"])) {
                wrong.push(format!("{what}: {ask}: {e}"));
            }
        }
        // signed again in place, as the build does: the file stays as it was
        if let Err(e) = refused(&d.aot(&["--sign", "bad", "--ident", "x"])) {
            wrong.push(format!("{what}: --sign: {e}"));
        } else if std::fs::read(d.0.join("bad")).unwrap() != f {
            wrong.push(format!("{what}: --sign changed the file"));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Nothing of this is asked of a program that has no signature, and a whole one is carried over as before.
#[test]
fn without_a_signature_and_with_a_good_one_all_is_as_before() {
    let Some(d) = inputs() else { return };
    for (file, ents) in [("plain", ""), ("signed", SANDBOX)] {
        let o = d.translate(file);
        assert!(o.status.success(), "{file}: {}", String::from_utf8_lossy(&o.stderr));
        assert_eq!(d.ents("out"), ents, "{file}");
        assert!(d.aot(&["--dump-ident", file]).status.success(), "{file}");
    }
    assert_eq!(d.must(env!("CARGO_BIN_EXE_m27aot"), &["--dump-ident", "out"]).stdout.trim_ascii(), b"test.signed");
}
