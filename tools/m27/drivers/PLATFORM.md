# Platform support: laptops and AMD (macOS 27.3 x86_64, 26C5056a)

Audit of 2026-12-10. Ranked by how many machines each item unblocks. Our own code or 27.3 KDK kexts only: no
third-party kexts, no new Tahoe binaries.

## State before this work

- AMD desktops: `AMD_PATCHES` got a Ryzen to launchd / Language Chooser, but told the kernel every package had
  1 core and 1 thread, and the stick's `xargs.txt` still says `cpus=1`.
- Laptops: none tried. No driver for the built-in keyboard or touchpad, no battery, nothing for the lid or
  backlight. The Apple-SMC personalities that hang on a PC embedded controller were already removed.

## Ranked work

| # | Item | Machines | Status |
|---|---|---|---|
| 1 | AMD core, thread and cache counts | every Ryzen desktop and laptop | built, patches checked against the kernel file |
| 2 | PS/2 keyboard and touchpad (`AnathemaPS2`) | nearly every laptop's keyboard, many touchpads, old desktops | works in QEMU |
| 3 | Embedded controller, battery, AC, lid (`AnathemaPlatform`) | every laptop | battery, AC, lid work in QEMU; embedded controller only built |
| 4 | I2C HID touchpad and keyboard (`AnathemaI2CHID`) | most laptop touchpads since about 2017 | works in QEMU, mouse mode |
| 5 | Backlight | every laptop | partial: `_BCM`, keys and display sleep work in QEMU; the slider does not reach the panel |
| 6 | Sleep and wake (S3) | every laptop with S3 | works in QEMU; not with an Intel display yet, which would stay dark |

"Built" means it compiles and links into the kernel collection. What has booted is under "Testing".

## AMD

### What the loader patches (`crates/anathema-xboot/src/patches.rs`)

