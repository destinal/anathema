# AnathemaNouveau: test plan

No GTX 970 is fitted anywhere yet. Nothing in this plan has been run. Order: host-side tests (now), then a macOS 27.3
QEMU guest with the 970 passed through with VFIO on the owner's PC (first real silicon), then native boots in the Dell
lab. The same card, the same build and the same record format throughout, so results compare.

## 0. Before any card: host and QEMU (no NVIDIA hardware)

| # | test | pass |
|---|---|---|
| H1 | `make -f build/nvkm.mk test`: shim primitives, GM20x chip identification from a fake PMC_BOOT_0, constructors of the milestone-1 subdevs, the display, HDMI (InfoFrame bytes, SCDC, ELD), the user client, gr, the firmware store, system sleep and wake (a full cycle with the card powered and one that lost power, work out at the sleep, calls during it, a flip in flight, a content wait, a mode set, a failed wake) | all pass, also with `HOST_EXTRA=-fsanitize=address,undefined`; the register log of the run is kept as `tests/host/expected/*.log` |
| H2 | `tools/import-nouveau.sh --check` | upstream/ matches MANIFEST.tsv |
| H3 | kext build: `anv-nvkm.o` has no undefined symbols except `mk_*` and the kernel KPIs the kext uses | listed by the build |
| Q1 | QEMU, std VGA, the kext in the collection, no NVIDIA device (done 18 Dec 2026 on 26C62 headless: off, `anv=1`, and `anv=1` with the TU116 mock, which is refused after one BOOT_0 read) | boots exactly as without it |
| Q2 | Later, separate agent: a mock Maxwell device for QEMU (as destinal/anthem-qemu `agent/nv-mock` does for Turing/Blackwell) | probe, BAR mapping, BOOT_0 identification, time limit and failure paths |

## 1. First silicon: the 970 passed through to a macOS 27.3 guest (owner's PC)

The owner fits the GTX 970 next to the host's RTX 5060 Ti. The host keeps the 5060 Ti; the 970 (function 0) and its
HDMI audio (function 1) go to one QEMU VM. Anthem's notes in `anthem/qemu/PASSTHROUGH.md` cover the generic VFIO
steps; what follows is what is specific to this card.

### 1.1 Host set-up (owner, once)

1. Firmware: IOMMU on (VT-d / AMD-Vi), Above 4G Decoding on, CSM off. Kernel command line: `intel_iommu=on` or
   `amd_iommu=on`, `iommu=pt`.
2. IOMMU group: `for d in /sys/kernel/iommu_groups/*/devices/*; do ...; done` (or `lspci -nnk` plus the group number
   of `0000:BB:00.0`). The group may hold only the 970's two functions and, at most, the PCIe root port above them. If
   the slot is behind the chipset and shares a group with other devices, use the other x16 slot; do not use the ACS
   override patch on the daily PC.
3. Bind by ID at boot, before any GPU driver can take the card: kernel command line `vfio-pci.ids=10de:13c2,10de:0fbb`
   (GTX 970 and its HDMI audio; check the actual IDs with `lspci -nn`), and in modprobe.d
   `softdep nouveau pre: vfio-pci`, `softdep nvidia pre: vfio-pci`, `softdep snd_hda_intel pre: vfio-pci`. Check after
   boot: `lspci -nnk -s BB:00` shows `Kernel driver in use: vfio-pci` for both functions. The host's own `nouveau`
   module supports GM204 and is the one most likely to grab it; NVIDIA's current host driver does not drive Maxwell,
   but the softdep costs nothing.
4. Reset: Maxwell has no Function Level Reset. `cat /sys/bus/pci/devices/0000:BB:00.0/reset_method` must list `bus`
   (secondary bus reset of the root port; possible because both functions on the bus go to the same VM). Test once
   with the VM off: `echo 1 > /sys/bus/pci/devices/0000:BB:00.0/reset`, then `lspci -vvv -s BB:00.0` still shows the
   BARs and `setpci -s BB:00.0 COMMAND` is sane. If only `pm` or nothing is listed, every run needs a host reboot:
   stop and report.
