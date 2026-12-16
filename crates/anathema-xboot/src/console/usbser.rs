//! USB serial adapters the console drives through the firmware's EFI_USB_IO_PROTOCOL: which device is which kind,
//! the control requests that set it up (115200 8N1, DTR and RTS on) and what its bulk-in packets carry.
//!
//! Written from the vendors' public documents: FTDI AN232B-05 (baud divisors) and the D2XX request numbers, Silicon
//! Labs AN571 (CP210x), the WCH CH340/CH341 request set, the USB CDC PSTN 1.2 class requests (SET_LINE_CODING,
//! SET_CONTROL_LINE_STATE), which the PL2303 also takes, plus the PL2303 vendor start-up writes. Only FTDI is
//! exercised in QEMU (its usb-serial model); the others are checked against these documents in the unit tests.

use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// FTDI FT232R/BM/FT-X, FT2232/4232/232H. `h_clock`: the chip has the 120 MHz (H series) clock; `port`: 1-based
    /// port of a multi-port chip, 0 on single-port chips; `multi`: the baud index carries the port.
    Ftdi { h_clock: bool, port: u8, multi: bool },
    /// Silicon Labs CP210x; `iface` is the interface the requests address.
    Cp210x { iface: u8 },
    /// WCH CH340/CH341.
    Ch34x,
    /// Prolific PL2303; `hxn`: the newer HXN/G chips (other vendor start-up).
    Pl2303 { hxn: bool },
    /// CDC-ACM: the data interface found, `comm` is the communication interface the class requests go to.
    CdcAcm { comm: u8 },
}

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Ftdi { .. } => "ftdi",
            Kind::Cp210x { .. } => "cp210x",
            Kind::Ch34x => "ch34x",
            Kind::Pl2303 { .. } => "pl2303",
            Kind::CdcAcm { .. } => "cdc-acm",
        }
    }
}

/// What the firmware tells about one USB interface (a UsbIo handle is one interface).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Ident {
    pub vid: u16,
    pub pid: u16,
    pub bcd_device: u16,
    pub dev_class: u8,
    pub if_number: u8,
    pub if_class: u8,
    pub if_subclass: u8,
    pub if_protocol: u8,
}

const FTDI_PIDS: [u16; 7] = [0x6001, 0x6006, 0x6010, 0x6011, 0x6014, 0x6015, 0x6017];
const CP210X_PIDS: [u16; 6] = [0xea60, 0xea61, 0xea63, 0xea70, 0xea71, 0xea80];
const CH34X_PIDS: [u16; 4] = [0x7523, 0x7522, 0x5523, 0x55d4];
// 067b: Prolific's own ids; 23a3/23b3/23c3/23d3/23e3/23f3 are the HXN family
const PL2303_PIDS: [u16; 9] = [0x2303, 0x2304, 0x23a3, 0x23b3, 0x23c3, 0x23d3, 0x23e3, 0x23f3, 0x23c5];

/// The adapter behind this interface, or None. A CDC-ACM device is driven from its data interface (class 0x0a);
/// its communication interface is taken to be the one before it, which is how every ACM device numbers them (the
/// union descriptor says so explicitly; the caller can correct `comm` when it read it).
pub fn identify(id: &Ident) -> Option<Kind> {
    match id.vid {
        0x0403 if FTDI_PIDS.contains(&id.pid) && id.if_class == 0xff => {
            // bcdDevice names the chip: 0x0500 FT2232C/D, 0x0700 FT2232H, 0x0800 FT4232H, 0x0900 FT232H
            let h_clock = matches!(id.bcd_device >> 8, 0x07 | 0x08 | 0x09);
            let multi = matches!(id.bcd_device >> 8, 0x05 | 0x07 | 0x08 | 0x09);
            Some(Kind::Ftdi { h_clock, port: if multi { id.if_number + 1 } else { 0 }, multi })
        }
        0x10c4 if CP210X_PIDS.contains(&id.pid) && id.if_class == 0xff => Some(Kind::Cp210x { iface: id.if_number }),
        0x1a86 if CH34X_PIDS.contains(&id.pid) && id.if_class == 0xff => Some(Kind::Ch34x),
        0x067b if PL2303_PIDS.contains(&id.pid) && id.if_number == 0 => {
            Some(Kind::Pl2303 { hxn: id.pid != 0x2303 && id.pid != 0x2304 })
        }
        _ if id.if_class == 0x0a && id.if_number > 0 => Some(Kind::CdcAcm { comm: id.if_number - 1 }),
        _ => None,
    }
}

