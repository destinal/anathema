#[cfg(any(target_os = "macos", test))]
mod collect;
#[cfg(any(target_os = "macos", test))]
mod device;
mod gpt;

use std::fs::File;
use std::io::{self, Write};

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    match (
        args.next().as_deref().and_then(|s| s.to_str()),
        args.next(),
        args.next(),
    ) {
        #[cfg(target_os = "macos")]
        (Some("record"), None, None) => {
            let mut file = device::open()?;
            anathema_bootlog::latest(&mut file)?;
            collect::run(&mut file)
        }
        (Some(mode @ ("recover" | "recover-disk")), Some(path), None) => {
            let mut file = File::open(path)?;
            let snapshot = if mode == "recover-disk" {
                gpt::recover(&mut file)?
            } else {
                let meta = file.metadata()?;
                if meta.is_file() && meta.len() != anathema_bootlog::PARTITION_SIZE {
                    return Err(io::Error::other("expected a 64 MiB partition image"));
                }
                anathema_bootlog::latest(&mut file)?
            }
            .ok_or_else(|| io::Error::other("no complete bootlog snapshot"))?;
            eprintln!(
                "Recovered save {} ({} bytes)",
                snapshot.sequence,
                snapshot.data.len()
            );
            io::stdout().lock().write_all(&snapshot.data)
        }
        _ => Err(io::Error::other(
            "usage: anathema-bootlog recover PARTITION | recover-disk GPT_DISK",
        )),
    }
}
