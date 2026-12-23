# AnathemaHSW: the 3D engine of Intel's Haswell graphics (HD 4600)

Status (2026-12-23): runs on a real HD 4600 (8086:0412), from a Linux program through vfio and in macOS 27.3 in a VM with the chip passed through. Not yet tried
natively. Off unless booted with `anhsw=1`.
- One hour of clients in turn from Linux: 726,529 changes of client, no wrong word, no hang, no IOMMU fault.
- macOS: eight programs at once at the same addresses, each adding numbers with the execution units and drawing filled rectangles with the 3D pipeline, all right.

**The user client is for our own test programs only**: root, and `anhsw=1 anhswclient=1`. `anhswclient=2` RELAXES that check, for our test VM only: WindowServer's
user (88) may open it too, no other user: as user 88 altogether, or as macOS starts WindowServer, with effective user 88, real 0 and saved 0 (`hsw_user.h`). In both
cases it counts as user 88 for its share of the engine and of memory, never as root. It is set by hand in that VM's boot arguments, never by the installer or the loader, and the log says so at start. Batches are copied and checked since 2026-12-23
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
3. clear the execution units, local memory and URB in the kernel's own space: 140 threads that hold a hardware thread each until all are there. One that isn't
   reached has something on it that outlived its job: the engine is reset and the client before is out. The job's commands lie in the GGTT, its data at another
   place each time;
4. restore the new client's registers, let the chip store which directory it uses, and compare: nothing of the client runs before that is right.

## Known gaps
- Once in 14 million changes of client the chip named the new directory with bit 0 set (2026-12-23, cause unknown). Nothing runs then: the engine is reset and the client tries once more.
- The engine's clock stays at its fastest non-turbo step while the driver runs, also when idle.
- Interrupts come only through AnathemaFB when it sets modes (`anfb=33`); else the worker looks every millisecond.
- A running shader can't be interrupted: whoever waits, waits until it ends or until the limit (3 s).

## Seam with AnathemaFB (same PCI device)
AnathemaFB has the GGTT entries below the length of BAR 2 and the display registers; AnathemaHSW the entries above it, except the first 128, and
the render engine's registers. It never touches 0x44000-0x4403f outside the function it will register with AnathemaFB's
`AnathemaIntelGTInterrupt`, and resets the render engine only, never the whole chip.

## Batches
The kernel copies each batch into memory that only it and the engine reach, checks every command of the copy against a list with exact lengths, and
runs the copy, still without privilege. Anything not on the list, a register outside the list or an address outside the client's 2 GB refuses the whole job
(`AGPU_EINVAL`, the reason in the log). The chip ignores register loads in such a batch, so the copy is cut there and the ring does the load in between.
Copying and checking runs at about 1.3 GB/s for short commands (host), without the driver's lock, and the time counts as the program's.

## Jobs that don't end
Looked at in `hgtPump`. Stopped are jobs that run for 3 s in all, counted from when somebody else began to wait; 10 s when nobody does; 0.2 s when the program is gone. If a job of the
same program was stopped in the last two minutes, already after 0.5 s (2 s alone) without progress: the ring's position and the chip's counts of vertices, pixels, primitives and threads
started. For others that says nothing, since a thread that works long shows none. (`t1_15_atomics`, a correct test, was stopped for it: it took 1.9 s because the driver kept atomics out of the level 3 cache. They are on
since 2026-12-23, only after the cache has taken a split with a part for data, and it takes no longer than a trivial test.)
The engine is reset, that client's connection is dead, nobody else had work on the ring. The engine is shared by time used, and no more than about 4 ms of work or two jobs lie on the ring.
macOS, 2026-12-23: 50 programs killed and 50 that left while their shader turned for ever: no memory, no GGTT entry and no connection left over.