`AMD_PATCHES` covers: the vendor check, a CPUID spoof to Haswell, the cache line size and cache leaf
(`0x8000001d`), Intel-only MSRs in `tsc_init`, `cpu_syscall_init`, `commpage_populate`, `i386_init`,
`i386_vm_init` and `cpuid_set_generic_info`, the PAT, the LAPIC version panic, and `xcpm_bootstrap`/`xcpm_init`.
Separately: the TSC ratio is measured against the firmware timer, the APIC timer speed is passed as
`FSBFrequency` (the fix for Krackan's slow timers), PCIe 10-bit tags are turned off, and B550-style firmware gets
`Processor` objects through an added SSDT.

### What was missing, now done

`amd_topology_patches` writes the counts from CPUID `80000008`, `8000001E` and `8000001D` into the kernel:
cores and threads (in place of MSR 0x35), cores per package (leaf `8000001d` has no such field), logical
processors per package and the threads sharing the last level cache. `x86_validate_topology` returns at once,
as in AMD_Vanilla: APIC ids have gaps on parts with several core complexes and the check takes that for extra
processors. `\anathema\xamdflat` brings back the old 1-core 1-thread report.

Zen 2, 3 and 4 use the same leaves, so one path serves all three. A sharing count that does not divide the
thread count (possible on mobile parts that mix Zen 4/4c or 5/5c) falls back to one cache for the package.

### Findings from rift's team

The `os_delay_us` hang on the B550 went away with the loader that passes the APIC timer as `FSBFrequency`, and
rift's later post says that on Zen 3 that change is likely a no-op, so the cause is not settled. Both loaders are
past it. Nothing else is needed from `m27-rift-native-boot`: its newest commits are the translator and native-boot
work, not x86 AMD fixes.

### Power management

27.3 has no `AppleIntelCPUPowerManagement`, and XCPM is patched out on AMD. Measured on one laptop (Ryzen AI 7 350,
package and core energy, APERF and MPERF, 26C62, on mains, screen on the firmware's framebuffer):

- Idle needs no driver there. With the kernel's plain `hlt` the cores together take 0.05 W and the package
  5.5 W. Entering the firmware's C3 (`_CST`, a read of I/O port 0x415) on every idle saves 1 W more but wakes 0.45 ms
  late. Choosing it by the next timer or by the last idle times, one simple rule each, saved nothing.
- Clock: at full load the processor boosts on its own. After a pause it stays at its base clock for 0.4 to 0.7 s.

`AnathemaCPPC` turns on the hardware P-states (CPPC, CPUID `8000_0008` EBX bit 27) with the firmware's own limits and
energy preference 0x80. Boot-arg `anxcppc=0` leaves them off. The same build, one boot each, three repeats:

| | `anxcppc=0` | CPPC on |
|---|---|---|
| Fixed work after a 50 ms pause, Zen 5 / Zen 5c core | 2.48 / 3.54 ms | 1.77 / 2.72 ms |
| Until the clock is up under steady load | 416 / 662 ms | 235 / 363 ms |
| Four threads, 30 short jobs per second each | 5.96 W | 6.70 W |
| Idle | 5.50 W | 5.58 W |
| One thread, all 16 threads | 21.0 W, 27.3 W | 21.3 W, 27.2 W, same speed |

So it makes the machine quicker, not cooler. Not tried: on battery, other processors, and S3 (it writes the registers
again on wake).

Intel: XCPM is off there too, so nobody asks the processor for a speed and it keeps the one the firmware left. A
MacBookAir7,2 (i7-5650U, turbo to 3.2 GHz) stayed at step 21, 2.1 GHz, in 27.3. `AnathemaIntelSpeed` asks instead. By itself it does so
only up to Broadwell (about 5th generation) and without HWP; newer processors, and every one with HWP, are left alone with a line in the log
unless the boot argument `anspeed=1` is set, because no real one has run it yet:

- Processors with hardware P-states (HWP, CPUID 6 EAX bit 7): turned on, with the range each processor names itself
  (register 0x771, so performance and efficiency cores each get their own). The firmware's energy preference stays, and so
  does its range if that already reaches the top.
- Older ones with speed steps: a timer raises the step under load and lowers it at rest, by the "adaptive" rule of
  FreeBSD's powerd. The highest step is the turbo ratio the chip names (0x1AD), the lowest is the one the firmware asked for.

It writes no voltage, power limit or temperature limit. An unknown model, odd values, a virtual machine or a refused register: it
does nothing and logs one line. After sleep it sets the registers again. `anspeed=0` or `anx_off=intelspeed` leaves it out on every processor.

Tested on one real processor, that i7-5650U (Broadwell, speed steps; 2026-12-31), driver out and in within one start: one busy core
and all four 2.1 -> 3.1 GHz, a packing job 17 -> 12 s, four at once 10 -> 8 s, step 21 at rest both ways. Newer processors (HWP) have
only been simulated in QEMU. All four busy drew 19 W and reached 97 C after about 10 s, where the test ended the load, so a long load
is not measured. The processor's own protection stays in force: it lowers its clock at its limit (105 C on this one, register 0x1A2)
and at its power limits without any driver. The fan is the firmware's or, in a Mac, the SMC's.

### Open

- Remove `cpus=1` from the stick's `xargs.txt` only after one real Ryzen boot with the new counts.
- The SSDT builder stops at 32 threads (Threadripper and 7950X3D-class parts with more are cut off).
- Not checked: the kernel's non-monotonic-time panic (AMD_Vanilla patches it out) on boards whose TSCs disagree,
  and Zen 4 behaviour of apps that need AMD_Vanilla's mmap patches.

## Misaligned SSE accesses of programs

Legacy SSE instructions with a 128-bit memory operand (`movaps`, `addpd (mem)`, ...) fault on a real processor when the
address is not a multiple of 16. Rosetta doesn't check that, and in macOS 27 Apple's x86_64 frameworks run under Rosetta
only, so some do it: VectorKit died with it in every map. The loader hooks `user_trap` for general-protection faults
(`crates/anathema-xboot/src/ssealign.rs`), and `AnathemaACPIPlatform/ssealign` carries the access out with the program's own
rights. Everything else faults as before.

- Boot-arg `anssealign`, or `sudo sysctl kern.anssealign=`: 1 (default) carries out all, 2 all but those on the thread's stack,
  0 none. `kern.anssealign_count` and `kern.anssealign_stack` count.
- The kernel log names each program that does it (`AnathemaSSE: ...`). An operand on the stack mostly means a translator bug
  that left the stack 8 bytes off: those are logged apart ("stack off by 8, likely a translator bug", with image and offset).
  Test runs should use 2, so that such bugs still crash.
- Not covered: VEX forms (`vmovaps`), `fxsave`, `cmpxchg16b`, MMX destinations, `fs:`/`gs:` operands.
  Nor instructions that cpuid does not list although the processor has them (a hypervisor can hide GFNI, for example): a stub must never fault in the kernel.
- What a program can do with it: nothing it could not do by itself. The instruction is read once into the kernel's own copy and only that copy is
  decoded, so another thread that rewrites it changes nothing half-way. Memory is reached with `copyin`/`copyout` only: kernel, unmapped and read-only
  addresses are refused and the program gets the fault it got before. The arithmetic is a fixed stub per instruction, chosen by CPUID, with
  floating-point exceptions masked. An access costs its own thread 0.6 to 1.9 microseconds (in a VM) with interrupts on; other programs keep their speed.
- A hardware watchpoint on such an operand is not reported (as with an address given to `read()`). A store over two pages whose second one is
  read-only can leave its first half written before the fault.
- Tests: `ssealign/tests/run.sh` (x86_64 Linux) compares every instruction with the processor, runs the kernel side against hostile programs in a made-up
  address space, takes each guard out once and expects a test to fail (`mutate.py`), and fuzzes the decoder. `cpu_test.c` and `in_macos.c` do the
  same against the running kernel.
  `tests/encodings.h` lists every legacy encoding with 16 bytes or more in memory from Intel's and AMD's manuals: ours, left alone, good for any address. The decoder is
  held against it on every processor; an encoding that a newer processor adds is printed as `NEW:` and fails nothing.

## Laptops

### ACPI events

With boot-arg `anacpi_events=1`, `AnathemaACPIPlatform` takes the SCI (`events.cpp`), runs the firmware's `_Lxx`/`_Exx`
methods and passes each `Notify()` on: the device's nub sends `kIOACPIMessageDeviceNotification` with the code behind the
argument, to its drivers' `message()` and to whoever registered for general interest. GPEs that a device's `_PRW` names
for waking stay off, except those of the embedded controller, the lid and the buttons. `M27_LAPTOP=1` puts the boot-arg
on the stick; without it nothing of this runs, because no real firmware's event methods have been tried yet. Not there:
GPIO-signalled ACPI events (`_AEI`). Method arguments may be packages (`_DSM` takes one).

### Events of the embedded controller

Without any boot-arg, `AnathemaEC` asks the controller every 100 ms whether it has an event and runs the firmware's
`_Qxx` method for it, at most 20 a second (`anec_query=<ms>` sets the interval, `anec_query=0` turns it off). Many
laptops keep "charger connected" in a variable that only such a method writes: while nobody ran it, macOS went on
showing the charger after it was pulled. What the method then says with `Notify()` (brightness keys, sleep button) is
still passed on only with `anacpi_events=1`. An event that the controller drops without telling its number is lost;
the next one puts the charger right. Tested in QEMU (`acpi-ec,stored=on`). One real
laptop so far, a MacBookAir7,2, with the driver before this and `anec_query=100`, the same interval: a pulled charger
and its return each showed within about 3 s. As the default it has run only in QEMU.

### Power button

`AnathemaButtons` (AnathemaPlatform) looks at the fixed power and sleep button four times a second and needs no ACPI events.
Buttons that are devices (`PNP0C0C`, `PNP0C0E`) speak through `Notify`, so they need `anacpi_events=1`. Either way macOS gets a
press of its power key: 0.75 s, on which it sleeps, or 2 s, on which it asks (Shut Down, Restart, Sleep, Cancel), where the PC
can't sleep or sleep is switched off (`pmset disablesleep 1`, as our start-up job sets it for screens that don't come back).
With the display dark the press is 0.1 s: it lights the display and does nothing else. `anbuttons=0` turns it off.

### Keyboard and pointer

These three are linked into every collection whose assets carry them (`kc.rs`, step 70; `M27_INPUT=0` leaves them out).
Each looks into ACPI first and touches no port, pin or register on a PC without its device.

- `AnathemaPS2` publishes a HID keyboard with LEDs and three volume keys, plus a HID mouse. It starts only where ACPI has a
  PS/2 keyboard or mouse node that is present (`PNP0303`, `PNP030B`, `PNP0F13` and their kin, also as a compatible id:
  `ATK3001`, `HPQ8001`, `SYN....`), and looks for a mouse only if there is a mouse node. The FADT's 8042 flag says
  nothing: an ASUS M712UA has it clear, and its keyboard is an i8042 one. Boot-arg `anps2=1` looks at the ports without a
  node, `anps2=0` keeps the driver away. The logged mouse ID
  identifies basic three-byte packets (0), a wheel (3) or a wheel and two side buttons (4). The driver probes again
  on wake. Horizontal scrolling and touchpad gestures are unsupported.
- `AnathemaI2CHID`: our own DesignWare I2C driver for Intel LPSS (PCI ids in `Info.plist`, Skylake to Meteor
  Lake), Intel LPSS in ACPI mode (`INT33C2`/`INT33C3` on Haswell, `INT3432`/`INT3433` on Broadwell; it opens their
  clock gate at 0x800; `INT3442` to `INT3447` on Skylake and Kaby Lake, never tried) and AMD `AMDI0010`, then HID-over-I2C
  for each `PNP0C50` child in the ACPI tree. A controller without such a child is left alone. The bus timing
  comes from the firmware's `SSCN` and `FMCN` where it has them, and the bus runs in standard mode when a device's
  `_CRS` asks for 100 kHz or less (as OpenBSD's `dwiic_acpi` and Linux do). A device with an I/O APIC interrupt in
  `_CRS` is interrupt driven. One with a GPIO interrupt (`GpioInt`) is interrupt driven when a driver has taken its GPIO
  controller (`AnathemaAMDGPIO`), else polled. A PCI controller's ACPI node is found by its `_ADR` below the PCI root:
  our platform driver publishes no `acpi-path`. Precision touchpads stay in mouse mode. Two faults that Knaphixis found on
  a real HP with Raptor Lake are handled: the node may lack the property `_ADR` where the tables have it as a method (then
  it is evaluated; in QEMU the property was there with a method too, so that one is not reproduced), and the PCI function may come out of the firmware in D3, where `enablePCIPowerManagement` does not
  wake it (then the driver writes D0 to the PMCSR).
- `AnathemaAMDGPIO`: OpenBSD's `amdgpio(4)` for the GPIO controller of AMD's FCH (`AMDI0030`, `AMD0030`), as an
  `IOInterruptController`: on Ryzen laptops the touchpad's interrupt is a `GpioInt` on it. A client names the
  controller (`InterruptControllerName`) and `{ pin, GpioInt flags }` in its `IOInterruptControllers` and
  `IOInterruptSpecifiers`, then uses an `IOInterruptEventSource` as with any interrupt. AMD desktops have the controller
  too: until a client asks for a pin, the driver leaves the pins and the controller's interrupt alone. Pins cannot be read
  or driven yet: nothing needs it.
- Interrupts are not trusted (`shared/input_watch.h`). PS/2 and I2C HID also read their device by the clock now and then
  (every 250 ms until the interrupt has brought data, once a second after that). If that finds data three times with no
  interrupt between, or 200 interrupts in a row find nothing, the device is polled every 8 ms from then on, and the log says
  why. IRQ 1's trigger is wrong in the tables of several laptops. `AnathemaACPIPlatform` takes it from the MADT's
  override when there is one, also when that says edge and active high, else from `_CRS`, as Linux does.
- What was found is in the registry, also when a driver did not start: `ioreg -l -w0 | grep -E 'Anathema(PS2|I2CHID|AMDGPIO)
  state'` (ids, interrupt, HID descriptor read or not, polled or interrupt, counts). `dmesg` has usually lost those lines.
- Both set `HIDDefaultBehavior` on their HID devices: 27's `IOHIDEventDriver` matches that property, and without it
  reports arrive and nothing happens.

Gaps: Intel's GPIO controllers (`INT344B`, `INT34BB`, `INT34C5` and others) have no driver, so an Intel laptop
whose touchpad has a `GpioInt` instead of an I/O APIC interrupt is polled. Synaptics and ELAN SMBus modes are not supported. Trackpoints behind PS/2 arrive as part of the mouse stream.

### Battery, AC, lid

`AnathemaPlatform` holds all of it, because the 27.3 KDK has no x86 `AppleACPIPlatform` and Apple's
`AppleACPIEC` and `AppleACPIButtons` exist only as Tahoe binaries, which this work does not add. All of it follows
`Notify()`. It polls without `anacpi_events=1`, and on a machine with an embedded controller as well.

- `AnathemaEC` serves the embedded controller address space to the firmware's AML, so each vendor's own
  `_BST`/`_BIX` code reads the battery. No per-model offsets. Still never run.
- `AnathemaBattery` publishes a power source of class `AppleSmartBattery`. A battery that is taken out shows as
  `BatteryInstalled = No` there, while powerd, `pmset` and the menu bar go on showing its last state.
- `AnathemaLid` notifies the root domain of the lid (`kIOPMClamshellClosed`, `kIOPMClamshellOpened`), reads it again
  right after a wake, and publishes `AppleClamshellState` as a resource, which IOGraphics waits for. Opening the lid
  wakes a sleeping machine.
- **What a closed lid does** (since 1.3.0, `laptop_policy.h`, `laptop_glue.h`): the driver turns the display off at once and then hands the
  lid to the root domain, which sleeps the machine as on a Mac, once a desktop runs (IOGraphics enables lid sleep, `kIOPMEnableClamshell`
  in the published `IOFramebuffer.cpp`). In QEMU that took 18 to 48 s. With a second display the panel stays as it is, and the machine
  stays awake only while the charger is in: for that the driver tells the root domain of the charger (`kIOPMSetACAdaptorConnected`), which
  otherwise believes in one for ever. (With a second display on AC:
  run in QEMU with 1.3.1; on battery: never run.) A display counts as a second one only if its EDID proves that it isn't the laptop's own: HDMI's data block,
  or 50 cm and more across. The graphics chip proves nothing: the panel may hang on either chip of a hybrid laptop, and an external display
  on the panel's. Without proof (a small portable display, a projector without a size, no EDID) a closed lid darkens and locks as if there were
  none; a key lights the display again, three times at most it goes dark once more. macOS takes the panel's display object away while the lid is
  closed. An external display on the panel's chip, which AnathemaFB calls built in as well, is then the only one and goes dark after 60 s.
- A machine that cannot sleep (no S3, or the firmware's screen, which refuses it) stays on, dark and locked. The screen locks if the password
  setting asks for it when the display goes off. A key lights it, and after 60 s it is darkened again, three times at most. The firmware's own
  screen has no "off", so there the panel's backlight goes to its lowest `_BCM` level (off on some panels, only dim on others; without `_BCM` it
  stays lit).
- Nothing happens when the lid is already closed at the start, until it was seen open once. A display that goes dark within 8 s of opening the lid
  is lit again: WindowServer sometimes sends one more "off" half a second later.
- Boot-arg `anlid_sleep=0`: the root domain never hears of a closed lid, so the machine goes dark and runs on.
- **Empty battery**: macOS only warns, it never shuts a PC down. The driver publishes `AnathemaBatteryEmpty` when the machine runs on battery
  at 3 % or less, or when the firmware calls the charge critical at 7 % or less: three readings over 20 s, but 120 s when the charge fell there at
  once, or was that low when first seen or after a wake. launchd then starts `/Library/Anathema/anathema-battery-empty`
  (`r273/pipeline/guest`): one minute's warning, then `shutdown -h now`. The charger calls it off, and a lid closed in that minute does not sleep.
  Boot-arg `anbat_empty=0` turns it off, for a gauge that always says 0 %.
- Known limits: nothing looks at the battery while the machine sleeps; a charger that is in but too weak never counts as empty; neither does a
  battery that dies above 3 %; the warning does not show over the lock screen (macOS's own does).
- A lid or button with a `_PRW` shares its GPE with waking. ACPICA's `AcpiSetupGpeForWake` turns such a GPE off for
  the time the machine runs, so `sleep.cpp` turns it on again.
- Firmware that takes the ACPI global lock around EC access (`_GLK`) is not handled.

The `AppleSmartBatteryManager` and `AppleSMC` route was not taken: it needs an emulated SMC with the battery keys.

### Backlight

`AnathemaPanel` finds the output device with `_BCL`/`_BCM` and publishes the service `backlight` that IOGraphics
looks for; `AnathemaFB` then calls its first output on that adapter built in, and IOGraphics attaches
`AppleBacklightDisplay` ("Built-in Display" in System Settings). `AnathemaBacklight`, its parameter handler, turns the
display's `brightness` (0 to 1024) and `dsyp` (off, dimmed, on) into `_BCM`, and `_BQC` into `brightness`. With another
framebuffer than AnathemaFB there is no built-in display, only `AnathemaBrightness` (percent) through
`IORegistryEntrySetCFProperty` on `AnathemaBacklight`.

- Works from the kernel side: display sleep and wake, `IODisplaySetFloatParameter`, brightness keys (`Notify` 0x86 and
  0x87), levels the firmware sets itself.
- **Open: 27's brightness slider moves, but the panel does not follow it.** `corebrightnessd` accepts the value and
  logs it, and nothing changes in the registry: this userland no longer drives a display through
  `IODisplayParameters`. A brightness key therefore moves both: the panel (here) and the slider (as a HID key).
- A desktop board whose firmware lists such a panel too would have its monitor taken for a built-in one.
- Many newer laptops have no working `_BCM` without a native driver; the panel's PWM registers belong in AnathemaFB.
### Sleep

ACPI S3 (suspend to RAM) works in QEMU: see `PROGRESS.md` for what was run. Nothing was tried on a real machine yet.
Machines made by the pipeline do not sleep by themselves (`anathema-bootfix` runs `pmset -a sleep 0`): only when asked
(`pmset sleepnow`, the Apple menu), or by closing the lid (see Battery, AC, lid).

How it goes, from the published xnu source (`iokit/Kernel/IOCPU.cpp`, `osfmk/i386/acpi.c`):

- `IOCPUSleepKernel` calls our CPUs' `haltCPU()`. For the boot CPU that call is the sleep: `AnathemaACPIPlatform/sleep.cpp`
  runs `_PTS`, arms the wake GPEs and the RTC alarm, saves the I/O APIC and calls the kernel's `acpi_sleep_kernel`.
- If `_PTS` fails, the machine must still go through `acpi_sleep_kernel`, which then returns at once: the kernel has halted the other
  processors by then, and only that call makes them ready to start again. Without it the PC restarts. After two failures in a row there is no
  further try until the next start (`sleep_guard.h`).
- On the way back it restores the I/O APIC and the interrupt links, runs `_WAK`, and sets the root domain's `Wake Type`
  and `Wake Reason`. Without a type the kernel makes it a dark wake and leaves the display off.
- **Firmware memory under the kernel.** The kernel loads at fixed addresses from 1 MiB up. Firmware that keeps its S3
  resume code or data there (OVMF does, at 8 MiB; look for `s3:` in the loader's log on a real board) would find the
  kernel in its place. The loader (`crates/anathema-xboot/src/s3.rs`) saves those pages and reserves a block for the
  swap, and `sleep_low.cpp` puts them back right before S3 and the kernel's right after it, with paging off. Where the
  loader could not do that it says why (a `s3:` line that ends in `sleep-disabled = 1`) and the kernel refuses to
  sleep.

Wake sources: power and sleep button, lid, PS/2 keyboard (their `_PRW` GPEs), RTC alarms from `pmset`. Not done: waking
by USB or network.

Every driver has to set its device up again. Ours for PS/2, I2C HID, the lid and QEMU's stdvga do. Ethernet drivers have
to register two power states; IONetworkingFamily then calls `disable()` and `enable()` around the sleep. AnathemaFB does
**not** bring back an Intel display: the firmware does not light it on an S3 resume and the driver has no PLL or link
training.

So a desktop on a real PC does not enter S3 today. macOS refuses it while a display is open that says it cannot come
back: IONDRV says so for the firmware's framebuffer (`pmset -g log`: "System sleep preventers: .Display_boot"), and
AnathemaFB says so on Intel. For tests over the network, bit 4 of `anfb` (`anfb=17`) lets AnathemaFB's Intel machines
sleep. A headless machine, where nothing opens the display, sleeps with any card.

Most laptops since about 2020 have no S3, only S0 low-power idle (Modern Standby). AnathemaACPIPlatform tells macOS
(`IOPMSetSleepSupported`), which then goes as far as its dark state and stays there: display and sound off, the
processors, the disk and the network on. A key brings a desktop back (tried in QEMU). It looks like sleep and uses
nearly as much power as being awake. Real S0 idle would need processor power management (deep C-states on every core),
the firmware's PEP `_DSM` and every device in D3.

`\anathema\xnosleep` on the stick makes the kernel refuse any system sleep (`/defaults/sleep-disabled`).

## Building

Keyboard and touchpad (`AnathemaPS2`, `AnathemaI2CHID`, `AnathemaAMDGPIO`) are in by default where step 70 builds kexts
from source; `M27_INPUT=0` leaves them out. `M27_LAPTOP=1` with `70-stick.sh` or `70-stick-portable.sh` adds
`AnathemaPlatform`, `AnathemaCPPC` and `anacpi_events=1`. Off by default.

Host tests:

    cd tools/m27/kext/AnathemaPS2      && clang++ -std=gnu++17 -o /tmp/t test.cpp && /tmp/t
    cd tools/m27/kext/AnathemaPlatform && clang++ -std=gnu++17 -o /tmp/t test.cpp && /tmp/t
    cd tools/m27/kext/AnathemaI2CHID   && clang++ -std=gnu++17 -o /tmp/t test.cpp && /tmp/t
    cd tools/m27/kext/AnathemaAMDGPIO  && clang++ -std=gnu++17 -o /tmp/t test.cpp && /tmp/t
    cd tools/m27/kext/AnathemaCPPC     && clang++ -std=gnu++17 -o /tmp/t test.cpp && /tmp/t
    ANATHEMA_KERNEL=<KDK>/System/Library/Kernels/kernel cargo test -p anathema-xboot

For QEMU, Anthem's fork has models of all of it but the embedded controller (`acpi-battery`, `acpi-ac-adapter`,
`acpi-lid`, `acpi-backlight`, `intel-lpss-i2c`, `i2c-hid-touchpad`, and `amd-gpio` and `acpi-i2c` for AMD and
Haswell/Broadwell laptops: `-device amd-gpio -device acpi-i2c,id=i2c0,hid=AMDI0010,uid=2 -device
i2c-hid-touchpad,bus=i2c0.0,address=0x15,gpio=8`, or `acpi-i2c,hid=INT33C3`). `AnathemaPlatform/fake_ssdt.py` writes an SSDT that
has one (`-acpitable file=...`). q35 has an i8042 for PS/2.

## Testing

Host tests and the kernel-file patch tests pass. **2026-12-15: the laptop drivers booted for the first time**, in QEMU
(27.3, headless and desktop) on models of the hardware (`M27_LAPTOP=1`): ACPI battery, AC adapter, lid and panel (with
`Notify()`), an Intel LPSS I2C controller (8086:9d60) with a HID-over-I2C precision touchpad, and q35's i8042. Nothing of
this has run on a real laptop, and the embedded controller driver not at all: the models have none.

- `pmset -g batt` and the menu bar follow charge, state and AC within a second or two. powerd gives a time remaining a
  minute or two after the power source changed.
- The PS/2 keyboard types (shift and command too), a PS/2 mouse moves the pointer. The I2C touchpad moves, clicks, taps
  and scrolls with two fingers.
- Raw precision touchpad reports (tried by switching the pad to precision mode) reach `IOHIDEventDriver`, which builds a
  digitizer from them, and then nothing: no pointer, no scrolling. No driver we tried makes gestures of a standard precision touchpad.
  QEMU's virtio multitouch device gets no input type from Apple's `AppleVirtIOInput` either. Real gestures need our own
  gesture code in front of `IOHIDEventService`.
- **2026-12-15, AMD and Haswell/Broadwell touchpads** (QEMU `amd-gpio` and `acpi-i2c`, Linux 7.3.8 passed on them
  first): on 27.3 26C5056a desktop the touchpad on `AMDI0010` with its `GpioInt` on `AnathemaAMDGPIO` pin 8, and on
  `INT33C3` and `INT3433` with an I/O APIC interrupt, moves the pointer, clicks, taps and scrolls with two fingers
  (`INT3433`: moves; its clock gate starts shut, standard mode at 100 kHz). `AnathemaI2CHID` logs "uses GPIO 8 of
  \_SB.PCI0.SF8.GPIO (level, active low)" and "interrupt", not "polled"; `kernel_task` stays at about 2 % when idle.
  On 26C62 (its desktop image, which stops at the lock screen, so only motion was tried): the same driver lines, the
  pointer moves. No panic in any boot. Two boots of seven found the bus empty before a fix: `AnathemaI2CHID` could start before the ACPI
  platform had made the touchpad's node; it now waits for the platform's `ACPI` resource.
- Apple's `AppleIntelLpssI2C` matches 9d60 but needs the property `acpi-path` on the PCI device. With it (a
  test change, not kept) the driver attaches and its controller gives up on a channel number ("getChannelNumber
  failed"). Apple ships no HID-over-I2C driver for x86 to sit on top of it either, so our own code stays.

## First real machines to try

1. rift's ThinkPad T480s (Intel 8th gen): PS/2 keyboard and trackpoint, battery behind a ThinkPad EC, I219
   Ethernet. Best first laptop. Whether its touchpad is PS/2 or I2C is not known here; read the ACPI tables.
2. rift's B550 + Ryzen desktop and m1guelkx's A520 + Ryzen 5 5500: the new core counts, with `cpus=1` removed.
3. A Dell or HP business laptop of 8th gen or later for I2C HID.
4. An AMD laptop (Zen 2 or later) after the above: expect heat and no sleep.
