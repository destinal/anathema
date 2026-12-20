// SPDX-License-Identifier: MIT
//! xhv-imager: `/init` of the lab's netbooted disk imager (lab tool, never shipped).
//!
//! The test PC boots it over PXE when this PC armed a one-shot imaging boot (tools/xhv/lab/netboot.py image). It
//! loads the drivers its hardware needs, gets an address by DHCP, and fetches `imager/manifest.txt` + `.sig` from the
//! lab server named on the kernel command line (`xhv.server=IP:PORT`). The manifest must be signed with the lab key
//! (compiled in from XHV_NETBOOT_PUBKEY). Then:
//!   - always: an inventory of every disk (model, serial, size, partitions, labels), sent to the server and to the
//!     console. Every disk is opened read-only for it.
//!   - `mode write` only: the ONE disk whose serial equals the manifest's `allow` gets the image: chunks whose SHA-512
//!     already match are skipped, the others are fetched with HTTP range requests, checked and written; then the
//!     whole image range is read back and its SHA-512 compared. A disk with any other serial is never opened for
//!     writing; no match, or more than one, and nothing is written.
//!   - `mode wipe` only: the ONE disk whose serial equals `allow` (and whose size equals `disk_bytes`) loses its
//!     partition tables: the first and the last MiB are zeroed (protective MBR, primary GPT, backup GPT and the
//!     superblocks blkid looks for at either end), then read back. Nothing else on the disk is touched.
//!   - `mode biosdisk` only: a firmware-update stick. Only when SMBIOS names the expected product, and only on the one
//!     USB disk of the machine, which must be removable, 8-256 GB, carry the allow-listed serial and the exact size,
//!     and show Anathema's layout (a partition or FAT label naming Anathema): its first and last MiB are zeroed,
//!     then a prepared head (MBR + one FAT32 partition holding the update file) is written like `write` and read
//!     back. An optional `tail` (a backup GPT) goes to the disk's last bytes.
//!   stick      a finished live image onto the allow-listed USB stick (biosdisk's checks), then the firmware is told
//!     to boot that stick once (BootNext) with optional extra systemd options in an EFI variable, and the PC restarts
//!   eficlean   removes that boot entry and that variable; no disk is opened for writing
//! Then it powers the machine off (stick: restarts).

mod clock;
mod efi;
mod net;
mod sys;
mod stress;
mod trace;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};

const PUBKEY_HEX: &str = env!("XHV_NETBOOT_PUBKEY");
const MAGIC: &str = "xhv-imager-manifest 1";

macro_rules! say {
    ($($a:tt)*) => {{
        let s = format!($($a)*);
        crate::sys::console(&s);
    }};
}
pub(crate) use say;

#[derive(Default, Debug)]
struct Manifest {
    mode: String,
    allow: Option<String>,
    image: Option<String>,
    size: u64,
    chunk: u64,
    image_sha512: Option<[u8; 64]>,
    chunks_sha512: Option<[u8; 64]>,
    /// stress mode: step lengths in seconds (idle, cpu, mem, cool), the margin below critical, and netlab's override
    stress: Vec<(String, u64)>,
    /// biosdisk mode: the backup GPT for the disk's last bytes (sha512, size, /imager/files name), the SMBIOS product
    /// the machine must be, and the update file's name and version (for the report)
    tail: Option<([u8; 64], u64, String)>,
    product: Option<String>,
    update: Option<String>,
    /// stick mode: systemd options for the stick's own system
    options: Option<String>,
    /// stick mode: load options of the one-time boot entry (an EFI program that reads them gets them); may hold a
    /// secret, so it is never logged
    load_options: Option<String>,
    /// wipe mode: the exact size of the allow-listed disk, from its inventory (a second identity check)
    disk_bytes: u64,
    /// write mode: first send the disk's first N bytes to the lab server (the logs on its boot partition)
    save: u64,
    /// inventory mode: also measure the processor's real clock (clock.rs)
    clock: bool,
    id: String,
    /// trace mode: files to fetch (sha512, size, url path, destination), then steps in order
    fetch: Vec<([u8; 64], u64, String, String)>,
    steps: Vec<String>,
}

