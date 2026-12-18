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
- [nouveau]: Linux v6.18.68 `drivers/gpu/drm/nouveau` and `include/uapi/drm/nouveau_drm.h` (MIT files only).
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
3. **User interface:** a nouveau-shaped uAPI (`nouveau_drm.h` structures carried over IOConnect, plus a small
   DRM-core subset: GEM handles, mmap, timeline sync objects, export/import) so that stock Mesa NVK needs only a
   Darwin winsys shim, the same way Venus needed only `vn_renderer_anathema.c`. The sync-object part keeps
   AnathemaVirtGPU's ABI, so the Metal layer's MTLSharedEvent code works on both (section 5).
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
- Gamma: keep the last table and re-apply it after every mode set.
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

### 2.4 Content readiness

The family waits for each plane resource's last-write event before perform, but those events are only armed by
IOAccel channels; our Metal work never goes through them, so perform runs at once whether rendering has finished or
not ([GPU-CR 15] 2.2 H/M). The fix belongs in the shared layer: a **surface fence registry** in the GPU core
(`(IOSurface ID, trace ID) -> (sync object, value)` of the last GPU write), set by the user client when a submission
lists an IOSurface-backed BO as written. `show` waits for that point in its worker before flipping. AnathemaVirtGPU
needs the same; it is one mechanism for both.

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

### 4.2 What the user client offers (nouveau uAPI semantics)
- **GEM objects**: `GEM_NEW` (domain VRAM/GART, kind/tile flags, size, align), `GEM_INFO`, close. VRAM objects come from
  nvkm's VRAM mm; GART objects are wired system pages (`mk_dma_alloc` / an IOBufferMemoryDescriptor) mapped into the
  GPU through nvkm memory over a DMA address list.
- **VM**: `VM_INIT` (kernel-managed range at the bottom, user range above), `VM_BIND` map/unmap/sparse, sync or async
  with wait/signal sync objects. We implement the VA bookkeeping ourselves (an interval tree per VM; no drm_gpuvm) and
  call nvkm's raw VMM get/put/map/unmap/sparse.
- **CPU mapping**: `IOConnectMapMemory64` with the memory type = GEM handle. VRAM is mapped through BAR1 (a BAR1 VMM
  mapping made on first map; write-combined, with WC requested **when the memory descriptor is created**, not only at
  map time [NV-CR 02 §4.2, FIELD]); GART memory is mapped cached. BAR1 is 256 MiB, so VRAM mappings are windowed and
  evicted LRU; NVK sees a 256 MiB host-visible VRAM heap.
