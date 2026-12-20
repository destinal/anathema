# The ACPI trace

For a PC that freezes hard while macOS's drivers start, with nothing left but the last lines on the screen. With the
boot-arg `anacpi_trace`, our platform driver (`AnathemaACPIPlatform`) prints every ACPI method a driver calls, and every
register those methods touch, **before** it happens and once more when it is done. Every ACPI call of Apple's drivers
goes through this kext, so nothing is missed there.

It is off by default, and then nothing changes.

| Boot-arg | What is printed |
| --- | --- |
| `anacpi_trace=1` | ACPI methods, the registers they touch, and what drivers ask the platform driver for (power tree, interrupts) |
| `anacpi_trace=2` | the drivers' own accesses to PCI configuration space, from the moment all PCI devices have their addresses |
| `anacpi_trace=3` | both. Use this one for a freeze. |

## Turn it on

In `\anathema\xargs.txt` on the stick's EFI partition (one line):

1. Add ` anacpi_trace=3 io=0x4` at the end. `io=0x4` prints the start of each driver.
2. Keep `-v`.
3. **Take `serial=3` out if the PC has no COM1 port.** With it, the kernel's text leaves the screen at
   `kdp_core zlib memory`, and the trace with it.

Boot, and when it stands still, take a photo of the whole screen. A short film of the last seconds is better, because
lines scroll away. The boot takes a little longer: the kext waits 1 ms after each line so that it is on the screen.

## Read it

```
anacpi: cpu0 1152ms #1 \_SB_.PCI0.SA0_._PS0()
anacpi:   cpu0 port 0x505 write8 = 0x30
anacpi:   cpu0 port 0x505 written
anacpi: cpu0 1161ms interrupts: pci8086,51ed@14, count 0x1
anacpi: cpu0 1166ms #1 done, AE_OK
anacpi:   cpu0 config 00:14.0+0x72 read16
anacpi:   cpu0 config 00:14.0+0x72 is 0x86
anacpi: cpu0 1170ms message interrupt: vector 0x71
anacpi:   cpu0 config 00:14.0+0x4 write16 = 0x406
anacpi:   cpu0 config 00:14.0+0x4 written
```

- `#1 ...` is a method that starts, `#1 done` its end with ACPICA's status and, if it returned a number, that number.
- `memory`, `port` and `pci` are registers that a method or ACPICA touches. `config` is a driver. `00:14.0+0x72` is
  bus, device, function and offset; the number behind `read` and `write` is the width in bits.
- `... is not there`: the driver asked for a method this firmware does not have. Nothing ran.
- `(time 512)`: the same register for the 512th time in a row. Only the 1st, 2nd, 4th, 8th... are printed, then
  `1000 times in all`.

**Where it froze:** the last `read` or `write` with no `is` or `written` for the same register below it, or the last
`#n` with no `#n done`. Other threads can still print a few lines after it. If everything printed is also done, the
freeze is not in an ACPI method, nor in an access to configuration space. Accesses that a driver makes to its device's
own registers do not pass this kext and are not shown.

**Only trust the last line once `[ PCI configuration end` is on the screen.** macOS turns the screen off and on again
while it sets up the PCI devices. In 3 of 5 test freezes around that moment, the screen lacked the last one or two
lines, so the access that froze was not on it. In the test freezes after that line, the screen was complete. If it is
missing from your photo, film the start, or read the trace from a COM1 port with `serial=3` if the PC has one.

## What it does not show

- Strings and buffers that methods return: only their type, since serial numbers are in those. Register values are
  printed. Look through a photo or log before you post it.
- Accesses with interrupts off inside ACPICA (its own event registers, sleep).
- Methods that firmware events start on their own have no `#n` line, only their registers.

## Build it into an existing stick

Only the kext collection (`xkc.bin`) changes. On a Mac, or on Linux with the kernel headers
(`tools/m27/kext/fetch_kernel_headers.py`, under Apple's SDK license):

```
# Mac
bash tools/m27/kext/AnathemaACPIPlatform/build.sh
# Linux
cargo build --release -p anathema-kc --bin anathema-kextld
bash tools/m27/kext/portable/build.sh tools/m27/kext/AnathemaACPIPlatform
```

Put the new `AnathemaACPIPlatform.kext` in place of the one in the assets folder of `anathema-core`, and run the same
`anathema-core build` command as for the stick again, with the same `--cache` and `--out`. Only the steps whose input
changed run again. The result is `kernel/xkc.bin` in the output folder.

Copy it to the stick as `\anathema\xkc-try.bin`, and the changed arguments as `\anathema\xargs-try.txt`. The loader
uses both [for one start](boot-report.md#trying-a-new-kext-collection-or-boot-args-once) and then goes back to the
stick's own files.
