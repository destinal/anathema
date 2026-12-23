//! Loops without calls in units that have calls elsewhere. Such a unit keeps the arm registers in cpu_t between extended
//! blocks (see `ebb` in lift_once), which is right around calls and slow in a loop: every step reads and writes each
//! register it uses in memory. So a loop with nothing in it that needs them there is lifted as a leaf unit is: its
//! registers are loaded once before it, live in SSA variables inside, and are stored on every edge that leaves.
use super::*;
use std::collections::BTreeSet;

/// The code from a loop's head to its last branch back, in one piece.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Region {
    pub head: u64,
    pub last: u64,
    /// labels behind the head that code outside jumps to (compilers start many loops at their test, in the middle)
    pub entered: Vec<u64>,
    /// integer and vector registers it writes: stored where it is left (made larger when lifting finds more)
    pub wmask: u64,
    pub vwrite: u32,
}

/// The state of the unit around the region that is being lifted
pub(super) struct Inside {
    pub at: usize,
    /// its labels' blocks for branches from inside; the ones the labels stand for elsewhere load the registers first
    pub blocks: HashMap<u64, Block>,
    outer: (u64, u64, u32, u32, u32, u32),
}

/// Would the instruction leave the loop, or does it want the registers in cpu_t?
fn stays(fpsr: bool, ins: &Insn) -> bool {
    use Insn::*;
    match *ins {
        Bl { .. } | Br { .. } | Blr { .. } | Ret { .. } | Eret | Exc { .. } | Crypto { .. } | Mrs { .. } | Msr { .. } | MsrImm { .. } | Sys { .. } | Unsup(_) => false,
        VInterp { word } => !fpsr && whole::has_form(word),
        _ => true,
    }
}

/// The vector registers an instruction may write (one too many is only stored again)
fn vector_writes(word: u32, ins: &Insn) -> u32 {
    use Insn::*;
    match *ins {
        VLd { rt, .. } => 1 << rt,
        VLdp { rt, rt2, .. } => 1 << rt | 1 << rt2,
        VSt { .. } | VStp { .. } | Fcmp { .. } | FmovToG { .. } => 0,
        // structure loads: up to four registers from rt on
        LdMul { .. } | LdRep { .. } | LdLane { .. } => (0..4).fold(0, |m, k| m | 1 << ((word + k) & 31)),
        // the FP and Advanced SIMD data processing groups
        _ if word >> 25 & 7 == 7 => 1 << (word & 31),
        _ => 0,
    }
}

pub(super) fn target(a: u64, ins: &Insn) -> Option<u64> {
    match *ins {
        Insn::B { off } | Insn::Bcond { off, .. } | Insn::Cbz { off, .. } | Insn::Tbz { off, .. } => Some((a as i64 + off) as u64),
        _ => None,
    }
}

/// The largest such loops of a unit, none inside another
pub(super) fn regions(p: &Program, u: &Unit, fpsr: bool) -> Vec<Region> {
    // (in Go programs a signal handler may read the registers in the middle of a loop, and calls resume at any label)
    if p.go {
        return vec![];
    }
    let mut from: Vec<(u64, u64)> = u.addrs.iter().filter_map(|&a| Some((a, target(a, &p.insns[&a].1)?))).filter(|&(_, t)| p.unit_of.get(&t) == Some(&u.id)).collect();
    let mut back: Vec<(u64, u64)> = from.iter().filter(|&&(a, t)| t < a).map(|&(a, t)| (t, a)).collect();
    if back.is_empty() {
        return vec![];
    }
    from.sort_by_key(|&(_, t)| t);
    // labels reached by something else than a direct branch
    let mut other: BTreeSet<u64> = u.entries.iter().copied().collect();
    other.extend(u.labels.iter().copied().filter(|t| p.eh.pads.contains(t)));
    for a in &u.addrs {
        if let Some(crate::cfg::Resolved::Table(ts)) = p.resolved.get(a) {
            other.extend(ts.iter().copied());
        }
    }
    // an instruction that ends any region, by its address: the last one before each
    let bad: BTreeSet<u64> = u.addrs.iter().copied().filter(|a| !stays(fpsr, &p.insns[a].1)).collect();
    let mut gap = BTreeSet::new();
    for w in u.addrs.windows(2) {
        if w[1] != w[0] + 4 {
            gap.insert(w[0]);
        }
    }
    back.sort_by_key(|&(h, l)| std::cmp::Reverse(l - h));
    let mut out: Vec<Region> = vec![];
    for (head, last) in back {
        if out.iter().any(|r| head <= r.last && last >= r.head)
            || bad.range(head..=last).next().is_some()
            || gap.range(head..last).next().is_some()
        {
            continue;
        }
        let mut entered: BTreeSet<u64> = other.range(head + 4..=last).copied().collect();
        let i = from.partition_point(|&(_, t)| t <= head);
        entered.extend(from[i..].iter().take_while(|&&(_, t)| t <= last).filter(|&&(a, _)| a < head || a > last).map(|&(_, t)| t));
        let (mut wmask, mut vwrite) = (0u64, 0u32);
        for a in u.addrs[u.addrs.partition_point(|&a| a < head)..].iter().take_while(|&&a| a <= last) {
            let (word, ins) = &p.insns[a];
            let mut w = vec![];
            crate::cfg::writes(ins, &mut w);
            for r in w {
                if (r as usize) < 32 && r != ZR || r == SP {
                    wmask |= 1 << reg_slot(r);
                }
            }
            vwrite |= vector_writes(*word, ins);
        }
        out.push(Region { head, last, entered: entered.into_iter().collect(), wmask, vwrite });
    }
    out.sort_by_key(|r| r.head);
    out
}

