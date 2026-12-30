# Native wait timeout on 27.3 (#430)

A diagnostic for [the panic in #430](https://github.com/summythq/anathema/issues/430):
`wait_while_equals32 timeout` in `task_restartable_ranges_synchronize`, seen twice on one
Ryzen 5 5500. The photos name the CPU that waited, not the one that didn't answer.
This tool instruments a private copy of the kernel. If the panic comes back, that copy records
the state of all CPUs before XNU stops them. It has never been booted.

## Using it

From this directory, on the host:

```sh
python -m pip install keystone-engine==0.9.2
python panic_cpus.py patch xkernel xkernel.diag
```

It accepts the kernel of macOS 27.3 (26C62, from KDK 26C60) in the two forms people have: as
anathema-core writes it (19 bytes of `_csops` changed) and unchanged from the KDK. It checks the
whole SHA-256, the three calls it redirects and the empty space it fills, and writes a new file.
Any other kernel is refused, the older 26C5056a too. Keep both images private: they are Apple's
code. Nothing here installs anything on boot media.

For a test boot

1. Keep the original `xkernel`. Put the copy in its place in `\anathema`.
2. Add `-anxcpus` as a word of its own to `xargs.txt` (within the first 1023 bytes). Without
   it the three hooks record nothing. Don't change the timeout.
3. Create an empty `\anathema\xreport`. After a panic the PC then restarts by itself and
   [writes its caches back first](../../../docs/boot-report.md). Without it, press reset: no power-off.
4. Afterwards put the original `xkernel` back. An update of the whole system compares its
   checksum and stops at the changed one.

After a panic, let the PC start **the same loader** again, with no power-off and no other system in
between. Then save `kernel-prev.log` (or `report.txt`, or `panic.txt` if your loader writes one) from `\anathema` before another start
replaces it, and run

```sh
python panic_cpus.py read kernel-prev.log
```

Keep the log and the output private, they can contain identifiers and kernel addresses. Reading needs
only Python 3. A bad header line is fatal. A damaged CPU line is left out and reported with a
nonzero exit. A line that is completely lost looks like one that was never written.

The loader needs its log area for this: with a kext collection that reaches 96 MiB it leaves
the area off (it says so in `boot.log`), and nothing is recorded. Firmware that clears RAM on a
restart also loses everything.

## What the lines mean

Addresses are relative to `0xffffff8000000000`, from the disassembly of xnu-13432.61.2~6 RELEASE_X86_64.

* **W**, the wait. `_act_set_ast_reset_pcs` sets the word at thread + 0x76 to 1 (0x2d912d) and calls
  `_cause_ast_check`. `_task_restartable_ranges_synchronize` then waits on thread + 0x74
  (0x2a6407). At the panic call (0x28fda0) RSI still holds that address and ECX the value.
  Three return addresses on the stack make sure it is this wait. Recorded are the thread, its id
  (+0x728) and last CPU (+0x4c0, then +0x48), and the word again: it can change late.
* **C**, one line for each of the first 16 CPUs, taken before XNU interrupts them. A CPU whose
  active thread is the one waited for is marked MATCH. If it is also the last CPU and the word is
  still 0x10000, that is the strongest evidence. An interrupt raises both the preemption and the
  interrupt depth (0x203a7b). A preemption depth alone doesn't say whether interrupts were on.
* Signals (+0x48): bit 3 is set before the interrupt is sent. The handler copies all bits to +0x4c,
  clears bit 3 (0x40afa6) and calls `_ast_check`, which takes the thread's lock and then clears
  the word (0x2afbc9). A pending bit can't prove that an interrupt was lost.
* **R**, what a CPU was doing when XNU's debugger reached it a moment later, by signal
  (0x40aea9) or NMI (0x40aa48): RIP, flags (IF is bit 9), RSP, RBP and up to two return
  addresses from the same page. Zero means no usable frame.
* A CPU that waits with interrupts off asks for its signals itself: `_kprintf` does, while another CPU
  prints. Then there is no interrupted state. The line says "polled its signals" and
  gives the caller. This matters here: called that way, `_cpu_signal_handler` leaves bit 3 alone
  (0x40af80), so such a CPU can't answer the wait. On a real PC the loader in the 0.2.0 tree keeps
  kprintf off COM1 unless `anxserial=1` is set. 0.1.5 and `main` don't: they start with
  `serial=3 debug=0x14e`, and bit 3 of `debug` sends kprintf to the port.
* No R line means the CPU answered neither, or its line was lost. That alone doesn't point to the firmware.

## Limits

The code sits in padding at 0xc4d240, between the loader's kprintf stub and 0xc4d700. The lines
use the last page of the loader's panic buffer (0x608b000), which XNU doesn't write with its normal
size of 0x3000. Both that size and the loader's mark are checked first. The capture takes no
lock, allocates nothing, waits for nothing and sends no interrupts. It flushes its lines from the cache.

```sh
python -m pip install unicorn==2.1.4 keystone-engine==0.9.2
python -m unittest -v
```

Set `ANATHEMA_KERNEL` to a private `xkernel` for the optional test. It runs the kernel's real wait,
signal, NMI and kprintf instructions up to the hooks, with a made-up clock. No test here covers real
interrupts, a firmware restart or a boot.
