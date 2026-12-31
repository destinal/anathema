//! The Terminal tool. It talks to the service like the app does; only the password is typed here.

use crate::files::{self, Files};
use crate::words;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

pub const SOCKET: &str = "/var/run/net.summyt.anathema.driver.sock";

const HELP: &str = "anathema-driver adds a driver (.kext, .zip or .dmg) to this PC.

  anathema-driver try FILE       try a driver: it is used for one restart only
  anathema-driver keep NAME      keep the driver you are trying
  anathema-driver remove NAME    remove a driver you added
  anathema-driver list           show the drivers you added
  anathema-driver check FILE     only look whether a driver fits
  anathema-driver cancel         take back a driver that waits for the restart
  anathema-driver use-all        use the drivers again that a bad start left out
  anathema-driver retry          give a driver of Anathema that was turned off one more start
  anathema-driver report [FILE]  text for a bug report

FILE: type the command and a space, then drag the file from the Finder into this window.";

/// The path somebody meant: dragged in, quoted once more, with escaped spaces or a slash at the end.
pub fn path_of(arg: &str) -> PathBuf {
    let a = arg.trim();
    if Path::new(a).exists() {
        return PathBuf::from(a.strip_suffix('/').filter(|s| !s.is_empty()).unwrap_or(a));
    }
    let a = ['\'', '"'].iter().find_map(|q| a.strip_prefix(*q)?.strip_suffix(*q)).unwrap_or(a);
    let mut out = String::new();
    let mut c = a.chars();
    while let Some(x) = c.next() {
        out.push(if x == '\\' { c.next().unwrap_or('\\') } else { x });
    }
    PathBuf::from(out.strip_suffix('/').unwrap_or(&out))
}

fn talk(socket: &Path, head: &Value, sent: Option<(&str, &Files)>, show: bool) -> Result<Value, String> {
    // right after a start launchd may not have come to the service yet
    // /Library: installations up to 0.1.3, until the update helper has moved the job
    let there = ["/System/Library", "/Library"].iter().any(|d| Path::new(d).join("LaunchDaemons/net.summyt.anathema.driver.plist").exists());
    let mut tries = if there { 60 } else { 0 };
    let s = loop {
        match UnixStream::connect(socket) {
            Ok(s) => break s,
            Err(_) if tries > 0 => {
                tries -= 1;
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            Err(_) if there => return Err("The driver service of Anathema doesn't answer. Restart the PC and try again.".into()),
            Err(_) => return Err("This installation can't add drivers yet. Update Anathema to 0.1.3 or newer first.".into()),
        }
    };
    let mut out = s.try_clone().map_err(|e| e.to_string())?;
    match sent {
        Some((name, f)) => {
            let list: Vec<Value> = f.iter().map(|(p, d)| json!({"path": p, "size": d.len()})).collect();
            let mut h = head.clone();
            h["name"] = name.into();
            h["files"] = list.into();
            // an answer can come before the last byte is out
            let _ = writeln!(out, "{h}").and_then(|_| f.iter().try_for_each(|(_, d)| out.write_all(d)));
        }
        None => writeln!(out, "{head}").map_err(|e| e.to_string())?,
    }
    for l in BufReader::new(s).lines() {
        let Ok(l) = l else { break };
        let v: Value = serde_json::from_str(&l).map_err(|e| e.to_string())?;
        if v.get("ok").is_some() {
            return Ok(v);
        }
        if show {
            let what = match v["progress"].as_str() {
                Some("checking") => "Looking at the driver...",
                Some("building") => "Preparing...",
                Some("writing") => "Writing. Don't switch the PC off.",
                _ => continue,
            };
            eprintln!("{what}");
        }
    }
    Ok(json!({"v": 1, "ok": false, "code": "internal"}))
}

fn user() -> String {
    // SAFETY: plain libc calls; the name is copied at once
    unsafe {
        let uid = libc::getuid();
        // with sudo it is still the person at the keyboard whose password is asked for
        if uid == 0 {
            if let Some(u) = std::env::var("SUDO_USER").ok().filter(|u| u != "root") {
                return u;
            }
        }
        let p = libc::getpwuid(uid);
        if p.is_null() { String::new() } else { std::ffi::CStr::from_ptr((*p).pw_name).to_string_lossy().into_owned() }
    }
}

/// Of the entries one name fits, the one the service takes: a driver can be in the list as kept and once more as a trial that failed.
fn meant<'a>(what: &str, hits: Vec<&'a Value>) -> Option<&'a Value> {
    let first: &[&str] = if what == "keep" { &["on-trial", "set-aside"] } else { &["on-trial", "kept"] };
    first.iter().find_map(|s| hits.iter().find(|d| d["state"] == *s)).or(hits.first()).copied()
}

