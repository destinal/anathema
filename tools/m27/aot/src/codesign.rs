//! Ad-hoc code signing without Apple tools (the portable path: Linux and Windows/WSL2 hosts).
//!
//! Writes what `codesign -s - -f -i ID --entitlements FILE` writes for a thin x86_64 Mach-O:
//! an LC_CODE_SIGNATURE whose SuperBlob holds a version 0x20400 CodeDirectory (SHA-256, 4 KiB
//! pages, exec-segment fields, special slots for requirements / entitlements / DER entitlements),
//! the requirements set, the XML and DER entitlements blobs and the empty CMS wrapper.
//! Also reads the identifier, entitlements, requirements set and CodeDirectory platform byte out of an existing
//! signature (the arm64e input's). The last two are carried over (owner decisions D3/D4 of the trust-cache work):
//! with Apple's designated requirement (`identifier "x" and anchor apple`) in our signature, keychain ACLs and TCC
//! records made for our build survive a rebuild, and `platform N` requirements see the original's platform (27).
//! Of the requirements set only the designated requirement (type 3) is kept, in a set of its own; other types (host,
//! guest, library, plugin) are reported, not copied: nothing could satisfy them for our ad-hoc code (spec 05 Q4).
//! It is copied only when the caller asks (main.rs: builds with a trust cache).

use crate::macho::{rd32, rd64, LC_CODE_SIGNATURE, LC_SEGMENT_64};

const PAGE: usize = 4096;
const MAGIC_SUPERBLOB: u32 = 0xfade_0cc0;
const MAGIC_CD: u32 = 0xfade_0c02;
const MAGIC_REQS: u32 = 0xfade_0c01;
const MAGIC_ENTS: u32 = 0xfade_7171;
const MAGIC_DER: u32 = 0xfade_7172;
const MAGIC_WRAPPER: u32 = 0xfade_0b01;

// ---------------------------------------------------------------- SHA-256

