//! Modules of the system's perl. perl and libperl.dylib still come as x86_64, and so do nearly all of their loadable
//! modules; three (CoreFoundation, Foundation, PerlObjCBridge) are arm64 only. A module is compiled against perl's
//! `struct interpreter`, which differs between the two in one place: `start_env` holds a sigjmp_buf, 196 bytes on arm64
//! and 152 on x86_64, so the struct is 48 bytes larger on arm64 and every field behind `start_env` lies 48 bytes further
//! on. The module hands the struct's size to Perl_xs_handshake (HS_KEY in perl.h, 5.34.1), which ends the program when
//! it isn't its own: "loadable library and perl binaries are mismatched (got handshake key 0xfb80080, needed 0xf880080)".
//!
//! The size in the key is changed only after a look at the whole module: one that reads a field behind `start_env` by
//! its arm64 place would read the wrong one, so it is left as it is, with a warning, and perl goes on refusing it.
use crate::callsites::callee;
use crate::cfg::{writes, Program, Resolved};
use crate::decode::{decode, Addr, Insn, SP};
use crate::macho::Macho;
use std::collections::{BTreeSet, HashMap};

/// sizeof(struct interpreter) in 5.34.1, darwin-thread-multi-2level
const SIZE_ARM: u16 = 0xfb8;
const SIZE_X86: u16 = 0xf88;
/// arm64 offset of `start_env` (intrpvar.h): what lies before it has the same place in both
const START_ENV: i64 = 0x300;
const FP: u8 = 29;

/// What `code`, one function's instructions in order, does with the interpreter: the places of handshake keys, and of
/// accesses that may be to a field at or behind `start_env`. `also`: where a jump goes that a table decides, and
/// the landing pad an exception thrown in a call goes to. `call`:
/// the instruction there calls something; Some(true) = Perl_xs_handshake.
fn look(code: &[(u64, Insn)], entries: &[u64], also: &dyn Fn(u64) -> Vec<u64>, call: &dyn Fn(u64) -> Option<bool>) -> (Vec<u64>, Vec<u64>) {
    let (mut keys, mut behind) = (vec![], vec![]);
    let before = ways_in(code, entries, also);
    for (n, &(a, i)) in code.iter().enumerate() {
        let (base, off) = match i {
            Insn::MovW { rd: 0, imm16: SIZE_ARM, hw: 1, .. } => {
                // the key of a handshake: that is the next call
                if code[n..].iter().find_map(|x| call(x.0)) == Some(true) {
                    keys.push(a);
                }
                continue;
            }
            Insn::Ld { rn, addr: Addr::Imm { off, .. }, .. }
            | Insn::St { rn, addr: Addr::Imm { off, .. }, .. }
            | Insn::VLd { rn, addr: Addr::Imm { off, .. }, .. }
            | Insn::VSt { rn, addr: Addr::Imm { off, .. }, .. }
            | Insn::Ldp { rn, off, .. }
            | Insn::Stp { rn, off, .. }
            | Insn::VLdp { rn, off, .. }
            | Insn::VStp { rn, off, .. } => (rn, off),
            Insn::AddSubImm { sf: true, sub: false, rn, imm, .. } => (rn, imm as i64),
            _ => continue,
        };
        if base == SP || base == FP || !(START_ENV..SIZE_ARM as i64).contains(&off) {
            continue;
        }
        // the low part of an address in the module itself: the register comes from an adrp, on every way here
        if !from_adrp(code, &before, call, n, base) {
            behind.push(a);
        }
    }
    (keys, behind)
}