fn unhex(s: &str, out: &mut [u8]) -> bool {
    s.len() == out.len() * 2 && (0..out.len()).all(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map(|v| out[i] = v).is_ok())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

fn sha512(d: &[u8]) -> [u8; 64] {
    ed25519_compact::sha512::Hash::hash(d)
}

fn parse_manifest(t: &str) -> Result<Manifest, String> {
    let mut lines = t.lines();
    if lines.next().map(str::trim) != Some(MAGIC) {
        return Err("manifest: wrong first line".into());
    }
    let mut m = Manifest::default();
    for l in lines {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let (k, v) = l.split_once(' ').ok_or(format!("manifest: bad line {l:?}"))?;
        let v = v.trim();
        match k {
            "mode" => m.mode = v.into(),
            "allow" => m.allow = Some(v.into()),
            "image" => m.image = Some(v.into()),
            "size" => m.size = v.parse().map_err(|_| "bad size")?,
            "chunk" => m.chunk = v.parse().map_err(|_| "bad chunk")?,
            "disk_bytes" => m.disk_bytes = v.parse().map_err(|_| "bad disk_bytes")?,
            "clock" => m.clock = v == "1",
            "save" => m.save = v.parse().map_err(|_| "bad save")?,
            "id" => m.id = v.into(),
            "fetch" => {
                let f: Vec<&str> = v.split_whitespace().collect();
                let mut h = [0u8; 64];
                if f.len() != 4 || !unhex(f[0], &mut h) || !f[3].starts_with('/') || f[3].contains("..") {
                    return Err(format!("manifest: bad fetch line {v:?}"));
                }
                m.fetch.push((h, f[1].parse().map_err(|_| "bad fetch size")?, f[2].into(), f[3].into()));
            }
            "step" => m.steps.push(v.into()),
            "tail" => {
                let f: Vec<&str> = v.split_whitespace().collect();
                let mut h = [0u8; 64];
                if f.len() != 3 || !unhex(f[0], &mut h) || f[2].contains('/') {
                    return Err(format!("manifest: bad tail line {v:?}"));
                }
                m.tail = Some((h, f[1].parse().map_err(|_| "bad tail size")?, f[2].into()));
            }
            "product" => m.product = Some(v.into()),
            "options" => m.options = Some(v.into()),
            "load_options" => m.load_options = Some(v.into()),
            "update" => m.update = Some(v.into()),
            "stress" => {
                let (sk, sv) = v.split_once(' ').ok_or(format!("manifest: bad stress line {v:?}"))?;
                m.stress.push((sk.into(), sv.trim().parse().map_err(|_| format!("manifest: bad stress value {v:?}"))?));
            }
            "image_sha512" | "chunks_sha512" => {
                let mut h = [0u8; 64];
                if !unhex(v, &mut h) {
                    return Err(format!("manifest: bad {k}"));
                }
                if k == "image_sha512" { m.image_sha512 = Some(h) } else { m.chunks_sha512 = Some(h) }
            }
            _ => return Err(format!("manifest: unknown key {k}")),
        }
    }
    if m.mode == "wipe" && (m.allow.as_deref().unwrap_or("").is_empty() || m.disk_bytes < WIPE_SPAN * 4) {
        return Err("manifest: wipe mode needs allow and disk_bytes".into());
    }
    if m.mode != "inventory" && m.mode != "write" && m.mode != "trace" && m.mode != "wipe" && m.mode != "stress" && m.mode != "biosdisk" && m.mode != "stick" && m.mode != "eficlean" {
        return Err(format!("manifest: mode {:?}", m.mode));
    }
    if (m.mode == "biosdisk" || m.mode == "stick")
        && (m.allow.is_none() || m.image.is_none() || m.size == 0 || m.chunk < 4096 || m.chunk % 4096 != 0
            || m.image_sha512.is_none() || m.chunks_sha512.is_none() || m.product.is_none()
            || m.disk_bytes < WIPE_SPAN * 4)
    {
        return Err("manifest: biosdisk and stick modes need allow, disk_bytes, product, image, size, chunk, image_sha512, chunks_sha512".into());
    }
    if m.mode == "write"
        && (m.allow.is_none() || m.image.is_none() || m.size == 0 || m.chunk < 4096 || m.chunk % 4096 != 0
            || m.image_sha512.is_none() || m.chunks_sha512.is_none())
    {
        return Err("manifest: write mode needs allow, image, size, chunk, image_sha512, chunks_sha512".into());
    }
    Ok(m)
}

// ------------------------------------------------------------------ disks

struct Disk {
    name: String,
    model: String,
    serial: String,
    bytes: u64,
    removable: bool,
    transport: String,
}

fn rd(p: &str) -> String {
    fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn disk_serial(name: &str) -> String {
    for p in [format!("/sys/block/{name}/serial"), format!("/sys/block/{name}/device/serial")] {
        let s = rd(&p);
        if !s.is_empty() {
            return s;
        }
    }
    // SCSI/ATA: VPD page 0x80 (unit serial number), 4-byte header then the serial
    if let Ok(v) = fs::read(format!("/sys/block/{name}/device/vpd_pg80")) {
        if v.len() > 4 {
            let s = String::from_utf8_lossy(&v[4..]).trim_matches(|c: char| c.is_whitespace() || c == '\0').to_string();
            if !s.is_empty() {
                return s;
            }
        }
    }
    // USB mass storage: the USB device's own iSerial, on the first ancestor that is a USB device (has idVendor)
    if let Ok(mut p) = fs::canonicalize(format!("/sys/block/{name}/device")) {
        while p.pop() {
            if p.join("idVendor").exists() {
                let s = rd(&p.join("serial").to_string_lossy());
                if !s.is_empty() {
                    return format!("usb:{s}");
                }
                break;
            }
        }
    }
    String::new()
}

fn disks() -> Vec<Disk> {
    let mut v = Vec::new();
    let Ok(rd_) = fs::read_dir("/sys/block") else { return v };
    let mut names: Vec<String> = rd_.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for name in names {
        if ["loop", "ram", "zram", "sr", "fd", "md", "dm-"].iter().any(|p| name.starts_with(p)) {
            continue;
        }
        let bytes = rd(&format!("/sys/block/{name}/size")).parse::<u64>().unwrap_or(0) * 512;
        if bytes == 0 {
            continue;
        }
        let path = fs::canonicalize(format!("/sys/block/{name}")).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let transport = if path.contains("/usb") {
            "usb"
        } else if name.starts_with("nvme") {
            "nvme"
        } else if path.contains("/ata") {
            "sata"
        } else if name.starts_with("vd") {
            "virtio"
        } else {
            "other"
        }
        .to_string();
        let mut model = rd(&format!("/sys/block/{name}/device/model"));
        let vendor = rd(&format!("/sys/block/{name}/device/vendor"));
        if !vendor.is_empty() && !model.starts_with(&vendor) {
            model = format!("{vendor} {model}");
        }
        v.push(Disk {
            serial: disk_serial(&name),
            removable: rd(&format!("/sys/block/{name}/removable")) == "1",
            name,
            model,
            bytes,
            transport,
        });
    }
    v
}

fn guid(b: &[u8]) -> String {
    format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{}",
        u32::from_le_bytes(b[0..4].try_into().unwrap()),
        u16::from_le_bytes(b[4..6].try_into().unwrap()),
        u16::from_le_bytes(b[6..8].try_into().unwrap()),
        b[8],
        b[9],
        b[10..16].iter().map(|x| format!("{:02X}", x)).collect::<String>()
    )
}

fn type_name(g: &str) -> &'static str {
    match g {
        "C12A7328-F81F-11D2-BA4B-00A0C93EC93B" => "EFI system",
        "7C3457EF-0000-11AA-AA11-00306543ECAC" => "APFS",
        "48465300-0000-11AA-AA11-00306543ECAC" => "HFS+",
        "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7" => "Microsoft basic data",
        "E3C9E316-0B5C-4DB8-817D-F92DF00215AE" => "Microsoft reserved",
        "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC" => "Windows recovery",
        "0FC63DAF-8483-4772-8E79-3D69D8477DE4" => "Linux filesystem",
        "0657FD6D-A4AB-43C4-84E5-0933C84B4F4F" => "Linux swap",
        _ => "other",
    }
}

