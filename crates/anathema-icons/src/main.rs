//! anathema-icons: see the library. `run` is the launchd job, `hand-over DIR` is for the installer, `receive` is what `run`
//! starts as an account, `check FILE` reads an index.
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    let r = match a[..] {
        ["check", file] => std::fs::read(file).map_err(Into::into).and_then(|b| Ok(println!("{} entries", anathema_icons::index::read(&b)?.len()))),
        #[cfg(target_os = "macos")]
        ["run"] => anathema_icons::job::run(),
        #[cfg(target_os = "macos")]
        ["hand-over", to] => anathema_icons::job::hand_over(std::path::Path::new(to)),
        #[cfg(target_os = "macos")]
        ["receive", before] => anathema_icons::job::receive(before),
        _ => Err("usage: anathema-icons run | hand-over DIR | receive SUM | check FILE".into()),
    };
    if let Err(e) = r as Result<(), Box<dyn std::error::Error>> {
        eprintln!("anathema-icons: {e}");
        std::process::exit(1);
    }
}
