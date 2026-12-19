//! The screen of the PC, with no GPU driver: the firmware's framebuffer through DRM dumb buffers (simpledrm), or
//! through the old framebuffer device when there is no DRM. Only the rows that changed are copied.

use crate::render::Canvas;
use drm::buffer::DrmFourcc;
use drm::control::{connector, dumbbuffer::DumbBuffer, framebuffer, ClipRect, Device as ControlDevice};
use drm::Device as _;
use std::fs::{File, OpenOptions};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};

struct Card(File);
impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl drm::Device for Card {}
impl ControlDevice for Card {}

enum Kind {
    Drm { card: Card, db: DumbBuffer, fb: framebuffer::Handle },
    Fb { map: *mut u8, len: usize, bpp: usize },
}

pub struct Display {
    kind: Kind,
    pub width: usize,
    pub height: usize,
    stride: usize,
    /// what is on the screen now, to find what changed
    shown: Vec<[u8; 4]>,
    cursor_at: Option<(i32, i32)>,
    pub name: String,
}

// the mapping is ours alone and lives as long as the display
unsafe impl Send for Display {}

/// The arrow, one character a pixel: X ink, . paper, space nothing.
const ARROW: [&str; 17] = [
    "X           ",
    "XX          ",
    "X.X         ",
    "X..X        ",
    "X...X       ",
    "X....X      ",
    "X.....X     ",
    "X......X    ",
    "X.......X   ",
    "X........X  ",
    "X.....XXXXX ",
    "X..X..X     ",
    "X.X X..X    ",
    "XX  X..X    ",
    "X    X..X   ",
    "     X..X   ",
    "      XX    ",
];

impl Display {
    pub fn open() -> Result<Display, String> {
        let mut why = vec![];
        for n in 0..4 {
            match Self::open_drm(&format!("/dev/dri/card{n}")) {
                Ok(d) => return Ok(d),
                Err(e) => why.push(format!("card{n}: {e}")),
            }
        }
        match Self::open_fb("/dev/fb0") {
            Ok(d) => Ok(d),
            Err(e) => Err(format!("no screen to draw on ({}; fb0: {e})", why.join("; "))),
        }
    }

    fn open_drm(path: &str) -> Result<Display, String> {
        let e = |x: std::io::Error| x.to_string();
        let card = Card(OpenOptions::new().read(true).write(true).open(path).map_err(e)?);
        let res = card.resource_handles().map_err(e)?;
        let conn = res.connectors().iter().filter_map(|&c| card.get_connector(c, true).ok()).find(|c| c.state() == connector::State::Connected && !c.modes().is_empty()).ok_or("no connected screen")?;
        // the firmware's mode: simpledrm has exactly one, and it is the one the screen is already in
        let mode = conn.modes().iter().find(|m| m.mode_type().contains(drm::control::ModeTypeFlags::PREFERRED)).copied().unwrap_or(conn.modes()[0]);
        let crtc = conn.current_encoder().and_then(|en| card.get_encoder(en).ok()).and_then(|en| en.crtc()).or_else(|| res.crtcs().first().copied()).ok_or("no CRTC")?;
        let (w, h) = (mode.size().0 as u32, mode.size().1 as u32);
        let db = card.create_dumb_buffer((w, h), DrmFourcc::Xrgb8888, 32).map_err(e)?;
        let fb = card.add_framebuffer(&db, 24, 32).map_err(e)?;
        card.set_crtc(crtc, Some(fb), (0, 0), &[conn.handle()], Some(mode)).map_err(e)?;
        let stride = drm::buffer::Buffer::pitch(&db) as usize;
        let driver = card.get_driver().map(|d| d.name().to_string_lossy().into_owned()).unwrap_or_default();
        Ok(Display { kind: Kind::Drm { card, db, fb }, width: w as usize, height: h as usize, stride, shown: vec![], cursor_at: None, name: format!("{path} ({driver}) {w}x{h}") })
    }

    fn open_fb(path: &str) -> Result<Display, String> {
        let f = OpenOptions::new().read(true).write(true).open(path).map_err(|e| e.to_string())?;
        let (mut var, mut fix) = ([0u32; 40], [0u8; 80]);
        // FBIOGET_VSCREENINFO, FBIOGET_FSCREENINFO
        if unsafe { libc::ioctl(f.as_raw_fd(), 0x4600 as libc::Ioctl, var.as_mut_ptr()) } != 0 || unsafe { libc::ioctl(f.as_raw_fd(), 0x4602 as libc::Ioctl, fix.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let (w, h, bpp) = (var[0] as usize, var[1] as usize, var[6] as usize);
        let stride = u32::from_ne_bytes(fix[48..52].try_into().unwrap()) as usize;
        if !(bpp == 32 || bpp == 16) || w == 0 || h == 0 {
            return Err(format!("a {bpp} bit framebuffer is not supported"));
        }
        let len = stride * h;
        let map = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, f.as_raw_fd(), 0) };
        if map == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(Display { kind: Kind::Fb { map: map.cast(), len, bpp }, width: w, height: h, stride, shown: vec![], cursor_at: None, name: format!("{path} {w}x{h} {bpp} bit") })
    }

