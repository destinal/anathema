# AnathemaHSW: the 3D engine of Intel's Haswell graphics (HD 4600)

Status (2026-12-23): runs on a real HD 4600 (8086:0412), from a Linux program through vfio and in macOS 27.3 in a VM with the chip passed through. Not yet tried
natively. Off unless booted with `anhsw=1`.
- One hour of clients in turn from Linux: 726,529 changes of client, no wrong word, no hang, no IOMMU fault.
- macOS: eight programs at once at the same addresses, each adding numbers with the execution units and drawing filled rectangles with the 3D pipeline, all right.

**The user client is for our own test programs only**: root, and `anhsw=1 anhswclient=1`. Batches are copied and checked since 2026-12-23
(below), on the chip from Linux and in macOS; opening it to other programs is a decision still to be made.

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
- The engine's clock stays at its fastest non-turbo step while the driver runs, also when idle.
- Interrupts come only through AnathemaFB when it sets modes (`anfb=33`), written but not yet run on the chip; else the worker looks every
  millisecond. No system sleep, no clock control.
- 63 connections in all, and no limit for one user yet: one program can take them all.

## Seam with AnathemaFB (same PCI device)
AnathemaFB has the GGTT entries below the length of BAR 2 and the display registers; AnathemaHSW the entries above it, except the first 128, and
the render engine's registers. It never touches 0x44000-0x4403f outside the function it will register with AnathemaFB's
`AnathemaIntelGTInterrupt`, and resets the render engine only, never the whole chip.

## Batches
The kernel copies each batch into memory that only it and the engine reach, checks every command of the copy against a list with exact lengths, and
runs the copy, still without privilege. Anything not on the list, a register outside the list or an address outside the client's 2 GB refuses the whole job
(`AGPU_EINVAL`, the reason in the log). The chip ignores register loads in such a batch, so the copy is cut there and the ring does the load in between.
Copying and checking runs at about 1.3 GB/s for short commands (host).

## Jobs that don't end
Looked at in `hgtPump`. Stopped are jobs without progress for 0.5 s, or running for 3 s in all, counted from when somebody else began to wait; 2 s and 10 s
when nobody does; 0.2 s when the program is gone. Progress: the ring's position and the chip's counts of vertices, pixels, primitives and threads started.
The engine is reset, that client's connection is dead, nobody else had work on the ring. The engine is shared by time used, and no more than about 4 ms of work or two jobs lie on the ring.
macOS, 2026-12-23: 50 programs killed and 50 that left while their shader turned for ever: no memory, no GGTT entry and no connection left over.

## Who gets no more connections
A stopped job gives 8 points, one whose program left or was killed while others waited 1; a point wears off in 15 s. They count for the program, which is its
real user and the hash of its signed code (unsigned: its file), so starting again under another process number changes nothing. More than 16: no new connection
for ten minutes, and this process's other connections end. Other processes with the same code keep theirs until they hang too.
A program that changes its code each time is caught by its user's points: more than 63 (eight hangs, of three programs at least), and that user gets no new connection
for two minutes. What is open goes on, other users never notice, and a program that is out no longer counts for its user. So another user's program can't be
locked out, and one program alone can't lock out its user's others; a user's own programs that work together against that user can, for two minutes at a time.

## What a change of client costs (HD 4600, `hgt_vfio cost`)
About 95 us, 56 of them clearing. The 4.5 ms before were mostly the clock: the engine ignores a clock request while RP_CONTROL is off and ran at 200 MHz.
