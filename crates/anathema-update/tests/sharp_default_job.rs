//! An installed system that got the new helper with an app update has the 2x size's job after the helper's next start.
#![cfg(unix)]

use std::fs;
use std::process::Command;

#[test]
fn the_helper_brings_the_job_for_the_2x_size() {
    let t = tempfile::tempdir().unwrap();
    // the exit status is the queue's: off a Mac there is no boot partition to look at
    Command::new(env!("CARGO_BIN_EXE_anathema-update-helper")).arg("--root").arg(t.path()).output().unwrap();
    let plist = fs::read_to_string(t.path().join("System/Library/LaunchAgents/net.summyt.anathema.sharp-default.plist")).unwrap();
    assert!(plist.contains("<string>/Library/Anathema/anathema-sharp-default</string>"));
    assert_eq!(fs::read(t.path().join("Library/Anathema/anathema-sharp-default")).unwrap(), anathema_rootapply::SHARP_DEFAULT);
}
