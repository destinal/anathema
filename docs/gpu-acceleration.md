# GPU acceleration: Vulkan and Metal for Anathema

Anathema draws today on the firmware framebuffer, with no GPU acceleration and no Metal device. This page describes
the effort to change that: what the plan is, what has been built and seen working, what is open, and the rules the
work follows. Status as of 2026-12-15.

The short version: macOS 27.3 guests in QEMU already get **Vulkan on the host's real GPU** at near-native speed. A
**Metal device of our own**, written clean-room under the MIT licence and running on that Vulkan, is in progress.
Real PCs with real GPUs are a later project.

## The stack

```
 macOS app / WindowServer
        |  Metal API
 Metal.framework (Apple's, x86_64 from the Rosetta cache)
        |  loads our plugin (an _MTLDevice subclass) named by AnathemaAccel's IOAccelerator service
 Anathema Metal layer (ours, MIT, clean-room)          <- in progress (T1: compute)
        |  AIR -> SPIR-V, Metal objects -> Vulkan objects
 Vulkan loader (Khronos, Apache-2.0)
        |
 +------------------------------+------------------------------+--------------------------------+
 | Venus (Mesa, MIT)            | lavapipe (Mesa, MIT)         | real GPU drivers (later)       |
 | -> AnathemaFB virtio-gpu 3D  | the CPU draws                | Mesa ANV / RADV / NVK          |
 | -> QEMU virtio-vga-gl        | works on any PC, slowly      | + a kernel driver port         |
 | -> virglrenderer on the host |                              |                                |
 | -> the host's GPU            |                              |                                |
 +------------------------------+------------------------------+--------------------------------+
```

Everything above the Vulkan loader is the same for every bottom: the Metal layer, the loader and the window path are
written once.

## Status

| Stage | What | State |
|---|---|---|
| 1 | QEMU + virglrenderer with Venus; proven with a Linux guest | **Done**, seen working |
| 2 | virtio-gpu 3D in AnathemaFB, behind a user client | **Done**, seen working; clean-room reviewed, host-visible mapping leak fixed |
| 3 | Mesa's Venus Vulkan driver in macOS | **Done**, seen working |
| 3b | Vulkan window surfaces (`VK_EXT_metal_surface`, `VK_MVK_macos_surface`, swapchain) | **Done**, seen working (one CPU copy per frame) |
| 4a | Clean-room specification of a Metal-on-Vulkan layer | **Done** (kept outside the repo, see "Clean room") |
| 4b | Probe: what Metal.framework needs from a third-party device | **Done**, seen in a 27.3 VM |
| 4c | Metal T1: compute | In progress |
| 4d | Metal T2: rendering; T3: what CoreImage, CoreAnimation and common apps use | Not started |
| 5 | The desktop on the GPU (WindowServer composites through the Metal device) | Not started |
| 6 | Real GPUs on real PCs | Later project |

Nothing here is on `main` yet. Branches and pull requests are listed at the end.

## Stage 1: QEMU with Venus

QEMU's `virtio-vga-gl` / `virtio-gpu-gl-pci` with `venus=on,blob=on,hostmem=` forward a guest's Vulkan commands to
virglrenderer on the host, which replays them on the host's own Vulkan driver. QEMU needed no code change, only a
build with `--enable-virglrenderer --enable-opengl` against virglrenderer 1.3.0 built with `-Dvenus=true`.

Seen with a Linux guest on an NVIDIA RTX 5060 Ti host (driver 620.85.02):

| | Host, native | Guest, stock virglrenderer | Guest, with the fence fix |
|---|---|---|---|
| Compute (TFLOPS, FMA) | 23.3 | 22.9 | 23.2 |
| Render, 100 frames per submit (fps) | 5,965 | 3,700–4,850 | 5,977 |
| Render, one submit per frame (fps) | 5,858 | **282** | **5,602** |

An offscreen render is byte-identical to the host driver's; a 16M-float SAXPY is exact. 175 of the host's 294 device
extensions reach the guest.

