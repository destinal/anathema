//! Keyboards, mice, touchpads and touchscreens, read straight from the kernel's event devices. No libinput (it
//! needs libudev, which is LGPL): what an installer needs of a pointer is small enough to do here.

use crate::keymap::{Mods, Typist};
use egui::{Event, Key, Modifiers, PointerButton};
use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::Instant;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;
const BTN_LEFT: u16 = 0x110;
const KEY_POWER: u16 = 116;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;
const BTN_TOOL_FINGER: u16 = 0x145;
const BTN_TOUCH: u16 = 0x14a;
const BTN_TOOL_DOUBLETAP: u16 = 0x14d;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Keyboard,
    Mouse,
    /// absolute and indirect: finger movement moves the arrow
    Touchpad,
    /// absolute and direct: a touchscreen, a tablet, a virtual machine's pointer
    Absolute,
    /// the power button
    Power,
}

struct Device {
    file: File,
    path: String,
    kinds: Vec<Kind>,
    /// range of the absolute axes
    abs_x: (i32, i32),
    abs_y: (i32, i32),
    // state between events
    ax: Option<i32>,
    ay: Option<i32>,
    last: Option<(i32, i32)>,
    touching: bool,
    two_fingers: bool,
    touch_start: Option<(Instant, f32)>,
    moved: f32,
    pending_touch: Option<bool>,
}

fn bit(bits: &[u8], n: u16) -> bool {
    bits.get(n as usize / 8).is_some_and(|b| b & (1 << (n % 8)) != 0)
}

fn ioctl_bits(f: &File, ev: u16, len: usize) -> Vec<u8> {
    let mut b = vec![0u8; len];
    // EVIOCGBIT(ev, len)
    let req = (2u64 << 30) | ((len as u64) << 16) | ((b'E' as u64) << 8) | (0x20 + ev as u64);
    unsafe { libc::ioctl(f.as_raw_fd(), req as libc::Ioctl, b.as_mut_ptr()) };
    b
}

fn abs_range(f: &File, axis: u16) -> (i32, i32) {
    let mut a = [0i32; 6];
    // EVIOCGABS(axis): value, minimum, maximum, fuzz, flat, resolution
    let req = (2u64 << 30) | (24u64 << 16) | ((b'E' as u64) << 8) | (0x40 + axis as u64);
    unsafe { libc::ioctl(f.as_raw_fd(), req as libc::Ioctl, a.as_mut_ptr()) };
    (a[1], a[2].max(a[1] + 1))
}

fn open(path: &str) -> Option<Device> {
    let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(path).ok()?;
    let keys = ioctl_bits(&file, EV_KEY, 96);
    let rel = ioctl_bits(&file, EV_REL, 4);
    let abs = ioctl_bits(&file, EV_ABS, 8);
    let mut props = [0u8; 4];
    // EVIOCGPROP
    let req = (2u64 << 30) | (4u64 << 16) | ((b'E' as u64) << 8) | 0x09;
    unsafe { libc::ioctl(file.as_raw_fd(), req as libc::Ioctl, props.as_mut_ptr()) };
    let direct = props[0] & 0b10 != 0;
    let mut kinds = vec![];
    // a keyboard has letters; a power button or a lid switch does not
    if bit(&keys, 16) && bit(&keys, 30) && bit(&keys, 57) {
        kinds.push(Kind::Keyboard);
    }
    if bit(&rel, 0) && bit(&rel, 1) && bit(&keys, BTN_LEFT) {
        kinds.push(Kind::Mouse);
    }
    let has_abs = (bit(&abs, ABS_X) && bit(&abs, ABS_Y)) || bit(&abs, ABS_MT_POSITION_X);
    if has_abs && (bit(&keys, BTN_TOUCH) || bit(&keys, BTN_LEFT)) {
        kinds.push(if bit(&keys, BTN_TOOL_FINGER) && !direct { Kind::Touchpad } else { Kind::Absolute });
    }
    // the PC's own power button (and a keyboard's power key): pressing it asks, it never switches anything off
    if bit(&keys, KEY_POWER) && !kinds.contains(&Kind::Keyboard) {
        kinds.push(Kind::Power);
    }
    if kinds.is_empty() {
        return None;
    }
    let (xa, ya) = if bit(&abs, ABS_X) { (ABS_X, ABS_Y) } else { (ABS_MT_POSITION_X, ABS_MT_POSITION_Y) };
    Some(Device { abs_x: abs_range(&file, xa), abs_y: abs_range(&file, ya), file, path: path.to_string(), kinds, ax: None, ay: None, last: None, touching: false, two_fingers: false, touch_start: None, moved: 0.0, pending_touch: None })
}