/// One control transfer. `data_in` > 0: a device-to-host request reading that many bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ctl {
    pub request_type: u8,
    pub request: u8,
    pub value: u16,
    pub index: u16,
    pub data: Vec<u8>,
    pub data_in: u16,
}

fn out(request_type: u8, request: u8, value: u16, index: u16, data: &[u8]) -> Ctl {
    Ctl { request_type, request, value, index, data: data.to_vec(), data_in: 0 }
}

fn inp(request_type: u8, request: u8, value: u16, index: u16, len: u16) -> Ctl {
    Ctl { request_type, request, value, index, data: Vec::new(), data_in: len }
}

// bmRequestType values
const VENDOR_DEV_OUT: u8 = 0x40;
const VENDOR_DEV_IN: u8 = 0xc0;
const VENDOR_IF_OUT: u8 = 0x41;
const CLASS_IF_OUT: u8 = 0x21;

/// FTDI baud divisor (AN232B-05): the base clock divided by an integer plus eighths, the eighths coded as
/// 0, 1/8 = 3, 1/4 = 2, 3/8 = 4, 1/2 = 1, 5/8 = 5, 3/4 = 6, 7/8 = 7 in bits 14..16; bit 17 picks the 12 MHz base of
/// the H chips. Returns (wValue, high bits for wIndex).
pub fn ftdi_divisor(baud: u32, h_clock: bool) -> (u16, u16) {
    const CODE: [u32; 8] = [0, 3, 2, 4, 1, 5, 6, 7];
    let base: u64 = if h_clock { 12_000_000 } else { 3_000_000 };
    let baud = baud.max(1) as u64;
    // eighths of the divisor, rounded to nearest
    let mut e = (base * 8 * 2 / baud + 1) / 2;
    let enc: u32 = if !h_clock && e <= 8 {
        0 // divisor 1: 3 Mbaud
    } else if !h_clock && e <= 12 {
        1 // divisor 1.5: 2 Mbaud
    } else {
        e = e.clamp(16, 0x3fff * 8 + 7);
        let int = (e / 8) as u32;
        int | CODE[(e % 8) as usize] << 14
    };
    let enc = if h_clock { enc | 1 << 17 } else { enc };
    (enc as u16, (enc >> 16) as u16)
}

/// CH34x baud setting for register 0x1312: 48 MHz / (2^(12 - 3*ps - f) * div), ps 0..3, f 0..1, div 2..256 stored as
/// 256 - div; bit 7 turns the prescaler on. Returns the wIndex of the register write (divisor << 8 | flags).
pub fn ch34x_divisor(baud: u32) -> u16 {
    let baud = baud.max(1) as u64;
    let mut best = (u64::MAX, 0u16);
    for ps in (0..4u32).rev() {
        // f = 0 first: an equal rate with f = 1 is not taken
        for f in 0..2u32 {
            let shift = 12 - 3 * ps - f;
            let unit = 1u64 << shift;
            let div = (48_000_000 + unit * baud / 2) / (unit * baud);
            if !(2..=256).contains(&div) {
                continue;
            }
            let got = 48_000_000 / (unit * div);
            let err = got.abs_diff(baud);
            if err < best.0 {
                best = (err, ((256 - div) as u16) << 8 | 0x80 | (f as u16) << 2 | ps as u16);
            }
        }
    }
    best.1
}

/// Line coding for SET_LINE_CODING: baud, 1 stop bit, no parity, 8 data bits.
pub fn line_coding(baud: u32) -> [u8; 7] {
    let b = baud.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0, 0, 8]
}

/// The requests that change the baud rate only.
pub fn baud_requests(kind: &Kind, baud: u32) -> Vec<Ctl> {
    match *kind {
        Kind::Ftdi { h_clock, port, multi } => {
            let (value, hi) = ftdi_divisor(baud, h_clock);
            let index = if multi { hi << 8 | port as u16 } else { hi };
            alloc::vec![out(VENDOR_DEV_OUT, 3, value, index, &[])]
        }
        Kind::Cp210x { iface } => alloc::vec![out(VENDOR_IF_OUT, 0x1e, 0, iface as u16, &baud.to_le_bytes())],
        Kind::Ch34x => alloc::vec![out(VENDOR_DEV_OUT, 0x9a, 0x1312, ch34x_divisor(baud), &[])],
        Kind::Pl2303 { .. } => alloc::vec![out(CLASS_IF_OUT, 0x20, 0, 0, &line_coding(baud))],
        Kind::CdcAcm { comm } => alloc::vec![out(CLASS_IF_OUT, 0x20, 0, comm as u16, &line_coding(baud))],
    }
}