/// Per instruction, those that may run right before it; `usize::MAX`: it is one of the function's `entries`.
fn ways_in(code: &[(u64, Insn)], entries: &[u64], also: &dyn Fn(u64) -> Vec<u64>) -> Vec<Vec<usize>> {
    let at: HashMap<u64, usize> = code.iter().enumerate().map(|(n, x)| (x.0, n)).collect();
    let mut v: Vec<Vec<usize>> = code.iter().map(|x| if entries.contains(&x.0) { vec![usize::MAX] } else { vec![] }).collect();
    for (n, &(a, i)) in code.iter().enumerate() {
        let mut to = match i {
            Insn::B { off } | Insn::Bcond { off, .. } | Insn::Cbz { off, .. } | Insn::Tbz { off, .. } => vec![(a as i64 + off) as u64],
            Insn::Br { .. } | Insn::Bl { .. } | Insn::Blr { .. } => also(a),
            _ => vec![],
        };
        if !matches!(i, Insn::B { .. } | Insn::Br { .. } | Insn::Ret { .. } | Insn::Eret | Insn::Exc { .. }) {
            to.push(a + 4);
        }
        to.iter().filter_map(|t| at.get(t)).for_each(|&t| v[t].push(n));
    }
    v
}

/// Whether `reg` holds what an adrp put there when instruction `n` runs, whichever way led to it.
fn from_adrp(code: &[(u64, Insn)], before: &[Vec<usize>], call: &dyn Fn(u64) -> Option<bool>, n: usize, reg: u8) -> bool {
    let (mut todo, mut seen) = (vec![n], BTreeSet::new());
    while let Some(n) = todo.pop() {
        if before[n].is_empty() || before[n].contains(&usize::MAX) {
            return false; // the function's start, or a place nothing seen here leads to: the value is somebody else's
        }
        for &b in &before[n] {
            let mut w = vec![];
            writes(&code[b].1, &mut w);
            // a call may leave anything in x0 to x18
            match (w.contains(&reg) || (reg < 19 && call(code[b].0).is_some()), code[b].1) {
                (true, Insn::Adrp { .. }) => {}
                (true, _) => return false,
                (false, _) if seen.insert(b) => todo.push(b),
                _ => {}
            }
        }
    }
    true
}

/// Fits one of Apple's perl modules to the x86_64 perl; `ident` is its signature's name. Some(places changed), or None
/// for any other program: an app that brings an arm64 perl of its own has all of it translated, and that fits as it is.
pub fn apply(ident: Option<&str>, m: &mut Macho) -> Result<Option<usize>, String> {
    let shake = m.imports.iter().position(|i| i.name == "_Perl_xs_handshake");
    let (Some(shake), true) = (shake, ident.is_some_and(|i| i.starts_with("com.apple."))) else { return Ok(None) };
    let p = Program::build(m);
    let (mut keys, mut behind) = (BTreeSet::new(), vec![]);
    for u in &p.units {
        let code: Vec<(u64, Insn)> = u.addrs.iter().map(|a| (*a, p.insns[a].1)).collect();
        let call = |a: u64| matches!(p.insns[&a].1, Insn::Bl { .. } | Insn::Blr { .. }).then(|| callee(&p, a) == Some(shake));
        let also = |a: u64| match (p.resolved.get(&a), p.insns[&a].1) {
            (Some(Resolved::Table(t)), _) => t.clone(),
            (_, Insn::Bl { .. } | Insn::Blr { .. }) => p.eh.site(a).pad.into_iter().collect(),
            _ => vec![],
        };
        let (k, b) = look(&code, &u.entries, &also, &call);
        keys.extend(k);
        behind.extend(b);
    }
    if !behind.is_empty() {
        return Err(format!("may use perl's interpreter behind start_env, which lies elsewhere in the x86_64 perl, at {behind:x?}: not changed, perl will refuse it"));
    }
    if keys.is_empty() {
        return Err("no handshake key of perl 5.34 found: not changed, perl may refuse it".into());
    }
    for a in &keys {
        let at = m.off_of(*a).ok_or("a key outside the file")?;
        let w = with_x86_size(p.insns[a].0);
        m.data[at..at + 4].copy_from_slice(&w.to_le_bytes());
    }
    Ok(Some(keys.len()))
}