/// What is at the start of a partition: filesystem kind and label where cheap to read.
fn fs_of(f: &fs::File, off: u64) -> String {
    let mut b = vec![0u8; 4096];
    if f.read_exact_at(&mut b, off).is_err() {
        return "unreadable".into();
    }
    let txt = |r: std::ops::Range<usize>| String::from_utf8_lossy(&b[r]).trim().trim_matches('\0').to_string();
    if &b[32..36] == b"NXSB" {
        return "apfs container".into();
    }
    if &b[3..11] == b"NTFS    " {
        return "ntfs".into();
    }
    if &b[0x52..0x57] == b"FAT32" {
        return format!("fat32 label {:?}", txt(0x47..0x52));
    }
    if &b[0x36..0x39] == b"FAT" {
        return format!("fat label {:?}", txt(0x2b..0x36));
    }
    if b[0x438] == 0x53 && b[0x439] == 0xef {
        return format!("ext label {:?}", txt(0x478..0x488));
    }
    if &b[1024..1026] == b"H+" || &b[1024..1026] == b"HX" {
        return "hfs+".into();
    }
    if b.iter().all(|&x| x == 0) {
        return "empty".into();
    }
    "unknown".into()
}

fn partitions(dev: &str, out: &mut String) {
    let Ok(f) = fs::File::open(dev) else {
        let _ = writeln!(out, "    (cannot open)");
        return;
    };
    let mut lba = vec![0u8; 1024];
    if f.read_exact_at(&mut lba, 0).is_err() {
        let _ = writeln!(out, "    (unreadable)");
        return;
    }
    if &lba[512..520] == b"EFI PART" {
        let h = &lba[512..];
        let ent_lba = u64::from_le_bytes(h[72..80].try_into().unwrap());
        let n = u32::from_le_bytes(h[80..84].try_into().unwrap()).min(256) as usize;
        let sz = u32::from_le_bytes(h[84..88].try_into().unwrap()) as usize;
        let _ = writeln!(out, "    gpt disk guid {}", guid(&h[56..72]));
        let mut ents = vec![0u8; n * sz];
        if sz < 128 || f.read_exact_at(&mut ents, ent_lba * 512).is_err() {
            return;
        }
        for i in 0..n {
            let e = &ents[i * sz..i * sz + 128];
            if e[..16].iter().all(|&x| x == 0) {
                continue;
            }
            let first = u64::from_le_bytes(e[32..40].try_into().unwrap());
            let last = u64::from_le_bytes(e[40..48].try_into().unwrap());
            let name: String = char::decode_utf16(e[56..128].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0))
                .map(|r| r.unwrap_or('?'))
                .collect();
            let t = guid(&e[..16]);
            let _ = writeln!(
                out,
                "    p{} {} MiB  {} ({})  name {:?}  {}",
                i + 1,
                (last + 1 - first) * 512 >> 20,
                type_name(&t),
                t,
                name,
                fs_of(&f, first * 512)
            );
        }
    } else if lba[510] == 0x55 && lba[511] == 0xaa && &lba[0x52..0x57] != b"FAT32" && &lba[0x36..0x39] != b"FAT" && &lba[3..11] != b"NTFS    " {
        let _ = writeln!(out, "    mbr");
        for i in 0..4 {
            let e = &lba[446 + i * 16..462 + i * 16];
            if e[4] == 0 {
                continue;
            }
            let start = u32::from_le_bytes(e[8..12].try_into().unwrap()) as u64;
            let len = u32::from_le_bytes(e[12..16].try_into().unwrap()) as u64;
            let _ = writeln!(out, "    p{} type {:#04x} {} MiB  {}", i + 1, e[4], len * 512 >> 20, fs_of(&f, start * 512));
        }
    } else {
        let _ = writeln!(out, "    no partition table ({})", fs_of(&f, 0));
    }
}

