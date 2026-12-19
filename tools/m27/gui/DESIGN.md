# The graphical installer: design

Experimental, alongside the beta1 text installer (`tools/m27/online`), not replacing it. It drives the same
`anathema-core` through the same JSON event stream, and keeps the text installer's safety rules.

Status of each part is in [README.md](README.md#status). This file says what is being built and why.

## 1. What the user goes through

One window, two columns. Left: the emblem and seven steps, so what is behind and what is ahead is always on
the screen. Right: one screen, which says one thing and asks for at most one decision.

| Step | What it says | What it asks | Can be skipped by itself |
|---|---|---|---|
| Welcome | what happens, how long, what is erased, that it is experimental | keyboard layout (applies at once) | |
| Network | connected or not, in plain words | only when the cable fails: Wi-Fi, manual IPv4 | yes: a working cable never shows it |
| This PC | what will not work in macOS on this hardware | nothing | |
| Licence | Apple's licence text for the build, scrollable | Agree or Disagree | |
| Disk | every disk, what is on it, why some cannot be used | which disk; then a confirmation that names the disk and what is lost | |
| Account | that the download already runs | full name, account name, password twice | |
| Install | one bar, one time, the stage list; "details" for the log | nothing | |
| (done) | what to do next | Restart or Shut down | |

The order is set by two rules. The hardware summary and the licence come **before** the point of no return, and
the point of no return (the erase confirmation) comes **as early as possible after them**, because the download
needs the target disk for its space: the disk is erased and the download started while the user is still typing
their name. The build starts the moment both the download and the account are there.

States every screen has, beyond the happy one: waiting (a spinner with what is being waited for), empty (no
disk, no Wi-Fi network, no adapter), refused (why, and what to do), failed (what stopped, the core's own hint,
"Try again" that resumes). Screenshots of all of them are made by `anathema-installer --shots`.

### Words

Plain language, no jargon the user did not bring: "Translating macOS for this PC", not "AOT"; "The network did
not give this PC an address", not "DHCP timeout". Times are never falsely exact: "about 25 minutes left",
"less than a minute", and "Usually about 45 minutes" while the estimate still rests on typical numbers.
Technical detail (device ids, the address, the log) is there, one level down, in grey.

### Keyboard and pointer

Everything works with the keyboard alone: Tab and Shift+Tab move, Enter and Space press, Enter does the screen's
main action when no button has the focus, Escape closes a dialog, arrows and Page keys scroll the licence. A
focus ring is drawn only while the keyboard is steering. Mice, touchpads (tap, two-finger scroll) and
touchscreens work through evdev. Nothing depends on colour alone: every state has an icon and words.

## 2. Look

Derived from the emblem: black, white, one red.

- **Colour.** Near-black canvas (`#0b0b0d`), three raised surfaces, three text greys, and the emblem's red
  (`#ea2a30`) used for exactly three things: where you are (the step marker), progress, and destruction (the
  erase button, failures). The primary button is white, so red never means "go on". Green, amber and blue appear
  only as the icon of a notice.
- **Type.** Inter (SIL OFL 1.1), four cuts, a scale of 34 / 27 / 17 / 15 / 13 / 11.5 pt with fixed line heights;
  the log is monospace. Text is never set wider than 680 pt.
- **Space.** A 4-pt grid (4, 8, 12, 16, 24, 32, 48); controls 40 pt high, corners 9 and 12 pt.
- **Motion.** Only where it explains something: a 160 ms fade when the screen changes, the bar easing to its
  new value, a spinner while something is awaited. Nothing moves when nothing happens, and then nothing is drawn.
- **Scale.** The layout is designed for 1024×768 points. Larger screens get a larger scale, less than
  proportionally (1080p ×1.3, 1440p ×1.65, 4K ×2.35), so a big monitor shows more air, not a giant UI.

All of it is in `installer/src/theme.rs`; screens use those tokens and nothing else.

## 3. Toolkit and licences

| Part | Choice | Licence |
|---|---|---|
| UI | egui 0.34 (immediate mode; already used in this project) | MIT OR Apache-2.0 |
| Drawing | egui_software_backend 0.0.3: CPU rasteriser into a pixel buffer, no GPU, no windowing system | MIT OR Apache-2.0 |
| Icons | Phosphor, through egui-phosphor 0.12 | MIT |
| Font | Inter 4.1, subset (`assets/fonts/make-fonts.sh`) | SIL OFL 1.1 |
| Keyboard layouts | tables generated from xkeyboard-config (`assets/keymaps/make-keymaps.py`) | MIT/X11 |
| Display | DRM dumb buffers through the `drm` crate; fbdev as fallback | MIT |

Not chosen: Slint (GPL or royalty-bearing licences), Qt (LGPL/GPL), GTK (LGPL), libinput and libxkbcommon at run
time (libinput needs libudev, LGPL; both would be linked into our program). Our own code links nothing that is
not MIT-compatible. GPL programs are in the *image* only as separate programs (section 8).

## 4. Structure

```
tools/m27/gui/
  installer/          the program: UI, orchestration, debug port (Rust; lib + two binaries)
    src/theme.rs widgets.rs app.rs screens.rs      the look, the controls, the frame, the screens
    src/backend.rs eta.rs core.rs model.rs         commands, state, the core's event stream, time estimates
    src/platform/{mod,sim,linux}.rs                what is asked of the machine; a simulated PC; the real one
    src/runner.rs render.rs debug.rs shots.rs      one frame, the rasteriser, the debug port, the screenshots
    src/bin/anathema-fake-core.rs                  replays recorded event streams of the real core
  fakecore/           the recordings and the script that makes them from real runs
  image/              the boot image: Buildroot external tree, kernel fragments, the Ubuntu reference
  anathema-installer-debug                         the debug port's client (Python, standard library only)
```

- **One state, three readers.** Backend threads write `model::State`; the UI reads a snapshot per frame; the
  debug port serialises the same state. The UI never touches the machine, the backend never draws.
- **Platform trait.** Everything machine-specific (interfaces, DHCP, Wi-Fi, disks, partitioning, power) is
  behind `platform::Platform`. `sim` is a pretend PC with scenarios (`--sim net=wifi,fail=aot`), so every state
  of every screen can be reached on a desktop and in tests. `linux` is the boot image.
- **The core is a subprocess**, as in every other front end: `check`, `fetch` (licence preview, exit 3),
  `fetch --accept-license --license-sha256`, `build --installed --password-stdin`. The password goes to its
  stdin and nowhere else.
- **The fake core** takes the same commands and replays streams recorded from real runs (a range fetch of
  10.1 GB and a build, on the owner's PC), at any speed, with failures on request. Apple's licence text is
  replaced by a placeholder in the recordings.

### Surviving the UI (planned for M2)

The backend becomes its own process (`anathema-installer --engine`), started by init before the UI, owning the
platform and the core. The UI talks to it over a Unix socket with the same commands and state it uses in-process
today. If the UI crashes, init starts it again and it finds the installation where it is. The core runs in its
own session with no terminal, so no key combination, signal or closed console reaches it.

## 5. Doing things at once, and saying how long

- Wired DHCP is tried at boot, before the first click. The licence text and the hardware check are fetched the
  moment Apple is reachable, so both are on the screen without a wait.
- The download starts when the erase is confirmed, under the account screen.
- More overlap (extraction while downloading, writing the volume in place) is the core's work; the UI follows
  whatever stages the stream reports.

**Estimate.** Each stage starts from what it took on the reference run (the text installer's 5,398 s install),
scaled to this PC: processor-bound work by thread count, disk-bound work by an assumed SSD. As soon as a stage
reports progress, its measured rate replaces the guess (blended in as the stage advances, since the first
programs translated are the small ones), and a finished disk-bound stage corrects the stages after it. The shown
figure is smoothed and rounded. Until something has been measured the screen says "Usually about …".

**Asked of the core** (section 11): progress tagged with its step, step-end events, and a work measure for the
translation stage that is not "programs" (three programs take a third of the time).

## 6. Safety

Kept from the text installer:

- The medium the installer started from is never offered (found by an id file on the stick that matches the
  image's own id; USB and removable disks are refused anyway).
- Too-small disks, read-only disks, disks without a serial number and 4K-sector disks are shown with the reason
  and cannot be chosen.
- The disk is identified again (name, serial, size, model, the kernel's disk sequence number) immediately
  before the first write. A mismatch stops with nothing erased.
- The licence is shown in full and accepted by the user's own click; its SHA-256 is passed to the download
  (`--license-sha256`), which refuses a licence that changed. Nothing accepts it for them: in automated tests
  the debug client clicks Agree only when the digest equals the one the owner accepted for 26C62.
- The build area is encrypted with a key that is destroyed at the end.

Changed, as the owner asked:

- A disk with data may be chosen. The confirmation names the disk and lists what is on it (recognised systems,
  the largest partitions), and is answered by a click. Its signatures are wiped first (the first and last
  megabytes of the disk and of every partition).

New, from the Dell (someone stepped on the keyboard mid-install):

- **Stray input cannot stop an installation.** Stopping is two steps: a button, then a question whose safe
  answer has the focus. A destructive answer (Stop, Shut down, Restart, Erase) is taken only after **two seconds
  in which nothing was pressed**, so a leaning elbow, a cat or a double click never gets there, and a person
  reading the question does. While installing or while a question is open, a held key counts once: repeats are
  dropped. A test feeds random keys, clicks and text through five whole (fake) installations and requires each to
  end as it would have.
- Ctrl+Alt+Del, SysRq and the console's own shortcuts are off in the image; the core has no terminal.
- **Resume** (M2): the build area's key is kept on the target disk while the installation runs and destroyed
  when it finishes or is given up. After a power cut the installer finds the disk, says what it can reuse (the
  download, the programs already translated) and carries on after the licence and the password are given again.
  The password is never stored.

## 7. Network

1. **Silently:** every wired interface (and a USB-tethered phone, which looks like one) is brought up, a link is
   awaited for five seconds, DHCP is tried. On success Apple's servers are checked (name lookup, connection; the
   licence fetch then proves TLS), the clock is set from the network, and the user never sees a network screen.
2. **The wizard,** only otherwise: what is wrong with the cable in a sentence; manual IPv4 (address, mask,
   router, DNS, checked as typed); Wi-Fi (scan, pick, password, join; open, WEP, WPA/WPA2, WPA3; hidden
   networks; 802.1X shown as not supported). A cable plugged in later is picked up without a click.
3. **When Apple cannot be reached,** the screen says which of the three it is: names do not resolve, something
   blocks the way (firewall, sign-in page), or the PC's clock is wrong.
4. **Broadcom:** brcmfmac/brcmsmac firmware is in the image. A b43/b43legacy chip gets a notice and, once there
   is any connection, a button that downloads Broadcom's driver archive (pinned by hash) and cuts the firmware
   out on the user's PC with b43-fwcutter; the firmware itself is never shipped. A chip that only Broadcom's
   closed `wl` driver supports is detected by PCI id and gets the notice without the button.
5. **Phone tethering:** Android (RNDIS, CDC ECM/NCM) needs nothing but the drivers. iPhone needs a pairing step
   (usbmuxd and libimobiledevice, about 4 MB, not in Buildroot); noted, not in the image yet.

Programs used: busybox `udhcpc` and `ntpd`, `wpa_supplicant` over its control socket. No NetworkManager, no D-Bus.

## 8. The boot image

Not Debian: a kernel, busybox, a handful of separate programs, and ours. Built with **Buildroot 2026.11**
(x86-64, musl, Bootlin toolchain), everything pinned by hash by Buildroot; our Rust programs are static musl
binaries added as a second cpio archive, so changing the UI does not rebuild the system.

- **Display:** the firmware's framebuffer through simpledrm (DRM dumb buffers), efifb as fallback. No GPU
  driver is built at all.
- **Hardware coverage: what an Ubuntu live USB can drive.** `image/board/ubuntu-reference.py` fetches the
  *generic* kernel configs of the current Ubuntu LTS and the latest release from Ubuntu's archive (checked by
  hash) and the file list of Ubuntu's linux-firmware packages; `image/board/ubuntu/reference.json` records
  versions, package files, checksums and the date. `gen-drivers-fragment.py` walks our kernel's Kconfig under
  the Ethernet, Wi-Fi, USB network, PHY, storage, SD, USB host and storage, input, HID and I2C folders and
  gives each driver the value Ubuntu gives it. Reference as of 2026-12-18: Ubuntu 26.04 LTS (7.0.0-48) and
  26.10 (7.3.0-15). Our kernel is 7.3.7, so nothing Ubuntu drives is too new for it.
- **PHY drivers are built in** whatever Ubuntu does: r8169 without `realtek.ko` fails its probe (the Dell).
- **Firmware:** exactly the files the built network and storage modules declare (`modinfo -F firmware`), taken
  from linux-firmware, limited to files Ubuntu ships, each with the licence file WHENCE names. No GPU, audio or
  Bluetooth firmware. The build fails if a built driver's declared firmware is missing and not on the list of
  known gaps (b43, and a few drivers whose firmware no distribution may ship).
- **Layers:** `anathema-installer.efi` is our own small UEFI stub (MIT) with the kernel, the initramfs and the
  command line as sections: one file for PXE and for `EFI/BOOT/BOOTX64.EFI`. Wi-Fi firmware is a squashfs beside
  it on the USB stick (`anathema/wifi.sqfs`), copied to RAM at boot. A network boot does not need it: it has a
  wire. Everything is on the stick by default, so a Wi-Fi-only PC works offline up to the download.
- **Size budget:** EFI program at most 128 MiB, USB image at most 320 MiB (the text installer: 1,536 MiB).
  Measured sizes, with and without the Wi-Fi firmware, are reported with each build.
- **Licences:** every component, version and licence is recorded (`THIRD_PARTY.md`, Buildroot's `legal-info`
  with the sources); firmware licences ship next to the firmware.

## 9. The debug port

Off unless the kernel command line has `anathema.debug=PORT` or `anathema.debug=IP:PORT`. Nothing in the UI can
switch it on; when it is on, the sidebar says so. Plain TCP, no password, for a lab network. It answers only
private, link-local and loopback addresses. It is built never to hand out a secret:

- screenshots have every password field painted over, also when the user chose to show the password on their
  own screen;
- typed input is acknowledged by count, never echoed;
- every log line and event passes a scrubber that cuts out each password and Wi-Fi key the installer was given,
  whoever wrote the line (a test makes the fake core print the password and checks it is gone).

Protocol: one JSON object per line. Requests `{"id": 1, "cmd": …}`, answers `{"id": 1, "ok": true, …}`.

| cmd | gives |
|---|---|
| `hello` | protocol version, platform, uptime |
| `state` | screen, dialog, focus; network; hardware check; licence digest; disks; installation (stages, rates, ETA) |
| `ui` | every control on the screen: kind, label, rectangle, enabled, focused |
| `events` `{since}` | the core's raw events |
| `logs` `{since, source}` | installer, core or kernel log lines |
| `sys` | interfaces, addresses, disks, memory, load |
| `screenshot` | PNG, base64 |
| `input` `{events}` | `click {x,y}`, `key {key, shift}`, `text {text}`, `scroll {dy}`, `move {x,y}` |
| `subscribe` `{events, logs, state}` | the same three as pushed lines (`{"push": …}`) as they happen |

`anathema-installer-debug` wraps it: `state`, `ui`, `watch`, `logs -f`, `shot`, `click LABEL`, `key`, `type`,
`wait --screen`. Clicking by label is what makes tests readable and robust.

## 10. Tests

- `cargo test` (no display, no network, no disk): the whole flow by clicks; licence and confirmation gates; boot
  medium and small disks unselectable; a disk swapped between choice and confirmation is not erased; a hasty
  answer does not erase; five fuzzed installations; a held key cannot stop, a person can; passwords absent from
  logs, events and every debug answer; a shown password hidden in debug screenshots; the wizard's three paths;
  keymaps; estimates; debug-port address rules.
- The image: `check-image.py` (firmware of every built network driver present), a QEMU boot from USB and from
  PXE driven through the debug port, mac80211_hwsim for the Wi-Fi wizard.

## 11. Asked of the core

1. `progress` carries `"step"`, so overlapped stages can be told apart.
2. A `step` end event (`{"event":"step","id":…,"state":"done","seconds":…}`).
3. Translation progress in a unit that tracks work (bytes of code), beside the count of programs.
4. `check` items carry `class`, `vendor`, `device` as numbers, so "Wi-Fi" need not be guessed from the text.
5. `build --full-name` and `build --keyboard` (the account's real name; the layout macOS starts with), so the
   password typed here is the password typed at the login window.
6. When the volume is written in place: the target device as a `build` argument, and a `written` event with
   the byte count, so the UI's own "write" stage disappears.

The UI already passes 5 (the core ignores options it does not know) and reads 1 and 4 when present.

## 12. Open questions for the owner

1. macOS gets the disk minus 72 GiB of build area, which stays unallocated afterwards. Keep it that simple, or
   offer the size choice of the text installer?
2. The login window's keyboard layout: until the core can set it (11.5), the last screen warns that symbols may
   sit elsewhere. Acceptable for now?
3. iPhone tethering needs usbmuxd and libimobiledevice packaged for the image. Worth it?
4. The debug port has no password by design (lab use). Should a token on the command line be possible?
