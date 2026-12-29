//! launchd's SIGTERM during the trial. A process of its own: the signal belongs to all of it.
#![cfg(unix)]
use anathema_update::{down, trial};
use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn the_signal_ends_the_wait_and_not_the_helper() {
    let me = std::process::id().to_string();
    down::listen();
    down::nap(Duration::from_millis(50));
    assert!(!down::came(), "nobody has said anything yet");
    // what the trial starts meanwhile still ends at the signal
    let mut child = Command::new("sleep").arg("60").spawn().unwrap();
    assert!(Command::new("kill").args(["-TERM", &child.id().to_string()]).status().unwrap().success());
    assert!(!child.wait().unwrap().success());

    // a list of processes is longer than what a pipe holds
    let long = trial::output_unless(Command::new("seq").arg("100000"), Duration::from_secs(60), &down::came).unwrap();
    assert!(long.len() > 500_000 && long.ends_with("\n100000\n"));

    let begun = Instant::now();
    let kill = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        assert!(Command::new("kill").args(["-TERM", &me]).status().unwrap().success());
    });
    down::nap(Duration::from_secs(60));
    assert!(down::came() && begun.elapsed() < Duration::from_secs(20));
    kill.join().unwrap();
    // WindowServer is going too: no waiting for its answer
    assert_eq!(trial::output_unless(Command::new("sleep").arg("60"), Duration::from_secs(60), &down::came), None);
    assert!(begun.elapsed() < Duration::from_secs(40));
    assert!(down::stop_listening());
}
