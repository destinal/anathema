# Vulkan in macOS guests: virtio-gpu 3D and Venus

A macOS 27 guest on QEMU's `virtio-vga-gl` / `virtio-gpu-gl-pci` with `venus=on` gets Vulkan on the host's GPU:
Mesa's Venus driver in the guest serialises Vulkan calls, the host's virglrenderer replays them on the host's own
Vulkan driver. Metal on top of that is a separate, later step; nothing here touches Metal or AnathemaAccel.

| Part | Where | Licence |
|---|---|---|
| Kernel: virtio-gpu 3D (VIRGL, CONTEXT_INIT, blobs, the host-visible region, fences) and the user client | `tools/m27/kext/AnathemaFB/virtgpu3d.cpp`, `hw_virtio.cpp`, `virtio_gpu.h` | MIT |
| The user client's interface (selectors, structures, inline wrappers) | `tools/m27/kext/AnathemaFB/AnathemaVirtGPU.h` | MIT |
| Venus backend for that user client | `mesa/vn_renderer_anathema.c` | MIT (follows Mesa's `vn_renderer_virtgpu.c`) |
| Patch to Mesa 26.3.1 (59 lines) | `mesa/0001-venus-anathema-backend-for-macos.patch` | MIT |
| Patch: window surfaces without Metal (Mesa's Metal WSI presents through IOSurfaces; Venus WSI on macOS) | `mesa/0002-wsi-metal-surface-without-metal.patch` | MIT |
| Build of Mesa (Venus and lavapipe), LLVM for lavapipe, the Khronos loader and vulkaninfo on Linux | `build-vulkan.sh` | MIT (fetches Mesa: MIT; LLVM: Apache-2.0 WITH LLVM-exception; loader, tools, headers: Apache-2.0) |
| Patches: ICD exports on darwin (from the Metal layer's lavapipe build), device-select layer without libdrm | `mesa/0003-*`, `mesa/0004-*` | MIT |
| Tests | `anvgpu-test.c` (the user client), `vktest/` (Vulkan: compute, offscreen render with a checksum, transfers), `vktri/` (a spinning triangle in windows: resize, minimize, several windows, MVK) | MIT |

## Host side

The step-1 QEMU: QEMU with `--enable-virglrenderer --enable-opengl`, virglrenderer 1.3.0 with `-Dvenus=true`
(and its plain queue-sync fence fix for NVIDIA). Device line:

    -object memory-backend-memfd,id=mem,size=...,share=on -machine q35,memory-backend=mem
    -device virtio-vga-gl,blob=true,venus=on,hostmem=4G -display egl-headless,rendernode=/dev/dri/renderD128

and `VK_DRIVER_FILES` in QEMU's environment to pick the host GPU. The stick needs AnathemaFB (`M27_FB=1`, `anfb=1`).

## Kernel

AnathemaFB negotiates VIRGL and CONTEXT_INIT where offered (boot-arg `anfb` bit 32 turns 3D off), reads the
capsets, finds the host-visible region (shared memory capability, id 1) and publishes `AnathemaVirtGPU` under output
0's framebuffer. One connection to it is what a DRM file is on Linux: one context (capset and up to 64 rings),
its own blob handles and sync objects, all torn down when it closes or its task dies.

- **Queue.** 256 descriptors, indirect tables for long requests (each request holds at most two), a request page
  pool, completions reaped by an MSI-X interrupt (INTx with the ISR register, or polling, where that is all there is)
  and by waiters on a 2 ms safety deadline.
- **Fences.** Every execbuffer is a fenced SUBMIT_3D on its ring (`FLAG_FENCE | FLAG_INFO_RING_IDX`); the device
  returns it when the host timeline reaches it. Sync objects are 64-bit counters in the kernel (what Venus'
  `vn_renderer_sync` is): a submission names the counters its fence sets, clients wait for any or all of them.
- **Blobs.** HOST3D (Venus' device memory and shmem, blob id 0) are mapped with RESOURCE_MAP_BLOB into the region
  and from there into the client's task with the host's cache mode; GUEST blobs are guest pages handed over as memory
  entries. The kernel unmaps before it destroys.
- **Limits** a client cannot get past: 64 fences in flight per context and 192 in all (the rest of the queue stays
  for the display), command streams up to 256 KiB, 65,536 blobs and syncs per connection, 1 GiB of guest blobs.

Findings that shaped it:

- macOS has no range for the 64-bit region BAR above 4 GiB: "assigned-addresses" lacks its register (0x20) and has
  a bogus entry for its upper half (0x24: address 0x8, size 4), so `getDeviceMemoryWithRegister` has nothing for it;
  the BAR registers are read instead (the firmware's assignment stands, `info pci` shows the same address).
- `virtio-vga-gl` answers SET_SCANOUT_BLOB for a guest blob with ERR_UNSPEC where plain `virtio-vga,blob=true` takes
  it; the framebuffer then falls back to 2D resources on that device.
- A fence on a ring no Venus queue is bound to makes the host's renderer drop the context ("invalid ring_idx",
  "failed to dispatch context op"): that fence comes back after a stall, but every later fenced request of the
  context stays on the queue, also after CTX_DESTROY (`anvgpu-ring-test`). The fence limits keep a careless client
  from eating the queue; such chains are counted as stranded (`ANVGPU_PARAM_STRANDED`).

**Security notes.** Any local user can open the user client (as any user can open a render node on Linux). Host
blobs are device memory mapped into the client, and xnu cannot take device pages back from a task that made its own
reference to them (`vm_remap`, a memory entry). So a blob's range of the host-visible region is reused only after the
kernel has checked, as the client's mapping goes, that no such reference exists: the mapping loses all access for
good, every map entry over it must still be the blob's object and never shared (xnu marks an entry shared when a
remap or memory entry is made from it), and the object's reference count must be what the mapping alone explains.
A range that fails is never reused (`ANVGPU_PARAM_QUARANTINED` counts it). `anvgpu-remap-test` tries remap, memory
entries (also swapped in place), unmapping, fork inheritance and guest blobs against a second client's secret: before
the fix a remapped page read and changed the other client's blob, after it none does, and ordinary use (16 GiB of
blobs through the 4 GiB region, killed clients) loses nothing. Left open: a wiring (UPL) another driver keeps on a
user range of device memory is invisible to the check. Nothing is relaxed in macOS' own checks.

## Userspace

`build-vulkan.sh` fetches Mesa 26.3.1, LLVM 23.1.5 (for lavapipe), Vulkan-Headers/Loader/Tools 1.4.363 (sha256
pinned), applies the patches, and
cross-builds with LLVM (clang, ld64.lld) against the SDK (`SDK=`, default `${WORK:-~/m27}/sdk/MacOSX.sdk`). Output:
`$OUT/anathema-vulkan-macos-x86_64.tar.gz` (`DRIVERS="venus lavapipe"` by default), unpacked at `/` in the guest:

    /Library/Anathema/Vulkan/lib/{libvulkan_virtio.dylib, libvulkan_lvp.dylib, libVkLayer_MESA_device_select.dylib,
                                  libvulkan.1.dylib}
    /Library/Anathema/Vulkan/bin/{vulkaninfo, vktest, vktri, anvgpu-test}
    /usr/local/share/vulkan/icd.d/anathema_{venus,lvp}_icd.x86_64.json,
    /usr/local/share/vulkan/implicit_layer.d/VkLayer_MESA_device_select.json (lists a GPU before the CPU),
    /usr/local/lib/libvulkan{,.1}.dylib (links)

In images: Anathema's step 92 with `M27_VULKAN=venus|lavapipe|all` puts the package in every VM image (root-owned);
Anthem's setup passes it. lavapipe (`docs/gpu-acceleration.md`, stage 3c) needs no virtio-gpu 3D; its JIT maps code
writable then executable (no `MAP_JIT`): a hardened-runtime app needs `allow-unsigned-executable-memory` on a system
that enforces it.

The Mesa patch: on Darwin, build `vn_renderer_anathema.c` instead of vtest (which needs Linux sockets), link IOKit,
leave the weak entrypoints nothing implements unresolved (`-undefined dynamic_lookup`, as Mesa's KosmicKrisp does)
and dead-strip; `vn_renderer_create` uses the Anathema backend on Apple; VK_EXT_map_memory_placed and
VK_EXT_physical_device_drm are not offered there. vulkaninfo is built without its Metal surface (AppKit).

**Window surfaces** (patch 0002): `VK_EXT_metal_surface`, `VK_MVK_macos_surface` and `VK_KHR_swapchain`. These
guests have no Metal device, so CAMetalLayer gives no drawables: each frame is blitted on the GPU to a host-visible
buffer, copied once by the CPU into one of the swapchain's IOSurfaces and set as the layer's contents, which
WindowServer composites. FIFO is paced by a CVDisplayLink, one present per refresh. Formats: BGRA8 (UNORM, SRGB).
Venus presents synchronously on macOS (no async present thread). `MESA_WSI_METAL_IOSURFACE_STATS=1` prints the
time each present spends copying, waiting and committing; `MESA_WSI_METAL_IOSURFACE=0/1` forces the mode.
Measured, `docs/gpu-acceleration.md` stage 3b: 72 fps FIFO on a 75 Hz display, 875 fps IMMEDIATE at 640×480, 285 at
1920×927.

Not offered yet: external memory and semaphores (dma-buf, sync files), HDR and 10-bit swapchain formats.

## Tests

    anvgpu-test              user client: capsets, context, blobs, fences, latency, hostile cases, killed clients
    anvgpu-remap-test        a task keeping blob pages after the blob is gone must never see another client's blob
    anvgpu-ring-test [r ms]  a fence on ring r (default 5, no queue behind it) and then one on ring 0, waited for
                             (these two are not in the tarball: build them as each file's header says)
    vulkaninfo --summary     "Virtio-GPU Venus (<host GPU>)"
    vktest compute           SAXPY checked on the CPU, FMA throughput
    vktest render out.ppm    offscreen render: fnv64 196310e4a2128b5c on NVIDIA (same as the host), frame rates
    vktest xfer              mapped-memory and GPU copy speeds
    vktri [--windows N] [--resize] [--minimize] [--mvk] [--present fifo|immediate] [--size WxH] [--still]
                             a spinning triangle in windows (run in the user's GUI session:
                             launchctl asuser 501 sudo -u USER /Library/Anathema/Vulkan/bin/vktri)