/// The machine and its firmware from SMBIOS (/sys/class/dmi/id; product_serial is the Dell service tag, root only).
pub(crate) fn dmi() -> String {
    let g = |f: &str| {
        let v = rd(&format!("/sys/class/dmi/id/{f}"));
        if v.is_empty() { "-".to_string() } else { v }
    };
    format!(
        "machine: {} {} (service tag/serial {}), board {} {}\nbios: {} version {} date {}\n",
        g("sys_vendor"), g("product_name"), g("product_serial"), g("board_vendor"), g("board_name"),
        g("bios_vendor"), g("bios_version"), g("bios_date")
    )
}

/// USB disks show up seconds after their controller (hubs, then usb-storage's settle delay): wait until the
/// machine has been up 12 s and no block device has appeared or gone for 4 s (at most 30 s of uptime).
fn settle_disks() {
    let up = || rd("/proc/uptime").split_whitespace().next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    let count = || fs::read_dir("/sys/block").map(|d| d.count()).unwrap_or(0);
    let (mut last, mut since) = (count(), up());
    while up() < 30.0 {
        std::thread::sleep(Duration::from_millis(500));
        let n = count();
        if n != last {
            last = n;
            since = up();
        }
        if up() >= 12.0 && up() - since >= 4.0 {
            break;
        }
    }
}

fn inventory() -> (String, Vec<Disk>) {
    let ds = disks();
    let mut out = dmi();
    let _ = writeln!(out, "disks: {}", ds.len());
    for d in &ds {
        let _ = writeln!(
            out,
            "disk {}  serial {:?}  model {:?}  {} bytes ({} GB)  {}{}",
            d.name,
            d.serial,
            d.model,
            d.bytes,
            d.bytes / 1_000_000_000,
            d.transport,
            if d.removable { " removable" } else { "" }
        );
        partitions(&format!("/dev/{}", d.name), &mut out);
    }
    (out, ds)
}

// ------------------------------------------------------------------ writing