pub struct Input {
    devices: Vec<Device>,
    typist: Typist,
    shift: bool,
    ctrl: bool,
    alt: bool,
    altgr: bool,
    caps: bool,
    /// the arrow, in pixels
    pub pointer: (f32, f32),
    /// the arrow is shown once a pointer has moved
    pub pointer_seen: bool,
    screen: (f32, f32),
    last_scan: Option<Instant>,
    /// Ctrl+Alt+F2 was pressed (the console's shell, when the boot parameter allows it)
    pub want_shell: bool,
    /// the power button (or a power key) was pressed
    pub power_pressed: bool,
}

fn key_of(code: u16) -> Option<Key> {
    Some(match code {
        1 => Key::Escape,
        14 => Key::Backspace,
        15 => Key::Tab,
        28 | 96 => Key::Enter,
        57 => Key::Space,
        102 => Key::Home,
        103 => Key::ArrowUp,
        104 => Key::PageUp,
        105 => Key::ArrowLeft,
        106 => Key::ArrowRight,
        107 => Key::End,
        108 => Key::ArrowDown,
        109 => Key::PageDown,
        110 => Key::Insert,
        111 => Key::Delete,
        59 => Key::F1,
        60 => Key::F2,
        61 => Key::F3,
        62 => Key::F4,
        63 => Key::F5,
        64 => Key::F6,
        65 => Key::F7,
        66 => Key::F8,
        67 => Key::F9,
        68 => Key::F10,
        87 => Key::F11,
        88 => Key::F12,
        // the letters egui's text fields use with Ctrl, by position (as shortcuts go)
        30 => Key::A,
        46 => Key::C,
        47 => Key::V,
        45 => Key::X,
        44 => Key::Z,
        _ => return None,
    })
}

impl Input {
    pub fn new(layout: &str, width: usize, height: usize) -> Input {
        let mut i = Input { devices: vec![], typist: Typist::new(layout), shift: false, ctrl: false, alt: false, altgr: false, caps: false, pointer: (width as f32 / 2.0, height as f32 / 2.0), pointer_seen: false, screen: (width as f32, height as f32), last_scan: None, want_shell: false, power_pressed: false };
        i.rescan();
        i
    }

    pub fn set_layout(&mut self, id: &str) {
        self.typist.set(id);
    }

    pub fn describe(&self) -> String {
        self.devices.iter().map(|d| format!("{} {:?}", d.path.rsplit('/').next().unwrap_or(""), d.kinds)).collect::<Vec<_>>().join(", ")
    }

    /// Looks for devices that were plugged in (or out) since the last look.
    pub fn rescan(&mut self) {
        self.last_scan = Some(Instant::now());
        let mut paths: Vec<String> = std::fs::read_dir("/dev/input").map(|d| d.flatten().map(|e| e.path().display().to_string()).filter(|p| p.contains("/event")).collect()).unwrap_or_default();
        paths.sort();
        self.devices.retain(|d| paths.contains(&d.path));
        for p in paths {
            if !self.devices.iter().any(|d| d.path == p) {
                if let Some(d) = open(&p) {
                    self.devices.push(d);
                }
            }
        }
    }

    pub fn fds(&self) -> Vec<i32> {
        self.devices.iter().map(|d| d.file.as_raw_fd()).collect()
    }

