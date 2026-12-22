//! Objective-C metadata of the input image: the method lists of its classes, metaclasses and
//! categories give each method IMP's type encoding. x86 code (objc_msgSend in libobjc, AppKit
//! calling an override) enters those IMPs with the SysV convention; where the encoding has
//! structs or many arguments the plain register mapping is wrong, so those entries are
//! marshalled by signature instead.

use crate::macho::{cstr, Macho};
use std::collections::BTreeMap;

fn sects<'a>(m: &'a Macho, name: &'a str) -> impl Iterator<Item = &'a crate::macho::Sect> + 'a {
    m.segs.iter().flat_map(|s| s.sects.iter()).filter(move |s| s.name == name)
}

fn types_at(m: &Macho, a: u64) -> Option<String> {
    let o = m.off_of(a)?;
    let s = cstr(&m.data, o);
    if s.is_empty() { None } else { Some(s) }
}

fn method_list(m: &Macho, ml: u64, out: &mut BTreeMap<u64, String>) {
    if ml == 0 {
        return;
    }
    let (Some(flags), Some(count)) = (m.r32(ml), m.r32(ml + 4)) else { return };
    let entsize = (flags & 0xfffc) as u64;
    let relative = flags & 0x8000_0000 != 0;
    if count > 100_000 || entsize == 0 {
        return;
    }
    for i in 0..count as u64 {
        let e = ml + 8 + i * entsize;
        let (types, imp) = if relative {
            let rel = |f: u64| m.r32(f).map(|v| (f as i64 + v as i32 as i64) as u64);
            (rel(e + 4), rel(e + 8))
        } else {
            (m.ptr_at(e + 8), m.ptr_at(e + 16))
        };
        if let (Some(t), Some(imp)) = (types, imp) {
            if imp == 0 {
                continue;
            }
            if let Some(enc) = types_at(m, t) {
                out.insert(imp, enc);
            }
        }
    }
}

fn class(m: &Macho, cls: u64, out: &mut BTreeMap<u64, String>) {
    let Some(data) = m.ptr_at(cls + 32) else { return };
    let ro = data & !7;
    if let Some(ml) = m.ptr_at(ro + 32) {
        method_list(m, ml, out);
    }
}

/// IMP address -> method type encoding, for every method defined in the image.
pub fn method_types(m: &Macho) -> BTreeMap<u64, String> {
    let mut out = named_method_types(m);
    // Then the lists that no class or category of the image names. A Swift class whose superclass is another
    // module's Swift class (App_Store.ShelfPagingControlsView: AppStoreKit.LegacyClickableView) is not in
    // __objc_classlist: the runtime realizes it through its metadata, and its class_ro_t and method list sit in
    // __objc_data. A generic class's class_ro_t is only in its metadata pattern. Their methods (AppKit overrides
    // like -frame, which x86 callers reach with objc_msgSend_stret) were entered with the plain register mapping:
    // ShelfPagingControlsView's -frame got the result address as self and sent super's -[NSView frame] to it
    // (App Store, SIGSEGV under -[NSView(NSSafeAreas) computedSafeAreaInsets] after Continue).
    for (imp, enc, _) in unnamed_method_lists(m) {
        out.entry(imp).or_insert(enc);
    }
    out
}

/// IMP address -> method type encoding, for the methods of the classes and categories the image lists.
pub fn named_method_types(m: &Macho) -> BTreeMap<u64, String> {
    let mut out = BTreeMap::new();
    for s in sects(m, "__objc_classlist").chain(sects(m, "__objc_nlclslist")) {
        for k in 0..s.size / 8 {
            let Some(c) = m.ptr_at(s.addr + 8 * k) else { continue };
            class(m, c, &mut out);
            if let Some(meta) = m.ptr_at(c) {
                class(m, meta, &mut out);
            }
        }
    }
    for s in sects(m, "__objc_catlist").chain(sects(m, "__objc_nlcatlist")) {
        for k in 0..s.size / 8 {
            let Some(cat) = m.ptr_at(s.addr + 8 * k) else { continue };
            for off in [16, 24] {
                if let Some(ml) = m.ptr_at(cat + off) {
                    method_list(m, ml, &mut out);
                }
            }
        }
    }
    out
}