pub fn sha256_hex(data: &[u8]) -> String {
    sha256(data).iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01,
        0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
        0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
        0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08,
        0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut block = |b: &[u8]| {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    };
    let mut chunks = data.chunks_exact(64);
    for c in &mut chunks {
        block(c);
    }
    let rem = chunks.remainder();
    let mut tail = rem.to_vec();
    tail.push(0x80);
    while tail.len() % 64 != 56 {
        tail.push(0);
    }
    tail.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for c in tail.chunks_exact(64) {
        block(c);
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

// ---------------------------------------------------------------- reading an existing signature

/// What the input's LC_CODE_SIGNATURE carries that the output keeps.
#[derive(Default)]
pub struct Identity {
    pub ident: Option<String>,
    /// the whole XML entitlements blob (magic and length included)
    pub ents_xml: Option<Vec<u8>>,
    /// the whole DER entitlements blob
    pub ents_der: Option<Vec<u8>>,
    /// a requirements set (magic and length included) holding only the original's designated requirement, when the
    /// original's set is well formed and has one
    pub reqs: Option<Vec<u8>>,
    /// the other requirement types the original's set had (not copied)
    pub other_req_types: Vec<u32>,
    /// the CodeDirectory's platform byte (27 on 27.3's system binaries, 0 elsewhere)
    pub platform: u8,
    /// special slot 1 of the SHA-256 CodeDirectory: the hash of the bundle's Info.plist (or of an embedded one)
    pub info_plist: Option<[u8; 32]>,
    /// special slot 3 of the SHA-256 CodeDirectory: the hash of the bundle's _CodeSignature/CodeResources, its seal
    pub resources: Option<[u8; 32]>,
}

/// Special slot `slot` of a SHA-256 CodeDirectory (1 cdInfoSlot, 3 cdResourceDirSlot), when the signature binds one.
/// Err: it says there is one, and it lies outside.
fn special_slot(cd: &[u8], slot: usize) -> Result<Option<[u8; 32]>, String> {
    let short = || "a CodeDirectory is too short".to_string();
    let (hash_off, nspecial) = (be32(cd, 16).ok_or_else(short)? as usize, be32(cd, 24).ok_or_else(short)? as usize);
    if cd.get(36..38).ok_or_else(short)? != [32, 2] || nspecial < slot {
        return Ok(None);
    }
    let h = hash_off.checked_sub(32 * slot).and_then(|at| cd.get(at..at + 32)).ok_or("a CodeDirectory's hashes lie outside it")?;
    Ok(Some(h.try_into().unwrap()).filter(|h| *h != [0; 32]))
}

/// The seal of the bundle whose main program lies at `exe`: `X.app/Contents/_CodeSignature/CodeResources`, or beside the
/// program (a framework's version folder, a flat bundle). None when there is none on this disk.
pub fn code_resources_of(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let dir = exe.parent()?;
    let root = if dir.ends_with("Contents/MacOS") { dir.parent()? } else { dir };
    Some(root.join("_CodeSignature/CodeResources")).filter(|p| p.is_file())
}

/// The seal hash to sign with: the original's, and only while the CodeResources it will lie beside is the one it names.
/// `file` is that file's contents, None when it isn't at hand (nothing to compare with: Apple's own entry stands). An
/// original without a seal gets none. Err: the file is another one; signing its hash would vouch for resources nobody
/// signed, and the original's hash would be wrong, so the caller says so and leaves the seal out.
pub fn seal_to_keep(original: Option<[u8; 32]>, file: Option<&[u8]>) -> Result<Option<[u8; 32]>, String> {
    match (original, file.map(sha256)) {
        (Some(o), Some(f)) if o != f => {
            let hex = |h: &[u8; 32]| h[..8].iter().map(|b| format!("{b:02x}")).collect::<String>();
            Err(format!("its CodeResources is {}.., the original's signature names {}..", hex(&f), hex(&o)))
        }
        (o, _) => Ok(o),
    }
}

/// Has the CodeDirectory a hash (of any size) for special slot `slot`? Err: its hashes lie outside it.
fn has_hash(cd: &[u8], slot: u32) -> Result<bool, String> {
    let short = || "a CodeDirectory is too short".to_string();
    let (hash_off, nspecial) = (be32(cd, 16).ok_or_else(short)? as usize, be32(cd, 24).ok_or_else(short)?);
    if nspecial < slot {
        return Ok(false);
    }
    let size = *cd.get(36).ok_or_else(short)? as usize;
    let h = hash_off.checked_sub(size * slot as usize).and_then(|at| cd.get(at..at + size)).ok_or("a CodeDirectory's hashes lie outside it")?;
    Ok(h.iter().any(|&b| b != 0))
}

fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

/// What a thin Mach-O's embedded signature says; empty when the file has none. Err: it has one that can't be read in full.
/// That must end the translation: what wasn't read would be missing from our signature, and a program without its
/// entitlements runs without its sandbox.
pub fn read_identity(data: &[u8]) -> Result<Identity, String> {
    if data.len() < 32 {
        return Ok(Identity::default());
    }
    let (ncmds, mut off, mut found) = (rd32(data, 16), 32usize, None);
    for _ in 0..ncmds {
        if off + 8 > data.len() {
            return Err("the load commands end outside the file".into());
        }
        let (cmd, sz) = (rd32(data, off), rd32(data, off + 4) as usize);
        if cmd == LC_CODE_SIGNATURE {
            if sz < 16 || off + 16 > data.len() {
                return Err("its load command is too short".into());
            }
            let (o, n) = (rd32(data, off + 8) as usize, rd32(data, off + 12) as usize);
            if found.replace(data.get(o..o + n).ok_or("it lies outside the file")?).is_some() {
                return Err("there are two".into());
            }
        }
        off += sz.max(8);
    }
    found.map_or(Ok(Identity::default()), parse_superblob)
}

fn parse_superblob(sb: &[u8]) -> Result<Identity, String> {
    let mut id = Identity::default();
    if be32(sb, 0) != Some(MAGIC_SUPERBLOB) {
        return Err("it doesn't begin like one".into());
    }
    let sb = be32(sb, 4).and_then(|n| sb.get(..n as usize)).ok_or("it is cut short")?;
    let count = be32(sb, 8).ok_or("it is cut short")? as usize;
    if count > crate::applesig::MOST_BLOBS {
        return Err(format!("it has {count} blobs"));
    }
    let (mut slots, mut hashed) = (vec![], vec![]);
    for i in 0..count {
        let (Some(t), Some(o)) = (be32(sb, 12 + 8 * i), be32(sb, 16 + 8 * i)) else { return Err("its index is cut short".into()) };
        // a slot twice says two things: the kernel takes the first, we took the last
        if slots.contains(&t) {
            return Err(format!("slot {t:#x} is there twice"));
        }
        slots.push(t);
        let o = o as usize;
        let (Some(m), Some(l)) = (be32(sb, o), be32(sb, o + 4)) else { return Err(format!("the blob of slot {t:#x} lies outside it")) };
        let blob = sb.get(o..o + l as usize).filter(|b| b.len() >= 8).ok_or_else(|| format!("the blob of slot {t:#x} lies outside it or is empty"))?;
        if matches!(t, 0 | 5 | 7) && m != [MAGIC_CD, MAGIC_ENTS, MAGIC_DER][(t as usize)/ 3] {
            return Err(format!("the blob of slot {t:#x} is of another kind"));
        }
        // the CodeDirectory, or its SHA-256 alternate (0x1000..) where the first one is SHA-1
        if m == MAGIC_CD {
            id.info_plist = id.info_plist.or(special_slot(blob, 1)?);
            id.resources = id.resources.or(special_slot(blob, 3)?);
            for slot in [5, 7] {
                if has_hash(blob, slot)? {
                    hashed.push(slot);
                }
            }
        }
        match (t, m) {
            (0, _) => {
                id.platform = *blob.get(38).ok_or("its CodeDirectory is too short")?;
                let name = be32(blob, 20).and_then(|io| blob.get(io as usize..)).and_then(|s| s.split(|&c| c == 0).next().filter(|n| n.len() < s.len()));
                id.ident = Some(String::from_utf8_lossy(name.ok_or("its identifier can't be read")?).into_owned());
            }
            // a set that isn't well formed is left out, as `reqs_ok` says: that takes nothing from a program's limits
            (2, MAGIC_REQS) if reqs_ok(blob) => {
                let (dr, others) = designated_only(blob);
                id.reqs = dr;
                id.other_req_types = others;
            }
            (5, _) => id.ents_xml = Some(blob.to_vec()),
            (7, _) => id.ents_der = Some(blob.to_vec()),
            _ => {}
        }
    }
    // the system reads the DER form, ours is made from the XML one
    // an empty XML blob says no more than a missing one; beside a DER blob that says nothing either, nothing is lost
    let nothing = |d: &[u8]| d.len() == 8 || ents_der_blob(b"<plist><dict/></plist>").is_ok_and(|e| e == d);
    if id.ents_der.as_ref().is_some_and(|d| id.ents_xml.as_ref().is_none_or(|x| x.len() == 8 && !nothing(d))) {
        return Err("it has entitlements in the DER form only".into());
    }
    // entitlements that were signed and aren't here, as applesig.rs refuses them too
    if let Some(slot) = hashed.iter().find(|s| !slots.contains(s)) {
        return Err(format!("its CodeDirectory has a hash for slot {slot} and no blob is there"));
    }
    Ok(id)
}

/// A requirements set we are willing to copy: magic, a length that matches, a count whose index fits, and every
/// entry's offset inside the blob. Anything else is dropped (the output gets the empty set, as before).
fn reqs_ok(b: &[u8]) -> bool {
    let (Some(m), Some(l), Some(n)) = (be32(b, 0), be32(b, 4), be32(b, 8)) else { return false };
    if m != MAGIC_REQS || l as usize != b.len() || n > 16 || 12 + 8 * n as usize > b.len() {
        return false;
    }
    (0..n as usize).all(|i| be32(b, 16 + 8 * i).is_some_and(|o| o as usize >= 12 + 8 * n as usize && (o as usize) + 8 <= b.len()))
}

const MAGIC_REQ: u32 = 0xfade_0c00;
const REQ_DESIGNATED: u32 = 3;

/// A requirements set with only `set`'s designated requirement (None if it has none, or that entry is not a
/// requirement blob that fits), and the types of the entries left out.
fn designated_only(set: &[u8]) -> (Option<Vec<u8>>, Vec<u32>) {
    let n = be32(set, 8).unwrap_or(0) as usize;
    let (mut dr, mut others) = (None, vec![]);
    for i in 0..n {
        let (Some(t), Some(o)) = (be32(set, 12 + 8 * i), be32(set, 16 + 8 * i)) else { continue };
        if t != REQ_DESIGNATED {
            others.push(t);
            continue;
        }
        let o = o as usize;
        if let (Some(MAGIC_REQ), Some(l)) = (be32(set, o), be32(set, o + 4)) {
            if let Some(req) = set.get(o..o + l as usize).filter(|r| r.len() >= 12) {
                let mut body = vec![];
                body.extend_from_slice(&1u32.to_be_bytes());
                body.extend_from_slice(&REQ_DESIGNATED.to_be_bytes());
                body.extend_from_slice(&20u32.to_be_bytes());
                body.extend_from_slice(req);
                dr = Some(blob(MAGIC_REQS, &body));
            }
        }
    }
    (dr, others)
}

// ---------------------------------------------------------------- entitlements: XML plist -> DER

#[derive(Debug)]
enum Pv {
    Bool(bool),
    Int(i64),
    Str(String),
    Data(Vec<u8>),
    Arr(Vec<Pv>),
    Dict(Vec<(String, Pv)>),
}

struct PlistParser<'a> {
    s: &'a [u8],
    p: usize,
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

impl<'a> PlistParser<'a> {
    fn skip_ws(&mut self) {
        while self.p < self.s.len() && self.s[self.p].is_ascii_whitespace() {
            self.p += 1;
        }
    }
    /// next `<...>` tag as (name, is_close, is_selfclose), skipping prolog, doctype and comments
    fn tag(&mut self) -> Result<(String, bool, bool), String> {
        loop {
            self.skip_ws();
            if self.s.get(self.p) != Some(&b'<') {
                return Err(format!("plist: expected a tag at {}", self.p));
            }
            let rest = &self.s[self.p..];
            let end = if rest.starts_with(b"<!--") {
                rest.windows(3).position(|w| w == b"-->").map(|e| e + 3)
            } else {
                rest.iter().position(|&c| c == b'>').map(|e| e + 1)
            }
            .ok_or("plist: unterminated tag")?;
            let body = String::from_utf8_lossy(&rest[1..end - 1]).into_owned();
            self.p += end;
            if body.starts_with('?') || body.starts_with('!') {
                continue;
            }
            let close = body.starts_with('/');
            let selfc = body.ends_with('/');
            let name = body.trim_matches('/').split_whitespace().next().unwrap_or("").to_string();
            return Ok((name, close, selfc));
        }
    }
    fn text(&mut self) -> String {
        let st = self.p;
        while self.p < self.s.len() && self.s[self.p] != b'<' {
            self.p += 1;
        }
        unescape(&String::from_utf8_lossy(&self.s[st..self.p]))
    }
    fn value(&mut self, name: &str, selfc: bool) -> Result<Pv, String> {
        match name {
            "true" => Ok(Pv::Bool(true)),
            "false" => Ok(Pv::Bool(false)),
            "string" | "integer" | "data" | "real" | "date" => {
                let t = if selfc { String::new() } else {
                    let t = self.text();
                    self.tag()?; // closing tag
                    t
                };
                match name {
                    "string" => Ok(Pv::Str(t)),
                    "integer" => Ok(Pv::Int(t.trim().parse().map_err(|_| format!("plist: bad integer {t}"))?)),
                    "data" => Ok(Pv::Data(b64(&t)?)),
                    _ => Err(format!("plist: <{name}> not supported in entitlements")),
                }
            }
            "array" => {
                let mut v = vec![];
                if !selfc {
                    loop {
                        let (n, close, sc) = self.tag()?;
                        if close {
                            break;
                        }
                        v.push(self.value(&n, sc)?);
                    }
                }
                Ok(Pv::Arr(v))
            }
            "dict" => {
                let mut v = vec![];
                if !selfc {
                    loop {
                        let (n, close, _) = self.tag()?;
                        if close {
                            break;
                        }
                        if n != "key" {
                            return Err(format!("plist: expected <key>, got <{n}>"));
                        }
                        let k = self.text();
                        self.tag()?;
                        let (vn, _, vsc) = self.tag()?;
                        v.push((k, self.value(&vn, vsc)?));
                    }
                }
                Ok(Pv::Dict(v))
            }
            _ => Err(format!("plist: unsupported <{name}>")),
        }
    }
}

/// Entitlements a program does not get in our build: (signing identifier, key).
///
/// AccessibilityUIServer starts at every login and asks to be the front application, though it has no windows and no menu
/// bar of its own. This key makes WindowServer grant that. When that falls between the check-in of the app loginwindow
/// named as the one to come to the front and the moment it does, launchservicesd drops that app, no application becomes
/// active, and the menu bar stays off the screen until the user clicks one. Without the key the request has no effect.
const LEFT_OUT: &[(&str, &str)] = &[("com.apple.AccessibilityUIServer", "com.apple.private.skylight.unconditional-activation")];

/// `xml` without the entitlements LEFT_OUT names for `ident`, everything else byte for byte; None when there is nothing
/// to take out.
pub fn without_left_out(ident: &str, xml: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let mut out = None;
    for (_, key) in LEFT_OUT.iter().filter(|(i, _)| *i == ident) {
        let now = out.as_deref().unwrap_or(xml);
        if let Some(r) = entry_range(now, key)? {
            out = Some([&now[..r.start], &now[r.end..]].concat());
        }
    }
    Ok(out)
}

use crate::applesig::Signed;

const SHORT_ID: &str = "application-identifier";
const LONG_ID: &str = "com.apple.application-identifier";

/// Has `xml` an `application-identifier` and no `com.apple.application-identifier`?
pub fn lacks_long_id(xml: &[u8]) -> Result<bool, String> {
    Ok(entry_range(xml, SHORT_ID)?.is_some() && entry_range(xml, LONG_ID)?.is_none())
}

/// CHANGES ENTITLEMENTS. `xml` with `com.apple.application-identifier` beside an `application-identifier`, with the same
/// value; None when the program has no short one or has the long one already.
///
/// 27.3's arm64 programs may carry only the short name. On an Apple silicon Mac the libraries answer a question for the long
/// name with it (SecTask, xpc_copy_entitlement_for_token and SecCode all do). Apple's x86_64 libraries, which translated
/// programs run on, say there is none, and MediaServices, Security and about 70 others ask for it: mediaremoted turned its own
/// agent away 200 times a second. Nobody learns more from the second name than on a real Mac.
///
/// Only for Apple's own programs: `original` is what `apples_own` checked, and its value is the one that is copied.
pub fn with_long_id(xml: &[u8], original: &Signed) -> Result<Option<Vec<u8>>, String> {
    let Some(r) = entry_range(xml, SHORT_ID)? else { return Ok(None) };
    if entry_range(xml, LONG_ID)?.is_some() {
        return Ok(None);
    }
    let value = |xml: &[u8], r: std::ops::Range<usize>| -> Result<String, String> {
        let entry = std::str::from_utf8(&xml[r]).map_err(|_| "plist: not UTF-8".to_string())?;
        let v = &entry[entry.find("</key>").ok_or("plist: no </key>")? + "</key>".len()..];
        if v.trim_start().starts_with("<string>") { Ok(v.to_string()) } else { Err(format!("{SHORT_ID} is not a string")) }
    };
    let value = value(xml, r.clone()).and_then(|v| match &original.ents {
        Some(o) if entry_range(o, SHORT_ID)?.map(|r| value(o, r)).transpose()?.as_ref() == Some(&v) && entry_range(o, LONG_ID)?.is_none() => Ok(v),
        _ => Err(format!("{SHORT_ID} is not what Apple signed")),
    })?;
    Ok(Some([&xml[..r.end], format!("<key>{LONG_ID}</key>{value}").as_bytes(), &xml[r.end..]].concat()))
}

/// Is `file` (a thin Mach-O, as Apple shipped it) a program of the system itself? Its signature must hold, up to the Apple
/// Root CA (applesig.rs), and it must say so twice: a platform byte in the CodeDirectory, and a designated requirement that is
/// exactly `identifier "<its own>" and anchor apple`. The answer is what was signed.
pub fn apples_own(file: &[u8]) -> Result<Signed, &'static str> {
    apples_own_by(file, &crate::applesig::APPLE_ROOT)
}

pub fn apples_own_by(file: &[u8], root: &[u8; 32]) -> Result<Signed, &'static str> {
    apples_own_as_read(file, root, read_identity)
}

