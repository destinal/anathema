# The boot log on a USB 3 debug cable

Laptops have no serial port, and a USB serial adapter only works once macOS's USB drivers run
([usb-console.md](usb-console.md)). Most xHCI controllers have a way around that, the *Debug Capability* (DbC, xHCI
specification section 7.6): with a USB 3 debug cable between two computers, the controller itself shows up on the
other one as a small USB device. The loader uses it to send its own output, and then the kernel's log from the kernel's
first steps on, a panic's text included.

**Status:** works in QEMU with a test-only model of the capability (26C62 kernel: the log from its first line, an early
panic with its whole backtrace). Not yet tried on hardware with a cable.

It is off unless you ask for it, and it only sends. The PC being tested accepts nothing over the cable: the pipe in
that direction never gets a buffer. Switched on, it shows the kernel's log, kernel addresses included, to whoever holds
the other end.

## What you need

- A USB 3 A-to-A **debug cable**: one without the power line (VBUS). An ordinary A-to-A cable connects the power
  supplies of the two computers and can damage them.
- A USB 3 port on the test PC that belongs to a controller with the capability. The loader says which ones have it.
- A second computer. On Linux the `usb_debug` driver makes it a `/dev/ttyUSB*`.

## Turn it on

Put a file `\anathema\xdbc` on the ESP. It can be empty, or hold these words:

| Word | Default | Meaning |
| --- | --- | --- |
| `wait=MS` | 300 | How long the loader waits for the other computer at the start, at most 500. Text is kept until it is there. |
| `keep` | off | Start again after macOS's USB driver has reset the controller (see below). |
| `loader-only` | off | Send only the loader's output and leave the kernel alone. |

## Read it

Start this on the other computer before the test PC. It goes on through reconnects, which can change the device's
number:

```
sudo modprobe usb_debug
while true; do for t in /dev/ttyUSB*; do [ -c "$t" ] && stty -F "$t" raw -echo && cat "$t"; done; sleep 0.2; done | tee boot.log
```

## What it sends

- The loader's screen output, and after it leaves the firmware what it sends to COM1. The text of a loader that found
  the cable late is kept (64 KiB) and arrives then.
- The kernel's message buffer (`printf`, `IOLog`: what `dmesg` shows) from its first byte, and `kprintf` text if
  `debug=0x8` is among the boot arguments.
- On a panic, the rest of the log and the panic text, for at most two seconds and only while the other computer reads.
- When the other computer does not read, the kernel's text stays in the kernel's own buffer (512 KiB) and goes out
  later. Nothing ever waits for the cable.

## Where it ends

macOS's USB driver resets the controller when it starts, which switches the capability off. That is the hand-over: from
then on the port is a normal one and nothing touches the controller any more. The later log can go to a
[USB serial adapter](usb-console.md). With `keep`, the capability is switched on again one second after the reset, next
to the running driver, as the specification allows. The port with the cable then stays a debug port.

A controller whose capability survives a driver's reset (the specification leaves that choice) goes on sending either
way.

## When nothing arrives

- The loader prints one line per controller: `is ready for one`, `no debug capability` and so on, then
  `connected after N ms`, or `nobody there, off` when it comes to preparing the kernel. Without a cable by then, the capability
  is switched off, the kernel is not changed, and the boot goes on as without the file.
- If both computers were on before the cable's port was switched to debug, the link can be stuck. Pull the cable and
  put it back.
- `loader output only, the kernel cannot reach the controller`: the firmware put the controller's registers above the
  memory the kernel maps (RAM size plus 4 GiB). Look for "Above 4G decoding" in the firmware setup and switch it off.
- With a kernel collection so large that the log area is off (`LOG AREA OFF`), only the loader's output is sent.

## How it works

- `crates/anathema-xboot/src/dbc.rs` has the rings and the state, all in one block of reserved memory. Every step is a
  poll that does what is possible and returns. A pulled cable, a failed transfer or a halted pipe that stays halted
  leads to fresh rings, and text the other computer has not confirmed is sent again.
- `src/usb_debug.rs` finds the controllers and connects the loader's output.
- For the kernel the loader copies one function, `kernel_pump`, behind the [boot report](boot-report.md)'s log area
  and hooks it into functions on the boot path, the timer interrupt (at most once per millisecond) and the panic path.
  It reaches the controller and the rings through the kernel's own map of physical memory. The other computer does not
  notice the change of owner.
- `tests/dbc.rs` runs all of it against a simulated controller. With `ANATHEMA_XBOOT_EFI` set to a built loader, it
  also runs the function's code as built, moved to another address.

The device uses the ids of Linux's own DbC console (1d6b:0010), which `usb_debug` looks for.
