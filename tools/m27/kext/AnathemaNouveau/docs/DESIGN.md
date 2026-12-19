# AnathemaNouveau: what a Metal-compatible macOS GPU driver has to look like

Phase 1 design for a macOS 27.3 (x86_64) driver built from Linux's nouveau, for NVIDIA cards older than Turing.
First card: GTX 970 (Maxwell, GM204, nouveau chipset nv124). It is a separate kext from NVClean (NVIDIA's RM + GSP,
Turing and later) and shares a macOS layer with NVClean and the virtio-gpu stack (section 9).

Sources, and the label used for each:
- [GPU-CR nn]: `gpu-cleanroom/spec/nn-*.md`, facts about Apple's 27.3 graphics stack (IOAcceleratorFamily2,
  IOPresentment, CoreDisplay, AGDC, IOSurface) under the GPU display-path RE exception. Nothing here comes from new
  reading of Apple binaries.
- [NV-CR nn]: `nv-cleanroom/spec/nn-*.md` (02 BAR1, 03 macOS GPU driver architecture). These are facts-only notes; some
  of their field facts come from a dirty team, so this document is "informed by dirty-team facts" in the sense of hub
  #1320. No code in this driver is written from them; where a design point rests on one, it is marked.
- [NVClean]: `tools/m27/kext/NVClean` on summythq/anathema `agent/nvclean` (4033433) and PR #334.
- [virtio]: the owner's stack, PRs #320-#324 and #329 (AnathemaFB's `hw.h` backends and virtio-gpu, AnathemaVirtGPU,
  AnathemaGA, AnathemaAGDC, tools/m27/metal, docs/gpu-acceleration.md).
- [nouveau]: Linux v6.18.68 `drivers/gpu/drm/nouveau`, nvkm/nvif and their headers only (MIT files only; no DRM side).
- [Mesa]: Mesa 26.3.2 `src/nouveau/vulkan/nvkmd` (MIT), NVK's kernel-driver boundary.
- [IOKit]: Apple's open-source IOGraphics/xnu headers and MacKernelSDK.

Labels H/M/L as in the specs: read directly / strong inference / guess. Anything not settled is **[OPEN]**.

## 0. Conclusions first

1. **Registry shape** (H, [GPU-CR 03, 07, 19]): everything hangs off the GPU's own `IOPCIDevice` (class 0x030000):
   one IOFramebuffer per head as direct children, one IOAccelerator (IOGraphicsAccelerator2) that names
   `AnathemaMetal`, one AppleGraphicsDeviceControl subclass, all under that PCI device, plus our GPU-core service with
   the Vulkan user client. IOPresentment pairs AGDC, accelerator and framebuffers only through that PCI ancestor, and
   the accelerator's display machine only finds framebuffers that are children of that PCI device.
2. **Most of the macOS side already exists and is GPU-neutral.** AnathemaAccel (AnathemaGA + AnathemaAGDC) talks to
   its framebuffer only through a small `callPlatformFunction` contract ("AnathemaFB*" symbols), and AnathemaFB is
   already split into an IOFramebuffer front end and per-hardware backends (`hw.h`: Intel, Bochs, virtio). NVClean
   brings what real cards need and VMs do not: boot-screen hand-over, a start time limit, a record that survives a
   reset, a panic screen, BAR/_CRS/MCFG checks and a clean C boundary (`mk.h`) between foreign driver code and IOKit.
   **The shared layer is those pieces, made into libraries** (section 9). A nouveau driver then supplies a display
   backend, a GPU core and a user client; the Metal path is unchanged.
3. **User interface** (draft; the NVClean team owns the final spec, section 5): our own IOKit user client, defined
   once for both NVIDIA drivers (AnathemaNouveau on nvkm, NVClean on RM), with nouveau's uAPI semantics (BOs,
   VM_INIT/VM_BIND with sparse, EXEC, timeline syncs) but no DRM code behind it, plus IOSurface import, a version and a
   feature query; one Darwin backend for Mesa NVK's `nvkmd` layer drives both. Its sync-object part keeps
   AnathemaVirtGPU's ABI, so AnathemaMetal's MTLSharedEvent code works on every GPU.
4. **Maxwell limits to state up front** ([nouveau], H): GM20x has no FLR, and nouveau cannot reclock GM20x (the PMU
   needs NVIDIA-signed firmware that was never released), so a GTX 970 runs at its boot clocks. Graphics (gr) needs
   NVIDIA's signed ACR/FECS/GPCCS firmware from linux-firmware. Maxwell has no user-mode doorbell, so every
   submission is one kernel call (cheap if done right, section 8).
5. **Licence:** 913 of nouveau's files are MIT and imported as they are. 54 files carry no licence notice (Linux's
   default is GPL-2.0) and are refused; about 35 of them are headers nvkm needs (`nvkm/subdev/mmu/vmm.h`,
   `include/nvif/if*.h`, `include/nvkm/core/oclass.h`, ...). They get clean-room replacements written only from their
   MIT users (section 10.3). Nothing from DRM core, TTM, drm_gpuvm or the scheduler is linked; our OS layer replaces
   them.

## 1. Kexts, services and matching

### 1.1 Registry tree for one GTX 970

```
IOPCIDevice 10de:13c2, class-code 0x030000            (IOPCIFamily)
 |- AnathemaNouveauFB            IOFramebuffer, head 0 (personality, IOMatchCategory IOFramebuffer, score 61000)
 |- AnathemaNouveauFB            heads 1..3, attached by head 0's start (one per head nvkm reports)
 |- AnathemaNouveauGPU           IOService, GPU core: nvkm device, interrupts, power; Vulkan user client (type 0)
 |- AnathemaGA                   IOGraphicsAccelerator2 (IOMatchCategory IOAccelerator): MetalPluginName, display pipes
 |- AnathemaAGDC                 AppleGraphicsDeviceControl (IOMatchCategory AppleGraphicsDeviceControl)
 '- (function 1, 10de:0fbb HDMI audio: AppleHDA / our HDA driver, untouched)
```

