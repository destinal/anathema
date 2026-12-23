# Kernel drivers that clean up after themselves

Rules for every kext of ours (`tools/m27/kext`), a checklist for reviewing one, and how to test one with ten rounds of
"use, unload, load". A driver that breaks these rules works fine on the day it is written. It fails when a USB adapter is
pulled out, when the machine sleeps, or when a `start()` stops half way on hardware nobody here owns.

## What macOS does (xnu's public source)

- `terminate()` first marks the service inactive, then calls `willTerminate()`, then the children's `stop()`, then ours.
  Memory goes in `free()`, when the last reference is released, which can be much later.
- **A `start()` that returns false gets no `stop()`, only `free()`.** Whatever it set up by then has to be undone by
  `start()` itself.
- `kmutil unload` terminates the services first and looks for left-over objects afterwards. A driver that keeps one is left
  stopped and still loaded.
- A driver of the boot collection can only be unloaded if its Info.plist has `OSMutableSegmentCopy` (the kernel keeps a clean
  copy of its data for the next load). Without the key the kernel refuses before it stops anything ("unsupported by
  cache"). Our images don't have it, so on a user's machine none of our drivers is unloaded. Hot-unplug, failed starts and
  sleep still happen there, and unloading is how we test the same code.

## Two kinds of driver

**Device drivers** (Ethernet, Wi-Fi, sound, PS/2, I2C, USB) stop, unload and load again, any number of times.

**Infrastructure** refuses: ACPIPlatform, AMFI, Sandbox, FB, Accel, AMDGPIO, Platform. Others keep pointers into these for as
long as the machine runs: the interrupt controllers, the security policy, WindowServer's screen, the firmware's own code.
They have `OSBundleAllowUserTerminate` = false in Info.plist, so an unload is refused before anything is stopped, also in a
collection that has `OSMutableSegmentCopy`. Refusing in the module's stop function alone is too late: the services are
terminated and the classes removed by then. A failed `start()` still cleans up.

## The order of a stop

1. `willTerminate()`, on the work loop: set the "ended" flag that every handler looks at, cancel timers, tell the hardware to
   send no more interrupts. Children are still there, so nothing is sent to one that has stopped.
2. `stop()`: `PMstop()` if the driver joined power management. It waits for a `setPowerState()` that is running.
3. Detach the network interface or the audio engine.
4. Stop the chip on the work loop, wait until its DMA engines say they are idle.
5. Remove and release the event sources (interrupts, timers, command gates). USB: abort the pipes before that, their
   completions set timers.
6. End our own threads with `anaThreadEnd()` (`shared/thread_end.h`), which waits without a limit.
7. `anaPCIQuiet()` (`shared/pci_quiet.h`): bus mastering off. A card that still writes would write into memory that belongs
   to somebody else by then.
8. Close the provider, call the superclass's `stop()`.
9. `free()`: buffers, locks, maps. Every step looks at what exists, so a failed `start()` can use the same code.

## Review checklist

- [ ] Every `return false` in `start()` after the first allocation goes through the same teardown as `stop()`.
- [ ] What can fail comes before a child is published or `registerService()` is called.
- [ ] Every `addEventSource` has a `removeEventSource` and a `release`; every timer is cancelled first.
- [ ] No handler, completion or timer can run after the thing it uses is gone. Which lock or work loop makes sure?
- [ ] A wait for a thread or for DMA has no "give up and free anyway".
- [ ] `kernel_thread_start()` gives a reference: `thread_deallocate()` it.
- [ ] A lock shared with children lives as long as the last child (the child holds a reference to the driver).
- [ ] User clients: every method checks that the driver is still there, and what the client points to is reference-counted.
- [ ] Bus mastering is switched off again, interrupts are masked at the device.
- [ ] Notifiers, resources, sysctls, address space handlers and interrupt controllers are taken back, or the driver refuses.
- [ ] Sleep: PCI and USB devices lose their state in S3. `setPowerState()` stops the chip, and sets it up from nothing on wake.
- [ ] Ten rounds pass, and the numbers below are 0.

## DMA memory below 4 GiB

`inTaskWithPhysicalMask()` with a 32-bit mask keeps to it only for more than one page. A single page can come from anywhere
(seen on 27.3 in a VM with 6 GB). Ask for two pages, and check the address you get.

## Ten rounds

`tools/m27/test/kext-citizen/rounds.sh` runs in macOS as root, in a **test machine**: a bad driver panics it.

1. Build a test collection: add `OSMutableSegmentCopy` = true to the Info.plist of the drivers under test. Never in an image
   for users.
   Put PCI cards behind a `pcie-root-port`, as on a PC. macOS resets a card before it gives it to the next driver, and that
   fails for a QEMU card directly on the root bus: then only every second load starts the driver.
2. On the VM's host: `serve.py` (prints its port; the guest reaches it at the gateway of QEMU's user network).
3. In macOS: `sudo nohup bash rounds.sh -c net -p PORT net.summyt.anathema.em AnathemaEM > /tmp/rounds.out 2>&1 &`
   (`-c audio` for sound, `-c none` for the others).

| Line | Good | Bad means |
|---|---|---|
| `its memory A -> B` | B is `0K` | what the kernel still has on the driver's account after it is gone: a leak |
| `1000 of 1000 pings, 0.3 ms` | under 20 ms | frames wait for the driver's timer: no interrupts after this start |
| `checksums equal` | both ways | data is damaged or lost |
| classes "every" | none of ours | an object is left by every round |
| zones | none in every round | a leak of memory from shared kernel zones; other programs grow too, so compare with a run of another driver |
| no `RESULT` line | | the machine panicked: read its serial console |

A leak of whole pages shows best in "its memory": the kernel counts them for the driver that asked, and the account stays after
the driver is gone. Small allocations only show in the shared zones. Wired memory of the whole machine moves by megabytes on its own and proves little.