/// Every method list found by its shape in the sections that hold them, as (IMP, type encoding, selector). A list counts only
/// when its header is one ld64 or the Swift compiler writes and every entry names a selector, a type encoding and code
/// of this image; protocol lists (no IMPs) and the other structures of those sections never pass.
pub fn unnamed_method_lists(m: &Macho) -> Vec<(u64, String, String)> {
    let ranges = |names: &[&str]| -> Vec<(u64, u64)> {
        m.segs.iter().flat_map(|s| s.sects.iter()).filter(|s| names.contains(&s.name.as_str())).map(|s| (s.addr, s.addr + s.size)).collect()
    };
    let methname = ranges(&["__objc_methname"]);
    let methtype = ranges(&["__objc_methtype", "__objc_methname", "__cstring"]);
    let selrefs = ranges(&["__objc_selrefs"]);
    let code: Vec<(u64, u64)> = m
        .segs
        .iter()
        .flat_map(|s| s.sects.iter())
        .filter(|s| s.flags & 0x8000_0400 != 0)
        .map(|s| (s.addr, s.addr + s.size))
        .collect();
    let within = |r: &[(u64, u64)], a: u64| r.iter().any(|&(lo, hi)| a >= lo && a < hi);
    let rel = |f: u64| m.r32(f).map(|v| (f as i64 + v as i32 as i64) as u64);
    let encoding = |a: u64| -> Option<String> {
        if !within(&methtype, a) {
            return None;
        }
        let e = types_at(m, a)?;
        let ok = e.len() < 4096
            && e.bytes().next().is_some_and(|c| b"vc@:#*^{([BCsSiIlLqQfdDbr?NnoORVA<".contains(&c))
            && e.bytes().all(|c| c.is_ascii_alphanumeric() || b"@:#*^{}()[]<>?=_\",.$-+ ".contains(&c));
        ok.then_some(e)
    };
    let mut out = vec![];
    for (lo, hi) in ranges(&["__objc_const", "__objc_methlist", "__objc_data"]) {
        let mut a = lo;
        'next: while a + 8 <= hi {
            let (Some(flags), Some(count)) = (m.r32(a), m.r32(a + 4)) else { break };
            let relative = match flags {
                0x8000_000c => true,
                24 => false,
                _ => {
                    a += 4;
                    continue;
                }
            };
            let entsize = (flags & 0xfffc) as u64;
            if count == 0 || count > 4096 || a + 8 + count as u64 * entsize > hi {
                a += 4;
                continue;
            }
            let mut found = vec![];
            for i in 0..count as u64 {
                let e = a + 8 + i * entsize;
                let (name, types, imp) = if relative {
                    let sr = rel(e).filter(|&r| within(&selrefs, r));
                    (sr.and_then(|r| m.ptr_at(r)), rel(e + 4), rel(e + 8))
                } else {
                    (m.ptr_at(e), m.ptr_at(e + 8), m.ptr_at(e + 16))
                };
                let enc = types.and_then(encoding);
                match (name.filter(|&n| within(&methname, n)), enc, imp.filter(|&f| within(&code, f))) {
                    (Some(n), Some(enc), Some(imp)) => found.push((imp, enc, types_at(m, n).unwrap_or_default())),
                    _ => {
                        a += 4;
                        continue 'next;
                    }
                }
            }
            out.extend(found);
            a += 8 + count as u64 * entsize;
        }
    }
    out
}

/// The signature of the block descriptor at `d` ({reserved 0, size, [copy, dispose,] signature}), if it looks like one:
/// every block's encoding names itself as the first argument, `@?0`.
fn block_signature(m: &Macho, d: u64) -> Option<String> {
    if d & 7 != 0 || m.r64(d)? != 0 || !(32..1 << 16).contains(&m.r64(d + 8)?) {
        return None;
    }
    [16, 32].iter().find_map(|&o| types_at(m, m.ptr_at(d + o)?).filter(|t| t.is_ascii() && t.contains("@?0")))
}