fn write_image(srv: &str, m: &Manifest, ds: &[Disk], log: &mut String) -> Result<(), String> {
    let allow = m.allow.as_deref().unwrap();
    let hits: Vec<&Disk> = ds.iter().filter(|d| !d.serial.is_empty() && d.serial == allow).collect();
    if hits.len() != 1 {
        return Err(format!("{} disks have the allow-listed serial {:?}; writing nothing", hits.len(), allow));
    }
    let d = hits[0];
    if d.bytes < m.size {
        return Err(format!("{} has {} bytes, the image {}; writing nothing", d.name, d.bytes, m.size));
    }
    let chunks = net::get(srv, "/imager/chunks.bin", None)?;
    if Some(sha512(&chunks)) != m.chunks_sha512 {
        return Err("chunks.bin does not match the manifest".into());
    }
    let n = m.size.div_ceil(m.chunk) as usize;
    if chunks.len() != n * 64 {
        return Err(format!("chunks.bin has {} hashes, expected {}", chunks.len() / 64, n));
    }
    // the serial once more, right before the only open for writing in this program
    if disk_serial(&d.name) != allow {
        return Err("serial changed under us; writing nothing".into());
    }
    let dev = format!("/dev/{}", d.name);
    let f = fs::OpenOptions::new().read(true).write(true).open(&dev).map_err(|e| format!("{dev}: {e}"))?;
    let _ = writeln!(log, "target {} serial {:?} model {:?}; image {} ({} bytes, {} chunks of {})", dev, d.serial, d.model,
        m.image.as_deref().unwrap(), m.size, n, m.chunk);
    say!("imager: writing {} ({:?}), {} chunks", dev, d.serial, n);
    let img = format!("/images/{}", m.image.as_deref().unwrap());
    let t0 = Instant::now();
    let (mut written, mut same) = (0usize, 0usize);
    let mut buf = vec![0u8; m.chunk as usize];
    for i in 0..n {
        let off = i as u64 * m.chunk;
        let len = (m.size - off).min(m.chunk) as usize;
        let want = &chunks[i * 64..i * 64 + 64];
        f.read_exact_at(&mut buf[..len], off).map_err(|e| format!("read {dev} at {off}: {e}"))?;
        if &sha512(&buf[..len])[..] == want {
            same += 1;
        } else {
            let data = net::get(srv, &img, Some((off, off + len as u64 - 1)))?;
            if data.len() != len || &sha512(&data)[..] != want {
                return Err(format!("chunk {i} from the server does not match its hash"));
            }
            f.write_all_at(&data, off).map_err(|e| format!("write {dev} at {off}: {e}"))?;
            written += 1;
        }
        if i % 256 == 255 {
            say!("imager: {}/{} chunks, {} written, {:.0} s", i + 1, n, written, t0.elapsed().as_secs_f64());
        }
    }
    f.sync_all().map_err(|e| format!("sync: {e}"))?;
    sys::drop_caches();
    let _ = writeln!(log, "chunks: {written} written, {same} already equal, {:.1} s", t0.elapsed().as_secs_f64());
    // read the whole image range back from the disk
    let mut h = ed25519_compact::sha512::Hash::new();
    let mut off = 0u64;
    let mut rf = fs::File::open(&dev).map_err(|e| format!("{dev}: {e}"))?;
    rf.seek(SeekFrom::Start(0)).ok();
    while off < m.size {
        let len = (m.size - off).min(m.chunk) as usize;
        rf.read_exact(&mut buf[..len]).map_err(|e| format!("verify read at {off}: {e}"))?;
        h.update(&buf[..len]);
        off += len as u64;
    }
    let got = h.finalize();
    let _ = writeln!(log, "verify: sha512 of {} bytes on disk {}", m.size, hex(&got));
    if Some(got) != m.image_sha512 {
        return Err("VERIFY FAILED: the disk does not hold the image".into());
    }
    let _ = writeln!(log, "verify: matches the manifest's image_sha512");
    Ok(())
}

/// The allow-listed disk's first `save` bytes to the lab server, opened read-only.
fn save_head(srv: &str, m: &Manifest, ds: &[Disk]) -> Result<(), String> {
    let hits: Vec<&Disk> = ds.iter().filter(|d| !d.serial.is_empty() && Some(d.serial.as_str()) == m.allow.as_deref()).collect();
    if hits.len() != 1 || hits[0].bytes < m.save {
        return Err("save: no single allow-listed disk of that size".into());
    }
    let f = fs::File::open(format!("/dev/{}", hits[0].name)).map_err(|e| format!("save: {e}"))?;
    let n = m.save.div_ceil(4 << 20);
    for i in 0..n {
        let off = i * (4 << 20);
        let mut b = vec![0u8; (m.save - off).min(4 << 20) as usize];
        f.read_exact_at(&mut b, off).map_err(|e| format!("save: read at {off}: {e}"))?;
        let last = if i + 1 == n { "&last=1" } else { "" };
        net::post(srv, &format!("/trace?id=save-{}&kind=diskhead&part={i}{last}", m.id), &b)?;
    }
    Ok(())
}

const WIPE_SPAN: u64 = 1 << 20;

