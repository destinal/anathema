# Progress

The one place for Anathema's live status. Keep the status table here so that the [README](README.md) and [website](https://anathema.summyt.net) can refer to the same results.

Anyone, human or agent, may commit changes to this file directly to `main`, with no branch or pull request. Keep it honest: only mark something as working once you have booted it and seen it.

## Where it stands

Updated 2026-12-13.

Target: macOS 27.3 (26C5056a). ✅ works · 🟡 partly or slow · ❌ not working yet · untested · ➖ does not apply

| | QEMU | Dell OptiPlex 9020 (Haswell) | HP ProDesk 400 G5 (Coffee Lake) |
|---|---|---|---|
| Loader and macOS 27 kernel | ✅ | ✅ | ✅ |
| Login window and password unlock | ✅ | ✅ | untested |
| Full desktop (menu bar, Finder, Dock) | ✅ | ✅ | untested |
| USB keyboard and mouse | ✅ | ✅ | ✅ |
| Ethernet and internet | ✅ | untested | ✅ |
| Audio | 🟡 | untested | untested |
| Sleep and wake | 🟡 | untested | untested |
| Graphics acceleration (Metal) | ❌ | untested | 🟡 |
| Multi-core | 🟡 | untested | ✅ |
| Wi-Fi (Intel AX200) | 🟡 emulated card | ➖ | untested |
| Zero Tahoe (macOS 26) kexts | ✅ | ❌ | ❌ |
| Zero Tahoe userspace | ✅ | ❌ | ❌ |

### Reading the results

