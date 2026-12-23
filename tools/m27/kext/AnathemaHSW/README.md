# AnathemaHSW: the 3D engine of Intel's Haswell graphics (HD 4600)

Status (2026-12-23): runs on a real HD 4600 (8086:0412), from a Linux program through vfio and in macOS 27.3 in a VM with the chip passed through. Not yet tried
natively. Off unless booted with `anhsw=1`.
- One hour of clients in turn from Linux: 726,529 changes of client, no wrong word, no hang, no IOMMU fault.
- macOS: eight programs at once at the same addresses, each adding numbers with the execution units and drawing filled rectangles with the 3D pipeline, all right.

**The user client is for our own test programs only**: root, and `anhsw=1 anhswclient=1`. Batches are copied and checked since 2026-12-23
(below), which has run on the chip from Linux only; opening it to other programs is a decision still to be made.

- `hgt.h`, `hgt.cpp`, `hgt_regs.h`: portable core (bring-up, page tables, ring, change of client, hang detection, reset)
- `hgt_eu.cpp`, `shaders/clear*.asm`: the job that clears what a client leaves in the execution units, shared local memory and URB
- `hgt_parse.cpp`: copies and checks batches; `tests/parse_test.cpp` tests it and fuzzes it
- `AnathemaHSW.cpp`: IOKit side and a self test (`anhswtest=SECONDS`)
- `gpu.cpp`, `accel_hsw.cpp`: the AnathemaGPU user client: NVClean's `gpuclient.cpp` and its helpers on hgt
- `tools/hsw-client.cpp`: test program for it in macOS
- `tests/run.sh`: host tests on the simulated chip (`tests/sim.h`)
- `tests/hgt_vfio.cpp`: the same core from a Linux program on a real chip through vfio; `tests/reglog.py` takes its register log on another PC

## Separate address spaces
Every client has its own page directory, scratch page and register image. One client's work is on the ring at a time. A change:
1. flush, save the old client's registers while its own directory is loaded, wait until the engine is idle;
2. stop the engine, disable the ring, invalidate the TLB, load the new directory, start with an empty ring;
3. restore the new client's registers, let the chip store which directory it uses, and compare: nothing of the client runs before that is right.

## Known gaps
- The reading of the client's pages (`HgtOps.read`) and the parser haven't run in macOS yet.
- The engine's clock stays at its fastest non-turbo step while the driver runs, also when idle.
- No interrupt (the worker looks every millisecond), no system sleep, no clock control.

## Seam with AnathemaFB (same PCI device)
AnathemaFB has the GGTT entries below the length of BAR 2 and the display registers; AnathemaHSW the entries above it, except the first 128, and
the render engine's registers. It never touches 0x44000-0x4403f outside the function it will register with AnathemaFB's
`AnathemaIntelGTInterrupt`, and resets the render engine only, never the whole chip.

## Batches
The kernel copies each batch into memory that only it and the engine reach, checks every command of the copy against a list with exact lengths, and
runs the copy, still without privilege. Anything not on the list, a register outside the list or an address outside the client's 2 GB refuses the whole job
(`AGPU_EINVAL`, the reason in the log). The chip ignores register loads in such a batch, so the copy is cut there and the ring does the load in between.
Copying and checking runs at about 1.3 GB/s for short commands (host).

## What a change of client costs (HD 4600, `hgt_vfio cost`)
About 95 us, 56 of them clearing. The 4.5 ms before were mostly the clock: the engine ignores a clock request while RP_CONTROL is off and ran at 200 MHz.
