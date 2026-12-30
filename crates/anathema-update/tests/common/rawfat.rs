//! A FAT image looked at and changed by hand, with nothing of anathema-fat: what another system, or a power cut, leaves.
use super::Mem;

pub const GONE: u8 = 0xE5;

pub struct RawFat {
    pub mem: Mem,
    pub wide: bool,
    pub cluster: usize,
    pub table: usize,
    pub per_fat: usize,
    pub fats: usize,
    pub data: usize,
    pub clusters: u32,
    root: u32,
    root16: (usize, usize),
}

pub fn sum(short: &[u8]) -> u8 {
    short.iter().fold(0, |s: u8, c| s.rotate_right(1).wrapping_add(*c))
}

/// The parts of a long name as they stand in a folder, last part first.
pub fn parts(name: &str, short: &[u8; 11]) -> Vec<[u8; 32]> {
    let text: Vec<u16> = name.encode_utf16().collect();
    let n = text.len().div_ceil(13);
    let part = |i: usize| {
        let mut e = [0u8; 32];
        e[0] = i as u8 + 1 | if i + 1 == n { 0x40 } else { 0 };
        (e[11], e[13]) = (0x0F, sum(short));
        for (k, at) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].into_iter().enumerate() {
            let c = match text.get(i * 13 + k) {
                Some(c) => *c,
                None if i * 13 + k == text.len() => 0,
                None => 0xFFFF,
            };
            e[at..at + 2].copy_from_slice(&c.to_le_bytes());
        }
        e
    };
    (0..n).rev().map(part).collect()
}

pub fn first(e: &[u8]) -> u32 {
    u32::from(u16::from_le_bytes([e[20], e[21]])) << 16 | u32::from(u16::from_le_bytes([e[26], e[27]]))
}

