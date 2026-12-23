# AnathemaHSW: the 3D engine of Intel's Haswell graphics (HD 4600)

Status: runs on a simulated chip only. **Not yet run on a real chip.** Off unless booted with `anhsw=1`. No user client yet.

- `hgt.h`, `hgt.cpp`, `hgt_regs.h`: portable core (bring-up, page tables, ring, change of client, hang detection, reset)
- `AnathemaHSW.cpp`: IOKit side and a self test (`anhswtest=SECONDS`)
- `tests/run.sh`: host tests on the simulated chip (`tests/sim.h`)
- `tests/hgt_vfio.cpp`: the same core from a Linux program on a real chip through vfio; `tests/reglog.py` takes its register log on another PC

## Separate address spaces
Every client has its own page directory, scratch page and register image. One client's work is on the ring at a time. A change:
1. flush, save the old client's registers while its own directory is loaded, wait until the engine is idle;
2. stop the engine, disable the ring, invalidate the TLB, load the new directory, start with an empty ring;
3. restore the new client's registers, let the chip store which directory it uses, and compare: nothing of the client runs before that is right.

## Known gaps
- What a client left in the execution units' registers and shared local memory isn't cleared at a change (i915: `gen7_renderclear.c`).
- No interrupt (the worker looks every millisecond), no system sleep, no clock control.

## Seam with AnathemaFB (same PCI device)
AnathemaFB has the GGTT entries below the length of BAR 2 and the display registers; AnathemaHSW the entries above it, except the first 128, and
the render engine's registers. It never touches 0x44000-0x4403f outside the function it will register with AnathemaFB's
`AnathemaIntelGTInterrupt`, and resets the render engine only, never the whole chip.
