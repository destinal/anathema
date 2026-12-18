# Testing the loader's console on real hardware (ASUS Prime Z490-A, COM1)

The console has only run in QEMU so far. This is the first test on a real PC: the loader's console over the board's
COM1 header. It takes about 30 minutes. Nothing here changes the stick except the loader file and, in step 6, one
setting file. See docs/xconsole.md for what the console is.

## What you need

- The board's COM header (`COM`, 2x5 pins near the bottom edge) with a COM bracket cable (2x5 header to DB9 male).
  ASUS sells it as "COM port module"; any 2x5-to-DB9 cable with the standard (DTK/Intel) pinout fits.
- A null-modem (crossover) DB9 female-female cable.
- On the other computer: a USB to RS-232 adapter (RS-232 levels, not 3.3 V TTL; an FTDI- or PL2303-based one is
  fine). On Linux it shows as `/dev/ttyUSB0`; give your user access (`sudo usermod -aG dialout $USER`, or uucp on
  Arch, then log in again).
- Python 3 and this repository on the other computer (`tools/xconsole/xconsole.py`, standard library only).
- The stick, with `\EFI\BOOT\BOOTX64.EFI` replaced by a loader built from the `xboot-console` branch:
  `cargo build -p anathema-xboot --target x86_64-unknown-uefi --release`, file
  `target/x86_64-unknown-uefi/release/anathema-xboot.efi`. Keep the old one to put back afterwards.

## 1. Firmware settings

In the UEFI setup (Del at power-on), Advanced Mode:

- Advanced > Onboard Devices Configuration > Serial Port Configuration: Serial Port **On**, Change settings
  **IO=3F8h; IRQ=4**.
- If there is a console redirection or "serial console" option, leave it off (the loader works with it on too, but
  then the firmware also reads the port until the console is woken).

## 2. Check the cable without the loader

Connect the cable. On the other computer run `python3 -m serial.tools.miniterm` if you have pyserial, or simply
`cat /dev/ttyUSB0` after `stty -F /dev/ttyUSB0 115200 raw -echo`. Boot the stick: the loader prints lines like
`anathema-xboot: start` and `xconsole: listening on screen, com1` to COM1 at 115200 8N1. If nothing comes: check the
BIOS setting, the null-modem cable (a straight cable gives nothing), and the header orientation.

Stop `cat` before the next step (only one program can read the port).

## 3. A boot that nobody stops (expected: unchanged)

Boot with no client running. Expected: the PC boots as before, the screen shows `xconsole: listening on ...` once,
no pause. This is what every boot does from now on.

## 4. Wake it and look around (read only)

On the other computer, start the client **before** powering the PC on; it keeps sending the wake sequence for
up to 5 minutes:

```
cd anathema
X="python3 tools/xconsole/xconsole.py --dev /dev/ttyUSB0 --wake-timeout 300"
$X state
```

Power the PC on and boot the stick. Expected within seconds after the loader starts: `stopped at: ready` (or `start`)
and the state: the command line, the patches, `* 0 com1 115200 baud`. The PC now waits. Then, one at a time (each
call wakes it again if needed, which is quick while it is stopped):

```
$X acpi                     # the firmware's ACPI tables
$X pci                      # PCI functions with MSI / MSI-X vector counts
$X memmap | tail -5
$X cpuid 0 \; cpuid 1 \; rdmsr 0x1b \; rdmsr 0xce   # several commands in one call: \;
$X do "pci 00:14.0"         # the xHCI's config space
$X watchdog                 # expect: tco hardware "not supported ..." (the 400-series PCH moved the TCO; tco.rs knows ICH9 to 9-series)
$X report                   # report.txt of the previous run, if any
```

The fault guard, on real firmware for the first time. Both must answer with an error and the PC must stay stopped
and answering (try `$X state` after each):

```
$X rdmsr 0x12345678         # expect: fault
$X md 0x8000000000000000 16 # expect: fault
```

## 5. Change the command line for one boot and let it boot

```
$X args                                  # note the current line
$X do "args <the same line> xctest=1"    # or: $X args <the same line> xctest=1
$X boot
```

Expected: the PC boots macOS. In macOS, Terminal: `sysctl kern.bootargs` ends with `xctest=1`. The next boot
(without the client) uses the stick's command line again. `\anathema\boot.log` on the stick has a line
`xconsole write: command line for this boot: ...`.

## 6. Stop at the start (optional)

Create `\anathema\xconsole` on the stick with one line, `wait=forever`. Boot: the screen says
`xconsole: waiting until a client wakes the loader`. Run `$X state`: `stop: start`. `$X do "cont"` goes on to the
`ready` stop, `$X boot` boots. Delete the file afterwards.

## 7. Line noise (optional)

With the client not running, send random bytes from the other computer while the PC boots:
`head -c 200000 /dev/urandom > /dev/ttyUSB0`. Expected: the boot is not stopped.

## What to send back

- The client's output of steps 4 to 6 (copy the terminal).
- `\anathema\boot.log` from the stick after step 5.
- Anything that hung: what the screen showed last. A hang inside a console command would be a bug in the fault
  guard; please note the command.

Put the original `BOOTX64.EFI` back afterwards if you want the stick as it was.
