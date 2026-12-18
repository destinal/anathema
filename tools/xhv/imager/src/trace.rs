// SPDX-License-Identifier: MIT
//! Trace mode (lab only): register traces of a vendor driver on real hardware, for checking device models. The
//! signed manifest lists files to fetch (driver modules, firmware; each checked against its SHA-512) and steps:
//!
//!   step tracer on                  mmiotrace on (every ioremap made from now on is traced)
//!   step load /trace/x.ko [params]  load a module (a .ko.zst is decompressed by the kernel)
//!   step lspci NAME ARGS...         run lspci, upload its output as NAME
//!   step idle SECS
//!   step unload NAME
//!   step tracer off                 stop, drain, upload the rest of the trace
//!   step dmesg                      upload the kernel log
//!
//! The trace streams to the lab server in 8 MiB parts while it is taken. No disk is opened: everything lives in RAM.

use crate::{net, say, sha512, Manifest};
use std::ffi::CString;
use std::fs;
use std::io::{Read, Write};
use std::os::raw::{c_int, c_long};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

extern "C" {
    fn syscall(n: c_long, ...) -> c_long;
    fn __errno_location() -> *mut c_int;
}

const SYS_FINIT_MODULE: c_long = 313;
const SYS_DELETE_MODULE: c_long = 176;
const O_NONBLOCK: i32 = 0o4000;
const PART: usize = 8 << 20;
const TRACING: &str = "/sys/kernel/tracing";

fn errno() -> i32 {
    unsafe { *__errno_location() }
}

fn post(srv: &str, id: &str, kind: &str, part: usize, last: bool, body: &[u8]) {
    let path = format!("/trace?id={id}&kind={kind}&part={part}{}", if last { "&last=1" } else { "" });
    if let Err(e) = net::post(srv, &path, body) {
        say!("trace: upload of {kind} part {part} failed: {e}");
    }
}

struct Reader {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<(usize, usize)>,
}

