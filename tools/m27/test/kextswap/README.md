# kextswap: another build of one of our kexts in a running test VM

Test VMs only. The host writes the new build into the memory of the stopped VM through QEMU's gdb socket. No kernel, kext, loader or image has
code for it, so nothing here can reach a user's machine.

## How it works (macOS 27.3)
1. The test collection holds the driver in a slot: linked with `ANATHEMA_KEXTLD_SLOT=__TEXT=0x40000,__DATA=0x8000` (fixed segment sizes, `kmod_info`
   first in `__DATA`), with `OSBundleAllowUserLoad` and `OSMutableSegmentCopy` true in Info.plist. Without a key the kernel refuses the unload
   ("unsupported by cache").
2. For a new build the whole collection is linked again with only that kext changed. `Swap` refuses if anything outside the slot differs.
3. `kmutil unload`, all CPUs stopped, slot compared with the old build, new build written to the slot and to the copy of `__DATA` that the kernel
   puts back at every unload, read back, CPUs on, `kmutil load`, UUID compared.

`SwapTest/` is a kext that only logs which build it is. Try a new setup with it first.

## Enough for
Trying a change in a driver's running code: data path, link handling, logging, a fix for something seen after start.

## Not enough for (full boot)
- probe order and matching at boot, drivers needed early (platform, storage, framebuffer), the driver's first start on a card the firmware left;
- interrupts and power at start, sleep and wake;
- a changed Info.plist: the kernel read it at boot and keeps it (the tool names the keys that differ);
- the final proof before a pull request, and any speed figure.

## Before a driver is swappable
It has to pass "load, use, unload, load, use" with nothing written. Do that control again whenever a swap misbehaves, in a FRESH copy.

## Known
- "in use" right after a stop can be a late release; `unload` asks again for 30 s.
- AnathemaRGE often isn't started by the first load after an unload, with or without a swap; unload and load once more. Cause unknown.
- In one VM the RTL8125's MSI-X vector 0 was empty after a swap and stayed so (interrupts never arrive, "no MSI arrives" in the log). Cause unknown:
  check it before you blame the driver.
- A `start()` that never returns: the unload is refused and nothing gets the driver out again. Throw the copy away and start a new one.
- `leftovers` lists pointers into an unloaded kext. It shows about 90 for a clean AnathemaRGE too, so a count alone proves nothing.
