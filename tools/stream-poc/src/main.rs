//! stream-poc: can the installer read only what it needs out of Apple's InstallAssistant.pkg (and the KDK) with
//! HTTP range requests? Each subcommand measures one layer (walk, rosetta, system, kdk, hops, speed) or runs the
//! live direct-placement sample (sample). Proof of concept: not part of the build.

mod blocks;
mod plan;

use anathema_media::kdk::{hfs::Hfs, udif::Udif, xar::Xar};
use anathema_media::readat::{FileAt, ReadAt};
use anathema_media::zip;
use anyhow::{bail, Context, Result};
use blocks::{Backend, Blocks, Hybrid, Http, Opts, Sect};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub type Src = Arc<dyn ReadAt + Send + Sync>;

pub struct Args {
    pub pos: Vec<String>,
    pub opts: HashMap<String, String>,
}

impl Args {
    fn parse() -> Args {
        let mut pos = Vec::new();
        let mut opts = HashMap::new();
        let mut it = std::env::args().skip(1);
        while let Some(a) = it.next() {
            match a.strip_prefix("--") {
                Some(k) => {
                    opts.insert(k.to_string(), it.next().unwrap_or_default());
                }
                None => pos.push(a),
            }
        }
        Args { pos, opts }
    }
    pub fn opt(&self, k: &str) -> Option<&str> {
        self.opts.get(k).map(String::as_str)
    }
    pub fn num(&self, k: &str, d: u64) -> u64 {
        self.opt(k).and_then(parse_size).unwrap_or(d)
    }
}

pub fn parse_size(s: &str) -> Option<u64> {
    let (n, m) = match s.chars().last()? {
        'K' | 'k' => (&s[..s.len() - 1], 1u64 << 10),
        'M' | 'm' => (&s[..s.len() - 1], 1 << 20),
        'G' | 'g' => (&s[..s.len() - 1], 1 << 30),
        _ => (s, 1),
    };
    n.parse::<u64>().ok().map(|v| v * m)
}

pub struct Product {
    pub url: String,
    pub size: u64,
    pub integrity: Option<String>,
}

pub fn product(a: &Args) -> Result<Product> {
    let p = a.opt("product").context("--product data/product-BUILD.json (poc/catalog.py)")?;
    let j: serde_json_lite::Value = serde_json_lite::parse(&std::fs::read_to_string(p)?)?;
    Ok(Product { url: j.str("url").context("url")?, size: j.num("size").context("size")?, integrity: j.str("integrity") })
}

/// Tiny JSON reader for the product file (only flat string and number fields are needed).
mod serde_json_lite {
    use anyhow::Result;
    pub struct Value(String);
    pub fn parse(s: &str) -> Result<Value> {
        Ok(Value(s.to_string()))
    }
    impl Value {
        fn raw(&self, k: &str) -> Option<&str> {
            let key = format!("\"{k}\":");
            let at = self.0.find(&key)? + key.len();
            Some(self.0[at..].trim_start())
        }
        pub fn str(&self, k: &str) -> Option<String> {
            let r = self.raw(k)?.strip_prefix('"')?;
            Some(r[..r.find('"')?].to_string())
        }
        pub fn num(&self, k: &str) -> Option<u64> {
            let r = self.raw(k)?;
            r[..r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len())].parse().ok()
        }
    }
}

