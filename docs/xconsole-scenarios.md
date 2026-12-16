# The loader's console: worked examples

Each example below was run end to end on 2026-12-15 against an Anthem QEMU machine (macOS 27.3 26C5056a desktop,
q35, OVMF, KVM, Haswell CPU model), driven through the MCP server (`tools/xconsole/xconsole_mcp.py`) by
`tools/xconsole/tests/mcp_drive.py`, the way an assistant would call it. `>>>` lines are the tool calls, the text under
them is what came back (trimmed where marked `…`). `$` lines are host commands of the run. docs/xconsole.md explains
the console itself.

**What these prove, and what not.** They show the console's behaviour in QEMU with OVMF. Real firmware differs:
it may clear more RAM on a reset, run no terminal on COM1, leave USB unstarted on a fast boot, or map memory
differently. The memory that survived a reset here (the log area at 0x6000000) is a property of OVMF and QEMU's
warm reset, not a promise for real boards. The Z490 test (docs/xconsole-z490-test.md) is the first step on hardware.

The machine's COM1 is a QEMU chardev socket (`RUN/serial.sock`); the client connects to it as it would to
`/dev/ttyUSB0`.

## 1. A kernel panic, and memory after the warm restart

Goal: make the kernel panic at a chosen time without touching the stick, let the machine restart with its RAM
intact, stop the loader on the next start and read what the dead kernel left behind.

Set-up: `\anathema\xconsole` holds `wait=forever`, so every start stops at `start` until a client wakes it. Nothing
else is on the stick: report mode and the watchdog come from the console, for one boot.

```
>>> wake {"timeout": 180}   (1.1 s)
the loader stopped at: start

>>> command {"line": "watchdog report on"}
report mode for this boot: on

>>> command {"line": "watchdog kernel 30"}
kernel timer for this boot: 30 s

>>> command {"line": "watchdog"}
report mode: on (set by the console)
kernel timer: 30 s, spliced in when the loader prepares the kernel (from the console)
tco: off
previous run: the kernel timer did not fire
…

>>> boot {}
booting: the loader leaves boot services and starts the kernel; the console closes
```

macOS starts; 30 s after the kernel started the spliced timer panics it. COM1 shows:

```
panic(cpu 0 caller 0xffffff8006001bde): anathema watchdog: \anathema\xwatchdog ran out
Kernel slide:      0xfffffffffed44000
```

(Anthem's machine reported the panic through pvpanic and QEMU paused it, the machine's default `on_panic=pause`;
`anthem qmp xc cont` let it go on. The panic path then ran into the report mode's reset hook, which restarted the
machine: a warm reset, QEMU keeps the RAM.) The next start stops at `start` again:

```
>>> wake {"timeout": 120}   (0.0 s)
the loader stopped at: start

>>> read_text {"what": "report"}   (0.6 s)
watchdog: the kernel timer (\anathema\xwatchdog) FIRED in the previous run
(preliminary, made at the start stop: checkpoint and reset hook names come at the ready stop)
log area at 0x6000000 (physical): header 0x8000 bytes, kernel log ring at 0x6008000 (524288 bytes), panic buffer
at 0x6088000 (16384 bytes), kprintf ring at 0x608c000 (262144 bytes)

# Anathema boot report
…
## How the previous run ended
Reset hook 4 ran: unknown (the kernel panicked or halted; see the panic text).
Last checkpoint entered: _IOCPURunPlatformPanicActions
…
## Panic text
panic(cpu 0 caller 0xffffff8006001bde): anathema watchdog: \anathema\xwatchdog ran out
Panicked task 0xffffffa00a5ff970: 8 threads: pid 474: remindd
Backtrace (CPU 0), panicked thread: 0xffffff96739ea4d0, Frame : Return Address
0xffffffc801b12aa0 : 0xffffff8000273581 mach_kernel : _handle_debugger_trap + 0x471
…
0xffffffc801b12e80 : 0xffffff8000afd20d mach_kernel : _panic + 0x81
0xffffffc801b12f70 : 0xffffff8006001bde
0xffffffc801b12fe0 : 0xffffff8000203a9a mach_kernel : _hndl_allintrs + 0x9a
…
Kernel version:
Darwin Kernel Version 27.3.0: Tue Nov 17 19:03:47 PST 2026; root:xnu-13432.61.2~18/RELEASE_X86_64
```

