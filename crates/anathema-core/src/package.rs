//! Single files out of a maker's driver package: a script of its own, then one zstd frame with a tar in it.
//! NVIDIA's has a window of 128 MiB, more than `ruzstd::FrameDecoder` allows itself (100), so the frame is read here
//! block by block with ruzstd's parts. The caller has checked the package's SHA-256 before.

use anyhow::{bail, ensure, Context, Result};
use ruzstd::decoding::{block_decoder, scratch::DecoderScratch};
use std::collections::VecDeque;
use std::io::{self, Read};

/// The largest window taken: the memory this needs.
const MAX_WINDOW: u64 = 128 << 20;

struct Frame<R> {
    src: R,
    scratch: DecoderScratch,
    out: VecDeque<u8>,
    last: bool,
}

impl<R: Read> Frame<R> {
    fn new(mut src: R) -> Result<Self> {
        let mut h = [0u8; 5];
        src.read_exact(&mut h)?;
        ensure!(h[..4] == [0x28, 0xb5, 0x2f, 0xfd], "no zstd frame where the package should have one");
        let d = h[4];
        ensure!(d & 0x20 == 0 && d & 3 == 0, "a zstd frame of a kind this doesn't read");
        let mut w = [0u8; 1];
        src.read_exact(&mut w)?;
        let base = 1u64 << (10 + (w[0] >> 3));
        let window = base + base / 8 * u64::from(w[0] & 7);
        ensure!(window <= MAX_WINDOW, "the package needs {} MiB to unpack", window >> 20);
        let size = [0usize, 2, 4, 8][usize::from(d >> 6)];
        src.read_exact(&mut [0u8; 8][..size])?;
        Ok(Frame { src, scratch: DecoderScratch::new(window as usize), out: VecDeque::new(), last: false })
    }
}

impl<R: Read> Read for Frame<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let bad = |e: String| io::Error::new(io::ErrorKind::InvalidData, e);
        while self.out.is_empty() && !self.last {
            let mut dec = block_decoder::new();
            let (head, _) = dec.read_block_header(&mut self.src).map_err(|e| bad(e.to_string()))?;
            dec.decode_block_content(&head, &mut self.scratch, &mut self.src).map_err(|e| bad(e.to_string()))?;
            self.last = head.last_block;
            // what is older than the window can go; at the end everything
            let done = if self.last { Some(self.scratch.buffer.drain()) } else { self.scratch.buffer.drain_to_window_size() };
            self.out.extend(done.unwrap_or_default());
        }
        self.out.read(buf)
    }
}