/// The pkg as a block source: remote (`--live 1`), or the server for the xar parts and `--local-dmg` for
/// SharedSupport.dmg (same offsets, no 18 GB download). `--verify 1` uses Apple's chunk list as the blocks.
pub fn open_pkg(a: &Args) -> Result<(Arc<Blocks>, Product)> {
    let p = product(a)?;
    let http = Http::open(&p.url)?;
    anyhow::ensure!(blocks::Backend::len(&http) == p.size, "the server's size is not the catalog's");
    eprintln!("pkg: {} bytes on {}, ETag {:?}, Last-Modified {:?}", p.size, blocks::host(&p.url), http.etag, http.last_modified);
    let id = format!("{} {:?}", p.size, http.etag);
    let chunks = if a.opt("verify").is_some_and(|v| v != "0") {
        let url = p.integrity.as_deref().context("no IntegrityDataURL in the catalog")?;
        let d = Http::open(url)?;
        let raw = d.fetch(0, blocks::Backend::len(&d))?;
        let c = blocks::chunklist(&raw, p.size)?;
        eprintln!("chunk list: {} chunks of {} bytes (verified blocks)", c.len(), c[0].1);
        Some(c)
    } else {
        None
    };
    let backend: Box<dyn Backend> = match a.opt("local-dmg") {
        Some(path) => {
            // where SharedSupport.dmg sits in the pkg: the xar TOC, read from the server
            let probe = Arc::new(Blocks::new(Box::new(Http::open(&p.url)?), Opts { block: 64 << 10, chunks: None, store: None, cache_bytes: 16 << 20, max_request: 1 << 20 }, &id)?);
            let x = Xar::open(probe)?;
            let f = x.file("SharedSupport.dmg")?;
            let local = FileAt::open(std::path::Path::new(path))?;
            anyhow::ensure!(local.len() == f.length, "the local dmg is {} bytes, the pkg's is {}", local.len(), f.length);
            eprintln!("SharedSupport.dmg at pkg offset {} ({} bytes): served from the local copy", f.offset, f.length);
            Box::new(Hybrid { remote: http, local, local_at: f.offset })
        }
        None => Box::new(http),
    };
    let o = Opts {
        block: a.num("block", 1 << 20),
        chunks,
        store: a.opt("store").map(PathBuf::from),
        cache_bytes: a.num("cache", 256 << 20),
        max_request: a.num("max-request", 32 << 20),
    };
    Ok((Arc::new(Blocks::new(backend, o, &id)?), p))
}

/// Records every read that reaches the layer below (to map inner offsets to pkg offsets).
pub struct Spy {
    pub inner: Src,
    pub log: Mutex<Vec<(u64, u64)>>,
}

impl ReadAt for Spy {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        self.log.lock().unwrap().push((offset, buf.len() as u64));
        self.inner.read_at(offset, buf)
    }
    fn len(&self) -> u64 {
        self.inner.len()
    }
}

/// pkg > xar > SharedSupport.dmg > UDIF > HFS+ > the MobileAsset zip, with what each level cost.
pub struct Layers {
    pub spy: Arc<Spy>,
    pub dmg_off: u64,
    pub zip_name: String,
    pub zip_file: Src,
    pub entries: Vec<zip::Entry>,
}

pub fn walk_layers(pkg: Arc<Blocks>, verbose: bool) -> Result<Layers> {
    let spy = Arc::new(Spy { inner: pkg.clone(), log: Mutex::new(Vec::new()) });
    let s0 = pkg.snap();
    let step = |what: &str, before: &mut blocks::Snap| {
        let now = pkg.snap();
        if verbose {
            println!("  {what:<34} {}", now.since(*before));
        }
        *before = now;
    };
    let mut at = s0;
    let x = Xar::open(spy.clone() as Src)?;
    step("xar header + TOC", &mut at);
    let f = x.file("SharedSupport.dmg")?;
    anyhow::ensure!(f.encoding == "application/octet-stream", "SharedSupport.dmg is {} in the pkg", f.encoding);
    let dmg: Src = Arc::new(Sect { inner: spy.clone(), start: f.offset, size: f.length });
    let u = Udif::open(dmg)?;
    step("UDIF koly + blkx plist", &mut at);
    let hfs = Hfs::open(Arc::new(u.open_partition(u.find_hfs()?)?))?;
    step("HFS+ volume header + catalog", &mut at);
    let (zname, zf) = anathema_media::m27::asset_zip(&hfs)?;
    step("asset zip located", &mut at);
    let zf: Src = Arc::new(zf);
    let zr = zf.clone();
    let z = zip::Zip::open(&*zr)?;
    step("zip end record + central directory", &mut at);
    if verbose {
        println!("  {:<34} {}", "total", pkg.snap().since(s0));
        println!("  touched blocks: {:.3} MB", pkg.touched_bytes() as f64 / 1e6);
    }
    Ok(Layers { spy, dmg_off: f.offset, zip_name: zname, zip_file: zf, entries: z.entries.clone() })
}