/// Block invoke function -> the block's signature. x86 code calls a block with the SysV convention, like a method: an
/// NSRect argument was read from v0..v3, which held whatever was there (NSImage's drawing handler; TextKit's
/// enumerateLineFragments blocks). A block is {isa, flags, invoke, descriptor, ...}: a global one lies in the data, one on
/// the stack is put together by code that stores the invoke function and the descriptor next to each other.
pub fn block_types(m: &Macho, p: &crate::cfg::Program) -> BTreeMap<u64, String> {
    use crate::decode::{Addr, Insn, LogOp, Mode, SP, ZR};
    let mut out = BTreeMap::new();
    let mut add = |f: u64, d: u64| {
        if p.starts.contains(&f) {
            if let Some(t) = block_signature(m, d) {
                out.insert(f, t);
            }
        }
    };
    for s in m.segs.iter().flat_map(|s| s.sects.iter()).filter(|s| matches!(s.name.as_str(), "__const" | "__data")) {
        for a in (s.addr..(s.addr + s.size).saturating_sub(15)).step_by(8) {
            if let (Some(f), Some(d)) = (m.ptr_at(a), m.ptr_at(a + 8)) {
                add(f, d);
            }
        }
    }
    // The constants each register holds, in address order and without following branches: compilers hoist an address
    // out of a loop at most, and a wrong pair is not a function next to a descriptor.
    let mut r = [0u64; 32];
    let mut stored: BTreeMap<(u8, i64), u64> = BTreeMap::new();
    let mut w = vec![];
    for (&a, (_, ins)) in &p.insns {
        if p.starts.contains(&a) {
            r = [0; 32];
            stored.clear();
        }
        match *ins {
            Insn::Stp { sz: 3, rt, rt2, rn, off, mode: Mode::Offset } if rt < 31 && rt2 < 31 => {
                add(r[rt as usize], r[rt2 as usize]);
                stored.insert((rn, off), r[rt as usize]);
                stored.insert((rn, off + 8), r[rt2 as usize]);
                add(*stored.get(&(rn, off - 8)).unwrap_or(&0), r[rt as usize]);
                add(r[rt2 as usize], *stored.get(&(rn, off + 16)).unwrap_or(&0));
            }
            Insn::St { size: 3, rt, rn, addr: Addr::Imm { off, mode: Mode::Offset } } if rt < 31 => {
                let v = r[rt as usize];
                stored.insert((rn, off), v);
                add(v, *stored.get(&(rn, off + 8)).unwrap_or(&0));
                add(*stored.get(&(rn, off - 8)).unwrap_or(&0), v);
            }
            _ => {}
        }
        let val = match *ins {
            Insn::Adrp { rd, imm } => Some((rd, ((a & !0xfff) as i64 + imm) as u64)),
            Insn::Adr { rd, imm } => Some((rd, (a as i64 + imm) as u64)),
            Insn::AddSubImm { sf: true, sub: false, set: false, rd, rn, imm } if rn != SP && rd != SP && r[rn as usize] != 0 => {
                Some((rd, r[rn as usize] + imm as u64))
            }
            Insn::LogSh { sf: true, op: LogOp::Orr, inv: false, rd, rn: ZR, rm, amt: 0, .. } if rm < 31 => Some((rd, r[rm as usize])),
            _ => None,
        };
        w.clear();
        crate::cfg::writes(ins, &mut w);
        for &d in &w {
            if d < 31 {
                r[d as usize] = 0;
            }
            stored.retain(|k, _| k.0 != d);
        }
        if let Some((d, v)) = val {
            if d < 31 {
                r[d as usize] = v;
            }
        }
        if matches!(ins, Insn::Bl { .. } | Insn::Blr { .. }) {
            r[..19].fill(0);
        }
    }
    out
}