/// Whether it is worth asking for a password: the service decides for itself.
fn administrator() -> bool {
    let mut groups = [0; 256];
    // SAFETY: room for as many groups as the call may write; root may always ask
    let n = unsafe { if libc::getuid() == 0 { return true } else { libc::getgroups(256, groups.as_mut_ptr()) } };
    groups[..n.clamp(0, 256) as usize].contains(&80)
}

/// Reads a line from the terminal itself without showing it. None: there is no terminal, or nothing was typed.
fn hidden(prompt: &str) -> Option<String> {
    use std::os::fd::AsRawFd;
    let mut tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").ok()?;
    let fd = tty.as_raw_fd();
    write!(tty, "{prompt}").ok()?;
    // SAFETY: a terminal's descriptor and a zeroed struct it fills
    let old = unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut t) != 0 {
            return None;
        }
        let old = t;
        t.c_lflag &= !libc::ECHO;
        libc::tcsetattr(fd, libc::TCSAFLUSH, &t);
        old
    };
    let mut line = String::new();
    let r = BufReader::new(&tty).read_line(&mut line);
    // SAFETY: as above
    unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &old) };
    let _ = writeln!(tty);
    r.ok()?;
    let line = line.trim_end_matches(['\n', '\r']).to_string();
    (!line.is_empty()).then_some(line)
}

fn yes(question: &str) -> bool {
    eprint!("{question} [y/N] ");
    let mut l = String::new();
    std::io::stdin().is_terminal() && std::io::stdin().read_line(&mut l).is_ok() && matches!(l.trim().to_lowercase().as_str(), "y" | "yes" | "add")
}

fn code_of(v: &Value) -> i32 {
    match (v["ok"].as_bool(), v["code"].as_str()) {
        (Some(true), _) => if v["refused"].is_object() { 1 } else { 0 },
        (_, Some("cancelled")) => 3,
        (_, Some("password" | "not-admin")) => 4,
        _ => 1,
    }
}

fn show_check(v: &Value) {
    if let Some(d) = v["drivers"].as_array().and_then(|d| d.first()) {
        println!("Driver:   {} {}", d["name"].as_str().unwrap_or("?"), d["version"].as_str().unwrap_or(""));
        println!("Made by:  {}", v["maker"]["signer"].as_str().or(v["maker"]["copyright"].as_str()).map(|s| format!("it says \"{s}\" (nobody checked that)")).unwrap_or("it doesn't say".into()));
    }
    for r in v["replaces"].as_array().into_iter().flatten() {
        println!("Replaces: Anathema's own {} {}", r["name"].as_str().unwrap_or("?"), r["version"].as_str().unwrap_or(""));
    }
    for o in v["same_name"].as_array().into_iter().flatten() {
        println!("{}", words::same_name(o));
    }
    if v["refused"].is_object() {
        println!("\nThis driver can't be added. {}", words::refused(&v["refused"]));
        return;
    }
    match v["fits_this_pc"].as_str() {
        Some("yes") => {
            println!("This PC:  has a device for it ({})", v["device"].as_str().unwrap_or("?"));
            for r in v["instead_of"].as_array().into_iter().flatten() {
                println!("          {} is for it too. The new driver goes first; if it doesn't take the device, {0} does.", r["name"].as_str().unwrap_or("?"));
            }
        }
        Some("no") => println!("This PC:  no device for this driver was found"),
        _ => {}
    }
    println!("It fits macOS 27.3. Nobody checked whether it is safe or whether it works.");
}