impl<'a, 'b, 'c> Fx<'a, 'b, 'c> {
    /// At a region's head, in the block its label stands for: the registers come out of cpu_t once, and the loop goes
    /// round a block of its own.
    pub(super) fn enter_region(&mut self, at: usize) {
        let r = self.regions[at].clone();
        let outer = (self.wmask, self.wrote, self.vread, self.vwrite, self.vread_seen, self.vwrite_seen);
        (self.wmask, self.wrote, self.vread, self.vwrite, self.vread_seen, self.vwrite_seen) = (r.wmask, 0, !0, r.vwrite, 0, 0);
        self.ebb = false;
        // what an earlier region loaded isn't in cpu_t any more
        self.clean.clear();
        self.vclean.clear();
        self.reload();
        self.inside = Some(Inside { at, blocks: HashMap::new(), outer });
        let head = self.label(r.head);
        self.b.ins().jump(head, &[]);
        for a in r.entered {
            let from_outside = self.labels[&a];
            self.b.switch_to_block(from_outside);
            self.reload();
            let blk = self.label(a);
            self.b.ins().jump(blk, &[]);
        }
        self.b.switch_to_block(head);
        self.fresh();
    }
    /// After a region's last instruction
    pub(super) fn leave_region(&mut self) {
        if !self.terminated {
            self.sync();
        }
        let i = self.inside.take().unwrap();
        let r = &mut self.regions[i.at];
        if self.wrote & !r.wmask != 0 || self.vwrite_seen & !r.vwrite != 0 {
            self.regions_grew = true;
        }
        r.wmask |= self.wrote;
        r.vwrite |= self.vwrite_seen;
        let wrote = self.wrote;
        (self.wmask, self.wrote, self.vread, self.vwrite, self.vread_seen, self.vwrite_seen) = i.outer;
        self.wrote |= wrote;
        self.ebb = true;
        self.dirty = 0;
        self.vdirty = 0;
        self.cache = [None; 32];
        self.vcache = [None; 32];
        self.lazy = None;
    }
    /// Is t outside the region that is being lifted? Then the registers are stored on the way there.
    pub(super) fn leaves(&self, t: u64) -> bool {
        self.inside.as_ref().is_some_and(|i| {
            let r = &self.regions[i.at];
            t < r.head || t > r.last
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLR_X8: u32 = 0xd63f_0100;
    const RET: u32 = 0xd65f_03c0;
    const SUB_X0: u32 = 0xd100_0400; // sub x0, x0, #1
    const LDR_W1: u32 = 0xb840_4441; // ldr w1, [x2], #4
    const FADD_V3: u32 = 0x4e24_d423; // fadd v3.4s, v1.4s, v4.4s
    const CODE: u64 = 0x1_0000_0100;

    fn b(words: i64) -> u32 {
        0x1400_0000 | (words as u32 & 0x03ff_ffff)
    }
    fn cbnz_x0(words: i64) -> u32 {
        0xb500_0000 | ((words as u32 & 0x7ffff) << 5)
    }
    /// (head, last, entered) as indices into the code, and the masks
    fn of(code: &[u32]) -> Vec<(u64, u64, Vec<u64>, u64, u32)> {
        let m = crate::cfg::tests::image(code);
        let p = Program::build(&m);
        let at = |a: u64| (a - CODE) / 4;
        p.units.iter().flat_map(|u| regions(&p, u, false)).map(|r| (at(r.head), at(r.last), r.entered.iter().map(|&a| at(a)).collect(), r.wmask, r.vwrite)).collect()
    }

    #[test]
    fn a_loop_next_to_a_call() {
        assert_eq!(of(&[BLR_X8, SUB_X0, LDR_W1, FADD_V3, cbnz_x0(-3), RET]), [(1, 4, vec![], 0b111, 1 << 3)]);
        // started in the middle, at its test
        assert_eq!(of(&[BLR_X8, b(2), SUB_X0, LDR_W1, cbnz_x0(-2), RET]), [(2, 4, vec![3], 0b111, 0)]);
    }

    #[test]
    fn a_loop_with_a_call_is_none_but_the_one_inside_it_is() {
        assert_eq!(of(&[SUB_X0, BLR_X8, cbnz_x0(-2), RET]), []);
        assert_eq!(of(&[BLR_X8, SUB_X0, LDR_W1, cbnz_x0(-1), cbnz_x0(-4), RET]), [(2, 3, vec![], 0b110, 0)]);
        // `b .`, where a program stops for good, is none
        assert_eq!(of(&[BLR_X8, b(0), RET]), []);
        // without a call in either, the outer one has both
        assert_eq!(of(&[BLR_X8, SUB_X0, LDR_W1, cbnz_x0(-1), cbnz_x0(-3), RET]), [(1, 4, vec![], 0b111, 0)]);
    }
}
