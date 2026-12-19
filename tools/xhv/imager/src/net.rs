// SPDX-License-Identifier: MIT
//! Just enough network for the imager: bring the links up, DHCP over a packet socket (works before the interface
//! has an address, whatever the server does with the broadcast flag), set the address, and HTTP/1.1 GET (with a
//! byte range) and POST over std's TcpStream.

use crate::say;
use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::os::raw::{c_int, c_ulong, c_void};
use std::time::{Duration, Instant};

extern "C" {
    fn socket(domain: c_int, ty: c_int, proto: c_int) -> c_int;
    fn bind(fd: c_int, addr: *const c_void, len: u32) -> c_int;
    fn sendto(fd: c_int, buf: *const c_void, len: usize, flags: c_int, addr: *const c_void, alen: u32) -> isize;
    fn recv(fd: c_int, buf: *mut c_void, len: usize, flags: c_int) -> isize;
    fn setsockopt(fd: c_int, level: c_int, name: c_int, val: *const c_void, len: u32) -> c_int;
    fn ioctl(fd: c_int, req: c_ulong, ...) -> c_int;
    fn close(fd: c_int) -> c_int;
}

const AF_INET: c_int = 2;
const AF_PACKET: c_int = 17;
const SOCK_DGRAM: c_int = 2;
const ETH_P_IP: u16 = 0x0800;
const SOL_SOCKET: c_int = 1;
const SO_RCVTIMEO: c_int = 20;
const SIOCGIFFLAGS: c_ulong = 0x8913;
const SIOCSIFFLAGS: c_ulong = 0x8914;
const SIOCSIFADDR: c_ulong = 0x8916;
const SIOCSIFNETMASK: c_ulong = 0x891c;

#[repr(C)]
struct SockaddrLl {
    family: u16,
    protocol: u16,
    ifindex: i32,
    hatype: u16,
    pkttype: u8,
    halen: u8,
    addr: [u8; 8],
}

#[repr(C)]
struct IfReq {
    name: [u8; 16],
    data: [u8; 24],
}

fn ifreq(name: &str) -> IfReq {
    let mut r = IfReq { name: [0; 16], data: [0; 24] };
    r.name[..name.len().min(15)].copy_from_slice(&name.as_bytes()[..name.len().min(15)]);
    r
}

fn sockaddr_in(ip: [u8; 4]) -> [u8; 16] {
    let mut s = [0u8; 16];
    s[0..2].copy_from_slice(&(AF_INET as u16).to_ne_bytes());
    s[4..8].copy_from_slice(&ip);
    s
}

fn link_up(ifname: &str) {
    unsafe {
        let fd = socket(AF_INET, SOCK_DGRAM, 0);
        let mut r = ifreq(ifname);
        ioctl(fd, SIOCGIFFLAGS, &mut r);
        let flags = u16::from_ne_bytes([r.data[0], r.data[1]]) | 1 | 0x40; // IFF_UP | IFF_RUNNING
        r.data[0..2].copy_from_slice(&flags.to_ne_bytes());
        ioctl(fd, SIOCSIFFLAGS, &mut r);
        close(fd);
    }
}

fn set_addr(ifname: &str, ip: [u8; 4], mask: [u8; 4]) -> bool {
    unsafe {
        let fd = socket(AF_INET, SOCK_DGRAM, 0);
        let mut r = ifreq(ifname);
        r.data[..16].copy_from_slice(&sockaddr_in(ip));
        let a = ioctl(fd, SIOCSIFADDR, &mut r);
        let mut r = ifreq(ifname);
        r.data[..16].copy_from_slice(&sockaddr_in(mask));
        let b = ioctl(fd, SIOCSIFNETMASK, &mut r);
        close(fd);
        a == 0 && b == 0
    }
}

/// Before Linux powers the PC off: arm Wake-on-LAN (magic packet) on every interface. The NIC drivers otherwise
/// leave it disarmed at shutdown, and the lab could not wake the PC again without a mains cut.
pub fn arm_wol() {
    const SIOCETHTOOL: c_ulong = 0x8946;
    const ETHTOOL_SWOL: u32 = 0x6;
    const WAKE_MAGIC: u32 = 1 << 5;
    for e in fs::read_dir("/sys/class/net").into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == "lo" {
            continue;
        }
        // struct ethtool_wolinfo { cmd, supported, wolopts, sopass[6] }
        let mut wol = [0u8; 20];
        wol[0..4].copy_from_slice(&ETHTOOL_SWOL.to_ne_bytes());
        wol[8..12].copy_from_slice(&WAKE_MAGIC.to_ne_bytes());
        unsafe {
            let fd = socket(AF_INET, SOCK_DGRAM, 0);
            let mut r = ifreq(&name);
            r.data[..8].copy_from_slice(&(wol.as_mut_ptr() as u64).to_ne_bytes());
            let rc = ioctl(fd, SIOCETHTOOL, &mut r);
            close(fd);
            say!("imager: wake-on-lan (magic) on {}: {}", name, if rc == 0 { "armed" } else { "not supported" });
        }
    }
}