    pub fn modifiers(&self) -> Modifiers {
        Modifiers { alt: self.alt, ctrl: self.ctrl, shift: self.shift, mac_cmd: false, command: self.ctrl }
    }

    /// Everything that happened since the last call, as egui events. Positions are in points (`ppp` pixels each).
    pub fn poll(&mut self, ppp: f32) -> Vec<Event> {
        if self.last_scan.is_none_or(|t| t.elapsed().as_secs() >= 2) {
            self.rescan();
        }
        let mut out = vec![];
        let mut gone = vec![];
        for di in 0..self.devices.len() {
            let mut buf = [0u8; 24 * 64];
            loop {
                let n = match self.devices[di].file.read(&mut buf) {
                    Ok(n) if n >= 24 => n,
                    Ok(_) => break,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        gone.push(di);
                        break;
                    }
                };
                for ev in buf[..n].chunks_exact(24) {
                    let (ty, code, value) = (u16::from_ne_bytes([ev[16], ev[17]]), u16::from_ne_bytes([ev[18], ev[19]]), i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]));
                    self.event(di, ty, code, value, ppp, &mut out);
                }
            }
        }
        for di in gone.into_iter().rev() {
            self.devices.remove(di);
        }
        out
    }

    fn pos(&self, ppp: f32) -> egui::Pos2 {
        egui::pos2(self.pointer.0 / ppp, self.pointer.1 / ppp)
    }

    fn move_by(&mut self, dx: f32, dy: f32, ppp: f32, out: &mut Vec<Event>) {
        self.pointer.0 = (self.pointer.0 + dx).clamp(0.0, self.screen.0 - 1.0);
        self.pointer.1 = (self.pointer.1 + dy).clamp(0.0, self.screen.1 - 1.0);
        self.pointer_seen = true;
        out.push(Event::PointerMoved(self.pos(ppp)));
    }

    fn button(&mut self, b: PointerButton, pressed: bool, ppp: f32, out: &mut Vec<Event>) {
        self.pointer_seen = true;
        out.push(Event::PointerButton { pos: self.pos(ppp), button: b, pressed, modifiers: self.modifiers() });
    }

    fn event(&mut self, di: usize, ty: u16, code: u16, value: i32, ppp: f32, out: &mut Vec<Event>) {
        let kinds = self.devices[di].kinds.clone();
        match ty {
            EV_KEY if code == KEY_POWER && value == 1 => self.power_pressed = true,
            EV_KEY if code < 0x100 && kinds.contains(&Kind::Keyboard) => self.key(code, value, out),
            EV_KEY => match code {
                BTN_LEFT => self.button(PointerButton::Primary, value != 0, ppp, out),
                BTN_RIGHT => self.button(PointerButton::Secondary, value != 0, ppp, out),
                BTN_MIDDLE => self.button(PointerButton::Middle, value != 0, ppp, out),
                BTN_TOUCH => self.devices[di].pending_touch = Some(value != 0),
                BTN_TOOL_DOUBLETAP => self.devices[di].two_fingers = value != 0,
                _ => {}
            },
            EV_REL if kinds.contains(&Kind::Mouse) => match code {
                // a little acceleration: slow movement is exact, fast movement crosses the screen
                0 | 1 => {
                    let v = value as f32;
                    let a = v * (1.0 + (v.abs() / 12.0).min(1.5)) * (ppp.max(1.0) * 0.75).max(1.0);
                    if code == 0 { self.move_by(a, 0.0, ppp, out) } else { self.move_by(0.0, a, ppp, out) }
                }
                8 => out.push(Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, value as f32), phase: egui::TouchPhase::Move, modifiers: self.modifiers() }),
                _ => {}
            },
            EV_ABS => {
                let d = &mut self.devices[di];
                match code {
                    ABS_X | ABS_MT_POSITION_X => d.ax = Some(value),
                    ABS_Y | ABS_MT_POSITION_Y => d.ay = Some(value),
                    _ => {}
                }
            }
            EV_SYN => self.frame(di, ppp, out),
            _ => {}
        }
    }

    /// The end of one report from a device with absolute axes.
    fn frame(&mut self, di: usize, ppp: f32, out: &mut Vec<Event>) {
        let (kinds, ax, ay, rx, ry, touch) = {
            let d = &mut self.devices[di];
            (d.kinds.clone(), d.ax, d.ay, d.abs_x, d.abs_y, d.pending_touch.take())
        };
        let (Some(x), Some(y)) = (ax, ay) else { return };
        if kinds.contains(&Kind::Absolute) {
            // the position on the device is the position on the screen
            self.pointer = ((x - rx.0) as f32 / (rx.1 - rx.0) as f32 * (self.screen.0 - 1.0), (y - ry.0) as f32 / (ry.1 - ry.0) as f32 * (self.screen.1 - 1.0));
            if self.devices[di].last != Some((x, y)) {
                self.pointer_seen = true;
                out.push(Event::PointerMoved(self.pos(ppp)));
                self.devices[di].last = Some((x, y));
            }
            // a touchscreen has no buttons: the touch is the press
            if let Some(down) = touch {
                self.button(PointerButton::Primary, down, ppp, out);
            }
        } else if kinds.contains(&Kind::Touchpad) {
            if let Some(down) = touch {
                let d = &mut self.devices[di];
                d.touching = down;
                d.last = None;
                if down {
                    d.touch_start = Some((Instant::now(), 0.0));
                    d.moved = 0.0;
                } else if let Some((t, _)) = d.touch_start.take() {
                    // a short touch that went nowhere is a tap: a click
                    if t.elapsed().as_millis() < 200 && d.moved < 12.0 && !d.two_fingers {
                        self.button(PointerButton::Primary, true, ppp, out);
                        self.button(PointerButton::Primary, false, ppp, out);
                    }
                }
            }
            let d = &mut self.devices[di];
            if d.touching {
                if let Some((lx, ly)) = d.last {
                    // the pad's width maps to about a screen and a quarter, so one swipe crosses it
                    let s = self.screen.0 * 1.25 / (rx.1 - rx.0) as f32;
                    let (dx, dy) = ((x - lx) as f32 * s, (y - ly) as f32 * s);
                    d.moved += dx.abs() + dy.abs();
                    if d.two_fingers {
                        out.push(Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, dy / ppp), phase: egui::TouchPhase::Move, modifiers: self.modifiers() });
                    } else if dx != 0.0 || dy != 0.0 {
                        self.move_by(dx, dy, ppp, out);
                    }
                }
                self.devices[di].last = Some((x, y));
            }
        }
    }

    fn key(&mut self, code: u16, value: i32, out: &mut Vec<Event>) {
        let down = value != 0;
        match code {
            42 | 54 => self.shift = down,
            29 | 97 => self.ctrl = down,
            56 => self.alt = down,
            100 => self.altgr = down,
            58 if value == 1 => self.caps = !self.caps,
            _ => {}
        }
        // Ctrl+Alt+F2: the console with the shell, if the image was started with it allowed
        if self.ctrl && self.alt && code == 60 && value == 1 {
            self.want_shell = true;
            return;
        }
        let repeat = value == 2;
        if let Some(key) = key_of(code) {
            // a letter is a key event only as a shortcut; typed, it is text
            let letter = matches!(code, 30 | 44..=47);
            if !letter || self.ctrl {
                out.push(Event::Key { key, physical_key: None, pressed: down, repeat, modifiers: self.modifiers() });
            }
        }
        if down && !self.ctrl && !self.alt {
            let code = if code == 96 { 0 } else { code };
            if let Some(text) = self.typist.press(code, Mods { shift: self.shift, altgr: self.altgr, caps: self.caps }) {
                if code != 57 || true {
                    out.push(Event::Text(text));
                }
            }
        }
    }
}