fn tracer_on(srv: &str, id: &str) -> Result<Reader, String> {
    crate::sys::mnt("tracefs", TRACING, "tracefs");
    // a big ring so the driver's busiest moments are not dropped while the reader uploads
    let _ = fs::write(format!("{TRACING}/buffer_size_kb"), "32768"); // per CPU
    fs::write(format!("{TRACING}/current_tracer"), "mmiotrace").map_err(|e| format!("mmiotrace: {e}"))?;
    let mut pipe = fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(format!("{TRACING}/trace_pipe"))
        .map_err(|e| format!("trace_pipe: {e}"))?;
    let stop = Arc::new(AtomicBool::new(false));
    let st = stop.clone();
    let (srv, id) = (srv.to_string(), id.to_string());
    let handle = std::thread::spawn(move || {
        let mut part = Vec::with_capacity(PART + 65536);
        let mut buf = vec![0u8; 1 << 20];
        let (mut n_part, mut total) = (0usize, 0usize);
        let mut quiet = 0;
        loop {
            match pipe.read(&mut buf) {
                Ok(n) if n > 0 => {
                    part.extend_from_slice(&buf[..n]);
                    total += n;
                    quiet = 0;
                    if part.len() >= PART {
                        post(&srv, &id, "mmiotrace", n_part, false, &part);
                        n_part += 1;
                        part.clear();
                    }
                }
                _ => {
                    if st.load(SeqCst) {
                        quiet += 1;
                        if quiet > 25 {
                            break;
                        }
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        post(&srv, &id, "mmiotrace", n_part, true, &part);
        (n_part + 1, total)
    });
    Ok(Reader { stop, handle })
}

fn load(path: &str, params: &str) -> String {
    let Ok(f) = fs::File::open(path) else { return format!("{path}: missing") };
    let p = CString::new(params).unwrap();
    let flags: c_long = if path.ends_with(".zst") || path.ends_with(".xz") || path.ends_with(".gz") { 4 } else { 0 };
    let r = unsafe { syscall(SYS_FINIT_MODULE, f.as_raw_fd() as c_long, p.as_ptr(), flags) };
    if r == 0 { format!("{path}: loaded") } else { format!("{path}: error {}", errno()) }
}

fn unload(name: &str) -> String {
    let n = CString::new(name).unwrap();
    let r = unsafe { syscall(SYS_DELETE_MODULE, n.as_ptr(), O_NONBLOCK as c_long) };
    if r == 0 { format!("{name}: unloaded") } else { format!("{name}: unload error {}", errno()) }
}

fn dmesg() -> Vec<u8> {
    let mut out = Vec::new();
    let Ok(mut f) = fs::OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open("/dev/kmsg") else { return out };
    let mut buf = vec![0u8; 8192];
    while let Ok(n) = f.read(&mut buf) {
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
    }
    out
}

pub fn run(srv: &str, m: &Manifest) -> Result<(), String> {
    let id = m.id.as_str();
    let mut log = String::new();
    for (h, size, url, dest) in &m.fetch {
        let d = net::get(srv, url, None)?;
        if d.len() as u64 != *size || sha512(&d) != *h {
            return Err(format!("{url}: size or sha512 differs from the manifest"));
        }
        if let Some(dir) = std::path::Path::new(dest).parent() {
            let _ = fs::create_dir_all(dir);
        }
        fs::write(dest, &d).map_err(|e| format!("{dest}: {e}"))?;
        // programs and the dynamic loader fetched for the run (lspci) must be executable
        if dest.starts_with("/usr/bin/") || dest.starts_with("/lib64/") {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dest, fs::Permissions::from_mode(0o755));
        }
        log.push_str(&format!("fetched {dest} ({size} bytes, sha512 ok)\n"));
    }
    say!("trace: {} files fetched and checked", m.fetch.len());
    let mut reader: Option<Reader> = None;
    for step in &m.steps {
        let mut w = step.split_whitespace();
        let line = match (w.next(), w.next()) {
            (Some("tracer"), Some("on")) => match tracer_on(srv, id) {
                Ok(r) => {
                    reader = Some(r);
                    "mmiotrace on".to_string()
                }
                Err(e) => return Err(e),
            },
            (Some("tracer"), Some("off")) => {
                let _ = fs::write(format!("{TRACING}/current_tracer"), "nop");
                match reader.take() {
                    Some(r) => {
                        r.stop.store(true, SeqCst);
                        let (parts, bytes) = r.handle.join().unwrap_or((0, 0));
                        format!("mmiotrace off: {bytes} bytes in {parts} parts uploaded")
                    }
                    None => "tracer was not on".to_string(),
                }
            }
            (Some("load"), Some(path)) => load(path, &w.collect::<Vec<_>>().join(" ")),
            (Some("unload"), Some(name)) => unload(name),
            (Some("idle"), Some(secs)) => {
                std::thread::sleep(Duration::from_secs_f64(secs.parse().unwrap_or(5.0)));
                format!("idled {secs} s")
            }
            (Some("lspci"), Some(name)) => {
                let args: Vec<&str> = w.collect();
                match std::process::Command::new("/usr/bin/lspci").args(&args).output() {
                    Ok(o) => {
                        let mut b = o.stdout;
                        b.extend_from_slice(&o.stderr);
                        post(srv, id, &format!("lspci-{name}"), 0, true, &b);
                        format!("lspci {name}: {} bytes", b.len())
                    }
                    Err(e) => format!("lspci {name}: {e}"),
                }
            }
            (Some("dmesg"), _) => {
                let b = dmesg();
                post(srv, id, "dmesg", 0, true, &b);
                format!("dmesg: {} bytes", b.len())
            }
            _ => format!("unknown step {step:?}"),
        };
        say!("trace: {}", line);
        log.push_str(&line);
        log.push('\n');
    }
    post(srv, id, "steps", 0, true, log.as_bytes());
    let _ = std::io::stdout().flush();
    Ok(())
}
