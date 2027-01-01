//! The job that chooses the 2x size once on a small panel with many dots (tools/m27/r273/sharpdefault) comes to an
//! installed system with an app update, as the wallpaper's login job does (wallpaper.rs): launchd reads an agent at the
//! next login window and login, so nothing is loaded here.

use crate::battery::{put, put_bytes};
use anathema_rootapply::{SHARP_DEFAULT, SHARP_DEFAULT_PLIST};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub const PLIST: &str = "System/Library/LaunchAgents/net.summyt.anathema.sharp-default.plist";
const PROGRAM: &str = "Library/Anathema/anathema-sharp-default";

pub fn write_job(root: &Path) -> io::Result<()> {
    let dir = root.join("Library/Anathema");
    fs::create_dir_all(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))?;
    // the program first, so that the job never names a file that is not there
    put_bytes(&root.join(PROGRAM), SHARP_DEFAULT, 0o755)?;
    fs::create_dir_all(root.join("System/Library/LaunchAgents"))?;
    put(&root.join(PLIST), SHARP_DEFAULT_PLIST, 0o644)?;
    Ok(())
}