- **QEMU** combines results from several runs. The single-CPU `full5` image reached Finder and drew Dock icons with all [1,008 recompiled programs](tools/m27/r273/pipeline/aot_targets.txt) and no Tahoe stand-ins. The last two rows track what the image contains, independently of app stability. Spotlight's `mds` still crashed. Audio can take about two minutes to start.
- **Dell** results come from an older 27.3 image on internal SATA with `cpus=1` and software rendering. A tester entered a password, used a USB keyboard and mouse and saw the installer agreement. This leaves the new 27-only image and a complete native installation unverified.
- **HP** results cover [Coffee Lake recovery (PR #57)](https://github.com/summythq/anathema/pull/57), including partial Metal on UHD 630. Desktop login and the 27-only build were outside that test.
- **Ryzen B550** reached WindowServer on an earlier image. It exited after about 90 seconds. See [hardware reports](docs/hardware.md#tested-machines) for the scope of each test.

## Log

Newest first. One line per milestone, finding or fix, with the date. Link commits or pull requests where you can.

### 2026-12-13

- Disks: `diskutil list` was empty and nothing auto-mounted because diskarbitrationd refused every disk ("unable to create disk"). Root cause: AnathemaACPIPlatform put its ACPI devices only in the IOACPIPlane, but IOPCIFamily hangs the PCI devices under the root bridge's node in the IODeviceTree plane, so that node had children but no parent, and the bus path diskarbitrationd builds for every disk (`IODeviceTree:/PCI0@0/...`) never resolved (traced with m27aot's import tracer: `IORegistryEntryGetPath` fails up the chain, then `GetParentEntry` runs out). Fix: the ACPI devices also go under the device tree root, as on a Mac (`\_SB` left out, so `PCI0@0` is at the top). QEMU/KVM, -smp 2: `diskutil list` shows the stick, the internal disk, its partitions and the APFS volumes; `diskutil info /` works (SATA, internal); a hot-plugged USB stick appears as an external disk. Still open: its automatic mount fails, FSKit's msdos module gets EIO from `mount(2)` through LiveFS (a manual `mount -t msdos` works).
- Wi-Fi: two drivers for the Intel AX200 (8086:2723), in `tools/m27/kext/AnxWiFi80211` (a real macOS Wi-Fi interface on IO80211Family, written clean-room) and `tools/m27/kext/AnathemaWiFi` (the same chip code behind an Ethernet interface; ported from Linux iwlwifi under BSD-3-Clause and OpenBSD under ISC). Stick: `M27_NET=1 M27_WIFI=native` or `=intel`; Intel's firmware is embedded at build time, never committed. **Tested only in QEMU on an emulated AX200 (our own device model), no real card.** Native, in boots of 27.3: System Settings lists networks and joins open and WPA2-PSK (password typed in the dialog), DHCP, ping, a 100 MB download, one association held 23 minutes; the stick built from this tree with `M27_WIFI=native` joined, got DHCP, pinged 5/5 and downloaded 50 MB over Wi-Fi. Limits: AX200 only, legacy rates (54 Mb/s), WPA2-PSK/open only, saved WPA2 passwords are refused to our ad-hoc-signed airportd (-25308; typing the password works), the menu bar Wi-Fi menu draws no window. Needs the os_feature bool fix and the sandbox stand-in state on the system disk. The `abi/` tables (vtable slot names of Apple's Wi-Fi kexts) are facts from studying Apple's binaries, no Apple code: see the [README](tools/m27/kext/AnxWiFi80211/README.md) and its provenance log. Nothing relaxes a security check; one earlier test VM used a test keychain that trusts airportd, which is not in this tree.
- [Single-stick diagnostic logs](docs/boot-report.md#persistent-single-stick-logs) are opt-in for the r273 pipeline. Linux image creation and synthetic Windows recovery passed, including a torn save. Staging now checks the Mach-O header because `file` described the same Intel CI binary in different word orders. Opt-in and opt-out passed with the artifact. No physical USB write or boot test.
- [Boot log comparison](docs/boot-report.md#compare-saved-boots-offline) now checks selected trial settings against an optional warm-reset report before showing its checkpoint. Seven synthetic tests passed and a Windows CLI check left all three input files unchanged. No hardware boot.
- xboot called UEFI's framebuffer accessor in `BltOnly` mode, which triggers an assertion. It now skips the video handoff and [logs the active mode](docs/boot-report.md). The UEFI release built and 84 xboot host tests passed. No QEMU or hardware boot.
- [Warm-reset reports](docs/boot-report.md) used the next boot's framebuffer and arguments after one-time trials. xboot now records the previous handoff and selected options in the log header. The UEFI release built and 82 host tests passed, including simulated trial boots. No physical reset or QEMU boot tested.
- The Mac and Linux shell pipelines now check only KDK 26C5056a for the target. A synthetic tree passed without a second kit and failed as expected for a missing or empty kernel and a missing extensions directory. Step 10 still expects the older installer. No boot test.
- Windows setup and `anathema-esp` now request only the 26C5056a KDK. The linker already used it alone. All 50 setup and test-runner tests passed on Windows, including 21 kernel-file tests now covered by CI. No Apple downloads or boot test. The separate shell pipeline still has older input dependencies.
- Documentation review. Reconciled the Dell and QEMU reports and documented the two different [stick images](docs/install.md#building-the-stick). The UEFI loader built on Windows. One archive test required symlink privileges. No new boot test.
- QEMU, one CPU, `full5` (hub #593–594, [build notes](https://github.com/summythq/anathema/blob/2460b14d6d2d32d1f767585e772bda568e7f1ffb/PROGRESS.md)). The Dock drew icons and WindowManager ran. System Settings stayed alive but its window was absent from the capture. The later `full6` bridge changes still need a boot test.
- QEMU, `full4` ([driver investigation](https://github.com/summythq/anathema/blob/05e10424b56005ad8664b04f101681c031f9402e/docs/handoff/drivers.md), hub #588). Two and four vCPUs failed to reach the desktop. With four, all CPUs started before recompiled `launchd` crashed. The cause is still open.
- Linux installer experiment (hub #580, #592). Boot 7 reached the desktop with a Mac-built runtime. Boot 8 with the SDK-free runtime stalled before login. The [installer branch](https://github.com/summythq/anathema/tree/3278b2a170e7afa8a0272833c212b701c7f0242b/crates/anathema-core) now requires a runtime manifest.
- Performance: PerfPowerServices held the one vCPU at 100% from the desktop on (QEMU, 1 CPU; guest stack samples: PowerlogLiteOperators calling objc_msgSend and libSMC, and the kernel logged "caught burning CPU"). Its LaunchDaemon is now `.plist.off` in apply.sh and m27-apply: desktop CPU dropped to 10 to 15% after login settled, time to desktop unchanged (159 s vs 160 s). Root cause in its SMC loop still open.
- m27aot: 16 private functions that take a 32-byte audit_token_t by value (TCC, sandbox, responsibility, IOHID, LaunchServices, NetworkExtension, MediaServices, ConfigurationProfiles, SpotlightIndex) had no bridge entry, so recompiled callers passed it the arm64 way (a pointer in a register) and every later argument landed one register off. Each signature was read from 27.3's x86_64 cache (token at 0x10(%rbp)). Seen in QEMU: mds crashed in TCCAccessCheckAuditToken, and with a network card launchd died in sandbox_check_network (pid 1, kernel panic); after the fix the same boot reaches the desktop with en0 up, and mds and AXVisualSupportAgent did not crash in the 90 s logged after it (other crashers remain).
- Drivers: found why more than one CPU fails in QEMU. AnathemaACPIPlatform called initCPUInterruptController (which calls ml_set_max_cpus and wakes commpage_populate) before ml_processor_register, so the commpage recorded 1 logical CPU (read live with lldb: bytes 0x34-0x36 were 02 01 01). libdispatch sizes its per-CPU heap from that byte, so processes faulted past the heap on CPU 1 (kernelmanagerd in _dispatch_alloc_continuation_from_heap). Registering the CPUs first: commpage 02 02 02, no libdispatch faults, desktop reached with -smp 2 and -smp 4 (stick without cpus=1). Not done: one -smp 4 boot of three panicked with "IPI timeout, unresponsive CPU bitmap: 0x4" (a TLB shootdown CPU 2 never acknowledged, while in vm_fault from copyout); a race still under investigation, so the sticks keep cpus=1.
- m27aot: `_os_feature_enabled_impl` returns a bool, but recompiled callers read the whole register, so feature flags came back random. Marked as a narrow return. QEMU: airportd now powers Wi-Fi on.
- m27aot: private variadic Objective-C selectors that take a C format (`-[OSLogTermDumper format:]`) get a bridge entry. `log show` and `log stream` crashed in `strlen`. QEMU: `log show` works in the guest.
- m27aot runtime: crash summaries (`m27aot-crash[...]`) go to `/dev/console`, so daemons without stderr still report on the serial log. Seen in QEMU boots.
- m27-apply: the menu bar fixes of apply.sh (fix273mb, fix273ksa, fix273sa) are now in the Rust image builder. QEMU: the full menu bar draws. The 755 folder mode is unit-tested only.
- Sandbox stand-in (`xcp3`) keeps per-process state: it records processes that sandboxed themselves or carry an embedded profile, answers `sandbox_check(pid, NULL)` from that, and returns a placeholder extension token and handle. This changes sandbox behaviour; nothing is enforced before or after. QEMU: sharingd went from 25 restarts in 5 minutes to none and wifip2pd stayed up for 32 minutes. siriactionsd still exits, since it tests real enforcement.
- Portable stick: `M27_NET=1` adds Apple's networking kexts and AnathemaGbE, with the existing IONetworkingFamily entitlement shim that `70-stick.sh` already uses. QEMU: e1000e, and hot-plugged USB Ethernet (CDC ECM) with DHCP, ping and a 20 MB download. Step 70 also builds AnathemaACPIPlatform, AnathemaAccel and AnathemaUSBMap from source on Linux.
- `ANATHEMA_KDK_DSYM=1` keeps the kernel dSYM when extracting the KDK, for lldb over QEMU's gdbstub.
- xboot: the "IPI timeout, unresponsive CPU" panic with more than one CPU in a VM. `xmark.bin` hides the hypervisor bit, so the kernel kept its bare-metal 0.5 s lock and TLB-shootdown timeouts and a vCPU the host held up missed a flush IPI. Under a hypervisor the loader now adds `slto_us=32000000`, the value the kernel picks for itself in a VM. Real hardware is unchanged and no kernel bytes are patched. QEMU/KVM: 6 of 6 boots at 4 CPUs and 1 of 1 at 2 CPUs reached the desktop, and the live TLB timeout read back as 32 s. With the old loader and the timeout shortened to 50 ms, 4 of 4 boots panicked the same way. The old loader at normal settings also reached the desktop 8 of 8 times, so the case rests on the timeout value and the provoked runs.
- Wi-Fi stick build: `M27_WIFI` now gets Intel's AX200 firmware with `tools/m27/drivers/wifi/fetch_firmware.py` (pinned linux-firmware release, hashes checked) unless `IWL_FW` is set, and copies Intel's licence next to the stick. Both kexts built on Linux with the pinned file and the parser test read it (version 77, 48 sections). The stick step itself was not run end to end, and no boot used the pinned file: earlier boots embedded a distribution copy with a different hash.
- QEMU/KVM, 4 CPUs, `dev/netshadow` at 789a21c and 449c440, one boot each. Stick from step 70 with `M27_NET=1 M27_WIFI=native`, loader built from the tree, `cpus=1` removed, emulated AX200, on an existing 27.3 test disk (not a fresh install). The loader printed the hypervisor timeout line, AnathemaACPI registered 4 CPUs (`hw.activecpu` 4), and the full desktop came up. Wi-Fi joined an open network with `networksetup`, got DHCP, answered 5 of 5 pings on en0 and downloaded 50 MB. No IPI timeout or panic. The second boot used the firmware from `fetch_firmware.py` (ALIVE, lmac and umac 77.0). Not covered: WPA2 on these boots, real hardware, repeat runs.
- Test tool: `tools/qemu/ax200` patches QEMU v11.1.3 with an emulated Intel AX200 (GPL-2.0-or-later, like QEMU), so the Wi-Fi kexts can be tested without a card. Its networks are now `anathema-open` and `anathema` (password `anathema`). `build.sh` cloned the release, applied the patch and built QEMU from scratch, and a Linux guest on that build joined `anathema` with WPA2 and passed ping, UDP and TCP.
- Mac stick build (`70-stick.sh`): `M27_WIFI` now builds the new drivers (`native` or `intel`; `1` means `intel`), needs `M27_NET=1`, and fetches the pinned firmware and its licence like the Linux script. Its old `M27_WIFI=1` path would have failed after the new AnathemaWiFi, which needs the firmware at build time. The Wi-Fi part was run on Linux with the compiler wrappers in place of Xcode (both kexts built, licence copied); the script has not been run on a Mac.

### 2026-12-12

- Linux kexts: our kexts build on Linux. anathema-kextld (crates/anathema-kc) links clang's kernel objects into the kext form kcbuild applies (what `ld -kext` does on a Mac; ld64.lld has no -kext), tools/m27/kext/portable runs each unchanged build.sh with LLVM clang, and fetch_kernel_headers.py gets the SDK's Kernel.framework headers after Apple's license. Against Mac-built copies of all six kexts: exports, imports, GOT slots, external relocations, `__cstring` and local symbols match (code differs: Apple clang vs LLVM). Booted in QEMU with ACPIPlatform, Accel and USBMap built this way (a local stick build, no Tahoe kexts): desktop at ~3.5 min, their start lines in the kernel log. Two LLVM-vs-Apple-clang differences handled in the wrapper: the SDK trap macro's "p" operand, and static destructors (-mllvm -disable-atexit-based-global-dtor-lowering, else __cxa_atexit).
- Earlier translation milestone. Recompiled `launchd` ran as PID 1 and reached the login window after fixes to variadic calls, commpage reads, `sandbox_check`, `mach_vm_map`, GOT tracking and lazy loading.
- Native Dell 9020: the refreshed 27.3 stick boots from the internal disk to the login window, the password unlocks it, and the full desktop and installer sheet come up. USB keyboard and mouse work. Slow with no graphics acceleration.
- m27aot: the register-argument entry points of the arm64 libobjc and libswiftCore (`objc_release_x8`, `swift_retain_x19` ... 90 builds, 3,518 imports importcheck had to leave NULL) are now translated to the plain x86_64 function, and a rebuilt binary no longer imports them. Checked with small ObjC and Swift programs (translated output equals native under Rosetta) and two rebuilt 27.3 extensions; not booted yet.
- Zero Tahoe userspace: a clean install with all 1,008 m27aot translations (launchd included) and no hand-made fixes boots to the desktop in QEMU (the test harness sends a key every 20 seconds to wake the display). A new pipeline step (`importcheck`) weakens imports and libraries the shipped x86 cache lacks. Open: the Dock draws no app icons, and `mds` crashes.
- Drivers: the ethernet, USB, audio, iGPU, Wi-Fi and laptop branches are merged into main with AnathemaACPIPlatform. The merged zero-Tahoe collection boots in QEMU to WindowServer and loginwindow. AnathemaFB never registered for power management, so its display stayed off: fixed, and in QEMU with `anfb=1` the display comes online (blue desktop and cursor seen, login window not yet). USB ports numbered above 15 do not start, which may matter on the OptiPlex 9020. Install notes: `tools/m27/drivers/OPTIPLEX-9020.md`.
- Drivers: read the stick's report from the native Dell boot (the older stick: no AnathemaFB, USB map or GbE kexts in it, so no createPort or en0 lines to check). It ran with `cpus=1` (one core of four) and software compositing over the firmware framebuffer, which explains the lag. Next: boot the new collection natively with more than one CPU, and check the framebuffer is mapped write-combining. Real Haswell GPU acceleration is a long project (IGPU.md, phase 3), not the quick fix.
- Drivers: more than one CPU hangs the boot in QEMU on the full4 root. With `-smp 2` or `-smp 4` launchd stops logging after 10 to 80 s (with `-smp 1` it keeps going), every vCPU is halted in `machine_idle` with nothing pending, and the TSC syncs between CPUs are fine. Not the cause: tsc-deadline mode, our 60 Hz software VBL timer (`anvbl=0`), the CPU topology numbers. Not testable: `-cpu Haswell` and booting without `xpatch-amd` both stop the kernel silently after the jump. Native Dell keeps `cpus=1` until this is found. Next: a guest-side debugger or kernel-side logging to see which thread everything is blocked on.

### 2026-12-11

- Repo cleanup: main is the trunk again (the 27.3 work merged in), 11 community pull requests landed, the old arm64 translator crates and about 330 stale files are gone, and CI is green on Linux, macOS and Windows.
- Zero-Tahoe kext collection: USB fixed (xHCI was stuck in power state 0), sleep and wake work, and MSI interrupts are set up (NVMe on MSI-X, Ethernet on MSI).
- Zero-Tahoe kext collection: sound plays in QEMU, with HDA output matching the source.
- m27aot: all 1,008 Tahoe stand-ins now translate. launchd translated from 27.3 survives as pid 1. The jobs it spawns do not run yet.
- A clean install with 0 Tahoe kexts and 20 m27aot translations reaches the full 27.3 desktop in QEMU.
- m27aot: variadic logging functions are bridged (fixed the logind and rapportd crashes). mdmclient translated from 27.3.
- Dell stick refreshed: the newest fixes and the Golden Gate wallpaper. Login is with the password, no autologin. Unlocking takes about two minutes the first time.
- Zero-Tahoe kext collection: Ethernet with DHCP, DNS and HTTPS works in QEMU.
- Our own ACPI platform kext (AnathemaACPIPlatform, with ACPICA vendored) replaces Apple's. The kext collection has no Tahoe kexts at all.
- The 27.2 NECP kernel patch is left out of the 27.3 boot path until someone finds its 27.3 address.

### 2026-12-10

- macOS 27.3 boots natively to the desktop on a Dell OptiPlex 9020.

### Earlier

See the git history and [docs/](docs/) for the work before 27.3.
