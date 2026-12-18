# The loader's remote console (xconsole)

anathema-xboot listens on COM1 and on USB serial adapters while it prepares a boot. A client on another computer
can stop it, look at the machine (memory, I/O ports, MSRs, PCI, ACPI, the UEFI memory map and variables, the boot
volume), read what the previous kernel run left in RAM, change the kernel command line and the loader's patches for
one boot, upload a new loader build and start it, and then let the boot go on. The console lives only in the loader:
it closes when boot services end, right before the kernel starts.

It speaks the wire protocol of m1n1 1.9.9 (Asahi Linux's bootloader), so m1n1's proxy clients can talk to it; the
x86 and loader commands are additions in a number range m1n1 does not use. The host side is
`tools/xconsole/xconsole.py` (a client and command line tool, Python standard library only) and
`tools/xconsole/xconsole_mcp.py` (an MCP server, so an assistant can drive a boot).

## Waking the loader

Nothing has to be set up on the stick. The loader always listens, never waits and never stops a boot by itself.
It stops only when it receives the wake sequence `~xboot-wake-7e1c9a5~` on a channel: the client sends it again and
again until the loader answers (a line of text and an m1n1 `REQ_BOOT` message with code 0x100), and the loader stops
at its next safe point:

| Stop | Where | What can still change |
|---|---|---|
| `start` | right after the loader came up, before it reads the kernel | everything: command line (also boot-uuid), patches, report mode, kernel timer, TCO |
| `ready` | everything prepared (command line, device tree, patches, USB map, report.txt), boot services end next | command line (boot-uuid stays: the device tree has it), patches, kernel timer (if spliced in), TCO |

A wake sequence that arrives between the two stops stops the loader at `ready`. The `start` stop comes a moment
after the loader starts, and the firmware swallows what arrives before that (its boot menu reads keys), so to be sure
to stop at `start` put `wait=N` or `wait=forever` in the file. The loader looks at its input
whenever it prints a line and through the whole 4-second pause before boot services end, so a client that keeps
sending the sequence always gets the `ready` stop at the latest. Once a session is open the loader answers each stop
with a `REQ_BOOT` message whose code is the stop (1 `start`, 2 `ready`). `cont` goes on to the next stop, `boot`
boots without stopping again.

Line noise, a serial mouse, or a device that talks on its own (a 3D printer, an Arduino) cannot stop a boot: only the
exact 20-byte sequence does (unit tests feed it 16 MiB of noise, mouse packets, printer and Arduino chatter and every
one-byte miss of the sequence; a QEMU check does the same on COM1 and a USB adapter through a whole boot).

### USB serial adapters stay silent until woken

An adapter may be connected to something else (a printer, a microcontroller). Until our client woke the loader on
that adapter, the loader only reads from it: it sets the line speed and format, but sends no data, no log and does not
touch the modem lines (DTR resets many Arduinos). After the wake it raises DTR and RTS and gets the loader's log. COM1
gets what the loader always sent it; after a wake on COM1 it gets the whole log.

### `\anathema\xconsole` (optional)

Only for overrides; one setting per line or separated by spaces, `#` starts a comment:

```
off                no listening at all: the loader behaves as before the console
wait=10            stop at the start and wait this many seconds for the wake sequence (0..600)
wait=forever       stop at the start until a client wakes the loader
channel=com1       only COM1 (or usb, or all, the default)
baud=57600         line speed of COM1 and the adapters (default 115200)
write=0            refuse every write in a session
fail_screen=1      test only: act as if every write to the firmware's screen console failed
```

## Security

The console has no password. Whoever can send bytes to COM1 or plug a USB serial adapter into the machine while the
loader runs can stop the boot and take it over: read and write memory, read and write files on the stick, change the
kernel's command line and patches, start another EFI program. That is the same reach as someone at the keyboard with
the stick in their hand, but over a cable. On a machine where that matters, put `off` in `\anathema\xconsole` (no
listening at all) or `write=0` (look, but change nothing). The console ends when boot services end; it is not
reachable from macOS.

## Writes, and what is noted

Reads are always allowed. Writes are allowed in a session unless the file says `write=0`: memory, I/O ports, MSRs,
PCI config space, `P_CALL`, files on the boot volume, UEFI variables (only in Anathema's own namespace,
`a5b3c1f0-7e2d-4c8a-9b61-3d0e5f2a8c47`), loading an image, the kernel timer, report mode and the TCO watchdog. Every
write and every change (command line, patches) is noted in `\anathema\boot.log` with what, where and how much, for
example `xconsole write: write 4 bytes at 0x1100 value 0xabcd: done`. The client may always write into buffers it
got from `P_MALLOC`/`P_MEMALIGN`; that is how string and file arguments travel. There is no firmware flashing.

Memory and MSR accesses are guarded: while one runs, #GP and #PF go to the console (through the firmware's
EFI_CPU_ARCH_PROTOCOL), which skips the access and answers "fault" instead of hanging. A non-canonical address, an
unmapped page or an MSR the CPU does not have is reported, not fatal. An MMIO read of a device that is not there gives
all ones, as on any PC.

