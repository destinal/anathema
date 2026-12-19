//! The JSON-lines events every front end reads (apps/shared/CONTRACT.md): one object per line, `event` names it.
//! Unknown events and fields must be ignored by readers.

use serde_json::{json, Value};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A new stage; `progress` events belong to the latest one.
    Step { id: &'static str, title: String },
    Progress { done: u64, total: u64, unit: &'static str },
    Log(String),
    Warn(String),
    /// A drive that could take the image. `ok` is false for the ones that are listed but may not be written.
    Disk { disk: Value },
    /// The image is on disk and verified: where, its digest.
    Fetched { path: String, sha256: String, version: String },
    Next(Vec<String>),
    Error { code: String, text: String, hint: String },
    Done,
}

impl Event {
    pub fn to_json(&self) -> Value {
        match self {
            Event::Step { id, title } => json!({"event": "step", "id": id, "title": title}),
            Event::Progress { done, total, unit } => json!({"event": "progress", "done": done, "total": total, "unit": unit}),
            Event::Log(t) => json!({"event": "log", "level": "info", "text": t}),
            Event::Warn(t) => json!({"event": "warn", "text": t}),
            Event::Disk { disk } => {
                let mut v = disk.clone();
                v["event"] = "disk".into();
                v
            }
            Event::Fetched { path, sha256, version } => json!({"event": "fetched", "path": path, "sha256": sha256, "version": version}),
            Event::Next(steps) => json!({"event": "next", "steps": steps}),
            Event::Error { code, text, hint } => json!({"event": "error", "code": code, "text": text, "hint": hint}),
            Event::Done => json!({"event": "done"}),
        }
    }

    pub fn from_json(v: &Value) -> Option<Event> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        Some(match v.get("event")?.as_str()? {
            "step" => Event::Step { id: leak(&s("id")), title: s("title") },
            "progress" => Event::Progress {
                done: v.get("done").and_then(Value::as_u64).unwrap_or(0),
                total: v.get("total").and_then(Value::as_u64).unwrap_or(0),
                unit: leak(&s("unit")),
            },
            "log" => Event::Log(s("text")),
            "warn" => Event::Warn(s("text")),
            "disk" => Event::Disk { disk: v.clone() },
            "fetched" => Event::Fetched { path: s("path"), sha256: s("sha256"), version: s("version") },
            "next" => Event::Next(v.get("steps").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()),
            "error" => Event::Error { code: s("code"), text: s("text"), hint: s("hint") },
            "done" => Event::Done,
            _ => return None,
        })
    }
}

/// The ids and units are a closed set; reading one from a child process gives it the static lifetime.
fn leak(s: &str) -> &'static str {
    const KNOWN: &[&str] = &["sums", "download", "verify-image", "disks", "unmount", "write", "readback", "bytes", ""];
    KNOWN.iter().find(|k| **k == s).copied().unwrap_or("other")
}

/// Why something stopped, in words for the person.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub code: String,
    pub text: String,
    pub hint: String,
}

impl Failure {
    pub fn new(code: &str, text: impl Into<String>, hint: impl Into<String>) -> Failure {
        Failure { code: code.into(), text: text.into(), hint: hint.into() }
    }
    pub fn event(&self) -> Event {
        Event::Error { code: self.code.clone(), text: self.text.clone(), hint: self.hint.clone() }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.text)
    }
}

/// Where events go. The CLI prints them, the TUI queues them for its screen, tests collect them.
pub trait Sink: Send {
    fn emit(&mut self, e: Event);

    fn step(&mut self, id: &'static str, title: impl Into<String>)
    where
        Self: Sized,
    {
        self.emit(Event::Step { id, title: title.into() });
    }
    fn log(&mut self, t: impl Into<String>)
    where
        Self: Sized,
    {
        self.emit(Event::Log(t.into()));
    }
}

/// Prints each event as one JSON line on stdout. A reader that went away must not abort a half written drive.
pub struct JsonLines;

impl Sink for JsonLines {
    fn emit(&mut self, e: Event) {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{}", e.to_json());
        let _ = out.flush();
    }
}

/// Keeps every event, for tests.
#[derive(Default)]
pub struct Collect(pub std::sync::Arc<Mutex<Vec<Event>>>);

impl Sink for Collect {
    fn emit(&mut self, e: Event) {
        self.0.lock().unwrap().push(e);
    }
}

impl<F: FnMut(Event) + Send> Sink for F {
    fn emit(&mut self, e: Event) {
        self(e)
    }
}
