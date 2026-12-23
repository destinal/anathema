//! The functions of a program through which native Swift code gets at its values: the value witnesses of its own types and
//! its witnesses for protocols of native libraries. A native call of one goes through rt/aot_swhook.c, which turns the
//! values from one architecture's layout into the other's (rt/aot_swlayout.h). Found in the Swift metadata (ABI/Metadata.h).

use crate::macho::{Fixup, Macho};
use std::collections::{BTreeMap, HashSet};

/// The entry word (Program::entry_word) of a door has bit 33 and its number in bits 48..63.
const DOOR: u64 = 1 << 33;
/// Witness numbers below it are the slots of a value witness table, those from it on the lines of aot_swsigs.h.
const SIG: u64 = 16;
/// A function that is several of the slots 0 and 2 to 5.
const COPIES: u64 = 11;
/// Slots 9 and 10 at once, taking the payload out of an enum and putting a case in: a function that does nothing.
const NOTHING: u64 = 12;
/// The address of two different kinds of function (merged code): it stays an ordinary entry.
const MIXED: u64 = u64::MAX;

#[derive(Default)]
pub struct Doors {
    /// function -> (conformance descriptor or 0, kind)
    at: BTreeMap<u64, (u64, u64)>,
    base: u64,
}

impl Doors {
    /// aot_swdoors: {function, conformance} as image offsets, then the kind.
    pub fn table(&self) -> Vec<u64> {
        self.at.iter().flat_map(|(f, (c, k))| [(f - self.base) | c.saturating_sub(self.base) << 32, *k]).collect()
    }
    pub fn len(&self) -> usize {
        self.at.len()
    }
    /// The bits to add to the entry word of the function at `f`.
    pub fn word(&self, f: u64) -> u64 {
        if !self.at.contains_key(&f) {
            return 0;
        }
        DOOR | (self.at.range(..f).count() as u64) << 48
    }
}

fn sigs() -> Vec<&'static str> {
    include_str!("../rt/aot_swsigs.h").lines().filter_map(|l| l.strip_prefix("S(\"")?.split('"').next()).collect()
}

/// The runtime's witnesses for types that the compiler describes with a layout string (compact value witnesses). They are x86
/// code, but read the arm64 compiler's string: link.rs binds a table's slot to the wrapper in aot_swhook.c instead, which
/// converts around the call. The names are (slot, x86 function) there.
pub fn native_witness(name: &str) -> Option<String> {
    let own = name.trim_start_matches('_').strip_prefix("swift_")?;
    let n = own.strip_prefix("cvw_")?;
    include_str!("../rt/aot_swhook.c").contains(&format!("CVW({n},")).then(|| ["_aot", own].join("_"))
}