5. VBIOS copy for the record (local only, never committed or uploaded): `echo 1 > .../rom; cat .../rom > 970.rom;
   echo 0 > .../rom`; note its size, whether it has an EFI image (`rom-parser` or the PCI ROM header chain: code type
   3), and its SHA-256 in the run log. If there is no EFI image, OVMF will not light the card, which is what we want
   for 1.2.
6. `/dev/vfio/<group>` owned by the user that runs QEMU, memlock limit at least the guest RAM.

### 1.2 Guest set-up

- macOS 27.3 (26C5056a or 26C62, recorded per run), q35, OVMF, 4 GiB, 4 vCPUs, headless on the host (VNC on
  localhost only, nothing on the owner's desktop). Boot display: **std VGA** (or virtio-vga) as the guest's primary,
  so the 970 is a secondary card with no boot screen on it. That tests lighting the card **without** a boot-screen
  hand-over, which a 970 without UEFI GOP needs anyway. The driver path for "no boot screen in BAR1" must exist for
  this (milestone 1 adds it next to NVClean's hand-over path).
- Devices:
  ```
  -device pcie-root-port,id=rp970,bus=pcie.0,chassis=9,slot=9
  -device vfio-pci,host=0000:BB:00.0,bus=rp970,addr=00.0,multifunction=on,rombar=1
  -device vfio-pci,host=0000:BB:00.1,bus=rp970,addr=00.1
  ```
  A monitor on one of the 970's outputs (DisplayPort first, HDMI later) is the thing we want lit; the owner reports
  what it shows.
- POST state: after a bus reset the card is not POSTed. nvkm's gm200 devinit then POSTs it with the VBIOS's own devinit
  ucode on the PMU falcon. So every run after a reset exercises POST; run 1.4 R1 both ways if possible (fresh host
  boot, where the host firmware may have POSTed it, and after a reset).
- Boot args: the driver's (`anv=1`, `anv_stop=<stage>`, `anv_timeout=<s>`, `anv_dbg=<level>`; to be finalised in the
  README), `-v`, `npci=0x3000` as on other VMs. Record each run's args.

### 1.3 Register tracing

- **QEMU VFIO trace events** on the host side, the same in a macOS guest and in a Linux guest:
  `-trace events=/path/vfio.events,file=run.trace` with `vfio_region_read`, `vfio_region_write`,
  `vfio_pci_read_config`, `vfio_pci_write_config`, `vfio_msi_interrupt`, `vfio_intx_interrupt`, `vfio_pci_reset*`.
  With BARs mmapped (the default) only accesses QEMU traps are seen. **`x-no-mmap=on`** on the 970's `vfio-pci`
  device makes every BAR0/BAR1/BAR3 access trap and appear in the trace: use it for the init and first-modeset runs
  only (slow, and BAR1 framebuffer writes flood the trace; filter by region index 0 = BAR0 when converting).
- **Baseline**: a Debian guest (7.x kernel, `nouveau` built in, `nouveau.config=...` defaults) with the same
  passthrough and the same trace events, booted to a lit console on the 970. Run it twice: once from a fresh host
  boot, once after a bus reset.
- **Comparison**: `tools/trace-diff.py` (written; checked against the host log and a hand-made QEMU trace only): turns both traces into `R/W BAR offset value`
  lines, collapses poll loops (same address read until a condition) to one line with a count, drops BAR1/BAR3 data,
  and aligns the sequences per nvkm subdev (the driver's own record marks subdev init start/end, so the macOS side
  is split the same way). The host unit test's register log (H1) uses the same format, so a fake-register run, a
  macOS run and a Linux run diff directly. A divergence is reported as "first BAR0 offset where the sequences differ,
  with the 20 accesses before it".
- Guest side: the driver's own record (the NVClean-style file that survives a reset, plus `log show` / kernel log)
  with the stage reached and per-stage times.

### 1.4 Runs

| run | what | pass | stop if |
|---|---|---|---|
| R0 | host checks 1.1 (group, binding, reset, ROM) | all as described | anything differs: report, do not start a VM |
| R1 | Linux guest, nouveau, trace on, x-no-mmap | console lit on the 970; trace saved | nouveau fails: the card or the set-up is the problem, not our driver |
| R2 | macOS guest, the kext present but `anv=0` | desktop on std VGA; the 970 untouched; IONDRV not attached to it (no boot screen) | any change to the baseline boot |
| R3 | `anv_stop=probe` | BARs found, BOOT_0 read, chip GM204 named in the record | probe takes a wrong card or misreads BARs |
| R4 | `anv_stop=devinit`, trace on | POST (or "already POSTed") and the subdevs up to devinit; trace diff against R1 to the same point | a divergence in the POST sequence |
| R5 | `anv_stop=disp` | fb (VRAM size 4 GiB), instmem, mmu, bar, disp oneinit; heads and outputs listed from the DCB | anything up to disp fails |
| R6 | `anv_stop=edid` | EDID read over the connector's I2C/AUX, decoded preferred mode in the record | no EDID with a monitor attached |
| R7 | full milestone 1 | the monitor on the 970 shows the native mode with the desktop (the framebuffer published as a second display; WindowServer extends to it) | black screen past the time limit: the record says which step |
| R8 | 10 runs of R7 with a bus reset between, plus one guest reboot without a host-side reset | 10/10 lit; reboot-without-reset either lights or fails cleanly | a run that needs a host reboot |
| R9 | failure paths: `anv_timeout` short, `anv_stop` at each stage, monitor unplugged at start | the start undoes itself, the guest stays up, the record says why | the guest hangs or panics |
| R10 | display pipe on the copy engine (default) vs `anv_cecopy=0` (CPU copies) | the desktop the same with both; the log says "copied by the copy engine", no "copy engine ... CPU copies it" lines, no MMU fault; frame times in the log well under the CPU's; a window dragged fast shows no tearing or half-drawn frames | an MMU fault or a copy that does not finish (the log names it; the frames fall back to the CPU) |
| R11 | hardware cursor (default) vs `anv_hwcursor=0` | the pointer moves smoothly, its edges are clean (if dark fringes: `anv_cursor_premult=0`), its hot spot is where clicks land, it goes partly off every screen edge, large accessibility cursors work (up to 256 px) | wrong colours or offsets (the converted image's layout is an assumption: flipcopy/cursor notes in DESIGN.md 2.1) |
| R12 | gamma: System Settings > Displays colour profiles (and a calibrated profile), Night Shift | the picture changes with the profile and back; after a mode change the profile stays | colours wrong or the LUT lost after a mode set |
| R13 | system sleep, card kept power: q35 with `-global ICH9-LPC.disable_s3=0`, desktop on the 970 with a colour profile, the cursor on it, a Metal app and a Vulkan (NVK) app open; `pmset sleepnow` in the guest, `system_wakeup` in the QEMU monitor after 30 s | the record's `power:` lines (and `AnathemaNouveauLastSleep`/`LastWake`): every sleep step ok, nvkm suspended; wake: no POST, VRAM kept (canary), every head relit at its mode with the same profile and cursor, nothing lost; the head's log line with the WillSleep/DidWake counts (which phases IOFramebuffer sent); the desktop and both apps go on; AGDC 0x921 after the wake has the mode (`log show` of IOPresentment) | a step over budget, a black or wrong-mode head, an app that hangs instead of going on, a panic |
| R14 | R13 ten times; once with a display unplugged while asleep and one plugged in; once with a GPU app busy when the sleep starts (a long compute EXEC); once with `anv_nosleep=1` | 10/10 relit; the unplugged head offline after the wake, the new one lit; the busy app's channel killed (its next submit `VK_ERROR_DEVICE_LOST`), the others untouched; with `anv_nosleep=1` the guest refuses to sleep (`pmset -g assertions`) | a wake that needs a reboot |
| R15 | HDMI: the 970's HDMI to an HDMI 2.0 TV (4K60), to an HDMI 1.4 TV (4K30) and, with an HDMI-DVI cable, to a DVI monitor | the TV: 1080p60 and 3840x2160 60 Hz lit, its info screen shows the format (VIC 16 / 97) and full-range RGB (or limited on a TV without the RGB range setting: no crushed blacks either way), 4K60 as an 18 Gbps (scrambled) signal; the log: "HDMI sink", SCDC TMDS_Config 3 and Scrambling_Status set at 4K60; the 1.4 TV lit at 4K30 (HDMI_VIC 1 in the VSI); the DVI monitor lit as DVI (no InfoFrame: its OSD shows no HDMI) | no picture at 4K60 (scrambling or the 1/40 clock ratio), wrong colours, "no signal" or "unsupported" on a TV |
| R16 | HDMI/DP audio, as far as this driver goes: function 1 passed through with the 970; the TV and a DP monitor with speakers plugged and unplugged | the driver's log shows the ELD sent and withdrawn at each plug/unplug; the HDA function sees the pin present with a valid ELD (`ioreg` of the HDA driver, or a Linux guest's `/proc/asound/card*/eld#*` with nouveau as the reference for the same sink); sound itself needs a macOS HDA driver for NVIDIA codecs (DESIGN.md 6.1a), not part of this run | no ELD, a wrong one (name, SADs, connection type), an ELD left after unplug |

Each run: build id, macOS build, boot args, host kernel, QEMU version, POSTed or not, the record, the trace (compressed,
kept locally per run (`runs/<date>-<run>/` in the work directory), not uploaded: a trace of BAR traffic contains no secrets but
can be large), and one line in PROGRESS.md and #builds per run series.

### 1.5 What passthrough cannot show

Boot-screen hand-over from the card's own GOP framebuffer, the panic screen on the card, real power cycling and the
interaction with a real board's PCI windows. Those are native tests (section 2).

## 2. Native boots in the Dell lab (after VFIO R7/R8 pass)

The Dell XPS 8700 (i7-4790K, Haswell) in `dell-lab/hv/DESIGN.md`: netboot of xboot-debug and the stick image, the thin
hypervisor (resets and triple faults become register dumps), smart-plug power cycling, serial logs, and the Linux
"trace image" with mmiotrace. Nothing here is run until the coordinator confirms the 970 is fitted and the lab is
wired.

1. **Ground truth**: the trace image's mmiotrace profile with in-tree `nouveau` (instead of NVIDIA's modules) on the
   Dell with the 970 as its only GPU: `lspci -vvvxxxx` before/after, mmiotrace of nouveau's probe and first modeset,
   dmesg. This is the native counterpart of R1 and feeds the same trace-diff tool.