The report at the `start` stop is preliminary (the hook names need the kernel file, read later; "Reset hook 4" is
`_PEHaltRestart` in the loader's list). The caller `0xffffff8006001bde` is the watchdog's trampoline in the log
area's header (0x6000000 + 0x1bde, mapped by the kernel with the rest of its image).

Then the RAM itself, at the addresses the report names:

```
>>> command {"line": "md 0x6000000 0x30"}            the log area's header: magic, kprintf count, reset hook id 4
0000000006000000  41 4e 58 4c 4f 47 30 31  90 76 00 00 00 00 00 00  |ANXLOG01.v......|
0000000006000010  04 00 00 00 00 00 00 00  00 00 00 00 00 00 00 00  |................|

>>> command {"line": "md 0x6088000 0x180"}           the panic buffer
0000000006088000  70 61 6e 69 63 28 63 70  75 20 30 20 63 61 6c 6c  |panic(cpu 0 call|
0000000006088010  65 72 20 30 78 66 66 66  66 66 66 38 30 30 36 30  |er 0xffffff80060|
0000000006088020  30 31 62 64 65 29 3a 20  61 6e 61 74 68 65 6d 61  |01bde): anathema|
0000000006088030  20 77 61 74 63 68 64 6f  67 3a 20 5c 61 6e 61 74  | watchdog: \anat|
…

>>> command {"line": "md 0x6008000 0x80"}            the kernel log (msgbuf) ring
0000000006008000  5b 20 20 20 20 30 2e 30  30 30 32 39 35 5d 3a 20  |[    0.000295]: |
0000000006008010  4c 6f 6e 67 74 65 72 6d  20 74 69 6d 65 72 20 74  |Longterm timer t|
…
```

Kernel variables, by their symbols (`llvm-nm` on the stick's `\anathema\xkernel`, the KDK kernel; physical address =
address - 0xffffff8000000000, the loader loads the kernel at 1 MiB):

| Symbol | Physical | Read at the next start | |
|---|---|---|---|
| `_version` | 0xb5ad30 | `24 f0 02 00 00 66 41 89 45 06 8b 43 48 …` (machine code) | overwritten |
| `_osversion` | 0x105cd30 | `ff ff ff ff …` | overwritten |
| `_vm_kernel_slide` | 0x105c800 | `0xffffffffffffffff` | overwritten |
| `_kernel_uuid_string` | 0x102a780 | `ff ff ff ff …` | overwritten |
| `_msgbufp` | 0xe99118 | `0x3c85c7ffffff38bd` (not a pointer) | overwritten |

**What survived the firmware's reset and what did not.** The log area at 0x6000000 (header, panic buffer, kernel
log, kprintf ring) came through intact: OVMF does not use that memory during its start. The kernel's own image at
1-21 MiB did not: OVMF's memory map at the `start` stop has firmware data at 0x900000-0x1780000, and every kernel
variable above reads as firmware contents. That is why the loader moves the kernel's logs into the log area in
report mode. The KASLR slide is therefore read from the panic text (`Kernel slide: 0xfffffffffed44000` on COM1);
the variable that held it is gone.

To finish, the timer is off for the next boot (it came from the console, not the stick), and the machine boots to the
desktop: `kern.osversion: 26C5056a` through adb.

What this does not show: a reset that clears RAM (most real firmware leaves RAM alone on a warm reset, some
memory-test on every start), or a hang where no reset hook runs (example 2).

## 2. A hang without a panic

Goal: a boot that stalls (no panic, nothing resets the machine), and what can be recovered after a reset. The stall:
a `boot-uuid` that names no volume, so the kernel waits for its root device for ever. Again `wait=forever` on the
stick, and nothing else; report mode stays off.

```
>>> wake {"timeout": 180}   (1.3 s)
the loader stopped at: start

>>> set_args {"line": "-v keepsyms=1 … rd=uuid boot-uuid=00000000-0000-0000-0000-00000000DEAD … slto_us=32000000"}
command line for this boot: -v keepsyms=1 … boot-uuid=00000000-0000-0000-0000-00000000DEAD …

>>> boot {}
```

COM1 shows `Still waiting for root device` after a minute; the machine is alive but goes nowhere. The reset button
(`anthem qmp xc system_reset`: a warm reset, RAM kept), and the next start stops at `start`:

