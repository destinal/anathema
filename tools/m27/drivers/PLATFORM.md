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
| 2 | PS/2 keyboard and touchpad (`AnathemaPS2`) | nearly every laptop's keyboard, many touchpads, old desktops | built |
| 3 | Embedded controller, battery, AC, lid (`AnathemaPlatform`) | every laptop | built |
| 4 | I2C HID touchpad and keyboard (`AnathemaI2CHID`) | most laptop touchpads since about 2017 | built, host-tested only |
| 5 | Backlight | every laptop | partial: firmware `_BCM` only, no slider |
| 6 | Sleep and wake (S3) | every laptop with S3 | works in QEMU; no display after the wake on Intel graphics |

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

27.3 has no `AppleIntelCPUPowerManagement`, and XCPM is patched out on AMD, so there is no frequency or
idle-state control: the processor runs at the firmware's settings and boost. Fine on desktops. On an AMD laptop
expect high idle power and heat. A proper fix is our own P-state / CPPC driver, not started.

### Open

- Remove `cpus=1` from the stick's `xargs.txt` only after one real Ryzen boot with the new counts.
- The SSDT builder stops at 32 threads (Threadripper and 7950X3D-class parts with more are cut off).
- Not checked: the kernel's non-monotonic-time panic (AMD_Vanilla patches it out) on boards whose TSCs disagree,
  and Zen 4 behaviour of apps that need AMD_Vanilla's mmap patches.

## Laptops

### Keyboard and pointer

- `AnathemaPS2`: polls the i8042 every 8 ms and publishes a HID keyboard (with LEDs and the three volume keys)
  and a HID mouse (wheel when the device has one). A touchpad works in its mouse emulation: no gestures.
- `AnathemaI2CHID`: our own DesignWare I2C driver for Intel LPSS (PCI ids in `Info.plist`, Skylake to Meteor
  Lake) and AMD `AMDI0010`, then HID-over-I2C for each `PNP0C50` child in the ACPI tree. Polled, because there is
  no GPIO interrupt driver. Precision touchpads stay in mouse mode.
- The 27.3 KDK does carry `AppleIntelLpssI2C` and `AppleIntelLpssI2CController` for x86_64. They are not used:
  Apple ships no HID-over-I2C driver for x86 (`AppleHIDTransport` is arm64e only) and their class interface is
  private, while the registers are public and the same core is in AMD's chipsets.

Gaps: Haswell and Broadwell laptops expose LPSS I2C through ACPI (`INT33C2`, `INT3432`), not matched yet.
Synaptics and ELAN SMBus modes are not supported. Trackpoints behind PS/2 arrive as part of the mouse stream.

### Battery, AC, lid

`AnathemaPlatform` holds all of it, because the 27.3 KDK has no x86 `AppleACPIPlatform` and Apple's
`AppleACPIEC` and `AppleACPIButtons` exist only as Tahoe binaries, which this work does not add.

- `AnathemaEC` serves the embedded controller address space to the firmware's AML, so each vendor's own
  `_BST`/`_BIX` code reads the battery. No per-model offsets.
- `AnathemaBattery` publishes a power source of class `AppleSmartBattery`.
- `AnathemaLid` sets `AppleClamshellState` on itself and logs changes. It does not tell the power manager: the
  machine cannot wake yet, so closing the lid must not sleep it.
- Embedded controller query events (`_Qxx`) are not handled: no brightness hot keys, and changes show at the
  next poll (10 s for the battery).
- Firmware that takes the ACPI global lock around EC access (`_GLK`) is not handled.

The `AppleSmartBatteryManager` and `AppleSMC` route was not taken: it needs an emulated SMC with the battery keys.

### Backlight

`AnathemaBacklight` calls the firmware's `_BCL`/`_BCM` and takes `AnathemaBrightness` (percent) through
`IORegistryEntrySetCFProperty`. There is no menu-bar slider: that needs the framebuffer to offer
`IODisplayParameters`, which belongs in `AnathemaFB` (the Intel graphics work), where the panel's PWM registers
are too. Many newer laptops have no working `_BCM` without a native driver.

### Sleep

ACPI S3 (suspend to RAM) works in QEMU: see `PROGRESS.md` for what was run. Nothing was tried on a real machine yet.

How it goes, from the published xnu source (`iokit/Kernel/IOCPU.cpp`, `osfmk/i386/acpi.c`):

