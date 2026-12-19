//! Image files that only take the space of what is written. Linux and macOS file systems leave unwritten ranges of a
//! `set_len` file as holes by themselves, so there is nothing to ask of the file system here.

use std::fs::File;

/// Kept for callers that mark an image file sparse before writing it: a no-op on every supported host.
pub fn mark(_f: &File) -> std::io::Result<()> {
    Ok(())
}

/// Bytes the file really occupies, where the platform says (for tests and logs).
pub fn allocated(f: &File) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        return f.metadata().ok().map(|m| m.blocks() * 512);
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(test)]
mod tests {
    use std::io::{Seek, SeekFrom, Write};

    #[test]
    fn a_large_image_with_little_data_stays_small() {
        let p = std::env::temp_dir().join(format!("anathema-sparse-{}", std::process::id()));
        let mut f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&p).unwrap();
        super::mark(&f).unwrap();
        f.set_len(4 << 30).unwrap();
        f.seek(SeekFrom::Start((4 << 30) - 4096)).unwrap();
        f.write_all(&[1u8; 4096]).unwrap();
        f.seek(SeekFrom::Start(1 << 20)).unwrap();
        f.write_all(&[2u8; 4096]).unwrap();
        f.sync_all().unwrap();
        assert_eq!(f.metadata().unwrap().len(), 4 << 30);
        let used = super::allocated(&f).expect("allocation size");
        // a few blocks, never the full 4 GiB
        assert!(used < 16 << 20, "{used} bytes allocated");
        drop(f);
        std::fs::remove_file(&p).unwrap();
    }
}
