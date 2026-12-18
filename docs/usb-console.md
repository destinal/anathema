# The kernel log on a USB serial adapter

Most PCs no longer have a COM port, so `serial=3` has nowhere to send the kernel's log once macOS has started.
`AnathemaUSBConsole` sends the same log to a USB serial adapter (FTDI or Silicon Labs CP210x) plugged into the test PC.
A second computer reads it through another adapter or a null-modem cable.

It is off unless you set the boot-arg, so a normal stick never sends anything to an adapter.

## What it sends

- Once macOS's USB stack has found the adapter, usually about a second into the boot, the kext sends the kernel's
  message buffer from the start of the boot. This is the same text `dmesg` shows: `printf` and `IOLog` lines with
  their timestamps.
- A line `[anusbcon] ---- end of the replay, live from here ----` follows, and after it each new kernel log line
  arrives within about 0.1 s.
- Line ends are CR LF.
- If the log grows faster than the adapter can send it, or the adapter stops taking data, the kext drops text and
  later sends a line `[anusbcon] N bytes of the kernel log dropped`. The kernel never waits for the adapter. A
  failing adapter is retried with pauses that grow up to 30 s.
- The kext uses only the first adapter it finds.
- If you unplug the adapter, the kext stops. When you plug it back in, the kext sends the replay again, which is
  the whole message buffer up to that point (512 KiB on 27.3), followed by the live lines.

### Not sent

- The panic text. When the kernel panics, the other CPUs stop and interrupts go off, and USB transfers need both
  to finish. The kext sends everything logged up to the panic, but not the panic report. To get that report, use
  the [boot report](boot-report.md) (`\anathema\xreport`), a screen photo, or COM1.
- `kprintf` output. That only goes to COM1 (`debug=0x8`), not to the message buffer.
- Userspace logs (unified logging). The kext sends only the kernel log.

## Turn it on

Add `anusbcon=1` to the boot arguments. For a stick, that means the line in `\anathema\xargs.txt` on the ESP. To
change the arguments for one boot only, use the loader console (`xconsole.py args`).

| Boot-arg | Default | Meaning |
| --- | --- | --- |
| `anusbcon=1` | off | Turn it on. |
| `anusbcon_baud=N` | 115200 | Line speed. FTDI chips manage up to 3000000; CP2102 up to 921600 (CP2102N 3000000). Set the reader to the same speed. |
| `anusbcon_replay=0` | 1 | Skip the replay and send only new lines. |
| `anusbcon_testpanic=N` | off | Test machines only: panic on purpose N s after the replay has gone out. |

The kext has to be in the kernel collection: `AnathemaUSBConsole.kext` in the build assets, as one of the
optional kexts. With the boot-arg unset, it leaves the adapter alone.

## Adapters

| Chip | USB ids matched |
| --- | --- |
| FTDI FT232R, FT232BM, FT-X | 0403:6001, 0403:6015 |
| FTDI FT2232, FT4232H, FT232H | 0403:6010, 0403:6011, 0403:6014 (first port) |
| Silicon Labs CP2102/CP2102N/CP2104, CP2105, CP2108 | 10c4:ea60, 10c4:ea61, 10c4:ea70, 10c4:ea71 (first port) |

macOS 27 ships no kernel driver for either family. Apple's FTDI driver and Silicon Labs' driver are DriverKit
extensions, and those do not load on Anathema.

## Wiring

Use either two adapters with three wires between them, or one ready-made null-modem cable.

- **Two adapters (for example two CP2102 boards).** Plug board A into the test PC and board B into the reading
  computer. Connect A's TXD to B's RXD, A's RXD to B's TXD, and GND to GND. Leave 3V3/5V, RTS, CTS and DTR
  unconnected, because each board takes power from its own USB port. Use 3.3 V boards on both sides, or check that
  the levels match.
- **A ready-made cable.** A USB-to-USB null-modem cable with an FTDI chip at each end (FTDI's "USB-NMC" type) needs no
  wiring. Each end shows up as an FTDI adapter on its own computer.

Plug the test PC's end into a port that macOS's USB driver handles. On a desktop, use a rear port on the
chipset's own controller. To check the wiring without the test PC, plug both adapters into the reading computer. Run
`stty -F /dev/ttyUSB1 115200 raw -echo; cat /dev/ttyUSB1` in one terminal and
`stty -F /dev/ttyUSB0 115200 raw -echo; echo hello > /dev/ttyUSB0` in another. If `hello` does not arrive, TX and
RX are probably not crossed.

## Read it

On Linux the adapter is `/dev/ttyUSB0` (your user needs the `uucp` group on Arch or `dialout` on Debian/Ubuntu):

```
stty -F /dev/ttyUSB0 115200 raw -echo
cat /dev/ttyUSB0 | tee anusbcon.log
```

On macOS use `stty -f /dev/cu.usbserial-XXXX 115200 raw` (or `/dev/cu.SLAB_USBtoUART`). `screen /dev/ttyUSB0 115200`
and `picocom -b 115200 /dev/ttyUSB0` work too. Start the reader before the test PC boots so the replay is not missed.
If you do miss it, the replay is sent once per boot.

The loader console client, `tools/xconsole/xconsole.py` on the `xboot-console` branch, uses the same adapter before
the handoff. Stop it after `boot` and start `cat` to read the kernel's part of the boot.

## Test in QEMU

QEMU's `usb-serial` device is an FTDI FT232BM (0403:6001, bcdDevice 4.00). With Anthem:

```
anthem set NAME "qemu_args=-chardev file,id=ucon,path=$PWD/ttyUSB.log -device usb-serial,bus=xhci.0,port=2,chardev=ucon -trace enable=usb_serial_*"
```

Use a USB 2 port of `qemu-xhci` (1 to 4) that the machine leaves free. Anthem uses 1, 3 and 4. The log file gets
what the guest sends. The QEMU log's `usb_serial_set_baud` / `usb_serial_set_data` lines show the line settings the
kext asked for. CP210x has no QEMU model. `tools/m27/kext/AnathemaUSBConsole/test.cpp` checks its control requests
on the host.

## How it works

`tools/m27/kext/AnathemaUSBConsole`:

- It matches interface 0 of the adapters above.
- At start it sends the adapter's setup requests (`usbser_proto.h`).
- It then copies the kernel's message buffer (xnu's `msgbufp`, `struct msgbuf`) into a ring of its own
  (`logtail.h`), and sends that ring with one asynchronous bulk-out transfer at a time.
- A timer on its own work loop checks the message buffer every 20 ms while there is text to send, and every 100 ms
  otherwise. It never takes the kernel's log lock and never writes to the buffer.
- `msgbufp` is not part of a KPI symbol set. Anathema's kernel-collection linker resolves it from the kernel's
  symbol table, and the kext checks that it really points to a message buffer before reading it.