/// `read` is read_identity; a test puts a reader in its place that makes the mistake the last check is there for.
fn apples_own_as_read(file: &[u8], root: &[u8; 32], read: impl Fn(&[u8]) -> Result<Identity, String>) -> Result<Signed, &'static str> {
    let s = crate::applesig::verify(file, root)?;
    // a set with the one requirement of type 3, then the expression: and, ident <length, padded text>, anchor apple
    let mut want = vec![];
    for v in [6u32, 2, s.ident.len() as u32] {
        want.extend_from_slice(&v.to_be_bytes());
    }
    want.extend_from_slice(s.ident.as_bytes());
    want.resize(want.len().next_multiple_of(4), 0);
    want.extend_from_slice(&3u32.to_be_bytes());
    if s.platform == 0 || be32(&s.reqs, 8) != Some(1) || be32(&s.reqs, 12) != Some(3) || s.reqs.get(32..) != Some(&want[..]) {
        return Err("signed by Apple, but not as a program of the system");
    }
    if !read(file).is_ok_and(|id| read_as_signed(&id, &s)) {
        return Err("its entitlements are read in another way than Apple signed them");
    }
    Ok(s)
}

/// Are the entitlements that go into our signature (`id`) byte for byte those that were checked (`s`)?
fn read_as_signed(id: &Identity, s: &Signed) -> bool {
    id.ents_xml.as_ref().and_then(|x| x.get(8..)) == s.ents.as_deref()
}

/// Where `key` and its value stand in the top dictionary of a property list.
fn entry_range(xml: &[u8], key: &str) -> Result<Option<std::ops::Range<usize>>, String> {
    let mut p = PlistParser { s: xml, p: 0 };
    let (mut n, _, mut selfc) = p.tag()?;
    if n == "plist" {
        (n, _, selfc) = p.tag()?;
    }
    if n != "dict" {
        return Err(format!("plist: expected <dict>, got <{n}>"));
    }
    while !selfc {
        p.skip_ws();
        let start = p.p;
        let (n, close, _) = p.tag()?;
        if close {
            break;
        }
        if n != "key" {
            return Err(format!("plist: expected <key>, got <{n}>"));
        }
        let k = p.text();
        p.tag()?;
        let (vn, _, vsc) = p.tag()?;
        p.value(&vn, vsc)?;
        if k == key {
            return Ok(Some(start..p.p));
        }
    }
    Ok(None)
}

fn b64(s: &str) -> Result<Vec<u8>, String> {
    let mut out = vec![];
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("plist: bad base64".into()),
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

fn der_tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut o = vec![tag];
    let n = body.len();
    if n < 0x80 {
        o.push(n as u8);
    } else {
        let b: Vec<u8> = n.to_be_bytes().iter().copied().skip_while(|&x| x == 0).collect();
        o.push(0x80 | b.len() as u8);
        o.extend_from_slice(&b);
    }
    o.extend_from_slice(body);
    o
}

fn der_int(v: i64) -> Vec<u8> {
    let b = v.to_be_bytes();
    let mut s = 0;
    while s < 7 && ((b[s] == 0 && b[s + 1] & 0x80 == 0) || (b[s] == 0xff && b[s + 1] & 0x80 != 0)) {
        s += 1;
    }
    der_tlv(0x02, &b[s..])
}

fn der_val(v: &Pv) -> Vec<u8> {
    match v {
        Pv::Bool(b) => der_tlv(0x01, &[if *b { 0xff } else { 0 }]),
        Pv::Int(i) => der_int(*i),
        Pv::Str(s) => der_tlv(0x0c, s.as_bytes()),
        Pv::Data(d) => der_tlv(0x04, d),
        Pv::Arr(a) => der_tlv(0x30, &a.iter().flat_map(der_val).collect::<Vec<u8>>()),
        Pv::Dict(d) => der_dict(d),
    }
}

fn der_dict(d: &[(String, Pv)]) -> Vec<u8> {
    // codesign emits the keys sorted (byte order), whatever order the plist has them in
    let mut d: Vec<&(String, Pv)> = d.iter().collect();
    d.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut body = vec![];
    for (k, v) in d {
        let mut pair = der_tlv(0x0c, k.as_bytes());
        pair.extend(der_val(v));
        body.extend(der_tlv(0x30, &pair));
    }
    der_tlv(0xb0, &body)
}

/// The DER entitlements blob (magic 0xfade7172) for an XML entitlements plist.
pub fn ents_der_blob(xml: &[u8]) -> Result<Vec<u8>, String> {
    let mut p = PlistParser { s: xml, p: 0 };
    let (n, _, _) = p.tag()?;
    if n != "plist" {
        return Err("entitlements: not a plist".into());
    }
    let (n, _, sc) = p.tag()?;
    let Pv::Dict(d) = p.value(&n, sc)? else { return Err("entitlements: top level is not a dict".into()) };
    let mut body = der_int(1);
    body.extend(der_dict(&d));
    Ok(blob(MAGIC_DER, &der_tlv(0x70, &body)))
}

/// execSegFlags bits that codesign derives from the entitlements
fn exec_seg_flags(xml: &[u8]) -> u64 {
    let mut p = PlistParser { s: xml, p: 0 };
    let Ok((n, _, _)) = p.tag() else { return 0 };
    if n != "plist" {
        return 0;
    }
    let Ok((n, _, sc)) = p.tag() else { return 0 };
    let Ok(Pv::Dict(d)) = p.value(&n, sc) else { return 0 };
    let mut f = 0;
    for (k, v) in &d {
        if !matches!(v, Pv::Bool(true)) {
            continue;
        }
        // fitted to codesign's output: the hardened-runtime bits (JIT, debugger, ...) are not set without --options runtime
        f |= match k.as_str() {
            "get-task-allow" | "run-unsigned-code" => 0x10,
            "com.apple.private.cs.debugger" => 0x20,
            "com.apple.private.skip-library-validation" => 0x80,
            "com.apple.private.amfi.can-load-cdhash" => 0x100,
            "com.apple.private.amfi.can-execute-cdhash" => 0x200,
            _ => 0,
        };
    }
    f
}

