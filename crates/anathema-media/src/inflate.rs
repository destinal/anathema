//! Deflate (RFC 1951) that can start in the middle of a stream, at the first bit of a block. Apple's zip deflates parts of
//! the system although they are compressed already; read from the front, a few files cost gigabytes. Started in the middle,
//! what lies before is unknown and counts as zeros: that is right only when nothing after it is copied from there. In data
//! that hardly compresses that is nearly always so, and `sysindex` names only places where the hash of the result was right.

use std::io::{self, Read};

const WINDOW: usize = 32 << 10;
const FAST: u32 = 9;

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("deflate: {what}"))
}

/// A Huffman code: short codes by a table, longer ones bit by bit.
struct Code {
    fast: Vec<u16>, // symbol << 4 | length; 0: longer, or none
    count: [u16; 16],
    symbol: Vec<u16>,
}

impl Code {
    fn new(lengths: &[u8]) -> io::Result<Code> {
        let mut count = [0u16; 16];
        lengths.iter().for_each(|&l| count[l as usize] += 1);
        count[0] = 0;
        let (mut left, mut offs, mut next) = (1i32, [0u16; 17], [0u32; 17]);
        for l in 1..16 {
            left = (left << 1) - count[l] as i32;
            if left < 0 {
                return Err(bad("too many codes"));
            }
            offs[l + 1] = offs[l] + count[l];
            next[l + 1] = (next[l] + count[l] as u32) << 1;
        }
        let mut symbol = vec![0u16; offs[16] as usize];
        let mut fast = vec![0u16; 1 << FAST];
        for (s, &l) in lengths.iter().enumerate().filter(|x| *x.1 != 0) {
            symbol[offs[l as usize] as usize] = s as u16;
            offs[l as usize] += 1;
            let code = next[l as usize];
            next[l as usize] += 1;
            if l as u32 <= FAST {
                let mut i = (code.reverse_bits() >> (32 - l as u32)) as usize;
                while i < fast.len() {
                    fast[i] = (s as u16) << 4 | l as u16;
                    i += 1 << l;
                }
            }
        }
        Ok(Code { fast, count, symbol })
    }
}

enum In {
    /// before a block's header
    Head,
    Stored(usize),
    Coded(Box<(Code, Code)>),
    End,
}

pub struct Inflate<R> {
    src: R,
    buf: Vec<u8>,
    at: usize,
    len: usize,
    /// taken from `src` so far, in bits, less those still in `bits`
    taken: u64,
    bits: u64,
    n: u32,
    last: bool,
    state: In,
    /// a copy that did not fit into the caller's buffer
    copy: (usize, usize),
    window: Vec<u8>,
    w: usize,
    out: u64,
    /// where each block begins: the bit, and how much came out before it
    pub blocks: Option<Vec<(u64, u64)>>,
}

impl<R: Read> Inflate<R> {
    /// `src` begins with the byte that holds the first bit, which is number `bit` of it.
    pub fn new(src: R, bit: u32) -> io::Result<Self> {
        let mut i = Inflate { src, buf: vec![0; 64 << 10], at: 0, len: 0, taken: 0, bits: 0, n: 0, last: false, state: In::Head, copy: (0, 0), window: vec![0; WINDOW], w: 0, out: 0, blocks: None };
        if bit > 0 {
            i.next(bit)?;
        }
        Ok(i)
    }

    fn byte(&mut self) -> io::Result<Option<u8>> {
        if self.at == self.len {
            self.len = loop {
                match self.src.read(&mut self.buf) {
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    r => break r?,
                }
            };
            self.at = 0;
            if self.len == 0 {
                return Ok(None);
            }
        }
        self.at += 1;
        Ok(Some(self.buf[self.at - 1]))
    }

    /// At least `n` bits, if there are so many.
    fn fill(&mut self, n: u32) -> io::Result<()> {
        while self.n < n {
            let Some(b) = self.byte()? else { break };
            self.bits |= (b as u64) << self.n;
            self.n += 8;
        }
        Ok(())
    }