- **One kext for the GPU** (`AnathemaNouveau.kext`, bundle `net.summyt.anathema.nouveau`): framebuffers, GPU core,
  nvkm. AnathemaGA and AnathemaAGDC stay in `AnathemaAccel.kext` and gain NVIDIA personalities (pre-Turing ids only;
  NVClean's cards keep theirs). AnathemaAccel already matches by PCI id and finds its framebuffer by registry
  position, so this adds no link dependency between the kexts.
- **Framebuffer personality** (as NVClean, [NVClean] H): `IOProviderClass` IOPCIDevice, `IOPCIMatch`
  `0x000010de&0x0000ffff`, `IOPCIClassMatch` `0x03000000&0xff000000`, `IOMatchCategory` IOFramebuffer,
  `IOProbeScore` 61000, so it outbids IONDRVFramebuffer (score 20000). `probe()` accepts only the chipsets this build
  supports (nvkm's own BOOT_0 decode: GM200 nv120, GM204 nv124, GM206 nv126), checks the class sizes of the running
  kernel and the BARs, and otherwise returns NULL so IONDRV keeps the boot screen. NVClean refuses non-Turing ids
  and this driver refuses Turing and later, so the two never compete for a card.
- **Why the framebuffer is the matching personality and not the GPU core** (H, [GPU-CR 07] "display machine
  discovery"): `IOAccelDisplayMachine::start` walks the accelerator's IOPCIDevice children for IOFramebuffers when the
  accelerator starts, and finds no later ones. Head framebuffers must therefore exist before AnathemaGA starts.
  AnathemaGA's start waits (bounded, 60 s) for the property `AnathemaHeads` on the PCI device, which head 0 sets
  after it has attached all head framebuffers. On a card with no display connected the heads still exist (section
  6.2).
- **Busy until armed** ([NV-CR 03] M, [NVClean] H): head 0 keeps an `adjustBusy(1)` until the native mode is lit or the
  start fails, with a deadline, so WindowServer does not open the boot framebuffer mid-hand-over. NVClean does the
  equivalent by waiting in `enableController`; both work, the shared layer keeps NVClean's (it is tested).
- **Vendor token in class names** (H, [GPU-CR 03 step 3.2, 05]): CoreDisplay derives the vendor from IOFramebuffer
  class names ("Intel", "AMD", "NVDA", "AppleParavirt"). The virtio stack chose the owner-approved byte patch that
  makes "unknown" behave as the integrated GPU. `AnathemaNouveauFB` contains none of the tokens, so it takes the same
  path and needs no NVIDIA-specific CoreDisplay preferences.

### 1.2 The AGDC pairing rule (H, [GPU-CR 19] 5.1-5.3)

IOPresentment walks each AGDC's, IOAccelerator's and framebuffer's IOService-plane ancestors and takes the first whose
`class-code` is 0x030000/0x030001/0x030100/0x030200/0x038000/0x000100 as the "GPU node"; entries with the same node
form one device. So:
- AnathemaAGDC and AnathemaGA must both be under the 970's IOPCIDevice (class 0x030000: on the list).
- AGDC `0x1` answers type 2 (never version 0x10000 with type 1, which means "Intel integrated"); vendor id 0x10DE is
  only logged.
- AGDC `0x980` lists **every head's framebuffer IOService pointer** from +0x3C in a fixed order, connected or not; the
  list position is the stream id and the display-pipe index. The list is read once when the device map is built and
  not on hot-plug, so all heads must be present from the start.
- `0x921` answers the live timing of that head (endpoint size from +0x44/+0x54, pixel clock, blanking; a 0x0 endpoint
  stops every commit, [GPU-CR 14]); `0x711` table 0x10 count >= 1, table 0x40 one IB entry with a non-zero size,
  table 0x02 one gamma entry for plane 0 ([GPU-CR 15] 3.3). `0x3` get = 3, set accepted; `0x5`, `0x2001`, `0x713`
  succeed. AnathemaAGDC already answers exactly this way for virtio-gpu; for NVIDIA it needs the per-head timing from
  the framebuffer (the `AnathemaFBAnnounceMode` contract) instead of one global mode.
- AppleGPUWrangler must be in the kext collection or AGDC `start` waits forever ([GPU-CR 19] 3.7, H). It already is.

## 2. The framebuffer and the IOPresentment display pipe

### 2.1 IOFramebuffer contract (per head)

From [GPU-CR 07, 09], [NV-CR 03 §2] and IOGraphics' own source:
- `getDisplayModes` returns every mode the head can drive (EDID modes the display engine accepts) from the first call;
  modes added later never appear. `IODisplayModeInformation.imageWidth/imageHeight` carry the panel size in mm.
- `getVRAMRange()` non-NULL and mappable: the accelerator is enabled only when one framebuffer has it
  ([GPU-CR 07] H). `getCurrentDisplayMode`, `getPixelInformation` (32 bpp 8-bit or 10-bit; 8 bpp refused) must answer.
- Mode sets go through IOFramebuffer's own path so the family sees WillChange/DidChange pairs; the display pipe becomes
  active only after a DidChange that follows a WillChange ([GPU-CR 07] H).
- `registerForInterruptType('vbl ')` + `setInterruptState`: the framebuffer calls the family's handler at every vertical
  blank **from the display engine's vblank interrupt** (nvkm disp head vblank event), not a timer. The family then
  completes VBL requests and drives transaction completion itself ([GPU-CR 07] §3 H). AnathemaGA's 60 Hz timer is a
  virtio stopgap.
- `registerForInterruptType(kIOFBConnectInterruptType)` remembers a connect change that happened before the handler
  was registered and fires it at registration ([NV-CR 03 §2], IOFramebuffer::open order).
- Cursor: `setCursorState` only records and returns; the hardware cursor update runs asynchronously (nv50 cursor
  channel / immediate channel). Never create a thread or thread call per event ([NV-CR 03 §2] FIELD).
  Implemented (Dec 2026): `kIOHardwareCursorAttribute` is true; `setCursorImage` converts with IOFramebuffer's
  `convertCursorImage` (32-bit, up to 256x256) into one of three per-head buffers, `setCursorState` records; both only
  arm the card's cursor timer (they may come with a spin lock held), whose job applies the newest state on the worker:
  the image into VRAM (two buffers, the engine reads the other) with one core update (917D CONTROL/OFFSET/CONTEXT_DMA
  CURSOR, 32/64/128/256, hot spot 0 because the position given is the image's corner), the position through the head's
  cursor PIO channel (GK104_DISP_CURSOR, no core update, no wait), visibility with a core update. Open until a card:
  the converted data's layout (assumed rows of `cursorWidth` host-order ARGB words) and premultiplication (assumed;
  `anv_cursor_premult=0`); moves wait behind other worker jobs (a frame's copy, a mode set).
- Gamma: keep the last table and re-apply it after every mode set. Implemented (Dec 2026): `setGammaTable` (1 or 3
  channels, 2..1024 entries, 1..16 bits) is resampled to the head's output LUT, 1025 entries in
  INTERPOLATE_1025_UNITY_RANGE (the EVO2 entry format from NVIDIA's open nvkms code, MIT), double-buffered in VRAM,
  identity by default, sent with every mode set by the glue. The display pipe's pre/post gamma tables do not reach the
  framebuffer: AnaScanout v1 carries no gamma, and AnathemaGA advertises one linear plane-0 table and drops the tables
  transactions bring (pixels unchanged). With IOP gamma on (`useIOP_gamma_onIG`, spec 05) CoreDisplay sends its gamma
  that way and not through `setGammaTable`, so a v2 of the contract needs an op for them (pre-gamma -> the head's base
  LUT, post-gamma -> the output LUT); until then `useIOP_gamma_onIG = NO` keeps gamma on `setGammaTable`.
- Every lock a WindowServer thread can wait on is bounded.

### 2.2 IOPresentment pipe (AnathemaGA, unchanged design)

AnathemaGA implements the IOAccelDisplayPipe hooks with runtime vtables ([virtio] `RuntimeVT.h`): `newDisplayPipe`,
`initFramebufferResource` returning an `IOAccelSysMemory::withMemoryDescriptor` over the scan-out memory ([GPU-CR 09]),
`resourceTypeForIOSurface` = 0x80 so IOSurface resources use the surface's own pages ([GPU-CR 13]),
`performTransaction`, `isTransactionComplete`, VBL and transaction interrupts through the family
([GPU-CR 07, 15]). What changes for a real GPU is only behind the framebuffer contract (section 2.3):
- **performTransaction** = flip the head's base/window to the plane-0 IOSurface, ordered after the GPU work that wrote
  it (section 2.4); return 0. **isTransactionComplete** = the flip has been latched (the display engine's
  completion/vblank after the update), then the family's completion runs. With only one live transaction
  ([GPU-CR 15] 2.3) and a flip landing at the next vblank, perform must never block WindowServer's thread: it runs on
  the pipe's work loop, and waits for content in a worker, not in the family lock ([NV-CR 03 §3] FIELD).
- The previously shown surface stays wired (and its GPU mapping alive) until the flip to the next one has completed,
  as Apple's paravirtual display does ([GPU-CR 17] 1.7 H).
- Surfaces are linear and uncompressed or refused (`getPlaneAddressFormat`, `getCompressionTypeOfPlane`,
  [GPU-CR 17] 3a).

### 2.3 The framebuffer contract, generalised

Today AnathemaGA calls AnathemaFB with `callPlatformFunction` and these names: `AnathemaFBScanoutMemory`,
`AnathemaFBPipeShow(frame)`, `AnathemaFBPipeCopy`, `AnathemaFBFlush`, `AnathemaFBPipeDone(seq)`,
`AnathemaFBPipeRelease`, `AnathemaFBHostVisible`, `AnathemaFBAnnounceMode`. The shared layer fixes them as a
versioned C struct (`AnaScanoutOps`, published as an OSData pointer property on each framebuffer with a version
word), so any framebuffer (AnathemaFB virtio/Intel, NVClean, AnathemaNouveau) can sit under the same accelerator:

| op | nouveau implementation |
|---|---|
| `scanoutMemory(head)` | the console/boot surface the head shows when no pipe transaction is live (VRAM, via BAR1) |
| `show(head, frame) -> seq` | map the IOSurface's pages into the display's address space (ctxdma over system memory, or a GPU VA for window channels) and queue a base-channel flip after the content fence; returns a sequence number |
| `done(head, seq)` | the flip has been latched by the display engine |
| `release(head)` | flip back to the console surface (pipe closed, mode change, panic) |
| `announceMode(head)` | WillChange/DidChange around a mode set so the pipe re-activates |
| `timing(head, out)` | live timing for AGDC 0x921 (new; virtio uses one global mode today) |
| `hostVisible` | virtio only (host-visible window); NULL elsewhere |

[OPEN] Whether GM204's nv50-style display can scan out from system memory over PCIe at 4K without underflow. If it
cannot, `show` copies the IOSurface into a VRAM scan-out ring with the copy engine (one GPU copy per frame, still off
the CPU), which is also what NVClean would do on Turing. Section 7 orders the two.

Implemented (Dec 2026): the copy-engine path (`src/kext/flipcopy.{h,cpp}`). A kernel GPU connection per card with one
GM20x copy channel (0xb0b5, the copy runlist) maps the IOSurface's wired pages (system memory, coherent) and the head's
two VRAM pipe surfaces into its own VM; per frame one pitch-linear copy launch (plus constant-0 clears of what a
smaller frame does not cover), the kernel's completion release after it; the worker waits for that value (the user
client's completion thread, woken by the non-stall interrupt; 30 ms at most) and only then flips. IOSurface mappings are
cached by (surface ID, trace ID when known, IOSurface object, descriptor), referenced and wired while cached, dropped
after 1 s unused, when the cache is full, and when the pipe stops presenting; pipe-surface mappings go when pipestate
frees the surface. The CPU copy remains the fallback (10-bit frames, no channel, a dead or stuck channel; up to three
channel restarts 10 s apart; `anv_cecopy=0`).

### 2.4 Content readiness

The family waits for each plane resource's last-write event before perform, but those events are only armed by
IOAccel channels; our Metal work never goes through them, so perform runs at once whether rendering has finished or
not ([GPU-CR 15] 2.2 H/M). The fix belongs in the shared layer: a **surface fence registry** in the GPU core
(`(IOSurface ID, trace ID) -> (sync object, value)` of the last GPU write), set by the user client when a submission
lists an IOSurface-backed BO as written. `show` waits for that point in its worker before flipping. AnathemaVirtGPU
needs the same; it is one mechanism for both.

Implemented (Dec 2026): `src/kext/surffence.{h,cpp}` (the registry, driver-neutral) and the wait in fb.cpp's present
path; the producer call is AnathemaGPU 1.1's SURFACE_WRITE_FENCE (accepted from `docs/proposal-surface-write-fence.md`). Surface lifetimes around
mode changes and flips: `src/kext/pipestate.h`.

## 3. The IOAccelerator and the Metal plugin

From [GPU-CR 03] (H): the IOAccelerator service carries `MetalPluginName` and `MetalPluginClassName`, `IOAccelRevision`
2, `IOAccelDisplayPipeCapabilities` {DisplayPipeSupported, TransactionsSupported}; no `IOServiceCompatibility`, no
`Removable`, no `SafeEjectRequested`; exactly one accelerator with a Metal plugin per GPU. AnathemaGA already
publishes these, gated by `anametal`/`anaiop`. User-client types: 4 (display pipe) is required; 0 (surface) is used by
the legacy path; 1/3/5/6/7/8 may be refused, because AnathemaMetal does not use IOAccelerator command queues
([GPU-CR 03] step 5, M). AnathemaMetal finds its Vulkan ICD in `/Library/Anathema/Vulkan`; for this GPU that is NVK
built for Darwin (section 5.5), and AnathemaMetal needs no change beyond choosing the ICD by the accelerator's PCI
registry entry.

Feature check against what AnathemaMetal turns on (hub #1315): bufferDeviceAddress, timelineSemaphore,
synchronization2, dynamicRendering, vulkanMemoryModel, scalarBlockLayout are Vulkan 1.3 core. shaderInt64, shaderInt16,
8-bit storage, robustBufferAccess are expected on Maxwell. **[OPEN] shaderFloat16**: GM204 has no fast FP16
arithmetic (that came with GM20B/GP100); whether NVK exposes the feature on Maxwell must be checked on the pinned Mesa
revision, and AnathemaMetal must cope if it does not. `VK_EXT_memory_budget` needs live VRAM usage from the kernel
(a GETPARAM, section 5).

## 4. Memory: objects, VM, mapping, IOSurfaces

### 4.1 nvkm pieces ([nouveau], H)
- **fb/ram** (`gm200_fb`, GDDR5 `gk104` ram code): VRAM size and layout, memory kinds (pitch, block-linear,
  compressible), the mm allocator for VRAM.
- **instmem** (`nv50_instmem`): kernel objects in VRAM, reached through the BAR0 PRAMIN window or the BAR2 (BAR3)
  mapping once `bar` is up.
- **bar** (`gm107_bar`): BAR1 (256 MiB on the 970, no Resizable BAR on Maxwell) as a GPU-virtual window for CPU
  access to VRAM; BAR2/BAR3 for instmem.
- **mmu/vmm** (`gm200_mmu`): per-client GPU address spaces, page sizes 4 KiB and 64/128 KiB (big pages), page tables
  in instmem. `nvkm_uvmm` raw mode is what nouveau's VM_BIND drives (`nouveau_uvmm.c` uses `nvif_vmm_raw_*`).

### 4.2 Memory in the user client (section 5 has the whole interface)
- **Memory objects** come from nvkm directly: VRAM from fb's VRAM allocator (`nvkm_ram`/`nvkm_mem` with a kind and
  page size), system memory as wired pages (`mk_dma_alloc` / an IOBufferMemoryDescriptor) wrapped as nvkm host memory
  over their DMA addresses. No GEM, no TTM: there is no eviction; VRAM is allocated or refused.
- **Address spaces**: one nvkm VMM per device context (`nvkm_uvmm` in raw mode: get/put page tables, map, unmap,
  sparse), with the user part of the range managed by the client (as NVK already does) and the kernel part (channel
  memory, semaphores) by us. No drm_gpuvm; the kernel keeps only what it must to tear down and to refuse overlaps.
- **CPU mapping**: `IOConnectMapMemory64` with the memory type = object handle. VRAM through BAR1 (a BAR1 VMM mapping
  made on first map; write-combined, requested **when the memory descriptor is created** [NV-CR 02 §4.2, FIELD]),
  system memory cached. BAR1 is 256 MiB on the 970, so mappings are windowed and evicted LRU and the device reports a
  256 MiB host-visible VRAM heap.
- **IOSurface import**: `BO_FROM_IOSURFACE {surface id}`: the kernel looks the surface up
  (`IOSurfaceRoot::lookupSurface`), checks the caller may use it, prepares `IOSurface::getMemoryDescriptor()` and
  wraps its pages as a system-memory object ([GPU-CR 17] §2, H). Cached per (surface ID, trace ID) and per client,
  released one second after the last use ([GPU-CR 17] 1.4), refused for non-linear or compressed surfaces.
  `BO_FROM_USER {address, size}` covers AnathemaMetal's current host-pointer path, with
  `ANVGPU_BLOB_FROM_MEMORY`'s limits.
- **Export between clients**: `BO_EXPORT` gives a 128-bit token, `BO_IMPORT` takes it in another connection.
  This replaces dma-buf fds in NVK's external-memory paths; IOSurface remains the way surfaces cross processes.

### 4.3 Placement policy (decision, section 7)
Phase A: IOSurfaces stay in system memory (resource type 0x80, [GPU-CR 13]), the GPU renders over PCIe and the display
scans them out (or copies them, 2.3). Phase B: a VRAM device cache (type 0xC0) with a vendor IOAccelVidMemory, only if
measurements show Phase A is the bottleneck; [NV-CR 03 §4.2] lists the traps (VRAM identity across page-off/on, CPU
lock waiting for GPU writes, sleep).

## 5. The user client: one interface for NVClean and AnathemaNouveau

> **Status: draft, input only.** Owner decision (2026-12-18, later the same day): Turing acceleration comes first, and
> the shared user-client interface is owned and finalised by the NVClean (Turing, RM) agent. AnathemaNouveau
> implements whatever spec that team publishes; this section is our input to it, not the interface. Two requirements
> from the owner bind the final version and are in this draft: **timeline sync objects from day one** (64-bit points;
> wait, signal, query; export and import across processes), and **a version number and a feature-query call from the
> first version** (`GETPARAM` ABI_VERSION and FEATURES below, both answered before anything else).

Owner decision (2026-12-18): no Linux DRM layer and no nouveau DRM uAPI ioctls. User space talks to **our own user client**,
defined once and implemented by both NVIDIA drivers: AnathemaNouveau with nvkm underneath (Maxwell and later
pre-Turing), NVClean with NVIDIA's RM underneath (Turing and later). One Darwin backend for Mesa's NVK drives both,
and AnathemaMetal sits on NVK unchanged.

### 5.1 Where NVK's boundary is (Mesa 26.3.2, `src/nouveau/vulkan/nvkmd/nvkmd.h`, MIT)
NVK already hides its kernel driver behind `nvkmd` ("NVK kernel mode driver" abstraction); upstream ships one backend,
`nvkmd/nouveau/`, over the nouveau DRM uAPI and `src/nouveau/winsys`. We add `nvkmd/darwin/`: a copy of
`nvkmd/nouveau` + `winsys` whose kernel calls become our user-client calls (5.2), so NVK above it is untouched. What
the backend must provide:

| nvkmd object / op | meaning | our user-client call |
|---|---|---|
| `nvkmd_pdev`: `dev_info` (`struct nv_device_info`: chipset, device id, engine classes, SM/TPC counts, VRAM and BAR sizes, ...), `kmd_info` (`has_dma_buf`, `has_get_vram_used`, `has_alloc_tiled`, `has_map_fixed`, `has_overmap`, `has_compression`), `bind_align_B`, `sync_types` | the physical device | `DEVICE_INFO`, `CLASS_LIST`, `GETPARAM`; enumeration by IOKit matching instead of `drmDevice` |
| `pdev.get_vram_used` | VK_EXT_memory_budget | `GETPARAM` VRAM_USED |
| `pdev.create_dev`, `dev.destroy` | a logical device | `IOServiceOpen` (type 0) = one connection = one device context with its own VA space |
| `dev.get_gpu_timestamp` | PTIMER | `GETPARAM` PTIMER_TIME |
| `dev.alloc_mem(size, align, flags LOCAL/GART/VRAM/CAN_MAP/SHARED/COHERENT)` | memory | `BO_NEW` |
| `dev.alloc_tiled_mem(..., pte_kind, tile_mode)` | block-linear/compressible memory | `BO_NEW` with kind and tile mode |
| `dev.import_dma_buf(fd)` / `mem.export_dma_buf` | external memory | `BO_IMPORT` / `BO_EXPORT` (128-bit tokens), plus `BO_FROM_IOSURFACE` and `BO_FROM_USER` for VK_EXT_metal_objects / VK_EXT_external_memory_host |
| `mem.map(flags, fixed_addr)`, `unmap`, `overmap` | CPU mapping | `IOConnectMapMemory64(type = handle)`; fixed address and overmap with `kIOMapFixedAddress` / `kIOMapOverwrite` (`has_map_fixed`, `has_overmap`) |
| `mem.sync_to_gpu` / `sync_from_gpu` | non-coherent flushes | user-space cache maintenance; no kernel call on x86 |
| `dev.alloc_va(flags SPARSE/REPLAY/ALLOC_FIXED/GART, pte_kind, size, align, fixed_addr)`, `va.free` | a VA range | user-space allocator over the client range, as `nvkmd_nouveau` does; sparse ranges are a `VM_BIND` MAP with the SPARSE flag |
| `va.bind_mem`, `va.unbind` (immediate) | page tables | `VM_BIND` without RUN_ASYNC |
| `dev.create_ctx(engines COPY/3D/M2MF/COMPUTE/BIND/VDEC)` | a queue | `CHANNEL_ALLOC` with the requested engine classes; binds go to the VM's bind queue |
| `ctx.wait`, `ctx.exec(addr, size, no_prefetch)`, `ctx.bind`, `ctx.signal`, `ctx.flush`, `ctx.sync` | queue operations, batched until flush | one `EXEC` (or async `VM_BIND`) per flush with its waits and signals; `ctx.sync` = wait on the last signalled point |
| `vk_sync` types | binary and timeline semaphores, fences | the timeline sync block (5.3), exposed to NVK as one `vk_sync_type` (timeline, with binary emulated as a timeline, as Mesa's `vk_sync_timeline` does) |

Also outside nvkmd, NVK's physical-device code reads the DRM node and `drmDevice` (PCI ids, render node) and its
WSI uses dma-buf; on Darwin enumeration comes from IOKit and WSI is AnathemaMetal's (IOSurfaces), so those paths are
compiled out. The Venus patches in `tools/m27/virtio3d/mesa` are the model for the size of that change.

### 5.2 The call set: nouveau's uAPI semantics, our IOKit user client (`AnathemaGPU.h`)
Coordinator refinement (2026-12-18): the interface keeps the **semantics** of nouveau's uAPI (`nouveau_drm.h`:
GEM-like buffer objects, VM_INIT/VM_BIND with sparse mappings, EXEC with push buffers, syncobj/timeline fences), so
the Darwin backend is NVK's own `nvkmd/nouveau` + `winsys` with the `drmCommand*`/`drmSyncobj*`/`drmPrime*`/`mmap`
calls swapped for IOConnect calls. It is implemented natively in an IOKit user client with no DRM code behind it,
and it is IOSurface-aware. Structures are ours (plain C, a size word first so they can grow), laid out field for
field like the nouveau ones where one exists, so the backend copies arguments rather than translating them. Handles
are per connection; one connection = one DRM file.

The calls NVK's Linux winsys and `nvkmd/nouveau` make today (Mesa 26.3.2, counted from the source), and ours:

| NVK uses (Linux) | our user-client method | AnathemaNouveau (nvkm) does | NVClean (RM) does |
|---|---|---|---|
| open render node, `drmGetVersion`, `drmGetDeviceFromDevId` | IOKit matching on `AnathemaGPU`-conforming services, `IOServiceOpen` type 0; then `GETPARAM` ABI_VERSION (major.minor; a major change is incompatible) and FEATURES (a bit per optional call or behaviour: tiled alloc, compression, fixed map, overmap, sparse, user submit, IOSurface import, sync export), required first calls | connection = client state (handles, VM, contexts, syncs) | same |
| `DRM_NOUVEAU_NVIF` NEW/MTHD `NV_DEVICE_V0_INFO` (`nv_device_info_v0`) | `DEVICE_INFO` -> struct with the same fields | `nvkm_device` info: chipset, family, platform, RAM size/type, names | RM `NV2080_CTRL_CMD_GPU_GET_*`, `NV0080_CTRL_CMD_GPU_GET_CLASSLIST` |
| `DRM_NOUVEAU_NVIF` SCLASS (engine class list) | `CLASS_LIST` -> `{oclass}[n]` | the oclass list of fifo channels and gr/ce/compute engines | RM class list |
| `DRM_NOUVEAU_GETPARAM`: PCI_DEVICE, GRAPH_UNITS, PTIMER_TIME, VRAM_BAR_SIZE, VRAM_USED, EXEC_PUSH_MAX, HAS_VMA_TILEMODE | `GETPARAM` with the same parameter numbers | PCI ids, gr GPC/TPC counts, PTIMER, BAR1 size, VRAM allocator use, our push limit, tile-mode support | RM GR info, PTIMER, BAR1 size, FB usage |
| `DRM_NOUVEAU_GET_ZCULL_INFO` | `GET_ZCULL_INFO` (same struct) | gr's ZCULL geometry | `NV2080_CTRL_CMD_GR_GET_ZCULL_INFO` |
| `DRM_NOUVEAU_GEM_NEW` (domain VRAM/GART/COHERENT/MAPPABLE/NO_SHARE, tile mode, kind) -> handle, `map_handle` | `BO_NEW` -> handle, map type | VRAM from `nvkm_ram`, or wired system pages as nvkm host memory; kind/tile mode recorded for VM_BIND | `NV01_MEMORY_LOCAL_USER` / system memory allocation |
| `DRM_NOUVEAU_GEM_INFO` (import path) | `BO_INFO` | size, domain, map type | same |
| `drmCloseBufferHandle` (GEM close) | `BO_CLOSE` | object freed when no binding or in-flight job uses it | RM free, deferred the same way |
| `mmap(fd, map_handle)` | `IOConnectMapMemory64(type = handle)` (`kIOMapFixedAddress`, `kIOMapOverwrite` for fixed map/overmap) | VRAM through a BAR1 mapping, WC at descriptor creation; system memory cached | `NV_ESC_RM_MAP_MEMORY` equivalent, BAR1 WC / system cached |
| `DRM_NOUVEAU_GEM_CPU_PREP` (wait for idle, WRITE) | `BO_WAIT` | wait for the BO's last job point | same |
| `drmPrimeHandleToFD` / `drmPrimeFDToHandle` (dma-buf) | `BO_EXPORT` -> 128-bit token / `BO_IMPORT` | token table in the shared kit; same nvkm object in both clients | same, with RM `DUP_OBJECT` |
| (none: no IOSurface on Linux) | `BO_FROM_IOSURFACE {surface id}`, `BO_FROM_USER {addr, size}` | wired IOSurface/user pages as nvkm host memory, cached per surface and trace ID | `NV01_MEMORY_SYSTEM_OS_DESCRIPTOR` over the page list |
| `DRM_NOUVEAU_VM_INIT {kernel_managed_addr, size}` | `VM_INIT` (same fields) | one `nvkm_uvmm` per connection in raw mode; kernel range below `kernel_managed_addr` | `FERMI_VASPACE_A` per connection |
| `DRM_NOUVEAU_VM_BIND` ops MAP/UNMAP, flag SPARSE, `RUN_ASYNC` with wait/signal syncs | `VM_BIND` (same op layout; async binds queue behind their waits on a bind queue and signal when the page tables are written) | raw VMM get/put/map/unmap/sparse; a per-VM bind worker | `NV_ESC_RM_MAP_MEMORY_DMA` / unmap, sparse via RM's sparse VA, same worker |
| `DRM_NOUVEAU_CHANNEL_ALLOC {fb_ctxdma, tt_ctxdma, subchannels...}` / `CHANNEL_FREE` | `CHANNEL_ALLOC` (engine mask + classes) / `CHANNEL_FREE` | nvkm fifo GPFIFO channel (`MAXWELL_CHANNEL_GPFIFO_A`) in the client's VM with gr/ce/compute objects | RM channel group + GPFIFO channel (`TURING_CHANNEL_GPFIFO_A`+) |
| `DRM_NOUVEAU_EXEC {channel, push[] (va, size, NO_PREFETCH), wait[], sig[]}` | `EXEC` (same layout) + optional `written_iosurfaces[]` | waits: same-device timelines as GPU semaphore acquires, others in a worker; GPFIFO entries + GP_PUT in system-memory USERD; completion by semaphore release + non-stall interrupt; signals the syncs | same; on Turing+ optionally user submit through the usermode doorbell (`USER_SUBMIT_MAP`, a capability bit) |
| `DRM_NOUVEAU_GEM_PUSHBUF` (pre-VM_BIND fallback) | not offered | - | - |
| `drmSyncobjCreate/Destroy/Wait` (via `vk_drm_syncobj`: also timeline wait/signal/query/transfer/reset) | the sync block at 0x100+: AnathemaVirtGPU's `anvgpu_sync_*` calls (create, destroy, signal, query, reset, wait any/all with timeout, export/import tokens); binary syncobjs are timelines used at point 1 | shared kit; a point bound to a channel's completion value resolves from the fence interrupt | same, from RM non-stall events |
| `drmSyncobj` fd export/import (sync_file) | sync `EXPORT`/`IMPORT` tokens | shared kit | same |

`vk_drm_syncobj` becomes a `vk_sync_type` over the sync block (Mesa's `vk_sync` interface is the boundary). The rest
of NVK, and AnathemaMetal (whose `sync.mm` already uses these sync calls for MTLSharedEvent), is unchanged.

### 5.3 Behaviour both drivers must give
- **Per-connection state**: handles, contexts, VA reservations and syncs belong to one connection and are destroyed
  when it closes or its task dies; work in flight completes (or is killed on device loss) before memory is freed.
- **Access**: root, WindowServer's user and the console user ([virtio] policy).
- **Sync objects** are 64-bit timelines; a point can be bound to a context's completion value; waits sleep on the
  completion interrupt after a short spin (about 20 µs, [NV-CR 03 §5.4] FIELD), never poll. Exported syncs are
  MTLSharedEvent across processes.
- **Waits inside EXEC and async VM_BIND** on another context of the same device become GPU semaphore acquires; anything else is
  resolved in a kernel worker before the pushes are released to the GPU (the submitting thread does not block).
- **Errors** go to the owning connection only.
- **No device-wide lock** on the submit path ([NV-CR 03 §5.4] FIELD: one lock around every call cost WindowServer 80%
  of its main thread).

### 5.4 What is shared and what each driver supplies
The table above has both backends side by side. The shared part (S4, section 9) is everything that is not in the
last two columns: selector dispatch, argument copying, handle tables, lifetime, access policy, tokens, IOSurface
lookup/wiring/cache, sync objects and waiters, the VM_BIND and EXEC job queues, the surface fence registry. Each driver
supplies a small vtable: `device_info`, `getparam`, `bo_alloc`/`bo_free`/`bo_map_memory`, `vm_create`, `vm_map`,
`vm_unmap`, `vm_sparse`, `channel_create`/`destroy`, `push` (append GPFIFO entries, kick), `completed` (read a
channel's completion value), `zcull_info`.

## 6. Sleep/wake, hot-plug, panic screen

### 6.1 Sleep and wake

Implemented (Dec 2026, host-tested on the fake only; `src/kext/power.{h,cpp}`, `dispqueue.*`, `dispsleep.*`,
`gpuconn.cpp`'s gate, `glue/anv.c`). Boot-arg `anv_nosleep=1` keeps the old behaviour (no power handling of the card,
the framebuffers' power states carry `kIOPMPreventSystemSleep`); so does a card whose start left nvkm down.

**Power tree.** AnathemaNouveauGPU joins the PM tree as a child of the card's IOPCIDevice with two states (0 off, 1 on,
`kIOPMPowerOn | kIOPMDeviceUsable`). Nothing lowers it but a system sleep (no idle timer). Its `setPowerState` runs the
steps below synchronously on the PM thread, each bounded. The framebuffers are the IOPCIDevice's children as well, in no
order against the GPU core, so the GPU core does the display's part itself through the display worker; a framebuffer's
own power changes (IOFramebuffer calls `setAttribute(kIOPowerAttribute)`) only call `handleEvent(kIOFBNotifyWillPowerOff /
DidPowerOn)` as IOFramebuffer.h asks, and the power-on after a sleep first waits (25 s at most) for the GPU core's wake,
so that what IOFramebuffer and the accelerator read next (mode, aperture, AGDC 0x921) is the relit head.

**Sleep, in order** (power.h): (1) *tell*: new display-pipe frames are declined (the accelerator copies them into the
console surface). (2) *pipe*: the display worker's sleep job, queued behind whatever it has (a mode set already queued or
running finishes first): per head a flip in flight gets 50 ms to latch, then `PipeState::sleep` counts every frame
handed over as done and releases it (IOSurface reference, fence snapshot; the accelerator's transactions complete), the
pipe surfaces retire and are freed, the head is turned off (`anv_disp_off`) and its mode and output recorded; the
console surface, the one before it and whatever the family holds stay (nothing it may map is freed). The worker then
parks: later jobs (a mode set, hot-plug, cursor) wait for the wake. (3) *gate*: the user client's device gate closes
(gpuconn.h): calls that would reach nvkm or the GPU wait for the wake (30 s at most, then `kIOReturnNotReady`, nothing
done); sync-object calls, BO_INFO, CPU_PREP, SURFACE_WRITE_FENCE and the first GETPARAMs go on; calls inside get 5 s to
finish, then work still out on any channel gets 2 s; channels still busy are killed (lost). (4) *copy*: the display's
kernel copy channel (flipcopy.h) waits for its last copy and is freed with its mappings. (5) *nvkm*:
`anv_device_fini(dev, 1)`: the display client goes (heads off the orderly way; surfaces, gamma tables and cursor images
stay), every GPU connection's nvkm object tree is suspended (nouveau's client suspend: channels blocked, preempted, off
their runlists; nothing freed), the non-stall event released, then nvkm's suspend (instance memory, i.e. page tables,
instance blocks, USERD, gr contexts, the WPR, copied to system memory); 64 random bytes are written to a page of VRAM
first (the canary). (6) *pci*: interrupt source off, `saveDeviceState`.

**Wake**: (1) *pciback*: `restoreDeviceState`, memory and bus mastering on, interrupts on. (2) *nvkmback*:
`anv_device_init`: nvkm's init; gm200 devinit finds PMC 0x02240c bit 1 clear on a card that lost power and POSTs it
with the VBIOS's DEVINIT program on the PMU (`devinit/gm200.c`); instance memory loaded back; secure boot again (ACR on
the PMU loads FECS/GPCCS) from the images nvkm kept since its constructors: **no firmware request and no disk read at
wake** (host-tested: zero requests); then every GPU connection's objects initialised again (channels back on their
runlists unless killed) and the non-stall interrupt re-enabled; the canary read back. (3) *gateback*: the gate opens;
what is lost is reported (below). (4) *relight*: the worker's wake job (a front job on the parked queue): every head
that was lit is lit again at its recorded mode on its console surface, cleared first through BAR1 if VRAM lost its
contents; `anv_disp_modeset` sends the head's gamma LUT and cursor again (the glue keeps both across the display
client's rebuild); a head that does not light goes offline and fires its connect interrupt; the queue unparks; every
output is looked at once (a display unplugged while asleep), recorded cursor/gamma calls run. The AGDC's 0x921 answers
the head's live timing, which is the restored mode (`ds_timing`; spec 19 §9 needs it non-zero by the time WindowServer
handles the wake). (5) instead of relight, if nvkm did not come back: *dark*: no display call any more; every lit head
goes offline for macOS (placeholder mode and aperture) with its connect interrupt; the system stays up; the GPU core
drops `AnathemaGPUInterface`; the record says why.

**What survives, and what is reported lost** (AnathemaGPU 1.1 has no eviction and no "contents lost" signal other than
`kIOReturnNoDevice` = `VK_ERROR_DEVICE_LOST`, scoped to a connection; §5 of GPU-INTERFACE.md):
- always: VMs and their page tables (instance memory), handles, sync objects, system-memory BOs (GART, IOSurface and
  user imports stay wired where they were), BAR1 mappings;
- a channel idle at the gate, or done within the 2 s drain: restored by nvkm, EXEC goes on;
- a channel still busy after the drain: killed before the suspend (nvkm's own recovery path, `nvkm_chan_error`), its bound
  sync points signalled as a dead channel's, its next EXEC `kIOReturnNoDevice`; the connection itself goes on;
- VRAM contents: kept if the canary is intact (the card kept power: D3hot, a VFIO guest's sleep); otherwise (S3 cuts the
  slot's power on real machines) **every connection holding a VRAM BO, its own or imported, is lost**: its channels
  killed, CHANNEL_ALLOC and EXEC `kIOReturnNoDevice` from then on, everything else still answers so it can close what it
  has. Why: Linux keeps VRAM by moving every buffer to system memory first (TTM); this interface has no eviction, and
  copying all of VRAM out at sleep needs that much wired memory and seconds of copy-engine time. Losing the device only
  for the connections whose memory was in VRAM keeps the others (system memory only) running. A VRAM save (copy-engine
  copies of VRAM BOs into pageable memory, a feature bit) can come later without breaking this;
- a wake that failed: every connection lost; calls that would reach the GPU `kIOReturnNoDevice`; new connections
  `kIOReturnNotReady` (no `AnathemaGPUInterface` any more).
User space must therefore handle `VK_ERROR_DEVICE_LOST` after a sleep (NVK and AnathemaMetal: recreate the device).

**Failure rules** (power.h): if the worker does not reach its sleep job in 5 s, or calls are still inside the gate after
5 s, nvkm is not suspended (an nvkm call may be running), and at the wake nvkm's state is trusted only if the card is
still POSTed (it kept power); else the wake fails. nvkm refusing the suspend: the same. Every step is bounded by its own
waits; a step over its budget is logged. The report of each sleep and wake (steps, ms, heads, channels drained/killed,
connections lost, VRAM, POST, why) goes to the log, the trace, `AnathemaNouveauLastSleep`/`LastWake` and the record's
`power:` section (written by a thread a few seconds after the wake, after a bounded wait for the Data volume: no file is
written during the sleep or the wake).

**IOFramebuffer's notifications.** IOFramebuffer delivers WillSleep and DidWake to its notifiers itself; the head does
not send them again. The accelerator family destroys its framebuffer resource in its WillSleep(false) handling and
counts WillSleep(false) as a mode change in progress until DidWake(false), where it builds the resource again from the
relit console surface ([GPU-CR 07] §1, [GPU-CR 09] §§2-3); the head's own notifier treats that pair like WillChange/
DidChange for the surfaces' lifetimes (pipestate.h). Which phase IOFramebuffer sends first, and that it sends them at all
for this framebuffer, only a card can show: the head logs the counts it saw (false/true phases) at DidWake(false).

### 6.1a HDMI and audio

Implemented (Dec 2026, host-tested on the fake; `glue/anv_cta.{h,c}`, `glue/anv_disp.c`), from the public CTA-861 /
HDMI 1.4b / HDMI 2.0 / HDA ELD layouts (no DRM helper code):
- **HDMI or DVI** by the sink's EDID: a TMDS sink with the HDMI VSDB is driven in HDMI mode, else as DVI (165 MHz, no
  InfoFrame, no audio), whatever the connector. Limits: DVI 165 MHz; HDMI 340 MHz or the VSDB's Max_TMDS_Clock; an
  HDMI 2.0 sink whose HF-VSDB has SCDC_Present up to its Max_TMDS_Character_Rate, at most 600 MHz on an HDMI connector
  (GM20x HDMI 2.0); a non-HDMI connector stays at 165 MHz.
- **Order on a mode set** (after the SOR is acquired, before the core update, so nvkm's supervisor picks the TMDS clock
  divider from `tmds.high_speed`): SCDC over the DDC bus when the sink has it (Source_Version 1; TMDS_Config 3 =
  scrambling + 1/40 clock ratio above 340 MHz, 0 below; below 340 MHz never scrambled), nvkm's HDMI control
  (`NVIF_OUTP_V0_HDMI`: HDMI_CTRL with max_ac_packet = (h_blank - 56 - 18) / 32, rekey 56, gm200's SOR scrambling bits),
  the AVI InfoFrame and the HDMI VSI (`NVIF_OUTP_V0_INFOFRAME`). After the head lights, Scrambling_Status is read once
  and logged if not set.
- **AVI InfoFrame**: RGB 4:4:4, the VIC from the mode's timing (0 when the VSI carries it), picture aspect from the VIC,
  active format = picture, IT content / graphics (our choice: a desktop), no scan or bar data, colorimetry "no data"
  (RGB in its default colour space; the Colorimetry Data Block is parsed but nothing here sends BT.2020 or opRGB),
  quantization range full when the VCDB has QS, else the default; a CE format (VIC > 1) to a sink without QS then
  expects limited range, which the head's output LUT produces (16-235).
- **HDMI VSI** (HDMI_VIC) only for the four HDMI 1.4b 4K formats (VIC 93/94/95/98) to a sink without the HF-VSDB, with
  AVI VIC 0; HDMI 2.0 sinks get the CTA VIC (e.g. 97 for 3840x2160 60 Hz) and no VSI.
- **Audio** (HDMI in HDMI mode, and DP): the SOR is acquired with HDA when the sink has audio (basic audio or SADs);
  once lit, the ELD (version 2: monitor name, up to 16 SADs that fit in 96 bytes, speaker allocation, manufacturer and
  product, port id = the DCB index + 1, audio sync delay from the VSDB's latencies, HDMI or DP connection type) goes to
  nvkm (`NVIF_OUTP_V0_HDA_ELD`: gf119's HDA pin present + ELD valid in 0x10ec10, the ELD bytes through 0x10ec00; DP:
  `dp->audio` on). Turning a head off (unplug, mode set, sleep) withdraws the ELD (pin not present) before HDMI off and
  the SOR's release. The kext also offers the modes a sink lists only by VIC (edid.cpp).
- **What the macOS HDA side needs** (out of scope here; for the HDA driver of function 1, 10de:0fbb): the codec's pin
  sense / ELD-valid bits follow 0x10ec10 (unsolicited responses on change); it reads the ELD through the HDA ELD verbs;
  it must program the converter (channel count, stream format), the pin's HDMI/DP DIP for the **audio InfoFrame**
  (nvkm has no audio InfoFrame call: on NVIDIA HDMI codecs the codec's DIP sends it), and the channel mapping; one codec
  pin per head (gf119 device entry = head). Nothing in AppleHDA is known to drive NVIDIA HDMI codecs on this system yet.

### 6.2 Hot-plug
nvkm's connector events (HPD/IRQ via `uconn`) go to the head's framebuffer: mark offline on unplug (cached EDID no
longer reported), re-read EDID on plug, relight, and fire the connect interrupt; CoreDisplay then refreshes
capabilities and re-asks 0x921/0x711 ([GPU-CR 19] §8 H). The framebuffer list never changes after start.

### 6.3 Panic screen
Shared with NVClean ([NVClean] `panic.cpp`, H): an `IOPlatformPanicAction` service that runs first, draws the
panic log with the kernel's font into mappings made beforehand, and holds the restart; a second one runs last and
restarts with CF9=E so the next boot's record knows. The driver hook for nouveau: the head may be showing a client
IOSurface, so the hook (a) draws into the kernel-mapped console surface in VRAM and (b) writes one prepared
base-channel update into the channel's push buffer and polls GET for up to 50 ms with interrupts off. If the flip does
not land, the text is still in the record.

## 7. What must be fast (in order of effect)

1. **No device-wide lock** in the user client; nvkm has per-subdev locks, our tables are per connection.
2. **EXEC is the submit path** on Maxwell (no usermode doorbell before Volta): one IOConnect struct call per
   `nvkmd_ctx_flush`, no allocation, no logging, GPFIFO/USERD in system memory, cross-context waits as GPU semaphore
   acquires, other waits resolved in a worker. Turing+ under NVClean can skip the kernel with user submit.
3. **Waits sleep on interrupts** after a short spin; no polling.
4. **WC mappings requested at descriptor creation** for BAR1; cached for GART.
5. **Cached IOSurface imports** (per surface and trace ID); no per-frame wiring.
6. **Flips off WindowServer's thread**, one in flight, ordered behind the content fence, previous surface held until
   the next flip lands.
7. **Copy engine for clears and copies**, never the CPU through BAR1 ([NV-CR 02 §7]).
8. **Sub-allocation of small objects** in NVK (it already does) and few kernel objects per resource.
9. **Rate-limited logging** on every per-allocation and per-frame path.
10. Known slow and not fixable here: GM20x stays at boot clocks under nouveau.

## 8. Mapping nouveau onto the macOS layer

| nouveau piece | role on macOS | Linux services it needs (our OS layer provides) |
|---|---|---|
| nvkm core (`object`, `client`, `engine`, `subdev`, `event`, `memory`, `mm`, `gpuobj`, `firmware`, `intr`, `option`, `oproxy`, `ioctl`, `ramht`) | as is | kmalloc/kzalloc/kfree, mutex, spinlock (sleeping), rwsem, kref/refcount, atomics, list/hlist, rbtree, idr, bitops/bitmap, printk/dev_*, snprintf, `request_firmware` |
| device: chip table, `device/pci.c`, `device/user.c`, `ctrl.c` | our GM20x-only chip table and our own PCI front end (no `struct pci_dev` emulation unless cheaper) | ioremap of BAR0/1/3, PCI config, MSI enable, `pci_resource_*` |
| subdev bios, devinit (gm200), bus, mc, privring, fuse, gpio, i2c (gm200, AUX), timer, top, pci (gk104), ltc, therm/volt/iccsense (read-only), pmu (gm200: the falcon only) | as is. A card the firmware did not POST (a secondary card, a VFIO guest) is POSTed by gm200 devinit, which loads the VBIOS's own devinit ucode into the PMU falcon (`devinit/gm200.c` `pmu_load`), so the pmu subdev is needed even without PMU firmware | delays, `ktime`, I2C adapter and bit-banging API (nvkm i2c registers its own adapters), ACPI _ROM/_DSM (stubs: desktop cards read the VBIOS from PRAMIN/PROM) |
| fb/ram (gm200 + gk104 GDDR5), instmem (nv50), bar (gm107), mmu/vmm (gm200) | as is | DMA-coherent allocations, page lists with DMA addresses (`mk_dma_*`), ioremap WC, memory barriers |
| disp (gm200 = nv50-style: `GM200_DISP_CORE_CHANNEL_DMA`, `GK110_DISP_BASE_CHANNEL_DMA`, overlay and cursor channels; SOR/DP/HDMI outputs) | nvkm engine as is; the **mode-set client** is ours: what `dispnv50` does (core/head/base/curs/sor programming via `nvif` objects and push buffers) without DRM atomic state, written against nvif and the MIT `nvhw` class headers, with `dispnv50` as reference | nvkm events, workqueues for DP link training, vblank interrupt routing |
| nvif (client side of the object interface) | as is, talking to nvkm directly (no ioctl hop) | none beyond the above |
| acr (gm200) + gr (gm200: FECS/GPCCS through ACR), ce, fifo (gm200 GPFIFO, runlists), sw, dma | milestone 3 | `request_firmware` from the kext (NVIDIA's signed firmware, hash-pinned, never committed: read at run time from where the installer put it, or embedded in a local build; README "Firmware"); falcon DMA memory |
| the user interface | our user client (section 5) over nvkm objects; nothing from the DRM side of nouveau (`nouveau_*.c`, `dispnv50`, `nouveau_drm.h`) is imported or emulated | per-connection handle tables, wired page lists, a per-context job queue and completion interrupts, all in our OS layer |
| `nouveau_drm.c`, `nouveau_display.c`, `nouveau_connector.c`, fbcon, backlight, hwmon, debugfs, ACPI/optimus, SVM | not ported | - |

The OS layer under nvkm is `compat/` (a Linux-API shim written for this driver, MIT; FreeBSD's BSD-2-Clause LinuxKPI
where something is ported) on top of `mk.h`, NVClean's C boundary. nvkm is compiled with only compat, our clean-room
headers and nouveau's own includes, as LLVM bitcode, linked, internalised to the `anv_*` entry points and lowered to
one Mach-O object, the way NVClean keeps NVIDIA's symbols out of the kernel's namespace.

## 9. The shared macOS layer: proposed split

| layer | contents | comes from | used by |
|---|---|---|---|
| **S0 OS boundary** | `mk.h`/`mk.cpp`: logging, boot args, allocation, DMA memory with cache modes, physical and page mappings, time and delays, threads, mutexes/rwlocks/sleep-wakeup, timers, PCI config, port I/O, boot screen geometry | NVClean `src/mk.h`, `src/kext/mk.cpp` | NVClean, AnathemaNouveau (under compat), AnathemaFB's backends where useful |
| **S1 boot safety** | the record that survives a reset (`persist.cpp`, trace ring, sync writes), unfinished-start counter, start time limit, boot-screen hold/hand-over and console move (`mk_screen_*`), panic screen (`panic.cpp`) with a driver hook, BAR/_CRS/MCFG checks (`nvc_check_device` made generic), class-size checks, reset-reason note | NVClean `persist.cpp`, `panic.cpp`, `gpu.cpp`, `fb.cpp` | every real-hardware GPU driver |
| **S2 display front end** | an IOFramebuffer base: mode list from EDID (`edid.cpp`), timing info, DDC, connection attributes, connect interrupt with remembered events, VBL interrupt registration and delivery, cursor queueing, gamma keep/re-apply, power and sleep notifications, 'wsrv', console ownership; driven by a per-head backend table (generalised `hw.h` `FBHW`) | AnathemaFB.cpp, hw.h, edid.cpp; NVCleanFB's hand-over | AnathemaFB backends (virtio, Intel, Bochs), NVClean, AnathemaNouveau |
| **S3 accelerator and presentation** | AnathemaGA (IOGraphicsAccelerator2 via runtime vtables, display pipe, resource type 0x80, transactions), AnathemaAGDC, the `AnaScanoutOps` framebuffer contract (2.3), the surface fence registry (2.4) | AnathemaAccel (AnathemaGA.cpp, AGDC.h, RuntimeVT.h) | all of the above; needs its globals (`gGA`, `gScanouts[8]`, the VBL timer) moved into per-accelerator state for multi-GPU |
| **S4 GPU user-client kit** | the section 5 interface (`AnathemaGPU.h`) minus the per-driver vtable: selector dispatch, per-connection handle tables and task-death teardown, access policy, limits, timeline sync objects with export/import tokens (the `anvgpu_sync_*` ABI), memory tokens, IOSurface and user-memory import (wiring, trace-ID cache, 1 s idle collector), waiters, the surface fence registry | virtgpu3d.cpp (syncs, tokens, blob-from-memory, policy) | AnathemaNouveau, NVClean (RM vtable), AnathemaVirtGPU for the sync block |

Driver-specific, not shared: NVClean's RM/GSP/NVKMS OS layer (`src/nvos`), AnathemaNouveau's compat + nvkm + display
client and the nvkm side of the user client, AnathemaFB's hardware backends, AnathemaVirtGPU's virtio command paths.

**Packaging.** Step 1: source-level sharing (`tools/m27/kext/gpu-common/`, compiled into each kext). OSMetaClass
names must be unique across the kext collection, so shared C++ classes take a per-kext prefix from a build macro; the
C parts need nothing (each kext is linked separately). Step 2, once two real-hardware drivers use it: a library kext
(`net.summyt.anathema.gpufamily`) the drivers list in `OSBundleLibraries`, which needs anathema-kc to link non-Apple
library kexts [OPEN: check `crates/anathema-kc`]. AnathemaAccel stays one kext matching every supported GPU.

**Provenance.** S0/S1 are NVClean's code (MIT; its rule is that people who read NullMoth's source don't write it).
The agents on this driver have not read NullMoth. This document cites [NV-CR] notes, which include dirty-team field
facts; the shared code itself should be moved, not rewritten from those notes, and m1guelkx decides whether NVClean
takes code from this effort (as with PR #334).

## 10. Port plan

### 10.1 Milestones
1. **Device init and display** (this phase): match GM20x, map BARs, nvkm device with core, bios, devinit, bus, mc,
   privring, fuse, gpio, i2c, timer, top, pci, ltc, pmu (for POST), fb, instmem, mmu, bar, disp, dma; read EDID through nvkm i2c/AUX;
   light the preferred mode with our mode-set client on a VRAM surface; publish it as a framebuffer the way NVClean
   does (boot-screen hand-over, time limit, record, panic screen).
2. **Full display**: every head, mode list and mode changes, hot-plug, cursor, gamma, vblank interrupts, the
   AnaScanoutOps contract and AnathemaGA/AGDC personalities, IOPresentment flips (Metal compositing still on CPU
   Vulkan/lavapipe until 3).
3. **3D**: ACR + gr with NVIDIA's signed gm204 firmware (`nvidia/gm204/acr/*`, `nvidia/gm204/gr/*` from
   linux-firmware, SHA-256 pinned, never committed; fetched by the installer on the user's machine and read at run
   time, or embedded in a local build), fifo, ce, sw; the shared user client
   (section 5, `AnathemaGPU.h`, agreed with NVClean's maintainers first); the `nvkmd/darwin` backend for NVK;
   AnathemaMetal on it.
4. Sleep/wake (6.1, host-tested), HDMI InfoFrames/SCDC/audio (6.1a, host-tested), then other Maxwell/Pascal/Volta
   chipsets (Pascal and Volta need their own signed firmware; Kepler needs none for gr).

### 10.2 Build
Linux only (no Mac, no external CI): nvkm and compat as bitcode -> internalised Mach-O object (`build/nvkm.mk`);
IOKit side with clang against MacKernelSDK (pinned, as NVClean); `anathema-kextld` links the kext. Host unit tests
build the same nvkm sources for Linux user space against a fake register file.

### 10.3 Licence handling
- `tools/import-nouveau.sh` copies only files whose own header says MIT (SPDX or the permission text) and records each
  file's licence and SHA-256 in `upstream/MANIFEST.tsv`; the rest go to `upstream/EXCLUDED.tsv` with the reason. Its
  licence check reads the first 4000 bytes and never shows content.
- The 54 refused files are 53 with no licence notice and one with GPL text (`nvkm/engine/sec/fuc/g98.fuc0s`, G98 only).
  nouveau's `Kconfig` (GPL-2.0-only) and `nouveau_ttm.c` (GPL-2.0 OR MIT) are outside the imported paths.
- Clean-room rule for the refused headers: nobody on this driver reads them. Replacements are written from how the
  imported MIT files use them, and each says so. A cheaper fix would be upstream SPDX tags on those files (most are
  Red Hat's, from the same author as the MIT files around them); worth asking the nouveau maintainers, but we don't
  wait for it.