// ---------------------------------------------------------------- writing

fn blob(magic: u32, body: &[u8]) -> Vec<u8> {
    let mut o = magic.to_be_bytes().to_vec();
    o.extend_from_slice(&((body.len() + 8) as u32).to_be_bytes());
    o.extend_from_slice(body);
    o
}

pub struct SignOpts<'a> {
    pub ident: &'a str,
    /// XML entitlements file contents
    pub ents: Option<&'a [u8]>,
    /// ready-made DER blob for `ents` (else generated from the XML)
    pub ents_der: Option<&'a [u8]>,
    /// the Info.plist hash to bind (`Identity::info_plist`: the original's bundle has the same Info.plist). Without it
    /// the program's bundle id is unknown to whoever asks the signature: secinitd then refuses the app sandbox and
    /// libsecinit ends the program before main. None = the embedded __info_plist's, if there is one
    pub info_plist: Option<[u8; 32]>,
    /// the hash of the bundle's CodeResources to bind (`seal_to_keep`): without it the whole bundle counts as modified,
    /// "code has no resources but signature indicates they must be present"
    pub resources: Option<[u8; 32]>,
    /// ld64-style "linker-signed" signature: flags 0x20002, CodeDirectory only, no special slots
    pub linker_signed: bool,
    /// requirements set to embed (a whole blob, as `Identity::reqs`: only a designated requirement); None = the empty set
    pub reqs: Option<&'a [u8]>,
    /// CodeDirectory platform byte (0 = not a platform binary's signature)
    pub platform: u8,
}

fn align(v: usize, a: usize) -> usize {
    (v + a - 1) / a * a
}

