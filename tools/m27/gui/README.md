# Graphical installer (experimental)

A graphical installer for Anathema that starts a PC from USB or over the network, asks a few questions and
installs macOS 27.3 onto an internal drive. It sits beside the beta1 text installer (`tools/m27/online`) and
does not replace it. It drives the same `anathema-core` and keeps its safety rules. The design is in
[DESIGN.md](DESIGN.md); what it adds to the shared design system is in
[DESIGN-GAPS-PROPOSAL.md](DESIGN-GAPS-PROPOSAL.md).

## Status

| Part | State |
|---|---|
| UI, every screen and state, in the project's design system | runs on a desktop against the simulated PC and the fake core; screenshots by `--shots` |
| Orchestration (erase, download under the account screen, build, write), time estimates | runs against the fake core; not yet against the real core |
| Debug port and its client | works on a desktop (`--headless … --debug-port`) |
| Tests | `cargo test`: 13 unit tests, 11 UI tests (flow, safety, fuzzed input, secrets) |
| Boot image (Buildroot, kernel 7.3.7, Ubuntu's driver set) | kernel and base system build; firmware selection, the UEFI stub and the real-PC platform code are in progress |
| A real installation | not done yet |

Nothing here has installed macOS on anything yet. This table is changed only by what was run and seen.

## Try the UI on a desktop

```sh
cd tools/m27/gui
cargo build
# every screen and state as PNG files, no display needed
target/debug/anathema-installer --shots /path/to/shots --size 1920x1080
# the installer with no screen, driven through the debug port
target/debug/anathema-installer --headless 1280x800 --sim net=wifi,speed=60 --debug-port 127.0.0.1:7000 &
./anathema-installer-debug state
./anathema-installer-debug click Begin
./anathema-installer-debug shot /path/to/now.png
cargo test
```

`--sim` takes a scenario: `net=wired|wifi|nodhcp|blocked|nodns|b43|wl|none`, `disks=none`, `speed=N` (how many
times faster than real the fake core replays), `fail=catalog|download|aot|…`, `weak`, `battery`, `leak`.

The fake core (`installer/src/bin/anathema-fake-core.rs`) takes the real core's commands and replays event
streams recorded from real runs (`fakecore/*.rec`, made by `fakecore/make-recordings.py`). Its licence text,
limitation list and sample PC are the shared mock's (`apps/shared/mock`).

## The debug port

Off unless the PC is started with `anathema.debug=PORT` or `anathema.debug=IP:PORT` on the kernel command line
(for a USB stick: a line in `anathema/cmdline.txt`; for PXE: the command line built into the EFI file by
`image/mkefi.py`). Nothing in the UI can switch it on, and the menu bar says when it is on.

**Security, plainly:** it is plain TCP with no password and no encryption, meant for a lab network. Anyone who
can reach the port can watch the installation and click in it, including the button that erases a drive. It
answers only private, link-local and loopback addresses. It never hands out a password: password fields are
painted over in its screenshots (also when the user chose to show them on their own screen), typed input is not
echoed, and logs and events are scrubbed of every password and Wi-Fi key the installer was given. Do not use it
on a network you do not control.

The protocol (one JSON object per line) is in [DESIGN.md](DESIGN.md#9-the-debug-port); the client is
`anathema-installer-debug` (Python, standard library only).

## Layout

```
installer/                 the program (Rust): UI, orchestration, debug port, fake core, tests
fakecore/                  recorded event streams and the script that makes them
image/                     the boot image: Buildroot external tree, kernel fragments, the Ubuntu reference
anathema-installer-debug   the debug port's client
```
