# AnathemaHSW: the 3D engine of Intel's Haswell graphics (HD 4600)

Status (2026-12-23): runs on a real HD 4600 (8086:0412), from a Linux program through vfio and in macOS 27.3 in a VM with the chip passed through. Not yet tried
natively. Off unless booted with `anhsw=1`.
- One hour of clients in turn from Linux: 726,529 changes of client, no wrong word, no hang, no IOMMU fault.
- macOS: eight programs at once at the same addresses, each adding numbers with the execution units and drawing filled rectangles with the 3D pipeline, all right.

**The user client is for our own test programs only**: root, and `anhsw=1 anhswclient=1`. The chip lets any batch read registers, and nothing checks batches yet.
No other program may get it before there is a parser that copies and checks every batch.

- `hgt.h`, `hgt.cpp`, `hgt_regs.h`: portable core (bring-up, page tables, ring, change of client, hang detection, reset)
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
- Batches aren't checked: a client can read registers (it can't write them, nor the GGTT: `hgt_vfio priv`).
- Clearing the execution units at a change of client takes 3.4 to 4.5 ms: too slow for a desktop.
- `MI_LOAD_REGISTER_*` in a client's batch does nothing, so indirect draws need help from the kernel.
- No interrupt (the worker looks every millisecond), no system sleep, no clock control.

## Seam with AnathemaFB (same PCI device)
AnathemaFB has the GGTT entries below the length of BAR 2 and the display registers; AnathemaHSW the entries above it, except the first 128, and
the render engine's registers. It never touches 0x44000-0x4403f outside the function it will register with AnathemaFB's
`AnathemaIntelGTInterrupt`, and resets the render engine only, never the whole chip.