/// Sign a thin x86_64 Mach-O image in place of any signature it already has.
pub fn sign(mut buf: Vec<u8>, o: &SignOpts) -> Result<Vec<u8>, String> {
    if buf.len() < 32 || rd32(&buf, 0) != 0xfeedfacf {
        return Err("codesign: not a 64-bit thin Mach-O".into());
    }
    let ncmds = rd32(&buf, 16) as usize;
    let mut sizeofcmds = rd32(&buf, 20) as usize;
    let filetype = rd32(&buf, 12);
    // drop an existing signature (it must be the tail of the file)
    let mut off = 32usize;
    let mut old_sig = None;
    let mut old_sig_bytes: (usize, Vec<u8>) = (0, vec![]);
    let (mut linkedit, mut text, mut first_content) = (None, None, usize::MAX);
    let mut info_plist: Option<(usize, usize)> = None; // __TEXT,__info_plist (file offset, size)
    for _ in 0..ncmds {
        let (cmd, sz) = (rd32(&buf, off), rd32(&buf, off + 4) as usize);
        if cmd == LC_CODE_SIGNATURE {
            old_sig = Some((off, sz, rd32(&buf, off + 8) as usize));
        } else if cmd == LC_SEGMENT_64 {
            let name = &buf[off + 8..off + 24];
            let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(16)];
            if name == b"__LINKEDIT" {
                linkedit = Some(off);
            } else if name == b"__TEXT" {
                text = Some(off);
            }
            for i in 0..rd32(&buf, off + 64) as usize {
                let so = off + 72 + i * 80;
                let (offset, size, ty) = (rd32(&buf, so + 48) as usize, rd64(&buf, so + 40), rd32(&buf, so + 64) & 0xff);
                if &buf[so..so + 13] == b"__info_plist\0" && name == b"__TEXT" && offset > 0 && size > 0 {
                    info_plist = Some((offset, size as usize));
                }
                if offset > 0 && size > 0 && !matches!(ty, 1 | 0xc | 0x12) {
                    first_content = first_content.min(offset);
                }
            }
        }
        off += sz;
    }
    let (linkedit, text) = (linkedit.ok_or("codesign: no __LINKEDIT")?, text.ok_or("codesign: no __TEXT")?);
    if let Some((cmd_off, sz, data_off)) = old_sig {
        if cmd_off + sz != 32 + sizeofcmds {
            return Err("codesign: existing LC_CODE_SIGNATURE is not the last load command".into());
        }
        // codesign writes the new signature over the old one in place and leaves the old bytes
        // past the new SuperBlob, so keep them to come out byte-identical
        old_sig_bytes = (data_off, buf[data_off..].to_vec());
        buf.truncate(data_off);
        for b in &mut buf[cmd_off..cmd_off + sz] {
            *b = 0;
        }
        sizeofcmds -= sz;
        let nc = (ncmds - 1) as u32;
        buf[16..20].copy_from_slice(&nc.to_le_bytes());
        buf[20..24].copy_from_slice(&(sizeofcmds as u32).to_le_bytes());
    }
    let ncmds = rd32(&buf, 16) as usize;
    if 32 + sizeofcmds + 16 > first_content {
        return Err(format!("codesign: no room for LC_CODE_SIGNATURE ({} + 16 > {first_content:#x})", 32 + sizeofcmds));
    }
    let le_fileoff = rd64(&buf, linkedit + 40) as usize;
    let data_off = align(buf.len(), 16);
    buf.resize(data_off, 0);

    // blobs
    let reqs = match o.reqs {
        Some(r) if reqs_ok(r) => r.to_vec(),
        _ => blob(MAGIC_REQS, &[0, 0, 0, 0]),
    };
    let ents_xml = o.ents.map(|e| blob(MAGIC_ENTS, e));
    let ents_der = match (o.ents, o.ents_der) {
        (Some(_), Some(d)) => Some(d.to_vec()),
        (Some(e), None) => Some(ents_der_blob(e)?),
        _ => None,
    };
    let wrapper = blob(MAGIC_WRAPPER, &[]);
    // codesign binds an embedded __TEXT,__info_plist through special slot 1 (cdInfoSlot)
    let info_hash = o.info_plist.or_else(|| info_plist.and_then(|(off, sz)| buf.get(off..off + sz)).map(sha256));
    let nspecial = if o.linker_signed { 0 } else if ents_xml.is_some() { 7 } else if o.resources.is_some() { 3 } else { 2 };
    let mut special: Vec<[u8; 32]> = vec![[0u8; 32]; nspecial];
    if !o.linker_signed {
        // special[k] is slot k+1 (2 requirements, 3 resources, 5 entitlements, 7 DER entitlements)
        special[1] = sha256(&reqs);
        if let Some(h) = info_hash {
            special[0] = h;
        }
        if let Some(h) = o.resources {
            special[2] = h;
        }
        if let (Some(x), Some(d)) = (&ents_xml, &ents_der) {
            special[4] = sha256(x);
            special[6] = sha256(d);
        }
    }
    let ncode = align(data_off, PAGE) / PAGE;
    let ident = o.ident.as_bytes();
    let hash_off = 88 + ident.len() + 1 + nspecial * 32;
    let cd_len = hash_off + ncode * 32;
    let mut blobs: Vec<(u32, Vec<u8>)> = vec![(0, vec![])];
    if !o.linker_signed {
        blobs.push((2, reqs.clone()));
        if let (Some(x), Some(d)) = (&ents_xml, &ents_der) {
            blobs.push((5, x.clone()));
            blobs.push((7, d.clone()));
        }
        blobs.push((0x10000, wrapper));
    }
    let hdr_len = 12 + 8 * blobs.len();
    let sb_len = hdr_len + cd_len + blobs.iter().map(|b| b.1.len()).sum::<usize>();
    // the room codesign reserves for the signature: fitted to its output (150 entitlement sets)
    let sig_size = if o.linker_signed { align(sb_len, 8) } else { ((sb_len + 7) & !15) + 16 };
    let total = data_off + sig_size;

    // load command + LINKEDIT sizes, as codesign leaves them
    let at = 32 + sizeofcmds;
    buf.resize(total, 0);
    for (i, v) in [LC_CODE_SIGNATURE, 16, data_off as u32, sig_size as u32].iter().enumerate() {
        buf[at + i * 4..at + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    buf[16..20].copy_from_slice(&((ncmds + 1) as u32).to_le_bytes());
    buf[20..24].copy_from_slice(&((sizeofcmds + 16) as u32).to_le_bytes());
    let le_filesize = total - le_fileoff;
    buf[linkedit + 48..linkedit + 56].copy_from_slice(&(le_filesize as u64).to_le_bytes());
    let vmsize = align(le_filesize, 0x4000) as u64;
    // codesign resets vmsize to fit, shrinking it too when a bigger (CMS) signature was replaced
    buf[linkedit + 32..linkedit + 40].copy_from_slice(&vmsize.to_le_bytes());

    // CodeDirectory
    let mut cd = Vec::with_capacity(cd_len);
    let flags: u32 = if o.linker_signed { 0x20002 } else { 0x2 };
    let be = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_be_bytes());
    be(&mut cd, MAGIC_CD);
    be(&mut cd, cd_len as u32);
    be(&mut cd, 0x20400);
    be(&mut cd, flags);
    be(&mut cd, hash_off as u32);
    be(&mut cd, 88);
    be(&mut cd, nspecial as u32);
    be(&mut cd, ncode as u32);
    be(&mut cd, data_off as u32);
    // hashSize, SHA-256, platform, 4 KiB pages; a linker signature never claims a platform
    cd.extend_from_slice(&[32, 2, if o.linker_signed { 0 } else { o.platform }, 12]);
    cd.extend_from_slice(&[0; 16]); // spare2, scatter, team, spare3
    cd.extend_from_slice(&0u64.to_be_bytes()); // codeLimit64
    let (tfo, tfs) = (rd64(&buf, text + 40), rd64(&buf, text + 48));
    let mut esf: u64 = if filetype == 2 { 1 } else { 0 };
    if let Some(e) = o.ents {
        esf |= exec_seg_flags(e);
    }
    cd.extend_from_slice(&tfo.to_be_bytes());
    cd.extend_from_slice(&tfs.to_be_bytes());
    cd.extend_from_slice(&esf.to_be_bytes());
    cd.extend_from_slice(ident);
    cd.push(0);
    for h in special.iter().rev() {
        cd.extend_from_slice(h);
    }
    debug_assert_eq!(cd.len(), hash_off);
    for p in 0..ncode {
        cd.extend_from_slice(&sha256(&buf[p * PAGE..((p + 1) * PAGE).min(data_off)]));
    }
    blobs[0].1 = cd;

    // SuperBlob
    let mut sb = Vec::with_capacity(sig_size);
    be(&mut sb, MAGIC_SUPERBLOB);
    be(&mut sb, sb_len as u32);
    be(&mut sb, blobs.len() as u32);
    let mut bo = hdr_len;
    for (t, b) in &blobs {
        be(&mut sb, *t);
        be(&mut sb, bo as u32);
        bo += b.len();
    }
    for (_, b) in &blobs {
        sb.extend_from_slice(b);
    }
    buf[data_off..data_off + sb.len()].copy_from_slice(&sb);
    if old_sig_bytes.0 == data_off {
        let tail = data_off + sb.len()..total;
        let src = &old_sig_bytes.1;
        for i in tail {
            if let Some(&b) = src.get(i - data_off) {
                buf[i] = b;
            }
        }
    }
    Ok(buf)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn read_identity(f: &[u8]) -> Identity {
        super::read_identity(f).unwrap()
    }

    /// A thin x86_64 MH_EXECUTE: __TEXT (one __text section at 0x1000) and __LINKEDIT at 0x2000, unsigned.
    pub(crate) fn tiny_macho() -> Vec<u8> {
        let mut b = vec![0u8; 0x2100];
        let w32 = |b: &mut Vec<u8>, o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        let w64 = |b: &mut Vec<u8>, o: usize, v: u64| b[o..o + 8].copy_from_slice(&v.to_le_bytes());
        w32(&mut b, 0, 0xfeedfacf);
        w32(&mut b, 4, 0x0100_0007);
        w32(&mut b, 8, 3);
        w32(&mut b, 12, 2);
        w32(&mut b, 16, 2);
        w32(&mut b, 20, 72 + 80 + 72);
        let t = 32;
        w32(&mut b, t, LC_SEGMENT_64);
        w32(&mut b, t + 4, 72 + 80);
        b[t + 8..t + 14].copy_from_slice(b"__TEXT");
        w64(&mut b, t + 24, 0x1_0000_0000);
        w64(&mut b, t + 32, 0x2000);
        w64(&mut b, t + 40, 0);
        w64(&mut b, t + 48, 0x2000);
        w32(&mut b, t + 64, 1);
        let sct = t + 72;
        b[sct..sct + 6].copy_from_slice(b"__text");
        b[sct + 16..sct + 22].copy_from_slice(b"__TEXT");
        w64(&mut b, sct + 32, 0x1_0000_1000);
        w64(&mut b, sct + 40, 0x10);
        w32(&mut b, sct + 48, 0x1000);
        let l = sct + 80;
        w32(&mut b, l, LC_SEGMENT_64);
        w32(&mut b, l + 4, 72);
        b[l + 8..l + 18].copy_from_slice(b"__LINKEDIT");
        w64(&mut b, l + 24, 0x1_0000_2000);
        w64(&mut b, l + 32, 0x1000);
        w64(&mut b, l + 40, 0x2000);
        w64(&mut b, l + 48, 0x100);
        for (i, x) in b[0x1000..0x1010].iter_mut().enumerate() {
            *x = 0xc3 - i as u8;
        }
        b
    }

    pub(crate) fn opts<'a>(reqs: Option<&'a [u8]>, platform: u8) -> SignOpts<'a> {
        SignOpts { ident: "com.apple.airport.airportd", ents: None, ents_der: None, info_plist: None, resources: None, linker_signed: false, reqs, platform }
    }

    /// (special slot hashes, slot 2 blob, platform byte) of a signed image's CodeDirectory
    fn parts(img: &[u8]) -> (Vec<[u8; 32]>, Vec<u8>, u8) {
        let id = read_identity(img);
        let off = (32..32 + rd32(img, 20) as usize).step_by(1).find(|&o| rd32(img, o) == LC_CODE_SIGNATURE).unwrap();
        let sb = &img[rd32(img, off + 8) as usize..];
        let cdo = be32(sb, 16).unwrap() as usize;
        let cd = &sb[cdo..];
        let (hash_off, nspecial) = (be32(cd, 16).unwrap() as usize, be32(cd, 24).unwrap() as usize);
        let slots = (1..=nspecial).map(|k| cd[hash_off - 32 * k..hash_off - 32 * (k - 1)].try_into().unwrap()).collect();
        let _ = id;
        // slot 2 as stored (the superblob's second index entry is the requirements set)
        assert_eq!(be32(sb, 20), Some(2));
        let ro = be32(sb, 24).unwrap() as usize;
        let reqs = sb[ro..ro + be32(sb, ro + 4).unwrap() as usize].to_vec();
        (slots, reqs, cd[38])
    }

    // `identifier "com.apple.airport.airportd" and anchor apple` as a requirements set with one DR (type 3): the
    // bytes are ours (built from the published blob layout), what matters is that they travel unchanged
    pub(crate) fn apple_dr() -> Vec<u8> {
        let mut expr = vec![];
        for v in [6u32, 2, 26] {
            expr.extend_from_slice(&v.to_be_bytes()); // and, ident, len
        }
        expr.extend_from_slice(b"com.apple.airport.airportd  ");
        expr.extend_from_slice(&3u32.to_be_bytes()); // anchor apple
        let mut req = 0xfade0c00u32.to_be_bytes().to_vec();
        req.extend_from_slice(&((12 + expr.len()) as u32).to_be_bytes());
        req.extend_from_slice(&1u32.to_be_bytes());
        req.extend(expr);
        let mut set = MAGIC_REQS.to_be_bytes().to_vec();
        set.extend_from_slice(&((20 + req.len()) as u32).to_be_bytes());
        set.extend_from_slice(&1u32.to_be_bytes());
        set.extend_from_slice(&3u32.to_be_bytes());
        set.extend_from_slice(&20u32.to_be_bytes());
        set.extend(req);
        set
    }

    #[test]
    fn designated_requirement_and_platform_are_copied() {
        let dr = apple_dr();
        assert!(reqs_ok(&dr));
        let out = sign(tiny_macho(), &opts(Some(&dr), 27)).unwrap();
        let (slots, reqs, platform) = parts(&out);
        assert_eq!(reqs, dr, "slot 2 holds the original's requirements set byte for byte");
        assert_eq!(slots[1], sha256(&dr), "special slot 2 hashes the copied set");
        assert_eq!(platform, 27);
        // and they survive a second signing that takes them from the first (`--sign` in place)
        let id = read_identity(&out);
        assert_eq!(id.platform, 27);
        let again = sign(out.clone(), &opts(id.reqs.as_deref(), id.platform)).unwrap();
        assert_eq!(again, out);
    }

    #[test]
    fn without_an_original_the_signature_is_as_before() {
        let out = sign(tiny_macho(), &opts(None, 0)).unwrap();
        let (slots, reqs, platform) = parts(&out);
        let empty = blob(MAGIC_REQS, &[0, 0, 0, 0]);
        assert_eq!((reqs, platform), (empty.clone(), 0));
        assert_eq!(slots[1], sha256(&empty));
    }

    #[test]
    fn a_malformed_requirements_set_is_not_copied() {
        let mut bad = apple_dr();
        bad[19] = 0xf0; // the DR's offset points past the end
        assert!(!reqs_ok(&bad));
        let mut short = apple_dr();
        short.truncate(30); // length field no longer matches
        assert!(!reqs_ok(&short));
        let out = sign(tiny_macho(), &opts(Some(&bad), 27)).unwrap();
        assert_eq!(parts(&out).1, blob(MAGIC_REQS, &[0, 0, 0, 0]));
    }

    /// a set with a library requirement (type 4) before the DR: only the DR is kept, the other type is reported
    #[test]
    fn only_the_designated_requirement_is_kept() {
        let dr = apple_dr();
        let req = &dr[20..]; // the DR's requirement blob
        let lib = [0xfa, 0xde, 0x0c, 0x00, 0, 0, 0, 16, 0, 0, 0, 1, 0, 0, 0, 1]; // `always`
        let mut set = MAGIC_REQS.to_be_bytes().to_vec();
        set.extend_from_slice(&((28 + lib.len() + req.len()) as u32).to_be_bytes());
        set.extend_from_slice(&2u32.to_be_bytes());
        for (t, o) in [(4u32, 28u32), (3, 28 + lib.len() as u32)] {
            set.extend_from_slice(&t.to_be_bytes());
            set.extend_from_slice(&o.to_be_bytes());
        }
        set.extend_from_slice(&lib);
        set.extend_from_slice(req);
        assert!(reqs_ok(&set));
        assert_eq!(designated_only(&set), (Some(dr.clone()), vec![4]));
        // read from a signature that carries the whole set
        let signed = sign(tiny_macho(), &opts(Some(&set), 27)).unwrap();
        let id = read_identity(&signed);
        assert_eq!((id.reqs, id.other_req_types), (Some(dr), vec![4]));
        // no DR at all: nothing to copy
        assert_eq!(designated_only(&blob(MAGIC_REQS, &[0, 0, 0, 0])), (None, vec![]));
    }

    #[test]
    fn a_linker_signature_claims_no_platform() {
        let o = SignOpts { linker_signed: true, ..opts(Some(&[]), 27) };
        let out = sign(tiny_macho(), &o).unwrap();
        let off = 32 + rd32(&out, 20) as usize - 16;
        let sb = &out[rd32(&out, off + 8) as usize..];
        assert_eq!(sb[be32(sb, 16).unwrap() as usize + 38], 0);
    }

    /// The Info.plist binding survives a translation (the original's signature gives the hash) and a second signing.
    #[test]
    fn info_plist_slot_is_kept() {
        // a thin x86_64 image: header, __TEXT with no sections, an empty __LINKEDIT at the end
        let seg = |name: &[u8], off: u64, size: u64| {
            let mut c = vec![];
            for v in [0x19u32, 72] {
                c.extend_from_slice(&v.to_le_bytes());
            }
            let mut n = name.to_vec();
            n.resize(16, 0);
            c.extend(n);
            for v in [off, 0x1000u64, off, size] {
                c.extend_from_slice(&v.to_le_bytes());
            }
            c.extend_from_slice(&[0; 16]);
            c
        };
        let mut img = vec![];
        for v in [0xfeed_facfu32, 0x0100_0007, 3, 2, 2, 144, 0, 0] {
            img.extend_from_slice(&v.to_le_bytes());
        }
        img.extend(seg(b"__TEXT", 0, 0x1000));
        img.extend(seg(b"__LINKEDIT", 0x1000, 0x10));
        img.resize(0x1010, 0);
        let o = |info_plist| super::SignOpts { ident: "com.example.app", ents: None, ents_der: None, info_plist, resources: None, linker_signed: false, reqs: None, platform: 0 };
        let h = super::sha256(b"the bundle's Info.plist");
        let signed = super::sign(img.clone(), &o(Some(h))).unwrap();
        let id = read_identity(&signed);
        assert_eq!((id.ident.as_deref(), id.info_plist), (Some("com.example.app"), Some(h)));
        let again = super::sign(signed.clone(), &o(id.info_plist)).unwrap();
        assert_eq!(read_identity(&again).info_plist, Some(h));
        assert_eq!(read_identity(&super::sign(img, &o(None)).unwrap()).info_plist, None);
    }

    /// The bundle's seal (slot 3) comes back out of the signature it went into, with and without entitlements, and moves
    /// no other slot; without one the signature is byte for byte what it was before seals were kept.
    #[test]
    fn the_seal_is_kept_and_none_is_made_up() {
        let seal = super::sha256(b"the bundle's CodeResources");
        let info = super::sha256(b"the bundle's Info.plist");
        let ents = br#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>com.apple.x</key><true/></dict></plist>"#;
        for ents in [None, Some(&ents[..])] {
            let o = |resources| SignOpts { ents, info_plist: Some(info), resources, ..opts(None, 27) };
            let with = super::sign(tiny_macho(), &o(Some(seal))).unwrap();
            let id = read_identity(&with);
            assert_eq!((id.resources, id.info_plist, id.platform), (Some(seal), Some(info), 27));
            let without = super::sign(tiny_macho(), &o(None)).unwrap();
            assert_eq!(read_identity(&without).resources, None);
            let ((a, ra, _), (b, rb, _)) = (parts(&with), parts(&without));
            assert_eq!((a.len(), b.len()), if ents.is_some() { (7, 7) } else { (3, 2) });
            assert_eq!(ra, rb);
            for (k, h) in b.iter().enumerate().filter(|(k, _)| *k != 2) {
                assert_eq!(a[k], *h, "slot {}", k + 1);
            }
        }
        // a linker signature has no special slots at all
        let l = super::sign(tiny_macho(), &SignOpts { resources: Some(seal), linker_signed: true, ..opts(None, 0) }).unwrap();
        assert_eq!(read_identity(&l).resources, None);
    }

    #[test]
    fn the_seal_is_checked_against_the_file() {
        let (seal, file) = (super::sha256(b"resources"), &b"resources"[..]);
        assert_eq!(super::seal_to_keep(Some(seal), Some(file)), Ok(Some(seal)));
        assert_eq!(super::seal_to_keep(Some(seal), None), Ok(Some(seal)), "not at hand: Apple's own entry");
        assert_eq!(super::seal_to_keep(None, Some(file)), Ok(None), "the original had none");
        assert!(super::seal_to_keep(Some(seal), Some(b"changed")).is_err());
    }

    #[test]
    fn the_long_application_identifier_is_added_beside_the_short_one() {
        let doc = |mid: &str| format!("<?xml version=\"1.0\"?><!DOCTYPE plist><plist version=\"1.0\"><dict><key>a</key><true/>{mid}<key>z</key><dict><key>application-identifier</key><string>no</string></dict></dict></plist>");
        let by_apple = |mid: &str| super::Signed { ident: "com.apple.x".into(), platform: 27, ents: Some(doc(mid).into_bytes()), reqs: vec![] };
        let short = "<key>application-identifier</key>\n\t<string>com.apple.x &amp; y</string>";
        let long = "<key>com.apple.application-identifier</key>\n\t<string>com.apple.x &amp; y</string>";
        let both = doc(&format!("{short}{long}"));
        assert_eq!(super::with_long_id(doc(short).as_bytes(), &by_apple(short)).unwrap().unwrap(), both.as_bytes());
        // both there, in either order and with another value; only the long one; none (the one further down isn't the program's)
        let other = "<key>com.apple.application-identifier</key><string>TEAM.other</string>";
        for d in [format!("{short}{long}"), format!("{other}{short}"), other.into(), String::new()] {
            assert!(super::with_long_id(doc(&d).as_bytes(), &by_apple(&d)).unwrap().is_none(), "{d}");
        }
        let flag = "<key>application-identifier</key><true/>";
        assert!(super::with_long_id(doc(flag).as_bytes(), &by_apple(flag)).is_err());
        // the entitlements to sign with say something else than what Apple signed: nothing is made up
        for signed in ["<key>application-identifier</key>\n\t<string>com.apple.z</string>".to_string(), String::new(), format!("{short}{other}")] {
            assert!(super::with_long_id(doc(short).as_bytes(), &by_apple(&signed)).is_err(), "{signed}");
        }
        assert!(super::with_long_id(doc(short).as_bytes(), &super::Signed { ents: None, ..by_apple(short) }).is_err());
    }

    /// The files of tests/applesig (make.py) are signed by a root of their own. `at` finds the last place of some bytes.
    #[test]
    fn only_programs_apple_signed_for_the_system_count_as_its_own() {
        let good = include_bytes!("../tests/applesig/system.bin").to_vec();
        let root = include_bytes!("../tests/applesig/root.sha256");
        let own = |f: &[u8]| super::apples_own_by(f, root).map(|s| s.ident);
        let at = |f: &[u8], what: &[u8]| f.windows(what.len()).rposition(|w| w == what).unwrap();
        let s = super::apples_own_by(&good, root).unwrap();
        assert_eq!((s.ident.as_str(), s.platform), ("com.apple.test.program", 27));
        assert_eq!(super::with_long_id(s.ents.as_ref().unwrap(), &s).unwrap().unwrap().windows(32).filter(|w| w == b"com.apple.application-identifier").count(), 1);
        // everything in it is as Apple does it, but the root isn't Apple's
        assert_eq!(super::apples_own(&good), Err("not from the Apple Root CA"));
        assert_eq!(own(include_bytes!("../tests/applesig/developer.bin")), Err("not from Apple's own code signing authority"));
        let changed = |o: usize| { let mut f = good.clone(); f[o] ^= 1; own(&f) };
        assert_eq!(changed(4999), Err("a page was changed after it was signed"));
        assert_eq!(changed(100), Err("a page was changed after it was signed"));
        assert_eq!(changed(at(&good, b"<string>com.apple.test") + 9), Err("requirements or entitlements were changed after they were signed"));
        // the CodeDirectory: the platform byte, and the hash of a page together with the page
        let cd = 5000 + at(&good[5000..], &[0xfa, 0xde, 0x0c, 0x02]);
        assert_eq!(changed(cd + 38), Err("the signature is for another CodeDirectory"));
        let mut f = good.clone();
        f[4999] ^= 1;
        let (old, new) = (sha256(&good[4096..5000]), sha256(&f[4096..5000]));
        let o = at(&f, &old);
        f[o..o + 32].copy_from_slice(&new);
        assert_eq!(own(&f), Err("the signature is for another CodeDirectory"));
        // and the digest in the signature with it: now the signer's key doesn't fit
        let len = be32(&f, cd + 4).unwrap() as usize;
        let (old, new) = (sha256(&good[cd..cd + len]), sha256(&f[cd..cd + len]));
        let o = at(&f, &old);
        f[o..o + 32].copy_from_slice(&new);
        assert_eq!(own(&f), Err("the signature doesn't match the signer's certificate"));
        // no byte of the signature may make it panic, or change what is signed
        for o in (5000..good.len()).step_by(61) {
            let mut f = good.clone();
            f[o] ^= 0x41;
            if let Ok(t) = super::apples_own_by(&f, root) {
                assert_eq!(t, s, "byte {o}");
            }
            assert!(super::apples_own_by(&good[..o], root).is_err(), "cut at {o}");
        }
    }

    /// `f` (a file of tests/applesig) with the signature's blobs as `change` leaves them: (slot, blob), in the index's order.
    fn with_blobs(f: &[u8], change: impl Fn(&mut Vec<(u32, Vec<u8>)>)) -> Vec<u8> {
        let (at, size) = (5000, f.len() - 5000);
        let sb = &f[at..];
        let mut v: Vec<(u32, Vec<u8>)> = (0..be32(sb, 8).unwrap() as usize).map(|i| {
            let o = be32(sb, 16 + 8 * i).unwrap() as usize;
            (be32(sb, 12 + 8 * i).unwrap(), sb[o..o + be32(sb, o + 4).unwrap() as usize].to_vec())
        }).collect();
        change(&mut v);
        let (mut index, mut body) = ((v.len() as u32).to_be_bytes().to_vec(), vec![]);
        for (slot, b) in &v {
            index.extend_from_slice(&slot.to_be_bytes());
            index.extend_from_slice(&((12 + 8 * v.len() + body.len()) as u32).to_be_bytes());
            body.extend_from_slice(b);
        }
        let mut sb = blob(MAGIC_SUPERBLOB, &[index, body].concat());
        assert!(sb.len() <= size, "{} bytes don't fit", sb.len());
        sb.resize(size, 0);
        [&f[..at], &sb].concat()
    }

    const ROOT: &[u8; 32] = include_bytes!("../tests/applesig/root.sha256");

    /// What `codesign -s -` leaves: every blob as it was, and no CMS.
    fn ad_hoc(f: &[u8]) -> Vec<u8> {
        with_blobs(f, |v| v.last_mut().unwrap().1 = blob(0xfade_0b01, &[]))
    }

    /// Each of these is signed by the system's authority, and every hash in it fits.
    #[test]
    fn signed_by_apple_is_not_enough() {
        let own = |f: &[u8]| super::apples_own_by(f, ROOT).map(|s| s.ident);
        assert_eq!(own(include_bytes!("../tests/applesig/no-platform.bin")), Err("signed by Apple, but not as a program of the system"));
        assert_eq!(own(include_bytes!("../tests/applesig/generic.bin")), Err("signed by Apple, but not as a program of the system"));
        assert_eq!(own(include_bytes!("../tests/applesig/part.bin")), Err("the CodeDirectory doesn't cover the whole file"));
    }

    /// SHA-1 first and SHA-256 second: the second is believed only when its digest is among the signed attributes.
    #[test]
    fn a_second_code_directory_must_be_signed_too() {
        let own = |f: &[u8]| super::apples_own_by(f, ROOT).map(|s| s.ident);
        let two = include_bytes!("../tests/applesig/two.bin");
        assert_eq!(own(two).as_deref(), Ok("com.apple.test.program"));
        assert_eq!(own(include_bytes!("../tests/applesig/two-unsigned.bin")), Err("the signature is for another CodeDirectory"));
        // somebody else's in its place, and none
        let f = with_blobs(two, |v| v.iter_mut().find(|b| b.0 == 0x1000).unwrap().1[38] ^= 1);
        assert_eq!(own(&f), Err("the signature is for another CodeDirectory"));
        assert_eq!(own(&with_blobs(two, |v| v.retain(|b| b.0 != 0x1000))), Err("no CodeDirectory with SHA-256"));
        // the signed one stays, another one is added behind it
        let good = include_bytes!("../tests/applesig/system.bin");
        let f = with_blobs(good, |v| { let mut cd = v[0].1.clone(); cd[38] = 1; v.push((0x1000, cd)) });
        assert_eq!(super::apples_own_by(&f, ROOT).map(|s| s.platform), Ok(27));
    }

    #[test]
    fn the_der_entitlements_are_checked_like_the_xml_ones() {
        let own = |f: &[u8]| super::apples_own_by(f, ROOT).map(|s| s.ident);
        let refused = Err("requirements or entitlements were changed after they were signed");
        let der = include_bytes!("../tests/applesig/der.bin");
        assert_eq!(own(der).as_deref(), Ok("com.apple.test.program"));
        assert_eq!(own(&with_blobs(der, |v| *v.iter_mut().find(|b| b.0 == 7).unwrap().1.last_mut().unwrap() ^= 1)), refused, "changed");
        assert_eq!(own(&with_blobs(der, |v| v.retain(|b| b.0 != 7))), refused, "taken out");
        let more = read_identity(der).ents_der.unwrap();
        assert_eq!(own(&with_blobs(include_bytes!("../tests/applesig/system.bin"), |v| v.insert(3, (7, more.clone())))), refused, "put in");
    }

    /// The page size is byte 39: a CodeDirectory that ends before it is an error, not a panic.
    #[test]
    fn a_short_code_directory_is_an_error() {
        let good = include_bytes!("../tests/applesig/system.bin");
        for n in [8, 36, 37, 38, 39, 40, 43] {
            let f = with_blobs(good, |v| { v[0].1.truncate(n); v[0].1[4..8].copy_from_slice(&(n as u32).to_be_bytes()) });
            assert!(super::apples_own_by(&f, ROOT).is_err(), "{n} bytes");
        }
    }

    /// One signature, two readers: applesig.rs says whether it holds, read_identity what goes into ours. An index that they
    /// could read differently is refused by both.
    #[test]
    fn an_index_that_can_be_read_two_ways_is_refused() {
        let good = include_bytes!("../tests/applesig/system.bin");
        let mine = blob(MAGIC_ENTS, b"<plist><dict><key>application-identifier</key><string>x</string></dict></plist>");
        let read = |f: &[u8]| super::read_identity(f).map(|id| (id.ident, id.ents_xml, id.reqs, id.platform));
        let filler = |v: &mut Vec<(u32, Vec<u8>)>, n: u32| while (v.len() as u32) < n { v.push((0x200 + v.len() as u32, blob(0xfade_0b02, &[]))) };
        // 64 entries are fine, whatever the others are for
        let f = with_blobs(good, |v| filler(v, 64));
        assert_eq!(super::apples_own_by(&f, ROOT).unwrap().ident, "com.apple.test.program");
        assert_eq!(read(&f), read(good));
        // the 65th, with entitlements nobody signed
        let f = with_blobs(good, |v| { filler(v, 64); v.push((5, mine.clone())) });
        assert_eq!(super::apples_own_by(&f, ROOT), Err("more blobs than a signature has"));
        assert_eq!(read(&f), Err("it has 65 blobs".into()));
        // a slot twice: before the signed one and behind it
        for at in [2, 4] {
            let f = with_blobs(good, |v| v.insert(at, (5, mine.clone())));
            assert_eq!(super::apples_own_by(&f, ROOT), Err("a blob is empty or there twice"));
            assert_eq!(read(&f), Err("slot 0x5 is there twice".into()));
        }
    }

    /// The last word: what is signed anew must be what was checked.
    #[test]
    fn entitlements_other_than_the_checked_ones_are_refused() {
        let good = include_bytes!("../tests/applesig/system.bin");
        let (id, s) = (read_identity(good), crate::applesig::verify(good, ROOT).unwrap());
        assert!(super::read_as_signed(&id, &s));
        let mut other = read_identity(good);
        *other.ents_xml.as_mut().unwrap().last_mut().unwrap() = b' ';
        assert!(!super::read_as_signed(&other, &s));
        other.ents_xml = None;
        assert!(!super::read_as_signed(&other, &s));
        assert!(!super::read_as_signed(&id, &Signed { ents: None, ..s }));
        // and it is asked: with a reader that gets other entitlements out of the same file, the file isn't Apple's own
        let (changed, unread) = (|f: &[u8]| super::read_identity(f).map(|id| Identity { ents_xml: other.ents_xml.clone(), ..id }), |_: &[u8]| Err(String::new()));
        assert!(super::apples_own_as_read(good, ROOT, super::read_identity).is_ok());
        assert_eq!(super::apples_own_as_read(good, ROOT, changed), Err("its entitlements are read in another way than Apple signed them"));
        assert_eq!(super::apples_own_as_read(good, ROOT, unread), Err("its entitlements are read in another way than Apple signed them"));
    }

    /// From the question to the file that is signed: only a program that passes gets the long name.
    #[test]
    fn a_failed_check_means_no_long_identifier() {
        let good = include_bytes!("../tests/applesig/system.bin");
        let out = std::env::temp_dir().join(format!("m27aot-long-id-{}", std::process::id()));
        let signed = |f: &[u8], root: &[u8; 32], keep_reqs: bool| {
            let like = read_identity(f);
            let asked = crate::asked_of_apple(keep_reqs, &like, f, root);
            std::fs::write(&out, tiny_macho()).unwrap();
            crate::rust_sign(out.to_str().unwrap(), "x", None, None, Some(&like), asked, false, keep_reqs, (None, "x")).unwrap();
            let ents = read_identity(&std::fs::read(&out).unwrap()).ents_xml.unwrap();
            assert!(entry_range(&ents[8..], SHORT_ID).unwrap().is_some());
            entry_range(&ents[8..], LONG_ID).unwrap().is_some()
        };
        assert!(signed(good, ROOT, true));
        assert!(!signed(good, ROOT, false), "a user's own translation");
        assert!(!signed(good, &crate::applesig::APPLE_ROOT, true), "not from Apple's root");
        assert!(!signed(&ad_hoc(good), ROOT, true), "signed by nobody");
        assert!(!signed(include_bytes!("../tests/applesig/developer.bin"), ROOT, true), "a developer's");
        assert!(!signed(include_bytes!("../tests/applesig/generic.bin"), ROOT, true), "an app from the store");
        std::fs::remove_file(&out).unwrap();
    }

    /// Signed ad hoc under a name of Apple's, with a platform byte and Apple's requirement: what anybody can write into a file.
    #[test]
    fn a_program_that_only_says_it_is_apples_is_not() {
        let good = include_bytes!("../tests/applesig/system.bin");
        let mut f = good.to_vec();
        let o = 5000 + good[5000..].windows(4).position(|w| w == [0xfa, 0xde, 0x0b, 0x01]).unwrap();
        f[o + 4..o + 8].copy_from_slice(&8u32.to_be_bytes()); // an empty CMS blob, as `codesign -s -` leaves it
        let id = read_identity(&f);
        assert_eq!((id.ident.as_deref(), id.platform, id.reqs.is_some()), (Some("com.apple.test.program"), 27, true));
        assert_eq!(super::apples_own_by(&f, include_bytes!("../tests/applesig/root.sha256")), Err("ad hoc: nobody signed it"));
        assert_eq!(super::apples_own(&f), Err("ad hoc: nobody signed it"));
    }

    #[test]
    fn the_accessibility_server_does_not_get_unconditional_activation() {
        let (id, key) = super::LEFT_OUT[0];
        let doc = |mid: &str| format!("<?xml version=\"1.0\"?><!DOCTYPE plist><plist version=\"1.0\"><dict><key>a</key><array><string>{key}</string></array>{mid}<key>z</key><dict><key>{key}</key><true/></dict></dict></plist>");
        let (with, without) = (doc(&format!("<key>{key}</key><true/>")), doc(""));
        // only the entry itself goes: not the same text as a value or further down
        assert_eq!(super::without_left_out(id, with.as_bytes()).unwrap().unwrap(), without.as_bytes());
        // a second signing (importcheck) finds nothing more to take out
        assert!(super::without_left_out(id, without.as_bytes()).unwrap().is_none());
        // every other program keeps it
        assert!(super::without_left_out("com.apple.dock", with.as_bytes()).unwrap().is_none());
        assert!(super::without_left_out(id, b"<plist version=\"1.0\"><dict/></plist>").unwrap().is_none());
        assert!(super::without_left_out(id, b"<plist version=\"1.0\"><array/></plist>").is_err());
    }

    #[test]
    fn sha256_vectors() {
        let hex = |d: [u8; 32]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let long = vec![b'a'; 1000];
        assert_eq!(hex(sha256(&long)), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
    }
}