pub fn run(args: Vec<String>) -> i32 {
    let mut args = args;
    let mut take = |f: &str| args.iter().position(|a| a == f).map(|i| args.remove(i)).is_some();
    let as_json = take("--json");
    let socket = Path::new(SOCKET);
    let mut hash = None;
    if let Some(i) = args.iter().position(|a| a == "--sha256") {
        args.remove(i);
        hash = (i < args.len()).then(|| args.remove(i));
    }
    let end = |r: Result<Value, String>| -> Result<Value, i32> {
        match r {
            Ok(v) if v["ok"] == true => Ok(v),
            Ok(v) if as_json => { println!("{v}"); Err(code_of(&v)) }
            Ok(v) => { eprintln!("{}", words::fault(&v)); Err(code_of(&v)) }
            Err(e) if as_json => { println!("{}", json!({"v": 1, "ok": false, "code": "internal", "detail": e})); Err(1) }
            Err(e) => { eprintln!("{e}"); Err(1) }
        }
    };
    let locked = |mut head: Value| -> Result<Value, i32> {
        let user = user();
        if !administrator() {
            return end(Ok(json!({"v": 1, "ok": false, "code": "not-admin"})));
        }
        for left in (0..3).rev() {
            let Some(p) = hidden(&format!("Password of {user}: ")) else { break };
            head["user"] = user.clone().into();
            head["password"] = p.into();
            let r = talk(socket, &head, None, !as_json);
            if left > 0 && r.as_ref().is_ok_and(|v| v["code"] == "password") {
                eprintln!("That password wasn't accepted. Try again, or press Enter to stop.");
                continue;
            }
            return end(r);
        }
        end(Ok(json!({"v": 1, "ok": false, "code": "cancelled"})))
    };
    let load = |arg: &str| -> Result<(String, Files), i32> {
        let p = path_of(arg);
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let files = if p.is_dir() {
            files::from_folder(&p)
        } else {
            let mut f = Files::default();
            match std::fs::metadata(&p) {
                Err(_) => { eprintln!("There is no file {}.", p.display()); return Err(2) }
                Ok(m) if m.len() > files::MOST_SENT => Err(files::no("too-big", [])),
                Ok(_) => std::fs::read(&p).map_err(files::damaged).and_then(|d| f.add(&name, d)).map(|_| f),
            }
        };
        files.map(|f| (name, f)).map_err(|n| { eprintln!("{}", words::refused(&json!({"code": n.code, "names": n.names}))); 1 })
    };
    let words_of: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = (|| -> Result<i32, i32> {
        match words_of.as_slice() {
            ["check", f] => {
                let (name, files) = load(f)?;
                let v = end(talk(socket, &json!({"v": 1, "do": "check"}), Some((&name, &files)), !as_json))?;
                if as_json { println!("{v}") } else { show_check(&v) }
                Ok(code_of(&v))
            }
            ["try", f] => {
                let (name, files) = load(f)?;
                let v = end(talk(socket, &json!({"v": 1, "do": "check"}), Some((&name, &files)), !as_json))?;
                if v["refused"].is_object() || (as_json && hash.as_deref() != v["sha256"].as_str()) {
                    if as_json { println!("{v}") } else { show_check(&v) }
                    return Ok(1);
                }
                let name = v["drivers"][0]["name"].as_str().unwrap_or("").to_string();
                if !as_json {
                    show_check(&v);
                    println!("\n{}", words::WARNING);
                    for r in v["replaces"].as_array().into_iter().flatten() {
                        println!("While you try it, it takes the place of Anathema's own {}.", r["name"].as_str().unwrap_or("?"));
                    }
                    // no question whose answer can only be refused
                    if !administrator() {
                        println!("{}", words::fault(&json!({"code": "not-admin"})));
                        return Ok(4);
                    }
                    if !yes(&format!("\nTry {name}?")) {
                        println!("{}", words::fault(&json!({"code": "cancelled"})));
                        return Ok(3);
                    }
                }
                let v = locked(json!({"v": 1, "do": "try", "sha256": v["sha256"]}))?;
                if as_json {
                    println!("{v}");
                } else {
                    if let Some(old) = v["replaced_waiting"].as_str() {
                        println!("\n{}", words::replaced_waiting(old, &name));
                    }
                    println!("\n{}", words::after_try(&name));
                }
                Ok(0)
            }
            [what @ ("keep" | "remove"), n] => {
                let st = end(talk(socket, &json!({"v": 1, "do": "state"}), None, false))?;
                let hit = |d: &&Value| [&d["id"], &d["name"]].iter().any(|x| x.as_str().is_some_and(|x| x.eq_ignore_ascii_case(n.strip_suffix(".kext").unwrap_or(n)) || x.eq_ignore_ascii_case(n)));
                let hits: Vec<&Value> = st["state"]["drivers"].as_array().into_iter().flatten().filter(hit).collect();
                // two drivers of one name: the service is asked with the name and says which ids there are
                let two = *what == "remove" && !hits.iter().any(|d| d["id"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(n))) && hits.windows(2).any(|w| w[0]["id"] != w[1]["id"]);
                let d = meant(what, hits).filter(|_| !two).cloned();
                let head = json!({"v": 1, "do": what, "id": d.as_ref().map(|d| d["id"].clone()).unwrap_or((*n).into())});
                let state = d.as_ref().and_then(|d| d["state"].as_str()).unwrap_or("");
                // nothing to ask a password for: the service refuses it, or it only clears a line of the list
                let free = if *what == "keep" { !["on-trial", "set-aside"].contains(&state) } else { !["on-trial", "kept"].contains(&state) };
                let v = if free {
                    match talk(socket, &head, None, !as_json) {
                        // the service wants one after all (its list changed since, or it means another entry): ask
                        Ok(v) if v["code"] == "password" => locked(head)?,
                        r => end(r)?,
                    }
                } else {
                    locked(head)?
                };
                if as_json {
                    println!("{v}");
                } else if *what == "keep" && state == "set-aside" {
                    println!("Kept. This driver is used after the next restart, instead of the one that comes with Anathema.");
                } else if *what == "keep" {
                    println!("Kept. This driver is now used at every start. To take it out again: anathema-driver remove {}", words::quoted(n));
                } else if v["state"]["restart_needed"] == true || state == "on-trial" {
                    println!("Removed. It is gone after the next restart.");
                } else {
                    println!("Removed.");
                }
                Ok(0)
            }
            ["retry"] => {
                let v = locked(json!({"v": 1, "do": "retry"}))?;
                if as_json { println!("{v}") } else { println!("{}", words::AFTER_RETRY) }
                Ok(0)
            }
            ["cancel"] => {
                let v = end(talk(socket, &json!({"v": 1, "do": "cancel"}), None, !as_json))?;
                if as_json { println!("{v}") } else { println!("Cancelled. The next restart is without the driver.") }
                Ok(0)
            }
            ["use-all"] => {
                let v = end(talk(socket, &json!({"v": 1, "do": "use-all"}), None, !as_json))?;
                if as_json { println!("{v}") } else { println!("The next restart uses all drivers again.") }
                Ok(0)
            }
            [] | ["list"] => {
                let v = end(talk(socket, &json!({"v": 1, "do": "state"}), None, false))?;
                if as_json {
                    println!("{v}");
                    return Ok(0);
                }
                let all = v["state"]["drivers"].as_array().cloned().unwrap_or_default();
                if all.is_empty() {
                    println!("You have added no drivers.");
                }
                let out = &v["state"]["left_out"];
                if let Some((_, text, _)) = words::left_out(out).filter(|_| out["back"] != true) {
                    println!("{text}");
                }
                for d in v["state"]["turned_off"].as_array().into_iter().flatten() {
                    println!("{}: turned off because the last starts failed. To try once more: anathema-driver retry", d["name"].as_str().unwrap_or("?"));
                }
                for d in &all {
                    // with two of one name the id is what tells them apart
                    let id = match d["id"].as_str() {
                        Some(id) if all.iter().any(|o| o["id"] != d["id"] && o["name"] == d["name"]) => format!(" ({id})"),
                        _ => String::new(),
                    };
                    println!("{}{id} {}: {}", d["name"].as_str().unwrap_or("?"), d["version"].as_str().unwrap_or(""), words::state(d).to_string() + &words::unused(d));
                }
                if let Some(w) = v["state"]["untold"].as_str() {
                    println!("{}", words::untold(w));
                }
                if let Some(w) = v["state"]["why_not"].as_str() {
                    println!("{}", words::fault(&json!({"code": w})));
                }
                if words_of.is_empty() {
                    println!("\n{HELP}");
                }
                Ok(0)
            }
            ["report", rest @ ..] if rest.len() < 2 => {
                let v = end(talk(socket, &json!({"v": 1, "do": "report"}), None, !as_json))?;
                let text = v["text"].as_str().unwrap_or("");
                match rest.first() {
                    _ if as_json => println!("{v}"),
                    Some(f) => std::fs::write(f, text).map_err(|e| { eprintln!("{f}: {e}"); 1 })?,
                    None => print!("{text}"),
                }
                Ok(0)
            }
            ["help" | "--help" | "-h"] => { println!("{HELP}"); Ok(0) }
            _ => { eprintln!("{HELP}"); Ok(2) }
        }
    })();
    done.unwrap_or_else(|c| c)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kept driver, then a newer build of it whose trial failed: "remove" said the password was wrong without asking for one.
    #[test]
    fn the_entry_that_needs_a_password_is_found_behind_an_old_trial() {
        let (kept, failed, trial) = (json!({"state": "kept"}), json!({"state": "trial-failed"}), json!({"state": "on-trial"}));
        for hits in [vec![&kept, &failed], vec![&failed, &kept]] {
            assert_eq!(meant("remove", hits).unwrap()["state"], "kept");
        }
        assert_eq!(meant("remove", vec![&kept, &trial]).unwrap()["state"], "on-trial");
        assert_eq!(meant("keep", vec![&trial, &failed]).unwrap()["state"], "on-trial");
        assert_eq!(meant("remove", vec![&failed]).unwrap()["state"], "trial-failed");
        assert!(meant("remove", vec![]).is_none());
    }
}