/// Calls `take` with every wanted member's bytes, and stops reading when it has had them all.
pub fn members(src: impl Read, wanted: &[(&str, u64)], mut take: impl FnMut(&str, Vec<u8>) -> Result<()>) -> Result<()> {
    let mut r = Frame::new(src)?;
    let mut left = wanted.len();
    while left > 0 {
        let mut h = [0u8; 512];
        r.read_exact(&mut h).context("the package ends before all wanted files")?;
        if h.iter().all(|&b| b == 0) {
            bail!("{left} of the wanted files are not in the package");
        }
        let text = |b: &[u8]| String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into_owned();
        let size = u64::from_str_radix(text(&h[124..136]).trim(), 8).context("a tar header without a size")?;
        let name = match text(&h[345..500]) {
            p if h[257..262] == *b"ustar" && !p.is_empty() => format!("{p}/{}", text(&h[..100])),
            _ => text(&h[..100]),
        };
        let name = name.trim_start_matches("./");
        let mut body = r.by_ref().take(size.next_multiple_of(512));
        match wanted.iter().find(|(n, _)| *n == name) {
            Some((n, want)) if matches!(h[156], 0 | b'0') => {
                ensure!(size == *want, "{n} in the package is {size} bytes, not {want}");
                let mut b = Vec::with_capacity(size as usize);
                body.by_ref().take(size).read_to_end(&mut b)?;
                ensure!(b.len() as u64 == size, "the package ends inside {n}");
                take(n, b)?;
                left -= 1;
            }
            _ => {}
        }
        io::copy(&mut body, &mut io::sink())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// zstd's own simplest frame: raw blocks, window 128 MiB, as NVIDIA's descriptor has it.
    fn frame(data: &[u8], window: u8) -> Vec<u8> {
        let mut f = vec![0x28, 0xb5, 0x2f, 0xfd, 0, window];
        let n = data.chunks(100_000).count();
        for (i, c) in data.chunks(100_000).enumerate() {
            f.extend_from_slice(&(((c.len() as u32) << 3) | u32::from(i + 1 == n)).to_le_bytes()[..3]);
            f.extend_from_slice(c);
        }
        f
    }

    fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut t = Vec::new();
        for (n, b) in files {
            let mut h = [0u8; 512];
            h[..n.len()].copy_from_slice(n.as_bytes());
            h[124..135].copy_from_slice(format!("{:011o}", b.len()).as_bytes());
            h[156] = b'0';
            t.extend_from_slice(&h);
            t.extend_from_slice(b);
            t.resize(t.len().next_multiple_of(512), 0);
        }
        t.resize(t.len() + 1024, 0);
        t
    }

    #[test]
    fn takes_the_wanted_files_and_stops() {
        let big: Vec<u8> = (0..300_000u32).map(|i| (i * 7) as u8).collect();
        let t = tar(&[("./a", b"first"), ("firmware/x.bin", &big), ("LICENSE", b"words"), ("z", b"never read")]);
        let mut got = Vec::new();
        members(&frame(&t, 136)[..], &[("firmware/x.bin", 300_000), ("LICENSE", 5)], |n, b| {
            got.push((n.to_string(), b));
            Ok(())
        })
        .unwrap();
        assert_eq!(got, [("firmware/x.bin".to_string(), big), ("LICENSE".to_string(), b"words".to_vec())]);
        let none = |w: &[(&str, u64)], f: &[u8]| members(f, w, |_, _| Ok(())).unwrap_err().to_string();
        assert!(none(&[("not there", 1)], &frame(&t, 136)).contains("not in the package"));
        assert!(none(&[("LICENSE", 6)], &frame(&t, 136)).contains("5 bytes, not 6"));
        assert!(none(&[("a", 5)], &frame(&t, 144)).contains("256 MiB"), "more memory than an installer has to spare");
        assert!(none(&[("a", 5)], b"MZ...").contains("frame"));
        assert!(members(&frame(&t, 136)[..2000], &[("LICENSE", 5)], |_, _| Ok(())).is_err(), "cut short");
    }

    /// The real package, when there is one: ANX_NV_RUN=NVIDIA-Linux-x86_64-620.70.06.run cargo test --release -- --ignored nvidias
    #[test]
    #[ignore]
    fn nvidias_package_gives_the_pinned_files() {
        use std::io::{Seek, SeekFrom};
        let list: serde_json::Value = serde_json::from_str(include_str!("../data/firmware.json")).unwrap();
        let mut f = std::fs::File::open(std::env::var("ANX_NV_RUN").unwrap()).unwrap();
        f.seek(SeekFrom::Start(list["packages"][0]["payload"].as_u64().unwrap())).unwrap();
        let mine: Vec<&serde_json::Value> = list["files"].as_array().unwrap().iter().filter(|f| f["member"].is_string()).collect();
        let mut want: Vec<(&str, u64)> = mine.iter().map(|f| (f["member"].as_str().unwrap(), f["size"].as_u64().unwrap())).collect();
        let text = include_str!("../data/NVIDIA-Driver-License.txt");
        want.push(("LICENSE", text.len() as u64));
        let t = std::time::Instant::now();
        let mut n = 0;
        members(std::io::BufReader::with_capacity(1 << 20, f), &want, |name, b| {
            let sha = anathema_media::hash::sha256(&b);
            match mine.iter().find(|f| f["member"] == name) {
                Some(f) => assert_eq!(f["sha256"], sha, "{name}"),
                None => assert_eq!(b, text.as_bytes(), "the licence shown is the package's own"),
            }
            n += 1;
            Ok(())
        })
        .unwrap();
        println!("{n} files in {:.0} s", t.elapsed().as_secs_f64());
        assert_eq!(n, mine.len() + 1);
    }
}