    fn drop_bits(&mut self, n: u32) -> io::Result<()> {
        if n > self.n {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.bits >>= n;
        self.n -= n;
        self.taken += n as u64;
        Ok(())
    }

    fn next(&mut self, n: u32) -> io::Result<u32> {
        self.fill(n)?;
        let v = (self.bits & ((1 << n) - 1)) as u32;
        self.drop_bits(n)?;
        Ok(v)
    }

    fn symbol(&mut self, distance: bool) -> io::Result<usize> {
        self.fill(15)?;
        let In::Coded(c) = &self.state else { unreachable!() };
        let c = if distance { &c.1 } else { &c.0 };
        let (s, l) = Self::look(c, self.bits)?;
        self.drop_bits(l)?;
        Ok(s)
    }

    fn look(c: &Code, bits: u64) -> io::Result<(usize, u32)> {
        let f = c.fast[(bits & ((1 << FAST) - 1)) as usize];
        if f != 0 {
            return Ok(((f >> 4) as usize, (f & 15) as u32));
        }
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for l in 1..16u32 {
            code |= (bits >> (l - 1) & 1) as i32;
            let n = c.count[l as usize] as i32;
            if code - n < first {
                return Ok((c.symbol[(index + code - first) as usize] as usize, l));
            }
            index += n;
            first = (first + n) << 1;
            code <<= 1;
        }
        Err(bad("no such code"))
    }

    fn head(&mut self) -> io::Result<()> {
        if self.last {
            self.state = In::End;
            return Ok(());
        }
        let here = (self.taken, self.out);
        if let Some(b) = &mut self.blocks {
            b.push(here);
        }
        self.last = self.next(1)? == 1;
        self.state = match self.next(2)? {
            0 => {
                self.drop_bits(self.n % 8)?;
                let (len, not) = (self.next(16)?, self.next(16)?);
                if len != !not & 0xffff {
                    return Err(bad("a stored block's length"));
                }
                In::Stored(len as usize)
            }
            1 => {
                let l: Vec<u8> = (0..288).map(|i| match i { 0..=143 => 8, 144..=255 => 9, 256..=279 => 7, _ => 8 }).collect();
                In::Coded(Box::new((Code::new(&l)?, Code::new(&[5; 30])?)))
            }
            2 => {
                let (nl, nd, nc) = (self.next(5)? as usize + 257, self.next(5)? as usize + 1, self.next(4)? as usize + 4);
                let mut l = [0u8; 19];
                for &i in &[16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15][..nc] {
                    l[i] = self.next(3)? as u8;
                }
                let c = Code::new(&l)?;
                let mut l: Vec<u8> = Vec::with_capacity(nl + nd);
                while l.len() < nl + nd {
                    self.fill(7)?;
                    let (s, n) = Self::look(&c, self.bits)?;
                    self.drop_bits(n)?;
                    let (v, n) = match s {
                        0..=15 => (s as u8, 1),
                        16 => (*l.last().ok_or_else(|| bad("nothing to repeat"))?, 3 + self.next(2)?),
                        17 => (0, 3 + self.next(3)?),
                        _ => (0, 11 + self.next(7)?),
                    };
                    l.extend(std::iter::repeat_n(v, n as usize));
                }
                if l.len() > nl + nd || nl > 286 {
                    return Err(bad("lengths"));
                }
                In::Coded(Box::new((Code::new(&l[..nl])?, Code::new(&l[nl..])?)))
            }
            _ => return Err(bad("no such block")),
        };
        Ok(())
    }

    fn put(&mut self, b: u8) {
        self.window[self.w] = b;
        self.w = (self.w + 1) % WINDOW;
        self.out += 1;
    }
}

impl<R: Read> Read for Inflate<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        const LEN: [(u16, u8); 29] = [(3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2), (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4), (131, 5), (163, 5), (195, 5), (227, 5), (258, 0)];
        let mut k = 0;
        while k < to.len() {
            if self.copy.0 > 0 {
                let b = self.window[(self.w + WINDOW - self.copy.1) % WINDOW];
                self.copy.0 -= 1;
                self.put(b);
                to[k] = b;
                k += 1;
                continue;
            }
            match self.state {
                In::End => break,
                In::Head => self.head()?,
                In::Stored(0) => self.state = In::Head,
                In::Stored(left) => {
                    // what is in `bits` first: whole bytes, after the length
                    let n = if self.n > 0 {
                        to[k] = self.next(8)? as u8;
                        1
                    } else {
                        if self.at == self.len {
                            if self.byte()?.is_none() {
                                return Err(io::ErrorKind::UnexpectedEof.into());
                            }
                            self.at -= 1;
                        }
                        let n = left.min(to.len() - k).min(self.len - self.at);
                        to[k..k + n].copy_from_slice(&self.buf[self.at..self.at + n]);
                        self.at += n;
                        self.taken += 8 * n as u64;
                        n
                    };
                    let mut from = &to[k..k + n];
                    self.out += n as u64;
                    from = &from[n.saturating_sub(WINDOW)..];
                    let end = (WINDOW - self.w).min(from.len());
                    self.window[self.w..self.w + end].copy_from_slice(&from[..end]);
                    self.window[..from.len() - end].copy_from_slice(&from[end..]);
                    self.w = (self.w + from.len()) % WINDOW;
                    k += n;
                    self.state = In::Stored(left - n);
                }
                In::Coded(_) => match self.symbol(false)? {
                    s @ 0..=255 => {
                        self.put(s as u8);
                        to[k] = s as u8;
                        k += 1;
                    }
                    256 => self.state = In::Head,
                    s => {
                        let (base, more) = *LEN.get(s - 257).ok_or_else(|| bad("a length"))?;
                        let len = base as usize + self.next(more as u32)? as usize;
                        let d = self.symbol(true)? as u32;
                        if d > 29 {
                            return Err(bad("a distance"));
                        }
                        let more = (d / 2).saturating_sub(1);
                        let base = if d < 4 { d + 1 } else { ((2 + (d & 1)) << more) + 1 };
                        self.copy = (len, (base + self.next(more)?) as usize);
                    }
                },
            }
        }
        Ok(k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::DeflateEncoder, Compression};
    use std::io::Write;

