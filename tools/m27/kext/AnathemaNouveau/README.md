# AnathemaNouveau

A macOS 27.3 (x86_64) driver for NVIDIA cards older than Turing, built from Linux's nouveau (nvkm), for Anathema.
First card: GTX 970 (Maxwell, GM204). Separate from NVClean, which runs NVIDIA's own resource manager on Turing and
later. The end goal is a Metal-capable driver: AnathemaMetal on Mesa's NVK, through our own user client (shared with
NVClean) and a Darwin backend for NVK. Only nvkm, nouveau's hardware layer, is ported; nothing of Linux's DRM layer.

**Status (18 Dec 2026): nothing has run on a card; no card is fitted anywhere yet.** On the host, nvkm's device init
for GM204, our display client and the GPU user client (AnathemaGPU 1.0: buffer objects, VM_BIND with sparse ranges,
copy-engine channels and EXEC, timeline syncs) and gr with secure boot (acr on the PMU falcon loading FECS/GPCCS,
the 3D and compute classes, GR channels) run against a fake register file, a synthetic VBIOS and stand-in firmware of
our own (128 tests; what the fake falcons model is in `tests/host/fakefalcon.c`). The kext embeds NVIDIA's signed
GM20x firmware fetched at build time (`tools/fetch-firmware.sh`, SHA-256 pinned, never committed; licence:
THIRD_PARTY.md at the repository root). In QEMU, a
collection with the kext boots exactly as without it (TESTPLAN Q1). See [docs/DESIGN.md](docs/DESIGN.md) and
[docs/TESTPLAN.md](docs/TESTPLAN.md) (VFIO passthrough of a GTX 970 first, then the Dell lab). Boot args: `anv=1`
turns the driver on; `anv_stop=probe|create|init|disp|edid`, `anv_timeout=S`, `anv_cfg=`, `anv_dbg=`.

## Layout

| path | what | licence |
|---|---|---|
| `upstream/linux/` | nouveau's hardware layer (nvkm, nvif, headers) from Linux v6.18.68, byte for byte, MIT files only, no DRM side (`upstream/MANIFEST.tsv`: licence and SHA-256 per file; `upstream/EXCLUDED.tsv`: what was refused and why) | MIT, upstream notices kept |
| `tools/import-nouveau.sh` | the import, with the licence check; `--check` verifies upstream/ | MIT |
| `cleanroom/` | replacements for nouveau headers that carry no licence notice upstream, written from their MIT users only | MIT |
| `compat/` | the Linux kernel API subset nvkm needs, on `src/os/mk.h` | MIT (ported parts: see `compat/THIRD_PARTY.md`) |
| `glue/` | GM20x chip table and the plain-C API the kext calls (`anv_*`; `anv_gpu.h` for the user client) | MIT |
| `src/uapi/AnathemaGPU.h` | the GPU user-client interface shared with NVClean (a copy of its binding header) | MIT |
| `src/kext/gpu{sync,conn,client}.*` | the user client: NVClean's sync objects (`gpusync`, copied) and user-client logic (`gpuconn`, adapted, host-tested), the IOUserClient around it (`gpuclient`) | MIT (from NVClean) |
| `src/os/mk.h`, `src/kext/{mk,persist,barcheck}.cpp` | NVClean's OS boundary and reset-surviving record, with this driver's names (`driver_id.h`) | MIT (from NVClean) |
| `build/` | nvkm as LLVM bitcode, internalised to the `anv_*` API, one Mach-O object; host build for tests | MIT |
| `tests/host/` | unit tests on Linux against a fake register file | MIT |

## Rules for anyone working here

- Only MIT/X11 (or MIT-compatible, e.g. BSD-2-Clause) code. Never copy Linux's GPL code: DRM core, TTM, drm_gpuvm,
  drm_sched, include/linux. Our OS layer replaces them.
- **Never read a file listed in `upstream/EXCLUDED.tsv`**, anywhere (kernel.org, mirrors, memory). Its replacement
  is written from the MIT files that use it.
- No NVIDIA firmware, VBIOS images, register traces of real runs or kext builds in git. Signed firmware for 3D is
  fetched at build time and pinned by SHA-256.
- Build on Linux at `nice -n 15`, `-j8` at most.

## Build

```
tools/import-nouveau.sh --check
make -f build/nvkm.mk            # nvkm object for the kext and the host tests
make -f build/nvkm.mk test       # host unit tests
tools/fetch-firmware.sh DIR      # NVIDIA's GM20x acr/gr firmware from linux-firmware, SHA-256 checked (build.sh runs it)
```
The kext's IOKit side and bundle step follow NVClean's `build.sh` (MacKernelSDK at a pinned commit,
`anathema-kextld` from `crates/anathema-kc`).
