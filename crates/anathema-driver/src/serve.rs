//! The service: one connection is one request (docs/driver-manager.md, 2).

use crate::engine::{line, Answer, Bad, Engine, Peer, Proof, World};
use crate::files::{Files, No};
use crate::firmware;
use crate::unpack;
use base64::Engine as _;
use serde_json::{json, Value};
use std::io::{BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// A client may be slow, but not silent.
const PATIENCE: Duration = Duration::from_secs(30);
/// More than any archive needs.
const UNPACK_LASTS: Duration = Duration::from_secs(120);

/// Finds the driver in `sent` in a child with the rights of `uid`, or of whoever runs this if that is not root.
pub fn unpack_apart(program: &Path, uid: u32, gid: u32, name: &str, sent: &Files) -> Result<(String, Files), No> {
    let gone = |e: std::io::Error| crate::files::damaged(e);
    let mut c = Command::new(program);
    c.arg("unpack").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).env_clear().current_dir("/");
    // SAFETY: geteuid and setrlimit are safe between fork and exec
    unsafe {
        if libc::geteuid() == 0 {
            c.uid(uid).gid(gid);
        }
        c.pre_exec(|| {
            let limit = |what, most: u64| {
                let l = libc::rlimit { rlim_cur: most as libc::rlim_t, rlim_max: most as libc::rlim_t };
                libc::setrlimit(what, &l)
            };
            limit(libc::RLIMIT_CPU, 60);
            limit(libc::RLIMIT_FSIZE, 0);
            limit(libc::RLIMIT_CORE, 0);
            limit(libc::RLIMIT_DATA, 2 << 30);
            Ok(())
        });
    }
    let mut child = c.spawn().map_err(gone)?;
    let (mut to, from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    std::thread::scope(|s| {
        s.spawn(move || sent.send(name, &mut to));
        let (done, wait) = mpsc::channel::<()>();
        let pid = child.id() as i32;
        s.spawn(move || {
            if wait.recv_timeout(UNPACK_LASTS) == Err(mpsc::RecvTimeoutError::Timeout) {
                // SAFETY: our own child, not waited for yet
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        });
        let r = unpack::from_child(&mut BufReader::new(from));
        // whatever it still wants to say, nobody listens
        let _ = child.kill();
        let _ = done.send(());
        let _ = child.wait();
        r
    })
}

fn word<'a>(v: &'a Value, k: &str) -> Result<&'a str, Bad> {
    v[k].as_str().ok_or_else(|| Bad("bad-request", json!({"detail": format!("no {k}")})))
}

fn proof(v: &Value) -> Result<Proof, Bad> {
    if let Some(a) = v["auth"].as_str() {
        let form = base64::engine::general_purpose::STANDARD.decode(a).map_err(|_| Bad("bad-request", json!({"detail": "auth"})))?;
        return Ok(Proof::Form(form));
    }
    match (v["user"].as_str(), v["password"].as_str()) {
        (Some(u), Some(p)) => Ok(Proof::Password { user: u.into(), password: p.into() }),
        _ => Ok(Proof::None),
    }
}

fn ask<W: World>(e: &Engine<W>, peer: &Peer, head: &Value, input: &mut dyn Read, tell: &mut dyn FnMut(&str)) -> Answer {
    // before a byte of an upload is taken: the parser behind it runs for root
    if peer.sandboxed {
        return Err(Bad("sandboxed", json!({})));
    }
    if head["v"] != 1 {
        return Err(Bad("bad-request", json!({"detail": "version"})));
    }
    match word(head, "do")? {
        "check" => {
            tell("receiving");
            let (name, sent) = match Files::receive(head, input) {
                Ok(x) => x,
                Err(n) if n.code == "too-big" => return Err(Bad("too-big", json!({}))),
                Err(n) => return Err(Bad("bad-request", json!({"detail": n.names.join(" ")}))),
            };
            tell("checking");
            e.check(peer, &name, sent)
        }
        "check-listed" => {
            tell("receiving");
            let (_, sent) = Files::receive(head, input).map_err(|n| Bad(if n.code == "too-big" { "too-big" } else { "bad-request" }, json!({"detail": n.names.join(" ")})))?;
            tell("checking");
            e.check_listed(peer, sent)
        }
        "firmware" => {
            // before 75 MB are taken from somebody who may not add them
            e.admin(peer)?;
            tell("receiving");
            let (_, sent) = Files::receive(head, input).map_err(|n| Bad(if n.code == "too-big" { "too-big" } else { "bad-request" }, json!({"detail": n.names.join(" ")})))?;
            tell("checking");
            firmware::add(e, &firmware::List::ours(), Path::new("/"), (0, 0), peer, &sent, &proof(head)?, tell)
        }
        "try" => e.try_it(peer, word(head, "sha256")?, &proof(head)?, tell),
        "check-again" => e.check_again(peer, word(head, "id")?),
        "keep" => e.keep(peer, word(head, "id")?, &proof(head)?, tell),
        "remove" => e.remove(peer, word(head, "id")?, &proof(head)?, tell),
        "retry" => e.retry(peer, &proof(head)?, tell),
        "cancel" => e.cancel(peer),
        "use-all" => e.use_all(peer),
        "state" | "list" => e.state(),
        "report" => e.report(peer),
        other => Err(Bad("bad-request", json!({"detail": format!("unknown request {}", other.chars().take(20).collect::<String>())}))),
    }
}

pub fn one<W: World>(e: &Engine<W>, peer: &Peer, s: UnixStream) {
    let _ = s.set_read_timeout(Some(PATIENCE));
    let _ = s.set_write_timeout(Some(PATIENCE));
    let Ok(mut out) = s.try_clone() else { return };
    let mut input = BufReader::new(s);
    let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let head = match unpack::read_head(&mut input) {
            Ok(h) => h,
            Err(e) => {
                let why = if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) { "timeout" } else { "no request" };
                return Err(Bad("bad-request", json!({"detail": why})));
            }
        };
        let mut to = out.try_clone().ok();
        let mut tell = |p: &str| {
            if let Some(o) = to.as_mut() {
                let _ = writeln!(o, "{}", json!({"progress": p}));
            }
        };
        ask(e, peer, &head, &mut input, &mut tell)
    }))
    .unwrap_or_else(|_| Err(Bad("internal", json!({"detail": "crash"}))));
    let _ = writeln!(out, "{}", line(answer));
}