    /// Shows the canvas, with the pointer's arrow at `cursor` (in pixels) when there is a pointer.
    pub fn present(&mut self, canvas: &Canvas, cursor: Option<(i32, i32)>, scale: usize) {
        let (w, h) = (self.width.min(canvas.width), self.height.min(canvas.height));
        let first = self.shown.len() != canvas.pixels.len();
        if first {
            self.shown = vec![[0, 0, 0, 0]; canvas.pixels.len()];
        }
        // rows that differ from what is shown, and the rows under the arrow before and now
        let ch = (ARROW.len() * scale) as i32;
        let mut dirty: Option<(usize, usize)> = None;
        fn mark(dirty: &mut Option<(usize, usize)>, a: usize, b: usize) {
            *dirty = Some(dirty.map_or((a, b), |(x, y)| (x.min(a), y.max(b))));
        }
        for y in 0..h {
            let r = y * canvas.width..y * canvas.width + w;
            if first || canvas.pixels[r.clone()] != self.shown[r.clone()] {
                mark(&mut dirty, y, y + 1);
                self.shown[r.clone()].copy_from_slice(&canvas.pixels[r]);
            }
        }
        if cursor != self.cursor_at {
            for c in [self.cursor_at, cursor].into_iter().flatten() {
                let (a, b) = (c.1.clamp(0, h as i32) as usize, (c.1 + ch).clamp(0, h as i32) as usize);
                if b > a {
                    mark(&mut dirty, a, b);
                }
            }
        } else if let (Some(c), Some((a, b))) = (cursor, dirty) {
            // the arrow is redrawn if its rows were repainted
            if (c.1 as usize) < b && (c.1 + ch) as usize > a {
                mark(&mut dirty, (c.1.max(0) as usize).min(h), ((c.1 + ch).max(0) as usize).min(h));
            }
        }
        self.cursor_at = cursor;
        let Some((y0, y1)) = dirty else { return };
        let stride = self.stride;
        let draw = |mem: &mut [u8], bpp: usize| {
            for y in y0..y1 {
                let src = &canvas.pixels[y * canvas.width..y * canvas.width + w];
                let row = &mut mem[y * stride..];
                if bpp == 32 {
                    // [b, g, r, a] is the byte order of XRGB8888: a straight copy
                    let bytes = unsafe { std::slice::from_raw_parts(src.as_ptr().cast::<u8>(), w * 4) };
                    row[..w * 4].copy_from_slice(bytes);
                } else {
                    for (x, p) in src.iter().enumerate() {
                        let v = ((p[2] as u16 >> 3) << 11) | ((p[1] as u16 >> 2) << 5) | (p[0] as u16 >> 3);
                        row[x * 2..x * 2 + 2].copy_from_slice(&v.to_le_bytes());
                    }
                }
            }
            if let Some((cx, cy)) = cursor {
                for (ay, line) in ARROW.iter().enumerate() {
                    for (ax, c) in line.bytes().enumerate() {
                        let color: [u8; 3] = match c {
                            b'X' => [0x11, 0x11, 0x11],
                            b'.' => [0xff, 0xff, 0xff],
                            _ => continue,
                        };
                        for sy in 0..scale {
                            for sx in 0..scale {
                                let (x, y) = (cx + (ax * scale + sx) as i32, cy + (ay * scale + sy) as i32);
                                if x < 0 || y < 0 || x as usize >= w || y as usize >= h {
                                    continue;
                                }
                                let o = y as usize * stride + x as usize * bpp / 8;
                                if bpp == 32 {
                                    mem[o..o + 3].copy_from_slice(&color);
                                } else {
                                    let v = ((color[2] as u16 >> 3) << 11) | ((color[1] as u16 >> 2) << 5) | (color[0] as u16 >> 3);
                                    mem[o..o + 2].copy_from_slice(&v.to_le_bytes());
                                }
                            }
                        }
                    }
                }
            }
        };
        match &mut self.kind {
            Kind::Drm { card, db, fb } => {
                if let Ok(mut map) = card.map_dumb_buffer(db) {
                    draw(map.as_mut(), 32);
                }
                // simpledrm copies from its shadow to the real framebuffer when told what changed
                let _ = card.dirty_framebuffer(*fb, &[ClipRect::new(0, y0 as u16, w as u16, y1 as u16)]);
            }
            Kind::Fb { map, len, bpp } => draw(unsafe { std::slice::from_raw_parts_mut(*map, *len) }, *bpp),
        }
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        if let Kind::Fb { map, len, .. } = &self.kind {
            unsafe { libc::munmap(map.cast(), *len) };
        }
    }
}
