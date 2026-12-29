//! An installed system that got the new helper with an app update has the brightness job after the helper's next start.
#![cfg(unix)]

use std::fs;
use std::process::Command;

#[test]
fn the_helper_brings_the_brightness_job() {
    let t = tempfile::tempdir().unwrap();
    // the exit status is the queue's: off a Mac there is no boot partition to look at
    Command::new(env!("CARGO_BIN_EXE_anathema-update-helper")).arg("--root").arg(t.path()).output().unwrap();
    let plist = fs::read_to_string(t.path().join("System/Library/LaunchDaemons/net.summyt.anathema.brightness.plist")).unwrap();
    assert!(plist.contains("<string>/Library/Anathema/anathema-brightness</string>"));
    assert_eq!(fs::read(t.path().join("Library/Anathema/anathema-brightness")).unwrap(), anathema_rootapply::BRIGHTNESS);
}
