# kextswap: a changed kext in a running test VM

Test VMs only. The host writes the new build into the memory of the stopped VM. No kernel, kext, loader or image has code for it, so nothing here can
reach a user's machine; `anathema-kc` refuses a kext that is linked for a slot, or that can be unloaded, in every collection but a test one.

    fleet/hot.sh OUT tools/m27/kext/AnathemaRGE --do 'kextswap/nic.sh AnathemaRGE'

builds the kext from its source folder, puts it into a copy of a saved headless macOS, proves that this build runs (UUID read back from the kernel's
memory) and runs the command. `hot.sh again OUT FOLDER` puts the next build into a VM that is held (`--hold MIN`). By hand: `hot.py plan|into`.

## How it works (macOS 27.3)
1. A slot: `anathema-kextld --slot` (`ANATHEMA_KEXTLD_SLOT=__TEXT=0x40000,__DATA=0x20000`) links a kext with fixed segment sizes and `kmod_info` first in
   `__DATA`. The collection gets the kext with `OSBundleAllowUserLoad` and `OSMutableSegmentCopy`; without them the kernel never unloads it.
2. The base collection holds a place holder (`Stub/`) in the slot: the driver's bundle id and Info.plist, no classes. At boot macOS loads it where the driver
   would go, finds no class and starts nothing. It is unloaded once, then the VM is saved.
3. For a new build the collection is linked once more with only that kext changed (`Swap` refuses if anything outside the slot differs). All CPUs stand still:
   the slot is compared with the place holder, the new build goes into the slot and into the kernel's copy of `__DATA`, is read back, and `kmutil load`
   starts the driver on a card no driver has touched since the firmware.
So the driver needs no working `stop()` for the first build; only `again` unloads the build before.

## Which way a change goes (`hot.py plan` decides and says why)
| change | way |
|---|---|
| code of a driver | into the running system: `use ...` |
| Info.plist, libraries, or the driver outgrew its slot | a base of its own, booted once and saved; from then on as above |
| AMFI, Sandbox, ACPIPlatform, USBMap, EM, GbE; a built `.kext` | `boot ...`: collection linked, headless boot (about 25 to 60 s), saved |
| kernel patches, loader, boot arguments | `swap.sh ... loader:FILE args:+x=1`: a headless boot, saved |

## standing.txt
One saved VM with a card for each driver listed there: no boot at all as long as the drivers' Info.plist are the ones of this tree. Other hardware:
`EXTRA='-device ...'` (and `QEMU=FILE`) in front; that is a base of its own.

## What a swap never proves (full boot)
- the start at boot: matching and probe order, a driver that is needed early, other drivers starting at the same time, too little memory low down;
- sleep and wake, shutdown; hardware the model does not have;
- a changed Info.plist when the tool says "NOT taken over";
- speed. A release and a pull request need a full boot of the image as users get it.

## Known
- "MSI-X vector ... was empty": seen with the RTL8125 only. AppleEthernetRL matches every RTL8125, and while only our place holder is there it takes the card, has six
  vectors given out, refuses the chip and leaves the table empty; the next driver gets no interrupt ("watchdog timeout"). configureInterrupts() does not cure it. Hot bases leave
  that kext out (`HOT_LEAVE_OUT`), then the first start is fine; if it shows elsewhere the tool loads the driver once more, which cures it. At a real boot AnathemaRGE wins the match.
- A card directly on QEMU's `pcie.0` starts only at every other load once a driver has let go of it: IOPCIFamily wants to reset it and there is no port to do it
  through. Put it behind a `pcie-root-port`, as on a PC.
- "in use" right after a stop can be a late release; the unload is asked again for 30 s. A `start()` that never returns cannot be unloaded: take a new copy.
- macOS does not see a card that is plugged in while it runs: every device has to be in the VM from the start. The way out is `hot.sh --plug` (a changed AnathemaACPIPlatform,
  boot argument anhotplug): the card comes after the swap. A model without a saved state comes back from a saved VM reset and dead: `--plug`, or QEMU branch khot-save.
- `leftovers` lists pointers into an unloaded kext, about 90 for a clean AnathemaRGE too: a count alone proves nothing.
- `SwapTest/` is a kext that only logs which build it is.
