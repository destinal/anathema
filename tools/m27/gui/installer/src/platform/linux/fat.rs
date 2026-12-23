//! The last step of an installation: the loader gets the name a firmware looks for, by one sector written to the boot
//! partition itself (crates/anathema-fat). Linux's own rename does it in several writes (a new entry without its place,
//! the old one away, the place): the PC losing its power between them left the loader under no name (seen in QEMU).

use anathema_fat::Fat;
use std::fs::File;

/// Gives the loader (and the start menu, which stands in its place beside another system) its name on `f`, the boot
/// partition, which is not mounted. Done already: nothing is written. True: the start menu is there.
pub fn name_loader(f: &File) -> Result<bool, String> {
    let mut fat = Fat::open(f)?;
    let ours = fat.is_folder("EFI/Anathema")?;
    // what a firmware starts by itself comes last
    for folder in ours.then_some("EFI/Anathema").into_iter().chain(["EFI/BOOT"]) {
        let waits = format!("{folder}/BOOTX64.LDR");
        match (fat.find(&waits)?, fat.find(&format!("{folder}/BOOTX64.EFI"))?) {
            (None, Some(e)) if e.size() > 0 => {}
            (Some(_), None) => {
                fat.name(&waits, b"BOOTX64 EFI")?;
                f.sync_all().map_err(|e| format!("naming the loader: {e}"))?;
            }
            _ => return Err("the loader is not on the boot partition".into()),
        }
    }
    Ok(fat.find("EFI/Anathema/menu.efi")?.is_some_and(|e| e.size() > 0))
}

#[cfg(test)]
mod tests {
    /// For test-loader-cuts.py, which repeats it from what a cut after every single write leaves on the drive.
    #[test]
    #[ignore = "needs a boot partition: test-loader-cuts.py"]
    fn name_loader_here() {
        let f = std::fs::File::options().read(true).write(true).open(std::env::var("ANATHEMA_TEST_ESP").unwrap()).unwrap();
        println!("menu: {}", super::name_loader(&f).unwrap());
    }
}