/// The firmware-update disk: only on the named product, only on the allow-listed disk of the expected size.
fn biosdisk(srv: &str, m: &Manifest, ds: &[Disk], log: &mut String) -> Result<(), String> {
    let product = rd("/sys/class/dmi/id/product_name");
    let want = m.product.as_deref().unwrap();
    let _ = write!(log, "{}", dmi());
    if let Some(u) = m.update.as_deref() {
        let _ = writeln!(log, "update file: {u}");
    }
    let cur = rd("/sys/class/dmi/id/bios_version");
    if let (Some(u), true) = (m.update.as_deref(), !cur.is_empty()) {
        // Dell's A-numbers: "A12" < "A14"
        let num = |s: &str| s.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().ok();
        let uv = u.split_whitespace().last().unwrap_or("");
        let verdict = match (num(&cur), num(uv)) {
            (Some(a), Some(b)) if b > a => "newer than the installed BIOS",
            (Some(a), Some(b)) if b == a => "the same version as the installed BIOS",
            (Some(_), Some(_)) => "OLDER than the installed BIOS",
            _ => "not comparable with the installed version",
        };
        let _ = writeln!(log, "installed BIOS {cur}; the file ({uv}) is {verdict} (written either way; the owner decides)");
    }
    if product != want {
        return Err(format!("this machine is {product:?}, the manifest is for {want:?}; writing nothing"));
    }
    // the target: the machine's only USB disk, removable, 8-256 GB, the allow-listed serial and size, Anathema on it
    let usb: Vec<&Disk> = ds.iter().filter(|d| d.transport == "usb").collect();
    let seen: Vec<String> = usb.iter().map(|d| format!("{} {:?} serial {:?} {} bytes{}", d.name, d.model, d.serial, d.bytes,
        if d.removable { " removable" } else { "" })).collect();
    let _ = writeln!(log, "usb disks: {}", if seen.is_empty() { "none".to_string() } else { seen.join("; ") });
    if usb.len() != 1 {
        return Err(format!("{} USB disks, need exactly one; writing nothing", usb.len()));
    }
    let d = usb[0];
    let allow = m.allow.as_deref().unwrap();
    if d.serial.is_empty() || d.serial != allow {
        return Err(format!("the USB disk's serial is {:?}, the allow-listed one {allow:?}; writing nothing", d.serial));
    }
    if !d.removable {
        return Err(format!("{} does not report itself removable; writing nothing", d.name));
    }
    if !(8_000_000_000..=256_000_000_000).contains(&d.bytes) {
        return Err(format!("{} has {} bytes, outside 8-256 GB; writing nothing", d.name, d.bytes));
    }
    let dev = format!("/dev/{}", d.name);
    let mut layout = String::new();
    partitions(&dev, &mut layout);
    let _ = writeln!(log, "before:\n{layout}");
    // Anathema's stick, or one this mode already made (BIOSUPDATE, the lab's FreeDOS disk FDLAB)
    let l = layout.to_ascii_lowercase();
    if !(l.contains("anathema") || l.contains("biosupdate") || l.contains("fdlab")) {
        return Err(format!("{} shows no Anathema/BIOSUPDATE/FDLAB partition or label; writing nothing", d.name));
    }
    wipe_tables_on(m, ds, log, true)?;
    write_image(srv, m, ds, log)?;
    if let Some((h, size, name)) = m.tail.as_ref() {
        let tail = net::get(srv, &format!("/imager/files/{name}"), None)?;
        if tail.len() as u64 != *size || &sha512(&tail) != h {
            return Err("tail from the server does not match the manifest".into());
        }
        if disk_serial(&d.name) != allow || d.bytes != m.disk_bytes {
            return Err("serial or size changed under us; tail not written".into());
        }
        let off = d.bytes - size;
        let f = fs::OpenOptions::new().read(true).write(true).open(&dev).map_err(|e| format!("{dev}: {e}"))?;
        f.write_all_at(&tail, off).map_err(|e| format!("write tail at {off}: {e}"))?;
        f.sync_all().map_err(|e| format!("sync: {e}"))?;
        drop(f);
        sys::drop_caches();
        let mut back = vec![0u8; *size as usize];
        fs::File::open(&dev).and_then(|f| f.read_exact_at(&mut back, off)).map_err(|e| format!("verify tail: {e}"))?;
        if &sha512(&back) != h {
            return Err("VERIFY FAILED: tail on disk differs".into());
        }
        let _ = writeln!(log, "tail: {size} bytes at {off} written and read back");
    }
    let mut after = String::new();
    partitions(&dev, &mut after);
    let _ = writeln!(log, "after:\n{after}");
    Ok(())
}

/// Zeroes the first and last MiB of the one allow-listed disk and reads both back.
fn wipe_tables(m: &Manifest, ds: &[Disk], log: &mut String) -> Result<(), String> {
    wipe_tables_on(m, ds, log, false)
}