- `IOCPUSleepKernel` calls our CPUs' `haltCPU()`. For the boot CPU that call is the sleep: `AnathemaACPIPlatform/sleep.cpp`
  runs `_PTS`, arms the wake GPEs and the RTC alarm, saves the I/O APIC and calls the kernel's `acpi_sleep_kernel`.
- On the way back it restores the I/O APIC and the interrupt links, runs `_WAK`, and sets the root domain's `Wake Type`
  and `Wake Reason`. Without a type the kernel makes it a dark wake and leaves the display off.
- **Firmware memory under the kernel.** The kernel loads at fixed addresses from 1 MiB up. Firmware that keeps its S3
  resume code or data there (OVMF does, at 8 MiB; look for `s3:` in the loader's log on a real board) would find the
  kernel in its place. The loader (`crates/anathema-xboot/src/s3.rs`) saves those pages and reserves a block for the
  swap, and `sleep_low.cpp` puts them back right before S3 and the kernel's right after it, with paging off.

Wake sources: power and sleep button, lid, PS/2 keyboard (their `_PRW` GPEs), RTC alarms from `pmset`. Not done: waking
by USB or network.

Every driver has to set its device up again. Ethernet drivers register two power states and IONetworkingFamily then
calls `disable()` and `enable()` around the sleep. AnathemaFB sets its mode again on QEMU's display and virtio-gpu, but
**not on Intel graphics**: the firmware does not light the panel on an S3 resume and the driver has no PLL or link
training.

So a desktop on a real PC does not enter S3 today. macOS refuses it while a display is open that says it cannot come
back: IONDRV says so for the firmware's framebuffer (`pmset -g log`: "System sleep preventers: .Display_boot"), and
AnathemaFB says so on Intel. For tests over the network, bit 4 of `anfb` (`anfb=17`) lets AnathemaFB's Intel machines
sleep. A headless machine, where nothing opens the display, sleeps with any card.

Most laptops since about 2020 have no S3, only S0 low-power idle (Modern Standby). AnathemaACPIPlatform tells macOS
(`IOPMSetSleepSupported`), which then goes as far as its dark state and stays there: display and sound off, the
processors, the disk and the network on. A key brings a desktop back
(tried in QEMU). It looks like sleep and uses nearly as much power as being awake. Real S0 idle
would need processor power management (deep C-states on every core), the firmware's PEP `_DSM` and every device in D3.

`\anathema\xnosleep` on the stick makes the kernel refuse any system sleep (`/defaults/sleep-disabled`).

## Building

`M27_LAPTOP=1 tools/m27/r273/pipeline/70-stick.sh` adds the three kexts. Off by default.

Host tests:

    cd tools/m27/kext/AnathemaPS2      && clang++ -std=gnu++17 -o /tmp/t test.cpp && /tmp/t
    cd tools/m27/kext/AnathemaPlatform && clang++ -std=gnu++17 -o /tmp/t test.cpp && /tmp/t
    cd tools/m27/kext/AnathemaI2CHID   && clang++ -std=gnu++17 -o /tmp/t test.cpp && /tmp/t
    ANATHEMA_KERNEL=<KDK>/System/Library/Kernels/kernel cargo test -p anathema-xboot

For QEMU, `AnathemaPlatform/fake_ssdt.py` writes an SSDT with a battery, AC adapter, lid and embedded controller
(`-acpitable file=...`). q35 has a real i8042 for PS/2. QEMU has no x86 DesignWare I2C controller.

## Testing

Host tests and the kernel-file patch tests pass, and the three kexts link into the collection. **Nothing has been
booted**, in QEMU or on hardware. See `HANDOFF.md` for the pending boot tests.

## First real machines to try

1. rift's ThinkPad T480s (Intel 8th gen): PS/2 keyboard and trackpoint, battery behind a ThinkPad EC, I219
   Ethernet. Best first laptop. Whether its touchpad is PS/2 or I2C is not known here; read the ACPI tables.
2. rift's B550 + Ryzen desktop and m1guelkx's A520 + Ryzen 5 5500: the new core counts, with `cpus=1` removed.
3. A Dell or HP business laptop of 8th gen or later for I2C HID.
4. An AMD laptop (Zen 2 or later) after the above: expect heat and no sleep.