fn csum(d: &[u8]) -> u16 {
    let mut s: u32 = 0;
    for c in d.chunks(2) {
        s += u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]) as u32;
    }
    while s > 0xffff {
        s = (s & 0xffff) + (s >> 16);
    }
    !(s as u16)
}

fn dhcp_msg(mac: [u8; 6], xid: u32, kind: u8, extra: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; 240];
    b[0] = 1;
    b[1] = 1;
    b[2] = 6;
    b[4..8].copy_from_slice(&xid.to_be_bytes());
    b[10] = 0x80; // broadcast flag
    b[28..34].copy_from_slice(&mac);
    b[236..240].copy_from_slice(&[99, 130, 83, 99]);
    b.extend_from_slice(&[53, 1, kind]);
    b.extend_from_slice(&[55, 3, 1, 3, 6]);
    b.extend_from_slice(extra);
    b.push(255);
    b
}

/// IPv4 + UDP around a DHCP message, 0.0.0.0:68 -> 255.255.255.255:67.
fn ip_udp(payload: &[u8]) -> Vec<u8> {
    let ulen = 8 + payload.len();
    let tlen = 20 + ulen;
    let mut p = vec![0u8; 20];
    p[0] = 0x45;
    p[2..4].copy_from_slice(&(tlen as u16).to_be_bytes());
    p[8] = 64;
    p[9] = 17;
    p[16..20].copy_from_slice(&[255; 4]);
    let c = csum(&p);
    p[10..12].copy_from_slice(&c.to_be_bytes());
    p.extend_from_slice(&68u16.to_be_bytes());
    p.extend_from_slice(&67u16.to_be_bytes());
    p.extend_from_slice(&(ulen as u16).to_be_bytes());
    p.extend_from_slice(&[0, 0]);
    p.extend_from_slice(payload);
    p
}

struct Offer {
    yiaddr: [u8; 4],
    server: [u8; 4],
    mask: [u8; 4],
    kind: u8,
}

fn parse_reply(pkt: &[u8], xid: u32, mac: [u8; 6]) -> Option<Offer> {
    let ihl = ((*pkt.first()? & 0xf) as usize) * 4;
    if pkt.len() < ihl + 8 + 240 || pkt[9] != 17 || u16::from_be_bytes([pkt[ihl + 2], pkt[ihl + 3]]) != 68 {
        return None;
    }
    let d = &pkt[ihl + 8..];
    if d[0] != 2 || u32::from_be_bytes(d[4..8].try_into().ok()?) != xid || d[28..34] != mac || d[236..240] != [99, 130, 83, 99] {
        return None;
    }
    let mut o = Offer { yiaddr: d[16..20].try_into().ok()?, server: [0; 4], mask: [255, 255, 255, 0], kind: 0 };
    let mut i = 240;
    while i + 1 < d.len() && d[i] != 255 {
        if d[i] == 0 {
            i += 1;
            continue;
        }
        let (t, l) = (d[i], d[i + 1] as usize);
        let v = d.get(i + 2..i + 2 + l)?;
        match (t, l) {
            (53, 1) => o.kind = v[0],
            (54, 4) => o.server.copy_from_slice(v),
            (1, 4) => o.mask.copy_from_slice(v),
            _ => {}
        }
        i += 2 + l;
    }
    Some(o)
}

