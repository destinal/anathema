//! The debug port: a way to watch and drive an installation from another machine on the same network.
//!
//! It exists only when the boot parameter asks for it (`anathema.debug=PORT` or `anathema.debug=IP:PORT`):
//! nothing in the UI can switch it on. It is plain TCP without a password, so it answers only to addresses of
//! the local network, and it is built never to hand out a secret: password fields are painted over in its
//! screenshots, what is typed through it is not echoed, and the logs it serves are scrubbed of every password
//! and Wi-Fi key the installer was given (backend::Shared::scrub).
//!
//! The protocol is one JSON object per line each way (docs: tools/m27/gui/README.md). Requests carry "cmd" and
//! an "id" that the answer repeats; lines with "push" arrive on their own after "subscribe".

use crate::app::App;
use crate::backend::Backend;
use crate::model::*;
use crate::render::{encode_png, Canvas};
use crate::runner::Wake;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const PROTOCOL: u32 = 1;

pub struct DebugShared {
    /// batches of input waiting for the UI: one batch per frame
    input: Mutex<Vec<Vec<Value>>>,
    /// the UI's own state after its last frame
    ui: Mutex<Value>,
    shot_wanted: Mutex<bool>,
    shot: Mutex<Option<(u64, Vec<u8>, usize, usize)>>,
    shot_cv: Condvar,
    shot_seq: AtomicUsize,
    clients: AtomicUsize,
    wake: Arc<Wake>,
    backend: Backend,
    pub bound: Mutex<String>,
}

/// "7000" or "192.168.1.5:7000", as given on the kernel command line.
pub fn parse_param(v: &str) -> Option<(Option<IpAddr>, u16)> {
    match v.rsplit_once(':') {
        Some((ip, port)) => Some((Some(ip.trim_matches(['[', ']']).parse().ok()?), port.parse().ok()?)),
        None => Some((None, v.parse().ok()?)),
    }
}

/// The debug port answers only to the local network: private, link-local and loopback addresses.
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local(),
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return is_local(IpAddr::V4(v4));
            }
            let s = a.segments();
            a.is_loopback() || (s[0] & 0xffc0) == 0xfe80 || (s[0] & 0xfe00) == 0xfc00
        }
    }
}

impl DebugShared {
    pub fn start(backend: Backend, wake: Arc<Wake>, ip: Option<IpAddr>, port: u16) -> Arc<DebugShared> {
        let d = Arc::new(DebugShared {
            input: Mutex::new(vec![]),
            ui: Mutex::new(Value::Null),
            shot_wanted: Mutex::new(false),
            shot: Mutex::new(None),
            shot_cv: Condvar::new(),
            shot_seq: AtomicUsize::new(0),
            clients: AtomicUsize::new(0),
            wake,
            backend,
            bound: Mutex::new(String::new()),
        });
        let d2 = d.clone();
        std::thread::Builder::new().name("debug-port".into()).spawn(move || d2.listen(ip, port)).expect("thread");
        d
    }