## Channels

| Channel | m1n1 iodev | Status |
|---|---|---|
| COM1, a 16550 at 0x3f8 (found by its scratch register) | 0 | QEMU: works. Real hardware: to be tested on the Z490 (docs/xconsole-z490-test.md) |
| the screen and keyboard (typed commands) | 2 | QEMU: the screen shows the log; the keyboard path is the firmware's ConIn |
| FTDI FT232R/BM/H/X, FT2232/4232 | 4.. | QEMU's usb-serial (an FT232BM): works, including plugging it in while the loader runs |
| Silicon Labs CP210x | 4.. | unit tests against the vendor's request set only, NOT tested on hardware |
| WCH CH340/CH341 | 4.. | unit tests only, NOT tested on hardware |
| Prolific PL2303 (HX, HXN) | 4.. | unit tests only, NOT tested on hardware |
| CDC-ACM (Pico, Arduino, many boards) | 4.. | unit tests only, NOT tested on hardware |

USB adapters are found through the firmware's EFI_USB_IO_PROTOCOL; the console does not start USB controllers itself,
so on a board whose "fast boot" leaves USB off, an adapter is not seen (use COM1, or turn fast boot off). A firmware
that runs its own terminal on COM1 (QEMU's OVMF does) gives the console COM1 only after the wake: until then the
terminal turns what arrives into key presses, which the console also reads.

## The client

```
tools/xconsole/xconsole.py --dev /dev/ttyUSB0 state
tools/xconsole/xconsole.py --dev RUN/serial.sock args ; acpi ; pci ; boot       (several commands: separate with ;)
tools/xconsole/xconsole.py --dev /dev/ttyUSB0 term                              (typed console in this terminal)
```

`--dev` takes a serial device, a unix socket (QEMU's `-serial unix:...` or a chardev socket) or `tcp:host:port`.
Every invocation wakes the loader first (unless `--no-wake`); a session stays open between invocations on COM1. A
USB adapter in QEMU disappears when its socket closes, so use one invocation (or the MCP server) there.

Commands: `wake`, `term`, `state`, `info`, `args [NEW...]`, `patches`, `patch N on|off`, `log`, `prevlog`, `report`,
`bootlog`, `usbmap`, `watchdog`, `acpi [SIG [N]]`, `pci`, `memmap`, `cpuid LEAF [SUB]`, `rdmsr MSR`, `md ADDR LEN`,
`dump ADDR LEN FILE`, `ls PATH`, `get PATH FILE`, `put FILE PATH`, `rm PATH`, `load FILE.efi`, `cont`, `boot`,
`reboot`, and `do 'typed command'` for anything the typed console has.

### MCP server

```
claude mcp add xconsole -- python3 /path/to/anathema/tools/xconsole/xconsole_mcp.py
```

Tools: `connect`, `wake`, `state`, `command` (any typed-console command), `call` (a raw proxy call), `read_log`,
`read_text` (report, prevlog, bootlog, usbmap, patches, watchdog), `read_memory`, `dump_memory`, `write_memory`,
`list_files`, `read_file`, `upload_file`, `set_args` (whole line or `append`), `patch`, `load_image`, `cont`, `boot`,
`reboot`, `tty_text`, `disconnect`. `tools/xconsole/tests/mcp_drive.py` drives the server the way an MCP client does,
from a list of steps, and prints a transcript.

## Typed console

After the wake, Enter switches the channel to typed commands (binary packets are still understood):

```
state                      where the loader is, its command line, channels
md ADDR [LEN]              hex dump of memory (default 0x100 bytes)
mr8|mr16|mr32|mr64 ADDR    read one value       mw8|mw16|mw32|mw64 ADDR VAL   write one
in8|in16|in32 PORT         read an I/O port     out8|out16|out32 PORT VAL     write one
rdmsr MSR | wrmsr MSR VAL  model-specific registers
cpuid LEAF [SUB]
pci                        PCI functions with class and MSI/MSI-X vectors
pci B:D.F [OFF [LEN]]      config space dump    pciw B:D.F OFF WIDTH VAL
acpi | acpi SIG [N]        ACPI tables, or one dumped
memmap                     the UEFI memory map
vars | var GUID NAME       UEFI variables
ls [PATH] | cat PATH | hd PATH   files on the boot volume
args | args NEW LINE...    the kernel command line, or a new one for this boot
patches | patch N|VA on|off   the loader's kernel patches, on or off for this boot
usbmap | dt | bootlog      what the loader prepared (at the ready stop)
log [N] | prevlog [N] | report   this run's log, the previous kernel run's log, report.txt (last N lines)
watchdog                   the kernel timer and the TCO watchdog, and whether the timer fired last run
watchdog kernel SECS|off   the kernel-spliced timer for this boot (needs report mode)
watchdog report on|off     report mode for this boot (at the start stop)
watchdog tco SECS|off      the Intel TCO watchdog for this boot
baud N                     change the line speed of this channel
cont | boot | reboot       go on to the next stop / boot without stopping / restart
```

## Watchdogs

`watchdog` shows both watchdogs the loader knows:

- the kernel-spliced timer (`\anathema\xwatchdog`, or `\anathema\xwatchdog-try` on a test boot): the kernel panics so
  many seconds after it started, through a trampoline in front of the `_lapic_interrupt` checkpoint. It needs report
  mode (`\anathema\xreport`), which the console can also turn on for one boot at the `start` stop. At `ready` the
  timer can be changed or turned off, but only turned on if it was spliced in.
- the Intel TCO hardware watchdog (`\anathema\watchdog`, `tco.rs`): ICH9 to 8/9-series chipsets (with an RCBA); newer
  PCHs are reported as not supported. At `start` the console's choice replaces the file for this boot; at `ready` it
  acts on the hardware at once. While a client will stop at `ready`, the loader arms the TCO only after that stop, so
  it does not run out under the operator.

`report` starts with whether the kernel timer ended the previous run (its panic text is in the panic buffer).

## Protocol

Framing, checksum and the generic commands are m1n1 1.9.9's (`src/uartproxy.c`, `src/proxy.h`): requests of 64 bytes
(type `0xXXAA55FF`, 56-byte body, checksum), replies of 36 bytes; `REQ_NOP`, `REQ_PROXY`, `REQ_MEMREAD`,
`REQ_MEMWRITE`, `REQ_BOOT` (target to host), `REQ_EVENT` (target to host, kept for a later hypervisor mode). Data
checksums cannot be turned off (all channels are serial lines). A memory write's data is taken in full and checked
before anything is written.

m1n1 commands answered: `P_NOP`, `P_EXIT` (= boot), `P_CALL` (UEFI calling convention), `P_GET_BOOTARGS` (the
boot_args page at `ready`), `P_GET_BASE`, `P_SET_BAUD`, `P_UDELAY`, `P_SET_EXC_GUARD` (accepted, every access is
guarded), `P_GET_EXC_COUNT`, `P_REBOOT`, `P_WRITE/READ/SET/CLEAR/MASK/WRITEREAD` 8-64, `P_MEMCPY/MEMSET` 8-64,
`P_GZDEC`, `P_MALLOC`, `P_MEMALIGN`, `P_FREE`, `P_HEAPBLOCK_ALLOC`, `P_IODEV_*`. Every other m1n1 command (the
ARM, Apple and hypervisor ones, `P_XZDEC`) answers status -1, "unsupported".

The loader's own commands. Data comes back in a result buffer: the retval is its length, `P_X_RESULT` gives its
address, `REQ_MEMREAD` fetches it. String and buffer arguments are (address, length) of a `P_MALLOC` buffer.

| Op | Name | Arguments | Returns |
|---|---|---|---|
| 0x8000-02 | IN8/16/32 | port | value |
| 0x8003-05 | OUT8/16/32 | port, value | |
| 0x8010/11 | RDMSR / WRMSR | msr [, value] | value |
| 0x8020 | CPUID | leaf, subleaf | 16 bytes eax ebx ecx edx |
| 0x8030/31 | PCI_READ / PCI_WRITE | sbdf, offset, width [, value] | value |
| 0x8032 | PCI_LIST | segment | 16-byte records: sbdf, ids, class, header, MSI vectors, MSI-X table size |
| 0x8040 | ACPI_LIST | | 16-byte records: signature, length, address (RSDP, XSDT, the tables, DSDT, FACS) |
| 0x8041 | ACPI_GET | signature as u32, index | the table |
| 0x8050 | MEMMAP | | 40-byte records: type, phys, virt, pages, attributes |
| 0x8060/61/62 | VAR_READ / VAR_LIST / VAR_WRITE | guid ptr, name ptr, len [, attrs, data ptr, len] | attributes + data / text |
| 0x8070-73 | FILE_LIST / READ / WRITE / DELETE | path ptr, len [, data ptr, len] | text / data |
| 0x8080 | STATE | | text |
| 0x8081/82 | ARGS_GET / ARGS_SET | [ptr, len] | text |
| 0x8083/84 | PATCHES / PATCH_SET | [index, on] (index u64::MAX: by kernel VA in arg 3) | text |
| 0x8085 | USBMAP | | text (at `ready`) |
| 0x8086 | DEVTREE | | the device tree (at `ready`) |
| 0x8087 | LOG | offset | u64 end offset, then the log from the offset |
| 0x8088 | PREV_LOG | | the previous kernel run's log from RAM |
| 0x8089 | REPORT | | whether the timer fired, where the log area is, report.txt |
| 0x808a | BOOT_LOG | | boot.log as written at `ready` |
| 0x8090 | BOOT | 1 = next stop, 0 = boot | 1 when another stop follows |
| 0x8091 | LOAD_IMAGE | ptr, len | (the image is started after the reply) |
| 0x80a0 | WDT_INFO | | text |
| 0x80a1 | WDT_SET | seconds (0 off) | |
| 0x80a2 | TCO_SET | 0 off / 1 arm, seconds | |
| 0x80a3 | REPORT_MODE | on | |
| 0x80fe | INFO | | version, write allowed, stop, request size |
| 0x80ff | RESULT | | address of the result buffer |

Status codes in the proxy reply: 0 ok, -1 unsupported, -16 denied (`write=0`), -17 fault, -18 invalid argument
(with a reason in the result buffer for `ARGS_SET`), -19 firmware call failed (retval: the EFI status), -20 not
available at this stop.

## Tests

- `cargo test -p anathema-xboot --test console`: framing and checksum against m1n1's, resync after garbage and at
  every split point, every command's decoding and permission rule against a mock machine, the write audit, the
  typed console, the wake sequence against noise, adapter identification and their set-up requests.
- `tools/xconsole/tests/qemu_listen.py noise|usbwake`: a booting QEMU machine; chatter on COM1 and the USB adapter
  never stops it and the adapter receives nothing; waking over the adapter works.
- `tools/xconsole/tests/mcp_drive.py STEPS.json`: a boot driven through the MCP server.
- `docs/xconsole-scenarios.md`: worked examples, each run end to end.