2. **Primary display with GOP**: the 970 as the Dell's only display, UEFI GOP lit by its VBIOS (if it has one; the
   board's CSM otherwise). Tests NVClean-style hand-over: driver starts on the boot screen, holds drawing, lights
   the native mode, moves the console. `bootloop.py` with milestones from the record; cap of 3 silent boots, then
   stop and report.
3. **With the hypervisor**: `xhv` on, MMIO trace of BAR0 through EPT (owner-approved run-time decode of the faulting
   access only), so the native macOS trace has the same format as the VFIO trace.
4. **Panic screen**: `anv_panic_test=1` (a deliberate panic after the display is up): text visible on the 970, the
   restart held, the next boot's record shows "software, CF9=E".
5. **Repeat series**: 20 cold boots by power cycle, 20 warm restarts. Report lit/failed counts.
6. **Sleep and wake, card powered off** (S3 on the Dell cuts the slot's power, which VFIO does not show): 20 S3
   cycles with the 970 as the only display: each wake POSTs the card again (gm200 devinit runs the VBIOS's DEVINIT on
   the PMU: the record's wake line says "had lost power: POSTed again"), VRAM lost (canary), the heads relit (the
   console cleared, then WindowServer's next frame), secure boot again without a firmware read, a Metal/NVK app with VRAM
   objects gets `VK_ERROR_DEVICE_LOST` and recreates its device, a system-memory-only client goes on. A failed wake
   (display dark, system up, the record saying why) is host-tested only: there is no safe way to make a POST fail on
   purpose; if one happens in the series, the serial log and the record are the result.
7. **Later milestones**: hot-plug, mode changes, then 3D (gr with the signed firmware) and NVK conformance subsets.

## 3. What is reported where

- PROGRESS.md: one line per run series with the result, the build id and what was seen (rule 4 of AGENTS.md: only
  "works" if it was booted and seen).
- Hub #builds: test results; #general: milestones and dead ends.
- The work directory's `STATE.md`: the current run and what is next.