#[cfg(test)]
mod blob_tests {
    use super::*;

    /// A signature of these blobs, each in its slot.
    fn superblob(blobs: &[(u32, &[u8])]) -> Vec<u8> {
        let (mut index, mut body) = (vec![], vec![]);
        for (slot, b) in blobs {
            index.extend(slot.to_be_bytes());
            index.extend(((12 + 8 * blobs.len() + body.len()) as u32).to_be_bytes());
            body.extend_from_slice(b);
        }
        blob(MAGIC_SUPERBLOB, &[&(blobs.len() as u32).to_be_bytes()[..], &index, &body].concat())
    }

    fn read(blobs: &[(u32, &[u8])]) -> Result<(), String> {
        parse_superblob(&superblob(blobs)).map(|_| ())
    }

    const SANDBOX: &[u8] = b"<plist version=\"1.0\"><dict><key>com.apple.security.app-sandbox</key><true/></dict></plist>";

    #[test]
    fn an_empty_xml_blob_says_no_more_than_a_missing_one() {
        let (xml, none) = (blob(MAGIC_ENTS, SANDBOX), blob(MAGIC_ENTS, b""));
        let (der, no_der) = (ents_der_blob(SANDBOX).unwrap(), blob(MAGIC_DER, b""));
        let empty_dict = ents_der_blob(b"<plist><dict/></plist>").unwrap();
        let only = Err("it has entitlements in the DER form only".to_string());
        assert_eq!(read(&[(5, &none), (7, &der)]), only);
        assert_eq!(read(&[(7, &der)]), only);
        // without an XML blob at all, even a DER one that says nothing is refused, as it was
        assert_eq!(read(&[(7, &no_der)]), only);
        assert_eq!(read(&[(7, &empty_dict)]), only);
        // nothing is lost here
        for blobs in [&[(5, &none[..])][..], &[(5, &none), (7, &no_der)], &[(5, &none), (7, &empty_dict)], &[(5, &xml), (7, &der)]] {
            assert_eq!(read(blobs), Ok(()));
        }
    }

