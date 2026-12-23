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

In a held warm copy whose state has the test collection:

    fleet/warm.sh swapkext --out DIR --bid net.summyt.anathema.rge --old OLD/xkc.bin --new NEW/xkc.bin

Then check that the driver runs (`ioclasscount CLASS`): the command only shows that the new build is loaded.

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
- AnathemaRGE isn't started by every other load, exactly alternating, with or without a swap. Unload and load once more. Cause unknown: the PCI device's
  busy count is 0 before the load and 15 s of rest change nothing. Asking for a probe from user space (IOServiceRequestProbe) is refused, even to root (0xe00002c1).
- In one VM the RTL8125's MSI-X vector 0 was empty after the first swaps and stayed so ("no MSI arrives" in the log). It did not come back in two other
  copies (14 swaps with traffic, one of them in the same order). Cause unknown; if it shows, take a fresh copy and say so with the result.
- A swap refused after the unload ("the slot does not hold ...") leaves the kext unloaded: `kmutil load -b ID` by hand.
- A `start()` that never returns: the unload is refused and nothing gets the driver out again. Throw the copy away and start a new one.
- `leftovers` lists pointers into an unloaded kext. It shows about 90 for a clean AnathemaRGE too, so a count alone proves nothing.
