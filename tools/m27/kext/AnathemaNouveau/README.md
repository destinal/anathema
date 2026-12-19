# AnathemaNouveau

A macOS 27.3 (x86_64) driver for NVIDIA cards older than Turing, built from Linux's nouveau (nvkm), for Anathema.
First card: GTX 970 (Maxwell, GM204). Separate from NVClean, which runs NVIDIA's own resource manager on Turing and
later. The end goal is a Metal-capable driver: AnathemaMetal on Mesa's NVK, through our own user client (shared with
NVClean) and a Darwin backend for NVK. Only nvkm, nouveau's hardware layer, is ported; nothing of Linux's DRM layer.

**Status (18 Dec 2026): nothing has run on a card; no card is fitted anywhere yet.** On the host, nvkm's device init
for GM204, our display client and the GPU user client (AnathemaGPU 1.1: buffer objects, VM_BIND with sparse ranges,
copy-engine channels and EXEC, timeline syncs) and gr with secure boot (acr on the PMU falcon loading FECS/GPCCS,
the 3D and compute classes, GR channels) run against a fake register file, a synthetic VBIOS and stand-in firmware of
our own (214 tests; what the fake falcons model is in `tests/host/fakefalcon.c`). Display-pipe frames are copied
by the copy engine (`src/kext/flipcopy.*`, CPU copy as fallback); the heads have a hardware cursor and an output LUT
for `setGammaTable` (host-tested method streams only). HDMI sinks get HDMI mode with the AVI InfoFrame (and the HDMI
VSI for 4K formats to HDMI 1.4 sinks), SCDC scrambling above 340 MHz for HDMI 2.0 sinks (up to 600 MHz), and HDMI/DP
sinks with audio an ELD on the GPU's HDA pin (DESIGN.md 6.1a). The card sleeps and wakes with the system (DESIGN.md
6.1: heads relit at their modes, the user client's VMs and idle channels restored, connections with VRAM reported lost
when the card lost power), host-tested only, including a wake after a power loss (a POST through the fake's PMU) and a
failed one. Builds we distribute contain no
NVIDIA firmware: the kext reads NVIDIA's signed GM20x files at run time from where the installer put them, checks
each against its pinned SHA-256, and without them runs the display only (see Firmware below). In QEMU, a
collection with the kext boots exactly as without it (TESTPLAN Q1). See [docs/DESIGN.md](docs/DESIGN.md) and
[docs/TESTPLAN.md](docs/TESTPLAN.md) (VFIO passthrough of a GTX 970 first, then the Dell lab). Boot args: `anv=1`
turns the driver on; `anv_stop=probe|create|init|disp|edid`, `anv_timeout=S`, `anv_cfg=`, `anv_dbg=`; `anv_cecopy=0`
(display-pipe frames copied by the CPU), `anv_hwcursor=0` (software cursor), `anv_cursor_premult=0` (cursor image not
premultiplied), `anv_nosleep=1` (no sleep and wake of the card: the framebuffers keep the system from sleeping, as
before Dec 2026).

## Layout

| path | what | licence |
|---|---|---|
| `upstream/linux/` | nouveau's hardware layer (nvkm, nvif, headers) from Linux v6.18.68, byte for byte, MIT files only, no DRM side (`upstream/MANIFEST.tsv`: licence and SHA-256 per file; `upstream/EXCLUDED.tsv`: what was refused and why) | MIT, upstream notices kept |
| `tools/import-nouveau.sh` | the import, with the licence check; `--check` verifies upstream/ | MIT |
| `cleanroom/` | replacements for nouveau headers that carry no licence notice upstream, written from their MIT users only | MIT |
| `compat/` | the Linux kernel API subset nvkm needs, on `src/os/mk.h` | MIT (ported parts: see `compat/THIRD_PARTY.md`) |
| `glue/` | GM20x chip table and the plain-C API the kext calls (`anv_*`; `anv_gpu.h` for the user client) | MIT |
| `src/uapi/AnathemaGPU.h` | the GPU user-client interface shared with NVClean (a copy of its binding header) | MIT |
| `src/kext/flipcopy.*` | display-pipe frames copied by the copy engine: a kernel copy channel, the IOSurface and pipe-surface mappings it caches, the CPU-copy fallback rules (host-tested on the fake) | MIT |
| `src/kext/power.*`, `dispqueue.*`, `dispsleep.*` | system sleep and wake: the GPU core's ordered steps and their rules, the display worker's queue (parked while asleep), each head's sleep and wake (host-tested on the fake with the real glue) | MIT |
| `glue/anv_cta.*` | CTA-861/HDMI from the EDID: HDMI or DVI, TMDS limits, VICs, the AVI InfoFrame and HDMI VSI, the HDA ELD (from the public layouts; no DRM code) | MIT |
| `src/kext/gpu{sync,conn,client}.*` | the user client: NVClean's sync objects (`gpusync`, copied) and user-client logic (`gpuconn`, adapted, host-tested), the IOUserClient around it (`gpuclient`) | MIT (from NVClean) |
| `src/os/mk.h`, `src/kext/{mk,persist,barcheck}.cpp` | NVClean's OS boundary and reset-surviving record, with this driver's names (`driver_id.h`) | MIT (from NVClean) |
| `src/kext/firmware.{c,h}`, `fwfile.cpp` | NVIDIA's firmware for nvkm: the pinned table, embedded (local builds) or runtime files, SHA-256, the degrade (Firmware below) | MIT |
| `tools/firmware.list`, `tools/{fetch,install,embed}-firmware.sh`, `gen-fwpins.sh`, `check-no-firmware.py` | the one pinned list and the tools that read it | MIT |
| `build/` | nvkm as LLVM bitcode, internalised to the `anv_*` API, one Mach-O object; host build for tests | MIT |
| `tests/host/` | unit tests on Linux against a fake register file | MIT |

## Rules for anyone working here

- Only MIT/X11 (or MIT-compatible, e.g. BSD-2-Clause) code. Never copy Linux's GPL code: DRM core, TTM, drm_gpuvm,
  drm_sched, include/linux. Our OS layer replaces them.
- **Never read a file listed in `upstream/EXCLUDED.tsv`**, anywhere (kernel.org, mirrors, memory). Its replacement
  is written from the MIT files that use it.
- No NVIDIA firmware, VBIOS images, register traces of real runs or kext builds in git. Builds we distribute are
  `ANV_NO_FIRMWARE=1` and never contain NVIDIA firmware; only a local build for your own machines may embed it.
- Build on Linux at `nice -n 15`, `-j8` at most.

## Build

```
tools/import-nouveau.sh --check
make -f build/nvkm.mk            # nvkm object for the kext and the host tests
make -f build/nvkm.mk test       # host unit tests
ANV_NO_FIRMWARE=1 ./build.sh     # the kext as we distribute it: no NVIDIA file in it
./build.sh                       # a local build for your own machines, NVIDIA's firmware embedded
tools/fetch-firmware.sh DIR      # NVIDIA's GM20x acr/gr firmware from linux-firmware, SHA-256 checked (build.sh runs it)
```
The kext's IOKit side and bundle step follow NVClean's `build.sh` (MacKernelSDK at a pinned commit,
`anathema-kextld` from `crates/anathema-kc`).

## Firmware

3D and compute (nvkm's gr, booted through acr on the PMU falcon) need NVIDIA's signed GM20x falcon images from
linux-firmware; the display, the copy engines and the user client's memory calls do not. **Builds we distribute never
contain them** (`ANV_NO_FIRMWARE=1`; `build.sh` then refuses a binary with any byte run of a pinned file, and the
bundle has no `LICENCE.nvidia`). The files reach a machine only through the installer, which fetches them there.

- **The list.** `tools/firmware.list` is the one pinned list: linux-firmware tag 20261124 (commit c46910a4), and for
  each of the 45 names nvkm asks for (`nvidia/gm20{0,4,6}/{acr,gr}/*.bin`) the file it comes from, its size and its
  SHA-256, plus `LICENCE.nvidia`. `tools/fetch-firmware.sh`, `tools/install-firmware.sh` and `tools/embed-firmware.sh`
  read it; `tools/gen-fwpins.sh` turns it into the kext's pinned table (names, sizes, hashes only) at build time.
- **Runtime path.** `/private/var/db/anathema-nouveau/firmware/<nvkm name>`, e.g.
  `.../firmware/nvidia/gm204/gr/fecs_inst.bin`: every name an ordinary file (names linux-firmware keeps as links to
  GM200's files are copies, as `fetch-firmware.sh` lays them out), with `LICENCE.nvidia` and
  `LICENCE.nvidia.accepted` next to `nvidia/`. Everything from `anathema-nouveau/` down must belong to root and not be
  writable by group or others; no symbolic link is followed.
- **Loading.** On nvkm's first request for a chip's file (its device constructors, on the start thread, after
  `persist_open`'s bounded wait for the Data volume), the kext loads that chip's whole set once
  (`src/kext/firmware.c`, the vnode calls in `fwfile.cpp`): a local build's embedded copy if it has one that checks,
  else the file from the runtime path, opened without following links, owner and mode checked, refused unread if
  larger than pinned, read into kernel memory of the pinned size and SHA-256 checked (a mismatch is logged with the
  path and both hashes). What was read stays until the driver stops. Registry property `AnathemaNouveauFirmware`
  says what happened.
- **Without it.** If any file of the set is missing or refused, no file of it is given to nvkm: gr is not
  constructed and acr has nothing to boot; the device and the display come up; the user client offers the copy
  class only, `GRAPH_UNITS` is unsupported and a `CHANNEL_ALLOC` on the GR runlist returns
  `kIOReturnUnsupported`. One log line names the file, why, and where the firmware belongs (and that the installer
  puts it there). Nothing is retried until the driver is loaded again; nothing waits beyond the Data volume wait.
- **Installing.** `tools/install-firmware.sh --root /Volumes/Target` (a reference for the installer; not run by the
  build): fetches `LICENCE.nvidia` (pinned), shows it and wants `AGREE` typed (`--accept-license` only for a licence
  the user already accepted; no terminal and no flag: exit 3), fetches the files file by file, checks each, and
  installs them at the runtime path, root:wheel, 0644 files, 0755 directories. `--from DIR` takes an already
  fetched tree; `--no-chown` is for tests as a normal user.
- **Local builds.** `./build.sh` without `ANV_NO_FIRMWARE` fetches and embeds the files (and bundles the licence):
  for the builder's own machines only. Embedded files win over the runtime path; each is checked the same way.
- **Tests.** `tests/host/test_fwload.c` runs the same store code on libc against a temporary directory with our own
  stand-in files: all present, one missing, a wrong hash, an oversize file, bad permissions and links, embedded over
  runtime, no firmware at all, and nvkm on the fake GM204 for each outcome. `ANV_FW_INSTALLED=<root>/private/var/db/
  anathema-nouveau` checks a tree `install-firmware.sh --no-chown` wrote against the real pinned table.
