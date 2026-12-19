//! The installer on the PC's own screen and keyboard: the mode the boot image runs it in.

pub mod display;
pub mod input;

use crate::backend::{Backend, Cmd};
use crate::platform::linux::{cmdline, Linux};
use crate::platform::Platform;
use crate::runner::{Runner, Wake};
use std::os::fd::AsRawFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Takes the console away from the kernel's own text and keyboard handling: no kernel text over the picture, and
/// no key combination that the kernel acts on (Ctrl+Alt+Del, console switching). Given back when dropped.
struct Vt(Option<std::fs::File>);

const KDSETMODE: libc::c_ulong = 0x4B3A;
const KDSKBMODE: libc::c_ulong = 0x4B45;
const KD_TEXT: libc::c_int = 0;
const KD_GRAPHICS: libc::c_int = 1;
const K_UNICODE: libc::c_int = 3;
const K_OFF: libc::c_int = 4;

impl Vt {
    fn take() -> Vt {
        let f = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty0").ok();
        if let Some(f) = &f {
            unsafe {
                libc::ioctl(f.as_raw_fd(), KDSETMODE as libc::Ioctl, KD_GRAPHICS);
                libc::ioctl(f.as_raw_fd(), KDSKBMODE as libc::Ioctl, K_OFF);
            }
        }
        // the magic SysRq keys can reboot or kill: not while an installation runs
        let _ = std::fs::write("/proc/sys/kernel/sysrq", "0");
        Vt(f)
    }
}

impl Drop for Vt {
    fn drop(&mut self) {
        if let Some(f) = &self.0 {
            unsafe {
                libc::ioctl(f.as_raw_fd(), KDSKBMODE as libc::Ioctl, K_UNICODE);
                libc::ioctl(f.as_raw_fd(), KDSETMODE as libc::Ioctl, KD_TEXT);
            }
        }
    }
}

/// A PC whose firmware gives no picture to draw on shows nothing at all otherwise: say what is the matter, and what
/// to do, on every text console there is (the screen's own, if the kernel has one, and the serial port).
fn no_screen(why: &str) {
    use std::io::Write;
    let text = format!(
        "\r\n\r\nAnathema installer\r\n\r\nThis PC's screen can't be used by the installer: its firmware gave no picture to draw on.\r\n\r\nWhat you can do:\r\n  - Start the PC again, open its setup screen (BIOS) and switch off \"CSM\" or \"Legacy boot\",\r\n    so that it starts in UEFI mode. Then start the installer again.\r\n  - Or use the text installer (\"safe mode\"), from the same place you got this one.\r\n  - Someone helping you can connect to the first serial port (115200 baud).\r\n\r\nFor a report: {why}\r\n\r\n"
    );
    for dev in ["/dev/tty1", "/dev/ttyS0"] {
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(dev) {
            let _ = f.write_all(text.as_bytes());
        }
    }
}

pub fn run() -> Result<(), String> {
    // the firmware's picture can take a moment to be handed over: a few tries before giving up on it
    let mut opened = display::Display::open();
    for _ in 0..10 {
        if opened.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
        opened = display::Display::open();
    }
    let mut display = match opened {
        Ok(d) => d,
        Err(e) => {
            no_screen(&e);
            // said once a minute (init starts this program again when it ends), not in a tight loop
            std::thread::sleep(Duration::from_secs(60));
            return Err(e);
        }
    };
    let _vt = Vt::take();
    let wake = Wake::new();
    let efd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
    wake.set_fd(efd);
    let w2 = wake.clone();
    // `anathema.demo` runs the whole installer against the simulated PC and the fake core: for showing and
    // testing the image where there is no drive to erase and no network
    let platform: Arc<dyn Platform> = match cmdline("anathema.demo") {
        Some(sc) => Arc::new(crate::platform::sim::Sim::new(crate::platform::sim::Scenario::parse(&sc.replace(';', ","))?)),
        None => Arc::new(Linux::new()),
    };
    let backend = Backend::new(platform, Arc::new(move || w2.notify()));
    let mut run = Runner::new(backend.clone(), display.width, display.height);
    backend.log("info", format!("screen: {}; scale {}", display.name, run.ppp));
    let mut input = input::Input::new("us", display.width, display.height);
    backend.log("info", format!("input: {}", input.describe()));
    if let Some(v) = cmdline("anathema.keyboard") {
        if crate::keymap::find(&v).is_some() {
            run.app.layout_id = v.clone();
            input.set_layout(&v);
        }
    }
    crate::debug::start_from_param(cmdline("anathema.debug").as_deref(), &backend, &wake, &mut run);
    backend.send(Cmd::NetAuto);
    let shell_allowed = cmdline("anathema.shell").is_some();

    let mut next = Instant::now();
    let mut devices = String::new();
    loop {
        let events = input.poll(run.ppp);
        if run.app.layout_dirty {
            run.app.layout_dirty = false;
            input.set_layout(&run.app.layout_id);
            backend.log("info", format!("keyboard layout: {}", run.app.layout_id));
        }
        if std::mem::take(&mut input.want_shell) && shell_allowed {
            let _ = std::process::Command::new("chvt").arg("2").status();
        }
        if std::mem::take(&mut input.power_pressed) {
            backend.log("warn", "the power button was pressed: asking, not switching off");
            run.app.power_button = true;
            next = Instant::now();
        }
        let d = input.describe();
        if d != devices {
            backend.log("info", format!("input devices: {d}"));
            devices = d;
        }
        if !events.is_empty() || Instant::now() >= next || wake.take() {
            let out = run.frame(events, input.modifiers());
            let cursor = input.pointer_seen.then_some((input.pointer.0 as i32, input.pointer.1 as i32));
            display.present(&run.canvas, cursor, run.ppp.round().max(1.0) as usize);
            next = Instant::now() + out.repaint_after.min(Duration::from_secs(2));
        }
        // sleep until a key, a pointer, the backend, or the next frame that is due
        let mut fds: Vec<libc::pollfd> = input.fds().into_iter().chain([efd]).map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
        let wait = next.saturating_duration_since(Instant::now()).as_millis().clamp(1, 500) as i32;
        unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait) };
        let mut drain = [0u8; 8];
        unsafe { libc::read(efd, drain.as_mut_ptr().cast(), 8) };
    }
}