/// Does entering a function of this encoding from SysV need signature-driven marshalling?
/// Structs/unions anywhere, long double, or more arguments than both ABIs keep in registers.
pub fn needs_typed(enc: &str) -> bool {
    if enc.contains('{') || enc.contains('(') || enc.contains('D') {
        return true;
    }
    // count arguments: each type starts after the previous one's frame offset digits
    let mut n = 0;
    let b = enc.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_digit() {
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            n += 1;
            continue;
        }
        if c == b'"' {
            i += 1;
            while i < b.len() && b[i] != b'"' {
                i += 1;
            }
        }
        i += 1;
    }
    // n counts the return's total size plus one offset per argument (self and _cmd included)
    n > 1 + 6
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macho::{Sect, Seg};

    const BASE: u64 = 0x1_0000_0000;
    const RECT: &str = "{CGRect={CGPoint=dd}{CGSize=dd}}16@0:8";
    const INIT: &str = "@48@0:8{CGRect={CGPoint=dd}{CGSize=dd}}16";

    struct Img(Vec<u8>);
    impl Img {
        fn put(&mut self, off: u64, b: &[u8]) {
            self.0[off as usize..off as usize + b.len()].copy_from_slice(b);
        }
        fn u32(&mut self, off: u64, v: u32) {
            self.put(off, &v.to_le_bytes());
        }
        fn u64(&mut self, off: u64, v: u64) {
            self.put(off, &v.to_le_bytes());
        }
        fn rel(&mut self, off: u64, to: u64) {
            self.u32(off, (to as i64 - off as i64) as i32 as u32);
        }
        /// an absolute (24-byte) list of one method
        fn abs_list(&mut self, off: u64, name: u64, types: u64, imp: u64) {
            self.u32(off, 24);
            self.u32(off + 4, 1);
            self.u64(off + 8, BASE + name);
            self.u64(off + 16, BASE + types);
            self.u64(off + 24, if imp == 0 { 0 } else { BASE + imp });
        }
    }

    /// Three functions; a class in __objc_classlist with its own list (-description); a relative list (-frame) and an
    /// absolute one in __objc_data (-initWithFrame:) that no class names, as a Swift generic class's or a Swift class
    /// with another module's superclass are; a protocol's list (no IMP) and a list whose IMP is not code.
    fn image() -> Macho {
        let mut i = Img(vec![0u8; 0x4000]);
        i.put(0x400, b"frame\0initWithFrame:\0description\0");
        let (n_frame, n_init, n_desc) = (0x400, 0x406, 0x415);
        i.put(0x500, format!("{RECT}\0{INIT}\0@16@0:8\0").as_bytes());
        let (t_rect, t_init, t_desc) = (0x500, 0x500 + RECT.len() as u64 + 1, 0x500 + (RECT.len() + INIT.len()) as u64 + 2);
        for (k, n) in [n_frame, n_init, n_desc].iter().enumerate() {
            i.u64(0x600 + 8 * k as u64, BASE + n);
        }
        // __objc_methlist: relative list, -frame at 0x140
        i.u32(0x800, 0x8000_000c);
        i.u32(0x804, 1);
        i.rel(0x808, 0x600);
        i.rel(0x80c, t_rect);
        i.rel(0x810, 0x140);
        // __objc_const
        i.abs_list(0x1000, n_desc, t_desc, 0); // a protocol's
        i.abs_list(0x1800, n_init, t_init, 0x180); // a class_ro_t's list in __objc_data
        i.abs_list(0x1080, n_frame, t_rect, 0x400); // IMP in __objc_methname
        i.abs_list(0x1200, n_desc, t_desc, 0x100);
        i.u64(0x1100 + 32, BASE + 0x1200); // class_ro_t.baseMethods
        i.u64(0x1300 + 32, BASE + 0x1100); // class.data
        i.u64(0x1400, BASE + 0x1300);
        let sect = |name: &str, off: u64, size: u64, flags: u32| Sect {
            seg: "__TEXT".into(),
            name: name.into(),
            addr: BASE + off,
            size,
            offset: off as u32,
            align: 2,
            flags,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
        };
        let sects = vec![
            sect("__text", 0x100, 0x100, 0x8000_0400),
            sect("__objc_methname", 0x400, 0x100, 2),
            sect("__objc_methtype", 0x500, 0x100, 2),
            sect("__objc_selrefs", 0x600, 0x18, 0),
            sect("__objc_methlist", 0x800, 0x20, 0),
            sect("__objc_const", 0x1000, 0x300, 0),
            sect("__objc_classlist", 0x1400, 8, 0),
            sect("__objc_data", 0x1800, 0x100, 0),
        ];
        Macho {
            data: i.0,
            ncmds: 0,
            flags: 0,
            filetype: 2,
            cpusubtype: 0,
            segs: vec![Seg { name: "__TEXT".into(), vmaddr: BASE, vmsize: 0x4000, fileoff: 0, filesize: 0x4000, maxprot: 5, initprot: 5, flags: 0, sects }],
            cmds: vec![],
            entryoff: None,
            func_starts: vec![],
            data_in_code: vec![],
            imports: vec![],
            fixups: BTreeMap::new(),
            syms: vec![],
            indirect: vec![],
            undef_names: vec![],
            exports_trie: None,
            encrypted: false,
            base: BASE,
        }
    }

    #[test]
    fn methods_of_lists_no_class_names_get_their_encoding() {
        let m = image();
        let named = named_method_types(&m);
        assert_eq!(named.into_iter().collect::<Vec<_>>(), [(BASE + 0x100, "@16@0:8".to_string())]);
        let all = method_types(&m);
        // App Store's generic view overrides -frame: x86 calls it with objc_msgSend_stret (result address in rdi)
        assert_eq!(all.get(&(BASE + 0x140)).map(String::as_str), Some(RECT));
        assert_eq!(all.get(&(BASE + 0x180)).map(String::as_str), Some(INIT));
        assert!(needs_typed(&all[&(BASE + 0x140)]) && needs_typed(&all[&(BASE + 0x180)]));
        // the protocol's list and the one pointing outside code add nothing
        assert_eq!(all.len(), 3, "{all:?}");
        let sels: Vec<_> = unnamed_method_lists(&m).into_iter().map(|(_, _, s)| s).collect();
        assert_eq!(sels, ["frame", "description", "initWithFrame:"]);
    }
}