fn dhcp_on(ifname: &str, deadline: Instant) -> Option<([u8; 4], [u8; 4])> {
    let ifindex: i32 = fs::read_to_string(format!("/sys/class/net/{ifname}/ifindex")).ok()?.trim().parse().ok()?;
    let mut mac = [0u8; 6];
    let ms = fs::read_to_string(format!("/sys/class/net/{ifname}/address")).ok()?;
    for (i, p) in ms.trim().split(':').enumerate().take(6) {
        mac[i] = u8::from_str_radix(p, 16).ok()?;
    }
    let fd = unsafe { socket(AF_PACKET, SOCK_DGRAM, (ETH_P_IP.to_be()) as c_int) };
    if fd < 0 {
        return None;
    }
    let mut sll = SockaddrLl { family: AF_PACKET as u16, protocol: ETH_P_IP.to_be(), ifindex, hatype: 0, pkttype: 0, halen: 6, addr: [0xff; 8] };
    let tv: [i64; 2] = [0, 300_000];
    unsafe {
        bind(fd, &sll as *const _ as *const c_void, std::mem::size_of::<SockaddrLl>() as u32);
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, tv.as_ptr() as *const c_void, 16);
    }
    sll.addr = [0xff; 8];
    let xid = (Instant::now().elapsed().as_nanos() as u32) ^ u32::from_be_bytes([mac[2], mac[3], mac[4], mac[5]]);
    let send = |m: &[u8]| unsafe {
        let f = ip_udp(m);
        sendto(fd, f.as_ptr() as *const c_void, f.len(), 0, &sll as *const _ as *const c_void, std::mem::size_of::<SockaddrLl>() as u32)
    };
    let mut buf = vec![0u8; 2048];
    let mut result = None;
    'outer: while Instant::now() < deadline {
        send(&dhcp_msg(mac, xid, 1, &[]));
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(3) {
            let n = unsafe { recv(fd, buf.as_mut_ptr() as *mut c_void, buf.len(), 0) };
            if n <= 0 {
                continue;
            }
            let Some(o) = parse_reply(&buf[..n as usize], xid, mac) else { continue };
            if o.kind != 2 {
                continue;
            }
            let mut ex = vec![50, 4];
            ex.extend_from_slice(&o.yiaddr);
            ex.extend_from_slice(&[54, 4]);
            ex.extend_from_slice(&o.server);
            send(&dhcp_msg(mac, xid, 3, &ex));
            let t2 = Instant::now();
            while t2.elapsed() < Duration::from_secs(3) {
                let n = unsafe { recv(fd, buf.as_mut_ptr() as *mut c_void, buf.len(), 0) };
                if n <= 0 {
                    continue;
                }
                if let Some(a) = parse_reply(&buf[..n as usize], xid, mac) {
                    if a.kind == 5 {
                        result = Some((a.yiaddr, a.mask));
                        break 'outer;
                    }
                    if a.kind == 6 {
                        break;
                    }
                }
            }
        }
    }
    unsafe { close(fd) };
    result
}

/// DHCP on every Ethernet interface with a carrier until one gets an address: (address, interface).
pub fn dhcp_any(limit: Duration) -> Result<(String, String), String> {
    let deadline = Instant::now() + limit;
    let ifs: Vec<String> = fs::read_dir("/sys/class/net")
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "lo")
        .collect();
    if ifs.is_empty() {
        return Err("no network interface (no driver for the NIC?)".into());
    }
    for i in &ifs {
        link_up(i);
    }
    while Instant::now() < deadline {
        for i in &ifs {
            if fs::read_to_string(format!("/sys/class/net/{i}/carrier")).map(|c| c.trim() == "1").unwrap_or(false) {
                let per = (Instant::now() + Duration::from_secs(15)).min(deadline);
                if let Some((ip, mask)) = dhcp_on(i, per) {
                    if set_addr(i, ip, mask) {
                        return Ok((Ipv4Addr::from(ip).to_string(), i.clone()));
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    say!("imager: interfaces: {}", ifs.join(" "));
    Err("no DHCP lease on any interface".into())
}

fn request(srv: &str, head: &str, body: &[u8]) -> Result<Vec<u8>, String> {
    let mut last = String::new();
    for attempt in 0..5 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(1));
        }
        let mut s = match TcpStream::connect(srv) {
            Ok(s) => s,
            Err(e) => {
                last = format!("connect {srv}: {e}");
                continue;
            }
        };
        s.set_read_timeout(Some(Duration::from_secs(30))).ok();
        if s.write_all(head.as_bytes()).and_then(|_| s.write_all(body)).is_err() {
            last = "send failed".into();
            continue;
        }
        let mut resp = Vec::new();
        if s.read_to_end(&mut resp).is_err() {
            last = "receive failed".into();
            continue;
        }
        let Some(he) = resp.windows(4).position(|w| w == b"\r\n\r\n") else {
            last = "no http header".into();
            continue;
        };
        let header = String::from_utf8_lossy(&resp[..he]).to_string();
        let status: u32 = header.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        let data = resp[he + 4..].to_vec();
        let clen = header
            .lines()
            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)));
        if status != 200 && status != 206 {
            return Err(format!("{}: http {}", head.lines().next().unwrap_or(""), status));
        }
        if clen.is_some_and(|c| c != data.len()) {
            last = format!("short body ({} of {:?})", data.len(), clen);
            continue;
        }
        return Ok(data);
    }
    Err(last)
}

pub fn get(srv: &str, path: &str, range: Option<(u64, u64)>) -> Result<Vec<u8>, String> {
    let r = range.map(|(a, b)| format!("Range: bytes={a}-{b}\r\n")).unwrap_or_default();
    request(srv, &format!("GET {path} HTTP/1.1\r\nHost: {srv}\r\n{r}Connection: close\r\n\r\n"), b"")
}

pub fn post(srv: &str, path: &str, body: &[u8]) -> Result<Vec<u8>, String> {
    request(
        srv,
        &format!("POST {path} HTTP/1.1\r\nHost: {srv}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()),
        body,
    )
}
