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
| Build of Mesa, the Khronos loader and vulkaninfo on Linux | `build-venus.sh` | MIT (fetches Mesa: MIT; loader, tools, headers: Apache-2.0) |
| Tests | `anvgpu-test.c` (the user client), `vktest/` (Vulkan: compute, offscreen render with a checksum, transfers) | MIT |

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

- macOS records the 64-bit region BAR above 4 GiB with its upper halves as address and size, so
  `getDeviceMemoryWithRegister` has nothing for it; the BAR registers are read instead (the firmware's assignment
  stands).
- QEMU's virgl device refuses SET_SCANOUT_BLOB for guest blobs (it wants a dma-buf); the framebuffer then falls back
  to 2D resources on that device. Plain `virtio-vga` keeps blob scanouts.
- A fence on a ring no VkQueue is bound to never comes back, and nothing on the host frees it (not even destroying
  the context). The fence limits keep a careless client from eating the queue; such chains are counted as stranded.

**Security notes.** Any local user can open the user client (as any user can open a render node on Linux). A task
that `vm_remap`s a blob mapping keeps those pages after the blob is destroyed, and the region's offsets are reused by
later blobs: macOS gives a kext no hook for remapped device memory. Nothing is relaxed in macOS' own checks.

## Userspace

`build-venus.sh` fetches Mesa 26.3.1, Vulkan-Headers/Loader/Tools 1.4.363 (sha256 pinned), applies the patch, and
cross-builds with LLVM (clang, ld64.lld) against the SDK (`SDK=`, default `${WORK:-~/m27}/sdk/MacOSX.sdk`). Output:
`$OUT/anathema-venus-macos-x86_64.tar.gz`, unpacked at `/` in the guest:

    /Library/Anathema/Vulkan/lib/{libvulkan_virtio.dylib, libvulkan.1.dylib}
    /Library/Anathema/Vulkan/bin/{vulkaninfo, vktest, anvgpu-test}
    /usr/local/share/vulkan/icd.d/anathema_venus_icd.x86_64.json, /usr/local/lib/libvulkan{,.1}.dylib (links)

The Mesa patch: on Darwin, build `vn_renderer_anathema.c` instead of vtest (which needs Linux sockets), link IOKit,
leave the weak entrypoints nothing implements unresolved (`-undefined dynamic_lookup`, as Mesa's KosmicKrisp does)
and dead-strip; `vn_renderer_create` uses the Anathema backend on Apple; VK_EXT_map_memory_placed and
VK_EXT_physical_device_drm are not offered there. vulkaninfo is built without its Metal surface (AppKit).

Not offered yet: a window system (no swapchain), external memory and semaphores (dma-buf, sync files).

## Tests

    anvgpu-test              user client: capsets, context, blobs, fences, latency, hostile cases, killed clients
    vulkaninfo --summary     "Virtio-GPU Venus (<host GPU>)"
    vktest compute           SAXPY checked on the CPU, FMA throughput
    vktest render out.ppm    offscreen render: fnv64 196310e4a2128b5c on NVIDIA (same as the host), frame rates
    vktest xfer              mapped-memory and GPU copy speeds
