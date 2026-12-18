//! The uartproxy framing of m1n1 1.9.9, bit for bit, so its proxy clients can talk to the loader.
//!
//! Packet layout, constants and the checksum follow m1n1 1.9.9 `src/uartproxy.c` and `src/proxy.h`
//! (SPDX-License-Identifier: MIT, Copyright The Asahi Linux Contributors; see THIRD_PARTY.md).
//!
//! A request is 64 bytes: a u32 type whose low three bytes are FF 55 AA on the wire, a 56-byte body and a u32
//! checksum over the first 60. A reply is 36 bytes: type, i32 status, a 24-byte body and a checksum over the first 32.
//! Everything is little-endian. A receiver finds a request by sliding a 4-byte window over the input.

pub const REQ_NOP: u32 = 0x00AA_55FF;
pub const REQ_PROXY: u32 = 0x01AA_55FF;
pub const REQ_MEMREAD: u32 = 0x02AA_55FF;
pub const REQ_MEMWRITE: u32 = 0x03AA_55FF;
pub const REQ_BOOT: u32 = 0x04AA_55FF;
pub const REQ_EVENT: u32 = 0x05AA_55FF;

pub const REQ_SIZE: usize = 64;
pub const BODY_SIZE: usize = 56;
pub const REPLY_SIZE: usize = 36;
pub const REPLY_BODY: usize = 24;

pub const ST_OK: i32 = 0;
pub const ST_BADCMD: i32 = -1;
pub const ST_INVAL: i32 = -2;
pub const ST_XFRERR: i32 = -3;
pub const ST_CSUMERR: i32 = -4;

pub const CHECKSUM_INIT: u32 = 0xDEAD_BEEF;
pub const CHECKSUM_FINAL: u32 = 0xADDE_DBAD;
pub const CHECKSUM_SENTINEL: u32 = 0xD0DE_CADE;
pub const DATA_END_SENTINEL: u32 = 0xB0CA_CC10;

/// Reasons in a REQ_BOOT message (uartproxy_boot_reason_t). START_HV is kept for a later hypervisor mode.
pub const START_BOOT: u32 = 0;
pub const START_EXCEPTION: u32 = 1;
pub const START_EXCEPTION_LOWER: u32 = 2;
pub const START_HV: u32 = 3;

pub const fn checksum_add(mut sum: u32, data: &[u8]) -> u32 {
    let mut i = 0;
    while i < data.len() {
        sum = sum.wrapping_mul(31337).wrapping_add((data[i] ^ 0x5a) as u32);
        i += 1;
    }
    sum
}

pub const fn checksum(data: &[u8]) -> u32 {
    checksum_add(CHECKSUM_INIT, data) ^ CHECKSUM_FINAL
}

fn le64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub kind: u32,
    pub body: [u8; BODY_SIZE],
}

impl Request {
    pub fn new(kind: u32, body: &[u8]) -> Request {
        let mut b = [0u8; BODY_SIZE];
        let n = body.len().min(BODY_SIZE);
        b[..n].copy_from_slice(&body[..n]);
        Request { kind, body: b }
    }

    /// A REQ_PROXY with the opcode and up to six arguments (ProxyRequest).
    pub fn proxy(op: u64, args: &[u64]) -> Request {
        let mut b = [0u8; BODY_SIZE];
        b[..8].copy_from_slice(&op.to_le_bytes());
        for (i, a) in args.iter().take(6).enumerate() {
            b[8 + i * 8..16 + i * 8].copy_from_slice(&a.to_le_bytes());
        }
        Request { kind: REQ_PROXY, body: b }
    }

    /// REQ_MEMREAD / REQ_MEMWRITE: address, size and (for writes) the data checksum.
    pub fn mem(kind: u32, addr: u64, size: u64, dchecksum: u32) -> Request {
        let mut b = [0u8; BODY_SIZE];
        b[..8].copy_from_slice(&addr.to_le_bytes());
        b[8..16].copy_from_slice(&size.to_le_bytes());
        b[16..20].copy_from_slice(&dchecksum.to_le_bytes());
        Request { kind, body: b }
    }

    pub fn encode(&self) -> [u8; REQ_SIZE] {
        let mut out = [0u8; REQ_SIZE];
        out[..4].copy_from_slice(&self.kind.to_le_bytes());
        out[4..60].copy_from_slice(&self.body);
        let c = checksum(&out[..60]);
        out[60..].copy_from_slice(&c.to_le_bytes());
        out
    }

    pub fn opcode(&self) -> u64 {
        le64(&self.body, 0)
    }

    pub fn args(&self) -> [u64; 6] {
        core::array::from_fn(|i| le64(&self.body, 8 + i * 8))
    }

    pub fn addr(&self) -> u64 {
        le64(&self.body, 0)
    }

    pub fn size(&self) -> u64 {
        le64(&self.body, 8)
    }

    pub fn dchecksum(&self) -> u32 {
        u32::from_le_bytes(self.body[16..20].try_into().unwrap())
    }