impl Layers {
    /// pkg offset of byte `off` of the asset zip (SharedSupport.dmg is one raw UDIF chunk and the zip one or a few
    /// HFS extents, so this is a 1 byte read whose pkg offset the spy sees).
    pub fn pkg_offset(&self, zip_off: u64) -> Result<u64> {
        self.spy.log.lock().unwrap().clear();
        let mut b = [0u8; 1];
        self.zip_file.read_exact_at(zip_off, &mut b)?;
        let log = self.spy.log.lock().unwrap();
        let (o, n) = *log.last().context("the read did not reach the pkg")?;
        anyhow::ensure!(n == 1, "zip byte {zip_off} came through a {n} byte read: the mapping is not linear here");
        Ok(o)
    }

    /// pkg ranges of `[s, e)` of the asset zip, split where the mapping jumps (HFS extent boundaries).
    pub fn pkg_ranges(&self, s: u64, e: u64) -> Result<Vec<(u64, u64)>> {
        let (a, b) = (self.pkg_offset(s)?, self.pkg_offset(e - 1)?);
        if b - a == e - 1 - s {
            return Ok(vec![(a, b + 1)]);
        }
        let m = s + (e - s) / 2;
        let mut v = self.pkg_ranges(s, m)?;
        v.extend(self.pkg_ranges(m, e)?);
        Ok(v)
    }

    /// A member and where its data starts (its local header is read only now: reading all 1,843 of them up
    /// front costs 75 MB at 64 KiB blocks, 1.8 GB at 10 MiB verified blocks).
    pub fn member(&self, name: &str) -> Result<(&zip::Entry, u64)> {
        let e = self.entries.iter().find(|e| e.name == name).with_context(|| format!("{name}: not in the asset zip"))?;
        Ok((e, self.data_offset(e)?))
    }

    pub fn data_offset(&self, e: &zip::Entry) -> Result<u64> {
        let h = self.zip_file.read_vec(e.header, 30)?;
        anyhow::ensure!(h[..4] == [0x50, 0x4b, 3, 4], "{}: no local header", e.name);
        let n = u16::from_le_bytes([h[26], h[27]]) as u64;
        let m = u16::from_le_bytes([h[28], h[29]]) as u64;
        Ok(e.header + 30 + n + m)
    }
}

fn main() -> Result<()> {
    let a = Args::parse();
    match a.pos.first().map(String::as_str) {
        Some("walk") => {
            let (pkg, _) = open_pkg(&a)?;
            println!("walk to the asset zip's member list:");
            let l = walk_layers(pkg.clone(), true)?;
            if let Some(out) = a.opt("dump") {
                // every read the walk made at the pkg level (the metadata to coalesce)
                let t: String = l.spy.log.lock().unwrap().iter().map(|(o, n)| format!("N\t{o}\t{}\n", o + n)).collect();
                std::fs::write(out, t)?;
            }
            println!("asset zip {}: {} members, at pkg offset {}", l.zip_name, l.entries.len(), l.pkg_offset(0)?);
            let extents = plan::merge(l.pkg_ranges(0, l.zip_file.len())?, 0);
            println!("asset zip in the pkg: {} range(s) {:?}", extents.len(), extents);
            println!("after the member list: {}", pkg.snap());
            if let Some(out) = a.opt("members") {
                // name, size, csize, method, pkg start, pkg end (of the stored data)
                let mut t = String::from("name\tsize\tcsize\tmethod\tpkg_start\tpkg_end\n");
                for e in &l.entries {
                    if e.csize == 0 {
                        continue;
                    }
                    let s = l.data_offset(e)?;
                    let r = l.pkg_ranges(s, s + e.csize)?;
                    t += &format!("{}\t{}\t{}\t{}\t{}\t{}\n", e.name, e.size, e.csize, e.method, r[0].0, r.last().unwrap().1);
                }
                std::fs::write(out, t)?;
            }
        }
        Some("rosetta") => plan::rosetta(&a)?,
        Some("system") => plan::system(&a)?,
        Some("kdk") => plan::kdk(&a)?,
        Some("sample") => plan::sample(&a)?,
        Some("speed") => plan::speed(&a)?,
        Some("hops") => plan::hops(&a)?,
        _ => bail!("usage: stream-poc walk|rosetta|system|kdk|sample|speed --product FILE [--local-dmg DMG] [--verify 1] [--block N] [--store DIR]"),
    }
    Ok(())
}