/// `is_fn`: a function m27aot lifts and that the generic entry stub enters.
pub fn find(m: &Macho, is_fn: impl Fn(u64) -> bool) -> Doors {
    let mut at: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
    if std::env::var_os("M27AOT_NO_SWIFTDOORS").is_some() {
        return Doors::default();
    }
    let mut add = |f: u64, conf: u64, kind: u64| {
        if is_fn(f) {
            let e = at.entry(f).or_insert((conf, kind));
            // One function may be the same witness of many types, or several of the copying and taking ones, which take the
            // same arguments: then the runtime looks up which one it is for the type at hand.
            let copies = |k: u64| k < 6 && k != 1 || k == COPIES;
            let nothing = |k: u64| matches!(k, 9 | 10 | NOTHING);
            if e.1 != kind {
                let k = if copies(e.1) && copies(kind) {
                    COPIES
                } else if nothing(e.1) && nothing(kind) {
                    NOTHING
                } else {
                    MIXED
                };
                if k == MIXED && e.1 != MIXED {
                    eprintln!("m27aot: {f:#x} serves as different witnesses ({}, {kind}), it can't convert values", e.1);
                }
                *e = (0, k);
            } else if e.0 != conf {
                e.0 = 0; // of several conformances
            }
        }
    };
    let rel = |a: u64| m.r32(a).map(|v| a.wrapping_add(v as i32 as i64 as u64)).filter(|t| *t != a);
    let records = |name: &str| -> Vec<u64> {
        let s = m.segs.iter().flat_map(|g| g.sects.iter()).find(|s| s.name == name);
        s.map(|s| (0..s.size / 4).map(|i| s.addr + 4 * i).collect()).unwrap_or_default()
    };
    // Metadata of the program's structs and enums that is laid out in the image: value witness table, kind, descriptor.
    let descs: HashSet<u64> = records("__swift5_types").into_iter().filter_map(rel).collect();
    let mut tables: Vec<u64> = Vec::new();
    for (&a, fx) in &m.fixups {
        let Fixup::Rebase { target, .. } = fx else { continue };
        if !descs.contains(target) || !matches!(m.r64(a - 8), Some(0x200 | 0x201)) {
            continue;
        }
        if let Some(Fixup::Rebase { target: vwt, .. }) = m.fixups.get(&(a - 16)) {
            tables.push(*vwt);
        }
    }
    // The metadata of a generic one is made at run time from a pattern: after the descriptor's seven words come the cache and
    // the pattern, whose fourth word leads to the table.
    for &d in &descs {
        if !matches!(m.r32(d), Some(f) if f & 0x80 != 0 && matches!(f & 31, 17 | 18)) {
            continue;
        }
        let Some(at) = rel(d + 32).map(|p| p + 12) else { continue };
        tables.extend(match m.r32(at) {
            Some(v) if v & 1 != 0 => match m.fixups.get(&at.wrapping_add((v & !1) as i32 as i64 as u64)) {
                Some(Fixup::Rebase { target, .. }) => Some(*target),
                _ => None,
            },
            _ => rel(at),
        });
    }
    for vwt in &tables {
        let enums = m.r32(vwt + 80).is_some_and(|f| f & 0x20_0000 != 0);
        for i in 0..if enums { 11 } else { 8 } {
            let slot = vwt + if i < 8 { 8 * i } else { 24 + 8 * i };
            match m.fixups.get(&slot) {
                Some(Fixup::Rebase { target, .. }) if is_fn(*target) => add(*target, 0, i),
                Some(Fixup::Bind { import, .. }) if native_witness(&m.imports[*import].name).is_some() => {}
                // the type stays as it is then (aot_swhook.c, can_wrap)
                f => eprintln!("m27aot: slot {i} of the value witness table at {vwt:#x} can't convert values: {f:x?}"),
            }
        }
    }
    // Conformances to protocols of other libraries name the requirement of each witness.
    let sigs = sigs();
    for r in records("__swift5_proto") {
        let Some(c) = rel(r) else { continue };
        let Some(flags) = m.r32(c + 12) else { continue };
        if flags & 1 << 16 == 0 || flags >> 24 != 0 {
            continue;
        }
        let mut q = c + 16 + if flags & 1 << 6 != 0 { 4 } else { 0 } + 12 * (flags >> 8 & 0xff) as u64;
        let n = m.r32(q).unwrap_or(0);
        for _ in 0..n {
            q += 4;
            let (req, imp) = (q, q + 4);
            q += 4;
            let Some(v) = m.r32(req).filter(|v| v & 1 != 0) else { continue };
            let got = req.wrapping_add((v & !1) as i32 as i64 as u64);
            let Some(Fixup::Bind { import, .. }) = m.fixups.get(&got) else { continue };
            let name = m.imports[*import].name.trim_start_matches('_');
            if let (Some(k), Some(f)) = (sigs.iter().position(|s| *s == name), rel(imp)) {
                add(f, c, SIG + k as u64);
            }
        }
    }
    at.retain(|_, e| e.1 != MIXED);
    while at.len() > 0xffff {
        at.pop_last();
    }
    Doors { at, base: m.base }
}

#[cfg(test)]
mod tests {
    #[test]
    fn signatures_are_read() {
        let s = super::sigs();
        assert!(s.len() > 15 && s[0] == "$s7SwiftUI4ViewP4body4BodyQzvgTq", "{s:?}");
        let c = include_str!("../rt/aot_swhook.c");
        assert!(c.contains("D_SIG = 16 }") && super::SIG == 16);
    }

    /// A constructor in another runtime object takes another section header: PodcastsPlaybackUI's load commands didn't fit any more.
    #[test]
    fn the_hooks_need_no_constructor() {
        for c in [include_str!("../rt/aot_swhook.c"), include_str!("../rt/aot_swlayout.c")] {
            assert!(!c.contains("((constructor))"));
        }
        assert!(crate::RT_FILES[0] == "aot_swhook.c", "aot_rt.c's weak aot_sw_door would win");
    }
}