/// The movz or movk `w` with the x86_64 size in its immediate.
fn with_x86_size(w: u32) -> u32 {
    let w = w & !(0xffff << 5) | (SIZE_X86 as u32) << 5;
    debug_assert!(matches!(decode(w), Insn::MovW { imm16: SIZE_X86, hw: 1, .. }));
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: u32 = 0x72a1_f700; // movk w0, #0xfb8, lsl #16
    const BL: u32 = 0x9400_0000;
    const NOP: u32 = 0xd503_201f;

    fn run(words: &[u32], shake: bool) -> (Vec<u64>, Vec<u64>) {
        run_with(words, shake, None)
    }

    /// `pad`: a call's place and its landing pad
    fn run_with(words: &[u32], shake: bool, pad: Option<(u64, u64)>) -> (Vec<u64>, Vec<u64>) {
        let code: Vec<(u64, Insn)> = words.iter().enumerate().map(|(i, w)| (i as u64 * 4, decode(*w))).collect();
        look(&code, &[0], &|a| pad.filter(|p| p.0 == a).map(|p| p.1).into_iter().collect(), &|a| (words[a as usize / 4] == BL).then_some(shake))
    }

    #[test]
    fn the_key_gets_the_x86_64_size() {
        assert_eq!(run(&[NOP, KEY, NOP, BL], true), (vec![4], vec![]));
        assert_eq!(run(&[NOP, KEY, NOP, BL], false), (vec![], vec![]), "the same number for another function");
        assert_eq!(with_x86_size(KEY), 0x72a1_f100); // movk w0, #0xf88, lsl #16
        // the two sizes differ by what sigjmp_buf does, each rounded up as struct jmpenv is
        assert_eq!((8 + 196 + 4 + 4 + 7) / 8 * 8 - (8 + 152 + 4 + 4 + 7) / 8 * 8, (SIZE_ARM - SIZE_X86) as i32);
    }

    #[test]
    fn a_field_behind_start_env_is_seen() {
        let ldr = 0xf942_0269; // ldr x9, [x19, #0x400]
        let add = 0x9110_0269; // add x9, x19, #0x400
        assert_eq!(run(&[ldr], true).1, [0]);
        assert_eq!(run(&[add], true).1, [0]);
        assert_eq!(run(&[0xf940_7e69], true).1, [], "ldr x9, [x19, #0xf8]: the same place in both");
        assert_eq!(run(&[0xf942_03e9], true).1, [], "ldr x9, [sp, #0x400]");
        // adrp x19, page; add x9, x19, #0x400: an address of the module, also behind a call
        let adrp = 0x9000_0013;
        assert_eq!(run(&[adrp, add], true).1, []);
        assert_eq!(run(&[adrp, BL, add], true).1, []);
        // mov x19, x0 since then, on one way of two (cbz x1, +8) too
        assert_eq!(run(&[adrp, 0xaa00_03f3, add], true).1, [8]);
        assert_eq!(run(&[adrp, 0xb400_0041, 0xaa00_03f3, add], true).1, [12]);
        assert_eq!(run(&[adrp, 0xb400_0041, NOP, add], true).1, []);
        // the same behind a ret, where only an exception from the call leads: x19 is kept, x0 is the exception
        let ret = 0xd65f_03c0;
        assert_eq!(run_with(&[adrp, BL, ret, add], true, Some((4, 12))).1, []);
        assert_eq!(run_with(&[adrp, BL, ret, add], true, None).1, [12]);
        assert_eq!(run_with(&[0x9000_0000, BL, ret, 0x9110_0009], true, Some((4, 12))).1, [12]);
        // adrp x0, page; bl: x0 is the call's result, perhaps the interpreter; add x9, x0, #0x400
        assert_eq!(run(&[0x9000_0000, BL, 0x9110_0009], true).1, [8]);
    }

    /// Its API version comes on the stack on arm64, in a register on x86_64.
    #[test]
    fn the_handshake_is_variadic() {
        assert!(matches!(crate::bridge::classify("_Perl_xs_handshake"), crate::bridge::Kind::VaInt(3)));
    }
}
