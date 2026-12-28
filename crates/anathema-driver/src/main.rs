//! anathema-driver: the Terminal tool, and (`serve`, started by launchd) the service behind it.

#[cfg(unix)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        // the updater runs this on a new copy before trusting it
        Some("--self-check") => 0,
        Some("unpack") if args.len() == 1 => {
            let r = anathema_driver::unpack::child(&mut std::io::stdin().lock(), &mut std::io::stdout().lock());
            i32::from(r.is_err())
        }
        #[cfg(target_os = "macos")]
        Some("serve") if args.len() == 1 => anathema_driver::mac::service(),
        // Migration Assistant's second half: from init_featureflags, before any daemon
        #[cfg(target_os = "macos")]
        Some("migrate") if args.len() == 1 => match anathema_migrate::run(anathema_migrate::Options::new("/")) {
            Ok(_) => 0,
            Err(e) => {
                println!("anathema: transfer: {e}");
                1
            }
        },
        #[cfg(target_os = "macos")]
        Some("migrated") if args.len() == 1 => anathema_driver::mac::migrated(),
        // a look at the screen for the service, in a process that may hang with WindowServer
        #[cfg(target_os = "macos")]
        Some("--windows") if args.len() == 2 => {
            println!("{}", args[1].parse().ok().and_then(anathema_update::mac::picture).unwrap_or("unknown"));
            0
        }
        #[cfg(target_os = "macos")]
        Some("notice") if args.len() == 1 => anathema_driver::mac::notice(),
        // the companion app runs this as the person who uses it
        Some("firmware") => anathema_driver::later::run(&args[1..]),
        _ => anathema_driver::cli::run(args),
    };
    std::process::exit(code);
}

#[cfg(not(unix))]
fn main() {
    eprintln!("anathema-driver runs on an installed Anathema.");
    std::process::exit(2);
}