## Who gets no more connections
First the program: a stopped job gives it 8 points, one whose program left or was killed while others waited 1; a point wears off in 15 s. A program is its real user and the hash of its
signed code (unsigned: its file), so starting again under another process number changes nothing. More than 16: no new connection for ten minutes, and this process's other connections end.
Other processes with the same code keep theirs until they hang too.
Its user only for a new program each time: only the FIRST stop of each program counts for the user. More than 127 (sixteen such programs in a short time): for two minutes only programs that
have worked before (a job done, not stopped since; the last 64) get new connections. What is open goes on; other users, WindowServer among them, never notice.
Who is refused gets kIOReturnNotPermitted (0xe00002e2), which means nothing else here.
The rule before counted every stop for the user. In a mixed run of two hours two bad programs, 38 stops in the first hour, locked out everything else of that user again and again.

## What one program may take
A process gets 8 connections, 64 jobs and 9 MB of batch copies at a time, the processes of one user together three quarters of what there is (127 connections, 256
jobs, 48 MB). A submission beyond that waits; if others hold what it lacks, it counts as waiting for the engine. The last quarter of a user's share is for processes that
have nothing yet. That makes it harder, not impossible, for a user's programs to shut out that user's others: 33 processes can hold all of a user's 96 connections (9 of
them take 72, the rest one each); jobs and copies likewise. Other users, WindowServer among them, keep their share. A program that ends doesn't wait for room, however it ends.

Memory for buffers, channels and connections of the user client: a quarter of the PC's memory for a program, half for all, and of each total three quarters for one user's programs together, so that WindowServer, another
user, always finds some.

The engine's time is shared between users first (WindowServer is one of its own), then between a user's processes, so more processes don't get more. Who has used the
least goes next; nobody saves up time while idle, and what a user had more than others wears off. A program waits for a job that runs, however long that is (limits above).

After a job of more than 50 ms the engine is kept for programs with short jobs as long as that one took, 6 s at most: programs with long jobs, however many, get half of the
time then. It is kept only while the short jobs use it: once it has stood idle for 20 ms and 8 times what they used, the others get it. A tiny job counts as up to 1 ms, as
the engine is looked at no oftener. Held back is who had more than 100 ms of long jobs lately (a tenth of the time wears off), counted from its own last job: for four times
as long as one of its long jobs takes if another user waits who had less, else for half a second at most. A new program is held back for half a second at most, if another
new one of the same user has just had a long job. WindowServer never is.

## System sleep
Before it, what runs is finished or stopped, the clients' registers are saved, the engine is reset and let go. After it, all GGTT entries, clock and registers are
set anew and the waiting jobs run; programs notice nothing but the time. Seen in a VM (the chip loses everything there too): 4 sleeps, 3 under three working clients.

## Threads that outlive their job
The manual says that the thread spawner keeps no books of child threads, so this was tried on the chip (`hgt_vfio child`, 2026-12-23), also with another program's job right behind. Requests that ran, and that hung the engine:

| from | one child | a relay: each child asks for the next and ends at once |
|---|---|---|
| media pipeline (refused by the parser) | 29, 0 | 32, 0 (also 1,000 links) |
| compute | 37, 35 | 0, 76 |
| pixel | 34, 37 | 0, 76 |
| vertex | 34, 37 | 0, 76 |

Whether a single child runs depends on what was before: right after other work it nearly always hangs, after 100 ms of idling 47 of 48 ran. A relay from the last three hangs at its first or second link, even with
two links, so it has not been seen what the ring's flush would do between two of them. In no run was a job seen to end before its last child, but for two of them (one compute, one
pixel; log c8d) that isn't proven: the child's counting never reached memory, its last write did, and the test didn't note whether that was there when the job ended. The job took 30.9 and 30.2 ms, as long as such a child
runs. In a third run of this kind (pixel, log c8e) it was there. A hung job is stopped and
counted like any other; the other program's job behind it was right every time, and the clearing never missed a thread. The clearing is the second net.

## What a change of client costs (HD 4600, `hgt_vfio cost`)
About 95 us, 56 of them clearing. The 4.5 ms before were mostly the clock: the engine ignores a clock request while RP_CONTROL is off and ran at 200 MHz.