**The fence fix.** virglrenderer's render server creates its queue fences as exportable, and NVIDIA's driver wakes a
wait on an exportable fence only about every 10 ms (reproduced natively, without a VM: 0.20 ms per submit-and-wait with
a plain fence, 10.12 ms with an exportable one, 0.38 ms when polling the exportable fence's status instead of waiting).
virglrenderer 1.3.0 never exports those fences, so a five-line change makes them plain. It relaxes no security check.
Drafts for an upstream merge request and a driver bug report exist; they are not sent yet.

**Screendump.** QEMU's `screendump` answers "no surface" for a GL scanout, upstream included. A fork patch makes it
use egl-headless's copy of the frame, or read the scanout back from the GPU through the display that owns the GL
context (egl-headless, dbus, spice). The same work found that NVIDIA cannot read the guest-memory dmabuf behind a blob
scanout (VNC showed black); those buffers are now declared linear, with a memory-mapped fallback.

## Stage 2: virtio-gpu 3D in AnathemaFB

AnathemaFB's virtio-gpu backend negotiates VIRGL, CONTEXT_INIT and RESOURCE_BLOB, reads the capsets, finds the
host-visible shared-memory region and publishes `AnathemaVirtGPU`: an IOUserClient that offers what Linux's virtgpu
DRM interface offers Mesa (getparam, get_caps, context init with up to 64 rings, blob create in host or guest memory,
map into the client's task, fenced execbuffer, wait, resource info and destroy), with timeline sync objects in the
kernel. Everything a client made is torn down when it closes or dies. The control queue was rewritten for 3D (256
descriptors, indirect tables, a request pool, MSI-X completions). Details: [`tools/m27/virtio3d/README.md`](../tools/m27/virtio3d/README.md).

Kernel test (`anvgpu-test`) in a 27.3 guest: Venus capset, a 64-ring context, host blobs up to 512 MiB, a guest blob,
submit-and-wait in 0.06 ms (0.027 ms each with 1000 in flight), bad handles, sizes, rings, addresses and selectors
refused, clients killed while holding mappings and fences cleaned up.

Device facts found on the way:

- macOS mis-records a 4 GiB 64-bit BAR placed above 4 GiB (only its upper half shows up, as "0x8, 4 bytes"), so
  `getDeviceMemoryWithRegister` returns nothing; AnathemaFB reads that BAR from the device's registers. This is likely
  to matter for any device with a large 64-bit BAR, real GPUs included.
- QEMU's 3D device refuses scanouts of guest-memory blobs; the framebuffer uses 2D resources there.
- A fence on a ring with no Vulkan queue behind it makes the host drop the whole context: every later fence of that
  context never returns, even after the context is destroyed; fences are capped (64 per context, 192 in all) so a
  client cannot starve the display's queue.

**Security notes.** Any local user can open the 3D user client, as any user can open a render node on Linux. Host
blobs are device memory mapped into the client, and xnu cannot take those pages back from a task that `vm_remap`s
them or makes a memory entry of them; before the fix such a task could read and write another client's blob once the
offsets were reused. Now a blob's range of the host-visible region is reused only after the kernel has checked, as
the mapping goes, that the task kept no reference to it (access removed for good, no shared map entry, the object's
reference count exact); a range that fails is never reused. `anvgpu-remap-test` shows the leak before and none after.
No macOS security check is relaxed by this work.

## Stage 3: Vulkan in macOS

Mesa 26.3.1's Venus driver gets a backend for the user client (`vn_renderer_anathema.c`, MIT) and a 59-line patch;
`build-venus.sh` cross-builds Mesa, the Khronos loader and `vulkaninfo` on Linux from pinned, checksummed sources in
about 70 seconds. Nothing of Mesa or the loader is committed. The result installs under `/Library/Anathema/Vulkan`,
with the ICD manifest in `/usr/local/share/vulkan/icd.d`; no Apple file is touched.

Seen in a macOS 27.3 guest (Anthem, 2 vCPUs): `vulkaninfo` lists "Virtio-GPU Venus (NVIDIA GeForce RTX 5060 Ti)",
Vulkan 1.4.334, 162 device extensions. The offscreen render is byte-identical to the host's; SAXPY is exact.

| | Host, native | Linux guest | macOS guest |
|---|---|---|---|
| FMA (GFLOPS) | 23,350 | 23,152 | 23,099–23,289 |
| Render, one submit per frame (fps) | 5,858 | 5,602 | 5,709–5,813 |
| Render, 100 frames per submit (fps) | 5,965 | 5,977 | 5,997–6,063 |
| GPU copy host→device / device→host (GB/s) | 4.7–5.9 / 4.8–6.2 | 4.2–5.9 / 5.0–6.1 | 6.13 / 6.22 |

It also runs beside WindowServer on the desktop image, three renders at once give the right results, and renders
killed mid-run are cleaned up. Plain `virtio-vga` (2D) still draws the desktop.

Not yet: dma-buf and sync-file export, placed mappings, and sleep and wake with live 3D contexts. Window surfaces:
stage 3b.

**Vulkan apps on macOS usually go through MoltenVK** (Vulkan on Metal). Apps that load Vulkan through the standard
loader can use this driver directly; apps that link MoltenVK need our Metal layer. A consequence worth testing once
window surfaces work: Wine's DXVK and VKD3D-Proton could run on this Vulkan directly (DirectX → Vulkan → GPU), without
MoltenVK or Metal in between, with the Vulkan features of the host's real driver.

## Stage 3b: Vulkan window surfaces

A Vulkan app can draw into a macOS window: `VK_EXT_metal_surface` (a CAMetalLayer), `VK_MVK_macos_surface` (an
NSView) and `VK_KHR_swapchain`, through Mesa's own Metal WSI with a second patch (`mesa/0002-…`, MIT). These guests
have no Metal device, so CAMetalLayer hands out no drawables; instead each present puts the frame into an IOSurface
and makes it the layer's contents, which WindowServer composites like any other layer. Checked first with a plain
test: an IOSurface set as a CAMetalLayer's contents from a background thread shows in its window.

The path a frame takes, and its copies:

1. The app renders into the swapchain image (device memory on the host GPU).
2. Mesa's WSI blits it into a linear buffer in host-visible memory (a GPU copy on the host, `BUFFER_BLIT`).
3. The present copies that buffer into one of the swapchain's IOSurfaces (one CPU copy in the guest), picking one
   WindowServer is not reading, and commits it as the layer's contents.
4. WindowServer composites the window (on the CPU here), and AnathemaFB sends the changed rows of the screen to the
   host as for any other drawing.

FIFO gives one present per display refresh, paced by a CVDisplayLink (sleeping to the next refresh is useless here:
see the timer finding below). IMMEDIATE presents as fast as frames come. Venus presents synchronously on macOS: its
async present thread cost a thread round trip per frame (170 fps against 900 at 640×480 in a first measurement).

Seen on the desktop image (Anthem, 2 vCPUs, 75 Hz display), with `vktri`, a spinning triangle of ours:

| Window | FIFO (fps) | IMMEDIATE (fps) | CPU copy per present | Commit per present |
|---|---|---|---|---|
| 640×480 | 72.0 | 875 | 0.29–0.30 ms | 0.5–0.6 ms |
| 1280×720 | 69.4 | 439 | 0.6–0.7 ms | 0.5–0.7 ms |
| 1920×927 | 72.0 | 285 | 1.2–1.3 ms | 0.3–0.5 ms |
| two 640×480 windows | 71.8 each | 402 each | | |

- **The picture is right.** Red top vertex, green and blue below, the right way up, square at every window size.
- **Resizing works.** A present after the window changed size returns `VK_SUBOPTIMAL_KHR`, and the swapchain is made
  again at the new size (640×480 → 800×600 → 1024×400 in one run, the picture right at each).
- **`VK_MVK_macos_surface`** works with a plain NSView (the driver gives the view a CAMetalLayer).
- **Two windows** render side by side at the display's rate.
- **Minimizing** does not happen on these guests for any window, plain AppKit ones included (the Dock never takes
  them). A Vulkan window told to minimize reports itself minimized and keeps rendering without errors (more slowly
  while WindowServer is busy with it: 22–73 fps).
- **No crash, no leak report** across the runs. One crash was found and fixed on the way: Mesa's Metal WSI took a
  non-software driver's CPU images for Metal ones and freed command buffers it never had.

Where the time goes in IMMEDIATE at 640×480: about 1.1 ms per frame, 0.8 ms of it the present's copy and commit.
At 1920×927 the copy is 1.2 ms of 3.5. A swapchain on Venus is not a "software" WSI device here (that path waits for
each blit with Venus' polling fence wait and ran at about half these rates).

**Timer finding (affects everything in these guests):** sleeps longer than a millisecond or two last 3–5 times as long
as asked. `usleep(5 ms)` takes 19 ms, `usleep(16 ms)` takes 79 ms and `usleep(50 ms)` takes 168 ms, at default and at
user-interactive QoS. `dispatch_after` is late too. CVDisplayLink keeps exact time (75.0 ticks a second).

**Fewer copies, later.** The CPU copy (step 3) goes away if Venus can blit straight into the IOSurface's pages. That
needs two things: the kernel making a guest blob from a task's own pages (an IOSurface), and Venus importing it
(`VK_EXT_external_memory_host`). Another route avoids step 4: a blob the host scans out directly, through WindowServer
compositing on the GPU (stage 5).

## Stage 4: Metal

### Clean room

The only existing Metal-on-Vulkan implementation, metal2vulkan, is GPL-2.0-or-later or LGPL-3.0-or-later. Anathema
is MIT and does not link or copy GPL or LGPL code, so the layer is written clean-room:

- A **dirty team** read metal2vulkan and public material and wrote a facts-only specification: behaviour, formats,
  mappings, edge cases and test cases, citing public sources (Apple's Metal Shading Language Specification and Metal
  documentation, the public SDK headers, the Khronos Vulkan and SPIR-V specifications, LLVM's bitcode documentation),
  with every source logged. No code, no copied wording, no names of metal2vulkan's internals.
- A **clean team** implements from that specification and public documents only, and never sees metal2vulkan or the
  dirty team's notes.

The same rule applies to the virtio-gpu kernel code: Linux's GPL driver sources are not used, and where a reference
can only come from GPL code, a dirty/clean split answers it. Linux's virtgpu uapi header (MIT), Mesa (MIT) and
virglrenderer (MIT) are used directly. Apple binaries are never disassembled or decompiled; public headers, logs,
plists and black-box behaviour are.

### What the specification says

Four tiers, by how much of Metal's API they cover (about 2,135 public API items):

| Tier | Covers | Size (new code, without tests) |
|---|---|---|
| T1 | Compute: buffers, compute pipelines, dispatch, copies, synchronisation | ~52–76k lines |
| T2 | Rendering: textures, samplers, render pipelines and passes, depth/stencil, blending, MSAA | +38–55k |
| T3 | What CoreImage, CoreAnimation and common apps use: argument buffers, heaps, indirect draws, function constants | +44–65k |
| T4 | Metal 4 and rare features | out of scope for now |

The shader translator (Apple's AIR, which is LLVM bitcode inside `.metallib` files, to SPIR-V) is most of T1. Some
traps it records: Metal's SIMD-groups are 32 wide while lavapipe's subgroups are 8 wide (emulated there); threads that
have exited do not block Metal barriers but must reach Vulkan's; Metal uses fast math by default; several sampler and
conversion rules look alike in the two APIs but differ.

### What the probe found (seen in a 27.3 VM)

- Metal.framework finds third-party GPUs through `IOAccelerator` services: it reads `MetalPluginName`, loads that
  bundle and takes `MetalPluginClassName` from it (or the bundle's principal class).
- The device class must be a subclass of Metal's own private `_MTLDevice`; anything else is silently dropped.
- A `_MTLDevice` subclass with no kernel interface at all works for device creation, compiling Metal source (Apple's
  compiler service does that without the device's help), loading metallibs and creating compute pipelines: the device
  receives each function's AIR.
- Apple's `IOGPUMetalDevice` is not worth reusing: it speaks IOGPUFamily's private kernel protocol (several
  user-client calls and five shared-memory areas) and still leaves queues and buffers to the vendor.
- An ad-hoc-signed plugin loaded into every process tried, WindowServer and the login window included, with no SIP,
  AMFI or library-validation relaxation beyond Anathema's existing, documented AMFI stand-ins.
- Once a Metal device exists, WindowServer and CoreDisplay pair it with the display and draw the login window with it.
  A device that cannot render crashes the login window in a loop. So until rendering works, our device stays invisible
  to UI processes and is enabled only explicitly. This is a guard rail for the early tiers, not the goal: from stage 5
  on, WindowServer composites through it, as it does with a Mac's GPU.

### Decisions

- The device claims **GPU family Mac2 and Metal3** (the 27.2 SDK marks Mac2 deprecated in favour of Apple7; Apple7
  would promise tile-memory features this layer cannot offer well; revisit only if apps refuse Mac2).
- AIR is read with **LLVM's bitcode reader** (Apache-2.0 with the LLVM exception), not one of our own.
- The plugin bundle is **built into the system volume** by the image builder, like our kexts, not installed into
  `/Library/GPUBundles` with a relaxed SIP.
- Shipped system metallibs may be opened **only to list the names** of the functions and intrinsics they use, as with
  a binary's symbol table; their shader code is never read.
- Test shaders are our own Metal source, compiled by Apple's compiler service in a VM; the compiled output is not
  committed (open question), the sources and the script that compiles them are.

### T1, in progress

Milestones: (1) vector addition end to end (Metal source → Apple's compiler → our device → SPIR-V → Vulkan → correct
result) on lavapipe and on Venus; (2) the T1 runtime per the specification, with its conformance cases; (3) translator
coverage of the T1 AIR families with a pass count. Each with a speed comparison against the same work in native
Vulkan.

## Using it in Anthem

Anthem (`main` of [destinal/anthem](https://github.com/destinal/anthem)) builds virglrenderer with Venus and the
fence fix in `build.sh` (`ANTHEM_3D=off` skips it), and has two settings, in the command line and the GUI's machine
settings:

- `gpu=virtio-3d` (experimental): `virtio-vga-gl` with Venus, blob resources and a 4 GiB host-visible window, guest
  RAM in a shared memfd, egl-headless on the chosen card's render node, VNC as for `gpu=virtio`. It cannot be combined
  with `qemu_window=on`.
- `gpu_vulkan=auto|nvidia|amd|intel|lavapipe`: the one host Vulkan driver the guest gets (`auto` takes the graphics
  card's and never lavapipe). `anthem doctor` shows what a machine would get.

`anthem screenshot` asks QEMU's screendump first and falls back to a VNC grab for 3D displays on QEMU builds without
the screendump patch. A macOS guest needs a stick built from the virtio-gpu 3D branch (`M27_FB=1`, `anfb=1`) and the
Vulkan package unpacked at `/`. Example:

    anthem create mymac system=desktop gpu=virtio-3d gpu_vulkan=nvidia

## Real PCs

Without virtio-gpu, the same Vulkan and Metal layers run on **lavapipe**, Mesa's CPU Vulkan: slow, but a working
Vulkan and, later, Metal device on any PC. On lavapipe WindowServer may be better off on Apple's own CPU drawing path,
with only apps using the Metal device; that will be decided by measurement.

Real GPU acceleration on real PCs needs a kernel driver for the GPU and Mesa's userspace driver (ANV for Intel, RADV
for AMD, NVK for NVIDIA). The candidate route is a port in the style of FreeBSD's drm-kmod: the Linux GPU kernel
drivers (i915/xe, amdgpu, nouveau or NVIDIA's dual-licensed open kernel modules, mostly MIT-licensed files) on a
LinuxKPI-like layer in a kext, with each file's licence checked and GPL-only parts handled clean-room, and firmware
fetched at build time. Intel would come first (UHD 630, tested through IOMMU passthrough of the integrated GPU into a
VM), then AMD, then NVIDIA. This is a later, large project; everything above the kernel driver carries over.

## Branches and pull requests

| Where | What | State |
|---|---|---|
| destinal/anthem-qemu PR #9 | Venus test kit (`contrib/venus-test`); no QEMU code change needed | Open |
| destinal/anthem-qemu PR #10 | screendump for GL scanouts; blob dmabufs NVIDIA can read | Open |
| destinal/anthem `main` | `build.sh` with virglrenderer, `gpu=virtio-3d`, `gpu_vulkan`, screendump-first screenshots | Merged |
| destinal/anathema `agent/virtio-gpu-3d` | stages 2, 3 and 3b (done), this page; based on `agent/sleep-qemu` (AnathemaFB's virtio-gpu 2D backend), which must go first | Not a PR yet |
| destinal/anathema `agent/metal-probe` | the probe kext service (off unless `anaprobe=N`) and test bundles | Not a PR yet |
| destinal/anathema `agent/metal-t1` | Metal T1 | In progress |

## Open questions

- Whether test shaders compiled by Apple's compiler may be committed.
- Whether lavapipe renders inside each app's process (a shader fault can take the process down; JIT memory in
  hardened processes) or in a separate process.
- Which private base classes system frameworks expect our queues, command buffers and buffers to subclass (T2/T3).
- How Venus shares surfaces between processes; today every frame shown in a window will be copied.
- Sending the virglrenderer fence fix upstream and reporting the fence wake-up delay to NVIDIA.