    /// The feature bits a REQ_NOP offers.
    pub fn features(&self) -> u64 {
        le64(&self.body, 0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    pub kind: u32,
    pub status: i32,
    pub body: [u8; REPLY_BODY],
}

impl Reply {
    pub fn new(kind: u32, status: i32) -> Reply {
        Reply { kind, status, body: [0; REPLY_BODY] }
    }

    /// A REQ_PROXY answer (ProxyReply: opcode, status, retval).
    pub fn proxy(op: u64, status: i64, retval: u64) -> Reply {
        let mut r = Reply::new(REQ_PROXY, ST_OK);
        r.body[..8].copy_from_slice(&op.to_le_bytes());
        r.body[8..16].copy_from_slice(&status.to_le_bytes());
        r.body[16..24].copy_from_slice(&retval.to_le_bytes());
        r
    }

    pub fn mem(kind: u32, status: i32, dchecksum: u32) -> Reply {
        let mut r = Reply::new(kind, status);
        r.body[..4].copy_from_slice(&dchecksum.to_le_bytes());
        r
    }

    /// The message a target sends when it starts (or a hypervisor when the guest traps): reason, code, info.
    pub fn boot(reason: u32, code: u32, info: u64) -> Reply {
        let mut r = Reply::new(REQ_BOOT, ST_OK);
        r.body[..4].copy_from_slice(&reason.to_le_bytes());
        r.body[4..8].copy_from_slice(&code.to_le_bytes());
        r.body[8..16].copy_from_slice(&info.to_le_bytes());
        r
    }

    pub fn features(features: u64) -> Reply {
        let mut r = Reply::new(REQ_NOP, ST_OK);
        r.body[..8].copy_from_slice(&features.to_le_bytes());
        r
    }

    pub fn encode(&self) -> [u8; REPLY_SIZE] {
        let mut out = [0u8; REPLY_SIZE];
        out[..4].copy_from_slice(&self.kind.to_le_bytes());
        out[4..8].copy_from_slice(&self.status.to_le_bytes());
        out[8..32].copy_from_slice(&self.body);
        let c = checksum(&out[..32]);
        out[32..].copy_from_slice(&c.to_le_bytes());
        out
    }

    /// None when the checksum does not match.
    pub fn decode(b: &[u8; REPLY_SIZE]) -> Option<Reply> {
        if checksum(&b[..32]) != u32::from_le_bytes(b[32..36].try_into().unwrap()) {
            return None;
        }
        Some(Reply {
            kind: u32::from_le_bytes(b[..4].try_into().unwrap()),
            status: i32::from_le_bytes(b[4..8].try_into().unwrap()),
            body: b[8..32].try_into().unwrap(),
        })
    }

    /// (opcode, status, retval) of a proxy reply body.
    pub fn proxy_fields(&self) -> (u64, i64, u64) {
        (le64(&self.body, 0), le64(&self.body, 8) as i64, le64(&self.body, 16))
    }
}

/// A REQ_EVENT message (target to host): header, data, checksum over both. Not used by the loader yet; here so a
/// hypervisor mode can send mmio and irq traces the way m1n1 does.
pub fn encode_event(event_type: u16, data: &[u8]) -> alloc::vec::Vec<u8> {
    let mut out = alloc::vec::Vec::with_capacity(12 + data.len());
    out.extend_from_slice(&REQ_EVENT.to_le_bytes());
    out.extend_from_slice(&(data.len() as u16).to_le_bytes());
    out.extend_from_slice(&event_type.to_le_bytes());
    out.extend_from_slice(data);
    let c = checksum(&out);
    out.extend_from_slice(&c.to_le_bytes());
    out
}

/// What one input byte did to the receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fed {
    /// Not (yet) part of a whole packet.
    Nothing,
    /// The byte completed the magic of a packet: the next 60 bytes belong to it.
    Started,
    Packet(Request),
    /// A whole packet arrived with a wrong checksum; the answer is ST_CSUMERR with this type.
    BadChecksum(u32),
}

/// Finds requests in a byte stream like m1n1's uartproxy_run: a window of the last four bytes until its low three
/// bytes read FF 55 AA, then the 60 bytes after them. Bytes between packets are left to the caller (console text).
#[derive(Clone, Debug)]
pub struct Framer {
    window: u32,
    buf: [u8; REQ_SIZE],
    have: usize,
}

impl Default for Framer {
    fn default() -> Self {
        Framer { window: 0, buf: [0; REQ_SIZE], have: 0 }
    }
}

impl Framer {
    pub fn new() -> Framer {
        Framer::default()
    }

    /// True while the bytes of a packet are being collected (they are not console text).
    pub fn collecting(&self) -> bool {
        self.have != 0
    }

    /// Drops a half-received packet (the line went quiet in the middle of one).
    pub fn reset(&mut self) {
        self.window = 0;
        self.have = 0;
    }

    pub fn feed(&mut self, b: u8) -> Fed {
        if self.have == 0 {
            self.window = self.window >> 8 | (b as u32) << 24;
            if self.window & 0x00ff_ffff != 0x00AA_55FF {
                return Fed::Nothing;
            }
            self.buf[..4].copy_from_slice(&self.window.to_le_bytes());
            self.have = 4;
            return Fed::Started;
        }
        self.buf[self.have] = b;
        self.have += 1;
        if self.have < REQ_SIZE {
            return Fed::Nothing;
        }
        self.have = 0;
        self.window = 0;
        let kind = u32::from_le_bytes(self.buf[..4].try_into().unwrap());
        if checksum(&self.buf[..60]) != u32::from_le_bytes(self.buf[60..].try_into().unwrap()) {
            return Fed::BadChecksum(kind);
        }
        Fed::Packet(Request { kind, body: self.buf[4..60].try_into().unwrap() })
    }
}