impl RawFat {
    pub fn new(mem: &Mem) -> RawFat {
        let d = mem.data.lock().unwrap();
        let n16 = |i: usize| usize::from(u16::from_le_bytes([d[i], d[i + 1]]));
        let n32 = |i: usize| u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) as usize;
        let (per, reserved, fats, roots) = (usize::from(d[13]), n16(14), usize::from(d[16]), n16(17));
        let per_fat = if n16(22) != 0 { n16(22) } else { n32(36) };
        let all = if n16(19) != 0 { n16(19) } else { n32(32) };
        let data = reserved + fats * per_fat + roots / 16;
        let clusters = ((all - data) / per) as u32;
        RawFat {
            mem: mem.clone(),
            wide: clusters >= 65525,
            cluster: per * 512,
            table: reserved * 512,
            per_fat: per_fat * 512,
            fats,
            data: data * 512,
            clusters,
            root: n32(44) as u32,
            root16: ((reserved + fats * per_fat) * 512, roots * 32),
        }
    }

    pub fn get(&self, at: usize, len: usize) -> Vec<u8> {
        self.mem.data.lock().unwrap()[at..at + len].to_vec()
    }

    pub fn put(&self, at: usize, b: &[u8]) {
        self.mem.data.lock().unwrap()[at..at + b.len()].copy_from_slice(b);
    }

    pub fn next(&self, c: u32) -> u32 {
        let len = if self.wide { 4 } else { 2 };
        let n = self.get(self.table + c as usize * len, len).iter().rev().fold(0u32, |a, b| a << 8 | u32::from(*b));
        if self.wide { n & 0x0FFF_FFFF } else { n }
    }

    pub fn set_next(&self, c: u32, to: u32) {
        for f in 0..self.fats {
            let at = self.table + f * self.per_fat;
            if self.wide { self.put(at + c as usize * 4, &to.to_le_bytes()) } else { self.put(at + c as usize * 2, &(to as u16).to_le_bytes()) }
        }
    }

    pub fn end(&self) -> u32 {
        if self.wide { 0x0FFF_FFF8 } else { 0xFFF8 }
    }

    pub fn chain(&self, mut c: u32) -> Vec<u32> {
        let mut all = vec![];
        while c >= 2 && c < self.end() {
            all.push(c);
            c = self.next(c);
            assert!(all.len() < 1 << 20, "a chain in a circle");
        }
        all
    }

    pub fn at(&self, c: u32) -> usize {
        self.data + (c as usize - 2) * self.cluster
    }

    pub fn free(&self) -> u32 {
        (2..self.clusters + 2).find(|c| self.next(*c) == 0).unwrap()
    }

    /// Every place of the folder with these short names from the root on, past the end mark too.
    pub fn places(&self, path: &[&[u8; 11]]) -> Vec<usize> {
        let mut c = if self.wide { self.root } else { 0 };
        let of = |c: u32| -> Vec<usize> {
            match c {
                0 => (0..self.root16.1).step_by(32).map(|i| self.root16.0 + i).collect(),
                c => self.chain(c).into_iter().flat_map(|c| (0..self.cluster).step_by(32).map(move |i| (c, i))).map(|(c, i)| self.at(c) + i).collect(),
            }
        };
        for name in path {
            let at = of(c).into_iter().find(|at| self.get(*at, 11) == **name).expect("no such folder");
            c = first(&self.get(at, 32));
        }
        of(c)
    }

    pub fn find(&self, folder: &[&[u8; 11]], short: &[u8; 11]) -> Option<usize> {
        self.places(folder).into_iter().find(|at| self.get(*at, 11) == *short)
    }

    /// `raw` into the first `raw.len()` places that are free side by side, as every system looks for them.
    pub fn add(&self, folder: &[&[u8; 11]], raw: &[[u8; 32]]) {
        loop {
            let (all, mut end) = (self.places(folder), false);
            let free: Vec<bool> = all.iter().map(|at| { let b = self.get(*at, 1)[0]; end |= b == 0; end || b == GONE }).collect();
            if let Some(i) = free.windows(raw.len()).position(|w| w.iter().all(|f| *f)) {
                return all[i..].iter().zip(raw).for_each(|(at, e)| self.put(*at, e));
            }
            assert!(!folder.is_empty(), "the root folder is full");
            let last = ((all[all.len() - 1] - self.data) / self.cluster) as u32 + 2;
            let c = self.free();
            self.put(self.at(c), &vec![0; self.cluster]);
            self.set_next(c, 0x0FFF_FFFF);
            self.set_next(last, c);
        }
    }

    /// A file with a short name alone, as Windows, a firmware and mtools write one that fits 8 and 3 characters.
    pub fn short_only(&self, folder: &[&[u8; 11]], short: &[u8; 11], data: &[u8]) {
        let mut e = [0u8; 32];
        e[..11].copy_from_slice(short);
        e[11] = 0x20;
        e[28..32].copy_from_slice(&(data.len() as u32).to_le_bytes());
        let mut last = None;
        for part in data.chunks(self.cluster) {
            let c = self.free();
            self.put(self.at(c), part);
            self.set_next(c, 0x0FFF_FFFF);
            match last {
                Some(l) => self.set_next(l, c),
                None => {
                    e[20..22].copy_from_slice(&((c >> 16) as u16).to_le_bytes());
                    e[26..28].copy_from_slice(&(c as u16).to_le_bytes());
                }
            }
            last = Some(c);
        }
        self.add(folder, &[e]);
    }

    /// Parts of long names in the folder without the entry they were made for.
    pub fn left_over(&self, folder: &[&[u8; 11]]) -> usize {
        let (mut all, mut run) = (0, vec![]);
        for at in self.places(folder) {
            let e = self.get(at, 32);
            match (e[0], e[11]) {
                (0, _) => break,
                (GONE, _) => all += run.drain(..).count(),
                (_, 0x0F) => {
                    if e[0] & 0x40 != 0 {
                        all += run.drain(..).count();
                    }
                    run.push(e);
                }
                _ => {
                    let n = run.len();
                    let fits = run.iter().enumerate().all(|(i, r)| usize::from(r[0] & 0x3F) == n - i && r[13] == sum(&e[..11]));
                    all += if fits { 0 } else { n };
                    run.clear();
                }
            }
        }
        all + run.len()
    }

    pub fn contents(&self, at: usize) -> Vec<u8> {
        let e = self.get(at, 32);
        let mut b: Vec<u8> = self.chain(first(&e)).into_iter().flat_map(|c| self.get(self.at(c), self.cluster)).collect();
        b.truncate(u32::from_le_bytes(e[28..32].try_into().unwrap()) as usize);
        b
    }
}