    fn listen(self: Arc<Self>, ip: Option<IpAddr>, port: u16) {
        let addr = SocketAddr::new(ip.unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)), port);
        // a given address may not exist yet (the network comes up after the installer): keep trying
        let listener = loop {
            match TcpListener::bind(addr) {
                Ok(l) => break l,
                Err(e) => {
                    *self.bound.lock().unwrap() = format!("waiting for {addr}: {e}");
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        };
        *self.bound.lock().unwrap() = addr.to_string();
        self.backend.log("warn", format!("the debug port is open on {addr} (asked for by the boot parameter anathema.debug)"));
        self.wake.notify();
        for conn in listener.incoming().flatten() {
            let peer = conn.peer_addr().ok();
            if !peer.is_some_and(|p| is_local(p.ip())) {
                self.backend.log("warn", "debug port: refused a connection from outside the local network");
                continue;
            }
            self.backend.log("info", format!("debug port: {} connected", peer.map(|p| p.ip().to_string()).unwrap_or_default()));
            let d = self.clone();
            let _ = std::thread::Builder::new().name("debug-client".into()).spawn(move || {
                d.clients.fetch_add(1, Ordering::SeqCst);
                d.wake.notify();
                let _ = d.serve(conn);
                d.clients.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }

    // ---- the UI side ------------------------------------------------------------------------------------------

    /// Input sent through the port, as egui events for one frame.
    pub fn take_input(&self, ppp: f32) -> Vec<egui::Event> {
        let batch = {
            let mut q = self.input.lock().unwrap();
            if q.is_empty() {
                return vec![];
            }
            let b = q.remove(0);
            if !q.is_empty() {
                self.wake.notify();
            }
            b
        };
        batch.iter().flat_map(|e| to_events(e, ppp)).collect()
    }

    pub fn after_frame(&self, app: &App, canvas: &Canvas, ppp: f32) {
        if self.clients.load(Ordering::Relaxed) == 0 {
            return;
        }
        let focused = app.last_widgets.iter().find(|w| w.focused).map(|w| w.label.clone());
        *self.ui.lock().unwrap() = json!({
            "screen": app.screen,
            "dialog": format!("{:?}", app.dialog).split(['(', ' ']).next().unwrap_or("None"),
            "focused": focused,
            "keyboard": app.layout_id,
            "width": canvas.width,
            "height": canvas.height,
            "pixels_per_point": ppp,
            "widgets": app.last_widgets,
        });
        let mut want = self.shot_wanted.lock().unwrap();
        if *want {
            *want = false;
            // what is in a password field stays in the PC
            let masks: Vec<(usize, usize, usize, usize)> = app.last_widgets.iter().filter(|w| w.kind == "password").map(|w| (w.x.max(0.0) as usize, w.y.max(0.0) as usize, w.w.ceil() as usize, w.h.ceil() as usize)).collect();
            let png = encode_png(canvas.width, canvas.height, &canvas.pixels, &masks);
            let seq = self.shot_seq.fetch_add(1, Ordering::SeqCst) as u64 + 1;
            *self.shot.lock().unwrap() = Some((seq, png, canvas.width, canvas.height));
            self.shot_cv.notify_all();
        }
    }

    // ---- one client -------------------------------------------------------------------------------------------

    fn serve(&self, conn: TcpStream) -> std::io::Result<()> {
        conn.set_nodelay(true)?;
        let out = Arc::new(Mutex::new(conn.try_clone()?));
        let send = |o: &Arc<Mutex<TcpStream>>, v: Value| -> std::io::Result<()> {
            let mut s = o.lock().unwrap();
            s.write_all(v.to_string().as_bytes())?;
            s.write_all(b"\n")
        };
        let subscribed: Arc<Mutex<Option<Sub>>> = Arc::new(Mutex::new(None));
        // pushes: a thread per client that follows the state while a subscription is on
        let (o2, s2, b2) = (out.clone(), subscribed.clone(), self.backend.clone());
        let pusher = std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(250));
            let Some(mut sub) = s2.lock().unwrap().clone() else { continue };
            if sub.closed {
                break;
            }
            let mut lines = vec![];
            b2.state(|s| {
                if sub.events {
                    let from = sub.next_event;
                    for (n, e) in s.events.iter().filter(|(n, _)| *n >= from) {
                        lines.push(json!({"push": "event", "seq": n, "event": serde_json::from_str::<Value>(e).unwrap_or_else(|_| json!({"text": e}))}));
                        sub.next_event = n + 1;
                    }
                }
                if sub.logs {
                    let from = sub.next_log;
                    for l in s.log.lines.iter().filter(|l| l.seq >= from) {
                        lines.push(json!({"push": "log", "line": l}));
                        sub.next_log = l.seq + 1;
                    }
                }
                if sub.state {
                    let st = install_summary(&s.install);
                    if st != sub.last_state {
                        lines.push(json!({"push": "state", "install": st}));
                        sub.last_state = st;
                    }
                }
            });
            for l in lines {
                if send(&o2, l).is_err() {
                    return;
                }
            }
            let mut cur = s2.lock().unwrap();
            if let Some(c) = cur.as_mut() {
                c.next_event = sub.next_event;
                c.next_log = sub.next_log;
                c.last_state = sub.last_state;
            }
        });
        let reader = BufReader::new(conn);
        for line in reader.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let req: Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(e) => {
                    send(&out, json!({"ok": false, "error": format!("not JSON: {e}")}))?;
                    continue;
                }
            };
            let id = req.get("id").cloned().unwrap_or(Value::Null);
            let mut reply = match self.handle(&req, &subscribed) {
                Ok(v) => v,
                Err(e) => json!({"ok": false, "error": e}),
            };
            if reply.get("ok").is_none() {
                reply["ok"] = json!(true);
            }
            reply["id"] = id;
            send(&out, reply)?;
        }
        if let Some(s) = subscribed.lock().unwrap().as_mut() {
            s.closed = true;
        } else {
            *subscribed.lock().unwrap() = Some(Sub { closed: true, ..Sub::default() });
        }
        let _ = pusher.join();
        Ok(())
    }

    /// One request, answered as a client would see it (the tests ask without a socket).
    pub fn request(&self, req: Value) -> Value {
        match self.handle(&req, &Arc::new(Mutex::new(None))) {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "error": e}),
        }
    }

    /// The port's state without a listener, for tests.
    pub fn detached(backend: Backend, wake: Arc<Wake>) -> Arc<DebugShared> {
        Arc::new(DebugShared {
            input: Mutex::new(vec![]),
            ui: Mutex::new(Value::Null),
            shot_wanted: Mutex::new(false),
            shot: Mutex::new(None),
            shot_cv: Condvar::new(),
            shot_seq: AtomicUsize::new(0),
            clients: AtomicUsize::new(1),
            wake,
            backend,
            bound: Mutex::new(String::new()),
        })
    }

    fn handle(&self, req: &Value, sub: &Arc<Mutex<Option<Sub>>>) -> Result<Value, String> {
        let cmd = req.get("cmd").and_then(Value::as_str).ok_or("no \"cmd\"")?;
        let since = req.get("since").and_then(Value::as_u64).unwrap_or(0);
        Ok(match cmd {
            "hello" => json!({"protocol": PROTOCOL, "program": "anathema-installer", "version": env!("CARGO_PKG_VERSION"), "platform": self.backend.sh.platform.name(), "uptime": self.backend.now()}),
            "state" => {
                self.settle();
                let ui = self.ui.lock().unwrap().clone();
                self.backend.state(|s| {
                    json!({
                        "ui": ui,
                        "network": s.net,
                        "hardware": s.hw,
                        "licence": match &s.licence {
                            Licence::Idle => json!({"status": "idle"}),
                            Licence::Loading => json!({"status": "loading"}),
                            Licence::Ready { sha256, text } => json!({"status": "ready", "sha256": sha256, "characters": text.chars().count()}),
                            Licence::Failed(e) => json!({"status": "failed", "error": e}),
                        },
                        "disks": s.disks,
                        "install": s.install,
                        "translator": s.translator,
                        "next_event": s.next_event,
                        "next_log": s.log.next,
                    })
                })
            }
            "ui" => {
                self.settle();
                self.ui.lock().unwrap().clone()
            }
            "events" => self.backend.state(|s| {
                let v: Vec<Value> = s.events.iter().filter(|(n, _)| *n >= since).map(|(n, e)| json!({"seq": n, "event": serde_json::from_str::<Value>(e).unwrap_or_else(|_| json!({"text": e}))})).collect();
                json!({"events": v, "next": s.next_event})
            }),
            "logs" => match req.get("source").and_then(Value::as_str) {
                Some("kernel") => {
                    let (lines, next) = self.backend.sh.platform.kernel_log(since);
                    json!({"lines": lines, "next": next})
                }
                src => self.backend.state(|s| {
                    let want = |l: &LogLine| match src {
                        Some("installer") => l.source == Source::Installer,
                        Some("core") => l.source == Source::Core,
                        _ => true,
                    };
                    let v: Vec<&LogLine> = s.log.lines.iter().filter(|l| l.seq >= since && want(l)).collect();
                    json!({"lines": v, "next": s.log.next})
                }),
            },
            "sys" => self.backend.sh.platform.report(),
            "subscribe" => {
                let flag = |k: &str| req.get(k).and_then(Value::as_bool).unwrap_or(false);
                let (ne, nl) = self.backend.state(|s| (s.next_event, s.log.next));
                let from_start = flag("from_start");
                *sub.lock().unwrap() = Some(Sub { events: flag("events"), logs: flag("logs"), state: flag("state"), next_event: if from_start { 0 } else { ne }, next_log: if from_start { 0 } else { nl }, last_state: Value::Null, closed: false });
                json!({})
            }
            "screenshot" => {
                let before = self.shot_seq.load(Ordering::SeqCst) as u64;
                *self.shot_wanted.lock().unwrap() = true;
                self.wake.notify();
                let mut g = self.shot.lock().unwrap();
                let deadline = std::time::Instant::now() + Duration::from_secs(8);
                while !g.as_ref().is_some_and(|s| s.0 > before) {
                    let left = deadline.checked_duration_since(std::time::Instant::now()).ok_or("the UI did not draw a frame in time")?;
                    g = self.shot_cv.wait_timeout(g, left).unwrap().0;
                    self.wake.notify();
                }
                let (_, png, w, h) = g.take().unwrap();
                json!({"width": w, "height": h, "format": "png", "png_base64": base64(&png)})
            }
            "input" => {
                let events = req.get("events").and_then(Value::as_array).ok_or("no \"events\" array")?;
                // a click is a press in one frame and the release in the next, as a hand does it
                let mut frames: Vec<Vec<Value>> = vec![];
                for e in events {
                    match e.get("type").and_then(Value::as_str) {
                        Some("click") => {
                            frames.push(vec![json!({"type": "move", "x": e["x"], "y": e["y"]})]);
                            frames.push(vec![json!({"type": "button", "x": e["x"], "y": e["y"], "pressed": true})]);
                            frames.push(vec![json!({"type": "button", "x": e["x"], "y": e["y"], "pressed": false})]);
                        }
                        Some("key") => {
                            let mut down = e.clone();
                            down["pressed"] = json!(true);
                            let mut up = e.clone();
                            up["pressed"] = json!(false);
                            frames.push(vec![down]);
                            frames.push(vec![up]);
                        }
                        Some("text" | "move" | "scroll" | "button") => frames.push(vec![e.clone()]),
                        other => return Err(format!("unknown input type {other:?}")),
                    }
                }
                let n = frames.len();
                self.input.lock().unwrap().extend(frames);
                self.wake.notify();
                // what was typed is not repeated back: it may be a password
                json!({"queued_frames": n})
            }
            other => return Err(format!("unknown command {other}")),
        })
    }

    /// Waits until queued input has been played, so an answer describes the screen after it.
    fn settle(&self) {
        for _ in 0..200 {
            if self.input.lock().unwrap().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // and one more frame for its effect to show
        let before = self.shot_seq.load(Ordering::SeqCst);
        let _ = before;
        self.wake.notify();
        std::thread::sleep(Duration::from_millis(60));
    }
}