/// What makes a freshly enumerated adapter receive at `baud`, 8N1, without changing anything the device at the other
/// end can notice: no modem lines (DTR resets an Arduino), no data. Until a client wakes the loader on it, an adapter
/// is only listened to.
pub fn listen_requests(kind: &Kind, baud: u32) -> Vec<Ctl> {
    let mut v = Vec::new();
    match *kind {
        Kind::Ftdi { port, .. } => {
            let p = port as u16;
            v.push(out(VENDOR_DEV_OUT, 2, 0, p, &[])); // SET_FLOW_CTRL: none
            v.push(out(VENDOR_DEV_OUT, 4, 0x0008, p, &[])); // SET_DATA: 8 bits, no parity, 1 stop
            v.extend(baud_requests(kind, baud));
            v.push(out(VENDOR_DEV_OUT, 9, 2, p, &[])); // SET_LATENCY_TIMER: 2 ms, so input comes quickly
        }
        Kind::Cp210x { iface } => {
            let i = iface as u16;
            v.push(out(VENDOR_IF_OUT, 0x00, 1, i, &[])); // IFC_ENABLE
            v.push(out(VENDOR_IF_OUT, 0x03, 0x0800, i, &[])); // SET_LINE_CTL: 8 bits, no parity, 1 stop
            v.extend(baud_requests(kind, baud));
        }
        Kind::Ch34x => {
            v.push(inp(VENDOR_DEV_IN, 0x5f, 0, 0, 2)); // chip version
            v.push(out(VENDOR_DEV_OUT, 0xa1, 0, 0, &[])); // serial init
            v.extend(baud_requests(kind, baud));
            v.push(out(VENDOR_DEV_OUT, 0x9a, 0x2518, 0x00c3, &[])); // LCR: receiver and transmitter on, 8N1
        }
        Kind::Pl2303 { hxn } => {
            if !hxn {
                // the vendor start-up sequence of the HX family
                for &(rd, value, index) in &[
                    (true, 0x8484u16, 0u16),
                    (false, 0x0404, 0),
                    (true, 0x8484, 0),
                    (true, 0x8383, 0),
                    (true, 0x8484, 0),
                    (false, 0x0404, 1),
                    (true, 0x8484, 0),
                    (true, 0x8383, 0),
                    (false, 0x0000, 1),
                    (false, 0x0001, 0),
                    (false, 0x0002, 0x44),
                ] {
                    v.push(if rd { inp(VENDOR_DEV_IN, 1, value, index, 1) } else { out(VENDOR_DEV_OUT, 1, value, index, &[]) });
                }
            }
            v.extend(baud_requests(kind, baud));
        }
        Kind::CdcAcm { .. } => v.extend(baud_requests(kind, baud)),
    }
    v
}

/// Once our client woke the loader on this adapter: DTR and RTS on, as a terminal program does.
pub fn wake_requests(kind: &Kind) -> Vec<Ctl> {
    match *kind {
        Kind::Ftdi { port, .. } => alloc::vec![out(VENDOR_DEV_OUT, 1, 0x0303, port as u16, &[])], // SET_MODEM_CTRL
        Kind::Cp210x { iface } => alloc::vec![out(VENDOR_IF_OUT, 0x07, 0x0303, iface as u16, &[])], // SET_MHS
        // modem control, active low: DTR (bit 5) and RTS (bit 6)
        Kind::Ch34x => alloc::vec![out(VENDOR_DEV_OUT, 0xa4, !(0x20u16 | 0x40) & 0xff, 0, &[])],
        Kind::Pl2303 { .. } => alloc::vec![out(CLASS_IF_OUT, 0x22, 0x0003, 0, &[])], // SET_CONTROL_LINE_STATE
        Kind::CdcAcm { comm } => alloc::vec![out(CLASS_IF_OUT, 0x22, 0x0003, comm as u16, &[])],
    }
}

/// The received characters in one bulk-in transfer: FTDI chips start every max-packet chunk with two status bytes
/// (modem and line status), the others send bare data.
pub fn strip_in(kind: &Kind, data: &[u8], max_packet: usize, out: &mut Vec<u8>) {
    match kind {
        Kind::Ftdi { .. } => {
            for chunk in data.chunks(max_packet.max(3)) {
                if chunk.len() > 2 {
                    out.extend_from_slice(&chunk[2..]);
                }
            }
        }
        _ => out.extend_from_slice(data),
    }
}
