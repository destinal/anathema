//! anathema-installer: the experimental graphical installer (tools/m27/gui/README.md).

use anathema_installer::*;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opt = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    if let Some(dir) = opt("--shots") {
        let size = opt("--size").unwrap_or_else(|| "1280x800".into());
        let only = opt("--only");
        std::process::exit(match shots::run(&dir, &size, only.as_deref()) {
            Ok(n) => {
                eprintln!("{n} screenshots in {dir}");
                0
            }
            Err(e) => {
                eprintln!("anathema-installer: {e}");
                1
            }
        });
    }
    let scenario = opt("--sim");
    let debug = opt("--debug-port");
    if let Some(sz) = opt("--headless") {
        std::process::exit(match headless(&sz, scenario.as_deref().unwrap_or(""), debug.as_deref()) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("anathema-installer: {e}");
                1
            }
        });
    }
    eprintln!("usage: anathema-installer --headless WxH [--sim SCENARIO] [--debug-port [IP:]PORT]\n       anathema-installer --shots DIR [--size WxH] [--only NAME]");
    std::process::exit(2);
}

/// The installer with no screen at all: it draws into memory and is watched and driven through the debug port.
/// This is how the automated tests run it on a desktop.
fn headless(size: &str, scenario: &str, debug: Option<&str>) -> Result<(), String> {
    use std::sync::Arc;
    let (w, h) = size.split_once('x').and_then(|(w, h)| Some((w.parse::<usize>().ok()?, h.parse::<usize>().ok()?))).ok_or("size is WIDTHxHEIGHT")?;
    let sim = platform::sim::Sim::new(platform::sim::Scenario::parse(scenario)?);
    let wake = runner::Wake::new();
    let w2 = wake.clone();
    let backend = backend::Backend::new(Arc::new(sim), Arc::new(move || w2.notify()));
    let mut run = runner::Runner::new(backend.clone(), w, h);
    if let Some(d) = debug {
        let (ip, port) = debug::parse_param(d).ok_or("the debug port is PORT or IP:PORT")?;
        run.debug = Some(debug::DebugShared::start(backend.clone(), wake.clone(), ip, port));
        run.app.debug_note = Some(format!("Debug port on, {d}"));
    }
    backend.send(backend::Cmd::NetAuto);
    loop {
        let out = run.frame(vec![], egui::Modifiers::default());
        wake.wait(out.repaint_after.min(std::time::Duration::from_secs(1)));
    }
}