```
>>> read_text {"what": "report"}
watchdog: the kernel timer did not fire in the previous run
…
## How the previous run ended
No reset hook ran. The machine reset itself (often a triple fault: a fault while the
kernel could not handle faults yet), or it hung and was switched off.
No checkpoint was entered.
…
## Kernel log, last 80 lines
…
[    2.144245]: [PCIe:0 2144245117 ns] [childPublished()] child QEMU QEMU HARDDISK Media(0x1000001f6) published
[    2.146598]: [PCIe:0 2146597674 ns] [childPublished()] child IOMediaBSDClient(0x1000001f7) published
[   12.652462]: anathema-dp: vbl tick 600: enable 0 notifies 0 txint 0
[   60.423047]: Still waiting for root device
[   71.651000]: anathema-dp: vbl tick 3600: enable 0 notifies 0 txint 0

>>> command {"line": "md 0x6000000 0x20"}
0000000006000000  41 4e 58 4c 4f 47 30 31  84 1a 00 00 00 00 00 00  |ANXLOG01........|
0000000006000010  00 00 00 00 00 00 00 00  00 00 00 00 00 00 00 00  |................|    (reset hook id 0: none ran)
```

What the console recovered: the kernel log up to the moment of the reset (the disk was found at 2.1 s, then nothing
but "Still waiting for root device" and the display driver's timer), the kprintf lines, and that no reset hook ran,
so it was a hang, not a panic. Without report mode there are no checkpoints. Then `boot` without changes: the
desktop came up (adb answered after 15 s).

## The watchdog: arm it, stall, see that it fired

The same stall, with the kernel timer armed from the console for this boot (60 s) and report mode on, nothing on
the stick but `wait=forever`:

```
>>> command {"line": "watchdog report on"}
report mode for this boot: on
>>> command {"line": "watchdog kernel 60"}
kernel timer for this boot: 60 s
>>> set_args {"line": "… boot-uuid=00000000-0000-0000-0000-00000000DEAD …"}
>>> command {"line": "watchdog"}
report mode: on (set by the console)
kernel timer: 60 s, spliced in when the loader prepares the kernel (from the console)
tco: off
previous run: the kernel timer did not fire
tco hardware: lpc 8086:2918, tco at 0x660: …
>>> boot {}
```

60 s after the kernel started, while it waited for its root device, the timer panicked it (`panic(cpu 2 caller
0xffffff8006001bde): anathema watchdog: \anathema\xwatchdog ran out` on COM1), the reset hook restarted the machine by
itself (this machine had `on_panic=none` by then, so QEMU did not hold it), and the next start:

```
>>> command {"line": "watchdog"}
…
previous run: the kernel timer FIRED (its panic is in the report)

>>> read_text {"what": "report"}
watchdog: the kernel timer (\anathema\xwatchdog) FIRED in the previous run
…
## How the previous run ended
Reset hook 4 ran: unknown (the kernel panicked or halted; see the panic text).
Last checkpoint entered: _IOCPURunPlatformPanicActions
…
## Panic text
panic(cpu 2 caller 0xffffff8006001bde): anathema watchdog: \anathema\xwatchdog ran out
Panicked task 0xffffff9cf4f1e970: 98 threads: pid 0: kernel_task
…
0xffffff8cf4e40f20 : 0xffffff80002b0332 mach_kernel : _processor_idle + 0x102
```

The Intel TCO watchdog (`watchdog tco SECS|off`) was not exercised this way: QEMU's ICH9 has one, the console reads
it (the `tco hardware` line), but no run armed it.

## 3. The firmware's screen output fails

`fail_screen=1` in `\anathema\xconsole` makes the loader treat every write to the firmware's screen console as
failed (a test switch for the Zenbook and Dell cases, where ConOut's OutputString returned errors). The client sits on
the QEMU FTDI adapter this time:

```
>>> connect {"device": ".../usbser.sock"}
>>> wake {"timeout": 180}   (2.3 s)
the loader stopped at: ready

>>> state {}
stop: ready
console: channel=com1,usb baud=115200 wait=0 write=1 fail_screen=1
…
* 4 usb ftdi 0403:6001 if 0 115200 baud usage 3

>>> command {"line": "log 12"}
usb map 00:03.0: no change
…
boot data: args 0x14aa000, tree 0x14ab000 (2900 bytes), map 0x14ac000, end 0x14bf000
…
leaving boot services (pausing 4 s)

>>> boot {}
$ anthem wait xc adb --timeout 300
adb: "xc" answers on 127.0.0.1:6561 (after 11 s)
```

The screen at that moment (runs/s3-screen-at-ready.png) shows the firmware's lines and the loader's first three, then
nothing: every later line failed on the screen. COM1 got them all the same (the loader falls back to COM1 when the
screen fails), the console kept the whole log (`log`), the adapter got it after the wake, and the boot went on to the
desktop. Before the wake the adapter got nothing.

## Listening never gets in the way

- `tools/xconsole/tests/qemu_listen.py noise`: during a whole loader phase, 44 KB of line noise, serial-mouse
  packets, 3D-printer and Arduino chatter and near misses of the wake sequence on COM1 and on the FTDI adapter:
  the hand-over to the kernel was reached, nothing woke the loader, the adapter received 0 bytes. PASS.
- `compare_logs.py`: the loader's output from banner to the jump into the kernel, upstream main (b2e6c1d) against
  this branch, addresses and measured rates masked. With `off` in `\anathema\xconsole`: identical (83 lines each).
  Without the file (listening, nobody waking it): one line more, `xconsole: listening on screen, com1`.

## 4. Fix and retry without rewriting the stick

### 4a. A boot argument and a patch, for one boot

The loader is woken at `ready` (no file on the stick; the client kept sending the wake sequence while the machine
started), the patch list is read, one patch address is switched off and a boot argument added:

```
>>> patch {"index": "0xffffff80007c06eb", "on": false}
>>> set_args {"append": "xctest=4"}
>>> command {"line": "state"}
stop: ready
command line: -v keepsyms=1 … anfb=1 slto_us=32000000 xctest=4
command line changed by the console
patches: 50 known, 2 off
…
>>> boot {}
```

"2 off": two patches share that address (`xskip` works by address, so they go on and off together). COM1, after
boot services ended:

```
xconsole: command line changed at the ready stop: … xctest=4
xconsole: patches left out: [ffffff80007c06eb]
anathema-xboot: patch left out (xskip): csrctl: programs are told allow-unrestricted-fs, else launchd refuses apple
daemons and notifyd crashes. the kernel's own csr checks are unchanged
anathema-xboot: patch left out (xskip): csrctl: programs are also told allow-apple-internal
…
Failed to send exception EXC_CORPSE_NOTIFY. error code: 5 for pid 157
Failed to send exception EXC_CORPSE_NOTIFY. error code: 5 for pid 158
…
```

The boot fails exactly as the patch's description says: without it launchd's daemons crash in a loop; adb never
answered within 300 s. The retry costs nothing: a reset (`anthem qmp xc system_reset`), nobody wakes the loader, and
the next boot uses the stick's settings again:

```
$ anthem wait xc adb --timeout 300
adb: "xc" answers on 127.0.0.1:6561 (after 25 s)
$ anthem adb xc sysctl kern.bootargs
kern.bootargs: -v keepsyms=1 debug=0x14e … anfb=1 slto_us=32000000          (no xctest=4)
```

A boot argument alone (no patch change) was also checked: `set_args {"append": "xctest=1"}` at `ready`, then `boot`;
in macOS `sysctl kern.bootargs` ended with `xctest=1`, and the desktop came up (Finder, Dock, WindowServer running).

### 4b. A new loader build over the line

```
>>> wake {"timeout": 180}   (1.9 s)
the loader stopped at: ready

>>> load_image {"local_file": ".../fresh-xboot.efi"}   (10.2 s)
399360 byte image uploaded and started; it brings its own console up (wake it again)

>>> wake {"timeout": 180}   (1.0 s)
the loader stopped at: ready

>>> read_log {}
xconsole: listening on screen, com1
hypervisor: kernel lock and tlb shootdown timeouts at the kernel's own vm value (slto_us)
tsc: about 3600 MHz, ratio 36
…
boot data: args 0x14aa000, tree 0x14ab000 (2900 bytes), map 0x14ac000, end 0x14bf000
image code at 0x7ca46000, handoff code at 0x7ca41000
…
leaving boot services (pausing 4 s)

>>> boot {}
$ anthem wait xc adb --timeout 300
adb: "xc" answers on 127.0.0.1:6561 (after 14 s)
```

The second loader is the uploaded one: it runs from a buffer the first one allocated (`image code at 0x7ca46000`;
the loader from the stick runs at 0x140001000 on this machine), it has its own console and log, and it booted macOS.
400 KB took 10 s at QEMU's COM1 speed. The first loader is still underneath; had the new one returned (a failed
build), the old session would have gone on (`the uploaded image returned: …`). The new loader reaches the boot volume
because the first one hands over its device and because the loader now opens the volume without exclusivity (an
exclusive open made the first attempt fail with "cannot open the boot file system").

## 5. Looking at the machine before it boots

```
>>> command {"line": "acpi"}
RSD  0x007fe53014      36 bytes
XSDT 0x007fe520e8      84 bytes
FACP 0x007fe4e000     244 bytes
DSDT 0x007fe4f000    8859 bytes
FACS 0x007feb2000      64 bytes
APIC 0x007fe4d000     144 bytes
HPET 0x007fe4c000      56 bytes
MCFG 0x007fe4b000      60 bytes
WAET 0x007fe4a000      40 bytes
BGRT 0x007fe49000      56 bytes

>>> command {"line": "acpi APIC"}
0000000000000000  41 50 49 43 90 00 00 00  03 49 42 4f 43 48 53 20  |APIC.....IBOCHS |
0000000000000010  42 58 50 43 20 20 20 20  01 00 00 00 42 58 50 43  |BXPC    ....BXPC|
0000000000000020  01 00 00 00 00 00 e0 fe  01 00 00 00 00 08 00 00  |................|
…

>>> command {"line": "pci"}
b:d.f   vendor:device class    hdr msi msi-x
00:00.0 8086:29c0     060000.00 00  -   -
00:01.0 1af4:1050     030000.01 00  -   3
00:02.0 1af4:1003     078000.00 00  -   2
00:03.0 1b36:000d     0c0330.01 00  -   16
00:04.0 1af4:1001     010000.00 00  -   5
00:05.0 1af4:1000     020000.00 00  -   4
00:06.0 1af4:1059     040100.01 00  -   2
00:07.0 1af4:1052     090000.01 00  -   2
00:08.0 1af4:1052     098000.01 00  -   2
00:1f.0 8086:2918     060100.02 80  -   -
00:1f.3 8086:2930     0c0500.02 80  -   -

>>> command {"line": "memmap"}
0x000000000000-0x000000087000 conventional  attr 0xf
…
0x000000900000-0x000001780000 boot data     attr 0xf
0x000001780000-0x00007b272000 conventional  attr 0xf
…

>>> command {"line": "cpuid 0"}
cpuid 0x0.0: eax 0x0000000d ebx 0x756e6547 ecx 0x6c65746e edx 0x49656e69          ("GenuineIntel")
>>> command {"line": "cpuid 1"}
cpuid 0x1.0: eax 0x000306c3 ebx 0x00040800 ecx 0xf7fa3203 edx 0x178bfbff          (family 6 model 0x3c: Haswell)
>>> command {"line": "rdmsr 0x1b"}
msr 0x1b = 0x00000000fee00900                                                     (APIC base, enabled, BSP)
>>> command {"line": "rdmsr 0x10"}
msr 0x10 = 0x00000002b8ddf526                                                     (TSC)
>>> command {"line": "rdmsr 0x277"}
msr 0x277 = 0x0007040600070406                                                    (PAT)
>>> command {"line": "rdmsr 0xce"}
msr 0xce = 0x0000000080000000                                                     (platform info)
>>> command {"line": "rdmsr 0x12345678"}
error: fault (address not accessible)

>>> read_memory {"address": "0xfee00020", "length": 32}
00000000fee00020  00 00 00 00 a0 a0 a0 a0  a0 a0 a0 a0 a0 a0 a0 a0   |................|
00000000fee00030  14 00 05 00 00 00 00 00  00 00 00 00 00 00 00 00   |................|   (local APIC version 0x14)
```

The xHCI (00:03.0) has 16 MSI-X vectors, so the loader leaves AppleUSBXHCIPCI on MSI (its INTx patch is for
one-vector controllers). The MSR that does not exist raised a #GP; the console's guard caught it and the loader
kept running.