/// `removable_ok`: biosdisk's target is a USB stick, which is removable by nature; wipe mode never allows one.
fn wipe_tables_on(m: &Manifest, ds: &[Disk], log: &mut String, removable_ok: bool) -> Result<(), String> {
    let allow = m.allow.as_deref().unwrap();
    let hits: Vec<&Disk> = ds.iter().filter(|d| !d.serial.is_empty() && d.serial == allow).collect();
    if hits.len() != 1 {
        return Err(format!("{} disks have the allow-listed serial {:?}; wiping nothing", hits.len(), allow));
    }
    let d = hits[0];
    if d.bytes != m.disk_bytes {
        return Err(format!("{} has {} bytes, the manifest says {}; wiping nothing", d.name, d.bytes, m.disk_bytes));
    }
    if d.removable && !removable_ok {
        return Err(format!("{} is removable; wiping nothing", d.name));
    }
    // the serial once more, right before the only open for writing in this mode
    if disk_serial(&d.name) != allow {
        return Err("serial changed under us; wiping nothing".into());
    }
    let dev = format!("/dev/{}", d.name);
    let f = fs::OpenOptions::new().read(true).write(true).open(&dev).map_err(|e| format!("{dev}: {e}"))?;
    let _ = writeln!(log, "target {} serial {:?} model {:?} {} bytes", dev, d.serial, d.model, d.bytes);
    let zero = vec![0u8; WIPE_SPAN as usize];
    let spans = [0, d.bytes - WIPE_SPAN];
    for off in spans {
        f.write_all_at(&zero, off).map_err(|e| format!("write {dev} at {off}: {e}"))?;
        let _ = writeln!(log, "zeroed {} bytes at {}", WIPE_SPAN, off);
    }
    f.sync_all().map_err(|e| format!("sync: {e}"))?;
    drop(f);
    sys::drop_caches();
    let rf = fs::File::open(&dev).map_err(|e| format!("{dev}: {e}"))?;
    let mut buf = vec![0u8; WIPE_SPAN as usize];
    for off in spans {
        rf.read_exact_at(&mut buf, off).map_err(|e| format!("verify read at {off}: {e}"))?;
        if buf.iter().any(|&b| b != 0) {
            return Err(format!("VERIFY FAILED: {dev} at {off} is not zero after the wipe"));
        }
        let _ = writeln!(log, "verify: {} bytes at {} read back as zero", WIPE_SPAN, off);
    }
    let mut after = String::new();
    partitions(&dev, &mut after);
    let _ = writeln!(log, "after:\n{after}");
    Ok(())
}