- **IOSurface import**: a new call, `GEM_FROM_IOSURFACE {surface id}`: the kernel looks the surface up
  (`IOSurfaceRoot::lookupSurface`), checks the caller may use it, prepares `IOSurface::getMemoryDescriptor()` and wraps
  its pages as a GART object ([GPU-CR 17] §2 "a GPU kext can map any IOSurface from its memory descriptor", H).
  Imports are cached per (surface ID, trace ID) and per client, released one second after the last use (Apple's
  collector, [GPU-CR 17] 1.4), and refused for non-linear or compressed surfaces. In Vulkan this is
  `VK_EXT_metal_objects`' `VkImportMetalIOSurfaceInfoEXT` in NVK's Darwin winsys; AnathemaMetal's current path
  (`VK_EXT_external_memory_host` on the surface's mapping) becomes a second call, `GEM_FROM_MEMORY {address, size}`,
  with the same wiring and limits as `ANVGPU_BLOB_FROM_MEMORY`.
- **Export**: a GEM object can be exported as a 128-bit token and imported by another connection (the "prime" of this
  ABI; Darwin has no dma-buf fds). IOSurface sharing between processes stays IOSurface's job; tokens are for Vulkan
  external memory between our own clients.

### 4.3 Placement policy (decision, section 7)
Phase A: IOSurfaces stay in system memory (resource type 0x80, [GPU-CR 13]), the GPU renders over PCIe and the display
scans them out (or copies them, 2.3). Phase B: a VRAM device cache (type 0xC0) with a vendor IOAccelVidMemory, only if
measurements show Phase A is the bottleneck; [NV-CR 03 §4.2] lists the traps (VRAM identity across page-off/on, CPU
lock waiting for GPU writes, sleep).

## 5. User client: submission, sync, interrupts

### 5.1 Shape
`AnathemaNouveauGPU` publishes user-client type 0 (`IOUserClientClass` AnathemaNouveauUC). One connection = one Linux
DRM file: its own GEM handle table, VMs, channels, sync objects; all destroyed when the connection closes or the task
dies. Access: root, WindowServer's user and the console user ([virtio] same policy).

| selector range | what | structures |
|---|---|---|
| 0x00-0x1f | nouveau ioctls by their `DRM_NOUVEAU_*` number: GETPARAM, CHANNEL_ALLOC/FREE, VM_INIT, VM_BIND, EXEC, GEM_NEW, GEM_INFO, GEM_CPU_PREP/FINI (0x40-0x44 moved to 0x14-0x18) | `struct drm_nouveau_*` from `nouveau_drm.h`, binary-identical, user pointers interpreted in the caller's task |
| 10-15, 17, 18 of the sync block | timeline sync objects: create, destroy, signal, query, reset, wait, export, import | AnathemaVirtGPU's `anvgpu_sync_*` ABI, unchanged |
| 0x40- | DRM-core subset: GEM close, GEM export/import (tokens), GEM_FROM_IOSURFACE, GEM_FROM_MEMORY, version/caps | ours |

The sync block lives in its own selector page (e.g. 0x100 + n) in both user clients so one header serves AnathemaMetal's
`sync.mm` for virtio and NVIDIA.

### 5.2 Channels and EXEC (Maxwell)
- `CHANNEL_ALLOC` creates a GPFIFO channel (class `MAXWELL_CHANNEL_GPFIFO_A`, what `fifo/gm200.c` offers) in the client's VM with its runlist,
  the 3D/compute/copy classes bound by NVK itself through the push buffer. Channel memory (GPFIFO ring, USERD) is
  kernel-owned.
- `EXEC`: wait the in-syncs (CPU-side, or as GPU semaphore acquires when the sync is a GPU timeline of the same device),
  write the push entries into the GPFIFO ring, update GP_PUT in USERD, then signal out-syncs when the channel's fence
  passes. Maxwell has no user-mode doorbell (Volta+ classes `VOLTA_USERMODE_A` and later), so this kernel call **is**
  the submit path. It must not take a device-wide lock ([NV-CR 03 §5.4], FIELD: one lock around every call cost 80% of
  WindowServer's main thread).
- Ordering ([NV-CR 02 §7], PCIe ordering): if USERD/GPFIFO live in VRAM behind BAR1, read back through BAR1 before the
  write that tells the GPU to look; with them in system memory a store fence is enough. Keep them in system memory.

### 5.3 Fences, sync objects, interrupts
- Each channel has a 64-bit fence: a semaphore release (with non-stall interrupt) at the end of each EXEC into a
  kernel page; waiters sleep and are woken from the interrupt bottom half. Spin briefly (about 20 µs) before sleeping
  ([NV-CR 03 §5.4] FIELD), never poll.
- Sync objects are timelines (binary syncobjs are timelines with one point), as in AnathemaVirtGPU: create/destroy,
  signal (never down), query, reset, wait any/all with timeout, export/import as 128-bit tokens. A sync point bound to a
  channel fence value resolves when the fence passes.
- MTLSharedEvent across processes = an exported sync (hub #1315 point 3).
- Interrupts: MSI if the device offers it, an `IOInterruptEventSource` on its own work loop; nvkm's interrupt handler
  runs there (it takes sleeping locks), never in the primary interrupt ([NVClean] H). Non-stall interrupts wake fence
  waiters; stall interrupts go to nvkm (fifo errors, MMU faults, display).
- Errors: channel errors and MMU faults kill the owning channel; EXEC and waits then return `kIOReturnNotResponding`
  (NVK reports VK_ERROR_DEVICE_LOST) for that client only.

### 5.4 GETPARAM values NVK reads
Chipset, PCI ids, bus type, FB/AGP size, VRAM and GART sizes, graph units, PTIMER, `EXEC_PUSH_MAX`, VRAM BAR size,
VRAM used (memory budget). [OPEN] The exact list NVK's nouveau winsys queries is to be taken from the pinned Mesa
revision when the user client is written.

### 5.5 NVK on Darwin (user side, our code + Mesa patches, MIT)
A `libdrm`-free winsys shim: `nouveau_ws_*` calls become IOConnect calls with the same structures; `drmSyncobj*` maps
to the sync block; dma-buf/sync_file paths are compiled out; mmap uses `IOConnectMapMemory64`. NVK's newer kernel
abstraction (`nvkmd`) keeps this contained. The `tools/m27/virtio3d` Venus patches are the model (four small patches
plus one backend file).

## 6. Sleep/wake, hot-plug, panic screen

### 6.1 Sleep and wake
- GPU core is a power child of the IOPCIDevice (`joinPMtree`, two states). Sleep: framebuffers get WillSleep; the
  display client turns heads off; the user client closes its gate (new calls wait, running ones finish; macOS does not
  freeze user space [NV-CR 03 §7] FIELD); channels idle; `nvkm_device_fini(suspend)` (nvkm saves instmem to system
  memory); PCI state saved.
- Wake: PCI state restored; nvkm init runs devinit again if the card lost power (GM20x devinit runs the VBIOS init
  scripts through the PMU with the VBIOS's own signed devinit ucode, as nouveau does); instmem restored; channels
  resumed; heads relit at their modes; framebuffers deliver DidWake (true then false, which re-enables the accelerator,
  [NV-CR 03 §7] IOGraphics) and the AGDC answers 0x921 with the restored timing ([GPU-CR 19] §9).
- Until this is done the framebuffer keeps `kIOPMPreventSystemSleep` (NVClean's choice).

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
2. **EXEC is the submit path** on Maxwell: one IOConnect struct call, no allocation, no logging, GPFIFO/USERD in
   system memory, sync waits off the calling thread where possible.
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
| acr (gm200) + gr (gm200: FECS/GPCCS through ACR), ce, fifo (gm200 GPFIFO, runlists), sw, dma | milestone 3 | `request_firmware` from the kext (signed firmware fetched at build time, hash-pinned, never committed); falcon DMA memory |
| uAPI (`nouveau_drm.h`): GETPARAM, CHANNEL_ALLOC, VM_INIT, VM_BIND, EXEC, GEM_*, syncobjs | our user client (section 5); `nouveau_uvmm.c`/`nouveau_exec.c`/`nouveau_sched.c` are references only | replaces DRM core (GEM handles, syncobj, prime), drm_gpuvm (our interval tree), drm_sched (our per-channel job queue), TTM (our BO placement: nvkm VRAM mm + wired system pages) |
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
| **S4 GPU user-client kit** | per-connection handle tables and task-death teardown, access policy, limits, timeline sync objects with export/import tokens (the `anvgpu_sync_*` ABI), memory-from-user and IOSurface import (wiring, trace-ID cache, 1 s idle collector), fence waiter plumbing | virtgpu3d.cpp | AnathemaVirtGPU, AnathemaNouveau, later an NVClean RM user client |

Driver-specific, not shared: NVClean's RM/GSP/NVKMS OS layer (`src/nvos`), AnathemaNouveau's compat + nvkm + display
client + nouveau uAPI, AnathemaFB's hardware backends, AnathemaVirtGPU's virtio command paths.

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
   linux-firmware, fetched at build time, SHA-256 pinned, never committed), fifo, ce, sw; the user client (section 5);
   NVK for Darwin; AnathemaMetal on it.
4. Sleep/wake, then other Maxwell/Pascal/Volta chipsets (Pascal and Volta need their own signed firmware; Kepler needs
   none for gr).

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