    /// Like Apple's chunks: hardly compressible, with a few places that repeat.
    fn data(n: usize) -> Vec<u8> {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut v: Vec<u8> = (0..n).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 }).collect();
        for at in (0..n.saturating_sub(5000)).step_by(200_000) {
            v.copy_within(at..at + 700, at + 3000);
            v[at + 4000..at + 4900].fill(7);
        }
        v
    }

    fn deflate(d: &[u8], level: u32) -> Vec<u8> {
        let mut e = DeflateEncoder::new(Vec::new(), Compression::new(level));
        e.write_all(d).unwrap();
        e.finish().unwrap()
    }

    #[test]
    fn the_same_as_the_usual_decoder() {
        let text: Vec<u8> = (0..60_000u64).flat_map(|i| format!("{} line {}\n", i % 977, i * i % 1013).into_bytes()).collect();
        for d in [data(1_500_000), text, vec![], vec![9; 300_000], b"a".to_vec()] {
            for level in [0, 1, 6, 9] {
                let z = deflate(&d, level);
                let mut out = Vec::new();
                // small pieces: a copy may be cut anywhere
                let mut i = Inflate::new(&z[..], 0).unwrap();
                let mut b = [0u8; 613];
                loop {
                    let n = i.read(&mut b).unwrap();
                    if n == 0 { break }
                    out.extend_from_slice(&b[..n]);
                }
                assert!(out == d, "{} bytes, level {level}", d.len());
            }
        }
    }

    #[test]
    fn it_starts_at_a_block_in_the_middle() {
        let d = data(3_000_000);
        let z = deflate(&d, 6);
        let mut i = Inflate::new(&z[..], 0).unwrap();
        i.blocks = Some(Vec::new());
        io::copy(&mut i, &mut io::sink()).unwrap();
        let b = i.blocks.unwrap();
        assert!(b.len() > 10);
        let mut right = 0;
        for &(bit, plain) in &b[1..] {
            let mut out = Vec::new();
            Inflate::new(&z[(bit / 8) as usize..], (bit % 8) as u32).unwrap().read_to_end(&mut out).unwrap();
            assert_eq!(out.len(), d.len() - plain as usize);
            // what is copied from before the start is wrong, and nothing else
            right += (out == d[plain as usize..]) as usize;
        }
        assert!(right > b.len() / 2, "{right} of {}", b.len());
    }

    #[test]
    fn damaged_or_cut_data_is_an_error_not_a_panic() {
        let z = deflate(&data(300_000), 6);
        assert!(Inflate::new(&z[..z.len() / 2], 0).unwrap().read_to_end(&mut Vec::new()).is_err());
        let text = deflate(&b"some words, some words and more words. ".repeat(500), 9);
        for at in 0..text.len() {
            for bit in 0..8 {
                let mut t = text.clone();
                t[at] ^= 1 << bit;
                let _ = Inflate::new(&t[..], 0).unwrap().take(1 << 20).read_to_end(&mut Vec::new());
            }
        }
    }
}