/// Ok(true): restart instead of powering off
fn run() -> Result<bool, String> {
    let cmdline = rd("/proc/cmdline");
    let args: HashMap<&str, &str> = cmdline.split_whitespace().filter_map(|a| a.split_once('=')).collect();
    let srv = args.get("xhv.server").ok_or("no xhv.server= on the kernel command line")?.to_string();
    let mods = sys::load_drivers();
    say!("imager: drivers loaded: {}", mods.join(" "));
    let ip = net::dhcp_any(Duration::from_secs(60))?;
    say!("imager: {} on {}; lab server {}", ip.0, ip.1, srv);
    let man = net::get(&srv, "/imager/manifest.txt", None)?;
    let sig = net::get(&srv, "/imager/manifest.sig", None)?;
    let mut pk = [0u8; 32];
    if !unhex(PUBKEY_HEX.trim(), &mut pk) {
        return Err("built-in lab key is not 64 hex digits".into());
    }
    let sig = ed25519_compact::Signature::from_slice(&sig).map_err(|_| "signature is not 64 bytes")?;
    ed25519_compact::PublicKey::new(pk).verify(&man, &sig).map_err(|_| "manifest signature does not match the lab key")?;
    let m = parse_manifest(&String::from_utf8_lossy(&man))?;
    say!("imager: manifest {} signed by the lab key, mode {}", m.id, m.mode);
    if m.mode == "stress" {
        // a thermal test: never looks at a disk
        let g = |k: &str, d: u64| m.stress.iter().find(|x| x.0 == k).map_or(d, |x| x.1);
        let plan = stress::Plan { idle: g("idle", 60), cpu: g("cpu", 900), mem: g("mem", 300), cool: g("cool", 180),
            margin: g("margin", 10) as i64, no_sensor_ok: g("no_sensor_ok", 0) == 1 };
        return stress::run(&srv, &m.id, &plan).map(|_| false);
    }
    if m.mode == "trace" {
        // the trace image never looks at a disk: everything stays in RAM and goes to the lab server
        return trace::run(&srv, &m).map(|_| false);
    }
    settle_disks();
    let (inv, ds) = inventory();
    say!("{}", inv);
    let mut report = format!("xhv-imager report\nid {}\nmode {}\naddress {} on {}\n{}{}", m.id, m.mode, ip.0, ip.1, inv, efi::describe());
    let _ = net::post(&srv, &format!("/report?kind=inventory&id={}", m.id), report.as_bytes());
    let _ = net::post(&srv, &format!("/report?kind=machine&id={}", m.id), sys::machine().as_bytes());
    if m.clock && m.mode == "inventory" {
        let c = clock::report();
        say!("{}", c);
        let _ = net::post(&srv, &format!("/report?kind=clock&id={}", m.id), c.as_bytes());
    }
    if m.mode == "eficlean" {
        let mut log = String::new();
        let r = efi::clean(&mut log);
        let line = r.as_ref().map_or_else(|e| format!("result: FAILED: {e}"), |_| "result: lab EFI variables gone".to_string());
        say!("imager: {}\n{}", line, log);
        let _ = net::post(&srv, &format!("/report?kind=eficlean&id={}", m.id), format!("{log}{line}\n").as_bytes());
        r?;
    }
    if m.mode == "biosdisk" || m.mode == "stick" {
        let mut log = String::new();
        let mut r = biosdisk(&srv, &m, &ds, &mut log);
        if r.is_ok() && m.mode == "stick" {
            let dev = ds.iter().find(|d| Some(d.serial.as_str()) == m.allow.as_deref()).map(|d| format!("/dev/{}", d.name)).unwrap();
            r = efi::boot_stick_once(&dev, m.options.as_deref(), m.load_options.as_deref(), &mut log);
        }
        let line = match &r {
            Ok(()) => format!("result: {} disk written and verified", if m.mode == "stick" { "stick: restarting into it;" } else { "update" }),
            Err(e) => format!("result: FAILED: {e}"),
        };
        say!("imager: {}\n{}", line, log);
        let _ = net::post(&srv, &format!("/report?kind={}&id={}", m.mode, m.id), format!("{log}{line}\n").as_bytes());
        r?;
    }
    if m.mode == "wipe" {
        let mut log = String::new();
        let r = wipe_tables(&m, &ds, &mut log);
        let line = match &r {
            Ok(()) => "result: partition tables wiped and verified".to_string(),
            Err(e) => format!("result: FAILED: {e}"),
        };
        say!("imager: {}\n{}", line, log);
        let _ = net::post(&srv, &format!("/report?kind=wipe&id={}", m.id), format!("{log}{line}\n").as_bytes());
        r?;
    }
    if m.save > 0 {
        // before anything is written: a failure here ends the run with the disk untouched
        save_head(&srv, &m, &ds)?;
        say!("imager: first {} bytes sent to the lab server", m.save);
    }
    if m.mode == "write" {
        let mut log = String::new();
        let r = write_image(&srv, &m, &ds, &mut log);
        let line = match &r {
            Ok(()) => "result: written and verified".to_string(),
            Err(e) => format!("result: FAILED: {e}"),
        };
        say!("imager: {}\n{}", line, log);
        report = format!("{log}{line}\n");
        let _ = net::post(&srv, &format!("/report?kind=write&id={}", m.id), report.as_bytes());
        r?;
    }
    Ok(m.mode == "stick")
}

fn main() {
    sys::early_mounts();
    say!("xhv-imager: lab disk imager (never shipped)");
    let t0 = Instant::now();
    let r = run();
    if let Ok(true) = r {
        say!("imager: done after {:.0} s; restarting into the stick in 5 s", t0.elapsed().as_secs_f64());
        std::thread::sleep(Duration::from_secs(5));
        sys::restart();
    }
    if let Err(e) = r {
        let state = sys::net_state();
        // bring-up: keep the failure on screen (big font from the command line) instead of powering off at once
        say!("\n\n==================== IMAGER STOPPED ====================\n{}\n\n{}\nnothing was written to any disk.\nkeeping this on screen for 10 minutes; Enter powers off now.\n=======================================================", e, state);
        let cmdline = fs::read_to_string("/proc/cmdline").unwrap_or_default();
        if let Some(srv) = cmdline.split_whitespace().find_map(|a| a.strip_prefix("xhv.server=")) {
            let _ = net::post(srv, "/report?kind=error&id=failure", format!("imager stopped: {e}\n{state}").as_bytes());
        }
        sys::hold(600);
    }
    net::arm_wol();
    say!("imager: done after {:.0} s; powering off in 5 s", t0.elapsed().as_secs_f64());
    std::thread::sleep(Duration::from_secs(5));
    sys::power_off();
}