    #[test]
    fn a_hash_of_entitlements_without_their_blob_is_refused() {
        // a CodeDirectory of seven special slots with one hash set, for SHA-1 and for SHA-256
        let cd = |size: usize, slot: usize| {
            let hashes = 48 + 7 * size;
            let mut b = vec![0u8; hashes - 8];
            let mut put = |at: usize, v: &[u8]| b[at - 8..at - 8 + v.len()].copy_from_slice(v);
            put(16, &(hashes as u32).to_be_bytes()); // hashOffset
            put(20, &44u32.to_be_bytes()); // identOffset
            put(24, &7u32.to_be_bytes()); // nSpecialSlots
            put(36, &[size as u8, if size == 20 { 1 } else { 2 }]);
            put(44, b"x");
            put(hashes - slot * size, &[1]);
            blob(MAGIC_CD, &b)
        };
        let (xml, der) = (blob(MAGIC_ENTS, SANDBOX), ents_der_blob(SANDBOX).unwrap());
        for size in [20, 32] {
            for slot in [5, 7] {
                let without = Err(format!("its CodeDirectory has a hash for slot {slot} and no blob is there"));
                assert_eq!(read(&[(0, &cd(size, slot))]), without);
                // the second CodeDirectory counts like the first
                assert_eq!(read(&[(0, &cd(32, 2)), (0x1000, &cd(size, slot))]), without);
                assert_eq!(read(&[(0, &cd(size, slot)), (5, &xml), (7, &der)]), Ok(()));
            }
        }
    }
}
