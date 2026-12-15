# adbd: adb into the guest over a serial port

A small adb daemon for the macOS 27 guest, and the host's side of it. The daemon runs as root
in the guest and serves a serial port; on the host a bridge holds the other end of that port (as
QEMU exposes it) and offers it to the stock `adb` client. `adb shell`, `push`, `pull` and
`forward` then work in a guest that has no network and no display.

**There is no authentication.** Whoever reaches the daemon is root in the guest: anyone who can
open the serial port's socket on the host, and anyone who can connect to the bridge's port
(it listens on 127.0.0.1 only). `--tcp` in the guest opens the same door to the network; do not
use it on a network you do not trust. This is for test machines.

## What is here

- `src/`: nocry-adbd 0.2.0 (MIT, see `LICENSE`), taken from the nocry project's `tools/adbd` at
  commit `9ecca0f96419c5f6fdd3d11a4d5982323a5fc6b0`, with a Darwin port. One set of sources
  builds for Linux and Darwin; what differs is in `src/compat.h`, `src/compat.c` and a few
  `#ifdef __APPLE__` blocks.
- `docs/serial.md`: upstream's rules for adb on a serial line (`--tty`). Its "Which line"
  section describes Linux; for Darwin see below.
- `tests/`, `Makefile`: upstream's tests and Linux build, unchanged but for the new source file.
- `build.sh`: the Darwin x86_64 build, on Linux, with `zig cc`.
- `adb-serial-bridge.py`: the host's end (Python 3, standard library only).
- `test-bridge.py`: an end-to-end test of the bridge with the Linux build of the daemon and
  the stock `adb` client.

## Use

    ./build.sh /some/outdir                  # -> /some/outdir/nocry-adbd (Mach-O x86_64)

In the guest, as root (the device name depends on the serial driver; `ls /dev/cu.*`):

    nocry-adbd --tty /dev/cu.serial2

On the host, with QEMU started with e.g. `-serial unix:/run/guest-adb.sock,server=on,wait=off`
for that port:

    ./adb-serial-bridge.py -p 5555 /run/guest-adb.sock
    adb connect 127.0.0.1:5555
    adb -s 127.0.0.1:5555 shell

    usage: adb-serial-bridge.py [-p PORT] [--qmp ENDPOINT] [--probe-silent SECONDS] [-v] LINE

`LINE` is a unix socket (`unix:PATH` or its path), a TCP socket (`tcp:HOST:PORT` or
`HOST:PORT`), or a pty or serial device (`/dev/pts/N`). Several adb clients can use the bridge at
the same time. When the guest reboots, the new daemon announces itself, the bridge ends the old
session (clients are hung up; `adb connect` again, or adb does so by itself) and starts the next.
When QEMU ends, the bridge takes the line again once it is back. `--help` and the top of the
script say more, including what `--qmp` and `--probe-silent` are for.

Use a serial port of its own for this: not the one the kernel logs to (`serial=` in the boot
arguments) and not one that a getty or the boot loader uses.

## What differs on Darwin

- `socket()`/`socketpair()` flags `SOCK_CLOEXEC`/`SOCK_NONBLOCK`, `accept4()`, `pipe2()`: made
  from `fcntl()` after the call (`compat.c`). The daemon has one thread, so the gap is harmless.
- `posix_openpt()` is called without `O_CLOEXEC` (Darwin answers EINVAL), the flag is set after.
- Waiting is done with `select()` instead of `poll()`: Darwin's `poll()` is documented not to
  support devices, and a serial line and the shells' terminals are what the daemon waits on.
  Descriptors are limited to 1024 (`FD_SETSIZE`) instead of 4096. `-DADBD_POLL_SELECT=0`
  builds with `poll()`; `-DADBD_POLL_SELECT=1` on Linux runs the tests through the same code.
- A shell's terminal: both ends are opened before `fork()` and the child inherits the slave
  (on Linux too). A BSD kernel reports the end of input on the master while nobody has the
  slave open, and takes no window size through the master before then.
- USB (FunctionFS) is Linux only: `usb.c` compiles to nothing and `--usb` says it is not
  available.
- `--tty` speeds: Darwin's `termios.h` stops at 230400; above that the speed is set with the
  `IOSSIOSPEED` ioctl, and cannot be read back, so `max` takes the first speed the driver does
  not refuse.
- `--tty` and the kernel's console: Linux names the console's device (`/proc/cmdline`,
  `/sys/class/tty/console/active`). Darwin does not: only `/dev/console` is refused. With
  `serial=` in the boot arguments the kernel writes to the first UART directly; the daemon logs
  a warning and cannot check that the line given is another port. **This check is weaker.**
- `--tty` and a line somebody else has open: asked of libproc instead of `/proc`, for both names
  of the line (`/dev/cu.X` and `/dev/tty.X`). It sees every process only as root.
- The shell: `/bin/sh`, as upstream; if that cannot be run and `--shell` was not given,
  `/bin/zsh`, `/bin/bash` or `/bin/dash`. Root's home is `/var/root`.

Nothing else was dropped: shell (with a terminal, window size, exit status), sync, forwards,
`--tcp`, `--listen-file` and `--reboot-cmd` are the same code.

The binary `build.sh` makes needs only `/usr/lib/libSystem.B.dylib`, claims macOS 11.0 or later,
and is **not code-signed**: zig's linker signs nothing for x86_64. If the guest refuses an
unsigned binary, `M27AOT=/path/to/m27aot ./build.sh OUTDIR` signs it ad hoc with the project's
signer (`m27aot --sign`).

## Tests

    make O=/some/outdir check                            # upstream's tests, Linux build
    make O=/other/outdir CPPFLAGS=-DADBD_POLL_SELECT=1 check   # the same through select()
    ./test-bridge.py /some/workdir                       # daemon, bridge and stock adb together

All of these run on Linux. **The Darwin binary has only been built and inspected, never run.**
Things to check first in a guest: that the serial device can be opened and set raw; a shell with
a terminal (`adb shell`) and without (`adb shell true; echo $?`); that a shell's end is noticed
(the exit status arrives, no stale processes); push and pull of a few MB with checksums (the
serial driver's receive buffer may be the limit; `,checksum` on `--tty` makes loss visible); and
that the daemon notices a getty on the line.