#[derive(Clone, Default)]
struct Sub {
    events: bool,
    logs: bool,
    state: bool,
    next_event: u64,
    next_log: u64,
    last_state: Value,
    closed: bool,
}

fn install_summary(i: &Install) -> Value {
    json!({
        "phase": i.phase,
        "fraction": (i.fraction * 1000.0).round() / 1000.0,
        "eta_seconds": i.eta.map(|e| e.round()),
        "eta_rough": i.eta_rough,
        "elapsed_seconds": i.elapsed.round(),
        "waiting_for_account": i.waiting_for_account,
        "stage": i.active().map(|s| json!({"id": s.id, "title": s.title, "done": s.done, "total": s.total, "unit": s.unit, "rate": s.rate.map(|r| r.round())})),
        "failure": i.failure,
    })
}

fn to_events(e: &Value, ppp: f32) -> Vec<egui::Event> {
    let pos = || egui::pos2(e["x"].as_f64().unwrap_or(0.0) as f32 / ppp, e["y"].as_f64().unwrap_or(0.0) as f32 / ppp);
    let flag = |k: &str| e.get(k).and_then(Value::as_bool).unwrap_or(false);
    let modifiers = egui::Modifiers { shift: flag("shift"), ctrl: flag("ctrl"), alt: flag("alt"), command: flag("ctrl"), ..Default::default() };
    match e["type"].as_str() {
        Some("move") => vec![egui::Event::PointerMoved(pos())],
        Some("button") => vec![egui::Event::PointerMoved(pos()), egui::Event::PointerButton { pos: pos(), button: egui::PointerButton::Primary, pressed: flag("pressed"), modifiers }],
        Some("scroll") => vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -(e["dy"].as_f64().unwrap_or(0.0) as f32) / ppp), phase: egui::TouchPhase::Move, modifiers }],
        Some("text") => vec![egui::Event::Text(e["text"].as_str().unwrap_or_default().to_string())],
        Some("key") => match e["key"].as_str().and_then(egui::Key::from_name) {
            Some(key) => vec![egui::Event::Key { key, physical_key: None, pressed: flag("pressed"), repeat: flag("repeat"), modifiers }],
            None => vec![],
        },
        _ => vec![],
    }
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boot_parameter() {
        assert_eq!(parse_param("7000"), Some((None, 7000)));
        assert_eq!(parse_param("192.168.1.5:7000"), Some((Some("192.168.1.5".parse().unwrap()), 7000)));
        assert_eq!(parse_param("[fe80::1]:7000"), Some((Some("fe80::1".parse().unwrap()), 7000)));
        assert_eq!(parse_param("on"), None);
        assert_eq!(parse_param("1.2.3.4:x"), None);
    }

    #[test]
    fn only_the_local_network_is_answered() {
        for ok in ["127.0.0.1", "10.1.2.3", "192.168.0.7", "172.20.0.1", "169.254.3.4", "::1", "fe80::1234", "fd00::1", "::ffff:192.168.1.1"] {
            assert!(is_local(ok.parse().unwrap()), "{ok}");
        }
        for no in ["8.8.8.8", "17.253.144.10", "172.32.0.1", "2001:4860::1", "::ffff:8.8.8.8"] {
            assert!(!is_local(no.parse().unwrap()), "{no}");
        }
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
